//! Whole disks that an md superblock marks as a RAID1's (QA 25,
//! docs/design/stick-stacks.md).  With metadata 1.0 and 0.90 the array's data
//! starts where the disk does, so where the array is partitioned the kernel
//! shows its partitions on each disk, until the array runs.  `load` makes no
//! partitions in an array, but one disk has all of them: so more than one is
//! refused (`sets`), and the words here say which to back up from.  One alone
//! is opened as the disk it looks like, with a note: a disk that an older
//! array left its superblock on shows its own partitions, and by itself no
//! disk tells which it is.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::logged::Log;
use crate::bytes::{ByteSource, OffsetSource, le32, u8_at};
use crate::json::Value;
use crate::parttable::{Table, read_table};
use crate::probe::md::{Member, member};
use crate::probe::{Content, btrfs, ext, probe_all, xfs};
use crate::report::rfc3339;
use std::collections::BTreeMap;

/// A whole disk with such a superblock.
#[derive(Debug, Clone)]
pub struct Disk {
    pub dev: String,
    pub md: Member,
    /// What its table and the copies of that are called, and whether it can
    /// be the array's.
    table: Option<String>,
    fits: bool,
    parts: Vec<Part>,
    /// Whether it holds nothing, not even a table.
    blank: bool,
}

/// A partition of it.
#[derive(Debug, Clone)]
struct Part {
    number: u32,
    /// Where it is on the disk, in bytes, and how long.
    start: u64,
    len: u64,
    /// What is on it (`id`) but swap space, and whether that is a RAID's.
    holds: Vec<String>,
    raid: bool,
    /// When that was last written to, in seconds since 1970, and how much was,
    /// by an XFS's or a btrfs's own count, which only grows (`written`).
    time: Option<u64>,
    count: Option<u64>,
}

/// What C and its copies are called: its UUID and, where a file system has
/// several devices, which of them this is.
fn id(c: &Content) -> Option<String> {
    let all = c.to_json();
    let own = [&["device", "uuid"][..], &["vdev_guid"], &["dev_idx"]];
    let own = own.iter().find_map(|key| all.at(key)).map(Value::compact);
    Some(format!("{} {}", c.uuid.as_ref()?, own.unwrap_or_default()))
}

/// `Part`'s time and count of the file system on PART: an ext says in its
/// superblock when it was last written to, an XFS by when the last inodes in
/// its log changed.
fn written(part: &dyn ByteSource) -> (Option<u64>, Option<u64>) {
    if ext::probe(part).is_some() {
        // s_wtime, and its high byte.
        let time = |sb: Vec<u8>| u64::from(le32(&sb, 48)) | u64::from(u8_at(&sb, 0x274)) << 32;
        return (part.read_exact_at(1024, 1024).map(time), None);
    }
    if let Some(log) = xfs::probe(part).and_then(|_| Log::read(part)) {
        return (log.when(), log.come());
    }
    let btrfs = btrfs::probe(part).map(|c| c.to_json());
    (None, btrfs.and_then(|c| c.get_u64("generation")))
}

/// Where on the LVM physical volume PV each logical volume starts that does
/// there, and how far it goes on: far enough to see what `written` reads.
fn volumes(pv: &Content) -> Option<Vec<(u64, u64)>> {
    let vg = pv.extra.as_ref()?;
    let extent = vg.get_u64("extent_size_bytes")?;
    let own = |v: &&Value| v.get_str("id") == pv.uuid.as_deref();
    let own = vg.get("physical_volumes")?.as_array()?.iter().find(own)?;
    let (name, first) = (own.get("name")?, own.get_u64("pe_start_bytes")?);
    let start = |lv: &Value| {
        let seg = lv.at(&["segments", "0"])?;
        let [on, at] = seg.get("stripes")?.as_array()?.as_slice() else {
            return None;
        };
        let at = at.as_u64().filter(|_| on == name)?.checked_mul(extent)?;
        let len = seg.get_u64("extent_count")?.checked_mul(extent)?;
        Some((at.checked_add(first)?, len))
    };
    let all = vg.get("logical_volumes")?.as_array()?;
    Some(all.iter().filter_map(start).collect())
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
            Part::read(n, start.saturating_mul(ss), sectors.saturating_mul(ss), src)
        })
        .collect()
}

impl Part {
    /// The partition NUMBER of the disk SRC, LEN bytes from START.
    fn read(number: u32, start: u64, len: u64, src: &dyn ByteSource) -> Self {
        let inner = src;
        let part: &dyn ByteSource = &OffsetSource { inner, start, len };
        let found = probe_all(part);
        let (mut time, count) = written(part);
        let pv = found.first().filter(|c| c.kind == "LVM2_member");
        for (start, len) in pv.and_then(volumes).unwrap_or_default() {
            let inner = part;
            time = time.max(written(&OffsetSource { inner, start, len }).0);
        }
        let kept = found.iter().filter(|c| c.kind != "swap");
        Self {
            number,
            start,
            len,
            holds: kept.filter_map(id).collect(),
            raid: found.iter().any(|c| c.kind == "linux_raid_member"),
            time,
            count,
        }
    }
}

impl Disk {
    /// The whole disk DEV, read through SRC, with sectors of SS bytes, if it
    /// has such a superblock.
    pub fn read(dev: &str, src: &dyn ByteSource, ss: u64) -> Option<Self> {
        let table = read_table(src, ss);
        let md = member(src, ss, table.as_ref())?;
        Some(Self {
            dev: dev.into(),
            table: table.as_ref().map(|t| match t {
                Table::Gpt { gpt, .. } => gpt.disk_guid.clone(),
                Table::Mbr(m) => m.disk_signature.to_string(),
            }),
            fits: (table.as_ref()).is_some_and(|t| md.can_have(t, src.size(), ss)),
            md,
            parts: parts(src, ss, table.as_ref()),
            blank: table.is_none() && probe_all(src).len() == 1,
        })
    }

    /// Whether the machine may run on this disk as a half of its array: that
    /// can have these partitions, and nothing on them says that they are
    /// another's.
    pub fn half(&self) -> bool {
        let raid = self.parts.iter().any(|p| p.raid);
        self.md.active() && self.fits && !self.parts.is_empty() && !raid
    }

    /// Whether D has a file system of this one's, at the same place.
    fn copy(&self, d: &Self) -> bool {
        let has = |p: &Part, h| {
            d.parts
                .iter()
                .any(|x| x.start == p.start && x.holds.contains(h))
        };
        (self.parts.iter()).any(|p| p.holds.iter().any(|h| has(p, h)))
    }

    /// Whether this and D are one disk of an array, as a disk and its copy
    /// are, and one disk by two paths.
    pub fn same(&self, d: &Self) -> bool {
        (self.md.number, self.md.events) == (d.md.number, d.md.events)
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
        let set = [self, &other];
        let last = last(&set);
        Words {
            why: format!(
                "{} is marked as a disk of a RAID1 ({}), but {dev} isn't, or its md superblock is damaged; {}",
                self.dev,
                self.md.array(),
                last.says()
            ),
            way: way(&set, &set, &last),
        }
    }
}

/// Gives those of DISKS that show no partitions, as they lost their table,
/// those that the others of their array have; DIRECT reads a disk.
pub fn lost_tables(disks: &mut [Disk], direct: impl Fn(&str) -> Option<Box<dyn ByteSource>>) {
    let all = disks.to_vec();
    for d in disks.iter_mut().filter(|d| d.parts.is_empty()) {
        if let Some(src) = direct(&d.dev) {
            let others = all.iter().filter(|x| x.md.uuid == d.md.uuid);
            d.parts = (others.flat_map(|x| &x.parts))
                .map(|p| Part::read(p.number, p.start, p.len, &*src))
                .collect();
        }
    }
}

/// Of DISKS, those that are one RAID1's and may not be opened together, by
/// array: a half, those that have a file system of its, however much else
/// differs, and those that are a spare or still being rebuilt, with its table
/// or none that can be read, which may show an older use.  Not two that an old
/// array left its superblock on, and that have nothing in common.
pub fn sets(disks: &[Disk]) -> Vec<Vec<&Disk>> {
    let mut sets: Vec<Vec<&Disk>> = Vec::new();
    for d in disks.iter().filter(|d| d.half()) {
        let filled = |x: &Disk| {
            (x.md.rebuilding || !x.md.active()) && (x.table.is_none() || x.table == d.table)
        };
        let with = |x: &&Disk| x.md.uuid == d.md.uuid && (d.copy(x) || filled(x));
        let set: Vec<&Disk> = (disks.iter())
            .filter(|x| x.dev == d.dev || with(x))
            .collect();
        let known = sets.iter().flatten().any(|x| x.dev == d.dev);
        if !known && set.iter().any(|x| !x.same(d)) {
            sets.push(set);
        }
    }
    sets
}

/// "A", "A and B", "A, B and C".
fn list(items: &[&str]) -> String {
    match items.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => items.concat(),
    }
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

/// Why disks that are marked as one RAID1's aren't opened together, and what
/// to do.
pub struct Words {
    pub why: String,
    pub way: String,
}

/// `Words` for SET, two or more disks marked as one RAID1's: one of `sets`, or
/// not the SAME, two that have a system each.
pub fn words(set: &[&Disk], same: bool) -> Words {
    let devs: Vec<&str> = set.iter().map(|d| d.dev.as_str()).collect();
    let array = set.first().map_or_else(String::new, |d| d.md.array());
    let marked = format!("{} are marked as disks of one RAID1 ({array})", list(&devs));
    if !same {
        let from = from("the one this machine runs on", "the other", 2);
        return Words {
            why: format!("{marked}; {}", last(set).says()),
            way: format!("{from}, as each has a system of its own"),
        };
    }
    let marked = format!("{marked} with partitions inside, a layout bko-holt load can't restore");
    let (whole, rest): (Vec<&Disk>, Vec<&Disk>) = set.iter().partition(|d| d.md.whole());
    if whole.is_empty() {
        return Words {
            why: format!("{marked}; none of them is sure to have everything yet"),
            way: "connect that array's other disk, and back up from that one alone".into(),
        };
    }
    let last = last(&whole);
    let one = match last {
        Last::Apart(_) => "",
        _ => ", but one disk has everything",
    };
    let says = if whole.len() == 1 {
        let rest: Vec<&str> = rest.iter().map(|d| d.dev.as_str()).collect();
        format!("{} may not have it yet", list(&rest))
    } else {
        last.says()
    };
    Words {
        why: format!("{marked}{one}; {says}"),
        way: way(set, &whole, &last),
    }
}

/// To back up from ONE of N disks, without OUT.
fn from(one: &str, out: &str, n: usize) -> String {
    let it = if n == 2 { "it" } else { "them" };
    format!("back up from {one} without {out} (no --disk for {it}, or disconnect {it})")
}

/// What to do about SET, of which the WHOLE ones have all of the array, and
/// LAST were written to last.
fn way(set: &[&Disk], whole: &[&Disk], last: &Last<'_>) -> String {
    let (both, neither, other) = match set.len() {
        2 => ("both", "neither", "the other"),
        _ => ("all", "none of them", "the others"),
    };
    let (disks, sure) = match last {
        Last::On(disks, sure) => (disks.clone(), *sure),
        Last::Unknown => (whole.iter().map(|d| d.dev.as_str()).collect(), false),
        Last::Apart(_) => {
            return format!(
                "back up the running system, as {neither} has all that was written last"
            );
        }
    };
    let (on, out): (Vec<&Disk>, Vec<&Disk>) =
        (set.iter()).partition(|d| disks.contains(&d.dev.as_str()));
    let out: Vec<&str> = out.iter().map(|d| d.dev.as_str()).collect();
    let from = match (disks.as_slice(), out.is_empty()) {
        ([one], _) => from(one, &list(&out), set.len()),
        (_, true) => from("one of them", other, set.len()),
        _ => from(&disks.join(" or "), other, set.len()),
    };
    // (A spare that holds nothing is no copy.)
    let (copies, it) = if set.iter().any(|d| d.blank) {
        (String::new(), "this machine")
    } else {
        let copies = format!(", as {both} are copies of one disk of this machine");
        (copies, "it")
    };
    let shows = "(lsblk in the running system shows which)";
    // Whether the array last ran on each of them.
    let ran =
        |x: &Disk, d: &Disk| x.md.events == d.md.events && x.md.ran_on.contains_key(&d.md.number);
    let check = if sure {
        String::new()
    } else if on.len() == 1 {
        format!(": make sure that {it} runs on that one {shows}")
    } else if on.iter().all(|d| on.iter().all(|x| ran(x, d))) {
        let any = if on.len() == 2 { "either" } else { "any" };
        format!(": {any} will do if {it} runs on that array, else take the one it runs on {shows}")
    } else {
        format!(": take the one {it} runs on {shows}")
    };
    format!("{from}{copies}{check}")
}

/// The note for D, which is opened as a disk of its own.
pub fn note(d: &Disk) -> String {
    let marked = format!(
        "{} is marked as a {} of a RAID1 ({}, last updated {})",
        d.dev,
        if d.md.active() { "disk" } else { "spare" },
        d.md.array(),
        rfc3339(d.md.updated)
    );
    if d.half() {
        let old = if d.md.whole() {
            "an old"
        } else {
            "an old or incomplete"
        };
        format!(
            "{marked}, but opened as a disk of its own; if this machine runs on that array, the backup is of one half of it, maybe {old} one, which bko-holt load restores as a plain disk"
        )
    } else {
        format!("{marked}, but the partitions it shows are taken as its own")
    }
}

#[cfg(test)]
mod tests {
    use super::super::logged::sample::{inode, record};
    use super::*;
    use crate::bytes::MemSource;
    use crate::parttable::build::mbr_entry;
    use crate::probe::{fat, luks, lvm, md::sample, misc};
    use std::cell::RefCell;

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
        let direct = |dev: &str| {
            let i = DEVS.iter().position(|d| *d == dev).unwrap();
            Some(Box::new(MemSource(images[i].clone())) as Box<dyn ByteSource>)
        };
        let mut disks: Vec<Disk> = (DEVS.iter().take(images.len()))
            .map(|dev| Disk::read(dev, &*direct(dev).unwrap(), 512).unwrap())
            .collect();
        lost_tables(&mut disks, direct);
        disks
    }

    fn put(img: &[u8], at: usize, bytes: &[u8]) -> Vec<u8> {
        let mut img = img.to_vec();
        img[at..at + bytes.len()].copy_from_slice(bytes);
        img
    }

    /// An XFS whose log, of BLOCKS blocks, was last written at block END of
    /// round ROUND.
    #[allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
    fn xfs_of(blocks: usize, round: u32, end: usize) -> Vec<u8> {
        let mut img = xfs::sample::image("data");
        img.resize((32 + blocks) * 512, 0);
        img[48..56].copy_from_slice(&4u64.to_be_bytes());
        img[96..100].copy_from_slice(&(blocks as u32 / 8).to_be_bytes());
        img[124] = 16;
        // Where the last mount or unmount was logged.
        img[244..248].copy_from_slice(&(end as u32 - 1).to_be_bytes());
        for i in 0..blocks {
            let b = &mut img[(32 + i) * 512..][..512];
            let round = if i < end { round } else { round - 1 };
            // A record's first block.
            let first = if i % 8 == 0 { 0xfeed_babe } else { round };
            b[..4].copy_from_slice(&u32::to_be_bytes(first));
            b[4..8].copy_from_slice(&round.to_be_bytes());
        }
        img
    }

    fn xfs_image(round: u32, end: usize) -> Vec<u8> {
        xfs_of(512, round, end)
    }

    /// One in which an inode comes last, that was changed AT.
    #[allow(clippy::arithmetic_side_effects)]
    fn logged(blocks: usize, end: usize, at: u32) -> Vec<u8> {
        let log = record(3, 32 << 10, &inode(7, [5, 4, at]));
        put(&xfs_of(blocks, 3, end), (32 + end - 2) * 512, &log)
    }

    /// An LVM physical volume with N logical ones of EXTENTS, one after the
    /// other, of 64 KiB each.
    #[allow(clippy::arithmetic_side_effects)]
    fn pv(n: u32, extents: u32) -> Vec<u8> {
        let vg = lvm::sample::METADATA.replace("extent_size = 8192", "extent_size = 128");
        let (vg, _) = vg.split_once("logical_volumes {").unwrap();
        let volume = |no: u32| {
            let at = no * extents;
            format!(
                "lv{no} {{\nsegment1 {{\nextent_count = {extents}\ntype = \"striped\"\nstripes = [ \"pv0\", {at} ]\n}}\n}}\n"
            )
        };
        let volumes: String = (0..n).map(volume).collect();
        let text = format!("{vg}logical_volumes {{\n{volumes}}}\n}}\n");
        lvm::sample::pv_with(512, 1 << 20, &text)
    }

    /// QA 25: which half the machine ran on last is what a file system says.
    #[test]
    fn a_file_system_says_which_half_was_written_to_last() {
        let ext4 = ext::sample::image(0x4, 0x40, 0, "root");
        let btrfs = btrfs::sample::image("root", 0);
        let luks = luks::sample::luks2("6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "");
        let esp = fat::sample::fat32(14080, 7, "EFI");
        let in_lvm = |fs: &[u8]| {
            let mut pv = pv(2, 20);
            pv.resize(6 << 20, 0);
            put(&pv, (1 << 20) + 20 * (64 << 10), fs)
        };
        let later = |fs: &[u8]| put(fs, 1024 + 48, &[9]);
        let (a, b) = (Some("/dev/vda"), Some("/dev/vdb"));
        for (what, one, other, last, sure) in [
            ("an ext4", ext4.clone(), later(&ext4), b, true),
            // That in this century, and another field than its time.
            (
                "the high byte",
                put(&ext4, 1024 + 0x274, &[1]),
                later(&ext4),
                a,
                true,
            ),
            (
                "another field",
                ext4.clone(),
                put(&ext4, 1024 + 52, &[9]),
                None,
                false,
            ),
            // A count says only which has more behind it.
            (
                "a btrfs",
                btrfs.clone(),
                put(&btrfs, 0x10048, &[10]),
                b,
                false,
            ),
            ("an XFS", xfs_image(3, 100), xfs_image(3, 101), b, false),
            ("a new round", xfs_image(4, 1), xfs_image(3, 511), a, false),
            ("a full log", xfs_image(3, 512), xfs_image(3, 511), a, false),
            // Both were in use since, the one before the other, and more; and
            // one whose log has no inode.
            (
                "its inodes",
                logged(512, 200, 600),
                logged(512, 100, 700),
                b,
                true,
            ),
            (
                "one's inodes",
                logged(512, 200, 600),
                xfs_image(3, 100),
                a,
                false,
            ),
            // What can't be seen into, and what says nothing.
            ("LUKS", luks.clone(), put(&luks, 23, &[9]), None, false),
            ("a FAT", esp.clone(), put(&esp, 32 * 512, &[8]), None, false),
            (
                "an ext4 in LVM",
                in_lvm(&ext4),
                in_lvm(&later(&ext4)),
                b,
                true,
            ),
            (
                "an XFS in LVM",
                in_lvm(&logged(512, 200, 600)),
                in_lvm(&logged(512, 100, 700)),
                b,
                true,
            ),
        ] {
            let disks = read(&[image(0, &one), image(1, &other)]);
            let sets = sets(&disks);
            let Words { why, way } = words(&sets[0], true);
            let says = last.map_or_else(
                || "which was written to last can't be told".into(),
                |dev| format!("{dev} was written to last"),
            );
            assert!(why.ends_with(&says), "{what}: {why}");
            let from = last.unwrap_or("one of them");
            let from = format!("back up from {from} without ");
            assert!(way.starts_with(&from), "{what}: {way}");
            assert_eq!(way.ends_with("machine"), sure, "{what}: {way}");
        }
    }

    /// However many volumes there are, a hard disk takes seconds to say that.
    #[test]
    #[allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
    fn many_volumes_are_looked_at_in_seconds() {
        const VOLUME: u64 = 8 << 30;
        /// A physical volume with logical ones that hold the same each, and
        /// what was read of it.
        struct Big {
            pv: Vec<u8>,
            fs: Vec<u8>,
            reads: RefCell<Vec<(u64, usize)>>,
        }
        impl ByteSource for Big {
            fn size(&self) -> u64 {
                1 << 40
            }
            fn read_at(&self, at: u64, len: usize) -> Vec<u8> {
                self.reads.borrow_mut().push((at, len));
                let (b, at) = match at.checked_sub(1 << 20) {
                    Some(at) => (&self.fs, at % VOLUME),
                    None => (&self.pv, at),
                };
                let mut got: Vec<u8> = b.iter().skip(at as usize).take(len).copied().collect();
                got.resize(len, 0);
                got
            }
        }
        // (The least that mkfs.xfs makes now is a log of 64 MiB.)
        let ext4 = ext::sample::image(0x4, 0x40, 0, "root");
        for fs in [ext4, logged(1 << 17, 60_000, 600)] {
            let mut pv = pv(100, 1 << 17);
            pv.truncate(1 << 20);
            let reads = RefCell::default();
            let big = Big { pv, fs, reads };
            assert!(Part::read(1, 0, big.size(), &big).time.is_some());
            // In microseconds: 15 ms to get to another place than the last, and
            // 7 for a MiB.
            let (mut next, mut time) = (0, 0);
            for (at, len) in big.reads.take() {
                time += if at.abs_diff(next) < 1 << 20 {
                    0
                } else {
                    15_000
                } + len / 150;
                next = at + len as u64;
            }
            assert!(time < 10_000_000, "{time}");
        }
    }

    /// Which disks are one array's, and aren't opened together.
    #[test]
    fn the_disks_that_are_refused_are_one_arrays() {
        let ext4 = ext::sample::image(0x4, 0x40, 0, "root");
        let btrfs = btrfs::sample::image("root", 0);
        let mut pv = pv(1, 20);
        pv.truncate(1 << 20);
        // Those of another, and the second device of the one.
        let own = put(&ext4, 1024 + 104, &[9]);
        let (btrfs2, pv2) = (put(&btrfs, 0x1010b, &[9]), put(&pv, 512 + 32, b"X"));
        let mark = |mut img: Vec<u8>, no: u32, roles: &[u16], events: u64| {
            sample::mark(&mut img, "1.0", no, roles, events, sample::UPDATED);
            img
        };
        let edit = |mut img: Vec<u8>, change: &dyn Fn(&mut [u8])| {
            sample::edit(&mut img, "1.0", change);
            img
        };
        let half = |no: u32| image(no, &ext4);
        // One with a partition before that, which holds BOOT.
        let two = |no: u32, boot: &[u8], fs: &[u8]| {
            let mut img = put(&image(no, boot), 9216 * 512, fs);
            mbr_entry(&mut img[..512], 0, 0, 0x83, 2048, 7168);
            mbr_entry(&mut img[..512], 1, 0, 0x83, 9216, 6912);
            img
        };
        let blank = |no: u32| {
            mark(
                sample::disk("1.0", 16384, 1, 16128),
                no,
                &[0, 1, 0xffff],
                40,
            )
        };
        let rebuilt = |sb: &mut [u8]| sb[8] |= 2;
        // As a disk that fails, or the power, leaves it while it is written to.
        let dirty = |sb: &mut [u8]| sb[208..216].fill(0);
        let inner = sample::disk("1.2", 14080, 1, 8000);
        let swap = misc::sample::swap(64, "");
        // Whose last partition ends, or starts, where the array has ended.
        let past = |no: u32, slot: usize, at: u32| {
            let mut img = half(no);
            mbr_entry(&mut img[..512], slot, 0, 0x83, at, 14336);
            img
        };
        for (what, images, are) in [
            ("alike", vec![half(0), half(1)], "vda vdb"),
            ("one of them", vec![half(1)], ""),
            (
                "one that was left behind",
                vec![mark(half(0), 0, &[0, 0xfffe], 47), half(1)],
                "vda vdb",
            ),
            // (As metadata 0.90 has it: a spare.)
            (
                "one that is being rebuilt",
                vec![
                    mark(half(0), 0, &[0, 0xffff], 40),
                    mark(half(1), 1, &[0, 0xffff], 40),
                ],
                "vda vdb",
            ),
            (
                "that and nothing on it yet",
                vec![half(0), edit(blank(1), &rebuilt)],
                "vda vdb",
            ),
            (
                "that and still an old system",
                vec![edit(two(0, &ext4, &own), &rebuilt), two(1, &ext4, &btrfs)],
                "vda vdb",
            ),
            ("a spare", vec![half(0), half(1), blank(2)], "vda vdb vdc"),
            (
                "a spare and one of them",
                vec![half(1), blank(2)],
                "vda vdb",
            ),
            (
                "one that is being rebuilt, with an ext4 on all of it",
                vec![half(0), edit(put(&blank(1), 0, &ext4), &rebuilt)],
                "vda vdb",
            ),
            // (That one is assembled.)
            ("one that was wiped", vec![half(0), blank(1)], ""),
            (
                "one that lost its table",
                vec![put(&half(0), 0, &[0; 512]), half(1)],
                "vda vdb",
            ),
            ("a disk and its copy", vec![half(0), half(0)], ""),
            (
                "those and the other",
                vec![half(0), half(0), half(1)],
                "vda vdb vdc",
            ),
            (
                "another array's",
                vec![half(0), edit(half(1), &|sb| sb[16] = 1)],
                "",
            ),
            ("two systems", vec![half(0), image(1, &own)], ""),
            (
                "one that failed, and has its own since",
                vec![
                    mark(half(0), 0, &[0, 0xfffe], 47),
                    edit(mark(image(1, &own), 1, &[0, 1], 31), &dirty),
                ],
                "",
            ),
            (
                "two after a power cut, with uses of their own since",
                vec![edit(image(0, &own), &dirty), edit(half(1), &dirty)],
                "",
            ),
            (
                "that have the array's swap space",
                vec![two(0, &swap, &ext4), two(1, &swap, &own)],
                "",
            ),
            (
                "a spare with its own",
                vec![
                    half(0),
                    half(1),
                    put(&mark(image(2, &own), 2, &[0, 1, 0xffff], 40), 440, &[7]),
                ],
                "vda vdb",
            ),
            (
                "one partition that was made anew",
                vec![two(0, &ext4, &btrfs), two(1, &ext4, &own)],
                "vda vdb",
            ),
            (
                "one that is on one of them",
                vec![two(0, &ext4, &btrfs), half(1)],
                "vda vdb",
            ),
            // (The kernel cuts that short on the array.)
            (
                "a partition past the array's end",
                vec![past(0, 0, 2048), past(1, 0, 2048)],
                "vda vdb",
            ),
            (
                "tables of their own",
                vec![past(0, 1, 16200), past(1, 1, 16200)],
                "",
            ),
            (
                "RAID on partitions",
                vec![image(0, &inner), image(1, &inner)],
                "",
            ),
            (
                "a btrfs on both",
                vec![image(0, &btrfs), image(1, &btrfs2)],
                "",
            ),
            (
                "that and a copy of /boot",
                vec![two(0, &ext4, &btrfs), two(1, &ext4, &btrfs2)],
                "vda vdb",
            ),
            (
                "so a volume group",
                vec![two(0, &ext4, &pv), two(1, &ext4, &pv2)],
                "vda vdb",
            ),
            (
                "two alike with these",
                vec![two(0, &pv2, &pv), two(1, &pv2, &pv)],
                "vda vdb",
            ),
        ] {
            let disks = read(&images);
            let devs = |set: Vec<&Disk>| {
                let devs: Vec<&str> = set.iter().map(|d| &d.dev[5..]).collect();
                devs.join(" ")
            };
            let sets: Vec<String> = sets(&disks).into_iter().map(devs).collect();
            assert_eq!(sets.join("; "), are, "{what}");
        }
    }

    /// Which to back up from: by each file system that both have, or else by
    /// the clock.
    #[test]
    fn the_disk_written_to_last_is_named() {
        // (By the clock; and by its count.)
        let part = |number: u32, uuid: &str, (time, count): (u64, u64)| Part {
            number,
            start: u64::from(number),
            len: 1,
            holds: vec![uuid.into()],
            raid: false,
            time: (time > 0).then_some(time),
            count: (count > 0).then_some(count),
        };
        // `words` for disks with these parts, whose superblocks CHANGE.
        let changed = |change: &dyn Fn(&mut Disk), all: &[&[Part]], same: bool| {
            let mut images: Vec<_> = (0..3).map(|no| image(no, &[])).collect();
            for (no, img) in (0..).zip(&mut images) {
                sample::mark(img, "1.0", no, &[0, 1, 2], 40, sample::UPDATED);
            }
            let mut set = read(&images[..all.len()]);
            for (d, parts) in set.iter_mut().zip(all) {
                d.parts = parts.to_vec();
                change(d);
            }
            let Words { why, way } = words(&set.iter().collect::<Vec<_>>(), same);
            let (marked, says) = why.rsplit_once("; ").unwrap();
            (marked.to_string(), says.to_string(), way)
        };
        let (old, new) = ((5, 0), (9, 0));
        let one = |at| [part(1, "A", at), part(2, "B", old)];
        let (it, them) = (
            "(no --disk for it, or disconnect it), as both are copies of one disk of this machine",
            "(no --disk for them, or disconnect them), as all are copies of one disk of this machine",
        );
        let shows = "(lsblk in the running system shows which)";
        let that = format!("make sure that it runs on that one {shows}");
        let runs =
            format!("will do if it runs on that array, else take the one it runs on {shows}");
        let unknown = "which was written to last can't be told";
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
                &[&one(old), &one(old)],
                unknown,
                format!("back up from one of them without the other {it}: either {runs}"),
            ),
            (
                &[&one(old), &one(old), &one(old)],
                unknown,
                format!("back up from one of them without the others {them}: any {runs}"),
            ),
            // (The one that ran on may have fewer commits than the other had.)
            (
                &[&[part(1, "A", (0, 7))], &[part(1, "A", (0, 9))]],
                "/dev/vdb was written to last",
                format!("back up from /dev/vdb without /dev/vda {it}: {that}"),
            ),
        ] {
            let (marked, said, way) = changed(&|_| (), parts, true);
            let devs = if parts.len() == 2 {
                " and "
            } else {
                ", /dev/vdb and "
            };
            let last = DEVS[parts.len() - 1];
            let array = "md array host:0, metadata 1.0, UUID 30313233:34353637:38393a3b:3c3d3e3f";
            let one = if way.contains("neither") {
                ""
            } else {
                ", but one disk has everything"
            };
            assert_eq!(
                marked,
                format!(
                    "/dev/vda{devs}{last} are marked as disks of one RAID1 ({array}) with partitions inside, a layout bko-holt load can't restore{one}"
                )
            );
            assert_eq!((said.as_str(), way), (says, does));
        }
        // What the superblocks say of the disks: of the first one, or all.
        let first = |change: fn(&mut Member)| {
            move |d: &mut Disk| {
                if d.md.number == 0 {
                    change(&mut d.md);
                }
            }
        };
        // The array went on without one of them.
        let left = first(|md| md.events = 31);
        let (_, says, way) = changed(&left, &[&one(old), &one(old)], true);
        assert_eq!(says, unknown);
        assert_eq!(
            way,
            format!(
                "back up from one of them without the other {it}: take the one it runs on {shows}"
            )
        );
        // One that is being rebuilt hasn't all of it yet, whatever its file
        // systems say; nor have those a sync still copies the first one to.
        let rebuilt = first(|md| md.rebuilding = true);
        let sync = |d: &mut Disk| d.md.in_sync = false;
        for (change, parts, says, does) in [
            (
                &rebuilt as &dyn Fn(&mut Disk),
                &[&one(new)[..], &one(old)][..],
                "/dev/vda may not have it yet",
                format!("back up from /dev/vdb without /dev/vda {it}: {that}"),
            ),
            (
                &rebuilt,
                &[&one(new), &one(new), &one(old)],
                "/dev/vdb was written to last",
                format!("back up from /dev/vdb without /dev/vda and /dev/vdc {them}"),
            ),
            (
                &sync,
                &[&one(old), &one(old)],
                "/dev/vdb may not have it yet",
                format!("back up from /dev/vda without /dev/vdb {it}: {that}"),
            ),
            (
                &|d: &mut Disk| d.md.rebuilding = true,
                &[&one(old), &one(new)],
                "none of them is sure to have everything yet",
                "connect that array's other disk, and back up from that one alone".into(),
            ),
        ] {
            let (_, said, way) = changed(change, parts, true);
            assert_eq!((said.as_str(), way), (says, does));
        }
        // A spare that holds nothing is no copy.
        let spare = |d: &mut Disk| {
            d.md.ran_on.remove(&2);
            d.blank = d.parts.is_empty();
        };
        let way = |parts: &[&[Part]]| changed(&spare, parts, true).2;
        let out = "(no --disk for them, or disconnect them)";
        assert_eq!(
            way(&[&one(old), &one(new), &[]]),
            format!("back up from /dev/vdb without /dev/vda and /dev/vdc {out}")
        );
        assert_eq!(
            way(&[&one(old), &one(old), &[]]),
            format!(
                "back up from /dev/vda or /dev/vdb without the others {out}: either will do if this machine runs on that array, else take the one it runs on {shows}"
            )
        );
        // Two systems of their own.
        let own = [part(1, "C", new)];
        for (other, says) in [
            (&own[..], "/dev/vdb was written to last"),
            (&[part(1, "C", (0, 7))], unknown),
            (&one(old), unknown),
            (&[], unknown),
        ] {
            let (_, said, way) = changed(&|_| (), &[&one(old), other], false);
            assert_eq!(said, says);
            assert_eq!(
                way,
                "back up from the one this machine runs on without the other (no --disk for it, or disconnect it), as each has a system of its own"
            );
        }
    }
}
