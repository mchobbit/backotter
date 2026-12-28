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
    use crate::target::testing::{as_root, mount_tmpfs, rel, run};
    use crate::unpack::tests::big_file;
    use std::collections::BTreeSet;

    const KIB: u64 = 1 << 10;
    const MIB: u64 = 1 << 20;

    /// The blocks of SIZE that PIECES (`Err`: a hole) take: `write`'s tests hold it
    /// against files on a disk.
    pub(crate) fn blocks(size: u64, holes: Holes, pieces: &[Result<&[u8], u64>]) -> u64 {
        let out = Blocks::new(size);
        let mut s = FileSink::new(&out, holes);
        for p in pieces {
            match p {
                Ok(b) => s.data(b).unwrap(),
                Err(n) => s.hole(*n).unwrap(),
            }
        }
        s.finish().unwrap();
        out.n.get()
    }

    /// A KIND of file system at each of AT, with blocks of 4 KiB.
    fn volume(kind: &str, at: &[&str]) -> Volume {
        Volume {
            at: at.iter().map(|a| a.as_bytes().to_vec()).collect(),
            packs: false,
            ..Volume::new(kind, 4 * KIB)
        }
    }

    fn put(room: &mut Room, path: &str, file: u64, data: &[u8]) {
        let fill = &mut |out: &mut dyn DataSink| Ok(out.data(data)?);
        room.file(&rel(path), Some(file), Holes::Unknown, fill)
            .unwrap();
    }

    fn entry(path: &str, kind: Kind, file: Option<u64>) -> Entry {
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

    fn link(room: &mut Room, path: &str, to: &str, file: u64) {
        let kind = Kind::HardLink { to: rel(to) };
        room.other(&entry(path, kind, Some(file)));
    }

    /// Of each volume its likely and least blocks, and its files.
    fn needs(room: &Room) -> Vec<(u64, u64, u64)> {
        let blocks = |n: u64| n / (4 * KIB);
        let all = room.needs();
        all.map(|n| (blocks(n.likely), blocks(n.least), n.files))
            .collect()
    }

    #[test]
    fn no_block_counts_twice_and_none_is_left_out() {
        let ones = vec![1u8; 100_000];
        let zeros = vec![0u8; 100_000];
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
        struct Map(u64, std::cell::RefCell<BTreeSet<u64>>);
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
            let swap = round % 10 == 0;
            if swap {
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
            for size in [512, 1024, 4096, 16_384, 65_536] {
                for holes in [Holes::Had, Holes::Unknown, Holes::AsGiven] {
                    // Only star names holes, and its sets are `AsGiven`.
                    let named = holes == Holes::AsGiven;
                    let pieces: Vec<_> = pieces
                        .iter()
                        .map(|p| match p {
                            Err(n) if !named => Ok(&zeros[..usize::try_from(*n).unwrap()]),
                            p => *p,
                        })
                        .collect();
                    let map = Map(size, std::cell::RefCell::default());
                    let mut s = FileSink::new(&map, holes);
                    for p in &pieces {
                        match p {
                            Ok(b) => s.data(b).unwrap(),
                            Err(n) => s.hole(*n).unwrap(),
                        }
                    }
                    s.finish().unwrap();
                    let want = map.1.borrow().len() as u64;
                    let got = blocks(size, holes, &pieces);
                    assert_eq!(got, want, "{round} {size} {holes:?}");
                }
            }
        }
    }

    /// A swap file gets no holes.  Of a crafted one they are more than any disk has.
    #[test]
    fn a_hole_of_any_length_is_counted_at_once() {
        let mut head = vec![0; 4096];
        head[4086..].copy_from_slice(b"SWAPSPACE2");
        let long = 1 << 62;
        let mut room = Room::new(vec![volume("xfs", &[""])]);
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            let fill = &mut |out: &mut dyn DataSink| {
                out.data(&head)?;
                Ok(out.hole(long)?)
            };
            let file = Some(i as u64);
            room.file(&rel(name), file, Holes::AsGiven, fill).unwrap();
        }
        let need = room.needs().next().unwrap();
        assert!(need.least >= 3 * long, "{need:?}");
        assert!(need.likely >= need.least && need.most >= need.likely);
    }

    #[test]
    fn each_file_counts_where_it_goes_and_the_last_at_a_path() {
        let volumes = ["", "home", "boot", "boot/efi"].map(|at| volume("ext4", &[at]));
        let mut room = Room::new(volumes.into());
        put(&mut room, "bin/a", 0, &[1; 5000]);
        put(&mut room, "homes/a", 1, &[1; 1]);
        put(&mut room, "home/a", 2, &[1; 1]);
        put(&mut room, "boot/efi/EFI/a", 3, &[1; 9000]);
        // With /bin, /homes and /boot/efi/EFI, which `unpack` makes for them.
        assert_eq!(needs(&room), [(5, 3, 4), (1, 1, 1), (0, 0, 0), (4, 3, 2)]);
        // The archive has it once more.
        put(&mut room, "bin/a", 4, &[1; 1]);
        assert_eq!(needs(&room)[0], (4, 2, 4));
        room.other(&entry("bin/a", Kind::Fifo, Some(5)));
        assert_eq!(needs(&room)[0], (3, 1, 4));
        // A file system has its own top.
        for (dir, want, files) in [
            ("home", 3, 4),
            ("bin", 3, 4),
            ("etc", 4, 5),
            ("etc", 4, 5),
            ("boot/efi", 4, 5),
        ] {
            room.other(&entry(dir, Kind::Dir, None));
            assert_eq!(needs(&room)[0], (want, 1, files), "{dir}");
        }
        assert_eq!(needs(&room)[1..], [(1, 1, 1), (0, 0, 0), (4, 3, 2)]);
        let long = |n: usize| Kind::Symlink {
            target: vec![b'a'; n],
        };
        room.other(&entry("l", long(59), None));
        assert_eq!(needs(&room)[0], (4, 1, 6));
        room.other(&entry("l", long(60), None));
        assert_eq!(needs(&room)[0], (5, 1, 6));
    }

    #[test]
    fn a_link_takes_nothing_but_on_another_file_system() {
        let mut fat = volume("vfat", &["efi"]);
        fat.block = 16 * KIB;
        let ext = |at| volume("ext4", &[at]);
        let mut room = Room::new(vec![ext(""), ext("home"), fat]);
        put(&mut room, "a", 7, &[1; 5000]);
        link(&mut room, "b", "a", 7);
        assert_eq!(needs(&room)[0], (2, 2, 1));
        // There it is a copy, which the next name is linked to.
        link(&mut room, "home/a", "a", 7);
        link(&mut room, "home/b", "a", 7);
        assert_eq!(needs(&room)[..2], [(2, 2, 1), (2, 2, 1)]);
        // FAT has no links.
        link(&mut room, "efi/a", "a", 7);
        link(&mut room, "efi/b", "a", 7);
        assert_eq!(needs(&room)[2], (8, 8, 2));
        // Of a link too: it has no data.
        room.other(&entry("l", Kind::Fifo, Some(8)));
        link(&mut room, "home/l", "l", 8);
        assert_eq!(needs(&room)[..2], [(2, 2, 2), (2, 2, 2)]);
        // But FAT has nothing of that kind.
        link(&mut room, "efi/l", "l", 8);
        assert_eq!(needs(&room)[2], (8, 8, 2));
        // In the next set, and among the big files, the numbers are other files'.  A link
        // to none isn't made.
        room.next_set();
        link(&mut room, "c", "a", 7);
        assert_eq!(needs(&room)[0], (2, 2, 2));
        put(&mut room, "c", 0, &[1; 1]);
        room.next_set();
        let same = Same::of(&big_file("/d", 1, 4).info);
        let fill = &mut |out: &mut dyn DataSink| Ok(out.data(&[1; 5000])?);
        room.big(&rel("d"), same, Holes::Had, fill).unwrap();
        assert_eq!(needs(&room)[0], (5, 5, 4));
    }

    /// Memory has an end.  What isn't remembered can be one that is there already, so it
    /// is counted, but not for certain.
    #[test]
    fn past_the_limit_nothing_is_certain() {
        let mut room = Room::new(vec![volume("ext4", &[""])]);
        room.max = (2, 1);
        put(&mut room, "a", 0, &[1; 5000]);
        put(&mut room, "b", 1, &[1; 5000]);
        assert_eq!(needs(&room), [(4, 4, 2)]);
        // Its first names are known still, and a link to one that isn't is empty.
        link(&mut room, "c", "a", 0);
        assert_eq!(needs(&room), [(4, 4, 2)]);
        link(&mut room, "d", "b", 1);
        assert_eq!(needs(&room), [(4, 4, 3)]);
        put(&mut room, "e", 2, &[1; 5000]);
        put(&mut room, "e", 3, &[1; 5000]);
        assert_eq!(needs(&room), [(8, 4, 5)]);
        assert_eq!(room.needs().next().unwrap().least_files, 2);
        // But it did replace one that was.
        put(&mut room, "b", 4, &[1; 1]);
        assert_eq!(needs(&room), [(7, 2, 5)]);

        // Nor is it with data of its own.
        let mut room = Room::new(vec![volume("ext4", &[""])]);
        room.max.1 = 1;
        put(&mut room, "a", 0, &[1; 5000]);
        put(&mut room, "b", 1, &[1; 5000]);
        let mut e = entry("d", Kind::HardLink { to: rel("b") }, Some(1));
        (e.has_data, e.size) = (true, Some(5000));
        room.other(&e);
        assert_eq!(needs(&room), [(6, 4, 3)]);
        assert_eq!(room.needs().next().unwrap().least_files, 2);
    }

    /// star writes some sets twice: each name then comes again.
    #[test]
    fn a_file_stays_as_long_as_it_has_a_name() {
        let mut room = Room::new(vec![volume("ext4", &[""])]);
        put(&mut room, "a", 1, &[1; 5000]);
        link(&mut room, "b", "a", 1);
        link(&mut room, "b", "a", 1);
        assert_eq!(needs(&room), [(2, 2, 1)]);
        put(&mut room, "a", 2, &[1; 9000]);
        assert_eq!(needs(&room), [(5, 5, 2)]);
        link(&mut room, "b", "a", 2);
        assert_eq!(needs(&room), [(3, 3, 1)]);
        // All its names went to others before one more came: it has data of its own.
        put(&mut room, "a", 3, &[1; 1]);
        put(&mut room, "b", 4, &[1; 1]);
        assert_eq!(needs(&room), [(2, 2, 2)]);
        link(&mut room, "c", "a", 2);
        assert_eq!(needs(&room), [(2, 2, 2)]);
        let kind = Kind::HardLink { to: rel("a") };
        let mut e = entry("c", kind.clone(), Some(2));
        e.has_data = true;
        room.other(&e);
        assert_eq!(needs(&room), [(5, 5, 3)]);
        // Of one that came without any it is the header that says how long it is.
        let mut e = entry("d", kind, Some(9));
        (e.has_data, e.size) = (true, Some(4097));
        room.other(&e);
        assert_eq!(needs(&room), [(7, 7, 4)]);
    }

    #[test]
    fn a_file_system_that_is_mounted_twice_has_its_room_once() {
        let mut room = Room::new(vec![
            volume("ext4", &["", "srv/x"]),
            volume("ext4", &["srv"]),
        ]);
        put(&mut room, "a", 0, &[1; 1]);
        put(&mut room, "srv/a", 1, &[1; 1]);
        put(&mut room, "srv/x/a", 2, &[1; 1]);
        room.other(&entry("srv/x", Kind::Dir, None));
        assert_eq!(needs(&room), [(2, 2, 2), (1, 1, 1)]);
        assert_eq!(room.volumes[0].0.show(), "/ and /srv/x");
    }

    #[test]
    fn what_may_be_in_an_inode_is_not_certain() {
        let mut room = Room::new(vec![Volume {
            packs: true,
            ..volume("ext4", &[""])
        }]);
        put(&mut room, "a", 0, &[1; 1024]);
        assert_eq!(needs(&room), [(1, 0, 1)]);
        put(&mut room, "b", 1, &[1; 1025]);
        assert_eq!(needs(&room), [(2, 1, 2)]);
    }

    /// What the reviewer's 75,402 files of 100 bytes took on XFS: 294 MiB of data, and the
    /// inodes.
    #[test]
    fn where_inodes_are_among_the_data_they_count() {
        for (kind, own_least, own, own_most) in [
            ("xfs", 256, 512, 512),
            ("jfs", 256, 512, 512),
            ("ext4", 0, 0, 0),
            ("vfat", 0, 0, 0),
            ("tmpfs", 0, 0, 0),
            ("btrfs", 0, 1024, 4096),
            ("f2fs", 4096, 4096, 4096),
            ("nilfs2", 0, 256, 512),
            // One that nobody thought of.
            ("reiserfs", 0, 1024, 4096),
        ] {
            let mut room = Room::new(vec![volume(kind, &[""])]);
            put(&mut room, "f", 0, &[1; 100]);
            room.other(&entry("d", Kind::Dir, None));
            let need = room.needs().next().unwrap();
            let names = 2 * in_directory(1);
            let least = 4096 + 2 * own_least;
            let want = (8192 + 2 * own, least, 8192 + 2 * own_most + names);
            assert_eq!((need.likely, need.least, need.most), want, "{kind}");
            assert_eq!((need.files, need.least_files), (2, 2));
        }
        // Twice an entry of ext4's or XFS's, with its number and the list of them.
        assert_eq!((in_directory(1), in_directory(255)), (50, 558));
    }

    /// F2FS has a block for each file, with room for a small one in it.
    #[test]
    fn a_small_file_on_f2fs_takes_one_block() {
        let need = |len: usize| {
            let mut room = Room::new(vec![Volume {
                at: vec![Vec::new()],
                ..Volume::new("f2fs", 4 * KIB)
            }]);
            put(&mut room, "f", 0, &vec![1; len]);
            let need = room.needs().next().unwrap();
            let names = in_directory(1);
            [need.likely, need.least, need.most - names].map(|n| n / (4 * KIB))
        };
        assert_eq!(need(100), [1, 1, 2]);
        assert_eq!(need(3692), [1, 1, 2]);
        assert_eq!(need(3693), [2, 2, 2]);
        assert_eq!(need(40_000), [11, 11, 11]);
        // With so many blocks others have to list them.
        assert_eq!(need(870 * 4096), [871, 871, 871]);
        assert_eq!(need(871 * 4096), [875, 872, 875]);
    }

    /// btrfs can hold more than it shows, and NILFS2 finds room later: neither ever makes a
    /// `No` of its own, nor a `Yes` with what they keep.
    #[test]
    fn what_a_file_system_keeps_for_itself_is_no_room() {
        const GIB: u64 = 1 << 30;
        let kept = |kind: &str, n: u64| Volume::new(kind, 4096).kept(n);
        assert_eq!(kept("btrfs", 8 * GIB), GIB);
        assert_eq!(kept("btrfs", 800 * GIB), 3 * GIB);
        assert_eq!(kept("nilfs2", 100 * GIB), GIB * 8);
        for kind in ["ext4", "xfs", "vfat", "tmpfs", "f2fs", "jfs"] {
            assert_eq!(kept(kind, 100 * GIB), 0, "{kind}");
        }
        let sure = |kind: &str| Volume::new(kind, 4096).takes_all();
        assert_eq!(
            ["btrfs", "nilfs2", "f2fs", "ext4"].map(sure),
            [false, false, true, true]
        );
        // F2FS says how many nodes there may be by its free blocks.
        let inodes = |kind: &str| Volume::new(kind, 4096).inodes(5);
        assert_eq!(
            ["btrfs", "nilfs2", "f2fs", "ext4"].map(inodes),
            [5, 5, u64::MAX, 5]
        );
    }

    #[test]
    fn what_a_file_system_needs_to_find_the_blocks_counts() {
        let need = |kind, holes, data: &[u8]| {
            let mut room = Room::new(vec![volume(kind, &[""])]);
            let fill = &mut |out: &mut dyn DataSink| Ok(out.data(data)?);
            room.file(&rel("f"), None, holes, fill).unwrap();
            let need = room.needs().next().unwrap();
            let blocks = |n: u64| (n - in_directory(1) * u64::from(n == need.most)) / (4 * KIB);
            [need.likely, need.least, need.most].map(blocks)
        };
        // 20 blocks of 4 KiB, of which the inode has 12, and 1044 with another level.
        let full = vec![1; 1044 * 4096];
        assert_eq!(need("ext2", Holes::Had, &full[..12 * 4096]), [12, 12, 12]);
        assert_eq!(need("ext2", Holes::Had, &full[..20 * 4096]), [21, 20, 21]);
        assert_eq!(need("ext3", Holes::Had, &full), [1047, 1044, 1047]);
        assert_eq!(need("ext4", Holes::Had, &full), [1044, 1044, 1044]);
        // Of one with holes nobody has counted the pieces.
        let mut holes = vec![0; 1044 * 4096];
        holes[0] = 1;
        assert_eq!(need("ext2", Holes::Had, &holes), [1, 1, 4]);
        assert_eq!(need("ext4", Holes::Had, &holes), [1, 1, 3]);
    }

    #[test]
    fn fat_has_no_holes() {
        let mut room = Room::new(vec![volume("vfat", &[""])]);
        let fill = &mut |out: &mut dyn DataSink| Ok(out.data(&vec![0; 100_000])?);
        room.file(&rel("f"), None, Holes::Had, fill).unwrap();
        assert_eq!(needs(&room), [(25, 25, 1)]);
        // Nor what isn't a file or a directory.
        room.other(&entry("l", Kind::Fifo, None));
        assert_eq!(needs(&room), [(25, 25, 1)]);
    }

    fn symlink(room: &mut Room, path: &str, to: &str) {
        let target = to.as_bytes().to_vec();
        room.other(&entry(path, Kind::Symlink { target }, None));
    }

    fn dir(room: &mut Room, path: &str) {
        room.other(&entry(path, Kind::Dir, None));
    }

    /// With `-I "/bin|/usr"` on a system where /bin is a link into /usr its files come
    /// twice.  `unpack` follows no link, so it writes them once.
    #[test]
    fn nothing_is_counted_below_a_link() {
        let mut room = Room::new(vec![volume("ext4", &[""])]);
        dir(&mut room, "usr");
        dir(&mut room, "usr/bin");
        put(&mut room, "usr/bin/a", 0, &[1; 5000]);
        symlink(&mut room, "bin", "usr/bin");
        put(&mut room, "f", 1, &[1; 1]);
        let all: Vec<Need> = room.needs().collect();
        assert_eq!(needs(&room), [(5, 3, 5)]);
        put(&mut room, "bin/a", 2, &[1; 5000]);
        put(&mut room, "bin/x/y/a", 3, &[1; 5000]);
        put(&mut room, "f/a", 4, &[1; 5000]);
        dir(&mut room, "bin/d");
        symlink(&mut room, "bin/l", "a");
        link(&mut room, "bin/b", "usr/bin/a", 0);
        let same = || Same::of(&big_file("/d", 1, 4).info);
        let big = &mut |out: &mut dyn DataSink| Ok(out.data(&[1; 5000])?);
        room.attributes(&rel("bin/a"), &[(b"user.a".to_vec(), vec![1; 5000])]);
        // Another name of one that wasn't written is written itself, if it has data.
        link(&mut room, "c", "bin/a", 2);
        assert_eq!(room.needs().collect::<Vec<_>>(), all);
        let kind = Kind::HardLink { to: rel("bin/a") };
        let mut e = entry("c", kind, Some(2));
        (e.has_data, e.size) = (true, Some(5000));
        room.other(&e);
        assert_eq!(needs(&room), [(7, 5, 6)]);
        room.next_set();
        room.big(&rel("bin/big"), same(), Holes::Had, big).unwrap();
        assert_eq!(needs(&room), [(7, 5, 6)]);
        room.big(&rel("big"), same(), Holes::Had, big).unwrap();
        room.big(&rel("bin/big2"), same(), Holes::Had, big).unwrap();
        assert_eq!(needs(&room), [(9, 7, 7)]);
        // A directory took the link's place.
        dir(&mut room, "bin");
        put(&mut room, "bin/a", 1, &[1; 5000]);
        assert_eq!(needs(&room), [(12, 9, 8)]);
    }

    /// The directories came first here, one of them only as the place of a file.
    #[test]
    fn what_is_full_or_a_mount_point_stays() {
        let mut room = Room::new(vec![volume("ext4", &[""]), volume("ext4", &["srv/m"])]);
        put(&mut room, "bin/a", 0, &[1; 5000]);
        assert_eq!(needs(&room)[0], (3, 2, 2));
        symlink(&mut room, "bin", "usr/bin");
        put(&mut room, "bin", 1, &[1; 1]);
        put(&mut room, "bin/b", 2, &[1; 5000]);
        assert_eq!(needs(&room)[0], (5, 4, 3));
        // It comes once more itself, and is as full as it was.
        dir(&mut room, "bin");
        symlink(&mut room, "bin", "usr/bin");
        put(&mut room, "srv", 3, &[1; 1]);
        put(&mut room, "srv/m", 4, &[1; 1]);
        put(&mut room, ".", 4, &[1; 1]);
        assert_eq!(needs(&room), [(5, 4, 3), (0, 0, 0)]);
        put(&mut room, "srv/m/a", 5, &[1; 1]);
        assert_eq!(needs(&room), [(5, 4, 3), (1, 1, 1)]);
        // An empty one gives way.
        dir(&mut room, "e");
        assert_eq!(needs(&room)[0], (6, 4, 4));
        put(&mut room, "e", 6, &[1; 1]);
        assert_eq!(needs(&room)[0], (6, 5, 4));
    }

    /// Past the memory for the paths it isn't known what is where.
    #[test]
    fn a_way_that_is_not_known_is_one() {
        let mut room = Room::new(vec![volume("ext4", &[""])]);
        room.max = (1, 1);
        symlink(&mut room, "bin", "usr/bin");
        symlink(&mut room, "lib", "usr/lib");
        put(&mut room, "bin/a", 0, &[1; 1]);
        assert_eq!(needs(&room), [(0, 0, 2)]);
        put(&mut room, "lib/a", 1, &[1; 1]);
        assert_eq!(needs(&room), [(1, 0, 3)]);
        assert_eq!(room.needs().next().unwrap().least_files, 1);
        room.attributes(&rel("lib/a"), &[(b"user.a".to_vec(), vec![1; 5000])]);
        assert!(room.needs().next().unwrap().most > 8192);
    }

    #[test]
    fn an_inode_among_the_data_is_certain() {
        let least = |inode: Option<u64>| {
            let mut v = volume("xfs", &[""]);
            v.inode_least = inode.unwrap_or(v.inode_least);
            let mut room = Room::new(vec![v]);
            put(&mut room, "f", 0, &[1; 100]);
            dir(&mut room, "d");
            symlink(&mut room, "l", "f");
            room.needs().next().unwrap().least
        };
        assert_eq!(least(None), 4096 + 3 * 256);
        assert_eq!(least(Some(2048)), 4096 + 3 * 2048);
    }

    #[test]
    fn on_a_tmpfs_each_name_has_an_inode() {
        let mut room = Room::new(vec![volume("tmpfs", &[""])]);
        put(&mut room, "a", 0, &[1; 5000]);
        link(&mut room, "b", "a", 0);
        link(&mut room, "c", "a", 0);
        link(&mut room, "c", "a", 0);
        let files = |room: &Room| room.needs().map(|n| (n.files, n.least_files)).next();
        assert_eq!(files(&room), Some((3, 3)));
        put(&mut room, "a", 1, &[1; 1]);
        assert_eq!(files(&room), Some((3, 3)));
        put(&mut room, "b", 2, &[1; 1]);
        put(&mut room, "c", 3, &[1; 1]);
        assert_eq!(files(&room), Some((3, 3)));
        assert_eq!(needs(&room), [(3, 3, 3)]);
        // Past the memory for the paths this may be a name that it had before.
        room.max.0 = 3;
        put(&mut room, "d", 4, &[1; 1]);
        link(&mut room, "e", "d", 4);
        assert_eq!(files(&room), Some((5, 3)));
    }

    /// A new XFS has 64 inodes, of which 61 are free and in none of `statfs`'s free blocks.
    #[test]
    fn the_first_inodes_of_an_xfs_are_there_already() {
        let made = |kind| volume(kind, &[""]).made();
        assert_eq!(["xfs", "ext4", "tmpfs"].map(made), [64 * 512, 0, 0]);
    }

    #[test]
    fn attributes_that_do_not_fit_an_inode_count_at_most() {
        let most = |kind, value: usize| {
            let mut room = Room::new(vec![volume(kind, &[""])]);
            let all = [(b"security.selinux".to_vec(), vec![1; value])];
            room.other(&entry("f", Kind::Fifo, None));
            let bare = room.needs().next().unwrap();
            room.attributes(&rel("f"), &all);
            let need = room.needs().next().unwrap();
            assert_eq!((need.likely, need.least), (bare.likely, bare.least));
            need.most - bare.most
        };
        assert_eq!([most("ext4", 30), most("ext4", 60)], [0, 4096]);
        assert_eq!([most("xfs", 40), most("xfs", 100)], [0, 8192]);
        assert_eq!(most("xfs", 5000), 12_288);
        assert_eq!([most("btrfs", 40), most("tmpfs", 9000)], [160, 0]);
        assert_eq!([most("f2fs", 40), most("f2fs", 200)], [0, 4096]);
    }

    #[test]
    fn a_big_file_with_two_names_counts_once() {
        let mut room = Room::new(vec![volume("ext4", &[""]), volume("ext4", &["home"])]);
        let same = |ino| Same::of(&big_file("/a", ino, 4).info);
        let mut add = |name: &str, same, want: [u64; 2]| {
            let fill = &mut |out: &mut dyn DataSink| Ok(out.data(&vec![1; 100_000])?);
            room.big(&rel(name), same, Holes::AsGiven, fill).unwrap();
            let got: Vec<u64> = needs(&room).iter().map(|n| n.0).collect();
            assert_eq!(got, want, "{name}");
        };
        add("a", same(1), [25, 0]);
        add("b", same(1), [25, 0]);
        add("c", same(2), [50, 0]);
        add("d", None, [75, 0]);
        add("e", None, [100, 0]);
        // There it is a copy, once.
        add("home/a", same(1), [100, 25]);
        add("home/b", same(1), [100, 25]);
        // One that isn't as it was: the next name is a file of its own.
        room.spoilt(&rel("c"));
        let mut again = |name: &str, want: u64| {
            let fill = &mut |out: &mut dyn DataSink| Ok(out.data(&vec![1; 100_000])?);
            room.big(&rel(name), same(2), Holes::AsGiven, fill).unwrap();
            assert_eq!(needs(&room)[0].0, want, "{name}");
        };
        again("f", 125);
        again("g", 125);
        // A link to one that is right says nothing against that.
        room.spoilt(&rel("b"));
        let fill = &mut |out: &mut dyn DataSink| Ok(out.data(&vec![1; 100_000])?);
        room.big(&rel("h"), same(1), Holes::AsGiven, fill).unwrap();
        assert_eq!(needs(&room)[0].0, 125);
    }

    #[test]
    fn damage_leaves_what_came_before_it() {
        let mut room = Room::new(vec![volume("ext4", &[""])]);
        let bad = DataError::Bad("x".into());
        let fill = &mut |out: &mut dyn DataSink| -> Result<(), DataError> {
            out.data(&[1; 5000])?;
            Err(bad.clone())
        };
        let got = room.file(&rel("a"), None, Holes::Unknown, fill);
        assert_eq!(got, Err(bad.clone()));
        assert_eq!(needs(&room), [(2, 2, 1)]);
    }

    #[test]
    fn it_fits_or_not_or_it_is_too_close() {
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
            (need(0, 0, 0), holds(0, 0), Fits::Yes),
        ] {
            assert_eq!(n.fits(holds), want, "{n:?} {holds:?}");
        }
        for (files, most_files, want) in [
            (100, 100, Fits::Yes),
            (99, 99, Fits::Unsure),
            (99, u64::MAX, Fits::Unsure),
            (89, 89, Fits::No),
            (u64::MAX, u64::MAX, Fits::Yes),
        ] {
            let holds = Holds {
                files,
                most_files,
                ..holds(2000, 2000)
            };
            assert_eq!(need(1000, 1000, 1000).fits(holds), want, "{files}");
        }
    }

    /// The report of `enough` for a target with so much free.
    #[test]
    fn the_refusal_names_what_is_too_little() {
        let v = volume("ext4", &["", "srv"]);
        let m = Mount {
            at: rel("."),
            dev: Vec::new(),
            root: b"/".into(),
            fstype: "ext4".into(),
            dir: std::fs::File::open("/").unwrap(),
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
        let of = |bytes, files| {
            let holds = Holds {
                bytes,
                most: bytes,
                files,
                most_files: files,
            };
            judge(&m, &v, holds, need, None)
        };
        assert_eq!(of(20 * MIB, 1000), Ok(None));
        let text = of(9 * MIB, 1000).unwrap_err().text;
        let start = "the files don't fit on / and /srv (ext4): they take about 10 MiB (10485760 \
                     bytes), and 9 MiB (9437184 bytes) are free.  That can be more";
        assert!(text.starts_with(start), "{text}");
        let close = of(11 * MIB, 1000).unwrap().unwrap();
        let want = "the files may not fit on / and /srv (ext4): they take about 10 MiB (10485760 \
                    bytes), and up to 11 MiB (11534336 bytes) with their directories and \
                    attributes, and 11 MiB (11534336 bytes) are free";
        assert_eq!(close, want);
        // Of a btrfs nobody can say it.
        let v = volume("btrfs", &[""]);
        let holds = Holds {
            bytes: MIB,
            most: u64::MAX,
            files: u64::MAX,
            most_files: u64::MAX,
        };
        let text = judge(&m, &v, holds, need, None).unwrap().unwrap();
        assert!(
            text.ends_with(&format!("are free.  It can't be told beforehand: {BTRFS}")),
            "{text}"
        );
        let text = of(20 * MIB, 999).unwrap_err().text;
        let start = "the files don't fit on / and /srv (ext4): they are 1000 files, directories \
                     and links, and 999 inodes are free.";
        assert!(text.starts_with(start), "{text}");
        assert!(text.contains("`mkfs.ext4 -N 1100`"), "{text}");
    }

    /// Of one file system that is mounted twice the room counts once, and a tmpfs without a
    /// limit says that it has nothing at all.
    #[test]
    fn a_target_says_what_it_has() {
        let name = "room::tests::a_target_says_what_it_has";
        let Some(t) = as_root(name) else {
            return;
        };
        let top = t.0.join("t");
        mount_tmpfs(&top, "size=1m,nr_inodes=77,mode=755");
        for dir in ["a", "b", "c"] {
            std::fs::create_dir(top.join(dir)).unwrap();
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
    }

    #[test]
    fn a_rough_count_takes_whole_sets_of_one_file_system() {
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
        names.big_bytes = [("", 5), ("usr", 6), ("home", 7)]
            .map(|(d, n)| (d.to_string(), n))
            .into();
        let rough_of = |all: &[&[&str]]| {
            let all: Vec<Volume> = all.iter().map(|at| volume("ext4", at)).collect();
            rough(&names, &all.iter().collect::<Vec<_>>())
        };
        let got = rough_of(&[&[""], &["home"]]);
        assert_eq!(got, [128 * 20 * MIB + 11, 7 * 20 * MIB + 7]);
        let got = rough_of(&[&[""], &["home"], &["usr"], &["var"]]);
        let want = [3 * 20 * MIB + 5, 7 * 20 * MIB + 7, 100 * 20 * MIB + 6];
        assert_eq!(got[..3], want);
        assert_eq!(got[3], 20 * 20 * MIB);
        // One file system at two places.
        let got = rough_of(&[&[""], &["home", "usr"]]);
        assert_eq!(got, [23 * 20 * MIB + 5, 1107 * 20 * MIB + 13]);
    }
}
