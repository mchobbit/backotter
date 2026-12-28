//! How much room the files take on each file system, counted before one of them is
//! written.  docs/design/mondo-unpack.md, "Room".
//!
//! It isn't what they took on the old machine.  An archive knows a hard link only
//! among its own members, and Mondo has a set for every 16 MiB: a file whose names
//! are in five sets comes back as five files.

use crate::check;
use crate::codec::Tools;
use crate::entry::{Entry, Kind, RelPath, Xattr, no_slash, show};
use crate::layout::room::{Place, WHY, gain, more_inodes};
use crate::layout::show::size;
use crate::layout::{Names, gather};
use crate::media::Media;
use crate::progress::Progress;
use crate::report::Refusal;
use crate::set::{DataError, DataSink, NullSink, SinkError};
use crate::slices::{Slice0, map_blocks};
use crate::sys;
use crate::target::{Mount, Target, below};
use crate::unpack::Same;
use crate::write::{FileSink, Holes, Out};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasher as _, RandomState};
use std::{io, iter};

/// About what the files of a set take.  Mondo closes a set after the file with which
/// it has 16 MiB, on five real backups 18 to 21 MiB on the disk.
pub(crate) const PER_SET: u64 = 20 << 20;

/// What Mondo counts before it closes a set: the blocks that the files had.
const SET_FULL: u64 = 16 << 20;

/// The big files that are regular files, each of their names.
fn big_files(media: &Media) -> impl Iterator<Item = &Slice0> {
    let all = media.bigs.iter().map(|b| &b.info);
    all.filter(|i| !i.is_image() && i.mode >> 12 == 0o10)
}

/// The big files that come back as files of their own, and what each took: another
/// name of one before it is a hard link to that.
pub(crate) fn bigs(media: &Media) -> impl Iterator<Item = (&[u8], u64)> {
    let mut seen = HashSet::new();
    let own = big_files(media).filter(move |i| Same::of(i).is_none_or(|s| seen.insert(s)));
    own.map(|i| {
        // `blocks` also has what the old file system needed to find them.
        let whole = i.size.div_ceil(4096).saturating_mul(4096);
        let took = i.blocks.saturating_mul(512);
        (no_slash(&i.name), took.min(whole))
    })
}

/// About how much the files need on each of VOLUMES, by the lists alone.  A set with
/// files on two of them counts for none.
pub(crate) fn rough(names: &Names, volumes: &[&Volume]) -> Vec<u64> {
    // autorewritten
    let mut all = vec![0; volumes.len()];
    let of = |dir: &String| on(volumes.iter().copied(), dir.as_bytes());
    for (dirs, sets) in &names.sets {
        let mut places = dirs.iter().map(of);
        let first = places.next().flatten();
        if places.all(|place| place == first) {
            add(&mut all, first, sets.saturating_mul(PER_SET));
        }
    }
    for (dir, bytes) in &names.big_bytes {
        add(&mut all, of(dir), *bytes);
    }
    all
}

/// N more in ALL for the volume PLACE.  What is on none isn't counted.
fn add(all: &mut [u64], place: Option<usize>, n: u64) {
    if let Some(place) = place {
        all[place] = all[place].saturating_add(n);
    }
}

/// More than they need on each of VOLUMES, and how many files there are, by the lists
/// and by how long each set is: it counts for each file system that has files of it.
/// Only files that shrink a lot can still take more.  `None`: the lists don't have all.
pub(crate) fn at_worst(media: &Media, volumes: &[Volume]) -> Option<Vec<(u64, u64)>> {
    // autorewritten
    if media.short_lists {
        return None;
    }
    let mut bytes = vec![0; volumes.len()];
    let mut files = vec![0; volumes.len()];
    // By a set's number, how many of its names are on which volume.
    let mut sets: BTreeMap<u32, BTreeMap<usize, u64>> = BTreeMap::new();
    gather::each_name(media, |name, set| {
        let place = on(volumes, name);
        add(&mut bytes, place, in_directory(name.len()));
        add(&mut files, place, 1);
        if let Some(set) = set {
            let names = sets.entry(set).or_default();
            if let Some(place) = place {
                *names.entry(place).or_default() += 1;
            }
        }
        Ok(())
    })
    .ok()?;
    for s in &media.sets {
        // An empty list isn't that of a set which is there: its files can be anywhere.
        let anywhere = || (0..volumes.len()).map(|place| (place, 0)).collect();
        for (place, names) in sets.remove(&s.number).unwrap_or_else(anywhere) {
            // Mondo counts no inodes, and nothing for a file that was in one.
            let v = &volumes[place];
            let [.., own] = v.object();
            let small = v.block.saturating_add(own).saturating_mul(names);
            let full = SET_FULL.saturating_add(small);
            add(&mut bytes, Some(place), s.size.max(PER_SET).max(full));
        }
    }
    let mut seen = HashSet::new();
    for i in big_files(media) {
        // A link to another file system is a copy.
        let place = on(volumes, no_slash(&i.name));
        if Same::of(i).is_none_or(|s| seen.insert((s, place))) {
            add(&mut bytes, place, i.size);
        }
    }
    let bytes = bytes.into_iter().map(|n| n.saturating_add(n / 100 * 15));
    Some(bytes.zip(files).collect())
}

/// Which of VOLUMES PATH is on.
pub(crate) fn on<'a>(volumes: impl IntoIterator<Item = &'a Volume>, path: &[u8]) -> Option<usize> {
    let all = volumes.into_iter().enumerate();
    let all = all.flat_map(|(i, v)| v.at.iter().map(move |at| (i, &at[..])));
    longest(all, path)
}

/// Which of PLACES PATH is on.
pub(crate) fn deepest<'a>(places: impl Iterator<Item = &'a [u8]>, path: &[u8]) -> Option<usize> {
    longest(places.enumerate(), path)
}

/// The number of the longest of PLACES that has PATH.  Of two alike it is the last: that
/// one is mounted over the other.
fn longest<'a>(places: impl Iterator<Item = (usize, &'a [u8])>, path: &[u8]) -> Option<usize> {
    let on = places.filter(|(_, at)| below(at, path).is_some());
    on.max_by_key(|(_, at)| at.len()).map(|(i, _)| i)
}

/// The file systems of MOUNTS, each once, and the first mount of each.  PLACES are the
/// layout's, which knows more of them.
fn volumes<'a>(mounts: &'a [Mount], places: &[Place]) -> Vec<(&'a Mount, Volume, Holds)> {
    // autorewritten
    let mut all: Vec<(&Mount, Volume, Holds)> = Vec::new();
    for m in mounts {
        let at = m.at.bytes();
        if let Some((_, v, _)) = all.iter_mut().find(|(first, ..)| first.dev == m.dev) {
            v.at.push(at.to_vec());
            continue;
        }
        // One that doesn't say how much is free can only be tried.
        let free = sys::free(&m.dir).unwrap_or_default();
        let known = places.iter().map(|p| &p.volume).find(|v| v.has(at));
        let v = Volume {
            at: vec![at.to_vec()],
            block: free.block,
            ..known.map_or_else(|| Volume::new(&m.fstype, free.block), Volume::clone)
        };
        let most = if v.takes_all() {
            free.bytes.saturating_add(v.made())
        } else {
            u64::MAX
        };
        let files = v.inodes(free.files);
        let holds = Holds {
            bytes: free.bytes - v.kept(free.bytes),
            most,
            files,
            most_files: files,
        };
        all.push((m, v, holds));
    }
    all
}

/// Asks before the first file is written whether they all fit into TARGET.  Mostly the
/// lists tell that they do.  Where they don't, MEDIA is read once, whole.  PLACES are
/// the layout's, where there is one.  What is too close to say is given back.
///
/// # Errors
///
/// `no_room`: they don't fit.
pub fn enough(
    media: &Media,
    tools: &Tools,
    target: &Target,
    places: &[Place],
) -> Result<Vec<String>, Refusal> {
    // autorewritten
    let all = volumes(&target.mounts, places);
    let volumes: Vec<Volume> = all.iter().map(|(_, v, _)| v.clone()).collect();
    let all_fit = |worst: Vec<(u64, u64)>| {
        let mut each = worst.into_iter().zip(&all);
        each.all(|((bytes, files), (.., holds))| bytes <= holds.bytes && files <= holds.files)
    };
    // Without the lists only the sets can tell.
    if at_worst(media, &volumes).is_some_and(all_fit) {
        return Ok(Vec::new());
    }
    eprintln!(
        "bko-mondo unpack: the files may not fit into the target.  Counting how much room they \
         need, before anything is written"
    );
    let mut room = Room::new(volumes);
    let mut progress = Progress::new("unpack: counting", media.total());
    // What is damaged is on the report when it is unpacked.
    check::run(media, tools, &mut progress, Some(&mut room));
    let mut close = Vec::new();
    for ((m, v, holds), need) in all.iter().zip(room.needs()) {
        let place = places.iter().find(|p| p.volume.has(m.at.bytes()));
        close.extend(judge(m, v, *holds, need, place)?);
    }
    Ok(close)
}

/// Whether the files that need NEED fit on V, which holds HOLDS; what to say where it
/// is too close.
fn judge(
    m: &Mount,
    v: &Volume,
    holds: Holds,
    need: Need,
    place: Option<&Place>,
) -> Result<Option<String>, Refusal> {
    // autorewritten
    let fits = need.fits(holds);
    if fits == Fits::Yes {
        return Ok(None);
    }
    let few_inodes = need.fits_files(holds) != Fits::Yes;
    let mut lacks = Vec::new();
    if need.fits_bytes(holds) != Fits::Yes {
        lacks.push(format!(
            "they take {}, and {} ({} bytes) are free",
            need.told(holds),
            size(holds.bytes),
            holds.bytes
        ));
    }
    if few_inodes {
        lacks.push(format!(
            "they are {} files, directories and links, and {} inodes are free",
            need.files, holds.files
        ));
    }
    let lacks = lacks.join(".  And ");
    let name = place.map_or_else(
        || format!("{} ({})", v.show(), show(m.fstype.as_bytes())),
        Place::named,
    );
    if fits == Fits::Unsure {
        let mut text = format!("the files may not fit on {name}: {lacks}");
        if v.is_btrfs() {
            text += &format!(".  It can't be told beforehand: {BTRFS}");
        }
        return Ok(Some(text));
    }
    let remedy = match place {
        // More room alone brings no inodes.
        _ if few_inodes => more_inodes(&v.show(), need.files),
        Some(p) => p.remedy(Some(gain(need, p.holds.bytes, v))),
        None => "restore into a larger one.  `bko-mondo check --layout FILE` says what makes it \
                 larger"
            .into(),
    };
    let text = format!(
        "the files don't fit on {name}: {lacks}.  That can be more than on the old machine, since \
         {WHY}.  What to do: {remedy}.  Nothing was unpacked"
    );
    Err(Refusal::new("no_room", text))
}

/// Why nobody can say what a btrfs has room for.
pub(crate) const BTRFS: &str = "a btrfs can compress files, and then they take less; and what its own \
                                tables will take isn't known either";

/// Files up to this long can be in the inode itself.
const INLINE: u64 = 1 << 10;

/// F2FS keeps files up to this long in their inodes, at most.
const F2FS_INLINE: u64 = 3692;

/// A file system that files are to go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// Where it is mounted, without the first slash: mostly at one place.
    pub at: Vec<Vec<u8>>,
    /// As the kernel calls it: `ext4`.
    pub kind: String,
    /// No file with something in it takes less.
    pub block: u64,
    /// How long an inode is.
    pub inode: u64,
    /// And how long it is at least, where nothing says that.
    pub inode_least: u64,
    /// It may keep the smallest files in their inodes.
    pub packs: bool,
    /// It finds the blocks of a file by a map, as ext2 does, which takes blocks too.
    pub map: bool,
}

/// How a file system keeps what isn't a file's data.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// The inodes have room of their own, made with it.
    Apart,
    /// They are made in the room for data as they are needed.
    Among,
    /// There are none, nor links or holes.
    Fat,
    /// In memory.
    Tmpfs,
    /// Each has a block of its own, with room for a small file too, as on F2FS.
    Nodes,
    /// NILFS2: nothing is written over, and a cleaner makes room later.
    Log,
    /// All small things are in trees that are full to nobody knows what degree.
    Trees,
}

impl Volume {
    /// One of a KIND with blocks of BLOCK, as it is made where nothing else is known.
    pub fn new(kind: &str, block: u64) -> Self {
        // autorewritten
        let inode = match kind {
            "xfs" | "jfs" => 512,
            _ => 256,
        };
        Self {
            at: Vec::new(),
            kind: kind.into(),
            block: block.max(1),
            inode,
            inode_least: 256,
            packs: matches!(kind, "ext4" | "f2fs"),
            map: matches!(kind, "ext2" | "ext3"),
        }
    }

    fn way(&self) -> Way {
        // autorewritten
        match self.kind.as_str() {
            "ext2" | "ext3" | "ext4" => Way::Apart,
            "xfs" | "jfs" => Way::Among,
            "vfat" | "msdos" | "exfat" => Way::Fat,
            "tmpfs" => Way::Tmpfs,
            "f2fs" => Way::Nodes,
            "nilfs2" => Way::Log,
            // btrfs, and the most careful guess for one that nobody thought of.
            _ => Way::Trees,
        }
    }

    /// Whether it is mounted at AT.
    pub(crate) fn has(&self, at: &[u8]) -> bool {
        self.at.iter().any(|a| a == at)
    }

    /// `/ and /srv`.
    fn show(&self) -> String {
        let all: Vec<String> = self.at.iter().map(|at| format!("/{}", show(at))).collect();
        all.join(" and ")
    }

    /// Whether a file takes all the room that its data have, and there is no more than
    /// `statfs` says.  Some can pack them, or have two files share them, and a cleaner can
    /// find more.
    fn takes_all(&self) -> bool {
        !matches!(self.way(), Way::Log | Way::Trees)
    }

    /// Whether it is one of which nobody can say what it has room for: `BTRFS`.
    pub(crate) fn is_btrfs(&self) -> bool {
        self.kind == "btrfs"
    }

    /// What of so many FREE bytes may not be for files.
    pub(crate) fn kept(&self, free: u64) -> u64 {
        // autorewritten
        const GIB: u64 = 1 << 30;
        match self.way() {
            // It gives room to data or to its trees in pieces of up to a GiB, and the trees
            // have all twice.
            Way::Trees if self.is_btrfs() => (free / 8).min(3 * GIB),
            // It keeps 5 % for its cleaner, and has a list of all blocks.
            Way::Log => free / 100 * 8,
            _ => 0,
        }
    }

    /// How many inodes there are where `statfs` says N.  F2FS counts its free blocks.
    fn inodes(&self, n: u64) -> u64 {
        match self.way() {
            Way::Nodes => u64::MAX,
            _ => n,
        }
    }

    /// What each file, directory or link takes for itself: at least, about, and at most.
    fn object(&self) -> [u64; 3] {
        // autorewritten
        match self.way() {
            Way::Among => [self.inode_least, self.inode, self.inode],
            Way::Apart | Way::Fat | Way::Tmpfs => [0; 3],
            Way::Nodes => [self.block; 3],
            // An inode has 128 bytes.
            Way::Log => [0, 256, 512],
            // btrfs has some hundred bytes, twice.
            Way::Trees => [0, 1024, 4096],
        }
    }

    /// What there is besides `statfs`'s free room: mkfs.xfs made the first inodes.
    fn made(&self) -> u64 {
        match self.way() {
            Way::Among => self.inode.saturating_mul(64),
            _ => 0,
        }
    }

    /// What attributes of so many BYTES take at most: a small inode has room for few.
    fn attributes(&self, bytes: u64) -> u64 {
        let blocks = || bytes.div_ceil(self.block).saturating_mul(self.block);
        match self.way() {
            Way::Apart if bytes > self.inode.saturating_sub(160) => blocks(),
            Way::Among if bytes > self.inode / 5 => blocks().saturating_add(self.block),
            Way::Nodes if bytes > 150 => blocks(),
            Way::Trees => bytes.saturating_mul(2),
            _ => 0,
        }
    }

    /// What one more name of a file takes.  A tmpfs has an inode for each.
    fn name(&self) -> Need {
        let files = u64::from(self.way() == Way::Tmpfs);
        Need {
            files,
            least_files: files,
            ..Need::default()
        }
    }

    /// What HELD takes: its blocks, and what it takes for itself.
    fn need(&self, held: Held) -> Need {
        // autorewritten
        let [least, likely, most] = match held.what {
            What::Bare => [0; 3],
            What::Dir | What::Full | What::Long => [0, 1, 1],
            What::File => self.blocks(held),
        };
        let [own_least, own, own_most] = self.object();
        let bytes = |blocks: u64, own: u64| blocks.saturating_mul(self.block).saturating_add(own);
        Need {
            likely: bytes(likely, own),
            least: bytes(least, own_least),
            most: bytes(most, own_most),
            files: 1,
            least_files: 1,
        }
    }

    /// The blocks that the file HELD takes: at least, about, and at most.
    fn blocks(&self, held: Held) -> [u64; 3] {
        // autorewritten
        let nodes = self.way() == Way::Nodes;
        let inline = if nodes { F2FS_INLINE } else { INLINE };
        let packed = self.packs && held.len <= inline;
        if packed && nodes {
            // Its inode's block has room for it.  At most it isn't kept there after all.
            return [0, 0, held.blocks];
        }
        let least = if packed { 0 } else { held.blocks };
        let [likely, most] = self.lists(held);
        let with = |lists: u64| held.blocks.saturating_add(lists);
        [least, with(likely), with(most)]
    }

    /// The blocks that say where those of the file HELD are: about, and at most.
    fn lists(&self, held: Held) -> [u64; 2] {
        // autorewritten
        let whole = held.len.div_ceil(self.block);
        // About: for the blocks that it has.  At most: as if it had no holes.
        let both = [held.blocks, whole];
        // The inode has room for FEW of them.  Past that a block lists about EACH.
        let listed = |few, each| both.map(|n| if n > few { n.div_ceil(each) + 2 } else { 0 });
        match self.way() {
            _ if self.map => both.map(|n| map_blocks(n, self.block / 4)),
            Way::Nodes => listed(870, 1000),
            Way::Log => listed(6, 200),
            // Each block can be a piece of its own, at most 16 bytes in a list.
            _ if held.blocks < whole => {
                [0, held.blocks.saturating_mul(16).div_ceil(self.block) + 1]
            }
            _ => [0, 0],
        }
    }
}

/// What a name so LONG takes in its directory, at most: blocks of names can be half
/// empty, and XFS has a second list of them.
fn in_directory(long: usize) -> u64 {
    2 * (long as u64 + 24)
}

/// A file or what else has an inode, in blocks of its file system.
#[derive(Debug, Clone, Copy)]
struct Held {
    what: What,
    len: u64,
    blocks: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    File,
    Dir,
    /// A directory with something in it, which therefore stays.
    Full,
    /// A symbolic link that an ext inode has no room for.
    Long,
    /// What has nothing but its inode.
    Bare,
}

impl What {
    fn is_dir(self) -> bool {
        matches!(self, Self::Dir | Self::Full)
    }
}

impl Held {
    const BARE: Self = Self {
        what: What::Bare,
        len: 0,
        blocks: 0,
    };
    const DIR: Self = Self {
        what: What::Dir,
        ..Self::BARE
    };
    const LONG: Self = Self {
        what: What::Long,
        ..Self::BARE
    };

    /// As a copy of it is on TO, from FROM.
    fn copied(self, from: &Volume, to: &Volume) -> Self {
        let whole = self.len.div_ceil(to.block);
        let blocks = if to.way() == Way::Fat {
            whole // it has no holes
        } else {
            let bytes = self.blocks.saturating_mul(from.block);
            bytes.div_ceil(to.block).min(whole)
        };
        Self { blocks, ..self }
    }
}

/// In bytes, and in inodes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Need {
    /// All that is counted: the blocks of the files, of the directories and of the long
    /// symbolic links, and the inodes where those take room for data.
    pub likely: u64,
    /// No ext, XFS, FAT or F2FS can do with less.
    pub least: u64,
    /// With what the directories and attributes can take, and the file system for each
    /// file.
    pub most: u64,
    /// The files, directories and links, each once for all its names.
    pub files: u64,
    /// Those that are certain to be files of their own.
    pub least_files: u64,
}

/// What a file system has for files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holds {
    pub bytes: u64,
    /// And no more than this for certain.
    pub most: u64,
    /// How many inodes; `u64::MAX` where there is no limit, or none is known.
    pub files: u64,
    pub most_files: u64,
}

/// Whether NEED fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fits {
    Yes,
    /// Too close to say.
    Unsure,
    No,
}

impl Need {
    /// Of a file system that has HOLDS: the worse of the two answers.
    pub fn fits(self, holds: Holds) -> Fits {
        self.fits_bytes(holds).max(self.fits_files(holds))
    }

    /// By the bytes alone.
    pub fn fits_bytes(self, holds: Holds) -> Fits {
        // autorewritten
        let most = self.most.max(self.likely);
        // The file system's own tables grow too.
        let most = most.saturating_add(most / 100 * 3);
        if self.least > holds.most {
            Fits::No
        } else if most <= holds.bytes {
            Fits::Yes
        } else {
            Fits::Unsure
        }
    }

    /// By the inodes alone.
    pub fn fits_files(self, holds: Holds) -> Fits {
        if self.least_files > holds.most_files {
            Fits::No
        } else if self.files <= holds.files {
            Fits::Yes
        } else {
            Fits::Unsure
        }
    }

    /// `about 12.5 GiB (13396553728 bytes)`, and how much more where only that is too
    /// much for HOLDS.
    fn told(self, holds: Holds) -> String {
        let bytes = |n: u64| format!("{} ({n} bytes)", size(n));
        let mut text = format!("about {}", bytes(self.likely));
        if self.by_most(holds) {
            let most = bytes(self.most);
            text = format!("{text}, and up to {most} with their directories and attributes");
        }
        text
    }

    /// Whether it is only for the most they can take that they may not fit on HOLDS.
    pub(crate) fn by_most(self, holds: Holds) -> bool {
        let likely = Self {
            most: self.likely,
            ..self
        };
        self.fits_bytes(holds) == Fits::Unsure && likely.fits_bytes(holds) == Fits::Yes
    }

    /// Of what isn't certain to be there.
    fn unsure(self) -> Self {
        Self {
            least: 0,
            least_files: 0,
            ..self
        }
    }

    fn add(&mut self, n: Self) {
        *self = self.with(n, u64::saturating_add);
    }

    fn take(&mut self, n: Self) {
        *self = self.with(n, u64::saturating_sub);
    }

    /// Each number put together with N's by F.
    fn with(self, n: Self, f: impl Fn(u64, u64) -> u64) -> Self {
        Self {
            likely: f(self.likely, n.likely),
            least: f(self.least, n.least),
            most: f(self.most, n.most),
            files: f(self.files, n.files),
            least_files: f(self.least_files, n.least_files),
        }
    }
}

/// How many files are remembered, with their paths some 60 bytes each.  Of those after
/// them it isn't known whether they replace one, so they add nothing to `Need::least`.
const FILES_MAX: usize = 4 << 20;

/// Of so many files of one set the other names are known.
const LINKED_MAX: usize = 1 << 20;

/// An ext inode holds a symbolic link up to this long.
const FAST_LINK: usize = 59;

/// One of the files that are counted.
struct Object {
    /// Its volume.
    on: u32,
    /// How many paths it has by now.
    names: u32,
    held: Held,
}

/// Where a file of the set at hand is on one volume.
#[derive(Clone, Copy)]
struct Inode {
    /// In `Room::objects`, if there was room for it.
    object: Option<u32>,
    held: Held,
}

/// Counts what `unpack` would write, as it would write it.
pub struct Room {
    volumes: Vec<(Volume, Need)>,
    /// What is at each path by now, by its number in `objects`: a later one replaces it.
    there: HashMap<u64, u32>,
    objects: Vec<Object>,
    hash: RandomState,
    /// By `Entry::file` and the volume.  A link to another volume is a copy.
    files: HashMap<(u64, usize), Inode>,
    /// What stands for `Entry::file` with the big files.
    bigs: HashMap<Same, u64>,
    /// `FILES_MAX` and `LINKED_MAX`, but in tests.
    max: (usize, usize),
}

impl Room {
    /// What is on none of VOLUMES isn't counted.
    pub fn new(volumes: Vec<Volume>) -> Self {
        // autorewritten
        let volumes = volumes.into_iter().map(|v| (v, Need::default()));
        Self {
            volumes: volumes.collect(),
            there: HashMap::new(),
            objects: Vec::new(),
            hash: RandomState::new(),
            files: HashMap::new(),
            bigs: HashMap::new(),
            max: (FILES_MAX, LINKED_MAX),
        }
    }

    /// Of each volume, in the order they were given in.
    pub fn needs(&self) -> impl Iterator<Item = Need> {
        self.volumes.iter().map(|(_, n)| *n)
    }

    /// Another set begins, or the big files: `Entry::file` counts anew.
    pub(crate) fn next_set(&mut self) {
        self.files.clear();
    }

    fn on(&self, path: &RelPath) -> Option<usize> {
        on(self.volumes.iter().map(|(v, _)| v), path.bytes())
    }

    fn key(&self, path: &[u8]) -> u64 {
        self.hash.hash_one(path)
    }

    /// The number in `objects` of what is at PATH by now, if that is known.
    fn number(&self, path: &[u8]) -> Option<u32> {
        self.there.get(&self.key(path)).copied()
    }

    /// What is at PATH by now, if that is known.
    fn at(&self, path: &[u8]) -> Option<&Object> {
        self.number(path).map(|n| &self.objects[n as usize])
    }

    /// Whether what isn't in `there` may be on the target all the same.
    fn forgets(&self) -> bool {
        self.objects.len() >= self.max.0
    }

    /// Whether a file system is mounted at or below PATH.  The directories down to there
    /// were on the target before the first file.
    fn mounted(&self, path: &[u8]) -> bool {
        let mut at = self.volumes.iter().flat_map(|(v, _)| &v.at);
        at.any(|at| below(path, at).is_some())
    }

    /// The volume on which `unpack` makes PATH, if it makes it: a directory if DIR.  As
    /// `look` in write.rs it leaves a directory that has something in it, or is a mount
    /// point.
    fn place(&mut self, path: &RelPath, dir: bool) -> Option<usize> {
        let on = self.on(path)?;
        self.way_in(path, on)?;
        let full = |o: &Object| o.held.what == What::Full;
        let stays = || self.mounted(path.bytes()) || self.at(path.bytes()).is_some_and(full);
        (dir || !stays()).then_some(on)
    }

    /// As `way_in` in write.rs it goes to PATH, on the volume ON, through directories
    /// alone, never through a link, and makes those that the backup lacks.  `None`: there is
    /// no way.
    fn way_in(&mut self, path: &RelPath, on: usize) -> Option<()> {
        // autorewritten
        let path = path.bytes();
        // Each slash ends a directory above PATH, the topmost first.
        for end in (0..path.len()).filter(|&i| path[i] == b'/') {
            let dir = &path[..end];
            match self.at(dir) {
                Some(o) if o.held.what.is_dir() => {}
                Some(_) => return None,
                None if self.forgets() || self.mounted(dir) => {}
                None => {
                    // Nothing is mounted at or below it, so it is on ON as PATH is.
                    let dir = RelPath::clean(dir).ok()?; // a part of a clean path is one
                    self.put(&dir, on, None, Held::DIR);
                }
            }
        }
        Some(())
    }

    /// HELD is now at PATH, on the volume ON, and is FILE there.
    fn put(&mut self, path: &RelPath, on: usize, file: Option<u64>, held: Held) {
        // autorewritten
        let next = u32::try_from(self.objects.len()).ok();
        let object = next.filter(|_| !self.forgets());
        let (v, all) = &mut self.volumes[on];
        let need = v.need(held);
        if object.is_some() {
            all.add(need);
            self.objects.push(Object {
                on: u32::try_from(on).unwrap_or(u32::MAX),
                names: 1,
                held,
            });
        } else {
            all.add(need.unsure());
        }
        self.name(path, on, object);
        if let Some(file) = file.filter(|_| self.files.len() < self.max.1) {
            self.files.insert((file, on), Inode { object, held });
        }
    }

    /// PATH is now a name of OBJECT, on the volume ON.
    fn name(&mut self, path: &RelPath, on: usize, object: Option<u32>) {
        // autorewritten
        let key = self.key(path.bytes());
        let old = match object {
            Some(n) => self.there.insert(key, n),
            None => self.there.remove(&key),
        };
        if let Some(old) = old {
            return self.unname(old);
        }
        // In the directory it is new.
        let (up, name) = path.split().unwrap_or_default();
        self.volumes[on].1.add(Need {
            most: in_directory(name.len()),
            ..Need::default()
        });
        if let Some(up) = self.number(up) {
            self.objects[up as usize].held.what = What::Full;
        }
    }

    /// OBJECT has a name less, and stays if it has another.
    fn unname(&mut self, object: u32) {
        let o = &mut self.objects[object as usize];
        o.names -= 1;
        let (v, all) = &mut self.volumes[o.on as usize];
        all.take(if o.names == 0 {
            v.need(o.held)
        } else {
            v.name()
        });
    }

    /// PATH is one more name of OBJECT, which is on the volume ON as PATH is.  If it was one
    /// already, `name` takes that one off again.
    fn another_name(&mut self, path: &RelPath, on: usize, object: Option<u32>) {
        // autorewritten
        let mut need = self.volumes[on].0.name();
        if let Some(n) = object {
            let o = &mut self.objects[n as usize];
            o.names = o.names.saturating_add(1);
        } else {
            need = need.unsure();
        }
        self.volumes[on].1.add(need);
        self.name(path, on, object);
    }

    /// PATH is one more name of FILE, if that has one on the volume ON.  Else it is a copy
    /// of where it is.  Where it is nowhere any more PATH is made only with data of its
    /// own, LEN bytes.
    fn link(&mut self, path: &RelPath, on: usize, file: Option<u64>, len: Option<u64>) {
        // autorewritten
        let to = &self.volumes[on].0;
        let has_links = to.way() != Way::Fat;
        // Where FILE was put in this set: PATH's own volume comes first.
        let puts = || {
            let volumes = iter::once(on).chain(0..self.volumes.len());
            volumes.filter_map(|v| Some((v, *self.files.get(&(file?, v))?)))
        };
        // One that isn't remembered may be there still.
        let is_there = |i: &Inode| {
            let object = i.object.map(|n| &self.objects[n as usize]);
            object.is_none_or(|o| o.names > 0)
        };
        let there = puts().find(|(_, i)| is_there(i));
        if let Some((_, i)) = there.filter(|&(v, _)| v == on && has_links) {
            return self.another_name(path, on, i.object);
        }
        // With data it is made even if FILE is gone, and is as long as that was.
        let from = there.or_else(|| len.and_then(|_| puts().next()));
        let copy = from.map(|(v, i)| i.held.copied(&self.volumes[v].0, to));
        let own = len.map(|len| Held {
            what: What::File,
            len,
            blocks: len.div_ceil(to.block),
        });
        if copy.is_none() && self.files.len() >= self.max.1 {
            // It may be a name of one that isn't remembered.
            let need = to.need(own.unwrap_or(Held::BARE)).unsure();
            self.volumes[on].1.add(need);
            return self.name(path, on, None);
        }
        // FAT has files, but nothing else that can have two names.
        let held = copy.or(own);
        if let Some(held) = held.filter(|h| has_links || h.what == What::File) {
            self.put(path, on, file, held);
        }
    }

    /// The file PATH, FILE in its set, with the data that FILL gives.
    pub(crate) fn file<T>(
        &mut self,
        path: &RelPath,
        file: Option<u64>,
        holes: Holes,
        fill: &mut dyn FnMut(&mut dyn DataSink) -> Result<T, DataError>,
    ) -> Result<T, DataError> {
        // autorewritten
        let Some(on) = self.place(path, false) else {
            return fill(&mut NullSink::default());
        };
        let v = &self.volumes[on].0;
        let out = Blocks::new(v.block);
        let mut sink = FileSink::new(&out, holes);
        let filled = fill(&mut sink);
        // Of a damaged file the start is written too.  Nothing can fail here but a
        // file that is longer than one can be, and that isn't written.
        let (len, blocks) = match sink.finish() {
            Ok(()) if v.way() == Way::Fat => (out.end.get(), out.end.get().div_ceil(v.block)),
            Ok(()) => (out.end.get(), out.n.get()),
            Err(_) => (0, 0),
        };
        let held = Held {
            what: What::File,
            len,
            blocks,
        };
        self.put(path, on, file, held);
        filled
    }

    /// The big file that SAME says it is: a link where it was there before.
    pub(crate) fn big<T>(
        &mut self,
        path: &RelPath,
        same: Option<Same>,
        holes: Holes,
        fill: &mut dyn FnMut(&mut dyn DataSink) -> Result<T, DataError>,
    ) -> Result<T, DataError> {
        // autorewritten
        let next = self.bigs.len() as u64;
        let file = same.map(|s| *self.bigs.entry(s).or_insert(next));
        let known = |f: u64| (0..self.volumes.len()).any(|v| self.files.contains_key(&(f, v)));
        if !file.is_some_and(known) {
            return self.file(path, file, holes, fill);
        }
        if let Some(on) = self.place(path, false) {
            self.link(path, on, file, Some(0)); // how long it is is known
        }
        fill(&mut NullSink::default())
    }

    /// The big file PATH isn't as it was: another name of it is written in full, as its
    /// own slices may be better.
    pub(crate) fn spoilt(&mut self, path: &RelPath) {
        let Some(n) = self.number(path.bytes()) else {
            return;
        };
        // With two it is a link to one that is right.
        if self.objects[n as usize].names == 1 {
            self.files.retain(|_, i| i.object != Some(n));
        }
    }

    /// The object E that isn't a file with data of its own.
    pub(crate) fn other(&mut self, e: &Entry) {
        // autorewritten
        if e.kind == Kind::Dir {
            return self.directory(&e.path);
        }
        let Some(on) = self.place(&e.path, false) else {
            return;
        };
        let held = match &e.kind {
            Kind::HardLink { .. } => {
                let len = e.has_data.then(|| e.size.unwrap_or(0));
                return self.link(&e.path, on, e.file, len);
            }
            // There are no others.
            _ if self.volumes[on].0.way() == Way::Fat => return,
            Kind::Symlink { target } if target.len() > FAST_LINK => Held::LONG,
            _ => Held::BARE,
        };
        self.put(&e.path, on, e.file, held);
    }

    /// The directory PATH.  mkfs made a file system's own top, and one that is there
    /// already stays.
    pub(crate) fn directory(&mut self, path: &RelPath) {
        let Some(on) = self.place(path, true) else {
            return;
        };
        let there = self.at(path.bytes());
        let there = there.is_some_and(|o| o.held.what.is_dir());
        if !there && !self.volumes[on].0.has(path.bytes()) {
            self.put(path, on, None, Held::DIR);
        }
    }

    /// PATH has the attributes ALL, if it is there.
    pub(crate) fn attributes(&mut self, path: &RelPath, all: &[Xattr]) {
        // autorewritten
        let known = self.at(path.bytes()).is_some() || self.mounted(path.bytes());
        if !known && !self.forgets() {
            return;
        }
        let bytes = |(name, value): &Xattr| (name.len() + value.len() + 24) as u64;
        let bytes = all.iter().map(bytes).fold(0, u64::saturating_add);
        if let Some(on) = self.on(path) {
            let (v, need) = &mut self.volumes[on];
            need.most = need.most.saturating_add(v.attributes(bytes));
        }
    }
}

/// How many blocks a `FileSink` has written to.
struct Blocks {
    size: u64,
    n: Cell<u64>,
    /// The first block that nothing was written to, nor to any after it.
    next: Cell<u64>,
    /// The end of the file.
    end: Cell<u64>,
}

impl Blocks {
    fn new(size: u64) -> Self {
        Self {
            size: size.max(1),
            n: Cell::new(0),
            next: Cell::new(0),
            end: Cell::new(0),
        }
    }

    /// The file is at least as long as END.
    fn reaches(&self, end: u64) {
        self.end.set(self.end.get().max(end));
    }

    /// Something was written to all of LEN bytes at AT.
    fn wrote(&self, at: u64, len: u64) {
        // autorewritten
        let end = at.saturating_add(len);
        self.reaches(end);
        if len == 0 {
            return;
        }
        let next = self.next.get();
        // From `next` on each block that it touches is new.
        let after = end.div_ceil(self.size);
        let new = after.saturating_sub((at / self.size).max(next));
        // Before `next` it goes on in a block that is counted, or it writes what
        // `FileSink` had passed over.  Then only the whole blocks are new: what is beside
        // it was written.
        let whole = (end / self.size).min(next);
        let passed = whole.saturating_sub(at.div_ceil(self.size));
        self.n.set(self.n.get().saturating_add(passed + new));
        self.next.set(next.max(after));
    }
}

impl Out for Blocks {
    fn write_all_at(&self, buf: &[u8], at: u64) -> io::Result<()> {
        self.wrote(at, buf.len() as u64);
        Ok(())
    }

    /// At once, however many there are: a crafted set can have more than fit on any disk.
    fn zeros(&self, at: u64, len: u64) -> io::Result<()> {
        self.wrote(at, len);
        Ok(())
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        self.reaches(len);
        Ok(())
    }

    fn block(&self) -> u64 {
        self.size
    }

    fn punch(&self, _: u64, _: u64) -> io::Result<()> {
        Ok(()) // It has no room of its own.
    }
}

/// Counts the bytes, and hands them on.
pub(crate) struct Both<'a>(pub &'a mut NullSink, pub &'a mut dyn DataSink);

impl DataSink for Both<'_> {
    fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
        self.0.data(buf)?;
        self.1.data(buf)
    }
    fn hole(&mut self, len: u64) -> Result<(), SinkError> {
        self.0.hole(len)?;
        self.1.hole(len)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::afio::tests as afio;
    use crate::media::{Format, Medium, Place as At, Records, SetFile};
    use crate::slices::BigFile;
    use crate::target::testing::{Tmp, as_root, mount_tmpfs, rel, run};
    use crate::unpack::tests::big_file;
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;

    const KIB: u64 = 1 << 10;
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;

    // What the tests are made of.

    /// The blocks of SIZE that PIECES (`Err`: a hole) take: `write`'s tests hold it
    /// against files on a disk.
    pub(crate) fn blocks(size: u64, holes: Holes, pieces: &[Result<&[u8], u64>]) -> u64 {
        let out = Blocks::new(size);
        write_all(&out, holes, pieces);
        out.n.get()
    }

    fn write_all(out: &dyn Out, holes: Holes, pieces: &[Result<&[u8], u64>]) {
        let mut sink = FileSink::new(out, holes);
        for piece in pieces {
            match piece {
                Ok(data) => sink.data(data).unwrap(),
                Err(hole) => sink.hole(*hole).unwrap(),
            }
        }
        sink.finish().unwrap();
    }

    /// A KIND of file system at each of AT, with blocks of 4 KiB, which keeps no file in
    /// its inode.
    fn volume(kind: &str, at: &[&str]) -> Volume {
        Volume {
            at: at.iter().map(|a| a.as_bytes().to_vec()).collect(),
            packs: false,
            ..Volume::new(kind, 4 * KIB)
        }
    }

    /// The count for one KIND of file system, which has all.
    fn room(kind: &str) -> Room {
        Room::new(vec![volume(kind, &[""])])
    }

    /// Gives LEN bytes that are no hole.
    fn ones(len: usize) -> impl FnMut(&mut dyn DataSink) -> Result<(), DataError> {
        move |out| Ok(out.data(&vec![1; len])?)
    }

    fn put(room: &mut Room, path: &str, file: u64, len: usize) {
        let fill = &mut ones(len);
        room.file(&rel(path), Some(file), Holes::Unknown, fill)
            .unwrap();
    }

    fn entry(path: &str, kind: Kind, file: Option<u64>) -> Entry {
        // autorewritten
        Entry {
            path: rel(path),
            kind,
            file,
            has_data: false,
            uid: 0,
            gid: 0,
            mode: 0o644,
            mtime: crate::entry::Time::default(),
            atime: None,
            xattrs: Vec::new(),
            acl_access: Vec::new(),
            acl_default: Vec::new(),
            size: None,
        }
    }

    fn hard_link(path: &str, file: u64) -> Entry {
        // Whom it names doesn't matter: its number says it.
        entry(path, Kind::HardLink { to: rel("x") }, Some(file))
    }

    fn link(room: &mut Room, path: &str, file: u64) {
        room.other(&hard_link(path, file));
    }

    /// A link that comes with data of its own, as long as its header says.
    fn link_with_data(room: &mut Room, path: &str, file: u64, size: Option<u64>) {
        room.other(&Entry {
            has_data: true,
            size,
            ..hard_link(path, file)
        });
    }

    fn symlink(room: &mut Room, path: &str, long: usize) {
        let target = vec![b'a'; long];
        room.other(&entry(path, Kind::Symlink { target }, None));
    }

    fn fifo(room: &mut Room, path: &str, file: Option<u64>) {
        room.other(&entry(path, Kind::Fifo, file));
    }

    fn dir(room: &mut Room, path: &str) {
        room.other(&entry(path, Kind::Dir, None));
    }

    /// The big file with the inode INO, which has other names.
    fn same(ino: u64) -> Option<Same> {
        Same::of(&big_file("/a", ino, 4).info)
    }

    fn put_big(room: &mut Room, path: &str, same: Option<Same>, len: usize) {
        room.big(&rel(path), same, Holes::AsGiven, &mut ones(len))
            .unwrap();
    }

    /// PATH has an attribute that takes so many BYTES with its name.
    fn attribute(room: &mut Room, path: &str, bytes: usize) {
        let name = b"user.a".to_vec();
        let value = vec![1; bytes - 24 - name.len()];
        room.attributes(&rel(path), &[(name, value)]);
    }

    /// Of each volume its likely and least blocks, and its files.
    fn needs(room: &Room) -> Vec<(u64, u64, u64)> {
        let blocks = |n: u64| n / (4 * KIB);
        let all = room.needs();
        all.map(|n| (blocks(n.likely), blocks(n.least), n.files))
            .collect()
    }

    /// What the first volume needs.
    fn need(room: &Room) -> Need {
        room.needs().next().unwrap()
    }

    /// Likely, least and most in blocks of 4 KiB, without what so many NAMES of one byte
    /// take.
    fn in_blocks(need: Need, names: u64) -> [u64; 3] {
        let most = need.most - names * in_directory(1);
        [need.likely, need.least, most].map(|n| {
            assert_eq!(n % (4 * KIB), 0, "{need:?}");
            n / (4 * KIB)
        })
    }

    /// A backup in DIR: SETS are the data of each and its list, BIGS the big files.
    fn media(dir: &Path, sets: &[(Vec<u8>, &str)], bigs: Vec<BigFile>) -> Media {
        // autorewritten
        let file = |rel: String, data: &[u8]| {
            fs::write(dir.join(&rel), data).unwrap();
            At { medium: 0, rel }
        };
        let sets = (0..).zip(sets).map(|(number, (data, list))| SetFile {
            number,
            format: Format::Afio,
            codec: None,
            place: file(format!("{number}.afio"), data),
            size: data.len() as u64,
            filelist: Some(file(format!("filelist.{number}"), list.as_bytes())),
            xattrs: None,
            acls: None,
        });
        Media {
            sets: sets.collect(),
            discs: vec![Medium {
                number: 1,
                dir: dir.into(),
            }],
            serial: None,
            records: Records::default(),
            bigs,
            missing_bigs: Vec::new(),
            short_lists: false,
            big_xattrs: None,
            big_acls: None,
            log: None,
            record_files: BTreeMap::new(),
            notes: Vec::new(),
        }
    }

    /// The layout's place for V, which holds so many BYTES.
    fn layout_place(v: Volume, bytes: u64) -> Place {
        // autorewritten
        Place {
            at: "/srv".into(),
            also: Vec::new(),
            called: "ext4 on vda1".into(),
            volume: v,
            holds: Holds {
                bytes,
                most: bytes,
                files: 1,
                most_files: 1,
            },
            used: None,
            fit: Some("vda=fill".into()),
        }
    }

    // By the lists.

    #[test]
    fn a_path_is_on_the_deepest_and_the_last_that_is_mounted_there() {
        // autorewritten
        let all = [&[""][..], &["srv", "home"], &["srv/a"], &["srv"]];
        let all = all.map(|at| volume("ext4", at));
        for (path, want) in [
            ("", 0),
            ("usr", 0),
            ("srvs", 0),
            ("home/a", 1),
            ("srv", 3),
            ("srv/b", 3),
            ("srv/a", 2),
            ("srv/a/b", 2),
        ] {
            assert_eq!(on(&all, path.as_bytes()), Some(want), "{path}");
        }
        assert_eq!(on(&all[1..], b"usr"), None);
        let places: [&[u8]; 5] = [b"srv", b"", b"srv/a", b"srv/a", b"srv"];
        let deepest = |path| deepest(places.into_iter(), path);
        assert_eq!(deepest(b"srv/a/b"), Some(3));
        assert_eq!([deepest(b"srv/b"), deepest(b"b")], [Some(4), Some(1)]);
    }

    #[test]
    fn a_rough_count_takes_whole_sets_of_one_file_system() {
        // autorewritten
        let mut names = Names::default();
        for (dirs, n) in [
            ("", 3),
            (" usr", 5),
            ("usr", 100),
            ("home", 7),
            ("home usr", 1000),
            ("var/log", 20),
        ] {
            let dirs = dirs.split(' ').map(Into::into).collect();
            names.sets.insert(dirs, n);
        }
        // One of no directory is nowhere.
        names.sets.insert(Vec::new(), 10_000);
        names.big_bytes = [("", 5), ("usr", 6), ("home", 7)]
            .map(|(d, n)| (d.to_string(), n))
            .into();
        let rough_of = |all: &[&[&str]]| {
            let all: Vec<Volume> = all.iter().map(|at| volume("ext4", at)).collect();
            rough(&names, &all.iter().collect::<Vec<_>>())
        };
        let sets = |n: u64| n * 20 * MIB;
        let got = rough_of(&[&[""], &["home"]]);
        assert_eq!(got, [sets(128) + 11, sets(7) + 7]);
        let got = rough_of(&[&[""], &["home"], &["usr"], &["var"]]);
        assert_eq!(got, [sets(3) + 5, sets(7) + 7, sets(100) + 6, sets(20)]);
        // One file system at two places.
        let got = rough_of(&[&[""], &["home", "usr"]]);
        assert_eq!(got, [sets(23) + 5, sets(1107) + 13]);
        // Where only a part of a set goes to any of them, it counts for none.
        assert_eq!(rough_of(&[&["home"]]), [sets(7) + 7]);
    }

    #[test]
    fn a_big_file_took_what_slice_0_says_but_no_more_than_all_of_it() {
        // autorewritten
        let of = |name: &str, ino, size, blocks| {
            let mut b = big_file(name, ino, size);
            b.info.blocks = blocks;
            b
        };
        let mut dir = of("/dir", 5, 4096, 8);
        dir.info.mode = 0o040_700;
        let mut alone = of("/alone", 1, 5000, 9);
        alone.info.nlink = 1;
        let all = vec![
            of("//sparse", 1, 5000, 9),
            of("/its-other-name", 1, 5000, 9),
            alone,
            // With what ext2 needed to find its blocks.
            of("full", 2, 5000, 24),
            of("/dev/sda1", 3, 5000, 9),
            dir,
        ];
        let media = media(Path::new("/"), &[], all);
        let got: Vec<_> = bigs(&media).collect();
        let want: [(&[u8], u64); 3] = [(b"sparse", 4608), (b"alone", 4608), (b"full", 8192)];
        assert_eq!(got, want);
    }

    #[test]
    fn the_quick_count_adds_the_names_the_sets_and_the_big_files() {
        // autorewritten
        let tmp = Tmp::new("room-lists");
        let mut dir = big_file("/home/dir", 9, GIB);
        dir.info.mode = 0o040_700;
        let bigs = vec![
            big_file("/home/big", 1, MIB),
            big_file("/home/big2", 1, MIB),
            // There it is a file once more.
            big_file("/srv/big", 1, MIB),
            big_file("/none/big", 2, GIB),
            dir,
        ];
        let small = "/srv/a\n".repeat(2000);
        let sets = [
            // Longer than usual.
            (vec![0; 30 << 20], "/home/a\n/srv/a\n"),
            (Vec::new(), "/none/a\n"),
            // Of this one nobody knows where it goes.
            (Vec::new(), ""),
            // Each can have been in its inode, where Mondo doesn't count it.
            (Vec::new(), &small),
        ];
        let mut media = media(&tmp.0, &sets, bigs);
        let volumes = [volume("ext4", &["home"]), volume("xfs", &["srv"])];
        let all = at_worst(&media, &volumes).unwrap();

        let names = |all: &[&str]| all.iter().map(|n| in_directory(n.len())).sum::<u64>();
        let home = names(&["home/a", "home/big", "home/big2", "home/dir"]);
        let home = home + (30 + 20 + 1) * MIB;
        let srv = 2001 * names(&["srv/a"]) + names(&["srv/big"]);
        let srv = srv + (30 + 20 + 1 + 16) * MIB + 2000 * (4096 + 512);
        let more = |n: u64| n + n / 100 * 15;
        assert_eq!(all, [(more(home), 4), (more(srv), 2002)]);

        media.short_lists = true;
        assert_eq!(at_worst(&media, &volumes), None);
    }

    // unpack's question.

    /// Of one file system that is mounted twice the room counts once, and a tmpfs without a
    /// limit says that it has nothing at all.
    #[test]
    fn a_target_says_what_it_has() {
        // autorewritten
        let name = "room::tests::a_target_says_what_it_has";
        let Some(t) = as_root(name) else {
            return;
        };
        let top = t.0.join("t");
        mount_tmpfs(&top, "size=1m,nr_inodes=77,mode=755");
        for dir in ["a", "b", "c"] {
            fs::create_dir(top.join(dir)).unwrap();
        }
        mount_tmpfs(&top.join("a"), "size=0,nr_inodes=0");
        let at = |dir: &str| top.join(dir).to_str().unwrap().to_string();
        run("mount", &["--bind", &at("a"), &at("b")]);
        mount_tmpfs(&top.join("c"), "size=2m");
        let target = Target::open(&top, &[]).unwrap();
        let all = volumes(&target.mounts, &[]);
        let page = 4096_u64.max(all[0].1.block);
        let at: Vec<String> = all.iter().map(|(_, v, _)| v.show()).collect();
        assert_eq!(at, ["/", "/a and /b", "/c"]);
        let holds: Vec<Holds> = all.iter().map(|a| a.2).collect();
        assert!(holds[0].bytes <= MIB && holds[0].bytes > MIB - 8 * page);
        assert_eq!(holds[0].files, 77 - 4);
        assert_eq!((holds[1].bytes, holds[1].files), (u64::MAX, u64::MAX));
        assert!(holds[2].bytes > MIB && holds[2].bytes <= 2 * MIB);
        assert!(
            holds
                .iter()
                .all(|h| (h.most, h.most_files) == (h.bytes, h.files))
        );

        // The layout knows what it is, and the mount where, and how large its blocks are.
        let Holds { bytes, files, .. } = holds[2];
        for (kind, want) in [
            ("ext4", (bytes, bytes, files, files)),
            ("xfs", (bytes, bytes + 64 * 1024, files, files)),
            ("btrfs", (bytes - bytes / 8, u64::MAX, files, files)),
            ("f2fs", (bytes, bytes, u64::MAX, u64::MAX)),
        ] {
            let of_layout = Volume {
                at: vec![b"x".into(), b"c".into()],
                inode: 1024,
                map: true,
                ..Volume::new(kind, 512)
            };
            let place = layout_place(of_layout.clone(), 0);
            let (_, v, h) = volumes(&target.mounts, &[place]).pop().unwrap();
            assert_eq!((h.bytes, h.most, h.files, h.most_files), want, "{kind}");
            let here = Volume {
                at: vec![b"c".into()],
                block: all[2].1.block,
                ..of_layout
            };
            assert_eq!(v, here);
        }
    }

    /// Room for all their data isn't enough, and neither are inodes for all of them.
    #[test]
    fn a_target_with_too_little_of_either_is_refused() {
        // autorewritten
        let name = "room::tests::a_target_with_too_little_of_either_is_refused";
        let Some(t) = as_root(name) else {
            return;
        };
        let names: Vec<String> = (0..30).map(|n| format!("f{n}")).collect();
        let mut set: Vec<Vec<u8>> = names
            .iter()
            .map(|n| afio::plain(n.as_bytes(), b"x"))
            .collect();
        set.push(afio::trailer(0));
        let list = format!("/{}\n", names.join("\n/"));
        let media = media(&t.0, &[(set.concat(), &list)], Vec::new());
        let enough = |size: &str, inodes: u32| {
            let top = t.0.join(format!("{size}-{inodes}"));
            mount_tmpfs(&top, &format!("size={size},nr_inodes={inodes},mode=755"));
            let target = Target::open(&top, &[]).unwrap();
            enough(&media, &Tools::default(), &target, &[])
        };
        // One inode is the top's.
        assert_eq!(enough("64m", 31), Ok(Vec::new()));
        for (size, inodes, lacks) in [
            (
                "64m",
                30,
                "are 30 files, directories and links, and 29 inodes are free.",
            ),
            ("64k", 31, "take about "),
        ] {
            let refused = enough(size, inodes).unwrap_err();
            assert_eq!(refused.code, "no_room");
            let start = format!("the files don't fit on / (tmpfs): they {lacks}");
            assert!(refused.text.starts_with(&start), "{}", refused.text);
        }
    }

    /// The report of `enough` for a target with so much free.
    #[test]
    fn the_refusal_names_what_is_too_little() {
        // autorewritten
        let v = volume("ext4", &["", "srv"]);
        let m = Mount {
            at: rel("."),
            dev: Vec::new(),
            root: b"/".into(),
            fstype: "ext4".into(),
            dir: fs::File::open("/").unwrap(),
            fat: false,
            noted: false,
        };
        let need = Need {
            likely: 10 * MIB,
            least: 10 * MIB,
            most: 11 * MIB,
            files: 1000,
            least_files: 1000,
        };
        let holds = |bytes, files| Holds {
            bytes,
            most: bytes,
            files,
            most_files: files,
        };
        let of = |bytes, files| judge(&m, &v, holds(bytes, files), need, None);
        let why = "That can be more than on the old machine, since a file with several names (hard \
                   links) comes back as one file for each of Mondo's sets that has a name of it.  \
                   What to do: ";
        assert_eq!(of(20 * MIB, 1000), Ok(None));
        let refused = of(9 * MIB, 1000).unwrap_err();
        let want = format!(
            "the files don't fit on / and /srv (ext4): they take about 10 MiB (10485760 bytes), and \
             9 MiB (9437184 bytes) are free.  {why}restore into a larger one.  `bko-mondo check \
             --layout FILE` says what makes it larger.  Nothing was unpacked"
        );
        assert_eq!((refused.code, refused.text), ("no_room", want));
        let close = of(11 * MIB, 1000).unwrap().unwrap();
        let want = "the files may not fit on / and /srv (ext4): they take about 10 MiB (10485760 \
                    bytes), and up to 11 MiB (11534336 bytes) with their directories and \
                    attributes, and 11 MiB (11534336 bytes) are free";
        assert_eq!(close, want);

        // With too few inodes a larger disk doesn't help.
        let text = of(20 * MIB, 999).unwrap_err().text;
        let start = "the files don't fit on / and /srv (ext4): they are 1000 files, directories \
                     and links, and 999 inodes are free.  That can";
        assert!(text.starts_with(start), "{text}");
        assert!(text.contains("`mkfs.ext4 -N 1100`"), "{text}");
        let both = of(9 * MIB, 999).unwrap_err().text;
        let lacks = "bytes) are free.  And they are 1000 files";
        assert!(both.contains(lacks), "{both}");
        assert!(both.contains("`mkfs.ext4 -N 1100`"), "{both}");

        // Of a btrfs nobody can say it.
        let v = volume("btrfs", &[""]);
        let unknown = Holds {
            bytes: MIB,
            most: u64::MAX,
            ..holds(0, u64::MAX)
        };
        let close = judge(&m, &v, unknown, need, None).unwrap().unwrap();
        // All that is likely is too much already.
        let want = format!(
            "the files may not fit on / (ext4): they take about 10 MiB (10485760 bytes), and 1 MiB \
             (1048576 bytes) are free.  It can't be told beforehand: {BTRFS}"
        );
        assert_eq!(close, want);

        // The layout has a name for it, and says how large it is when it is new.
        let v = volume("ext4", &["srv"]);
        let need = Need {
            most: 10 * GIB,
            least: 10 * GIB,
            ..need
        };
        let of = |files| {
            let place = layout_place(v.clone(), 8 * GIB);
            let text = judge(&m, &v, holds(0, files), need, Some(&place))
                .unwrap_err()
                .text;
            assert!(text.contains("fit on /srv (ext4 on vda1): "), "{text}");
            text
        };
        let text = of(1000);
        let remedy = "What to do: restore onto a disk that is at least 3 GiB larger than the old \
                      one, with `--fit vda=fill` in";
        assert!(text.contains(remedy), "{text}");
        let text = of(999);
        assert!(
            text.contains("What to do: a larger disk alone doesn't help"),
            "{text}"
        );
    }

    // A file system.

    /// btrfs can hold more than it shows, and NILFS2 finds room later: neither ever makes a
    /// `No` of its own, nor a `Yes` with what they keep.
    #[test]
    fn what_a_file_system_keeps_for_itself_is_no_room() {
        // autorewritten
        let kept = |kind: &str, n: u64| Volume::new(kind, 4096).kept(n);
        assert_eq!(kept("btrfs", 8 * GIB), GIB);
        assert_eq!(kept("btrfs", 800 * GIB), 3 * GIB);
        assert_eq!(kept("nilfs2", 100 * GIB), GIB * 8);
        for kind in ["ext4", "xfs", "vfat", "tmpfs", "f2fs", "jfs", "reiserfs"] {
            assert_eq!(kept(kind, 100 * GIB), 0, "{kind}");
        }
        let sure = |kind: &str| Volume::new(kind, 4096).takes_all();
        assert_eq!(
            ["btrfs", "nilfs2", "reiserfs", "f2fs", "ext4"].map(sure),
            [false, false, false, true, true]
        );
        // F2FS says how many nodes there may be by its free blocks.
        let inodes = |kind: &str| Volume::new(kind, 4096).inodes(5);
        assert_eq!(
            ["btrfs", "nilfs2", "f2fs", "ext4"].map(inodes),
            [5, 5, u64::MAX, 5]
        );
    }

    /// A new XFS has 64 inodes, of which 61 are free and in none of `statfs`'s free blocks.
    #[test]
    fn the_first_inodes_of_an_xfs_are_there_already() {
        let made = |kind| volume(kind, &[""]).made();
        assert_eq!(["xfs", "ext4", "tmpfs"].map(made), [64 * 512, 0, 0]);
    }

    /// What the reviewer's 75,402 files of 100 bytes took on XFS: 294 MiB of data, and the
    /// inodes.
    #[test]
    fn where_inodes_are_among_the_data_they_count() {
        // autorewritten
        for (kind, own_least, own, own_most) in [
            ("xfs", 256, 512, 512),
            ("jfs", 256, 512, 512),
            ("ext2", 0, 0, 0),
            ("ext3", 0, 0, 0),
            ("ext4", 0, 0, 0),
            ("vfat", 0, 0, 0),
            ("msdos", 0, 0, 0),
            ("exfat", 0, 0, 0),
            ("tmpfs", 0, 0, 0),
            ("btrfs", 0, 1024, 4096),
            ("f2fs", 4096, 4096, 4096),
            ("nilfs2", 0, 256, 512),
            // One that nobody thought of.
            ("reiserfs", 0, 1024, 4096),
        ] {
            let mut room = room(kind);
            put(&mut room, "f", 0, 100);
            dir(&mut room, "d");
            let need = need(&room);
            let names = 2 * in_directory(1);
            let least = 4096 + 2 * own_least;
            let want = (8192 + 2 * own, least, 8192 + 2 * own_most + names);
            assert_eq!((need.likely, need.least, need.most), want, "{kind}");
            assert_eq!((need.files, need.least_files), (2, 2));
        }
        // Twice an entry of ext4's or XFS's, with its number and the list of them.
        assert_eq!((in_directory(1), in_directory(255)), (50, 558));
        // No file system has blocks of nothing.
        assert_eq!(Volume::new("ext4", 0).block, 1);
    }

    #[test]
    fn an_inode_among_the_data_is_certain() {
        // autorewritten
        let least = |inode: Option<u64>| {
            let mut v = volume("xfs", &[""]);
            v.inode_least = inode.unwrap_or(v.inode_least);
            let mut room = Room::new(vec![v]);
            put(&mut room, "f", 0, 100);
            dir(&mut room, "d");
            symlink(&mut room, "l", 1);
            need(&room).least
        };
        assert_eq!(least(None), 4096 + 3 * 256);
        assert_eq!(least(Some(2048)), 4096 + 3 * 2048);
    }

    #[test]
    fn what_may_be_in_an_inode_is_not_certain() {
        let mut room = Room::new(vec![Volume {
            packs: true,
            ..volume("ext4", &[""])
        }]);
        put(&mut room, "a", 0, 1024);
        assert_eq!(needs(&room), [(1, 0, 1)]);
        put(&mut room, "b", 1, 1025);
        assert_eq!(needs(&room), [(2, 1, 2)]);
    }

    /// F2FS has a block for each file, with room for a small one in it.
    #[test]
    fn a_small_file_on_f2fs_takes_one_block() {
        // autorewritten
        let need = |len: usize| {
            let mut room = Room::new(vec![Volume {
                at: vec![Vec::new()],
                ..Volume::new("f2fs", 4 * KIB)
            }]);
            put(&mut room, "f", 0, len);
            in_blocks(need(&room), 1)
        };
        assert_eq!(need(0), [1, 1, 1]);
        assert_eq!(need(100), [1, 1, 2]);
        assert_eq!(need(3692), [1, 1, 2]);
        assert_eq!(need(3693), [2, 2, 2]);
        assert_eq!(need(40_000), [11, 11, 11]);
        // With so many blocks others have to list them.
        assert_eq!(need(870 * 4096), [871, 871, 871]);
        assert_eq!(need(871 * 4096), [875, 872, 875]);
    }

    #[test]
    fn what_a_file_system_needs_to_find_the_blocks_counts() {
        // autorewritten
        let need_on = |v: Volume, data: &[u8]| {
            let mut room = Room::new(vec![v]);
            let fill = &mut |out: &mut dyn DataSink| Ok(out.data(data)?);
            room.file(&rel("f"), None, Holes::Had, fill).unwrap();
            need(&room)
        };
        let need = |kind, data: &[u8]| in_blocks(need_on(volume(kind, &[""]), data), 1);
        // 20 blocks of 4 KiB, of which the inode has 12, and 1044 with another level.
        let full = vec![1; 1044 * 4096];
        assert_eq!(need("ext2", &full[..12 * 4096]), [12, 12, 12]);
        assert_eq!(need("ext2", &full[..20 * 4096]), [21, 20, 21]);
        assert_eq!(need("ext3", &full), [1047, 1044, 1047]);
        assert_eq!(need("ext4", &full), [1044, 1044, 1044]);
        // Of one with holes nobody has counted the pieces.
        let mut holes = vec![0; 1044 * 4096];
        holes[0] = 1;
        assert_eq!(need("ext2", &holes), [1, 1, 4]);
        assert_eq!(need("ext4", &holes), [1, 1, 3]);

        // NILFS2 has room for 6 in the inode; which takes 256 bytes, or 512.
        let nilfs2 = |blocks: usize| {
            let mut need = need_on(volume("nilfs2", &[""]), &full[..blocks * 4096]);
            (need.likely, need.most) = (need.likely - 256, need.most - 512);
            in_blocks(need, 1)
        };
        assert_eq!(nilfs2(6), [6, 6, 6]);
        assert_eq!(nilfs2(7), [10, 7, 10]);
        assert_eq!(nilfs2(200), [203, 200, 203]);
        assert_eq!(nilfs2(201), [205, 201, 205]);
        // A map goes by what the layout says of the file system, not by its name.
        let mapped = Volume {
            map: true,
            ..volume("ext4", &[""])
        };
        assert_eq!(
            in_blocks(need_on(mapped, &full[..20 * 4096]), 1),
            [21, 20, 21]
        );
        let mapped = Volume {
            map: true,
            ..volume("tmpfs", &[""])
        };
        assert_eq!(
            in_blocks(need_on(mapped, &full[..20 * 4096]), 1),
            [21, 20, 21]
        );
    }

    /// The last number that fits the inode, and the first that doesn't.
    #[test]
    fn attributes_that_do_not_fit_an_inode_count_at_most() {
        // autorewritten
        for (kind, bytes, want) in [
            ("ext4", 96, 0),
            ("ext4", 97, 4096),
            ("ext4", 4097, 8192),
            ("xfs", 102, 0),
            // It has a tree for them.
            ("xfs", 103, 8192),
            ("xfs", 5000, 12_288),
            ("f2fs", 150, 0),
            ("f2fs", 151, 4096),
            ("btrfs", 40, 80),
            ("tmpfs", 9000, 0),
            ("vfat", 9000, 0),
            ("nilfs2", 9000, 0),
        ] {
            let mut room = room(kind);
            put(&mut room, "f", 0, 1);
            let bare = need(&room);
            attribute(&mut room, "f", bytes);
            let most = bare.most + want;
            assert_eq!(need(&room), Need { most, ..bare }, "{kind} {bytes}");
        }
        // All that one file has goes to one place.
        let mut room = room("ext4");
        put(&mut room, "f", 0, 1);
        let bare = need(&room);
        let one = (b"security.selinux".to_vec(), vec![1; 20]);
        room.attributes(&rel("f"), &[one.clone()]);
        assert_eq!(need(&room), bare);
        room.attributes(&rel("f"), &[one.clone(), one]);
        assert_eq!(need(&room).most, bare.most + 4096);
    }

    // Need and holds.

    #[test]
    fn it_fits_or_not_or_it_is_too_close() {
        // autorewritten
        let need = |likely, least, most| Need {
            likely,
            least,
            most,
            files: 100,
            least_files: 90,
        };
        let holds = |bytes, most| Holds {
            bytes,
            most,
            files: 100,
            most_files: 100,
        };
        for (n, holds, want) in [
            (need(1000, 1000, 1000), holds(1030, 1030), Fits::Yes),
            (need(1000, 1000, 1000), holds(1029, 1029), Fits::Unsure),
            (need(1000, 1000, 1000), holds(1000, 1000), Fits::Unsure),
            (need(1000, 1000, 1000), holds(999, 999), Fits::No),
            // Not for certain: the small ones, or what it holds.
            (need(1000, 900, 1000), holds(950, 950), Fits::Unsure),
            (need(1000, 1000, 1000), holds(950, 1000), Fits::Unsure),
            // It has to fit with all that it can take.
            (need(1000, 1000, 1100), holds(1129, 1129), Fits::Unsure),
            (need(1000, 1000, 1100), holds(1133, 1133), Fits::Yes),
            (need(1000, 900, 900), holds(1029, 1029), Fits::Unsure),
            (need(0, 0, 0), holds(0, 0), Fits::Yes),
            // What is too much for certain never fits.
            (need(1000, 1000, 1000), holds(2000, 999), Fits::No),
        ] {
            assert_eq!(n.fits(holds), want, "{n:?} {holds:?}");
            assert_eq!(n.fits_bytes(holds), want, "{n:?} {holds:?}");
        }
        for (files, most_files, want) in [
            (100, 100, Fits::Yes),
            (99, 99, Fits::Unsure),
            (99, u64::MAX, Fits::Unsure),
            (89, 89, Fits::No),
            (u64::MAX, u64::MAX, Fits::Yes),
            (100, 89, Fits::No),
        ] {
            let holds = Holds {
                files,
                most_files,
                ..holds(2000, 2000)
            };
            let need = need(1000, 1000, 1000);
            assert_eq!(need.fits(holds), want, "{files}");
            assert_eq!(need.fits_files(holds), want, "{files}");
            assert_eq!(need.fits_bytes(holds), Fits::Yes);
        }
    }

    // The count.

    #[test]
    fn each_file_counts_where_it_goes_and_the_last_at_a_path() {
        // autorewritten
        let volumes = ["", "home", "boot", "boot/efi"].map(|at| volume("ext4", &[at]));
        let mut room = Room::new(volumes.into());
        put(&mut room, "bin/a", 0, 5000);
        put(&mut room, "homes/a", 1, 1);
        put(&mut room, "home/a", 2, 1);
        put(&mut room, "boot/efi/EFI/a", 3, 9000);
        // With /bin, /homes and /boot/efi/EFI, which `unpack` makes for them.
        assert_eq!(needs(&room), [(5, 3, 4), (1, 1, 1), (0, 0, 0), (4, 3, 2)]);
        // The archive has it once more.
        put(&mut room, "bin/a", 4, 1);
        assert_eq!(needs(&room)[0], (4, 2, 4));
        fifo(&mut room, "bin/a", Some(5));
        assert_eq!(needs(&room)[0], (3, 1, 4));
        // A file system has its own top.
        for (path, want, files) in [
            ("home", 3, 4),
            ("bin", 3, 4),
            ("etc", 4, 5),
            ("etc", 4, 5),
            ("boot/efi", 4, 5),
            (".", 4, 5),
        ] {
            dir(&mut room, path);
            assert_eq!(needs(&room)[0], (want, 1, files), "{path}");
        }
        assert_eq!(needs(&room)[1..], [(1, 1, 1), (0, 0, 0), (4, 3, 2)]);
        symlink(&mut room, "l", 59);
        assert_eq!(needs(&room)[0], (4, 1, 6));
        symlink(&mut room, "l", 60);
        assert_eq!(needs(&room)[0], (5, 1, 6));
    }

    /// Each name takes room in its directory, and once is enough.
    #[test]
    fn a_name_counts_in_its_directory() {
        // autorewritten
        let mut room = room("ext4");
        put(&mut room, "usr/share/abc", 0, 5000);
        let names = ["usr", "share", "abc"].map(|n| in_directory(n.len()));
        let names = names.iter().sum::<u64>();
        let blocks = |n: u64| n * 4096;
        assert_eq!(need(&room).most, blocks(4) + names);
        put(&mut room, "usr/share/abc", 1, 1);
        assert_eq!(need(&room).most, blocks(3) + names);
        link(&mut room, "usr/ab", 1);
        assert_eq!(need(&room).most, blocks(3) + names + in_directory(2));
    }

    #[test]
    fn a_link_takes_nothing_but_on_another_file_system() {
        // autorewritten
        let mut fat = volume("vfat", &["efi"]);
        fat.block = 16 * KIB;
        let ext = |at| volume("ext4", &[at]);
        let mut room = Room::new(vec![ext(""), ext("home"), fat]);
        put(&mut room, "a", 7, 5000);
        link(&mut room, "b", 7);
        assert_eq!(needs(&room)[0], (2, 2, 1));
        // There it is a copy, which the next name is linked to.
        link(&mut room, "home/a", 7);
        link(&mut room, "home/b", 7);
        assert_eq!(needs(&room)[..2], [(2, 2, 1), (2, 2, 1)]);
        // FAT has no links.
        link(&mut room, "efi/a", 7);
        link(&mut room, "efi/b", 7);
        assert_eq!(needs(&room)[2], (8, 8, 2));
        // Of a link too: it has no data.
        fifo(&mut room, "l", Some(8));
        link(&mut room, "home/l", 8);
        assert_eq!(needs(&room)[..2], [(2, 2, 2), (2, 2, 2)]);
        // But FAT has nothing of that kind.
        link(&mut room, "efi/l", 8);
        assert_eq!(needs(&room)[2], (8, 8, 2));
        // In the next set, and among the big files, the numbers are other files'.  A link
        // to none isn't made.
        room.next_set();
        link(&mut room, "c", 7);
        assert_eq!(needs(&room)[0], (2, 2, 2));
        put(&mut room, "c", 0, 1);
        room.next_set();
        put_big(&mut room, "d", same(1), 5000);
        assert_eq!(needs(&room)[0], (5, 5, 4));
    }

    /// Its blocks can be larger there, and FAT has no holes.
    #[test]
    fn a_copy_takes_the_blocks_of_where_it_is() {
        // autorewritten
        let mut fat = volume("vfat", &["efi"]);
        fat.block = 16 * KIB;
        let mut room = Room::new(vec![volume("ext4", &[""]), fat]);
        let fill = &mut |out: &mut dyn DataSink| {
            out.data(&[1; 4096])?;
            Ok(out.hole(96 * KIB)?)
        };
        room.file(&rel("a"), Some(0), Holes::AsGiven, fill).unwrap();
        assert_eq!(needs(&room), [(1, 1, 1), (0, 0, 0)]);
        link(&mut room, "efi/a", 0);
        assert_eq!(needs(&room)[1], (28, 28, 1));
        // From there it is no larger than it is long.
        put(&mut room, "efi/b", 1, 5000);
        assert_eq!(needs(&room)[1], (32, 32, 2));
        link(&mut room, "b", 1);
        assert_eq!(needs(&room)[0], (3, 3, 2));
    }

    /// star writes some sets twice: each name then comes again.
    #[test]
    fn a_file_stays_as_long_as_it_has_a_name() {
        // autorewritten
        let mut room = room("ext4");
        put(&mut room, "a", 1, 5000);
        link(&mut room, "b", 1);
        link(&mut room, "b", 1);
        assert_eq!(needs(&room), [(2, 2, 1)]);
        put(&mut room, "a", 2, 9000);
        assert_eq!(needs(&room), [(5, 5, 2)]);
        link(&mut room, "b", 2);
        assert_eq!(needs(&room), [(3, 3, 1)]);
        // All its names went to others before one more came: it has data of its own.
        put(&mut room, "a", 3, 1);
        put(&mut room, "b", 4, 1);
        assert_eq!(needs(&room), [(2, 2, 2)]);
        link(&mut room, "c", 2);
        assert_eq!(needs(&room), [(2, 2, 2)]);
        link_with_data(&mut room, "c", 2, None);
        assert_eq!(needs(&room), [(5, 5, 3)]);
        // Of one that came without any it is the header that says how long it is.
        link_with_data(&mut room, "d", 9, Some(4097));
        assert_eq!(needs(&room), [(7, 7, 4)]);
    }

    #[test]
    fn on_a_tmpfs_each_name_has_an_inode() {
        // autorewritten
        let mut room = room("tmpfs");
        put(&mut room, "a", 0, 5000);
        link(&mut room, "b", 0);
        link(&mut room, "c", 0);
        link(&mut room, "c", 0);
        let files = |room: &Room| (need(room).files, need(room).least_files);
        assert_eq!(files(&room), (3, 3));
        put(&mut room, "a", 1, 1);
        assert_eq!(files(&room), (3, 3));
        put(&mut room, "b", 2, 1);
        put(&mut room, "c", 3, 1);
        assert_eq!(files(&room), (3, 3));
        assert_eq!(needs(&room), [(3, 3, 3)]);
        // Past the memory for the paths this may be a name that it had before.
        room.max.0 = 3;
        put(&mut room, "d", 4, 1);
        link(&mut room, "e", 4);
        assert_eq!(files(&room), (5, 3));
    }

    #[test]
    fn a_file_system_that_is_mounted_twice_has_its_room_once() {
        // autorewritten
        let mut room = Room::new(vec![
            volume("ext4", &["", "srv/x"]),
            volume("ext4", &["srv"]),
        ]);
        put(&mut room, "a", 0, 1);
        put(&mut room, "srv/a", 1, 1);
        put(&mut room, "srv/x/a", 2, 1);
        dir(&mut room, "srv/x");
        assert_eq!(needs(&room), [(2, 2, 2), (1, 1, 1)]);
        assert_eq!(room.volumes[0].0.show(), "/ and /srv/x");
    }

    #[test]
    fn fat_has_no_holes() {
        let mut room = room("vfat");
        let fill = &mut |out: &mut dyn DataSink| Ok(out.data(&vec![0; 100_000])?);
        room.file(&rel("f"), None, Holes::Had, fill).unwrap();
        assert_eq!(needs(&room), [(25, 25, 1)]);
        // Nor what isn't a file or a directory.
        fifo(&mut room, "l", None);
        assert_eq!(needs(&room), [(25, 25, 1)]);
    }

    /// With `-I "/bin|/usr"` on a system where /bin is a link into /usr its files come
    /// twice.  `unpack` follows no link, so it writes them once.
    #[test]
    fn nothing_is_counted_below_a_link() {
        // autorewritten
        let mut room = room("ext4");
        dir(&mut room, "usr");
        dir(&mut room, "usr/bin");
        put(&mut room, "usr/bin/a", 0, 5000);
        symlink(&mut room, "bin", 7);
        put(&mut room, "f", 1, 1);
        let before = need(&room);
        assert_eq!(needs(&room), [(5, 3, 5)]);
        put(&mut room, "bin/a", 2, 5000);
        put(&mut room, "bin/x/y/a", 3, 5000);
        put(&mut room, "f/a", 4, 5000);
        dir(&mut room, "bin/d");
        symlink(&mut room, "bin/l", 1);
        link(&mut room, "bin/b", 0);
        attribute(&mut room, "bin/a", 5000);
        // Another name of one that wasn't written is written itself, if it has data.
        link(&mut room, "c", 2);
        assert_eq!(need(&room), before);
        link_with_data(&mut room, "c", 2, Some(5000));
        assert_eq!(needs(&room), [(7, 5, 6)]);
        room.next_set();
        put_big(&mut room, "bin/big", same(1), 5000);
        assert_eq!(needs(&room), [(7, 5, 6)]);
        put_big(&mut room, "big", same(1), 5000);
        put_big(&mut room, "bin/big2", same(1), 5000);
        assert_eq!(needs(&room), [(9, 7, 7)]);
        // A directory took the link's place.
        dir(&mut room, "bin");
        put(&mut room, "bin/a", 1, 5000);
        assert_eq!(needs(&room), [(12, 9, 8)]);
    }

    /// The directories came first here, one of them only as the place of a file.
    #[test]
    fn what_is_full_or_a_mount_point_stays() {
        // autorewritten
        let mut room = Room::new(vec![volume("ext4", &[""]), volume("ext4", &["srv/m"])]);
        put(&mut room, "bin/a", 0, 5000);
        assert_eq!(needs(&room)[0], (3, 2, 2));
        symlink(&mut room, "bin", 7);
        put(&mut room, "bin", 1, 1);
        put(&mut room, "bin/b", 2, 5000);
        assert_eq!(needs(&room)[0], (5, 4, 3));
        // It comes once more itself, and is as full as it was.
        dir(&mut room, "bin");
        symlink(&mut room, "bin", 7);
        put(&mut room, "srv", 3, 1);
        put(&mut room, "srv/m", 4, 1);
        put(&mut room, ".", 4, 1);
        assert_eq!(needs(&room), [(5, 4, 3), (0, 0, 0)]);
        put(&mut room, "srv/m/a", 5, 1);
        assert_eq!(needs(&room), [(5, 4, 3), (1, 1, 1)]);
        // An empty one gives way.
        dir(&mut room, "e");
        assert_eq!(needs(&room)[0], (6, 4, 4));
        put(&mut room, "e", 6, 1);
        assert_eq!(needs(&room)[0], (6, 5, 4));
    }

    /// Whoever mounted /srv/m made /srv, so it isn't made as the way to a file.
    #[test]
    fn a_directory_above_a_mount_point_is_there_already() {
        let mut room = Room::new(vec![volume("ext4", &[""]), volume("ext4", &["srv/m"])]);
        put(&mut room, "srv/a", 0, 1);
        assert_eq!(needs(&room), [(1, 1, 1), (0, 0, 0)]);
        // The backup's own counts all the same, once.
        dir(&mut room, "srv");
        dir(&mut room, "srv");
        dir(&mut room, "srv/m");
        assert_eq!(needs(&room), [(2, 1, 2), (0, 0, 0)]);
    }

    /// What is mounted was there before the first file.
    #[test]
    fn the_attributes_of_a_mount_point_count() {
        // autorewritten
        let mut room = Room::new(vec![volume("ext4", &[""]), volume("ext4", &["srv/m"])]);
        for (path, want) in [
            ("srv/m", [0, 1]),
            ("srv", [1, 1]),
            (".", [2, 1]),
            // They aren't there.
            ("srv/a", [2, 1]),
            ("srv/m/a", [2, 1]),
        ] {
            attribute(&mut room, path, 4000);
            let most: Vec<u64> = room.needs().map(|n| n.most / 4096).collect();
            assert_eq!(most, want, "{path}");
        }
    }

    /// Memory has an end.  What isn't remembered can be one that is there already, so it
    /// is counted, but not for certain.
    #[test]
    fn past_the_limit_nothing_is_certain() {
        // autorewritten
        let mut room = room("ext4");
        room.max = (2, 1);
        put(&mut room, "a", 0, 5000);
        put(&mut room, "b", 1, 5000);
        assert_eq!(needs(&room), [(4, 4, 2)]);
        // Its first names are known still, and a link to one that isn't is empty.
        link(&mut room, "c", 0);
        assert_eq!(needs(&room), [(4, 4, 2)]);
        link(&mut room, "d", 1);
        assert_eq!(needs(&room), [(4, 4, 3)]);
        put(&mut room, "e", 2, 5000);
        put(&mut room, "e", 3, 5000);
        assert_eq!(needs(&room), [(8, 4, 5)]);
        assert_eq!(need(&room).least_files, 2);
        // But it did replace one that was.
        put(&mut room, "b", 4, 1);
        assert_eq!(needs(&room), [(7, 2, 5)]);
    }

    /// Nor is a link with data of its own, where its file may be one that was forgotten.
    #[test]
    fn a_link_to_what_is_not_known_any_more_is_not_certain() {
        let mut room = room("ext4");
        room.max.1 = 1;
        put(&mut room, "a", 0, 5000);
        put(&mut room, "b", 1, 5000);
        link_with_data(&mut room, "d", 1, Some(5000));
        assert_eq!(needs(&room), [(6, 4, 3)]);
        assert_eq!(need(&room).least_files, 2);
    }

    /// With no room for more even a number that is known keeps the file that it had.
    #[test]
    fn the_files_that_are_known_stay_as_they_were() {
        let mut room = Room::new(vec![volume("ext4", &[""]), volume("ext4", &["home"])]);
        room.max.1 = 1;
        put(&mut room, "a", 0, 9000);
        put(&mut room, "b", 0, 1);
        link(&mut room, "home/a", 0);
        assert_eq!(needs(&room), [(4, 4, 2), (3, 3, 1)]);
    }

    /// Past the memory for the paths it isn't known what is where.
    #[test]
    fn a_way_that_is_not_known_is_one() {
        // autorewritten
        let mut room = room("ext4");
        room.max = (1, 1);
        symlink(&mut room, "bin", 7);
        symlink(&mut room, "lib", 7);
        put(&mut room, "bin/a", 0, 1);
        assert_eq!(needs(&room), [(0, 0, 2)]);
        put(&mut room, "lib/a", 1, 1);
        assert_eq!(needs(&room), [(1, 0, 3)]);
        assert_eq!(need(&room).least_files, 1);
        attribute(&mut room, "lib/a", 5000);
        assert!(need(&room).most > 8192);
    }

    #[test]
    fn a_big_file_with_two_names_counts_once() {
        // autorewritten
        let mut room = Room::new(vec![volume("ext4", &[""]), volume("ext4", &["home"])]);
        let add = |room: &mut Room, name: &str, same| {
            put_big(room, name, same, 100_000);
            [0, 1].map(|i| needs(room)[i].0)
        };
        for (name, same, want) in [
            ("a", same(1), [25, 0]),
            ("b", same(1), [25, 0]),
            ("c", same(2), [50, 0]),
            ("d", None, [75, 0]),
            ("e", None, [100, 0]),
            // There it is a copy, once.
            ("home/a", same(1), [100, 25]),
            ("home/b", same(1), [100, 25]),
        ] {
            assert_eq!(add(&mut room, name, same), want, "{name}");
        }
        // One that isn't as it was: the next name is a file of its own.
        room.spoilt(&rel("c"));
        assert_eq!(add(&mut room, "f", same(2)), [125, 25]);
        assert_eq!(add(&mut room, "g", same(2)), [125, 25]);
        // A link to one that is right says nothing against that.
        room.spoilt(&rel("b"));
        assert_eq!(add(&mut room, "h", same(1)), [125, 25]);
    }

    /// With no name left to link to, the second is written in full, from its own slices.
    #[test]
    fn a_big_file_whose_first_name_is_gone_is_as_long_as_it_was() {
        let mut room = room("ext4");
        put_big(&mut room, "a", same(1), 100_000);
        fifo(&mut room, "a", None);
        assert_eq!(needs(&room), [(0, 0, 1)]);
        put_big(&mut room, "b", same(1), 100_000);
        assert_eq!(needs(&room), [(25, 25, 2)]);
    }

    /// Whether PATH is written or not its data have to be read, once, for their sums.
    #[test]
    fn the_data_are_read_once_whatever_is_made() {
        // autorewritten
        let mut room = Room::new(vec![volume("ext4", &["srv"])]);
        put(&mut room, "srv/f", 0, 1);
        for path in ["none", "srv", "srv/f/a", "srv/a", "srv/b"] {
            let mut times = 0;
            let fill = &mut |out: &mut dyn DataSink| {
                times += 1;
                out.data(&[1; 5000])?;
                Ok(7)
            };
            assert_eq!(room.file(&rel(path), None, Holes::Had, fill), Ok(7));
            assert_eq!(room.big(&rel(path), same(1), Holes::Had, fill), Ok(7));
            assert_eq!(times, 2, "{path}");
        }
    }

    #[test]
    fn damage_leaves_what_came_before_it() {
        // autorewritten
        let mut room = room("ext4");
        let bad = DataError::Bad("x".into());
        let fill = &mut |out: &mut dyn DataSink| -> Result<(), DataError> {
            out.data(&[1; 5000])?;
            Err(bad.clone())
        };
        let got = room.file(&rel("a"), None, Holes::Unknown, fill);
        assert_eq!(got, Err(bad.clone()));
        assert_eq!(needs(&room), [(2, 2, 1)]);
    }

    /// `unpack` removes the part that it wrote and reports the file as not created, so none
    /// of its blocks may count.  Here it is still a file, one with 0 blocks.
    #[test]
    fn a_file_longer_than_one_can_be_is_empty() {
        // autorewritten
        for kind in ["ext4", "vfat"] {
            let mut room = Room::new(vec![volume(kind, &[""]), volume("vfat", &["efi"])]);
            let fill = &mut |out: &mut dyn DataSink| {
                out.data(&vec![1; 100_000])?;
                Ok(out.hole(u64::MAX)?)
            };
            let got = room.file(&rel("a"), Some(0), Holes::AsGiven, fill);
            assert!(got.is_err());
            assert_eq!(in_blocks(need(&room), 1), [0, 0, 0], "{kind}");
            link(&mut room, "efi/a", 0);
            assert_eq!(needs(&room), [(0, 0, 1), (0, 0, 1)], "{kind}");
        }
    }

    // Blocks and sinks.

    #[test]
    fn no_block_counts_twice_and_none_is_left_out() {
        // autorewritten
        let ones = vec![1; 100_000];
        let zeros = vec![0; 100_000];
        for (size, holes, pieces, want) in [
            (4096, Holes::Unknown, vec![Ok(&ones[..1])], 1),
            (4096, Holes::Unknown, vec![], 0),
            (512, Holes::Unknown, vec![Ok(&ones[..1025])], 3),
            (65_536, Holes::Unknown, vec![Ok(&ones[..])], 2),
            // Written one after the other, and passed over first.
            (4096, Holes::AsGiven, vec![Ok(&ones[..5]); 1000], 2),
            (4096, Holes::Unknown, vec![Ok(&zeros), Ok(&ones[..1])], 25),
            (
                4096,
                Holes::Unknown,
                vec![Ok(&ones[..]), Ok(&zeros), Ok(&ones)],
                74,
            ),
            // Its last 1697 bytes are no whole 4096, and are written.
            (1024, Holes::Had, vec![Ok(&zeros), Ok(&ones[..1])], 2),
            // Of blocks larger than a hole, one can be passed over in the middle.
            (32_768, Holes::Had, vec![Ok(&ones[..]), Ok(&zeros)], 5),
        ] {
            let got = blocks(size, holes, &pieces);
            assert_eq!(got, want, "{size} {holes:?} {} pieces", pieces.len());
        }
    }

    /// Against a map of the blocks: whatever is written, in the order in which `FileSink`
    /// does it, and the blocks as small and as large as there are.
    #[test]
    fn blocks_are_counted_as_a_map_of_them_would() {
        // autorewritten
        /// How large its blocks are, and those that something was written to.
        struct Map(u64, RefCell<BTreeSet<u64>>);
        impl Out for Map {
            fn write_all_at(&self, buf: &[u8], at: u64) -> io::Result<()> {
                if !buf.is_empty() {
                    let last = (at + buf.len() as u64 - 1) / self.0;
                    self.1.borrow_mut().extend(at / self.0..=last);
                }
                Ok(())
            }
            fn set_len(&self, _: u64) -> io::Result<()> {
                Ok(())
            }
            fn block(&self) -> u64 {
                self.0
            }
            fn punch(&self, _: u64, _: u64) -> io::Result<()> {
                Ok(())
            }
        }
        // xorshift, so that each run is the same.
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut data = vec![0; 300_000];
        let zeros = vec![0; 90_000];
        for round in 0..600 {
            for page in data.chunks_mut(2048) {
                page.fill(u8::from(next(3) == 0));
            }
            if round % 10 == 0 {
                data[4086..4096].copy_from_slice(b"SWAPSPACE2");
            }
            let mut pieces: Vec<Result<&[u8], u64>> = Vec::new();
            let mut at = 0;
            while at < data.len() && next(12) > 0 {
                let n = usize::try_from(next(90_000)).unwrap().min(data.len() - at);
                // Its first two pages can hold the signature.
                if next(3) == 0 && at > 8192 {
                    pieces.push(Err(n as u64));
                } else {
                    pieces.push(Ok(&data[at..at + n]));
                }
                at += n;
            }
            // Only star names holes, and its sets are `AsGiven`.  To the others they are zeros.
            let no_holes = pieces.iter().map(|p| match p {
                Ok(data) => Ok(*data),
                Err(n) => Ok(&zeros[..usize::try_from(*n).unwrap()]),
            });
            let no_holes: Vec<Result<&[u8], u64>> = no_holes.collect();
            for size in [512, 1024, 4096, 16_384, 65_536] {
                for (holes, pieces) in [
                    (Holes::Had, &no_holes),
                    (Holes::Unknown, &no_holes),
                    (Holes::AsGiven, &pieces),
                ] {
                    let map = Map(size, RefCell::default());
                    write_all(&map, holes, pieces);
                    let want = map.1.borrow().len() as u64;
                    let got = blocks(size, holes, pieces);
                    assert_eq!(got, want, "{round} {size} {holes:?}");
                }
            }
        }
    }

    /// A swap file gets no holes.  Of a crafted one they are more than any disk has.
    #[test]
    fn a_hole_of_any_length_is_counted_at_once() {
        // autorewritten
        let mut head = vec![0; 4096];
        head[4086..].copy_from_slice(b"SWAPSPACE2");
        let long = 1 << 62;
        let mut room = room("ext4");
        let swap = |room: &mut Room, name: &str| {
            let fill = &mut |out: &mut dyn DataSink| {
                out.data(&head)?;
                Ok(out.hole(long)?)
            };
            room.file(&rel(name), None, Holes::AsGiven, fill).unwrap();
        };
        for name in ["a", "b", "c"] {
            swap(&mut room, name);
        }
        let three = 3 * (long + 4096);
        let names = 3 * in_directory(1);
        let n = need(&room);
        assert_eq!((n.likely, n.least, n.most), (three, three, three + names));
        // The numbers have an end too.  One that is replaced goes after the new one came.
        swap(&mut room, "d");
        assert_eq!(need(&room).likely, u64::MAX);
        put(&mut room, "a", 0, 1);
        assert_eq!(need(&room).likely, u64::MAX - (long + 4096));
    }

    /// What it hands on can fail, and is counted all the same.
    #[test]
    fn both_get_it_and_the_bytes_count_first() {
        // autorewritten
        struct Full;
        impl DataSink for Full {
            fn data(&mut self, _: &[u8]) -> Result<(), SinkError> {
                Err(SinkError::File("full".into()))
            }
            fn hole(&mut self, _: u64) -> Result<(), SinkError> {
                Err(SinkError::File("full".into()))
            }
        }
        let (mut one, mut other) = (NullSink::default(), NullSink::default());
        let mut both = Both(&mut one, &mut other);
        both.data(b"abc").unwrap();
        both.hole(4).unwrap();
        assert_eq!((one.bytes, other.bytes), (7, 7));
        assert!(Both(&mut one, &mut Full).data(b"abc").is_err());
        assert_eq!(one.bytes, 10);
        assert!(Both(&mut one, &mut Full).hole(4).is_err());
        assert_eq!(one.bytes, 14);
    }
}
