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

use crate::bytes::{ByteSource, OffsetSource, be32, be64, le32, le64, u8_at};
use crate::parttable::{Table, read_table};
use crate::probe::md::{Member, member};
use crate::probe::{Content, probe_all};
use crate::report::rfc3339;
use std::collections::{BTreeMap, BTreeSet};

/// What to do about two disks that may be an array's, but aren't alike.
pub const ADVICE: &str = "if this machine runs on that array, start it, see that all its disks are in it (cat /proc/mdstat), shut it down and try again, or back up the running system; if it doesn't, give --disk only for the disk it runs on, or disconnect the others";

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
}

/// A partition of it.
#[derive(Debug, Clone)]
struct Part {
    number: u32,
    /// What it holds: each signature's type, UUID and label.
    holds: Vec<(String, Option<String>, Option<String>)>,
    /// What changes with each mount and unmount of that (`written`).
    wrote: Option<Vec<u8>>,
    at: Option<At>,
}

/// When a file system was last written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum At {
    /// By the clock, in seconds since 1970.
    Time(u64),
    /// By its own count, which only grows.
    Count(u64),
}

/// What C, a file system or a container on PART, writes there each time it
/// is mounted and unmounted or its layout changes, and when that was.  What
/// is in a container isn't looked at.  None where that can't be read, or
/// isn't known.  Nothing for what this program doesn't open.
fn written(part: &dyn ByteSource, c: &Content) -> Option<(Vec<u8>, Option<At>)> {
    match c.kind.as_str() {
        "ext2" | "ext3" | "ext4" => {
            let sb = part.read_exact_at(1024, 1024)?;
            // s_wtime, and its high byte.
            let at = u64::from(le32(&sb, 48)) | u64::from(u8_at(&sb, 0x274)) << 32;
            Some((sb, Some(At::Time(at))))
        }
        "btrfs" => {
            let sb = part.read_exact_at(0x10000, 4096)?;
            let generation = le64(&sb, 0x48);
            Some((sb, Some(At::Count(generation))))
        }
        "xfs" => xfs(part).map(|(b, n)| (b, Some(At::Count(n)))),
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
    let mut wrote = part.read_exact_at(0, 512)?;
    let block = u64::from(be32(&wrote, 4));
    let start = be64(&wrote, 48);
    let ag_bits = u32::from(u8_at(&wrote, 124));
    let ag = start.checked_shr(ag_bits)?;
    let in_ag = start.checked_sub(ag.checked_shl(ag_bits)?)?;
    let log = (ag.checked_mul(u64::from(be32(&wrote, 84)))?)
        .checked_add(in_ag)?
        .checked_mul(block)?;
    let len = u64::from(be32(&wrote, 96)).checked_mul(block)?;
    // The log is a ring of 512-byte blocks.  Each starts with the number of
    // the round it was written in, a record's first one with a magic number
    // before that: the newest ends where the number drops.
    let n = len.checked_div(512).filter(|&n| n > 1 && start > 0)?;
    let at = |i: u64| i.checked_mul(512)?.checked_add(log);
    let round = |i: u64| {
        let b = part.read_exact_at(at(i)?, 8)?;
        let first = be32(&b, 0);
        Some(if first == 0xfeed_babe {
            be32(&b, 4)
        } else {
            first
        })
    };
    let newest = round(0)?;
    let (mut from, mut end) = (0u64, n.checked_sub(1)?);
    if round(end)? == newest {
        end = n;
    } else {
        while from.checked_add(1)? < end {
            let mid = from.midpoint(end);
            if round(mid)? == newest {
                from = mid;
            } else {
                end = mid;
            }
        }
    }
    let back = end.min(128);
    let bytes = usize::try_from(back.checked_mul(512)?).ok()?;
    wrote.extend(part.read_exact_at(at(end.checked_sub(back)?)?, bytes)?);
    let come = u64::from(newest).checked_mul(n)?.checked_add(end)?;
    Some((wrote, come))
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
            let inner = src;
            Part::read(n, &OffsetSource { inner, start, len })
        })
        .collect()
}

impl Part {
    fn read(number: u32, src: &dyn ByteSource) -> Self {
        let found = probe_all(src);
        let mut wrote = Some(Vec::new());
        let mut at = None;
        for c in &found {
            match (written(src, c), &mut wrote) {
                (Some((b, when)), Some(all)) => {
                    all.extend(b);
                    at = at.or(when);
                }
                _ => wrote = None,
            }
        }
        Self {
            number,
            holds: (found.into_iter())
                .map(|c| (c.kind, c.uuid, c.label))
                .collect(),
            wrote,
            at,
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
    pub fn words_without(&self, dev: &str, src: &dyn ByteSource, ss: u64) -> String {
        let other = Self {
            dev: dev.into(),
            parts: parts(src, ss, read_table(src, ss).as_ref()),
            ..self.clone()
        };
        format!(
            "{} is marked as a disk of a {} ({}), but {dev} isn't, or its md superblock is damaged; {}",
            self.dev,
            self.md.raid(),
            self.md.array(),
            last(&[self, &other])
        )
    }

    /// Whether this and D are one disk of an array, as a disk and its copy
    /// are, and one disk by two paths.
    pub fn same(&self, d: &Self) -> bool {
        (self.md.number, self.md.events) == (d.md.number, d.md.events)
    }

    /// What a spare holds that may be in use without its array: all but an
    /// ext file system written before the array was, a FAT and swap.
    fn in_use(&self) -> Option<&Part> {
        let old = |p: &Part| matches!(p.at, Some(At::Time(t)) if t < self.md.updated);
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
        if all.iter().any(|x| x.holds != p.holds || x.wrote != p.wrote) {
            let time = |d: &Disk| match d.parts.get(i)?.at? {
                At::Time(t) => Some(rfc3339(t)),
                At::Count(_) => None,
            };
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

/// Which of SET, disks of one array, was written to last, as far as the file
/// systems on them tell.
fn last(set: &[&Disk]) -> String {
    // Those of DISKS with the latest time, unless all have that.
    let latest = |disks: &[(&str, At)]| {
        let max = disks.iter().map(|d| d.1).max();
        let of: Vec<&str> = (disks.iter())
            .filter(|d| Some(d.1) == max)
            .map(|d| d.0)
            .collect();
        (of.len() < disks.len()).then(|| list(&of))
    };
    // One file system on several of them, by partition.
    let mut parts: BTreeMap<u32, Vec<(&str, &Part)>> = BTreeMap::new();
    for d in set {
        for p in d.parts.iter().filter(|p| p.at.is_some()) {
            let all = parts.entry(p.number).or_default();
            if all.first().is_none_or(|(_, x)| x.holds == p.holds) {
                all.push((&d.dev, p));
            }
        }
    }
    let newer: Vec<(u32, String)> = (parts.iter())
        .filter_map(|(n, all)| {
            let all: Vec<(&str, At)> = (all.iter())
                .filter_map(|(d, p)| Some((*d, p.at?)))
                .collect();
            Some((*n, latest(&all)?))
        })
        .collect();
    let words = |of: &str| {
        let were = if of.contains(" and ") { "were" } else { "was" };
        format!("{of} {were} written to last")
    };
    if let Some((_, of)) = newer.first() {
        if newer.iter().all(|(_, x)| x == of) {
            return words(of);
        }
        let all: Vec<String> = (newer.iter())
            .map(|(n, of)| format!("partition {n} on {of}"))
            .collect();
        let all = all.join(", ");
        return all.replacen(" on ", " was written to last on ", 1);
    }
    // Else by the clock, where each has a file system that says.
    let clock = |d: &Disk| {
        let times = d.parts.iter().filter_map(|p| p.at);
        times.filter(|at| matches!(at, At::Time(_))).max()
    };
    let times: Vec<(&str, At)> = (set.iter())
        .filter_map(|d| Some((d.dev.as_str(), clock(d)?)))
        .collect();
    (latest(&times).filter(|_| times.len() == set.len())).map_or_else(
        || "which was written to last can't be told".into(),
        |of| words(&of),
    )
}

/// That SET, two or more disks, are marked as one array's, why it isn't
/// opened from them, and which was written to last.  None where it is.
pub fn words(set: &[&Disk]) -> Option<String> {
    let why = misfit(set)?;
    let md = &set.first()?.md;
    let devs: Vec<&str> = set.iter().map(|d| d.dev.as_str()).collect();
    Some(format!(
        "{} are marked as disks of one {} ({}), but {why}; {}",
        list(&devs),
        md.raid(),
        md.array(),
        last(set)
    ))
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
            "{marked}, but opened as a disk of its own, as {why}; if this machine runs on that array, the backup is of one half of it, maybe an old one"
        )
    } else {
        format!("{marked}, but the partitions it shows are taken as its own")
    }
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
    use super::*;
    use crate::bytes::MemSource;
    use crate::parttable::build::mbr_entry;
    use crate::probe::{btrfs, ext, fat, luks, lvm, md::sample};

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
        let all = DEVS.iter().zip(images);
        all.map(|(dev, img)| Disk::read(dev, &MemSource(img.clone()), 512, true).unwrap())
            .collect()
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

    /// QA 25: a half that was mounted by itself since is known by what its
    /// file system writes then; what is in a container is left alone.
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
        let pv = lvm::sample::pv(512, 1 << 20);
        let fat = fat::sample::fat32(14080, 7, "EFI");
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
            // Not beside its superblock.
            ("btrfs", btrfs.clone(), set(&btrfs, 0x11000, &[1]), None),
            ("xfs", xfs_image(3, 100), xfs_image(3, 101), Some(b)),
            ("xfs", xfs_image(4, 1), xfs_image(3, 511), Some(a)),
            ("xfs", xfs_image(3, 512), xfs_image(3, 511), Some(a)),
            // As far, with something else; and past the end, from before.
            (
                "xfs",
                xfs_image(3, 100),
                set(&xfs_image(3, 100), (32 + 99) * 512 + 9, &[1]),
                Some(unknown),
            ),
            (
                "xfs",
                xfs_image(3, 100),
                set(&xfs_image(3, 100), (32 + 100) * 512 + 9, &[1]),
                None,
            ),
            // The header's sequence number; its data.
            (
                "crypto_LUKS",
                luks.clone(),
                set(&luks, 23, &[9]),
                Some(unknown),
            ),
            ("crypto_LUKS", luks.clone(), set(&luks, 0x80000, &[9]), None),
            ("LVM2_member", pv.clone(), set(&pv, 0x200_000, &[9]), None),
            // Another disk's ESP, one with one more file, and one whose
            // boot loader wrote into a file.
            ("vfat", fat.clone(), set(&fat, 67, &[8]), Some(unknown)),
            (
                "vfat",
                fat.clone(),
                set(&fat, 32 * 512 + 12, &[8]),
                Some(unknown),
            ),
            (
                "vfat",
                fat.clone(),
                set(&fat, (32 + 2 * 111 + 7) * 512, &[8]),
                None,
            ),
        ] {
            let set = [image(0, &one), image(1, &other)];
            let said = why(&set);
            let disks = read(&set);
            let disks: Vec<&Disk> = disks.iter().collect();
            assert_eq!(certain(&disks).len(), if last_is.is_none() { 2 } else { 0 });
            assert_eq!(
                words(&disks).is_some(),
                last_is.is_some(),
                "{kind}: {said:?}"
            );
            let Some(last_is) = last_is else { continue };
            let said = said.unwrap();
            let part = format!("partition 1 ({kind}) isn't the same on them");
            assert!(said.starts_with(&part), "{said}");
            assert_eq!(last(&disks), last_is, "{kind}");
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
        let part = |number: u32, uuid: &str, at: At| Part {
            number,
            holds: vec![("ext4".into(), Some(uuid.into()), None)],
            wrote: Some(Vec::new()),
            at: Some(at),
        };
        let disks = |all: &[&[Part]]| {
            let mut set = read(&vec![image(0, &[]); all.len()]);
            for (d, parts) in set.iter_mut().zip(all) {
                d.parts = parts.to_vec();
            }
            last(&set.iter().collect::<Vec<_>>())
        };
        let (old, new) = (At::Time(5), At::Time(9));
        let one = |at| [part(1, "A", at), part(2, "B", old)];
        assert_eq!(
            disks(&[&one(old), &one(new)]),
            "/dev/vdb was written to last"
        );
        assert_eq!(
            disks(&[&one(new), &one(old), &one(new)]),
            "/dev/vda and /dev/vdc were written to last"
        );
        assert_eq!(
            disks(&[&one(new), &[part(1, "A", old), part(2, "B", new)]]),
            "partition 1 was written to last on /dev/vda, partition 2 on /dev/vdb"
        );
        // Two systems of their own.
        let own = [part(1, "C", new)];
        assert_eq!(disks(&[&one(old), &own]), "/dev/vdb was written to last");
        for other in [&[part(1, "C", At::Count(7))][..], &one(old), &[]] {
            let said = disks(&[&one(old), other]);
            assert_eq!(said, "which was written to last can't be told");
        }
    }
}
