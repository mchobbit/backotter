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
    /// The place of each such subvolume among those walked, by its ID.
    walked: HashMap<u64, u32>,
    /// Each inode with its list of extents: the first and the last that has it.
    /// Load makes the snapshots in the source's order: one between has it too.
    kept: HashMap<u64, (u32, u32)>,
    /// Each list of extents with the ID of the live subvolume that has it.
    lists: HashSet<u64>,
}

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
            && let Some(at) = self.walked.get(&base)
            && let Some((first, last)) = self.kept.get(&Self::of((inode, list)))
            && (first..=last).contains(&at)
        {
            return true;
        }
        s.clone_from
            .is_some_and(|live| self.lists.contains(&Self::of((live, list))))
    }

    /// S, the one walked at AT, has it.
    fn add(&mut self, s: &Subject, at: u32, inode: u64, list: u64) {
        let kept = self.kept.entry(Self::of((inode, list)));
        let (_, last) = kept.or_insert((at, at));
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
    fn enter(&mut self, s: &Subject) -> Option<u32> {
        if !self.sources.contains(&s.id) {
            return None;
        }
        let at = u32::try_from(self.files.walked.len()).ok()?;
        self.files.walked.insert(s.id, at);
        Some(at)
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
fn end(f: Option<File>, s: &Subject, at: Option<u32>, files: &mut Files, held: &mut Held) {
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

cfg_select! {
    all(
        target_os = "linux",
        target_pointer_width = "64",
        target_endian = "little",
        any(
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "riscv64"
        )
    ) => {
        use kernel::give_way;

        /// The running system's (`kernel::Mounted`).
        pub(crate) const RUNNING: Option<Open> =
            Some(|at| Ok(Box::new(kernel::Mounted::open(at)?)));
    }
    _ => {
        fn give_way() {}

        /// None: `kernel` isn't built for this system.
        pub(crate) const RUNNING: Option<Open> = None;
    }
}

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

    impl Trees for Fake {
        fn search(
            &mut self,
            tree: u64,
            from: Key,
            to: Key,
            each: &mut dyn FnMut(Key, &[u8]) -> bool,
        ) -> io::Result<()> {
            std::thread::sleep(self.slow);
            let t = self.trees.get(&tree).ok_or(io::ErrorKind::NotFound)?;
            for (k, v) in t.range(from..=to) {
                if !each(*k, v) {
                    break;
                }
            }
            Ok(())
        }
    }

    impl Fake {
        fn put(&mut self, tree: u64, objectid: u64, ty: u32, offset: u64, item: Vec<u8>) {
            let t = self.trees.entry(tree).or_default();
            t.insert(
                Key {
                    objectid,
                    ty,
                    offset,
                },
                item,
            );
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
            self.inode(tree, ino, 0, 0o40_755, 1, flags);
            for (i, (name, to, subvolume)) in entries.iter().enumerate() {
                let mut b = vec![0; 30];
                b[..8].copy_from_slice(&to.to_le_bytes());
                b[8] = if *subvolume { ROOT_ITEM } else { 1 };
                b[27..29].copy_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
                b.extend(name.bytes());
                self.put(tree, ino, DIR_INDEX, 2 + i as u64, b);
            }
            self
        }

        /// The file INO of TREE with EXTENTS one after the other; its size
        /// is theirs, less LESS.
        pub(crate) fn file(&mut self, tree: u64, ino: u64, less: u64, extents: &[X]) -> &mut Self {
            self.named(tree, ino, less, 1, extents)
        }

        pub(crate) fn named(
            &mut self,
            tree: u64,
            ino: u64,
            less: u64,
            links: u32,
            extents: &[X],
        ) -> &mut Self {
            let mut at = 0;
            for x in extents {
                let mut b = vec![0; 53];
                // (address, bytes on the disk, skipped, used, unpacked)
                let (f, len) = match *x {
                    X::Plain(a, n) => ([a, n * KIB, 0, n * KIB, n * KIB], n),
                    X::Reserved(a, n) => {
                        b[20] = 2;
                        ([a, n * KIB, 0, n * KIB, n * KIB], n)
                    }
                    X::Hole(n) => ([0, 0, 0, n * KIB, n * KIB], n),
                    X::Packed(a, disk, ram, skip, n) => {
                        b[16] = 3;
                        ([a, disk * KIB, skip * KIB, n * KIB, ram * KIB], n)
                    }
                    X::Inline(n) => ([0, 0, 0, 0, n * KIB], n),
                };
                b[8..16].copy_from_slice(&f[4].to_le_bytes());
                if matches!(x, X::Inline(_)) {
                    b.truncate(21);
                    b.extend(vec![b'x'; 60]);
                } else {
                    b[20] = b[20].max(1);
                    for (i, n) in f[..4].iter().enumerate() {
                        b[21 + 8 * i..29 + 8 * i].copy_from_slice(&n.to_le_bytes());
                    }
                }
                self.put(tree, ino, EXTENT_DATA, at, b);
                at += len * KIB;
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
    /// Somewhere on the disk.
    const A: u64 = 64 * MIB;

    fn walk(f: &Fake, subjects: &[Subject]) -> Vec<Held> {
        let mut f = f.clone();
        let mut w = Walk::new(&mut f, subjects, Instant::now() + LIMIT, MEMORY);
        let one = |s| {
            let (h, stop) = w.subvolume(s);
            assert_eq!(stop, None);
            h
        };
        subjects.iter().map(one).collect()
    }

    fn live(f: &Fake) -> Held {
        walk(f, &[subject(256, true)])[0]
    }

    const fn kib(data: u64, disk: u64) -> Bytes {
        Bytes {
            data: data * KIB,
            disk: disk * KIB,
        }
    }

    #[test]
    fn a_file_counts_what_a_restore_writes_of_it() {
        // 100 KiB less 1000 bytes: its size rounded up to blocks; and what
        // is sure to the byte.
        let mut f = Fake::default();
        f.file(256, 257, 1000, &[X::Plain(A, 100)]);
        let h = live(&f);
        assert_eq!(
            (h.full, h.adds, h.adds_most),
            (kib(100, 100), kib(100, 100), kib(100, 100))
        );
        assert_eq!(h.sure, 100 * KIB - 1000);
        // What the extent holds past the file's end is no data of it.
        let mut f = Fake::default();
        f.file(256, 257, 40 * KIB, &[X::Plain(A, 200)]);
        assert_eq!((live(&f).full, live(&f).sure), (kib(160, 160), 160 * KIB));
    }

    /// Small files are in the metadata and a link has no data: no bytes, and yet
    /// something to lose.
    #[test]
    fn whatever_isnt_a_directory_is_told_from_an_empty_subvolume() {
        let dirs = |f: &mut Fake| {
            f.dir(256, 256, 0, &[("a", 257, false), ("home", 300, true)]);
            f.dir(256, 257, 0, &[]);
        };
        let mut f = Fake::default();
        dirs(&mut f);
        assert_eq!(live(&f), Held::default());
        let (link, fifo) = (0o120_777, 0o010_644);
        for (what, holds) in [
            ("key", true),
            ("link", true),
            ("fifo", true),
            ("deleted", false),
        ] {
            let mut f = Fake::default();
            dirs(&mut f);
            match what {
                "key" => {
                    f.file(256, 258, 0, &[X::Inline(1)]);
                }
                "link" => f.inode(256, 258, 9, link, 1, 0),
                "fifo" => f.inode(256, 258, 0, fifo, 1, 0),
                _ => f.inode(256, 258, 9, 0o100_600, 0, 0),
            }
            let h = live(&f);
            assert_eq!((h.full.data, h.files), (0, holds), "{what}");
        }
    }

    #[test]
    fn files_with_holes_reserved_space_or_inline_data_arent_sure() {
        for (x, held) in [
            (X::Hole(4096), kib(100, 100)),
            // Reserved, it comes back as zeros, which compress well.
            (X::Reserved(A + MIB, 4096), kib(4196, 228)),
            (X::Inline(2), kib(100, 100)),
        ] {
            let mut f = Fake::default();
            f.file(256, 257, 0, &[X::Plain(A, 100), x]);
            assert_eq!((live(&f).full, live(&f).sure), (held, 0));
        }
        // Without an item for the hole (`no_holes`): the extents leave one,
        // in the middle or at the end.
        let mut f = Fake::default();
        f.file(
            256,
            257,
            0,
            &[X::Plain(A, 100), X::Hole(8), X::Plain(A + MIB, 100)],
        );
        let t = f.trees.get_mut(&256).unwrap();
        t.retain(|k, _| k.ty != EXTENT_DATA || k.offset != 100 * KIB);
        assert_eq!((live(&f).full, live(&f).sure), (kib(200, 200), 0));
        let mut f = Fake::default();
        f.file(256, 257, 0, &[X::Plain(A, 100), X::Hole(8)]);
        let t = f.trees.get_mut(&256).unwrap();
        t.retain(|k, _| k.ty != EXTENT_DATA || k.offset == 0);
        assert_eq!((live(&f).full, live(&f).sure), (kib(100, 100), 0));
    }

    #[test]
    fn a_small_file_isnt_sure() {
        let mut f = Fake::default();
        f.file(256, 257, 0, &[X::Plain(A, 64)]);
        assert_eq!((live(&f).full, live(&f).sure), (kib(64, 64), 0));
    }

    #[test]
    fn reflinks_count_in_full() {
        // Two files of the same extent, and one with half of it.
        let mut f = Fake::default();
        f.file(256, 257, 0, &[X::Plain(A, 1024)])
            .file(256, 258, 0, &[X::Plain(A, 1024)])
            .file(256, 259, 0, &[X::Plain(A + 512 * KIB, 512)]);
        let h = live(&f);
        assert_eq!((h.full, h.adds), (kib(2560, 2560), kib(2560, 2560)));
        assert_eq!(h.sure, 2560 * KIB);
        // Those of a snapshot too, but for what it gets from its base, or clones.
        f.file(300, 257, 0, &[X::Plain(A, 1024)]).file(
            300,
            270,
            0,
            &[X::Plain(A + 512 * KIB, 512)],
        );
        for i in 0..4 {
            f.file(300, 300 + i, 0, &[X::Plain(A + 8 * MIB, 1024)]);
        }
        let mut s = subject(300, false);
        let of = |s: &Subject| {
            let h = walk(&f, &[subject(256, true), s.clone()])[1];
            assert_eq!(h.adds, kib(4096, 4096));
            h.adds_most
        };
        assert_eq!(of(&s), kib(5632, 5632));
        s.base = Some(256);
        assert_eq!(of(&s), kib(4608, 4608));
        s.clone_from = Some(256);
        assert_eq!(of(&s), kib(4096, 4096));
    }

    #[test]
    fn a_hard_link_counts_once_and_a_deleted_file_not_at_all() {
        let mut f = Fake::default();
        f.named(256, 257, 0, 3, &[X::Plain(A, 1024)]).named(
            256,
            258,
            0,
            0,
            &[X::Plain(A + MIB, 1024)],
        );
        assert_eq!((live(&f).full, live(&f).sure), (kib(1024, 1024), MIB));
    }

    #[test]
    fn compressed_extents_have_both_sizes() {
        // Two files that share a compressed extent, each with half of it.
        let mut f = Fake::default();
        f.file(
            256,
            257,
            0,
            &[X::Packed(A, 32, 128, 0, 64), X::Plain(A + MIB, 64)],
        )
        .file(256, 258, 0, &[X::Packed(A, 32, 128, 64, 64)]);
        let h = live(&f);
        assert_eq!(h.full, kib(192, 96));
        assert_eq!(h.adds, h.full);
        // Of an extent that an earlier subvolume had: nothing.
        f.file(300, 257, 0, &[X::Packed(A, 32, 128, 0, 128)]);
        let h = walk(&f, &[subject(256, true), subject(300, false)]);
        assert_eq!((h[1].full, h[1].adds), (kib(128, 32), kib(0, 0)));
        assert!(!h[0].compressed);
        f.dir(256, 256, FLAG_COMPRESS, &[]);
        assert!(live(&f).compressed);
    }

    #[test]
    fn a_snapshot_adds_what_its_base_hasnt() {
        let mut f = Fake::default();
        f.file(256, 257, 0, &[X::Plain(A, 1024)])
            // The same file; one whose first quarter was written anew; and
            // one that is only here.
            .file(300, 257, 0, &[X::Plain(A, 1024)])
            .file(
                300,
                258,
                0,
                &[X::Plain(A + 8 * MIB, 256), X::Plain(A + 256 * KIB, 768)],
            )
            .file(300, 259, 0, &[X::Plain(A + 16 * MIB, 512)])
            // The next one, with that file still, and nothing else.
            .file(301, 259, 0, &[X::Plain(A + 16 * MIB, 512)]);
        let from = |id, base| Subject {
            base: Some(base),
            clone_from: Some(256),
            ..subject(id, false)
        };
        let h = walk(&f, &[subject(256, true), from(300, 256), from(301, 300)]);
        assert_eq!(h[1].full, kib(2560, 2560));
        assert_eq!(h[1].adds, kib(768, 768));
        // A changed file may come back whole.
        assert_eq!(h[1].adds_most, kib(1536, 1536));
        assert_eq!(
            (h[2].full, h[2].adds, h[2].adds_most),
            (kib(512, 512), kib(0, 0), kib(0, 0))
        );
        // Nothing of a snapshot is the live system's.
        assert_eq!((h[1].sure, h[2].sure), (0, 0));
        // Made from the live system, that one shares nothing with the other.
        let h = walk(&f, &[subject(256, true), from(300, 256), from(301, 256)]);
        assert_eq!((h[2].adds, h[2].adds_most), (kib(0, 0), kib(512, 512)));
    }

    #[test]
    fn what_a_mount_hides_isnt_counted() {
        let mut f = Fake::default();
        f.dir(256, 256, 0, &[("srv", 260, false), ("a", 257, false)])
            .dir(256, 260, 0, &[("data", 261, false), ("home", 256, true)])
            .dir(256, 261, 0, &[("b", 262, false), ("sub", 263, false)])
            .dir(256, 263, 0, &[("c", 264, false)])
            .file(256, 257, 0, &[X::Plain(A, 1024)])
            .file(256, 262, 0, &[X::Plain(A + MIB, 1024)])
            .file(256, 264, 0, &[X::Plain(A + 2 * MIB, 1024)]);
        assert_eq!(live(&f).full, kib(3072, 3072));
        for at in ["srv/data", "srv"] {
            let mut s = subject(256, true);
            s.mount_points = vec![at.into(), "gone/away".into()];
            let h = walk(&f, &[s])[0];
            assert_eq!((h.full, h.sure), (kib(1024, 1024), MIB), "{at}");
        }
    }

    fn many() -> Fake {
        let mut f = Fake::default();
        for i in 0..4000 {
            f.file(256, 300 + i, 0, &[X::Plain(A + i * (1 << 30), 128)]);
        }
        f.file(300, 257, 0, &[X::Plain(A, 1024)]);
        f
    }

    #[test]
    fn a_walk_ends_at_its_time_and_at_its_memory() {
        let mut f = many();
        let mut w = Walk::new(&mut f, &[], Instant::now(), MEMORY);
        assert_eq!(w.subvolume(&subject(256, true)).1, Some(Stop::Time));
        let mut w = Walk::new(&mut f, &[], Instant::now() + LIMIT, 8 * MIB);
        let (h, stop) = w.subvolume(&subject(256, true));
        assert_eq!(stop, Some(Stop::Memory));
        // What it came to is a part, and still sure.
        assert!(h.sure > 0 && h.sure < 4000 * 128 * KIB, "{h:?}");
    }

    #[test]
    fn measure_keeps_what_it_came_to_and_gives_up_what_hangs() {
        fn quick(_: &Path) -> io::Result<Box<dyn Trees>> {
            Ok(Box::new(many()))
        }
        fn hangs(_: &Path) -> io::Result<Box<dyn Trees>> {
            Ok(Box::new(Fake {
                slow: Duration::from_secs(600),
                ..many()
            }))
        }
        fn fails(_: &Path) -> io::Result<Box<dyn Trees>> {
            Err(io::ErrorKind::PermissionDenied.into())
        }
        let of = |open: Open, left, free| {
            let s = vec![subject(256, true), subject(299, false), subject(300, false)];
            measure(open, "/".into(), s, left, free)
        };
        // One that is gone since is passed by.
        let m = of(quick, LIMIT, Some(8 << 30));
        assert_eq!(m.why, None);
        assert_eq!(m.live_sure, 4000 * 128 * KIB);
        let seen: Vec<bool> = m.held.iter().map(Option::is_some).collect();
        assert_eq!(seen, [true, false, true]);
        // Too little memory: what is sure so far.
        let m = of(quick, LIMIT, Some(64 * MIB));
        assert!(m.why.as_deref().unwrap().contains("memory"), "{m:?}");
        assert!(m.live_sure > 0 && m.held == [None, None, None], "{m:?}");
        // A disk that doesn't answer: given up at the limit.
        let began = Instant::now();
        let m = of(hangs, Duration::from_millis(200), None);
        assert!(m.why.unwrap().contains("wasn't done after 60 seconds"));
        assert!(began.elapsed() < Duration::from_secs(60));
        let m = of(quick, Duration::ZERO, None);
        assert!(m.why.is_some() && m.live_sure == 0);
        let m = of(fails, LIMIT, None);
        assert!(m.why.unwrap().contains("reading the btrfs's trees failed"));
        // The live system itself missing isn't passed by.
        let m = measure(quick, "/".into(), vec![subject(7, true)], LIMIT, None);
        assert!(m.why.is_some());
    }
}
