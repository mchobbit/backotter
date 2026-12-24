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
use std::cmp::Ordering;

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
}

/// A partition of it.
#[derive(Debug, Clone)]
struct Part {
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
        .map(|(_, start, n)| Part::read(start.saturating_mul(ss), n.saturating_mul(ss), src))
        .collect()
}

impl Part {
    /// The one of LEN bytes from START of the disk SRC.
    fn read(start: u64, len: u64, src: &dyn ByteSource) -> Self {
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
        })
    }

    /// Whether the machine may run on this disk as a half of its array: that
    /// can have these partitions, and nothing on them says that they are
    /// another's.
    pub fn half(&self) -> bool {
        let raid = self.parts.iter().any(|p| p.raid);
        self.md.active() && self.fits && !self.parts.is_empty() && !raid
    }

    /// What this disk and D both have: each file system that is the same one
    /// at the same place, as it is on the one and the other.
    fn both<'a>(&'a self, d: &'a Self) -> impl Iterator<Item = (&'a Part, &'a Part)> {
        (self.parts.iter())
            .flat_map(|p| d.parts.iter().map(move |x| (p, x)))
            .filter(|(p, x)| p.start == x.start && p.holds.iter().any(|h| x.holds.contains(h)))
    }

    /// Whether this disk has all that D has, as far as both tell.  The array
    /// went on with this one only, or ran on both to the end, and the times and
    /// counts of the file systems all say so too; or D isn't sure to have all
    /// of it, and what they have in common tells that it isn't the newer.
    fn will_do(&self, d: &Self) -> bool {
        let (md, other) = (&self.md, &d.md);
        let by =
            |of: fn(&Part) -> Option<u64>| move |(p, x): (&Part, &Part)| Some(of(p)?.cmp(&of(x)?));
        let mut says: Vec<Ordering> = self.both(d).filter_map(by(|p| p.time)).collect();
        says.extend(self.both(d).filter_map(by(|p| p.count)));
        let newer = says.contains(&Ordering::Greater);
        let alike = !newer
            && (md.events, &md.ran_on) == (other.events, &other.ran_on)
            && md.synced.min(other.synced) == u64::MAX;
        let lacks = other.lacks().is_some();
        let so = if says.is_empty() {
            lacks && self.both(d).next().is_none()
        } else {
            lacks || alike || (newer && md.outlived(other))
        };
        so && md.events >= other.events
            && other.ran_on.contains_key(&md.number)
            && !says.contains(&Ordering::Less)
    }

    /// Whether this and D are one disk of an array, as a disk and its copy
    /// are, and one disk by two paths.
    pub fn same(&self, d: &Self) -> bool {
        (self.md.number, self.md.events) == (d.md.number, d.md.events)
    }

    /// `Words` for this disk and DEV, which holds what this one does, but which
    /// no superblock that is whole marks.
    pub fn words_without(&self, dev: &str) -> Words {
        let marked = format!(
            "{} is marked as a disk of a RAID1 ({}), but {dev} isn't, or its md superblock is damaged",
            self.dev,
            self.md.array(),
        );
        untold(&marked, 2)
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
                .map(|p| Part::read(p.start, p.len, &*src))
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
        let copy = |x: &Disk| d.both(x).next().is_some();
        let with = |x: &&Disk| x.md.uuid == d.md.uuid && (copy(x) || filled(x));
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

/// Why disks that are marked as one RAID1's aren't opened together, and what
/// to do.
pub struct Words {
    pub why: String,
    pub way: String,
}

const SHOWS: &str = "(lsblk in the running system shows which)";

/// "A", "A and B", "A, B and C".
fn list(set: &[&Disk]) -> String {
    let devs: Vec<&str> = set.iter().map(|d| d.dev.as_str()).collect();
    match devs.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => devs.concat(),
    }
}

/// That SET are one array's.
fn marked(set: &[&Disk]) -> String {
    let array = set.first().map_or_else(String::new, |d| d.md.array());
    format!("{} are marked as disks of one RAID1 ({array})", list(set))
}

/// To back up from ONE of N disks and not from OUT, or else from the others.
/// CHECK: what to look at first.
fn way(one: &str, out: Option<String>, n: usize, check: &str) -> String {
    let (others, them) = match n {
        2 => ("the other", "it"),
        _ => ("the others", "them"),
    };
    let out = out.unwrap_or_else(|| others.into());
    format!(
        "back up from {one} without {out} (no --disk for {them}, or disconnect {them}){check}, or back up the running system"
    )
}

/// `Words` for N disks that are MARKED so, where it can't be told which has
/// everything.
fn untold(marked: &str, n: usize) -> Words {
    let one = format!("the one this machine runs on now {SHOWS}");
    Words {
        why: format!("{marked}; which was written to last can't be told"),
        way: way(&one, None, n, ""),
    }
}

/// `Words` for A and B, disks of one array with a system each.
pub fn own_words(a: &Disk, b: &Disk) -> Words {
    untold(&marked(&[a, b]), 2)
}

/// `Words` for SET, one of `sets`.  A disk is named only where all that tells
/// agrees that it has everything: an old one named as the newest is worse than
/// none.
pub fn words(set: &[&Disk]) -> Words {
    let over_all = |x: &Disk| set.iter().all(|d| d.dev == x.dev || x.will_do(d));
    let (good, rest): (Vec<&Disk>, Vec<&Disk>) =
        (set.iter()).partition(|x| x.md.lacks().is_none() && over_all(x));
    let marked = format!(
        "{} with partitions inside, a layout bko-holt load can't restore",
        marked(set)
    );
    let lacks = |d: &&Disk| Some(format!("{} is {}", d.dev, d.md.lacks()?));
    let mut says: Vec<String> = set.iter().filter_map(lacks).collect();
    if good.is_empty() {
        says.insert(0, marked);
        return untold(&says.join("; "), set.len());
    }
    if rest.is_empty() {
        says.push("nothing tells them apart".into());
    } else if says.len() < rest.len() {
        let were = if good.len() == 1 { "was" } else { "were" };
        says.push(format!("{} {were} written to last", list(&good)));
    }
    let (out, check) = match good.len() {
        1 => (
            Some(list(&rest)),
            format!(": make sure that this machine runs on that one {SHOWS}"),
        ),
        n => {
            let any = if n == 2 { "either" } else { "any" };
            (
                None,
                format!(
                    ": {any} will do if this machine runs on that array, else take the one it runs on {SHOWS}"
                ),
            )
        }
    };
    let good: Vec<&str> = good.iter().map(|d| d.dev.as_str()).collect();
    Words {
        why: format!("{marked}, but one disk has everything; {}", says.join("; ")),
        way: way(&good.join(" or "), out, set.len(), &check),
    }
}

/// The note for D, one of the marked disks ALL, which is opened as a disk of
/// its own.
pub fn note(d: &Disk, all: &[Disk]) -> String {
    let left = |x: &Disk| x.md.uuid == d.md.uuid && x.md.outlived(&d.md);
    let marked = format!(
        "{} is marked as {} of a RAID1 ({}, last updated {}){}",
        d.dev,
        d.md.lacks().unwrap_or("a disk"),
        d.md.array(),
        rfc3339(d.md.updated),
        if all.iter().any(left) {
            ", which went on without it"
        } else {
            ""
        }
    );
    if d.half() {
        let old = if d.md.lacks().is_none() {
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
        // Which is the newer; or whether they say that neither is.
        let (a, b) = (Ok(0), Ok(1));
        let (same, untold) = (Err(true), Err(false));
        for (what, one, other, newer) in [
            ("an ext4", ext4.clone(), later(&ext4), b),
            // That in this century, and another field than its time.
            (
                "the high byte",
                put(&ext4, 1024 + 0x274, &[1]),
                later(&ext4),
                a,
            ),
            (
                "another field",
                ext4.clone(),
                put(&ext4, 1024 + 52, &[9]),
                same,
            ),
            ("a btrfs", btrfs.clone(), put(&btrfs, 0x10048, &[10]), b),
            ("an XFS", xfs_image(3, 100), xfs_image(3, 101), b),
            ("a new round", xfs_image(4, 1), xfs_image(3, 511), a),
            ("a full log", xfs_image(3, 512), xfs_image(3, 511), a),
            // One whose log has no inode; and one that has more behind it,
            // though the other was written to later.
            ("one's inodes", logged(512, 200, 600), xfs_image(3, 100), a),
            (
                "its inodes",
                logged(512, 200, 600),
                logged(512, 100, 700),
                untold,
            ),
            // What can't be seen into, and what says nothing.
            ("LUKS", luks.clone(), put(&luks, 23, &[9]), untold),
            ("a FAT", esp.clone(), put(&esp, 32 * 512, &[8]), untold),
            ("an ext4 in LVM", in_lvm(&ext4), in_lvm(&later(&ext4)), b),
            (
                "an XFS in LVM",
                in_lvm(&logged(512, 200, 600)),
                in_lvm(&logged(512, 100, 700)),
                b,
            ),
        ] {
            // The array ran on both to the end; or it went on with one.
            for on in [None, Some(0), Some(1)] {
                let mut images = [image(0, &one), image(1, &other)];
                if let Some(on) = on {
                    let roles = [[0, 0xfffe], [0xfffe, 1]][on];
                    let no = u32::from(on == 1);
                    sample::mark(&mut images[on], "1.0", no, &roles, 47, sample::UPDATED);
                }
                let disks = read(&images);
                let Words { why, way } = words(&sets(&disks)[0]);
                let says = match on {
                    Some(on) if newer == Ok(on) => format!("{} was written to last", DEVS[on]),
                    None if newer == same => "nothing tells them apart".into(),
                    _ => "which was written to last can't be told".into(),
                };
                assert!(why.ends_with(&says), "{what}, {on:?}: {why}");
                let from = match on {
                    Some(on) if newer == Ok(on) => DEVS[on],
                    None if newer == same => "/dev/vda or /dev/vdb",
                    _ => "the one this machine runs on now",
                };
                let from = format!("back up from {from} ");
                assert!(way.starts_with(&from), "{what}, {on:?}: {way}");
            }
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
            assert!(Part::read(0, big.size(), &big).time.is_some());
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
            (
                "one at another place",
                vec![two(0, &ext4, &btrfs), two(1, &own, &ext4)],
                "",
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

    /// That the array went on without a disk, only another of its own says.
    #[test]
    fn a_note_goes_by_the_disks_of_its_array() {
        let mut other = image(0, &[]);
        sample::mark(&mut other, "1.0", 0, &[0, 0xfffe], 47, sample::UPDATED);
        for (uuid, left) in [(0, true), (1, false)] {
            sample::edit(&mut other, "1.0", |sb| sb[16] ^= uuid);
            let disks = read(&[other.clone(), image(1, &[])]);
            let note = note(&disks[1], &disks);
            assert_eq!(
                note.contains("), which went on without it,"),
                left,
                "{note}"
            );
        }
    }

    /// Which to back up from: one is named only where all that tells agrees.
    #[test]
    fn the_disk_to_back_up_from_is_named_if_all_agree() {
        type Change = fn(&mut Member);
        // The array's disks as the superblock has them, after so many updates,
        // what else it says, and what is on the disk.
        type Case<'a> = (&'a [u16], u64, Change, &'a [Part]);
        // `words` for these, but for how they start.
        let said = |cases: &[Case<'_>]| {
            let mut images = Vec::new();
            for (no, (roles, events, ..)) in (0..).zip(cases) {
                let mut img = image(no, &[]);
                sample::mark(&mut img, "1.0", no, roles, *events, sample::UPDATED);
                images.push(img);
            }
            let mut set = read(&images);
            for (d, (.., change, parts)) in set.iter_mut().zip(cases) {
                change(&mut d.md);
                d.parts = parts.to_vec();
            }
            let Words { why, way } = words(&set.iter().collect::<Vec<_>>());
            let marked = " are marked as disks of one RAID1 (md array host:0, metadata 1.0, UUID 30313233:34353637:38393a3b:3c3d3e3f) with partitions inside, a layout bko-holt load can't restore";
            let (devs, why) = why.split_once(marked).unwrap();
            (devs.to_string(), why.to_string(), way)
        };
        // A file system, and the time and the count that it says.
        let part = |start: u64, time: u64, count: u64| Part {
            start,
            len: 1,
            holds: vec![start.to_string()],
            raid: false,
            time: (time > 0).then_some(time),
            count: (count > 0).then_some(count),
        };
        let (old, new) = (
            &[part(1, 5, 0), part(2, 5, 0)],
            &[part(1, 9, 0), part(2, 5, 0)],
        );
        let (few, more) = (&[part(1, 0, 7)], &[part(1, 0, 9)]);
        let (other, silent) = (&[part(1, 5, 0), part(2, 9, 0)], &[part(1, 0, 0)]);
        let (no, dirty): (Change, Change) = (|_| (), |md| md.synced = 0);
        let copy: Change = |md| md.rebuilding = true;
        // With three disks, of which the third may be away; and after vda, vdb
        // or that one left.
        let on: &[u16] = &[0, 1, 2];
        let (left_a, left_b): (&[u16], &[u16]) = (&[0xfffe, 1, 2], &[0, 0xfffe, 0xffff]);
        let left_c: &[u16] = &[0, 1, 0xfffe];
        let it = "(no --disk for it, or disconnect it)";
        let them = "(no --disk for them, or disconnect them)";
        let shows = "(lsblk in the running system shows which)";
        let that = format!("make sure that this machine runs on that one {shows}");
        let any = format!(
            "will do if this machine runs on that array, else take the one it runs on {shows}"
        );
        for (cases, devs, why, from) in [
            (
                &[(on, 40, no, &old[..]), (on, 40, no, old)][..],
                "/dev/vda and /dev/vdb",
                "nothing tells them apart",
                format!("/dev/vda or /dev/vdb without the other {it}: either {any}"),
            ),
            (
                &[(on, 40, no, &old[..]); 3],
                "/dev/vda, /dev/vdb and /dev/vdc",
                "nothing tells them apart",
                format!("/dev/vda or /dev/vdb or /dev/vdc without the others {them}: any {any}"),
            ),
            (
                &[(on, 31, no, old), (left_a, 40, no, new)],
                "/dev/vda and /dev/vdb",
                "/dev/vdb was written to last",
                format!("/dev/vdb without /dev/vda {it}: {that}"),
            ),
            (
                &[(left_b, 40, no, more), (on, 31, no, few)],
                "/dev/vda and /dev/vdb",
                "/dev/vda was written to last",
                format!("/dev/vda without /dev/vdb {it}: {that}"),
            ),
            (
                &[
                    (left_c, 40, no, new),
                    (left_c, 40, no, new),
                    (on, 31, no, old),
                ],
                "/dev/vda, /dev/vdb and /dev/vdc",
                "/dev/vda and /dev/vdb were written to last",
                format!("/dev/vda or /dev/vdb without the others {them}: either {any}"),
            ),
            // One is known not to have all of it.
            (
                &[(on, 40, copy, old), (on, 40, no, old)],
                "/dev/vda and /dev/vdb",
                "/dev/vda is an unfinished copy",
                format!("/dev/vdb without /dev/vda {it}: {that}"),
            ),
            (
                &[
                    (left_b, 40, no, new),
                    (on, 31, no, old),
                    (left_b, 40, no, &[]),
                ],
                "/dev/vda, /dev/vdb and /dev/vdc",
                "/dev/vdc is a spare; /dev/vda was written to last",
                format!("/dev/vda without /dev/vdb and /dev/vdc {them}: {that}"),
            ),
        ] {
            let why = format!(", but one disk has everything; {why}");
            let way = format!("back up from {from}, or back up the running system");
            assert_eq!(said(cases), (devs.into(), why, way));
        }
        let way = format!(
            "back up from the one this machine runs on now {shows} without the other {it}, or back up the running system"
        );
        let copied = "; /dev/vda is an unfinished copy";
        for (what, a, b, lacks) in [
            // One thing says otherwise, or nothing.
            (
                "the times",
                (on, 31, no, &new[..]),
                (left_a, 40, no, &old[..]),
                "",
            ),
            (
                "one of them",
                (on, 31, no, other),
                (left_a, 40, no, new),
                "",
            ),
            ("no time", (on, 31, no, silent), (left_a, 40, no, new), ""),
            ("the events", (on, 40, no, old), (left_a, 40, no, new), ""),
            ("its own list", (on, 31, no, old), (on, 40, no, new), ""),
            (
                "the other's",
                (left_b, 31, no, old),
                (left_a, 40, no, new),
                "",
            ),
            ("no array since", (on, 40, no, old), (on, 40, no, new), ""),
            // The same, but for one thing.
            (
                "no time on both",
                (on, 40, no, silent),
                (on, 40, no, silent),
                "",
            ),
            ("an update", (on, 39, no, old), (on, 40, no, old), ""),
            ("a list", (on, 40, no, old), (left_c, 40, no, old), ""),
            // (Which a first sync leaves so too.)
            (
                "being written to",
                (on, 40, no, old),
                (on, 40, dirty, old),
                "",
            ),
            // One that hasn't all of it may still be the newer.
            (
                "in use since",
                (on, 40, copy, new),
                (on, 40, no, old),
                copied,
            ),
            (
                "updated since",
                (on, 41, copy, old),
                (on, 40, no, old),
                copied,
            ),
            (
                "each alone",
                (left_b, 31, copy, old),
                (left_a, 40, no, new),
                copied,
            ),
            (
                "no time",
                (on, 40, copy, silent),
                (on, 40, no, silent),
                copied,
            ),
        ] {
            let why = format!("{lacks}; which was written to last can't be told");
            let all = ("/dev/vda and /dev/vdb".into(), why, way.clone());
            assert_eq!(said(&[a, b]), all, "{what}");
        }
    }
}
