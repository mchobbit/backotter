//! How much each subvolume of a btrfs holds, for load's space check
//! (docs/design/backup-all-snapshots.md, "What the backup records"): a walk
//! of its inode and extent items by `BTRFS_IOC_TREE_SEARCH_V2`.  Metadata
//! only: it reads no file, opens nothing but one mount point, and writes
//! nothing.
//!
//! What a figure counts is what a restore writes: a regular file's data up
//! to its size, in blocks of 4 KiB, once per inode.  Each file by itself: the
//! archiver writes every one out in full, so what reflinks or deduplication
//! made two files share, they don't share after it.  Space reserved and never
//! written counts too, as it comes back as written zeros.  Not holes, a file without
//! a name (deleted, but open), what a mount point hides, the parts of an
//! extent that no file refers to, nor what lies in the metadata itself (inline
//! files: `metadata_bytes` has them).

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// An item's key, in the order a tree has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key {
    pub objectid: u64,
    pub ty: u32,
    pub offset: u64,
}

pub(crate) const INODE_ITEM: u32 = 1;
pub(crate) const DIR_INDEX: u32 = 96;
pub(crate) const EXTENT_DATA: u32 = 108;
/// A directory entry's target that is a subvolume, not an inode.
const ROOT_ITEM: u8 = 132;
/// The top level's tree.
pub(crate) const TOP_LEVEL: u64 = 5;
/// A subvolume's root directory, the first inode of any.
pub(crate) const ROOT_DIR: u64 = 256;
/// The last (`BTRFS_LAST_FREE_OBJECTID`): beyond it are orphan items.
const LAST_INODE: u64 = u64::MAX - 255;
/// `BTRFS_INODE_COMPRESS`: set with a compression property.
const FLAG_COMPRESS: u64 = 1 << 11;
const BLOCK: u64 = 4096;
/// What a compressed extent holds at most: 128 KiB, 32 blocks.
const COMPRESSED_BLOCKS: u64 = 32;

/// A btrfs's trees, as the ioctl gives them (a test's: `Fake`).
pub(crate) trait Trees: Send {
    /// Each item of the tree TREE from the key FROM to TO, in order, given
    /// to EACH with what it holds, until EACH says false.  Err: no such
    /// tree (`NotFound`), or the search failed.
    fn search(
        &mut self,
        tree: u64,
        from: Key,
        to: Key,
        each: &mut dyn FnMut(Key, &[u8]) -> bool,
    ) -> io::Result<()>;
}

/// A subvolume to measure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Subject {
    pub id: u64,
    /// Restored with the live system, not as a snapshot after it.
    pub live: bool,
    /// A mount shows it, so a backup has it.
    pub seen: bool,
    /// What a mount hides in it: the mount points, as paths from its root.
    pub mount_points: Vec<String>,
    /// The ID of what load makes it a snapshot of, and of what it clones whole
    /// files from (`shared::Shared`).
    pub base: Option<u64>,
    pub clone_from: Option<u64>,
}

/// Bytes as files hold them, and as they are on the disk (compressed).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Bytes {
    pub data: u64,
    pub disk: u64,
}

impl Bytes {
    fn add(&mut self, o: Bytes) {
        self.data += o.data;
        self.disk += o.disk;
    }
}

/// What a subvolume holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Held {
    /// All of it.
    pub full: Bytes,
    /// Of each file the blocks that no subvolume before it had.
    pub adds: Bytes,
    /// Every file that neither its base has (the same inode with the same extents)
    /// nor what it clones from (any file with the same extents): load writes those
    /// whole, or what changed in them.
    pub adds_most: Bytes,
    /// Of a live one the files without a hole, without reserved space and over
    /// 64 KiB, up to their sizes: what they take at least wherever nothing
    /// compresses.
    pub sure: u64,
    /// Something in it is marked for compression, so a restore marks it too.
    pub compressed: bool,
    /// It holds something other than directories: a file of any size, a link...
    pub files: bool,
}

/// Why a walk ended before its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stop {
    Time,
    Memory,
    /// Deleted since it was listed: the walk of the others goes on.
    Gone,
    Failed(String),
}

/// The files of at most this many bytes aren't counted as `sure`: a btrfs
/// with another sector size could keep them in its metadata.
const SURE_FROM: u64 = 64 * 1024;

/// One bit for each 4 KiB block of the disk seen so far, in chunks of 1 GiB.
#[derive(Default)]
struct Seen(HashMap<u64, Box<[u64]>>);

impl Seen {
    /// A chunk's words, and its blocks.
    const WORDS: usize = 4096;
    const BLOCKS: u64 = 64 * Self::WORDS as u64;

    /// Marks those of the COUNT blocks from block FIRST that BEFORE hasn't; how many
    /// these are.
    fn mark(&mut self, first: u64, count: u64, before: &Seen) -> u64 {
        // autorewritten
        let end = first.saturating_add(count);
        let mut new = 0;
        let mut at = first;
        while at < end {
            let chunk = at / Self::BLOCKS;
            let start = chunk * Self::BLOCKS;
            let stop = end.min(start + Self::BLOCKS);
            let old = before.0.get(&chunk);
            for (word, bits) in Self::words(at - start, stop - start) {
                let new_bits = bits & !old.map_or(0, |old| old[word]);
                if new_bits != 0 {
                    let empty = || vec![0; Self::WORDS].into_boxed_slice();
                    self.0.entry(chunk).or_insert_with(empty)[word] |= new_bits;
                    new += u64::from(new_bits.count_ones());
                }
            }
            at = stop;
        }
        new
    }

    /// Each word of a chunk that has blocks of FROM..TO, with their bits in it.
    fn words(from: u64, to: u64) -> impl Iterator<Item = (usize, u64)> {
        (from / 64..to.div_ceil(64)).map(move |word| {
            let start = word * 64;
            let from_on = u64::MAX << from.saturating_sub(start);
            let up_to = u64::MAX >> (start + 64).saturating_sub(to);
            (usize::try_from(word).unwrap_or(0), from_on & up_to)
        })
    }

    /// Has all of O too.
    fn take(&mut self, o: Seen) {
        // autorewritten
        for (chunk, words) in o.0 {
            match self.0.entry(chunk) {
                Entry::Vacant(free) => {
                    free.insert(words);
                }
                Entry::Occupied(mut ours) => {
                    for (our, word) in ours.get_mut().iter_mut().zip(words) {
                        *our |= word;
                    }
                }
            }
        }
    }

    /// The memory it takes, with some for the map's own of each chunk.
    fn bytes(&self) -> u64 {
        self.0.len() as u64 * (Self::WORDS as u64 * 8 + 64)
    }
}

/// The file being read.
struct File {
    inode: u64,
    size: u64,
    /// The offset up to which its extents cover it without a hole.
    whole_to: u64,
    /// Without holes, reserved space or an inline extent so far.
    solid: bool,
    full: Bytes,
    adds: Bytes,
    list: DefaultHasher,
}

/// The files of the subvolumes that others are made from, or clone from.
#[derive(Default)]
struct Files {
    /// The place of each such subvolume, by its ID: its chain, and where in that.
    walked: HashMap<u64, Place>,
    /// Of each chain, in which each is made from the one before it, how many it has.
    chains: Vec<u32>,
    /// Each inode with its list of extents and a chain: the first and the last of a
    /// row there that all have it, the latest such row.
    kept: HashMap<u64, (u32, u32)>,
    /// Each list of extents with the ID of the live subvolume that has it.
    lists: HashSet<u64>,
}

/// A chain, and a place in it.
type Place = (usize, u32);

impl Files {
    fn of(x: impl Hash) -> u64 {
        let mut h = DefaultHasher::new();
        x.hash(&mut h);
        h.finish()
    }

    /// Whether S gets the inode INODE with the extents LIST without a write.
    fn has(&self, s: &Subject, inode: u64, list: u64) -> bool {
        // autorewritten
        if let Some(base) = s.base
            && let Some((chain, at)) = self.walked.get(&base)
            && let Some((first, last)) = self.kept.get(&Self::of((chain, inode, list)))
            && (first..=last).contains(&at)
        {
            return true;
        }
        s.clone_from
            .is_some_and(|live| self.lists.contains(&Self::of((live, list))))
    }

    /// S, the one walked at AT, has it.
    fn add(&mut self, s: &Subject, (chain, at): Place, inode: u64, list: u64) {
        let kept = self.kept.entry(Self::of((chain, inode, list)));
        let (first, last) = kept.or_insert((at, at));
        if *last + 1 < at {
            *first = at;
        }
        *last = at;
        if s.live {
            self.lists.insert(Self::of((s.id, list)));
        }
    }

    fn bytes(&self) -> u64 {
        // Each entry, and the table's own byte for it.
        self.lists.capacity() as u64 * (8 + 1) + self.kept.capacity() as u64 * (16 + 1)
    }
}

/// The walk through a btrfs's subvolumes, one after the other.
pub(crate) struct Walk<'a> {
    trees: &'a mut dyn Trees,
    seen: Seen,
    files: Files,
    /// The IDs that another's `base` or `clone_from` names.
    sources: HashSet<u64>,
    until: Instant,
    memory: u64,
}

fn key(objectid: u64, ty: u32, offset: u64) -> Key {
    Key {
        objectid,
        ty,
        offset,
    }
}

impl<'a> Walk<'a> {
    /// A walk of ALL that ends at UNTIL, and before it takes MEMORY bytes.
    pub(crate) fn new(
        trees: &'a mut dyn Trees,
        all: &[Subject],
        until: Instant,
        memory: u64,
    ) -> Self {
        // autorewritten
        let sources = all.iter().flat_map(|s| [s.base, s.clone_from]);
        Walk {
            trees,
            seen: Seen::default(),
            files: Files::default(),
            sources: sources.flatten().collect(),
            until,
            memory,
        }
    }

    /// What S holds, after those walked before it; and, where the walk
    /// ended before its end, why: what is counted then is part of it.
    pub(crate) fn subvolume(&mut self, s: &Subject) -> (Held, Option<Stop>) {
        // autorewritten
        let mut held = Held::default();
        let hidden = match self.hidden(s) {
            Ok(hidden) => hidden,
            Err(stop) => return (held, Some(stop)),
        };
        let at = self.enter(s);
        let (until, memory) = (self.until, self.memory);
        let (before, files) = (&self.seen, &mut self.files);
        let mut seen = Seen::default();
        let mut file: Option<File> = None;
        let mut stop = None;
        let mut items = 0u64;
        let (first, last) = (key(ROOT_DIR, 0, 0), key(LAST_INODE, 255, u64::MAX));
        let searched = self.trees.search(s.id, first, last, &mut |k, item| {
            if items % 1024 == 0 {
                let used = before.bytes() + seen.bytes() + files.bytes();
                if Instant::now() >= until {
                    stop = Some(Stop::Time);
                } else if used > memory {
                    stop = Some(Stop::Memory);
                }
                if stop.is_some() {
                    return false;
                }
            }
            items += 1;
            if file.as_ref().is_some_and(|f| f.inode != k.objectid) {
                end(file.take(), s, at, files, &mut held);
            }
            match (k.ty, &mut file) {
                (INODE_ITEM, _) => {
                    let Some(i) = inode(item) else {
                        // Nobody can say what a damaged one is: it may be a file.
                        held.files = true;
                        return true;
                    };
                    let named = i.links > 0;
                    held.files |= named && !i.directory;
                    held.compressed |= i.flags & FLAG_COMPRESS != 0;
                    if named && i.regular && !hidden.contains(&k.objectid) {
                        file = Some(File {
                            inode: k.objectid,
                            size: i.size,
                            whole_to: 0,
                            solid: true,
                            full: Bytes::default(),
                            adds: Bytes::default(),
                            list: DefaultHasher::new(),
                        });
                    }
                }
                (EXTENT_DATA, Some(f)) => extent(f, k.offset, item, before, &mut seen),
                _ => {}
            }
            true
        });
        end(file, s, at, files, &mut held);
        self.seen.take(seen);
        let failed = searched.err().map(|e| match e.kind() {
            io::ErrorKind::NotFound if !s.live => Stop::Gone,
            _ => Stop::Failed(e.to_string()),
        });
        (held, stop.or(failed))
    }

    /// Enters S among those walked, and gives its place there; None: no other needs
    /// its files.
    fn enter(&mut self, s: &Subject) -> Option<Place> {
        if !self.sources.contains(&s.id) {
            return None;
        }
        let Files { walked, chains, .. } = &mut self.files;
        let base = s.base.and_then(|b| walked.get(&b));
        // (Another may have been made from the base before.)
        let next = base.filter(|(chain, at)| chains[*chain] == at + 1);
        let (chain, at) = next.map_or((chains.len(), 0), |(chain, at)| (*chain, at + 1));
        if at == 0 {
            chains.push(0);
        }
        chains[chain] = at + 1;
        walked.insert(s.id, (chain, at));
        Some((chain, at))
    }

    /// The inodes of S that its mount points hide.
    fn hidden(&mut self, s: &Subject) -> Result<HashSet<u64>, Stop> {
        // autorewritten
        let mut hidden = HashSet::new();
        for path in &s.mount_points {
            let mut dirs = match self.lookup(s.id, path)? {
                None | Some(ROOT_DIR) => continue,
                Some(dir) => vec![dir],
            };
            while let Some(dir) = dirs.pop() {
                for (_, inode) in self.entries(s.id, dir)? {
                    if hidden.insert(inode) {
                        dirs.push(inode);
                    }
                }
            }
        }
        Ok(hidden)
    }

    /// The inode at PATH in the tree TREE; None where there is none, or a subvolume.
    fn lookup(&mut self, tree: u64, path: &str) -> Result<Option<u64>, Stop> {
        // autorewritten
        let mut at = ROOT_DIR;
        for name in path.split('/').filter(|n| !n.is_empty()) {
            let mut entries = self.entries(tree, at)?.into_iter();
            let Some((_, inode)) = entries.find(|(n, _)| n == name.as_bytes()) else {
                return Ok(None);
            };
            at = inode;
        }
        Ok(Some(at))
    }

    /// The entries of the directory DIR of the tree TREE, but for subvolumes.
    fn entries(&mut self, tree: u64, dir: u64) -> Result<Vec<(Vec<u8>, u64)>, Stop> {
        // autorewritten
        if Instant::now() >= self.until {
            return Err(Stop::Time);
        }
        let mut entries = Vec::new();
        let (first, last) = (key(dir, DIR_INDEX, 0), key(dir, DIR_INDEX, u64::MAX));
        let searched = self.trees.search(tree, first, last, &mut |_, item| {
            entries.extend(dir_entry(item));
            true
        });
        match searched {
            Ok(()) => Ok(entries),
            Err(e) => Err(Stop::Failed(e.to_string())),
        }
    }
}

/// The N bytes of B from AT on; None where it ends before.
fn bytes_at<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..at + N)?.try_into().ok()
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    bytes_at(b, at).map(u16::from_le_bytes)
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    bytes_at(b, at).map(u32::from_le_bytes)
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    bytes_at(b, at).map(u64::from_le_bytes)
}

/// Of a `btrfs_inode_item`.
struct Inode {
    size: u64,
    links: u32,
    regular: bool,
    directory: bool,
    flags: u64,
}

fn inode(b: &[u8]) -> Option<Inode> {
    let kind = u32_at(b, 52)? & 0o170_000;
    Some(Inode {
        size: u64_at(b, 16)?,
        links: u32_at(b, 40)?,
        regular: kind == 0o100_000,
        directory: kind == 0o040_000,
        flags: u64_at(b, 64)?,
    })
}

/// A `btrfs_dir_item`'s name and inode; None for a subvolume.
fn dir_entry(b: &[u8]) -> Option<(Vec<u8>, u64)> {
    if *b.get(8)? == ROOT_ITEM {
        return None;
    }
    let len = usize::from(u16_at(b, 27)?);
    let name = b.get(30..30 + len)?;
    Some((name.to_vec(), u64_at(b, 0)?))
}

/// Of a `btrfs_file_extent_item`: where its data is on the disk, and what of it the
/// file uses.
struct Extent {
    /// Reserved and never written: it reads as zeros.
    zeros: bool,
    packed: bool,
    /// All of it: its address, its size there, and unpacked.
    start: u64,
    on_disk: u64,
    ram: u64,
    /// The file's part of it, unpacked.
    skip: u64,
    len: u64,
}

impl Extent {
    /// None for one without blocks of its own: inline, a hole (address 0), or damaged.
    fn read(b: &[u8]) -> Option<Extent> {
        // autorewritten
        const INLINE: u8 = 0;
        const PREALLOC: u8 = 2;
        let kind = *b.get(20)?;
        let start = u64_at(b, 21)?;
        if kind == INLINE || start == 0 {
            return None;
        }
        Some(Extent {
            zeros: kind == PREALLOC,
            packed: *b.get(16)? != 0,
            start,
            on_disk: u64_at(b, 29)?,
            ram: u64_at(b, 8)?,
            skip: u64_at(b, 37)?,
            len: u64_at(b, 45)?,
        })
    }

    /// What BLOCKS of its blocks hold, and their share of it on the disk.
    fn bytes(&self, blocks: u64) -> Bytes {
        // autorewritten
        let data = blocks * BLOCK;
        let disk = if self.zeros {
            // Written as zeros: one block for the 128 KiB of a compressed extent.
            data / COMPRESSED_BLOCKS
        } else if self.packed && self.ram > 0 {
            // (A u128: no product of the two fits a u64 for certain.)
            let share = u128::from(self.on_disk) * u128::from(data) / u128::from(self.ram);
            u64::try_from(share).unwrap_or(data).min(data)
        } else {
            data
        };
        Bytes { data, disk }
    }
}

/// The `btrfs_file_extent_item` ITEM of F, at the file's offset AT: into SEEN, what
/// BEFORE hasn't.
fn extent(f: &mut File, at: u64, item: &[u8], before: &Seen, seen: &mut Seen) {
    // autorewritten
    let Some(x) = Extent::read(item) else {
        f.solid = false;
        return;
    };
    f.solid &= !x.zeros && at <= f.whole_to;
    f.whole_to = f.whole_to.max(at.saturating_add(x.len));
    // Up to the file's size: what is past it is no data of it.
    let len = x.len.min(f.size.saturating_sub(at));
    if len == 0 {
        return;
    }
    (at, x.start, x.skip, len, x.packed).hash(&mut f.list);
    let blocks = len.div_ceil(BLOCK);
    f.full.add(x.bytes(blocks));
    let new = if x.packed {
        // Seen as a whole: which part of one is on which block of the disk
        // nobody can say.
        let new = seen.mark(x.start / BLOCK, x.on_disk.div_ceil(BLOCK), before);
        if new > 0 { blocks } else { 0 }
    } else {
        seen.mark(x.start.saturating_add(x.skip) / BLOCK, blocks, before)
    };
    f.adds.add(x.bytes(new));
}

/// The end of a file of S: what it adds to HELD; and to FILES, if S is a source
/// there, walked at AT.
fn end(f: Option<File>, s: &Subject, at: Option<Place>, files: &mut Files, held: &mut Held) {
    // autorewritten
    let Some(f) = f.filter(|f| f.full.data > 0) else {
        return;
    };
    held.full.add(f.full);
    held.adds.add(f.adds);
    let list = f.list.finish();
    if !files.has(s, f.inode, list) {
        held.adds_most.add(f.full);
    }
    if let Some(at) = at {
        files.add(s, at, f.inode, list);
    }
    let whole = f.solid && f.whole_to >= f.size;
    if s.live && whole && f.size > SURE_FROM {
        // The last block isn't whole.
        let over = f.size.next_multiple_of(BLOCK) - f.size;
        held.sure += f.full.data.saturating_sub(over);
    }
}

/// Opens the trees of the btrfs mounted at a path.
pub(crate) type Open = fn(&Path) -> io::Result<Box<dyn Trees>>;

/// What `measure` found.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Measured {
    /// Of each subject, in their order; None for one not measured to its end.
    pub held: Vec<Option<Held>>,
    /// `Held::sure` of the live ones, as far as the walk came: too little
    /// where `why` is set, never too much.
    pub live_sure: u64,
    /// Why not all of them were measured, for a person.
    pub why: Option<String>,
}

/// How long all file systems of a dump may take together.
pub(crate) const LIMIT: Duration = Duration::from_secs(60);
/// The most memory a walk takes: 8 TiB of data's worth of blocks, less where
/// the machine has little free (an eighth of that).
const MEMORY: u64 = 256 << 20;

/// What each of SUBJECTS holds, in that order, of the btrfs mounted at AT:
/// on a thread of its own that gives way to every other, for LEFT at most.
/// A thread that hangs (a disk that doesn't answer) is left behind, as
/// `Sys::statvfs` leaves one, and what came before counts.  FREE: the
/// memory available, where known.
pub(crate) fn measure(
    open: Open,
    at: std::path::PathBuf,
    subjects: Vec<Subject>,
    left: Duration,
    free: Option<u64>,
) -> Measured {
    // autorewritten
    let mut out = Measured {
        held: vec![None; subjects.len()],
        ..Measured::default()
    };
    let late = || format!("it wasn't done after {} seconds", LIMIT.as_secs());
    if left.is_zero() {
        out.why = Some(late());
        return out;
    }
    let end = Instant::now() + left;
    // The walk ends itself a little before it is given up.
    let until = end.checked_sub(left / 30).unwrap_or(end);
    let memory = free.map_or(MEMORY / 4, |f| (f / 8).min(MEMORY));
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("bko-holt-sizes".into())
        .spawn(move || {
            if !cfg!(test) {
                give_way();
            }
            walk_all(open, &at, &subjects, until, memory, &tx);
        });
    if let Err(e) = spawned {
        out.why = Some(format!("no thread to be had: {e}"));
        return out;
    }
    for slot in &mut out.held {
        let left = end.saturating_duration_since(Instant::now());
        // (One that hangs has run out of time too.)
        let hangs = (Held::default(), Some(Stop::Time));
        let (held, stop) = rx.recv_timeout(left).unwrap_or(hangs);
        out.live_sure += held.sure;
        let why = match stop {
            None => {
                *slot = Some(held);
                continue;
            }
            Some(Stop::Gone) => continue,
            Some(Stop::Time) => late(),
            Some(Stop::Memory) => "it would have taken too much memory".into(),
            Some(Stop::Failed(e)) => format!("reading the btrfs's trees failed: {e}"),
        };
        out.why = Some(why);
        break;
    }
    out
}

/// Sends what each of SUBJECTS holds, in their order, and why its walk stopped if it
/// did, to TX; ends at the first stop but for a subvolume that is gone, and when no one
/// listens.
fn walk_all(
    open: Open,
    at: &Path,
    subjects: &[Subject],
    until: Instant,
    memory: u64,
    tx: &std::sync::mpsc::Sender<(Held, Option<Stop>)>,
) {
    // autorewritten
    let mut trees = match open(at) {
        Ok(trees) => trees,
        Err(e) => {
            let _ = tx.send((Held::default(), Some(Stop::Failed(e.to_string()))));
            return;
        }
    };
    let mut walk = Walk::new(&mut *trees, subjects, until, memory);
    for s in subjects {
        let (held, stop) = walk.subvolume(s);
        let goes_on = matches!(stop, None | Some(Stop::Gone));
        if tx.send((held, stop)).is_err() || !goes_on {
            return;
        }
    }
}

// Plain cfgs, not cfg_select!: it needs Rust 1.95, and Haiku's newest is 1.94.1.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    target_endian = "little",
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "riscv64"
    )
))]
mod running {
    use super::{Open, kernel};
    pub(super) use kernel::give_way;

    /// The running system's (`kernel::Mounted`).
    pub(crate) const RUNNING: Option<Open> = Some(|at| Ok(Box::new(kernel::Mounted::open(at)?)));
}
#[cfg(not(all(
    target_os = "linux",
    target_pointer_width = "64",
    target_endian = "little",
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "riscv64"
    )
)))]
mod running {
    use super::Open;

    pub(super) fn give_way() {}

    /// None: `kernel` isn't built for this system.
    pub(crate) const RUNNING: Option<Open> = None;
}
pub(crate) use running::RUNNING;
use running::give_way;

/// The running kernel's: `BTRFS_IOC_TREE_SEARCH_V2` on an open directory of
/// the btrfs.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    target_endian = "little",
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "riscv64"
    )
))]
pub(crate) mod kernel {
    use super::{Key, Trees, u32_at, u64_at};
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::raw::{c_int, c_long, c_uint};
    use std::path::Path;

    #[cfg(target_env = "musl")]
    type IoctlReq = c_int;
    #[cfg(not(target_env = "musl"))]
    type IoctlReq = std::os::raw::c_ulong;

    /// _IOWR(0x94, 17, struct `btrfs_ioctl_search_args_v2`), of 112 bytes.
    #[allow(
        clippy::cast_possible_wrap,
        reason = "musl's request is the same 32 bits as an int"
    )]
    const TREE_SEARCH_V2: IoctlReq = 0xC070_9411_u32 as IoctlReq;
    /// That struct in u64s, and where in it the number of items is.
    const HEAD: usize = 14;
    const NR_ITEMS: usize = 8;
    /// The answers' room after it, in u64s: 1 MiB, more than the largest item.
    const ROOM: usize = 1 << 17;
    const EOVERFLOW: i32 = 75;

    // SAFETY: ioctl(2)'s prototype on glibc and musl (variadic, the request
    // as IoctlReq); setpriority(2)'s and syscall(2)'s.
    unsafe extern "C" {
        fn ioctl(fd: c_int, request: IoctlReq, ...) -> c_int;
        fn setpriority(which: c_int, who: c_uint, prio: c_int) -> c_int;
        fn syscall(number: c_long, ...) -> c_long;
    }

    /// Makes the calling thread give way to all others, for the disk and
    /// the processor.  Where it can't, the walk's time limit is all.
    pub(crate) fn give_way() {
        // autorewritten
        // ioprio_set(IOPRIO_WHO_PROCESS, this thread, IOPRIO_CLASS_IDLE).
        const IOPRIO_SET: c_long = if cfg!(target_arch = "x86_64") {
            251
        } else {
            30
        };
        let (who, idle): (c_int, c_int) = (1, 3 << 13);
        // SAFETY: three ints, no memory of ours; 0 is the calling thread.
        let _ = unsafe { syscall(IOPRIO_SET, who, 0 as c_int, idle) };
        // SAFETY: no memory of ours; PRIO_PROCESS (0) and 0, on Linux the
        // calling thread alone.
        let _ = unsafe { setpriority(0, 0, 19) };
    }

    pub(crate) struct Mounted {
        dir: File,
        /// The ioctl's argument, and the answers after it.
        buf: Vec<u64>,
    }

    impl Mounted {
        /// The btrfs whose directory AT is.
        pub(crate) fn open(at: &Path) -> io::Result<Self> {
            Ok(Mounted {
                dir: File::open(at)?,
                buf: vec![0; HEAD + ROOM],
            })
        }

        /// Has the kernel fill the room with the first items of the tree TREE
        /// from the key FROM to TO; how many these are.
        fn fill(&mut self, tree: u64, from: Key, to: Key) -> io::Result<u64> {
            // autorewritten
            // struct btrfs_ioctl_search_key, and the room's size after it.
            let head: [u64; HEAD] = [
                tree,
                from.objectid,
                to.objectid,
                from.offset,
                to.offset,
                // min_transid and max_transid
                0,
                u64::MAX,
                // min_type and max_type, of 32 bits each
                u64::from(from.ty) | u64::from(to.ty) << 32,
                // nr_items: as many as there is room for
                u64::from(u32::MAX),
                // unused
                0,
                0,
                0,
                0,
                // buf_size
                (ROOM * 8) as u64,
            ];
            loop {
                self.buf[..HEAD].copy_from_slice(&head);
                // SAFETY: buf is aligned to 8 and holds the 112 bytes of
                // struct btrfs_ioctl_search_args_v2 and the buf_size bytes
                // after them, which is all that the kernel writes; it lives
                // for the call.
                let r =
                    unsafe { ioctl(self.dir.as_raw_fd(), TREE_SEARCH_V2, self.buf.as_mut_ptr()) };
                if r == 0 {
                    // The kernel wrote how many there are over nr_items, of 32 bits.
                    return Ok(self.buf[NR_ITEMS] & u64::from(u32::MAX));
                }
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(EOVERFLOW) {
                    return Err(io::Error::other("an item of over 1 MiB"));
                }
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
        }
    }

    impl Trees for Mounted {
        fn search(
            &mut self,
            tree: u64,
            from: Key,
            to: Key,
            each: &mut dyn FnMut(Key, &[u8]) -> bool,
        ) -> io::Result<()> {
            // autorewritten
            let mut next = from;
            loop {
                let found = self.fill(tree, next, to)?;
                let mut answers = bytes(&self.buf[HEAD..]);
                let mut last = None;
                for _ in 0..found {
                    let (key, item, rest) =
                        split_first(answers).ok_or_else(|| io::Error::other("a torn answer"))?;
                    if !each(key, item) {
                        return Ok(());
                    }
                    answers = rest;
                    last = Some(key);
                }
                match last {
                    Some(last) if last < to => next = after(last),
                    _ => return Ok(()),
                }
            }
        }
    }

    /// The first of ANSWERS, its key and what it holds, and those after it;
    /// None where it is torn.
    fn split_first(answers: &[u8]) -> Option<(Key, &[u8], &[u8])> {
        // autorewritten
        // struct btrfs_ioctl_search_header: transid, objectid, offset, type,
        // len.
        let (head, rest) = answers.split_at_checked(32)?;
        let key = Key {
            objectid: u64_at(head, 8)?,
            ty: u32_at(head, 24)?,
            offset: u64_at(head, 16)?,
        };
        let len = usize::try_from(u32_at(head, 28)?).ok()?;
        let (item, rest) = rest.split_at_checked(len)?;
        Some((key, item, rest))
    }

    /// The key right after K.
    fn after(k: Key) -> Key {
        // autorewritten
        let key = |objectid, ty, offset| Key {
            objectid,
            ty,
            offset,
        };
        if k.offset < u64::MAX {
            key(k.objectid, k.ty, k.offset + 1)
        } else if k.ty < 255 {
            key(k.objectid, k.ty + 1, 0)
        } else {
            key(k.objectid + 1, 0, 0)
        }
    }

    /// WORDS as bytes.
    fn bytes(words: &[u64]) -> &[u8] {
        // SAFETY: any byte of a u64 is a u8, whose alignment is 1; the
        // length is the slice's own, and it is borrowed for as long.
        unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), size_of_val(words)) }
    }

    #[cfg(test)]
    mod tests {
        use super::{Key, after, split_first};

        fn key(objectid: u64, ty: u32, offset: u64) -> Key {
            Key {
                objectid,
                ty,
                offset,
            }
        }

        #[test]
        fn a_search_goes_on_at_the_very_next_key() {
            // autorewritten
            const MAX: u64 = u64::MAX;
            for (last, next) in [
                (key(5, 1, 0), key(5, 1, 1)),
                (key(5, 1, MAX - 1), key(5, 1, MAX)),
                (key(5, 1, MAX), key(5, 2, 0)),
                (key(5, 254, MAX), key(5, 255, 0)),
                (key(5, 255, 0), key(5, 255, 1)),
                (key(5, 255, MAX), key(6, 0, 0)),
            ] {
                assert_eq!(after(last), next, "{last:?}");
            }
        }

        /// An item of the key (7, 8, 9), said to be of LEN bytes, as the kernel gives it.
        fn answer(len: u32, item: &[u8]) -> Vec<u8> {
            // autorewritten
            let mut b = Vec::new();
            for field in [u64::MAX, 7, 9] {
                b.extend(field.to_le_bytes());
            }
            for field in [8, len] {
                b.extend(field.to_le_bytes());
            }
            b.extend(item);
            b
        }

        #[test]
        fn answers_are_read_one_after_the_other() {
            let answers = [answer(5, b"first"), answer(0, b""), answer(4, b"last")].concat();
            let mut rest = &answers[..];
            for expected in [&b"first"[..], b"", b"last"] {
                let (k, item, after_it) = split_first(rest).unwrap();
                assert_eq!((k, item), (key(7, 8, 9), expected));
                rest = after_it;
            }
            assert_eq!(rest, b"");
        }

        #[test]
        fn a_torn_answer_is_none() {
            // autorewritten
            let whole = answer(4, b"item");
            assert!(split_first(&whole).is_some());
            // Within its head, and within the item.
            for len in 0..whole.len() {
                assert_eq!(split_first(&whole[..len]), None, "{len} bytes");
            }
            // Longer than all the room there is.
            for len in [5, u32::MAX] {
                assert_eq!(split_first(&answer(len, b"item")), None, "{len}");
            }
        }
    }
}

/// A btrfs for tests: the items of each tree.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default, Clone)]
    pub(crate) struct Fake {
        pub trees: BTreeMap<u64, BTreeMap<Key, Vec<u8>>>,
        /// How long each search takes.
        pub slow: Duration,
    }

    /// An extent of a file.
    #[derive(Clone, Copy)]
    pub(crate) enum X {
        /// (address on the disk, KiB)
        Plain(u64, u64),
        /// (address, KiB there, KiB unpacked, KiB skipped, KiB of it used)
        Packed(u64, u64, u64, u64, u64),
        Hole(u64),
        Reserved(u64, u64),
        Inline(u64),
    }

    const KIB: u64 = 1024;

    impl X {
        /// Its item, and how many KiB of the file it is.
        fn item(self) -> (Vec<u8>, u64) {
            // autorewritten
            // The kind, the compression, the KiB unpacked and used; and, but for
            // an inline one, the address, the KiB there and skipped.
            let (kind, packed, ram, used, place) = match self {
                X::Plain(a, n) => (1, 0, n, n, Some((a, n, 0))),
                X::Packed(a, there, ram, skip, n) => (1, 3, ram, n, Some((a, there, skip))),
                X::Hole(n) => (1, 0, n, n, Some((0, 0, 0))),
                X::Reserved(a, n) => (2, 0, n, n, Some((a, n, 0))),
                X::Inline(n) => (0, 0, n, n, None),
            };
            let mut b = vec![0; 21];
            b[8..16].copy_from_slice(&(ram * KIB).to_le_bytes());
            b[16] = packed;
            b[20] = kind;
            if let Some((address, there, skip)) = place {
                for field in [address, there * KIB, skip * KIB, used * KIB] {
                    b.extend(field.to_le_bytes());
                }
            } else {
                b.extend([b'x'; 60]);
            }
            (b, used)
        }
    }

    impl Trees for Fake {
        fn search(
            &mut self,
            tree: u64,
            from: Key,
            to: Key,
            each: &mut dyn FnMut(Key, &[u8]) -> bool,
        ) -> io::Result<()> {
            // autorewritten
            std::thread::sleep(self.slow);
            let items = self.trees.get(&tree).ok_or(io::ErrorKind::NotFound)?;
            for (key, item) in items.range(from..=to) {
                if !each(*key, item) {
                    break;
                }
            }
            Ok(())
        }
    }

    impl Fake {
        fn put(&mut self, tree: u64, objectid: u64, ty: u32, offset: u64, item: Vec<u8>) {
            let key = Key {
                objectid,
                ty,
                offset,
            };
            self.trees.entry(tree).or_default().insert(key, item);
        }

        pub(crate) fn inode(
            &mut self,
            tree: u64,
            ino: u64,
            size: u64,
            mode: u32,
            links: u32,
            flags: u64,
        ) {
            // autorewritten
            let mut b = vec![0; 160];
            b[16..24].copy_from_slice(&size.to_le_bytes());
            b[40..44].copy_from_slice(&links.to_le_bytes());
            b[52..56].copy_from_slice(&mode.to_le_bytes());
            b[64..72].copy_from_slice(&flags.to_le_bytes());
            self.put(tree, ino, INODE_ITEM, 0, b);
        }

        /// The directory INO of TREE, with FLAGS and ENTRIES (a name, an
        /// inode, whether it is a subvolume instead).
        pub(crate) fn dir(
            &mut self,
            tree: u64,
            ino: u64,
            flags: u64,
            entries: &[(&str, u64, bool)],
        ) -> &mut Self {
            // autorewritten
            self.inode(tree, ino, 0, 0o40_755, 1, flags);
            for (offset, (name, to, subvolume)) in (2..).zip(entries) {
                let mut b = vec![0; 30];
                b[..8].copy_from_slice(&to.to_le_bytes());
                b[8] = if *subvolume { ROOT_ITEM } else { 1 };
                b[27..29].copy_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
                b.extend(name.bytes());
                self.put(tree, ino, DIR_INDEX, offset, b);
            }
            self
        }

        /// The file INO of TREE with EXTENTS one after the other; its size
        /// is theirs, less LESS.
        pub(crate) fn file(&mut self, tree: u64, ino: u64, less: u64, extents: &[X]) -> &mut Self {
            self.named(tree, ino, less, 1, extents)
        }

        /// The same, with LINKS names.
        pub(crate) fn named(
            &mut self,
            tree: u64,
            ino: u64,
            less: u64,
            links: u32,
            extents: &[X],
        ) -> &mut Self {
            // autorewritten
            let mut at = 0;
            for x in extents {
                let (item, used) = x.item();
                self.put(tree, ino, EXTENT_DATA, at, item);
                at += used * KIB;
            }
            self.inode(tree, ino, at - less, 0o100_644, links, 0);
            self
        }
    }

    pub(crate) fn subject(id: u64, live: bool) -> Subject {
        Subject {
            id,
            live,
            seen: true,
            mount_points: vec![],
            base: None,
            clone_from: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{Fake, X, subject};
    use super::*;

    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    const GIB: u64 = 1024 * MIB;
    /// Somewhere on the disk.
    const A: u64 = 64 * MIB;
    /// The live system's subvolume, and two snapshots.
    const LIVE: u64 = 256;
    const SNAP: u64 = 300;
    const NEXT: u64 = 301;
    /// The blocks of a chunk of `Seen`, and the memory it takes.
    const CHUNK: u64 = GIB / BLOCK;
    const CHUNK_BYTES: u64 = 4096 * 8 + 64;

    const fn kib(data: u64, disk: u64) -> Bytes {
        Bytes {
            data: data * KIB,
            disk: disk * KIB,
        }
    }

    fn soon() -> Instant {
        Instant::now() + LIMIT
    }

    /// What each of SUBJECTS holds, all walked to their ends.
    fn walk(f: &Fake, subjects: &[Subject]) -> Vec<Held> {
        let mut f = f.clone();
        let mut w = Walk::new(&mut f, subjects, soon(), MEMORY);
        let whole = |s| {
            let (held, stop) = w.subvolume(s);
            assert_eq!(stop, None);
            held
        };
        subjects.iter().map(whole).collect()
    }

    fn live(f: &Fake) -> Held {
        walk(f, &[subject(LIVE, true)])[0]
    }

    /// A live system of one file.
    fn live_file(less: u64, extents: &[X]) -> Held {
        live(Fake::default().file(LIVE, 257, less, extents))
    }

    /// A snapshot made from BASE that clones from `CLONE_FROM`.
    fn snapshot(id: u64, base: Option<u64>, clone_from: Option<u64>) -> Subject {
        Subject {
            base,
            clone_from,
            ..subject(id, false)
        }
    }

    /// COUNT files in the live system, each of 128 KiB in a chunk of its own, of
    /// two items; and a snapshot with one of 1 MiB.
    fn many(count: u64) -> Fake {
        let mut f = Fake::default();
        for i in 0..count {
            f.file(LIVE, 300 + i, 0, &[X::Plain(A + i * GIB, 128)]);
        }
        f.file(SNAP, 257, 0, &[X::Plain(A, 1024)]);
        f
    }

    /// Trees that note what is asked of them, and can fail after their items.
    #[derive(Default)]
    struct Spy {
        fake: Fake,
        searches: Vec<(u64, Key, Key)>,
        /// How many items the last search gave.
        given: usize,
        fails: Option<io::ErrorKind>,
        /// After its first item a search waits until then.
        waits: Option<Instant>,
    }

    impl Trees for Spy {
        fn search(
            &mut self,
            tree: u64,
            from: Key,
            to: Key,
            each: &mut dyn FnMut(Key, &[u8]) -> bool,
        ) -> io::Result<()> {
            // autorewritten
            self.searches.push((tree, from, to));
            self.given = 0;
            self.fake.search(tree, from, to, &mut |key, item| {
                if self.given == 1
                    && let Some(until) = self.waits
                {
                    std::thread::sleep(until.saturating_duration_since(Instant::now()));
                }
                self.given += 1;
                each(key, item)
            })?;
            self.fails.map_or(Ok(()), |kind| Err(kind.into()))
        }
    }

    // The blocks seen.

    /// Whether S has the block AT.
    fn has(s: &Seen, at: u64) -> bool {
        Seen::default().mark(at, 1, s) == 0
    }

    #[test]
    fn a_mark_is_of_exactly_its_blocks_at_every_edge_of_a_word_and_a_chunk() {
        // autorewritten
        let edges = [1, 63, 64, 65, 128, CHUNK - 1, CHUNK, CHUNK + 1];
        for first in edges.into_iter().chain([0, 2 * CHUNK - 64]) {
            for count in edges.into_iter().chain([2, 2 * CHUNK + 1]) {
                let mut s = Seen::default();
                assert_eq!(s.mark(first, count, &Seen::default()), count);
                let end = first + count;
                let inside = [first, first + count / 2, end - 1];
                assert!(inside.iter().all(|&b| has(&s, b)), "{first} {count}");
                assert!(!has(&s, end), "{first} {count}");
                assert!(first == 0 || !has(&s, first - 1), "{first} {count}");
                // No other block of the chunks around has a bit either.
                let all = Seen::default().mark(0, 5 * CHUNK, &s);
                assert_eq!(all, 5 * CHUNK - count, "{first} {count}");
            }
        }
    }

    #[test]
    fn a_mark_counts_and_keeps_only_what_the_ones_before_hadnt() {
        // autorewritten
        let none = Seen::default();
        let mut before = Seen::default();
        before.mark(10, 20, &none);
        before.mark(CHUNK - 5, 10, &none);
        let mut s = Seen::default();
        assert_eq!(s.mark(0, 40, &before), 20);
        // More of the same word leaves it what it has.
        assert_eq!(s.mark(50, 5, &before), 5);
        assert!(has(&s, 9) && !has(&s, 10) && !has(&s, 29) && has(&s, 30));
        // What S itself has counts again.
        assert_eq!(s.mark(0, 40, &before), 20);
        assert_eq!(s.mark(CHUNK - 10, 20, &before), 10);
        assert_eq!(s.mark(5, 0, &none), 0);
    }

    #[test]
    fn seen_takes_memory_only_for_the_chunks_with_something_new() {
        let mut before = Seen::default();
        assert_eq!(before.bytes(), 0);
        before.mark(CHUNK - 1, 2, &Seen::default());
        assert_eq!(before.bytes(), 2 * CHUNK_BYTES);
        let mut s = Seen::default();
        s.mark(CHUNK - 1, 2, &before);
        s.mark(7 * CHUNK, 0, &before);
        assert_eq!(s.bytes(), 0);
    }

    #[test]
    fn seen_takes_all_of_another() {
        let none = Seen::default();
        let (mut a, mut b) = (Seen::default(), Seen::default());
        a.mark(0, 10, &none);
        b.mark(5, 10, &none);
        b.mark(3 * CHUNK, 7, &none);
        a.take(b);
        assert_eq!(Seen::default().mark(0, 4 * CHUNK, &a), 4 * CHUNK - 15 - 7);
        assert_eq!(a.bytes(), 2 * CHUNK_BYTES);
    }

    // What a snapshot gets without a write.

    #[test]
    fn a_base_has_an_inode_from_its_first_subvolume_to_its_last() {
        // autorewritten
        let mut f = Fake::default();
        f.dir(300, 256, 0, &[]).dir(304, 256, 0, &[]);
        for id in [301, 302, 303, 400, 401, 402, 403, 404] {
            f.file(id, 257, 0, &[X::Plain(A, 1024)]);
        }
        let bases = (300..305).map(|id| subject(id, false));
        let made = (0..5).map(|i| snapshot(400 + i, Some(300 + i), None));
        let all: Vec<Subject> = bases.chain(made).collect();
        let written: Vec<_> = walk(&f, &all).iter().map(|h| h.adds_most.data).collect();
        assert_eq!(written[5..], [MIB, 0, 0, 0, MIB]);
    }

    /// Between two that have it, a base that lost it doesn't, whether it is of another
    /// chain or of theirs.
    #[test]
    fn a_base_between_two_with_an_inode_may_not_have_it() {
        let mut f = Fake::default();
        let has = [300, 301, 303, 304, 305, 307, 308, 309];
        for id in has {
            f.file(id, 257, 0, &[X::Plain(A, 1024)]);
        }
        f.dir(302, 256, 0, &[]).dir(306, 256, 0, &[]);
        let all = [
            subject(300, true),
            snapshot(301, Some(300), None),
            snapshot(302, Some(300), None),
            snapshot(303, Some(301), None),
            snapshot(304, Some(303), None),
            snapshot(305, Some(302), None),
            snapshot(306, Some(304), None),
            snapshot(307, Some(306), None),
            snapshot(308, Some(307), None),
            snapshot(309, Some(306), None),
        ];
        let written: Vec<_> = walk(&f, &all).iter().map(|h| h.adds_most.data).collect();
        assert_eq!(written, [MIB, 0, 0, 0, 0, MIB, 0, MIB, 0, MIB]);
    }

    #[test]
    fn a_clone_is_of_the_files_of_the_one_it_names_if_that_is_live() {
        // autorewritten
        let (a, b) = (X::Plain(A, 1024), X::Plain(A + MIB, 512));
        let mut f = Fake::default();
        f.file(LIVE, 257, 0, &[a])
            .file(SNAP, 258, 0, &[b])
            .file(NEXT, 300, 0, &[a])
            .file(NEXT, 301, 0, &[b]);
        for (source, most) in [(LIVE, 512), (SNAP, 1536)] {
            let h = walk(
                &f,
                &[
                    subject(LIVE, true),
                    subject(SNAP, false),
                    snapshot(NEXT, None, Some(source)),
                ],
            )[2];
            assert_eq!(h.adds_most, kib(most, most), "from {source}");
        }
    }

    // The items.

    /// `Fake` builds its items with the same constants, so it hides a wrong one.
    #[test]
    fn the_numbers_are_those_of_the_kernels_btrfs_tree_h() {
        assert_eq!((INODE_ITEM, DIR_INDEX, EXTENT_DATA), (1, 96, 108));
        assert_eq!((ROOT_ITEM, TOP_LEVEL, FLAG_COMPRESS), (132, 5, 0x800));
    }

    #[test]
    fn an_inode_is_read_whole_or_not_at_all() {
        // autorewritten
        let mut f = Fake::default();
        f.inode(LIVE, 257, 12345, 0o100_644, 3, 0x1234);
        f.inode(LIVE, 258, 0, 0o040_755, 1, 0);
        // (A socket's type has a regular file's bit.)
        f.inode(LIVE, 259, 0, 0o140_755, 1, 0);
        let items: Vec<&Vec<u8>> = f.trees[&LIVE].values().collect();
        let i = inode(items[0]).unwrap();
        assert_eq!((i.size, i.links, i.flags), (12345, 3, 0x1234));
        let kinds = |b: &[u8]| inode(b).map(|i| (i.regular, i.directory));
        assert_eq!(kinds(items[0]), Some((true, false)));
        assert_eq!(kinds(items[1]), Some((false, true)));
        assert_eq!(kinds(items[2]), Some((false, false)));
        assert!(inode(&items[0][..72]).is_some());
        assert!((0..72).all(|len| inode(&items[0][..len]).is_none()));
    }

    #[test]
    fn a_directory_entry_is_a_name_and_an_inode_but_for_a_subvolume() {
        // autorewritten
        let mut f = Fake::default();
        f.dir(
            LIVE,
            256,
            0,
            &[("name", 0x0102_0304, false), ("sub", 5, true)],
        );
        let items: Vec<&Vec<u8>> = f.trees[&LIVE].values().skip(1).collect();
        assert_eq!(dir_entry(items[0]), Some((b"name".to_vec(), 0x0102_0304)));
        assert_eq!(dir_entry(items[1]), None);
        assert!((0..34).all(|len| dir_entry(&items[0][..len]).is_none()));
        // What follows the name (an attribute's value) isn't of it.
        let longer = [items[0], &b"more"[..]].concat();
        assert_eq!(dir_entry(&longer), dir_entry(items[0]));
    }

    // What a file counts.

    #[test]
    fn a_file_counts_up_to_its_size_in_whole_blocks_and_is_sure_to_the_byte() {
        // autorewritten
        let h = live_file(1000, &[X::Plain(A, 100)]);
        let all = kib(100, 100);
        assert_eq!((h.full, h.adds, h.adds_most), (all, all, all));
        assert_eq!(h.sure, 100 * KIB - 1000);
        assert!(h.files && !h.compressed);
        // What the extent holds past the file's end is no data of it, nor is a
        // whole extent there.
        for extents in [
            &[X::Plain(A, 200)][..],
            &[X::Plain(A, 160), X::Plain(A + MIB, 40)],
        ] {
            let h = live_file(40 * KIB, extents);
            assert_eq!(
                (h.full, h.adds, h.sure),
                (kib(160, 160), kib(160, 160), 160 * KIB)
            );
        }
    }

    #[test]
    fn only_a_file_over_64_kib_is_sure() {
        assert_eq!(live_file(0, &[X::Plain(A, 64)]).full, kib(64, 64));
        assert_eq!(live_file(0, &[X::Plain(A, 64)]).sure, 0);
        assert_eq!(live_file(4095, &[X::Plain(A, 68)]).sure, 64 * KIB + 1);
    }

    #[test]
    fn a_file_with_a_hole_reserved_space_or_inline_data_isnt_sure() {
        // autorewritten
        let (a, b) = (X::Plain(A, 100), X::Plain(A + MIB, 100));
        for (what, extents, full) in [
            ("a hole", [a, X::Hole(4096), b], kib(200, 200)),
            // Reserved, it comes back as zeros, which compress well.
            (
                "reserved",
                [a, X::Reserved(A + GIB, 4096), b],
                kib(4296, 328),
            ),
            ("inline", [a, X::Inline(4), b], kib(200, 200)),
        ] {
            let h = live_file(0, &extents);
            assert_eq!((h.full, h.adds, h.sure), (full, full, 0), "{what}");
        }
    }

    #[test]
    fn a_hole_without_an_item_is_one() {
        // autorewritten
        // (`no_holes`: the extents leave one, wherever it is.)
        let (a, b, hole) = (X::Plain(A, 100), X::Plain(A + MIB, 100), X::Hole(8));
        for (extents, hole_at, full) in [
            ([hole, a, b], 0, 200),
            ([a, hole, b], 100, 200),
            ([a, b, hole], 200, 200),
        ] {
            let mut f = Fake::default();
            f.file(LIVE, 257, 0, &extents);
            let items = f.trees.get_mut(&LIVE).unwrap();
            items.retain(|k, _| k.ty != EXTENT_DATA || k.offset != hole_at * KIB);
            let h = live(&f);
            assert_eq!((h.full, h.sure), (kib(full, full), 0), "at {hole_at}");
        }
    }

    #[test]
    fn a_damaged_extent_counts_nothing_and_makes_its_file_unsure() {
        // autorewritten
        for (len, counted) in [
            (0, false),
            (20, false),
            (21, false),
            (52, false),
            (53, true),
        ] {
            let mut f = Fake::default();
            f.file(LIVE, 257, 0, &[X::Plain(A, 100), X::Plain(A + MIB, 100)]);
            let items = f.trees.get_mut(&LIVE).unwrap();
            items.last_entry().unwrap().get_mut().truncate(len);
            let h = live(&f);
            let n = if counted { 200 } else { 100 };
            assert_eq!(h.full, kib(n, n), "{len} bytes");
            assert_eq!(h.sure, if counted { 200 * KIB } else { 0 }, "{len} bytes");
        }
    }

    #[test]
    fn a_damaged_inode_may_be_a_file_but_counts_nothing() {
        // autorewritten
        let mut f = Fake::default();
        f.file(LIVE, 257, 0, &[X::Plain(A, 100)]);
        let items = f.trees.get_mut(&LIVE).unwrap();
        items.first_entry().unwrap().get_mut().truncate(71);
        let only_files = Held {
            files: true,
            ..Held::default()
        };
        assert_eq!(live(&f), only_files);
    }

    /// A file's extents don't overlap; if they did, this is what comes of it, though
    /// `sure` is then more than the file's 200 KiB.
    #[test]
    fn an_extent_within_the_one_before_leaves_no_hole_after_it() {
        // autorewritten
        let mut f = Fake::default();
        let (a, b) = (X::Plain(A, 100), X::Plain(A + MIB, 100));
        f.file(LIVE, 257, 4 * KIB, &[a, b, X::Plain(A + 2 * MIB, 4)]);
        // The last one, to within the first.
        let items = f.trees.get_mut(&LIVE).unwrap();
        let (last, item) = items.pop_last().unwrap();
        let offset = 4 * KIB;
        items.insert(Key { offset, ..last }, item);
        assert_eq!(live(&f).sure, 204 * KIB);
    }

    #[test]
    fn a_hard_link_counts_once_and_a_deleted_file_not_at_all() {
        // autorewritten
        let mut f = Fake::default();
        f.named(LIVE, 257, 0, 3, &[X::Plain(A, 1024)]).named(
            LIVE,
            258,
            0,
            0,
            &[X::Plain(A + MIB, 1024)],
        );
        let h = live(&f);
        assert_eq!((h.full, h.sure), (kib(1024, 1024), MIB));
    }

    #[test]
    fn extents_count_only_for_a_regular_file() {
        let mut f = Fake::default();
        f.file(LIVE, 257, 0, &[X::Plain(A, 100)])
            .file(LIVE, 258, 0, &[X::Plain(A + MIB, 100)]);
        f.inode(LIVE, 258, 100 * KIB, 0o120_777, 1, 0);
        assert_eq!(live(&f).full, kib(100, 100));
    }

    /// Small files are in the metadata and a link has no data: no bytes, and yet
    /// something to lose.
    #[test]
    fn whatever_isnt_a_directory_is_told_from_an_empty_subvolume() {
        // autorewritten
        let mut empty = Fake::default();
        // (The inode 258 comes between two directories.)
        empty
            .dir(LIVE, 256, 0, &[("a", 257, false), ("home", 300, true)])
            .dir(LIVE, 257, 0, &[])
            .dir(LIVE, 259, 0, &[]);
        assert_eq!(live(&empty), Held::default());
        let mut small = empty.clone();
        small.file(LIVE, 258, 0, &[X::Inline(1)]);
        assert_eq!((live(&small).full.data, live(&small).files), (0, true));
        for (what, mode, links, files) in [
            ("a link", 0o120_777, 1, true),
            ("a fifo", 0o010_644, 1, true),
            ("a deleted file", 0o100_600, 0, false),
        ] {
            let mut f = empty.clone();
            f.inode(LIVE, 258, 9, mode, links, 0);
            let h = live(&f);
            assert_eq!((h.full.data, h.files), (0, files), "{what}");
        }
    }

    #[test]
    fn a_mark_for_compression_is_told_from_the_other_flags() {
        for (flags, compressed) in [(FLAG_COMPRESS, true), (!FLAG_COMPRESS, false)] {
            let mut f = Fake::default();
            f.dir(LIVE, 256, flags, &[]).dir(LIVE, 257, 0, &[]);
            assert_eq!(live(&f).compressed, compressed);
        }
    }

    #[test]
    fn a_compressed_extent_takes_its_share_of_the_disk() {
        // autorewritten
        for (x, all) in [
            (X::Packed(A, 32, 128, 0, 128), kib(128, 32)),
            (X::Packed(A, 32, 128, 64, 64), kib(64, 16)),
            // Never more than the data, nor of a size that isn't known.
            (X::Packed(A, 256, 128, 0, 128), kib(128, 128)),
            (X::Packed(A, 32, 0, 0, 128), kib(128, 128)),
            // A product that no u64 holds.
            (
                X::Packed(A, 8 * MIB, 16 * MIB, 0, 8 * MIB),
                kib(8 * MIB, 4 * MIB),
            ),
        ] {
            let h = live_file(0, &[x]);
            assert_eq!((h.full, h.adds), (all, all));
        }
        // Where nothing compresses, it takes its data's size.
        let h = live_file(0, &[X::Packed(A, 32, 128, 0, 128)]);
        assert_eq!(h.sure, 128 * KIB);
    }

    // What subvolumes share.

    #[test]
    fn files_of_one_subvolume_that_share_an_extent_count_in_full() {
        // autorewritten
        let mut f = Fake::default();
        f.file(LIVE, 257, 0, &[X::Plain(A, 1024)])
            .file(LIVE, 258, 0, &[X::Plain(A, 1024)])
            .file(LIVE, 259, 0, &[X::Plain(A + 512 * KIB, 512)])
            .file(LIVE, 260, 0, &[X::Packed(A + GIB, 32, 128, 0, 64)])
            .file(LIVE, 261, 0, &[X::Packed(A + GIB, 32, 128, 64, 64)]);
        let h = live(&f);
        let all = kib(2560 + 128, 2560 + 32);
        assert_eq!((h.full, h.adds, h.adds_most), (all, all, all));
        // (The last two are too small to be sure.)
        assert_eq!(h.sure, 2560 * KIB);
    }

    #[test]
    fn a_subvolume_adds_the_blocks_that_none_before_it_had() {
        // autorewritten
        let mut f = Fake::default();
        f.file(LIVE, 257, 0, &[X::Plain(A, 1024)]).file(
            LIVE,
            258,
            0,
            &[X::Packed(A + GIB, 32, 128, 0, 128)],
        );
        let subjects = [subject(LIVE, true), subject(SNAP, false)];
        for (what, x, adds) in [
            ("the same", X::Plain(A, 1024), kib(0, 0)),
            ("half of it", X::Plain(A + 512 * KIB, 1024), kib(512, 512)),
            ("one before it", X::Plain(A - 4 * KIB, 8), kib(4, 4)),
            // A compressed one is new or not as a whole.
            ("packed", X::Packed(A + GIB, 32, 128, 64, 64), kib(0, 0)),
            (
                "packed, in part",
                X::Packed(A + GIB + 28 * KIB, 8, 128, 0, 128),
                kib(128, 8),
            ),
        ] {
            let mut f = f.clone();
            f.file(SNAP, 300, 0, &[x]);
            assert_eq!(walk(&f, &subjects)[1].adds, adds, "{what}");
        }
        // A live one is as sure of what it shares.
        f.file(SNAP, 300, 0, &[X::Plain(A, 1024)]);
        let h = walk(&f, &[subject(LIVE, true), subject(SNAP, true)])[1];
        assert_eq!((h.adds, h.sure), (kib(0, 0), MIB));
    }

    /// A plain extent's blocks are those it skips to; a compressed one's are all.
    #[test]
    fn what_is_skipped_of_an_extent_is_seen_only_of_a_compressed_one() {
        // autorewritten
        let adds_of_the_first_half = |packed: u8| {
            let mut f = Fake::default();
            f.file(LIVE, 257, 0, &[X::Packed(A, 128, 128, 64, 64)]);
            let items = f.trees.get_mut(&LIVE).unwrap();
            items.last_entry().unwrap().get_mut()[16] = packed;
            f.file(SNAP, 257, 0, &[X::Plain(A, 64)]);
            walk(&f, &[subject(LIVE, true), subject(SNAP, false)])[1].adds
        };
        assert_eq!(adds_of_the_first_half(0), kib(64, 64));
        assert_eq!(adds_of_the_first_half(1), kib(0, 0));
    }

    #[test]
    fn a_snapshot_writes_whole_what_neither_its_base_nor_its_clone_source_has() {
        // autorewritten
        let mut f = Fake::default();
        f.file(LIVE, 257, 0, &[X::Plain(A, 1024)])
            .file(LIVE, 259, 0, &[X::Plain(A + 512 * KIB, 512)])
            // The same file, one that another inode of the live one has, and one
            // only here.
            .file(SNAP, 257, 0, &[X::Plain(A, 1024)])
            .file(SNAP, 270, 0, &[X::Plain(A + 512 * KIB, 512)])
            .file(SNAP, 300, 0, &[X::Plain(A + 8 * MIB, 256)]);
        for (base, clone_from, most) in [
            (None, None, 1792),
            (Some(LIVE), None, 768),
            (None, Some(LIVE), 256),
            (Some(LIVE), Some(LIVE), 256),
            (Some(999), Some(999), 1792),
        ] {
            let h = walk(&f, &[subject(LIVE, true), snapshot(SNAP, base, clone_from)])[1];
            assert_eq!(h.full, kib(1792, 1792));
            assert_eq!(h.adds, kib(256, 256));
            assert_eq!(h.adds_most, kib(most, most), "{base:?} {clone_from:?}");
            // Nothing of a snapshot is the live system's.
            assert_eq!(h.sure, 0);
        }
    }

    #[test]
    fn a_snapshot_gets_from_its_base_what_that_one_has_and_no_other() {
        // autorewritten
        let mut f = Fake::default();
        f.file(LIVE, 257, 0, &[X::Plain(A, 1024)])
            .file(SNAP, 259, 0, &[X::Plain(A + 16 * MIB, 512)])
            .file(NEXT, 259, 0, &[X::Plain(A + 16 * MIB, 512)]);
        for (base, most) in [(SNAP, 0), (LIVE, 512)] {
            let h = walk(
                &f,
                &[
                    subject(LIVE, true),
                    snapshot(SNAP, Some(LIVE), None),
                    snapshot(NEXT, Some(base), None),
                ],
            )[2];
            assert_eq!((h.full, h.adds), (kib(512, 512), kib(0, 0)));
            assert_eq!(h.adds_most, kib(most, most), "from {base}");
        }
    }

    #[test]
    fn a_file_is_the_same_only_with_the_same_extents() {
        // autorewritten
        let base = [X::Packed(A, 64, 128, 32, 64), X::Plain(A + MIB, 64)];
        let [packed, plain] = base;
        let mut f = Fake::default();
        f.file(LIVE, 257, 0, &base);
        let subjects = [subject(LIVE, true), snapshot(SNAP, Some(LIVE), Some(LIVE))];
        let same = |less, extents: &[X]| {
            let mut f = f.clone();
            f.file(SNAP, 257, less, extents);
            walk(&f, &subjects)[1].adds_most == Bytes::default()
        };
        assert!(same(0, &base));
        let past_the_end = X::Plain(A + GIB, 4);
        assert!(same(4 * KIB, &[packed, plain, past_the_end]));
        for (what, less, extents) in [
            (
                "address",
                0,
                vec![X::Packed(A + 4 * KIB, 64, 128, 32, 64), plain],
            ),
            ("skipped", 0, vec![X::Packed(A, 64, 128, 36, 64), plain]),
            ("length", 1, base.to_vec()),
            ("offset", 0, vec![packed, X::Hole(4), plain]),
            ("order", 0, vec![plain, packed]),
            ("one less", 0, vec![packed]),
        ] {
            assert!(!same(less, &extents), "{what}");
        }
        // Compressed or not, all else the same.
        f.file(LIVE, 257, 0, &[X::Packed(A, 64, 64, 0, 64)]);
        f.file(SNAP, 257, 0, &[X::Plain(A, 64)]);
        assert_eq!(walk(&f, &subjects)[1].adds_most, kib(64, 64));
    }

    // What a mount hides.

    /// srv/data/{b, sub/c}, and a file "a" beside srv, each file of 1 MiB.
    fn with_directories() -> Fake {
        // autorewritten
        let mut f = Fake::default();
        f.dir(LIVE, 256, 0, &[("srv", 260, false), ("a", 257, false)])
            .dir(LIVE, 260, 0, &[("data", 261, false), ("home", 256, true)])
            .dir(LIVE, 261, 0, &[("b", 262, false), ("sub", 263, false)])
            .dir(LIVE, 263, 0, &[("c", 264, false)])
            .file(LIVE, 257, 0, &[X::Plain(A, 1024)])
            .file(LIVE, 262, 0, &[X::Plain(A + MIB, 1024)])
            .file(LIVE, 264, 0, &[X::Plain(A + 2 * MIB, 1024)]);
        f
    }

    fn mounted_on(mount_points: &[&str]) -> Subject {
        Subject {
            mount_points: mount_points.iter().map(ToString::to_string).collect(),
            ..subject(LIVE, true)
        }
    }

    #[test]
    fn what_a_mount_hides_isnt_counted() {
        // autorewritten
        for (mount_points, mib) in [
            (&[][..], 3),
            (&["srv/data"], 1),
            (&["/srv//data/"], 1),
            (&["srv"], 1),
            (&["srv/data/sub"], 2),
            (&["gone/away", "srv/data/sub"], 2),
            (&["srv/data/sub", "srv"], 1),
            // Another subvolume there, which has its own.
            (&["srv/home"], 3),
            // The root itself hides nothing.
            (&["/"], 3),
            (&[""], 3),
        ] {
            let h = walk(&with_directories(), &[mounted_on(mount_points)])[0];
            let all = kib(mib * 1024, mib * 1024);
            assert_eq!((h.full, h.sure), (all, all.data), "{mount_points:?}");
            assert!(h.files);
        }
    }

    #[test]
    fn a_walk_reads_the_hidden_directories_then_each_item_once() {
        // autorewritten
        let mut spy = Spy {
            fake: with_directories(),
            ..Spy::default()
        };
        let s = mounted_on(&["srv/data", "gone/away"]);
        let stop = Walk::new(&mut spy, &[], soon(), MEMORY).subvolume(&s).1;
        assert_eq!(stop, None);
        let (all, dirs) = spy.searches.split_last().unwrap();
        let key = |objectid, ty, offset| Key {
            objectid,
            ty,
            offset,
        };
        let last = key(u64::MAX - 255, 255, u64::MAX);
        assert_eq!(*all, (LIVE, key(256, 0, 0), last));
        // The way there, what is below it (the last found first), and as far
        // as the other goes.
        let of = |dir| (LIVE, key(dir, 96, 0), key(dir, 96, u64::MAX));
        assert_eq!(dirs, [256, 260, 261, 263, 264, 262, 256].map(of));
    }

    // Where a walk ends.

    /// What a walk of 2000 files came to in TIME with MEMORY, why it ended, and how many
    /// of their 4000 items it was given.  WAITS: after the first until TIME is over.
    fn cut(time: Duration, waits: bool, memory: u64) -> (Held, Option<Stop>, usize) {
        let mut spy = Spy {
            fake: many(2000),
            ..Spy::default()
        };
        let until = Instant::now() + time;
        spy.waits = waits.then_some(until);
        let (held, stop) = Walk::new(&mut spy, &[], until, memory).subvolume(&subject(LIVE, true));
        (held, stop, spy.given)
    }

    #[test]
    fn a_walk_looks_at_its_memory_before_each_1024th_item() {
        // autorewritten
        // 512 files, each with a chunk, are the first 1024 items.
        let limit = 512 * CHUNK_BYTES;
        for (memory, stop, given) in [
            (0, Some(Stop::Memory), 1025),
            (limit - 1, Some(Stop::Memory), 1025),
            (limit, Some(Stop::Memory), 2049),
            (2 * limit, Some(Stop::Memory), 3073),
            (4 * limit, None, 4000),
        ] {
            let (held, why, items) = cut(LIMIT, false, memory);
            assert_eq!((why, items), (stop, given), "{memory}");
            // What it came to counts, the file it was at too.
            let files = given as u64 / 2;
            assert_eq!(held.full, kib(files * 128, files * 128));
            assert_eq!(held.sure, files * 128 * KIB);
        }
    }

    #[test]
    fn a_walk_looks_at_its_time_first() {
        // autorewritten
        let none = cut(Duration::ZERO, false, MEMORY);
        assert_eq!(none, (Held::default(), Some(Stop::Time), 1));
        // Time and memory are both over at the second look.  A busy machine may come
        // to the first too late: then again, with more time.
        let (held, stop, given) = [100, 1000, 15_000]
            .into_iter()
            .map(|ms| cut(Duration::from_millis(ms), true, 0))
            .find(|(.., given)| *given > 1)
            .expect("the first look within 15 s");
        assert_eq!((stop, given), (Some(Stop::Time), 1025));
        assert_eq!(held.full, kib(512 * 128, 512 * 128));
    }

    #[test]
    fn a_walk_out_of_time_searches_no_directory() {
        let mut spy = Spy {
            fake: with_directories(),
            ..Spy::default()
        };
        let answer =
            Walk::new(&mut spy, &[], Instant::now(), MEMORY).subvolume(&mounted_on(&["srv"]));
        assert_eq!(answer, (Held::default(), Some(Stop::Time)));
        assert_eq!(spy.searches, []);
    }

    #[test]
    fn the_blocks_of_earlier_subvolumes_are_memory_too() {
        // autorewritten
        let mut f = many(3);
        for (memory, stop) in [
            (3 * CHUNK_BYTES, None),
            (3 * CHUNK_BYTES - 1, Some(Stop::Memory)),
        ] {
            let mut w = Walk::new(&mut f, &[], soon(), memory);
            assert_eq!(w.subvolume(&subject(LIVE, true)).1, None);
            assert_eq!(w.subvolume(&subject(SNAP, false)).1, stop);
        }
    }

    #[test]
    fn the_files_kept_for_others_are_memory_too() {
        // autorewritten
        let mut f = Fake::default();
        for i in 0..4 {
            f.file(LIVE, 300 + i, 0, &[X::Plain(A + i * MIB, 1024)]);
        }
        f.file(SNAP, 257, 0, &[X::Plain(A, 1024)]);
        // A table of four has room for more, and it is the room that counts: in one
        // 16 bytes for each, in the other 8, and the table's own byte.
        let room = HashSet::from([0u64, 1, 2, 3]).capacity() as u64;
        assert!(room > 4);
        for (live, base, clone_from, kept) in [
            (true, Some(LIVE), None, room * (17 + 9)),
            (true, None, Some(LIVE), room * (17 + 9)),
            // Nothing is cloned from one that isn't live.
            (false, Some(LIVE), None, room * 17),
            // Nobody's source: they aren't kept.
            (true, None, None, 0),
        ] {
            let all = [subject(LIVE, live), snapshot(SNAP, base, clone_from)];
            let enough = CHUNK_BYTES + kept;
            for (memory, stop) in [(enough, None), (enough - 1, Some(Stop::Memory))] {
                let mut w = Walk::new(&mut f, &all, soon(), memory);
                assert_eq!(w.subvolume(&all[0]).1, None);
                let why = w.subvolume(&all[1]).1;
                assert_eq!(why, stop, "{live} {base:?} {clone_from:?}");
            }
        }
    }

    #[test]
    fn a_file_without_data_isnt_kept_for_others() {
        let mut f = Fake::default();
        f.file(LIVE, 257, 0, &[X::Inline(1)])
            .file(LIVE, 258, 0, &[X::Hole(1024)])
            .file(SNAP, 257, 0, &[X::Inline(1)]);
        let all = [subject(LIVE, true), snapshot(SNAP, Some(LIVE), Some(LIVE))];
        let mut w = Walk::new(&mut f, &all, soon(), 0);
        assert_eq!(all.each_ref().map(|s| w.subvolume(s).1), [None, None]);
    }

    #[test]
    fn a_failed_search_ends_the_walk_but_a_snapshot_may_be_gone() {
        // autorewritten
        use io::ErrorKind::{NotFound, PermissionDenied};
        let failed = |why: &str| Some(Stop::Failed(why.into()));
        for (kind, live, stop) in [
            (NotFound, false, Some(Stop::Gone)),
            (NotFound, true, failed("entity not found")),
            (PermissionDenied, false, failed("permission denied")),
        ] {
            let mut spy = Spy {
                fake: many(1),
                fails: Some(kind),
                ..Spy::default()
            };
            let mut w = Walk::new(&mut spy, &[], soon(), MEMORY);
            let (held, why) = w.subvolume(&subject(LIVE, live));
            // What came before it failed counts.
            assert_eq!((held.full, why), (kib(128, 128), stop));
            let hidden = Subject {
                live,
                ..mounted_on(&["srv"])
            };
            let why = w.subvolume(&hidden);
            assert_eq!(
                why,
                (Held::default(), failed(&io::Error::from(kind).to_string()))
            );
        }
    }

    // All of it, on its thread.

    /// The live system of `many`, a snapshot that is gone, and one that isn't.
    fn three() -> Vec<Subject> {
        vec![
            subject(LIVE, true),
            subject(299, false),
            subject(SNAP, false),
        ]
    }

    const OF_4000: Open = |_| Ok(Box::new(many(4000)));

    #[test]
    fn measure_passes_by_a_snapshot_that_is_gone() {
        let m = measure(OF_4000, "/".into(), three(), LIMIT, Some(8 * GIB));
        assert_eq!((m.why, m.live_sure), (None, 4000 * 128 * KIB));
        let full: Vec<_> = m.held.iter().map(|h| h.map(|h| h.full)).collect();
        let all = kib(4000 * 128, 4000 * 128);
        assert_eq!(full, [Some(all), None, Some(kib(1024, 1024))]);
    }

    #[test]
    fn measure_keeps_what_was_done_before_it_failed() {
        // The live system itself missing isn't passed by.
        let subjects = vec![subject(SNAP, false), subject(7, true), subject(LIVE, true)];
        let m = measure(OF_4000, "/".into(), subjects, LIMIT, Some(8 * GIB));
        let why = "reading the btrfs's trees failed: entity not found";
        assert_eq!((m.why.as_deref(), m.live_sure), (Some(why), 0));
        let done: Vec<bool> = m.held.iter().map(Option::is_some).collect();
        assert_eq!(done, [true, false, false]);
    }

    #[test]
    fn measure_takes_an_eighth_of_the_free_memory_and_256_mib_at_most() {
        // autorewritten
        const OF_9000: Open = |_| Ok(Box::new(many(9000)));
        // The last look at 4000 files is before the item 7168.
        let enough = 8 * 3584 * CHUNK_BYTES;
        let looks = |items: u64| items / 2 * 128 * KIB;
        for (open, free, live_sure) in [
            (OF_4000, Some(enough), None),
            (OF_4000, Some(enough - 8), Some(looks(7168))),
            // 64 MiB where it isn't known.
            (OF_4000, None, Some(looks(4096))),
            (OF_9000, Some(u64::MAX), Some(looks(16384))),
        ] {
            let m = measure(open, "/".into(), vec![subject(LIVE, true)], LIMIT, free);
            let why = live_sure.map(|_| "it would have taken too much memory");
            assert_eq!(m.why.as_deref(), why, "{free:?}");
            assert_eq!(m.held[0].is_none(), why.is_some());
            assert_eq!(
                m.live_sure,
                live_sure.unwrap_or(4000 * 128 * KIB),
                "{free:?}"
            );
        }
    }

    const LATE: Option<&str> = Some("it wasn't done after 60 seconds");

    #[test]
    fn measure_gives_up_what_hangs() {
        // autorewritten
        let hangs: Open = |_| {
            Ok(Box::new(Fake {
                slow: Duration::from_secs(600),
                ..many(1)
            }))
        };
        let began = Instant::now();
        let m = measure(hangs, "/".into(), three(), Duration::from_millis(200), None);
        let took = began.elapsed();
        assert_eq!((m.why.as_deref(), m.live_sure), (LATE, 0));
        assert_eq!(m.held, [None; 3]);
        assert!(
            took >= Duration::from_millis(200) && took < LIMIT,
            "{took:?}"
        );
    }

    #[test]
    fn a_walk_ends_itself_in_time_to_tell_what_it_came_to() {
        // autorewritten
        /// One file after the other, without end.
        struct Endless;
        impl Trees for Endless {
            fn search(
                &mut self,
                _: u64,
                _: Key,
                _: Key,
                each: &mut dyn FnMut(Key, &[u8]) -> bool,
            ) -> io::Result<()> {
                // autorewritten
                let file = many(1).trees.remove(&LIVE).unwrap();
                for objectid in 300.. {
                    for (key, item) in &file {
                        if !each(Key { objectid, ..*key }, item) {
                            return Ok(());
                        }
                    }
                }
                Ok(())
            }
        }
        assert!(live(&many(1)).sure > 0, "no try could do");
        // It has a thirtieth of its time to spare.  That can be too little on a busy
        // machine: then again, with more (the last time 10 s to spare).
        let m = [1, 10, 300]
            .map(Duration::from_secs)
            .into_iter()
            .map(|left| {
                let subjects = vec![subject(LIVE, true)];
                measure(|_| Ok(Box::new(Endless)), "/".into(), subjects, left, None)
            })
            .find(|m| m.live_sure > 0)
            .expect("an answer in time");
        assert_eq!((m.why.as_deref(), m.held), (LATE, vec![None]));
    }

    #[test]
    fn measure_without_time_or_subjects_measures_nothing() {
        // autorewritten
        let m = measure(
            |_| panic!("opened"),
            "/".into(),
            three(),
            Duration::ZERO,
            None,
        );
        assert_eq!((m.why.as_deref(), m.live_sure), (LATE, 0));
        assert_eq!(m.held, [None; 3]);
        let m = measure(OF_4000, "/".into(), vec![], LIMIT, None);
        assert_eq!(m, Measured::default());
    }

    #[test]
    fn measure_opens_the_path_on_a_thread_with_a_name() {
        // autorewritten
        fn tells(at: &Path) -> io::Result<Box<dyn Trees>> {
            let thread = std::thread::current();
            let name = thread.name().unwrap_or("none");
            Err(io::Error::other(format!("{} on {name}", at.display())))
        }
        let m = measure(tells, "/mnt/x".into(), three(), LIMIT, None);
        let why = "reading the btrfs's trees failed: /mnt/x on bko-holt-sizes";
        assert_eq!(m.why.as_deref(), Some(why));
        assert_eq!(m.held, [None; 3]);
    }

    #[test]
    fn the_running_kernel_refuses_what_is_no_btrfs() {
        // autorewritten
        let Some(open) = RUNNING else { return };
        let missing = open(Path::new("/proc/no such directory")).err().unwrap();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        let mut proc = open(Path::new("/proc")).unwrap();
        let key = |objectid| Key {
            objectid,
            ty: 0,
            offset: 0,
        };
        let searched = proc.search(TOP_LEVEL, key(0), key(9), &mut |_, _| panic!("an item"));
        // ENOTTY: no such ioctl there.
        assert_eq!(searched.unwrap_err().raw_os_error(), Some(25));
    }
}
