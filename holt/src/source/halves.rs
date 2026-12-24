//! Whole disks with an md superblock that show partitions (QA 25,
//! docs/design/stick-stacks.md).  With metadata 1.0 and 0.90 the array's data
//! starts where the disk does, so until the array runs the kernel shows each
//! disk of a RAID1 the array's partitions.  A disk that an older array left
//! its superblock on shows its own, and no single disk tells which it is.  So
//! an array is opened from such disks only where all it ran on are here and
//! alike (`misfit`); else each is opened as the disk it looks like, and the
//! words here say so.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::logged::Log;
use super::samples::{Kept, On, Stretch, Volume, places, shares, volumes};
use crate::bytes::{ByteSource, OffsetSource, le32, le64, u8_at};
use crate::parttable::{Table, read_table};
use crate::probe::md::{Member, member};
use crate::probe::{Content, probe_all};
use crate::report::{human, rfc3339};
use std::collections::{BTreeMap, BTreeSet};

/// A disk to read, by several threads in turn.
type Source = Box<dyn ByteSource + Send>;

/// A whole disk with an md superblock.
#[derive(Debug, Clone)]
pub struct Disk {
    pub dev: String,
    pub md: Member,
    /// Whether the kernel shows partitions on it.
    pub shows: bool,
    table: Option<Table>,
    /// Whether the table can be the array's.
    fits: bool,
    parts: Vec<Part>,
    /// Where `compare` found this and the array's other disks alike, or what
    /// isn't.
    compared: Option<Result<String, String>>,
}

/// A partition of it.
#[derive(Debug, Clone)]
struct Part {
    number: u32,
    /// Where on the disk it is, in bytes.
    start: u64,
    len: u64,
    /// What it holds: each signature's type, UUID and label.
    holds: Vec<(String, Option<String>, Option<String>)>,
    /// What changes with each mount and unmount of that (`written`).
    wrote: Option<Vec<u8>>,
    /// When it was last written to, in seconds since 1970.
    time: Option<u64>,
    /// How much was, by an XFS's or a btrfs's own count, which only grows.
    count: Option<u64>,
    /// What is compared on it, each by itself (`compared`).
    volumes: Vec<Volume>,
}

/// When C, a file system on PART, says that it was last written to, by the
/// clock, in seconds since 1970: an ext in its superblock, an XFS by when the
/// last inodes in its log changed.
fn when(part: &dyn ByteSource, c: &Content) -> Option<u64> {
    match c.kind.as_str() {
        "ext2" | "ext3" | "ext4" => {
            let sb = part.read_exact_at(1024, 1024)?;
            // s_wtime, and its high byte.
            Some(u64::from(le32(&sb, 48)) | u64::from(u8_at(&sb, 0x274)) << 32)
        }
        "xfs" => Log::read(part)?.when(),
        _ => None,
    }
}

/// What C, a file system or a container on PART, writes there each time it
/// is mounted and unmounted or its layout changes, and when that was.  What
/// is in a container isn't looked at.  None where that can't be read, or
/// isn't known.  Nothing for what this program doesn't open.
fn written(part: &dyn ByteSource, c: &Content) -> Option<(Vec<u8>, Option<u64>)> {
    match c.kind.as_str() {
        "ext2" | "ext3" | "ext4" => {
            let sb = part.read_exact_at(1024, 1024)?;
            Some((sb, None))
        }
        "btrfs" => {
            let sb = part.read_exact_at(0x10000, 4096)?;
            let generation = le64(&sb, 0x48);
            Some((sb, Some(generation)))
        }
        "xfs" => xfs(part).map(|(b, n)| (b, Some(n))),
        // All before its files, which changes when one comes or goes.  Not
        // when a boot loader writes into one, on one disk alone, as
        // systemd-boot does with its random seed at each boot.
        "vfat" => {
            let c = c.to_json();
            let n = |key| c.get_u64(key);
            let tables = n("fats")?.checked_mul(n("fat_sectors")?)?;
            let sectors = tables.checked_add(n("reserved_sectors")?)?;
            let len = usize::try_from(sectors.checked_mul(n("bytes_per_sector")?)?).ok();
            let len = len.filter(|&n| n < 1 << 26)?;
            Some((part.read_exact_at(0, len)?, None))
        }
        "crypto_LUKS" => Some((part.read_exact_at(0, 4096)?, None)),
        "LVM2_member" => {
            let vg = c.extra.as_ref().map(crate::json::Value::compact);
            let all = [c.to_json().compact(), vg.unwrap_or_default()];
            Some((all.concat().into_bytes(), None))
        }
        "zfs_member" | "linux_raid_member" => None,
        _ => Some((Vec::new(), None)),
    }
}

/// An XFS's superblock and the end of what its log holds, and how far the log
/// has come.  None for one whose log is on another device.
fn xfs(part: &dyn ByteSource) -> Option<(Vec<u8>, u64)> {
    let log = Log::read(part)?;
    let wrote = [part.read_exact_at(0, 512)?, log.last(128)?].concat();
    Some((wrote, log.come()?))
}

/// What is compared of PART, which holds FOUND: each logical volume by itself,
/// or all of it.  Swap may differ on a good array, and so may what isn't known:
/// a boot loader is written to each disk by itself.
pub(super) fn compared(part: &dyn ByteSource, found: &[Content]) -> Vec<Volume> {
    if found.iter().all(|c| c.kind == "swap") {
        return Vec::new();
    }
    let volume = |extents: Vec<Stretch>| {
        let (device, extents) = (part, extents.as_slice());
        let on = On { device, extents };
        let found = probe_all(&on);
        Volume {
            extents: extents.to_vec(),
            kind: found.first().map_or_else(String::new, |c| c.kind.clone()),
            when: found.iter().filter_map(|c| when(&on, c)).max(),
        }
    };
    let lvm = found.first().is_some_and(|c| c.kind == "LVM2_member");
    match volumes(part).filter(|_| lvm) {
        Some(all) => (all.into_iter().map(volume))
            .filter(|v| v.kind != "swap")
            .collect(),
        None => vec![volume(vec![(0, part.size())])],
    }
}

/// The partitions in TABLE of the disk SRC, with sectors of SS bytes.
fn parts(src: &dyn ByteSource, ss: u64, table: Option<&Table>) -> Vec<Part> {
    // (What is in an extended partition has numbers of its own.)
    let extended = |n: u32| {
        matches!(table, Some(Table::Mbr(m))
            if m.parts.iter().any(|p| p.number == n && p.is_extended()))
    };
    let extents = table.map(Table::extents).unwrap_or_default();
    (extents.into_iter())
        .filter(|(n, ..)| !extended(*n))
        .map(|(n, start, sectors)| {
            let (start, len) = (start.saturating_mul(ss), sectors.saturating_mul(ss));
            Part::read(n, src, start, len)
        })
        .collect()
}

impl Part {
    fn read(number: u32, inner: &dyn ByteSource, start: u64, len: u64) -> Self {
        let src = &OffsetSource { inner, start, len };
        let src = &Kept::new(src);
        let found = probe_all(src);
        let volumes = compared(src, &found);
        let mut wrote = Some(Vec::new());
        let mut count = None;
        for c in &found {
            match (written(src, c), &mut wrote) {
                (Some((b, n)), Some(all)) => {
                    all.extend(b);
                    count = count.or(n);
                }
                _ => wrote = None,
            }
        }
        Self {
            number,
            start,
            len,
            holds: (found.into_iter())
                .map(|c| (c.kind, c.uuid, c.label))
                .collect(),
            wrote,
            time: volumes.iter().filter_map(|v| v.when).max(),
            count,
            volumes,
        }
    }

    fn has(&self, kind: &str) -> bool {
        self.holds.iter().any(|h| h.0 == kind)
    }

    /// "partition 2 (ext4)".
    fn says(&self) -> String {
        match self.holds.first() {
            Some((kind, ..)) => format!("partition {} ({kind})", self.number),
            None => format!("partition {}", self.number),
        }
    }
}

impl Disk {
    /// The whole disk DEV, read through SRC, with sectors of SS bytes, if an
    /// md superblock marks it.
    pub fn read(dev: &str, src: &dyn ByteSource, ss: u64, shows: bool) -> Option<Self> {
        let table = read_table(src, ss);
        let md = member(src, ss, table.as_ref())?;
        Some(Self {
            dev: dev.into(),
            fits: (table.as_ref()).is_some_and(|t| md.can_have(t, src.size(), ss)),
            md,
            shows,
            parts: parts(src, ss, table.as_ref()),
            table,
            compared: None,
        })
    }

    /// Whether the machine may run on this disk as a half of its array: the
    /// disk would hold all of it, and nothing on it says that it is another's.
    pub fn half(&self) -> bool {
        let raid = self.parts.iter().any(|p| p.has("linux_raid_member"));
        self.md.mirrors() && self.md.active() && self.fits && !raid
    }

    /// `words` for this disk and DEV, read through SRC, which holds what
    /// this one does, but which no superblock that is whole marks.
    pub fn words_without(&self, dev: &str, src: &dyn ByteSource, ss: u64) -> Words {
        let mut other = Self {
            dev: dev.into(),
            parts: parts(src, ss, read_table(src, ss).as_ref()),
            ..self.clone()
        };
        // (It isn't one that the array ran on.)
        other.md.events = 0;
        let (last, way) = way(&[self, &other], true);
        Words {
            why: format!(
                "{} is marked as a disk of a {} ({}), but {dev} isn't, or its md superblock is damaged; {}",
                self.dev,
                self.md.raid(),
                self.md.array(),
                last
            ),
            way,
        }
    }

    /// Whether D is another half with something this one has.
    fn copy(&self, d: &Self) -> bool {
        let has = |d: &Self| -> BTreeSet<(String, String)> {
            let holds = d.parts.iter().flat_map(|p| p.holds.clone());
            holds.filter_map(|h| Some((h.0, h.1?))).collect()
        };
        d.half() && !has(self).is_disjoint(&has(d))
    }

    /// Whether this and D are one disk of an array, as a disk and its copy
    /// are, and one disk by two paths.
    pub fn same(&self, d: &Self) -> bool {
        (self.md.number, self.md.events) == (d.md.number, d.md.events)
    }

    /// What a spare holds that may be in use without its array: all but an
    /// ext file system written before the array was, a FAT and swap.  (To
    /// mount an XFS changes no time in it.)
    fn in_use(&self) -> Option<&Part> {
        let old = |p: &Part| p.count.is_none() && p.time.is_some_and(|t| t < self.md.updated);
        let idle = |p: &Part| {
            p.holds
                .iter()
                .all(|h| matches!(h.0.as_str(), "vfat" | "swap"))
        };
        self.parts.iter().find(|p| !idle(p) && !old(p))
    }
}

/// Those of SET that are its array's spares now.  (md leaves a spare's count
/// one behind when all that changes is that the array is written to or not.)
fn spare(set: &[&Disk], d: &Disk) -> bool {
    let newest = set.iter().map(|d| d.md.events).max();
    !d.md.active() && Some(d.md.events.saturating_add(1)) >= newest
}

/// "A", "A and B", "A, B and C".
fn list(items: &[&str]) -> String {
    match items.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => items.concat(),
    }
}

/// "A: X, B: Y", X and Y being what F says of the disks.
fn each(set: &[&Disk], f: impl Fn(&Disk) -> String) -> String {
    let all: Vec<String> = (set.iter())
        .map(|d| format!("{}: {}", d.dev, f(d)))
        .collect();
    all.join(", ")
}

/// Whether two disks have the same partition table.  (Not the boot code: GRUB
/// may be installed on one disk of an array.)
fn same_table(a: Option<&Table>, b: Option<&Table>) -> bool {
    match (a, b) {
        (Some(Table::Gpt { gpt: a, .. }), Some(Table::Gpt { gpt: b, .. })) => {
            a.disk_guid == b.disk_guid && a.alternate_lba == b.alternate_lba && a.parts == b.parts
        }
        (Some(Table::Mbr(a)), Some(Table::Mbr(b))) => {
            a.disk_signature == b.disk_signature && a.parts == b.parts
        }
        (None, None) => true,
        _ => false,
    }
}

/// Why SET, disks marked as one array's, can't be opened as that array
/// though they show partitions.  None where it is certain that these are the
/// array's: a RAID1, in sync, all the disks it last ran on here, and alike.
fn misfit(set: &[&Disk]) -> Option<String> {
    let (spares, on): (Vec<&Disk>, Vec<&Disk>) = set.iter().partition(|d| spare(set, d));
    let Some((first, rest)) = on.split_first() else {
        return Some("only a spare of the array is here".into());
    };
    if first.md.raid() != "RAID1" {
        return Some("only a RAID1's disks are opened together where they show partitions".into());
    }
    if rest.iter().any(|d| d.md.events != first.md.events) {
        let counts = each(&on, |d| d.md.events.to_string());
        return Some(format!("their event counts differ ({counts})"));
    }
    let pairs = || {
        let after = |i: usize| on.iter().skip(i.saturating_add(1));
        (on.iter().enumerate()).flat_map(move |(i, a)| after(i).map(move |b| (*a, *b)))
    };
    if let Some((a, b)) = pairs().find(|(a, b)| a.same(b)) {
        let (a, b) = (&a.dev, &b.dev);
        return Some(format!(
            "{a} and {b} are one disk of the array, or a disk and its copy"
        ));
    }
    let ran_on: BTreeSet<u32> = (on.iter()).flat_map(|d| d.md.ran_on.clone()).collect();
    if ran_on.len() > on.len() {
        let are = if rest.is_empty() { "is" } else { "are" };
        let (here, all) = (on.len(), ran_on.len());
        return Some(format!("only {here} of the array's {all} disks {are} here"));
    }
    let without = |(a, b): &(&Disk, &Disk)| !a.md.ran_on.contains(&b.md.number);
    if let Some((a, b)) = pairs().flat_map(|(a, b)| [(a, b), (b, a)]).find(without) {
        return Some(format!("{} ran without {}", a.dev, b.dev));
    }
    if rest.is_empty() {
        return Some(format!("the array last ran on {} alone", first.dev));
    }
    if !on.iter().all(|d| d.md.in_sync) {
        return Some("they aren't in sync".into());
    }
    if first.table.is_none() && rest.iter().all(|d| d.table.is_none()) {
        return Some("the array has no partition table".into());
    }
    if !(rest.iter()).all(|d| same_table(d.table.as_ref(), first.table.as_ref())) {
        return Some("their partition tables differ".into());
    }
    if !on.iter().all(|d| d.fits) {
        return Some("their partition table isn't the array's".into());
    }
    for (i, p) in first.parts.iter().enumerate() {
        if p.has("linux_raid_member") {
            return Some(format!("{} is another array's", p.says()));
        }
        // (With one table, each has the same partitions, in the same order.)
        let all: Vec<&Part> = on.iter().filter_map(|d| d.parts.get(i)).collect();
        if all.iter().any(|x| x.wrote.is_none()) {
            return Some(format!("{} can't be compared", p.says()));
        }
        let same = |x: &&Part| (&x.holds, &x.wrote, &x.volumes) == (&p.holds, &p.wrote, &p.volumes);
        if !all.iter().all(same) {
            let time = |d: &Disk| d.parts.get(i)?.time.map(rfc3339);
            let mut times: Vec<String> = on.iter().filter_map(|d| time(d)).collect();
            times.dedup();
            let last = if times.len() > 1 && on.iter().all(|d| time(d).is_some()) {
                let times = each(&on, |d| time(d).unwrap_or_default());
                format!(", last written to at different times ({times})")
            } else {
                String::new()
            };
            return Some(format!("{} isn't the same on them{last}", p.says()));
        }
        // An array is written to last of all when its machine stops, after
        // what is on it.
        let ran = first.md.updated;
        let last = p.volumes.iter().filter_map(|v| v.when).max();
        if let Some(t) = last.filter(|&t| t > ran) {
            let (t, ran) = (rfc3339(t), rfc3339(ran));
            let p = p.says();
            return Some(format!(
                "{p} was last written to at {t}, and the array at {ran}"
            ));
        }
    }
    if let Some(Err(why)) = &first.compared {
        return Some(why.clone());
    }
    let (d, p) = spares.iter().find_map(|d| Some((d, d.in_use()?)))?;
    Some(format!(
        "the array's spare {} may be in use by itself ({})",
        d.dev,
        p.says()
    ))
}

/// Those of SET, disks marked as one array's, that are certain to be that
/// array: one it went on without is left out.  Empty where nothing is.
pub fn certain<'a>(set: &[&'a Disk]) -> Vec<&'a Disk> {
    let newest = set.iter().map(|d| d.md.events).max();
    let mut now = set.to_vec();
    now.retain(|d| Some(d.md.events) == newest || spare(set, d));
    if misfit(&now).is_some() {
        now.clear();
    }
    now
}

/// Compares what is on the disks of each array among DISKS that all else says
/// is certain, reading a disk as OPEN gives it.  What `written` compares is at
/// the start of a partition: a copy of one that stopped early, or left a part
/// out, has it too.
pub fn compare(disks: &mut [Disk], open: impl Fn(&str) -> Option<Source>) {
    let shown = disks.iter().filter(|d| d.shows);
    let arrays: BTreeSet<String> = shown.map(|d| d.md.uuid.clone()).collect();
    for uuid in arrays {
        let set: Vec<&Disk> = disks.iter().filter(|d| d.md.uuid == uuid).collect();
        let mut on = certain(&set);
        on.retain(|d| d.md.active());
        if on.is_empty() {
            continue;
        }
        let found = Some(alike(&on, &open));
        let on: Vec<String> = on.iter().map(|d| d.dev.clone()).collect();
        for d in disks.iter_mut().filter(|d| on.contains(&d.dev)) {
            d.compared.clone_from(&found);
        }
    }
}

/// Where the partitions on the disks ON, which have one table, were compared
/// and are alike, or what isn't.
fn alike(on: &[&Disk], open: &impl Fn(&str) -> Option<Source>) -> Result<String, String> {
    let read = |d: &&Disk| open(&d.dev).ok_or_else(|| format!("{} can't be read", d.dev));
    let mut disks = on.iter().map(read).collect::<Result<Vec<_>, _>>()?;
    let parts = on.first().map_or(&[][..], |d| &d.parts);
    let sizes: Vec<u64> = (parts.iter().flat_map(|p| &p.volumes))
        .map(Volume::size)
        .collect();
    let mut shares = shares(&sizes).into_iter();
    let mut said = Vec::new();
    for p in parts {
        if p.volumes.is_empty() {
            said.push(format!("{} not at all", p.says()));
            continue;
        }
        let volumes: Vec<(&Volume, u64)> = p.volumes.iter().zip(shares.by_ref()).collect();
        let (start, len) = (p.start, p.len);
        let places = |d: &Source| {
            let inner = &**d;
            let part = OffsetSource { inner, start, len };
            places(&Kept::new(&part), &volumes)
        };
        // (What each says of where its files are.)
        let places = &places;
        let each = at_once(disks.iter_mut().map(|d| move || places(d)));
        let each = each.into_iter().collect::<Result<Vec<_>, _>>();
        let each = each.map_err(|why| format!("{} can't be compared, as {why}", p.says()))?;
        let Some((places, rest)) = each.split_first() else {
            continue;
        };
        if rest.iter().any(|other| other != places) {
            return Err(format!("{} isn't the same on them", p.says()));
        }
        for &(at, len) in places {
            let len = usize::try_from(len).unwrap_or(0);
            let from = start.saturating_add(at);
            let got = at_once(disks.iter_mut().map(|d| move || d.read_at(from, len)));
            if let Some((d, _)) = on.iter().zip(&got).find(|(_, b)| b.len() < len) {
                let (p, at) = (p.says(), human(at));
                return Err(format!(
                    "{p} can't be compared, as {} can't be read {at} into it",
                    d.dev
                ));
            }
            let Some((a, rest)) = got.split_first() else {
                continue;
            };
            if let Some(b) = rest.iter().find(|b| *b != a) {
                let same = a.iter().zip(b).take_while(|(x, y)| x == y).count();
                let at = human(at.saturating_add(same as u64));
                return Err(format!("{} isn't the same on them, {at} into it", p.says()));
            }
        }
        let read = places.iter().fold(0u64, |n, x| n.saturating_add(x.1));
        said.push(if read == len {
            format!("{} whole", p.says())
        } else {
            let (n, read, len) = (places.len(), human(read), human(len));
            format!("{} in {n} places ({read} of {len})", p.says())
        });
    }
    Ok(said.join(", "))
}

/// What each of JOBS, one for a disk, gives, all done at the same time.
pub fn at_once<T: Send, J: FnOnce() -> T + Send>(jobs: impl Iterator<Item = J>) -> Vec<T> {
    std::thread::scope(|s| {
        let all: Vec<_> = jobs.map(|job| s.spawn(job)).collect();
        let all = all.into_iter().map(std::thread::ScopedJoinHandle::join);
        all.map(|got| got.unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

/// Which of an array's disks were written to last.
enum Last<'a> {
    /// These; SURE: by the clock.  A count of its own tells no more than which
    /// has more behind it, if both were in use since.
    On(Vec<&'a str>, bool),
    /// By partition, where it isn't the same disks for each.
    Apart(Vec<(u32, Vec<&'a str>)>),
    Unknown,
}

impl Last<'_> {
    fn says(&self) -> String {
        match self {
            Self::On(disks, _) => {
                let were = if disks.len() > 1 { "were" } else { "was" };
                format!("{} {were} written to last", list(disks))
            }
            Self::Apart(parts) => {
                let all: Vec<String> = (parts.iter())
                    .map(|(n, on)| format!("partition {n} on {}", list(on)))
                    .collect();
                let all = all.join(", ");
                all.replacen(" on ", " was written to last on ", 1)
            }
            Self::Unknown => "which was written to last can't be told".into(),
        }
    }
}

/// Which of SET, disks of one array, was written to last, as far as the file
/// systems on them tell: by the clock, and else by what they count.
fn last<'a>(set: &[&'a Disk]) -> Last<'a> {
    // Those of DISKS that say the most, where each says something, unless
    // all say that.
    let most = |disks: &[(&'a str, Option<u64>)]| {
        let max = disks.iter().map(|d| d.1).max()?;
        let of: Vec<&str> = (disks.iter()).filter(|d| d.1 == max).map(|d| d.0).collect();
        let all = disks.iter().all(|d| d.1.is_some());
        (all && of.len() < disks.len()).then_some(of)
    };
    // One file system on several of them, by partition.
    let mut parts: BTreeMap<u32, Vec<(&str, &Part)>> = BTreeMap::new();
    for d in set {
        for p in (d.parts.iter()).filter(|p| p.time.is_some() || p.count.is_some()) {
            let all = parts.entry(p.number).or_default();
            if all.first().is_none_or(|(_, x)| x.holds == p.holds) {
                all.push((&d.dev, p));
            }
        }
    }
    let newer: Vec<(u32, Vec<&str>, bool)> = (parts.iter())
        .filter_map(|(n, all)| {
            let by = |f: fn(&Part) -> Option<u64>| {
                let all: Vec<_> = all.iter().map(|(d, p)| (*d, f(p))).collect();
                most(&all)
            };
            let time = by(|p| p.time).map(|of| (*n, of, true));
            time.or_else(|| Some((*n, by(|p| p.count)?, false)))
        })
        .collect();
    if let Some((_, of, _)) = newer.first() {
        if newer.iter().all(|(_, x, _)| x == of) {
            return Last::On(of.clone(), newer.iter().any(|x| x.2));
        }
        return Last::Apart(newer.into_iter().map(|(n, of, _)| (n, of)).collect());
    }
    // Else by the clock, where each has a file system that says.
    let clock = |d: &Disk| d.parts.iter().filter_map(|p| p.time).max();
    let times: Vec<_> = set.iter().map(|d| (d.dev.as_str(), clock(d))).collect();
    most(&times).map_or(Last::Unknown, |of| Last::On(of, true))
}

/// Why disks that are marked as one array's aren't opened as that, and what
/// to do.
pub struct Words {
    pub why: String,
    pub way: String,
}

/// `Words` for SET, two or more disks marked as one array's, of which the PAIR
/// hold the SAME, or a system each.  None where they are the array.
pub fn words(set: &[&Disk], pair: [&Disk; 2], same: bool) -> Option<Words> {
    let why = misfit(set)?;
    let md = &set.first()?.md;
    let devs: Vec<&str> = set.iter().map(|d| d.dev.as_str()).collect();
    // (What else is marked, a spare maybe, may be in use by itself.)
    let [a, b] = pair;
    let mut set = set.to_vec();
    set.retain(|d| !same || [&a.dev, &b.dev].contains(&&d.dev) || a.copy(d));
    let (last, way) = way(&set, same);
    Some(Words {
        why: format!(
            "{} are marked as disks of one {} ({}), but {why}; {}",
            list(&devs),
            md.raid(),
            md.array(),
            last
        ),
        way,
    })
}

/// Which of SET was written to last, and what to do about them: open one disk
/// without the others.  That works whatever doesn't fit, as each has all of
/// the array.  To start that and shut it down again doesn't, on a good one
/// whose disks can't be compared, or differ in what is free; and load
/// restores a backup of one disk, but no partitions in an array.
fn way(set: &[&Disk], same: bool) -> (String, String) {
    let (both, neither, either, other, it) = match set.len() {
        2 => ("both", "neither", "either", "the other", "it"),
        _ => ("all", "none of them", "any", "the others", "them"),
    };
    let from = |one: &str, out: &str| {
        format!("back up from {one} without {out} (no --disk for {it}, or disconnect {it})")
    };
    if !same {
        let from = from("the one this machine runs on", other);
        let way = format!("{from}, as each has a system of its own");
        return (last(set).says(), way);
    }
    // (One that is being rebuilt, or a spare, hasn't all of it.)
    let mut whole = set.to_vec();
    whole.retain(|d| d.md.active() && d.md.in_sync);
    if whole.is_empty() {
        whole = set.to_vec();
    }
    let last = last(&whole);
    let says = last.says();
    let copies = format!("as {both} are copies of one disk of this machine");
    let shows = "(lsblk in the running system shows which)";
    let (disks, sure) = match last {
        Last::On(disks, sure) => (disks, sure),
        Last::Apart(_) => {
            let way =
                format!("back up the running system, as {neither} has all that was written last");
            return (says, way);
        }
        Last::Unknown if whole.len() < set.len() => {
            (whole.iter().map(|d| d.dev.as_str()).collect(), false)
        }
        Last::Unknown => {
            // Whether the array last ran on each of them.
            let ran = |x: &Disk, d: &Disk| {
                x.md.events == d.md.events && x.md.ran_on.contains(&d.md.number)
            };
            let all = set.iter().all(|d| set.iter().all(|x| ran(x, d)));
            let any = if all {
                format!("{either} will do if it runs on that array, else ")
            } else {
                String::new()
            };
            let from = from("one of them", other);
            let way = format!("{from}, {copies}: {any}take the one it runs on {shows}");
            return (says, way);
        }
    };
    let mut out: Vec<&str> = set.iter().map(|d| d.dev.as_str()).collect();
    out.retain(|d| !disks.contains(d));
    let out = match disks.len() {
        1 => list(&out),
        _ => other.into(),
    };
    let from = from(&disks.join(" or "), &out);
    let sure = if sure {
        String::new()
    } else {
        format!(": make sure that it runs on that one {shows}")
    };
    (says, format!("{from}, {copies}{sure}"))
}

/// The note for D, one of SET, which is opened as a disk of its own.
pub fn note(d: &Disk, set: &[&Disk]) -> String {
    let marked = format!(
        "{} is marked as a {} of a {} ({}, last updated {})",
        d.dev,
        if d.md.active() { "disk" } else { "spare" },
        d.md.raid(),
        d.md.array(),
        rfc3339(d.md.updated)
    );
    if d.half() {
        let why = misfit(set).unwrap_or_default();
        format!(
            "{marked}, but opened as a disk of its own, as {why}; if this machine runs on that array, the backup is of one half of it, maybe an old one, which bko-holt load restores as a plain disk"
        )
    } else {
        format!("{marked}, but the partitions it shows are taken as its own")
    }
}

/// The note for ARRAY, `certain` disks that are opened as that: how certain.
pub fn array_note(array: &[&Disk]) -> Option<String> {
    let on: Vec<&&Disk> = array.iter().filter(|d| d.md.active()).collect();
    let d = on.first()?;
    let devs: Vec<&str> = on.iter().map(|d| d.dev.as_str()).collect();
    let Some(Ok(places)) = &d.compared else {
        return None;
    };
    Some(format!(
        "{} are opened as one {} ({}), as they are alike where they were compared: {places}",
        list(&devs),
        d.md.raid(),
        d.md.array()
    ))
}

/// The note for D, a spare of an array that is opened, whose partitions
/// aren't.
pub fn spare_note(d: &Disk) -> String {
    format!(
        "{} is a spare of a {} ({}), which writes over it when a disk fails: the partitions it shows, left of an older use, aren't backed up",
        d.dev,
        d.md.raid(),
        d.md.array()
    )
}

#[cfg(test)]
mod tests {
    use super::super::logged::sample::{inode, record};
    use super::super::samples::sample::{Big, ext4, xfs, xfs_of};
    use super::*;
    use crate::bytes::MemSource;
    use crate::fatfs::{Kind, testimg, testimg::Geometry};
    use crate::parttable::build::mbr_entry;
    use crate::probe::{btrfs, ext, fat, luks, lvm, md::sample, misc};
    use std::sync::Arc;

    const START: usize = 2048 * 512;
    const DEVS: [&str; 3] = ["/dev/vda", "/dev/vdb", "/dev/vdc"];

    /// Disk NO of a RAID1 of two, whose one partition holds FS.
    #[allow(clippy::arithmetic_side_effects)]
    fn image(no: u32, fs: &[u8]) -> Vec<u8> {
        let mut img = sample::disk("1.0", 16384, 1, 16128);
        mbr_entry(&mut img[..512], 0, 0, 0x83, 2048, 14080);
        img[START..START + fs.len()].copy_from_slice(fs);
        sample::mark(&mut img, "1.0", no, &[0, 1], 40, sample::UPDATED);
        img
    }

    fn read(images: &[Vec<u8>]) -> Vec<Disk> {
        let all: BTreeMap<&str, &Vec<u8>> = DEVS.into_iter().zip(images).collect();
        let open = |dev: &str| Some(Box::new(MemSource(all[dev].clone())) as Source);
        let mut disks: Vec<Disk> = (all.keys())
            .map(|dev| Disk::read(dev, &*open(dev).unwrap(), 512, true).unwrap())
            .collect();
        compare(&mut disks, open);
        disks
    }

    /// Two disks of an array, whose one partition, of LEN bytes, is read ON
    /// them.
    fn read_on(on: &[Big; 2], len: u64) -> Vec<Disk> {
        let mut disks = read(&[image(0, &[]), image(1, &[])]);
        for (d, big) in disks.iter_mut().zip(on) {
            d.parts = vec![Part::read(1, big, START as u64, len)];
            d.compared = None;
        }
        compare(&mut disks, |dev| {
            let no = DEVS.iter().position(|d| *d == dev)?;
            Some(Box::new(on[no].clone()))
        });
        disks
    }

    fn why(images: &[Vec<u8>]) -> Option<String> {
        misfit(&read(images).iter().collect::<Vec<_>>())
    }

    /// An XFS whose log, of 512 blocks, was last written at block END of
    /// round ROUND.
    #[allow(clippy::arithmetic_side_effects)]
    fn xfs_image(round: u32, end: usize) -> Vec<u8> {
        let mut img = crate::probe::xfs::sample::image("data");
        img.resize((32 + 512) * 512, 0);
        img[48..56].copy_from_slice(&4u64.to_be_bytes());
        img[96..100].copy_from_slice(&64u32.to_be_bytes());
        img[124] = 16;
        for i in 0..512 {
            let b = &mut img[(32 + i) * 512..][..512];
            let round = if i < end { round } else { round - 1 };
            // A record's first block.
            let first = if i % 8 == 0 { 0xfeed_babe } else { round };
            b[..4].copy_from_slice(&u32::to_be_bytes(first));
            b[4..8].copy_from_slice(&round.to_be_bytes());
        }
        img
    }

    /// A volume group's metadata, with one LV from 1 MiB on, of 2.5 MiB.
    fn one_lv() -> String {
        let vg = lvm::sample::METADATA.replace("extent_size = 8192", "extent_size = 128");
        vg.replace("extent_count = 3000", "extent_count = 40")
    }

    /// QA 25: a half that was mounted by itself since is known by what its
    /// file system writes then, and one that isn't all of the other by what
    /// else is on it.
    #[test]
    fn halves_are_alike_by_what_a_mount_writes() {
        let set = |img: &[u8], at: usize, bytes: &[u8]| {
            let mut img = img.to_vec();
            img[at..at + bytes.len()].copy_from_slice(bytes);
            img
        };
        let ext4 = ext::sample::image(0x4, 0x40, 0, "root");
        let btrfs = btrfs::sample::image("root", 0);
        let luks = luks::sample::luks2("6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "");
        let pv = lvm::sample::pv_with(512, 1 << 20, &one_lv());
        let esp = Geometry {
            kind: Kind::Fat32,
            total: 14080,
            spc: 1,
            reserved: 32,
            fatsz: 111,
            root_entries: 0,
            first: 2,
        };
        let esp = testimg::fat(esp, 7, "EFI", &[testimg::file("shimx64.efi", [7; 2000])]);
        // Its cluster NO.
        let at = |no: usize| (32 + 2 * 111 + no - 2) * 512;
        let (swap, grub) = (misc::sample::swap(8, "swap"), vec![7; 0x8000]);
        // An XFS whose log, which has come to block END, has an inode that was
        // changed AT.
        let logged = |end: usize, at: u32| {
            let log = record(3, 32 << 10, &inode(7, [5, 4, at]));
            set(&xfs_image(3, end), (32 + end - 2) * 512, &log)
        };
        let (a, b) = (
            "/dev/vda was written to last",
            "/dev/vdb was written to last",
        );
        let unknown = "which was written to last can't be told";
        for (kind, one, other, last_is) in [
            ("ext4", ext4.clone(), set(&ext4, 1024 + 48, &[9]), Some(b)),
            // By another field than its time; and that in this century.
            (
                "ext4",
                ext4.clone(),
                set(&ext4, 1024 + 52, &[9]),
                Some(unknown),
            ),
            (
                "ext4",
                set(&ext4, 1024 + 0x274, &[1]),
                ext4.clone(),
                Some(a),
            ),
            ("btrfs", btrfs.clone(), set(&btrfs, 0x10048, &[10]), Some(b)),
            ("xfs", xfs_image(3, 100), xfs_image(3, 101), Some(b)),
            ("xfs", xfs_image(4, 1), xfs_image(3, 511), Some(a)),
            ("xfs", xfs_image(3, 512), xfs_image(3, 511), Some(a)),
            // Both were in use since, the one before the other, and more; and
            // one whose log has no inode.
            ("xfs", logged(200, 600), logged(100, 700), Some(b)),
            ("xfs", logged(200, 600), xfs_image(3, 100), Some(a)),
            // As far, with something else.
            (
                "xfs",
                xfs_image(3, 100),
                set(&xfs_image(3, 100), (32 + 99) * 512 + 9, &[1]),
                Some(unknown),
            ),
            // The header's sequence number.
            (
                "crypto_LUKS",
                luks.clone(),
                set(&luks, 23, &[9]),
                Some(unknown),
            ),
            // Another disk's ESP, one with one more file, and one whose
            // boot loader wrote into a file that is gone since.
            ("vfat", esp.clone(), set(&esp, 67, &[8]), Some(unknown)),
            (
                "vfat",
                esp.clone(),
                set(&esp, 32 * 512 + 4 * 100, &[8]),
                Some(unknown),
            ),
            ("vfat", esp.clone(), set(&esp, at(100), &[8]), None),
            // What no LV has, what was swapped out, and a boot loader's own
            // partition.
            ("LVM2_member", pv.clone(), set(&pv, 0x380_000, &[9]), None),
            ("swap", swap.clone(), set(&swap, 0x3000, &[8]), None),
            ("", grub.clone(), set(&grub, 0x3000, &[8]), None),
        ] {
            let set = [image(0, &one), image(1, &other)];
            let said = why(&set);
            let disks = read(&set);
            let disks: Vec<&Disk> = disks.iter().collect();
            let n = if last_is.is_none() { 2 } else { 0 };
            assert_eq!(certain(&disks).len(), n, "{kind}: {said:?}");
            assert_eq!(
                words(&disks, [disks[0], disks[1]], true).is_some(),
                last_is.is_some(),
                "{kind}: {said:?}"
            );
            let Some(last_is) = last_is else { continue };
            let said = said.unwrap();
            let part = format!("partition 1 ({kind}) isn't the same on them");
            assert!(said.starts_with(&part), "{said}");
            assert!(!said.contains("into it"), "{said}");
            assert_eq!(way(&disks, true).0, last_is, "{kind}");
        }
        // Beside that, a file, or what is in a container.
        for (kind, fs, at, into) in [
            ("btrfs", &btrfs, 0x11000, "68 KiB"),
            // (Past the end of its log, from before.)
            ("xfs", &xfs_image(3, 100), (32 + 100) * 512, "66 KiB"),
            ("crypto_LUKS", &luks, 0x80000, "512 KiB"),
            ("LVM2_member", &pv, 0x200_000, "2 MiB"),
            ("vfat", &esp, at(4), "128 KiB"),
        ] {
            let said = why(&[image(0, fs), image(1, &set(fs, at, &[9]))]);
            let says = format!("partition 1 ({kind}) isn't the same on them, {into} into it");
            assert_eq!(said, Some(says));
        }
        // The volume group's metadata.
        let text = "vg0 {\nid = \"x\"\nseqno = 5\n}\n";
        let newer = lvm::sample::pv_with(512, 1 << 20, text);
        let said = why(&[image(0, &pv), image(1, &newer)]).unwrap();
        assert!(said.contains("(LVM2_member) isn't the same"), "{said}");
        // An XFS with its log on another device, and one that is cut off.
        let away = set(&xfs_image(3, 100), 48, &[0; 8]);
        let short = set(&xfs_image(3, 100), 96, &u32::to_be_bytes(1 << 20));
        for fs in [away, short] {
            let said = why(&[image(0, &fs), image(1, &fs)]);
            assert_eq!(said.as_deref(), Some("partition 1 (xfs) can't be compared"));
        }
    }

    /// What is read of a disk of a terabyte takes seconds, and shows what a
    /// copy left out.
    #[test]
    fn what_a_copy_left_out_shows_on_a_big_disk() {
        const GROUP: usize = 128 << 20;
        let len = 7451 * GROUP;
        // Since the array was given up, 64 MiB of files were written again,
        // in the same blocks, in one of seven times 16 groups: only their
        // inodes show it.
        let changed: Vec<usize> = (0..375)
            .filter(|n| n % 7 == 3)
            .flat_map(|n| {
                let at = n * 16 * GROUP;
                let files = (0..64).map(move |i| at + GROUP + (i << 20));
                files.chain([at + (1250 + 32) * 4096 + 100 * 256])
            })
            .collect();
        let disks = |left_out: std::ops::Range<usize>, cut: usize| {
            let reads = [Arc::default(), Arc::default()];
            let big = |on: &[usize], no: usize, cut| Big {
                size: (START + len - cut) as u64,
                has: (on.iter().map(|at| ((START + at) as u64, vec![1])))
                    .chain([(START as u64, ext4(7451, 6000))])
                    .collect(),
                reads: Arc::clone(&reads[no]),
            };
            let mut copied = changed.clone();
            copied.retain(|at| !left_out.contains(at));
            let both = [big(&changed, 0, 0), big(&copied, 1, cut)];
            let disks = read_on(&both, len as u64);
            let array: Vec<&Disk> = disks.iter().collect();
            let said = misfit(&array).or_else(|| array_note(&array)).unwrap();
            (said, reads.map(|r| r.lock().unwrap().clone()))
        };
        let (said, reads) = disks(0..0, 0);
        let note = "/dev/vda and /dev/vdb are opened as one RAID1 (md array host:0, metadata 1.0, UUID 30313233:34353637:38393a3b:3c3d3e3f), as they are alike where they were compared: partition 1 (ext4) in ";
        let places = said.strip_prefix(note).unwrap();
        assert_eq!(places, "864 places (864 MiB of 931 GiB)");
        for all in reads {
            let bytes: usize = all.iter().map(|(_, n)| n).sum();
            assert!(
                all.len() < 870 && bytes < 870 << 20,
                "{}: {bytes}",
                all.len()
            );
        }
        let all = 6000 * GROUP;
        for left_out in [
            0..len,
            all / 10..len,
            all / 2..len,
            all / 5 * 4..len,
            // And 16 GiB of it, somewhere.
            all / 3..all / 3 + 128 * GROUP,
        ] {
            let (said, _) = disks(left_out.clone(), 0);
            let (what, into) = said.split_once(", ").unwrap();
            assert_eq!(what, "partition 1 (ext4) isn't the same on them");
            assert!(into.ends_with(" GiB into it"), "{left_out:?}: {into}");
        }
        // A bad sector: the other disk is read there, with nothing said.
        let (said, _) = disks(0..0, len / 2);
        let says = "partition 1 (ext4) can't be compared, as /dev/vdb can't be read ";
        assert!(said.starts_with(says), "{said}");
    }

    /// However many volumes there are on an array, a hard disk takes some half
    /// a minute to be compared, and to see what is on them.
    #[test]
    #[allow(clippy::arithmetic_side_effects)]
    fn many_volumes_take_no_longer_than_one() {
        const EXTENT: u64 = 4 << 20;
        // How long such a disk takes, in milliseconds: 15 to get to each place,
        // and then 7 for a MiB.
        let time = |reads: &[(u64, usize)]| {
            let (mut next, mut time) = (0, 0);
            for &(at, len) in reads {
                time += if at == next { 0 } else { 15_000 } + len / 150;
                next = at + len as u64;
            }
            time / 1000
        };
        for (n, kind) in [
            (1, "ext4"),
            (10, "ext4"),
            (60, "ext4"),
            (1, "xfs"),
            (60, "xfs"),
        ] {
            // A terabyte, each taking as much of it.
            let extents = 238_000 / n;
            let volume = |no: u64| {
                let at = no * extents;
                format!(
                    "lv{no} {{\nsegment1 {{\nextent_count = {extents}\ntype = \"striped\"\nstripes = [ \"pv0\", {at} ]\n}}\n}}\n"
                )
            };
            let (start, _) = (lvm::sample::METADATA.split_once("logical_volumes {")).unwrap();
            let volumes: String = (0..n).map(volume).collect();
            let text = format!("{start}logical_volumes {{\n{volumes}}}\n}}\n");
            let mut pv = lvm::sample::pv_with(512, 1 << 20, &text);
            pv.truncate(1 << 20);
            let fs = if kind == "ext4" {
                let groups = u32::try_from(extents / 32).unwrap();
                vec![(0, ext4(groups, groups / 2))]
            } else {
                xfs_of(4, u32::try_from(extents * 256).unwrap())
            };
            let on = |no: u64| {
                let at = (START as u64) + (1 << 20) + no * extents * EXTENT;
                fs.iter().map(move |(within, b)| (at + within, b.clone()))
            };
            let len = (1 << 20) + 238_000 * EXTENT;
            let both = [0, 1].map(|_| Big {
                size: START as u64 + len,
                has: [(START as u64, pv.clone())]
                    .into_iter()
                    .chain((0..n).flat_map(on))
                    .collect(),
                reads: Arc::default(),
            });
            let said = read_on(&both, len)[0].compared.clone().unwrap().unwrap();
            let places = said.strip_prefix("partition 1 (LVM2_member) in ").unwrap();
            let places: u32 = places.split_once(" places (").unwrap().0.parse().unwrap();
            assert!(places > 500, "{n} of {kind}: {said}");
            for big in both {
                let time = time(&big.reads.lock().unwrap());
                assert!(time < 30_000, "{n} of {kind}: {time} ms, {said}");
            }
        }
    }

    /// Which places are compared goes by what each disk says of where its
    /// files are: a block of an XFS's inode tree that isn't itself one.
    #[test]
    fn disks_that_say_their_files_are_elsewhere_are_not_alike() {
        let compared = |byte: u8| {
            let on = [0, byte].map(|byte| {
                let mut has = xfs();
                // How many inodes a leaf names.
                let leaf = has.iter_mut().find(|(at, _)| *at == 40_002 * 4096);
                leaf.unwrap().1[7] ^= byte;
                for (at, _) in &mut has {
                    *at += START as u64;
                }
                let (size, reads) = (START as u64 + (1000 << 30), Arc::default());
                Big { size, has, reads }
            });
            read_on(&on, 1000 << 30)[0].compared.clone().unwrap()
        };
        let places = "partition 1 (xfs) in 8";
        let said = compared(0).unwrap();
        assert!(said.starts_with(places), "{said}");
        let says = "partition 1 (xfs) isn't the same on them";
        assert_eq!(compared(8).unwrap_err(), says);
    }

    /// Of a LUKS partition that is too big to compare whole, no part a copy
    /// left out would be sure to show.
    #[test]
    fn a_big_partition_whose_files_cant_be_seen_is_not_certain() {
        let luks = luks::sample::luks2("6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "");
        let compared = |len: u64| {
            let on = [0, 1].map(|_| {
                let has = vec![(START as u64, luks.clone())];
                let (size, reads) = (START as u64 + len, Arc::default());
                Big { size, has, reads }
            });
            misfit(&read_on(&on, len).iter().collect::<Vec<_>>())
        };
        assert_eq!(compared(1728 << 20), None);
        assert_eq!(
            compared(1729 << 20).unwrap(),
            "partition 1 (crypto_LUKS) can't be compared, as where its files are can't be seen"
        );
    }

    /// The other reasons not to open an array from such disks.
    #[test]
    fn an_array_is_opened_only_from_all_its_disks_and_alike() {
        let ext4 = ext::sample::image(0x4, 0x40, 0, "root");
        let disk = |no: u32| image(no, &ext4);
        let mark = |mut img: Vec<u8>, no: u32, roles: &[u16], events: u64| {
            sample::mark(&mut img, "1.0", no, roles, events, sample::UPDATED);
            img
        };
        let edit = |mut img: Vec<u8>, change: &dyn Fn(&mut [u8])| {
            sample::edit(&mut img, "1.0", change);
            img
        };
        assert_eq!(why(&[disk(0), disk(1)]), None);
        let raid10 = |sb: &mut [u8]| sb[72] = 10;
        let syncing = |sb: &mut [u8]| sb[208..216].fill(0);
        let mut own = disk(1);
        own[440] = 7;
        let mut bare = disk(1);
        bare[..512].fill(0);
        let mut past = [disk(0), disk(1)];
        for img in &mut past {
            mbr_entry(&mut img[..512], 0, 0, 0x83, 2048, 14100);
        }
        let inner = sample::disk("1.2", 14080, 1, 8000);
        for (set, says) in [
            (
                [disk(0), disk(1)].map(|d| edit(d, &raid10)),
                "only a RAID1's disks are opened together",
            ),
            (
                [disk(0), disk(0)],
                "/dev/vda and /dev/vdb are one disk of the array, or a disk and its copy",
            ),
            ([disk(0), edit(disk(1), &syncing)], "they aren't in sync"),
            ([disk(0), own], "their partition tables differ"),
            ([disk(0), bare.clone()], "their partition tables differ"),
            (past, "their partition table isn't the array's"),
            (
                [image(0, &inner), image(1, &inner)],
                "partition 1 (linux_raid_member) is another array's",
            ),
            // (Three-way, and it last ran on two of the three.)
            (
                [
                    mark(disk(0), 0, &[0, 0xfffe, 2], 40),
                    mark(disk(1), 1, &[0, 1, 2], 31),
                ],
                "their event counts differ (/dev/vda: 40, /dev/vdb: 31)",
            ),
        ] {
            let said = why(&set).unwrap();
            assert!(said.starts_with(says), "{said}, not {says}");
        }
        // The machine ran on a half since, and the other is a copy of it.
        let since = |fs: &[u8], at: usize, time: &dyn Fn(u32) -> Vec<u8>| {
            for secs in [0, 1] {
                let mut fs = fs.to_vec();
                let time = time(sample::UPDATED + secs);
                fs[at..][..time.len()].copy_from_slice(&time);
                let said = why(&[image(0, &fs), image(1, &fs)]);
                let kind = Disk::read("", &MemSource(image(0, &fs)), 512, true).unwrap();
                let kind = &kind.parts[0].holds[0].0;
                let says = format!(
                    "partition 1 ({kind}) was last written to at 2026-11-04T21:44:06Z, and the array at 2026-11-04T21:44:05Z"
                );
                assert_eq!(said, (secs > 0).then_some(says));
            }
        };
        since(&ext4, 1024 + 48, &|at| at.to_le_bytes().to_vec());
        // Of an XFS, that of the last inode in its log.
        let log = record(3, 32 << 10, &inode(7, [5, 4, 6]));
        let mut logged = xfs_image(3, 100);
        logged[(32 + 98) * 512..][..1024].copy_from_slice(&log);
        // (After a header, two of the operations' and another region.)
        let ctime = (32 + 99) * 512 + 12 + 56 + 12 + 48;
        since(&logged, ctime, &|at| at.to_le_bytes().to_vec());
        // In a logical volume.
        for (fs, at) in [(&ext4, 1024 + 48), (&logged, ctime)] {
            let mut pv = lvm::sample::pv_with(512, 1 << 20, &one_lv());
            pv[1 << 20..][..fs.len()].copy_from_slice(fs);
            since(&pv, (1 << 20) + at, &|at| at.to_le_bytes().to_vec());
        }
        let mut two = [bare.clone(), bare];
        sample::mark(&mut two[0], "1.0", 0, &[0, 1], 40, sample::UPDATED);
        assert_eq!(why(&two).unwrap(), "the array has no partition table");
        assert_eq!(
            why(&[disk(0)]).unwrap(),
            "only 1 of the array's 2 disks is here"
        );
        let alone = mark(disk(0), 0, &[0, 0xffff], 40);
        assert_eq!(
            why(&[alone]).unwrap(),
            "the array last ran on /dev/vda alone"
        );
        // One that left it is no part of what is certain, but of the reason.
        let roles = &[0, 1, 0xfffe];
        let set = [
            mark(disk(0), 0, roles, 40),
            mark(disk(1), 1, roles, 40),
            mark(disk(2), 2, &[0, 1, 2], 31),
        ];
        assert!(
            why(&set)
                .unwrap()
                .ends_with("(/dev/vda: 40, /dev/vdb: 40, /dev/vdc: 31)")
        );
        let disks = read(&set);
        let array = certain(&disks.iter().collect::<Vec<_>>());
        let array: Vec<&str> = array.iter().map(|d| d.dev.as_str()).collect();
        assert_eq!(array, ["/dev/vda", "/dev/vdb"]);
    }

    /// A spare isn't used before a disk fails, but one that was taken out may
    /// be the machine's disk since.
    #[test]
    fn a_spare_that_may_be_in_use_is_no_certain_one() {
        let old = ext::sample::image(0x4, 0x40, 0, "root");
        let mut new = old.clone();
        // (In the array's last second: it may be after it.)
        new[1024 + 48..][..4].copy_from_slice(&sample::UPDATED.to_le_bytes());
        let spare = |fs: &[u8], events| {
            let mut img = image(2, fs);
            img[440] = 7;
            sample::mark(&mut img, "1.0", 2, &[0, 1, 0xffff], events, sample::UPDATED);
            img
        };
        let half = |no| {
            let mut img = image(no, &old);
            sample::mark(&mut img, "1.0", no, &[0, 1, 0xffff], 40, sample::UPDATED);
            img
        };
        let fat = fat::sample::fat32(14080, 7, "EFI");
        let (xfs, btrfs) = (xfs_image(3, 100), btrfs::sample::image("root", 0));
        for (fs, events, fits) in [
            (&old, 40, true),
            // (md doesn't write to it for a change of clean to dirty.)
            (&old, 39, true),
            (&fat, 40, true),
            (&vec![7; 512], 40, true),
            (&new, 40, false),
            (&xfs, 40, false),
            (&btrfs, 40, false),
            (&old, 38, false),
        ] {
            let set = [half(0), half(1), spare(fs, events)];
            let said = why(&set);
            assert_eq!(said.is_none(), fits, "{said:?}");
            let disks = read(&set);
            let taken = certain(&disks.iter().collect::<Vec<_>>());
            let (used, gone) = (!fits && events == 40, events == 38);
            assert_eq!(
                taken.len(),
                if used {
                    0
                } else if gone {
                    2
                } else {
                    3
                }
            );
            if used {
                let says = "the array's spare /dev/vdc may be in use by itself (partition 1 (";
                assert!(said.unwrap().starts_with(says));
            }
        }
        assert_eq!(
            why(&[spare(&old, 40)]).unwrap(),
            "only a spare of the array is here"
        );
    }

    /// Which was written to last, by each file system that both have, or
    /// else by the clock.
    #[test]
    fn the_disk_written_to_last_is_named() {
        // (By the clock; and by its count.)
        let part = |number: u32, uuid: &str, (time, count): (u64, u64)| Part {
            number,
            start: 0,
            len: 0,
            holds: vec![("ext4".into(), Some(uuid.into()), None)],
            wrote: Some(Vec::new()),
            time: (time > 0).then_some(time),
            count: (count > 0).then_some(count),
            volumes: Vec::new(),
        };
        let marked = |md: &[(u64, bool)], all: &[&[Part]]| {
            let mut set = read(&vec![image(0, &[]); all.len()]);
            for ((d, parts), md) in set.iter_mut().zip(all).zip(md) {
                d.parts = parts.to_vec();
                (d.md.events, d.md.in_sync) = *md;
            }
            way(&set.iter().collect::<Vec<_>>(), true)
        };
        let disks = |all: &[&[Part]]| marked(&[(40, true); 3], all);
        let (old, new) = ((5, 0), (9, 0));
        let one = |at| [part(1, "A", at), part(2, "B", old)];
        let (it, them) = (
            "(no --disk for it, or disconnect it), as both are copies of one disk of this machine",
            "(no --disk for them, or disconnect them), as all are copies of one disk of this machine",
        );
        for (parts, says, does) in [
            (
                &[&one(old)[..], &one(new)][..],
                "/dev/vdb was written to last",
                format!("back up from /dev/vdb without /dev/vda {it}"),
            ),
            (
                &[&one(new), &one(old), &one(new)],
                "/dev/vda and /dev/vdc were written to last",
                format!("back up from /dev/vda or /dev/vdc without the others {them}"),
            ),
            (
                &[&one(old), &one(old), &one(new)],
                "/dev/vdc was written to last",
                format!("back up from /dev/vdc without /dev/vda and /dev/vdb {them}"),
            ),
            (
                &[&one(new), &[part(1, "A", old), part(2, "B", new)]],
                "partition 1 was written to last on /dev/vda, partition 2 on /dev/vdb",
                "back up the running system, as neither has all that was written last".into(),
            ),
            (
                &[&one(old), &one(old), &one(old)],
                "which was written to last can't be told",
                format!(
                    "back up from one of them without the others {them}: any will do if it runs on that array, else take the one it runs on (lsblk in the running system shows which)"
                ),
            ),
            // (The one that ran on may have fewer commits than the other had.)
            (
                &[&[part(1, "A", (0, 7))], &[part(1, "A", (0, 9))]],
                "/dev/vdb was written to last",
                format!(
                    "back up from /dev/vdb without /dev/vda {it}: make sure that it runs on that one (lsblk in the running system shows which)"
                ),
            ),
        ] {
            assert_eq!(disks(parts), (says.into(), does));
        }
        let either = "either will do if it runs on that array, else ";
        for (md, any) in [
            // The array went on without one of them.
            ([(31, true), (40, true)], ""),
            // It wasn't shut down cleanly.
            ([(40, false), (40, false)], either),
        ] {
            let (_, does) = marked(&md, &[&one(old), &one(old)]);
            let one_of = format!(
                "back up from one of them without the other {it}: {any}take the one it runs on (lsblk in the running system shows which)"
            );
            assert_eq!(does, one_of);
        }
        // One that is being rebuilt hasn't all of it yet, whatever its file
        // systems say.
        let md = [(40, false), (40, true), (31, true)];
        let (_, does) = marked(&md, &[&one(old), &one(old)]);
        let one_of = format!(
            "back up from /dev/vdb without /dev/vda {it}: make sure that it runs on that one (lsblk in the running system shows which)"
        );
        assert_eq!(does, one_of);
        let (_, does) = marked(&md, &[&one(new), &one(new), &one(old)]);
        let one_of = format!("back up from /dev/vdb without /dev/vda and /dev/vdc {them}");
        assert_eq!(does, one_of);
        let (says, does) = marked(&md, &[&one(new), &one(old)]);
        assert_eq!(says, "which was written to last can't be told");
        let one_of = format!(
            "back up from /dev/vdb without /dev/vda {it}: make sure that it runs on that one (lsblk in the running system shows which)"
        );
        assert_eq!(does, one_of);
        // Two systems of their own.
        let own = [part(1, "C", new)];
        let said = disks(&[&one(old), &own]).0;
        assert_eq!(said, "/dev/vdb was written to last");
        for other in [&[part(1, "C", (0, 7))][..], &one(old), &[]] {
            let said = disks(&[&one(old), other]).0;
            assert_eq!(said, "which was written to last can't be told");
        }
    }
}
