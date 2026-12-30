//! `DragonFly`'s report: disks from kern.disks and diskinfo, the MBR, each
//! `DragonFly` slice's disklabel64 (disklabel64 -r's text, kept for load's
//! disklabel64 -R), UFS (/boot) with dumpfs -m's newfs, HAMMER2 with its
//! PFS names, and the boot code.

use super::{Family, Found, RawDisk, found_json, open, read_disk};
use crate::bytes::{ByteSource, OffsetSource};
use crate::json::{Obj, Value};
use crate::mounts;
use crate::probe::{self, Content};
use crate::sys::Sys;
/// `DragonFly`'s diskinfo: "/dev/vbd0  blksize=512  offset=0x0  size=0x400000000 ...":
/// (sector size, bytes).
pub fn parse_diskinfo(text: &str) -> Option<(u64, u64)> {
    // autorewritten
    let mut sector = None;
    let mut size = None;
    for word in text.split_whitespace() {
        if let Some(decimal) = word.strip_prefix("blksize=") {
            sector = decimal.parse().ok();
        } else if let Some(hex) = word.strip_prefix("size=0x") {
            size = u64::from_str_radix(hex, 16).ok();
        }
    }
    Some((sector?, size?))
}

/// A disklabel64 partition, its size and offset in KiB, the offset from the
/// label's data base.
#[derive(Debug, Clone, PartialEq)]
pub struct L64Part {
    pub letter: char,
    pub size_kib: u64,
    pub offset_kib: u64,
    pub fstype: String,
}

/// disklabel64 -r's text: the partitions' data base (bytes from the slice's
/// start) and the partitions, whose sizes and offsets it prints in its
/// display blocks (1 KiB unless it says otherwise).
pub fn parse_disklabel64(text: &str) -> (u64, Vec<L64Part>) {
    // autorewritten
    let mut base = 0;
    let mut block = 1024;
    let mut parts = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(value) = line.strip_prefix("partitions data base:") {
            let hex = first_word(value).trim_start_matches("0x");
            base = u64::from_str_radix(hex, 16).unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("display block size:") {
            block = first_word(value).parse().unwrap_or(1024);
        } else {
            parts.extend(label64_part(line, block));
        }
    }
    (base, parts)
}

/// The first word of VALUE, a label's: a remark may follow it ("1024  # for
/// partition display and edit only").  "" if it has none.
fn first_word(value: &str) -> &str {
    value.split_whitespace().next().unwrap_or("")
}

/// The partition on LINE of a disklabel64, "a:  1048576  0  4.2BSD  # ...":
/// letter, size and offset in blocks of BLOCK bytes, fstype.  None for any
/// other line ("a-stor_uuid: ..."), and for a size or offset past 64 bits
/// in bytes: the label is the disk's, and may say anything.
fn label64_part(line: &str, block: u64) -> Option<L64Part> {
    // autorewritten
    let (name, rest) = line.split_once(':')?;
    let letter = name.parse::<char>().ok().filter(char::is_ascii_lowercase)?;
    let mut fields = rest.split_whitespace();
    let (size, offset, fstype) = (fields.next()?, fields.next()?, fields.next()?);
    let kib = |blocks: &str| Some(blocks.parse::<u64>().ok()?.checked_mul(block)? / 1024);
    Some(L64Part {
        letter,
        size_kib: kib(size)?,
        offset_kib: kib(offset)?,
        fstype: fstype.to_string(),
    })
}

/// Every whole disk, in kern.disks' order: but CD drives, vnode and memory
/// disks, and any diskinfo can't size.  Shared by dump and load's scan.
pub fn disks(sys: &Sys) -> Vec<RawDisk> {
    // autorewritten
    super::sysctl_disks(sys, "kern.disks")
        .split_whitespace()
        .filter(|name| is_whole_disk(name))
        .filter_map(|name| {
            let path = format!("/dev/{name}");
            let (sector, size) = parse_diskinfo(&super::diskinfo(sys, &[&path], name)?)?;
            Some(RawDisk {
                name: name.to_string(),
                path,
                size,
                sector,
                model: None,
                serial: None,
            })
        })
        .collect()
}

/// Whether kern.disks' NAME is a real disk's, by its driver: not a CD
/// drive's (cd0, acd0), a vnode disk's (vn0) or a memory disk's (md0).
fn is_whole_disk(name: &str) -> bool {
    let driver = name.trim_end_matches(|c: char| c.is_ascii_digit());
    !["cd", "acd", "vn", "md"].contains(&driver)
}

/// Which of NAMES (disks, slices and partitions) a SPEC names: /dev/vbd0s1a,
/// vbd0s1d@ROOT (a HAMMER2 PFS).
fn resolve(spec: &str, names: &[String]) -> Option<String> {
    let device = device_of(spec);
    names.iter().find(|name| *name == device).cloned()
}

/// The device name in SPEC, without its /dev/ and a HAMMER2 PFS's @NAME.
fn device_of(spec: &str) -> &str {
    let node = spec.strip_prefix("/dev/").unwrap_or(spec);
    node.split_once('@').map_or(node, |(device, _pfs)| device)
}

/// A disk as the report reads it.
struct DiskSeen {
    disk: RawDisk,
    table: Option<crate::parttable::Table>,
    /// The table's partitions.
    slices: Vec<Found>,
    labels: Vec<Label>,
    /// The partitions of all of its labels.
    label_parts: Vec<LabelPart>,
}

impl DiskSeen {
    /// The device names of the disk and of all that is on it.
    fn names(&self) -> impl Iterator<Item = &String> {
        let slices = self.slices.iter().map(|s| &s.name);
        let label_parts = self.label_parts.iter().map(|p| &p.name);
        std::iter::once(&self.disk.name)
            .chain(slices)
            .chain(label_parts)
    }
}

/// A slice's disklabel64.
struct Label {
    /// The slice's number.
    slice: u32,
    /// The label as disklabel64 -r prints it.
    text: String,
}

/// A disklabel64's partition, found on its disk.
struct LabelPart {
    /// Its device name (vbd0s1a).
    name: String,
    /// The number of the slice its label is in.
    slice: u32,
    /// What the label says of it.
    entry: L64Part,
    /// In bytes, from the disk's start.
    start: u64,
    size: u64,
    contents: Vec<Content>,
}

/// A line of `mount -p`, and the disk, slice or partition its spec names.
struct Mount {
    entry: mounts::FstabEntry,
    device: Option<String>,
}

/// `DragonFly`'s dump of SYS: its disks, mounts, swap, fstab and boot loader,
/// in the frame every family's has (`super::frame`: FAM, OS, GENERATED).
pub fn report(
    sys: &Sys,
    fam: Family,
    os: Option<&crate::osrel::OsRelease>,
    generated: &str,
) -> Value {
    // autorewritten
    let hostname = sys.run("hostname", &[]).map(|s| s.trim().to_string());
    let mut raw = disks(sys);
    raw.sort_by(|a, b| crate::sys::natural_cmp(&a.name, &b.name));
    let mount_p = super::listed(sys, "mount", &["-p"], super::NO_MOUNTS);
    let mounts = mounts::parse_mount_p(&mount_p);

    let seen: Vec<DiskSeen> = raw
        .into_iter()
        .filter_map(|d| see_disk(sys, d, &mounts))
        .collect();
    let names: Vec<String> = seen.iter().flat_map(DiskSeen::names).cloned().collect();
    let mounted: Vec<Mount> = mounts
        .into_iter()
        .map(|entry| Mount {
            device: resolve(&entry.spec, &names),
            entry,
        })
        .collect();

    // In the order the tools are asked in, and so of the warnings; the report
    // itself has the swaps before fstab.
    let disk_list: Vec<Value> = seen.iter().map(|d| disk_json(sys, d, &mounted)).collect();
    let mount_list = mounts_json(sys, &mounted);
    let fstab = fstab_json(sys, &names);
    let swap_list = swaps_json(sys, fam, &names);
    let storage = Obj::new()
        .set("disks", disk_list)
        .set("mounts", mount_list)
        .set("swaps", swap_list)
        .set("fstab", fstab);

    let loader = Obj::new()
        .set("name", "dragonfly")
        .set("firmware", "bios")
        .set("evidence", vec!["DragonFly's boot0/boot1/boot2"]);
    let boot = Obj::new()
        .set("loader", loader)
        .set("loader_conf", sys.read("/boot/loader.conf"));
    super::frame(sys, fam, os, generated, hostname, "bios", storage, boot)
}

/// What is on DISK: its table, slices, disklabel64s and their partitions.
/// None, with a warning, if it can't be opened.  MOUNTS: what is mounted.
fn see_disk(sys: &Sys, disk: RawDisk, mounts: &[mounts::FstabEntry]) -> Option<DiskSeen> {
    // autorewritten
    let Some(src) = open(sys, &disk) else {
        sys.warn(format!("{}: can't read the disk", disk.path));
        return None;
    };
    let (table, slices) = read_disk(&src, &disk, &|n, _| format!("{}s{n}", disk.name));
    let mut labels = Vec::new();
    let mut label_parts = Vec::new();
    // 0x6c is DragonFly's type of slice.
    for slice in slices.iter().filter(|s| s.field("type") == Some("0x6c")) {
        let Some(text) = sys.ask("disklabel64", &["-r", &slice.name]) else {
            if sys.runs_commands() && may_have_label(&src, slice, mounts) {
                sys.warn(no_label(&slice.name));
            }
            continue;
        };
        let (base, entries) = parse_disklabel64(&text);
        for entry in entries {
            label_parts.extend(find_label_part(sys, &src, slice, base, entry));
        }
        labels.push(Label {
            slice: slice.number,
            text,
        });
    }
    sys.warn_unread(&disk.path, &src);
    Some(DiskSeen {
        disk,
        table,
        slices,
        labels,
        label_parts,
    })
}

/// Whether SLICE of the disk SRC, which disklabel64 says nothing of, may have
/// partitions all the same: a disklabel64 is there, or its place can't be
/// read, or one of MOUNTS is of a partition there (an old 32-bit disklabel's
/// have the same names).  Not a slice that never had a label.
fn may_have_label(src: &dyn ByteSource, slice: &Found, mounts: &[mounts::FstabEntry]) -> bool {
    let inside = OffsetSource {
        inner: src,
        start: slice.start,
        len: slice.size,
    };
    let is_its = |spec: &str| {
        let letter = device_of(spec).strip_prefix(&slice.name);
        letter.is_some_and(|l| l.len() == 1 && l.bytes().all(|b| b.is_ascii_lowercase()))
    };
    (0..LABEL64_SECTORS).any(|n| inside.read_exact_at(n * 512, 512).is_none())
        || label64_sectors(&inside).next().is_some()
        || mounts.iter().any(|m| is_its(&m.spec))
}

/// What a dump without the label of SLICE lacks, and what a restore then does.
fn no_label(slice: &str) -> String {
    format!(
        "`disklabel64 -r {slice}` gives no answer: any partitions in this slice aren't in this dump. bko-holt load makes the slice without them, and what the backup has of their files goes into the file system above (or it refuses the layout, if nothing is left to mount at /). Run that command to see why, and once it answers, dump and back up again"
    )
}

/// How many of a slice's first sectors may have its disklabel64.
const LABEL64_SECTORS: u64 = 16;

/// Those of SLICE's first sectors that start with a disklabel64's magic number
/// (the second, as disklabel64 writes it).
pub(super) fn label64_sectors(slice: &dyn ByteSource) -> impl Iterator<Item = Vec<u8>> {
    const DISKMAGIC64: u32 = 0xc446_4c59;
    (0..LABEL64_SECTORS)
        .filter_map(|n| slice.read_exact_at(n * 512, 512))
        .filter(|sector| crate::bytes::le32(sector, 0) == DISKMAGIC64)
}

/// The partition ENTRY of the disklabel64 in SLICE, whose data base is BASE,
/// with what the disk SRC has there.  None, with a warning, if its place in
/// bytes doesn't fit in 64 bits.
fn find_label_part(
    sys: &Sys,
    src: &dyn ByteSource,
    slice: &Found,
    base: u64,
    entry: L64Part,
) -> Option<LabelPart> {
    // autorewritten
    let name = format!("{}{}", slice.name, entry.letter);
    let start = entry
        .offset_kib
        .checked_mul(1024)
        .and_then(|offset| offset.checked_add(base))
        .and_then(|offset| offset.checked_add(slice.start));
    let (Some(start), Some(size)) = (start, entry.size_kib.checked_mul(1024)) else {
        sys.warn(format!(
            "{name}: disklabel64's offset or size doesn't fit in 64 bits"
        ));
        return None;
    };
    let contents = probe::probe_all(&OffsetSource {
        inner: src,
        start,
        len: size,
    });
    Some(LabelPart {
        name,
        slice: slice.number,
        entry,
        start,
        size,
        contents,
    })
}

/// Where the disk, slice or partition NAME is mounted, sorted.
fn mounted_at(mounted: &[Mount], name: &str) -> Vec<String> {
    let mut points: Vec<String> = mounted
        .iter()
        .filter(|m| m.device.as_deref() == Some(name))
        .map(|m| m.entry.file.clone())
        .collect();
    points.sort();
    points
}

/// The report of one disk.
fn disk_json(sys: &Sys, seen: &DiskSeen, mounted: &[Mount]) -> Value {
    // autorewritten
    let slices: Vec<Value> = seen
        .slices
        .iter()
        .map(|s| found_json(s, mounted_at(mounted, &s.name), Obj::new()))
        .collect();
    let label_parts: Vec<Value> = seen
        .label_parts
        .iter()
        .map(|p| label_part_json(sys, p, mounted_at(mounted, &p.name)))
        .collect();
    let labels: Vec<Obj> = seen
        .labels
        .iter()
        .map(|l| {
            Obj::new()
                .set("slice", l.slice)
                .set("text", l.text.as_str())
        })
        .collect();
    let table = seen.table.as_ref();
    super::disk_obj(&seen.disk, "disk", Obj::new())
        .set("partition_table", super::table_json(table, &seen.disk))
        .set("partitions", slices)
        .set("label_partitions", label_parts)
        .set("disklabels64", labels)
        .set_some("boot_code", table.map(super::boot_code_json))
        .set("mounted_at", mounted_at(mounted, &seen.disk.name))
        .build()
}

/// The report of a disklabel64's partition, mounted at POINTS: with the newfs
/// that makes its UFS, or the names of its HAMMER2's PFSs.
fn label_part_json(sys: &Sys, part: &LabelPart, points: Vec<String>) -> Value {
    // autorewritten
    let mut json = Obj::new()
        .set("name", part.name.as_str())
        .set("letter", part.entry.letter.to_string())
        .set("slice", part.slice)
        .set("start_bytes", part.start)
        .set("size_bytes", part.size)
        .set("fstype", part.entry.fstype.as_str())
        .set("content", probe::content_json(&part.contents));
    match part.contents.first().map(|c| c.kind.as_str()) {
        Some("ufs") => {
            let dev = format!("/dev/{}", part.name);
            let text = sys.run("dumpfs", &["-m", &dev]);
            json.put_some("newfs", text.map(|t| super::freebsd::newfs_of(&t, &dev)));
        }
        // hammer2 lists the PFSs of a mount point, not of a device.
        Some("hammer2") => json.put_some("pfs", points.first().map(|p| pfs_names(sys, p))),
        _ => {}
    }
    json.set("mounted_at", points).build()
}

/// The names of the PFSs of the HAMMER2 mounted at POINT: the third column
/// of `hammer2 pfs-list`, below its header.  Empty without its answer.
fn pfs_names(sys: &Sys, point: &str) -> Vec<String> {
    sys.run("hammer2", &["pfs-list", point])
        .unwrap_or_default()
        .lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().nth(2).map(str::to_string))
        .collect()
}

/// The report's mounts, each with its size and space used (`RT10m`).
fn mounts_json(sys: &Sys, mounted: &[Mount]) -> Vec<Value> {
    // autorewritten
    let mut json: Vec<Value> = mounted
        .iter()
        .map(|Mount { entry, device }| {
            Obj::new()
                .set("target", entry.file.as_str())
                .set("source", entry.spec.as_str())
                .set("fstype", entry.vfstype.as_str())
                .set("options", entry.options.as_str())
                .set("device", device.as_deref())
                .build()
        })
        .collect();
    super::add_usage(&mut json, |point| sys.df_usage(point));
    json
}

/// The report's fstab, each entry with the one of NAMES it is of.  None
/// without the file.
fn fstab_json(sys: &Sys, names: &[String]) -> Option<Vec<Value>> {
    let text = sys.read_or_warn("/etc/fstab", mounts::FSTAB_SAYS)?;
    let entries = mounts::parse_fstab(&text);
    let json = entries
        .iter()
        .map(|e| e.to_json(resolve(&e.spec, names).as_deref()));
    Some(json.collect())
}

/// The report's active swap, each device with the one of NAMES it is.
fn swaps_json(sys: &Sys, fam: Family, names: &[String]) -> Vec<Value> {
    // autorewritten
    super::swapctl_list(&super::swaps_listed(fam, sys))
        .into_iter()
        .map(|(file, size)| {
            Obj::new()
                .set("file", file)
                .set("size_bytes", size)
                .set("device", resolve(file, names))
                .build()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parttable::build::mbr_entry;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    #[test]
    fn diskinfo_lines() {
        for (text, want) in [
            // As the guest dragonfly6 (DragonFly 6.4.2) prints it.
            (
                "/dev/vbd0        blksize=512  offset=0x000000000000 size=0x000400000000 16384.00 MB\n",
                Some((512, 1 << 34)),
            ),
            ("size=0x10 blksize=4096", Some((4096, 16))),
            ("blksize=512 size=0xffffffffffffffff", Some((512, u64::MAX))),
            // Both are needed, and the size in hex.
            ("", None),
            ("/dev/vbd0 blksize=512", None),
            ("/dev/vbd0 size=0x10", None),
            ("blksize=512 size=1024", None),
            ("blksize=512 xsize=0x10", None),
            // The last of each counts, also one that is no number.
            (
                "blksize=512 size=0x10 blksize=2048 size=0x20",
                Some((2048, 32)),
            ),
            ("blksize=512 size=0x10 blksize=x", None),
            ("blksize=512 size=0x10 size=0x10000000000000000", None),
            // But a size of another form isn't read at all.
            ("blksize=512 size=0x10 size=20", Some((512, 16))),
        ] {
            assert_eq!(parse_diskinfo(text), want, "{text:?}");
        }
    }

    fn l64(letter: char, size_kib: u64, offset_kib: u64, fstype: &str) -> L64Part {
        L64Part {
            letter,
            size_kib,
            offset_kib,
            fstype: fstype.into(),
        }
    }

    /// The label of the guest dragonfly6 (`DragonFly` 6.4.2), as
    /// testvm/make-dragonfly.sh installs it.
    #[test]
    fn disklabel64_of_an_installation() {
        let text = "# /dev/vbd0s1:
diskid: 4214edb6-d687-11f1-a493-010000000000
boot2 data base:      0x000000001000
partitions data base: 0x0000000f8200
display block size: 1024\t# for partition display and edit only

16 partitions:
#          size     offset    fstype   fsuuid
  a:    1048576          0    4.2BSD\t#    1024.000MB
  b:    2097152    1048576      swap\t#    2048.000MB
  d:   13629440    3145728   HAMMER2\t#   13310.000MB
  a-stor_uuid: 42158474-d687-11f1-a493-010000000000
";
        let parts = vec![
            l64('a', 1_048_576, 0, "4.2BSD"),
            l64('b', 2_097_152, 1_048_576, "swap"),
            l64('d', 13_629_440, 3_145_728, "HAMMER2"),
        ];
        assert_eq!(parse_disklabel64(text), (0xf8200, parts));
    }

    #[test]
    fn disklabel64_base() {
        for (text, want) in [
            ("", 0),
            ("partitions data base: 0x8000", 0x8000),
            ("\t partitions data base:8000 # hex anyway\r\n", 0x8000),
            ("partitions data base: 0xffffffffffffffff", u64::MAX),
            ("boot2 data base: 0x1000", 0),
            // The last counts, also one that is no number.
            (
                "partitions data base: 0x10\npartitions data base: 0x20",
                0x20,
            ),
            ("partitions data base: 0x10\npartitions data base:", 0),
            ("partitions data base: 0x10\npartitions data base: x", 0),
            (
                "partitions data base: 0x10\npartitions data base: 0x10000000000000000",
                0,
            ),
        ] {
            assert_eq!(parse_disklabel64(text), (want, vec![]), "{text:?}");
        }
    }

    /// Lines that are a partition, or none, or several.
    #[test]
    fn disklabel64_partitions() {
        let most = u64::MAX / 1024;
        for (text, want) in [
            ("a: 8 16 swap", vec![l64('a', 8, 16, "swap")]),
            ("\t z:8 16 swap # 1:2\r\n", vec![l64('z', 8, 16, "swap")]),
            // Other BSDs' c is the whole disk; here it's one as the others.
            ("c: 8 16 x", vec![l64('c', 8, 16, "x")]),
            // Two of one letter are two.
            (
                "d: 1 2 x\nd: 3 4 y",
                vec![l64('d', 1, 2, "x"), l64('d', 3, 4, "y")],
            ),
            // Not one lower-case ASCII letter, not three fields, or not two
            // numbers; the line after them is read as ever.
            (
                "A: 8 16 x\n1: 8 16 x\n: 8 16 x\nab: 8 16 x\n\u{e9}: 8 16 x\nz: 1 2 x",
                vec![l64('z', 1, 2, "x")],
            ),
            (
                "a 8 16 x\na:\na: 8\na: 8 16\nz: 1 2 x",
                vec![l64('z', 1, 2, "x")],
            ),
            (
                "a: x 16 x\na: 8 x x\na: -8 16 x\na: 8 1.5 x\nz: 1 2 x",
                vec![l64('z', 1, 2, "x")],
            ),
            // Blocks of another size, from where the label says so, in whole
            // KiB; and 1024 again where it says none.
            (
                "a: 8 16 x\ndisplay block size: 4096 # bytes\nb: 8 16 x\ndisplay block size: 512\nd: 9 17 x\ndisplay block size: big\ne: 8 16 x\ndisplay block size: 0\nf: 8 16 x\ndisplay block size:\ng: 8 16 x",
                vec![
                    l64('a', 8, 16, "x"),
                    l64('b', 32, 64, "x"),
                    l64('d', 4, 8, "x"),
                    l64('e', 8, 16, "x"),
                    l64('f', 0, 0, "x"),
                    l64('g', 8, 16, "x"),
                ],
            ),
            // `RustAudit1` H1-01: a size or offset that doesn't fit in 64
            // bits in bytes is no partition, not an overflow.
            (
                "display block size: 4096\na: 1048576 0 4.2BSD\nb: 18446744073709551615 1048576 swap\nd: 1024 18446744073709551615 HAMMER2",
                vec![l64('a', 4_194_304, 0, "4.2BSD")],
            ),
            (
                "a: 18446744073709551616 0 x\nb: 0 18446744073709551616 x",
                vec![],
            ),
            ("a: 18014398509481984 0 x\nb: 0 18014398509481984 x", vec![]),
            (
                "a: 18014398509481983 0 x\nb: 0 18014398509481983 x",
                vec![l64('a', most, 0, "x"), l64('b', 0, most, "x")],
            ),
        ] {
            assert_eq!(parse_disklabel64(text), (0, want), "{text:?}");
        }
    }

    #[test]
    fn a_spec_names_a_partition() {
        let names = ["vbd0", "vbd0s1a", "vbd0s1d"].map(str::to_string);
        for (spec, want) in [
            ("/dev/vbd0", Some("vbd0")),
            ("/dev/vbd0s1a", Some("vbd0s1a")),
            ("vbd0s1a", Some("vbd0s1a")),
            // A HAMMER2 PFS.
            ("vbd0s1d@ROOT", Some("vbd0s1d")),
            ("/dev/vbd0s1d@ROOT@x", Some("vbd0s1d")),
            ("vbd0s1", None),
            ("vbd0s1dd", None),
            ("/dev//dev/vbd0", None),
            ("/dev/serno/1234.s1a", None),
            ("devfs", None),
            ("@ROOT", None),
            ("", None),
        ] {
            assert_eq!(resolve(spec, &names).as_deref(), want, "{spec:?}");
        }
        assert_eq!(resolve("vbd0", &[]), None);
    }

    /// kern.disks' own order, without the drives that aren't disks to back
    /// up (by the driver's whole name) and those diskinfo gives no size of.
    /// A disk it says nothing of is asked about again, and warned of.
    #[test]
    fn whole_disks() {
        let tree = Tree::new("dfly-disks");
        let runner = FakeRunner::default()
            .with(
                "sysctl -n kern.disks",
                "vbd10 cd0 acd12 vn1 md0 cd vbd9 da7 da8 md0x cdx1\n",
            )
            .with("diskinfo /dev/vbd10", "blksize=512 size=0x800000")
            .with("diskinfo /dev/vbd9", "blksize=4096 size=0x1000")
            .with("diskinfo /dev/da8", "blksize=512")
            .with("diskinfo /dev/md0x", "blksize=512 size=0x0")
            .with("diskinfo /dev/cdx1", "blksize=0 size=0x200");
        let calls = runner.calls.clone();
        let sys = Sys::new(tree.root(), Box::new(runner), false);
        let disk = |name: &str, sector, size| RawDisk {
            name: name.into(),
            path: format!("/dev/{name}"),
            size,
            sector,
            model: None,
            serial: None,
        };
        assert_eq!(
            disks(&sys),
            [
                disk("vbd10", 512, 8 << 20),
                disk("vbd9", 4096, 4096),
                disk("md0x", 512, 0),
                disk("cdx1", 0, 512),
            ]
        );
        assert_eq!(
            *calls.borrow(),
            [
                "sysctl -n kern.disks",
                "diskinfo /dev/vbd10",
                "diskinfo /dev/vbd9",
                "diskinfo /dev/da7",
                "diskinfo /dev/da7",
                "diskinfo /dev/da7",
                "diskinfo /dev/da8",
                "diskinfo /dev/md0x",
                "diskinfo /dev/cdx1",
            ]
        );
        assert_eq!(
            sys.warnings(),
            [
                "`diskinfo /dev/da7` gives no answer: this disk is left out (an empty card reader or drive, or a disk that is failing)"
            ]
        );
        assert_eq!(sys.disks_unlisted(), None);
    }

    /// No answer from sysctl isn't "no disks": the dump stops for it.
    #[test]
    fn disks_not_listed() {
        let tree = Tree::new("dfly-no-disks");
        let sys = Sys::new(tree.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(disks(&sys), []);
        assert_eq!(
            sys.disks_unlisted().as_deref(),
            Some("`sysctl -n kern.disks` gives no answer")
        );
    }

    /// An empty card reader, which can't be opened (ENXIO, as a socket on
    /// Linux), isn't a disk that gives no answer.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_empty_card_reader_is_no_disk() {
        let tree = Tree::new("dfly");
        tree.dir("/dev");
        let _reader = std::os::unix::net::UnixListener::bind(tree.p("/dev/da0")).unwrap();
        let runner = FakeRunner::default().with("sysctl -n kern.disks", "da0");
        let sys = Sys::new(tree.root(), Box::new(runner), true);
        assert_eq!(disks(&sys), []);
        assert_eq!(sys.warnings(), Vec::<String>::new());
    }

    // ---- the report ------------------------------------------------------

    /// The size of the test disks.
    const DISK: usize = 8 << 20;
    /// Where slice 1 starts on them, and how far in its label's data base is.
    const SLICE: usize = 1 << 20;
    const BASE: usize = 0x8000;

    /// A disk with an MBR of SLICES, each (type, first sector, sectors).
    fn mbr_disk(slices: &[(u8, u32, u32)]) -> Vec<u8> {
        let mut disk = vec![0; DISK];
        for (slot, &(kind, start, sectors)) in slices.iter().enumerate() {
            mbr_entry(&mut disk[..512], slot, 0x80, kind, start, sectors);
        }
        disk
    }

    /// A `DragonFly` disk: one slice (type 0x6c), as `LABEL` divides it: UFS
    /// at a (/boot), swap at b and HAMMER2 at d (the root's PFS).  After them,
    /// for other labels: at 3200 KiB a UFS over an old HAMMER2, at 3328 KiB
    /// LUKS over an old UFS.
    fn dfly_disk() -> Vec<u8> {
        let ufs = probe::ufs::sample::image("");
        let hammer2 = probe::hammer2::sample::image();
        // Its headers alone: UFS's superblock, 64 KiB in, is past them, as it
        // is past HAMMER2's sample.
        let luks = probe::luks::sample::luks2("u", "")[..32 << 10].to_vec();
        let mut disk = mbr_disk(&[(0x6c, 2048, 14336)]);
        for (kib, what) in [
            (0, &ufs),
            (1152, &hammer2),
            (3200, &ufs),
            (3200, &hammer2),
            (3328, &ufs),
            (3328, &luks),
        ] {
            disk[SLICE + BASE + (kib << 10)..][..what.len()].copy_from_slice(what);
        }
        disk
    }

    const LABEL: &str = "# /dev/vbd0s1:
partitions data base: 0x000000008000
display block size: 1024

16 partitions:
#          size     offset    fstype   fsuuid
  a:        128          0    4.2BSD
  b:       1024        128      swap
  d:       2048       1152   HAMMER2
";

    /// diskinfo's answer for a test disk.
    const DISKINFO: &str = "blksize=512 offset=0x0 size=0x800000 8.00 MB\n";

    /// A system on `dfly_disk`, and its tools' answers.  / answers df (`RT10m`),
    /// /home and /boot don't.
    fn dfly_system(tag: &str) -> (Tree, FakeRunner) {
        let tree = Tree::new(tag);
        tree.file("/dev/vbd0", dfly_disk());
        tree.file(
            "/etc/fstab",
            "vbd0s1d@ROOT\t/\thammer2\trw\t1\t1\n/dev/vbd0s1b\tnone\tswap\tsw\t0\t0\nproc\t/proc\tprocfs\trw\t0\t0\n",
        );
        tree.file("/boot/loader.conf", "autoboot_delay=\"3\"\n");
        let runner = FakeRunner::default()
            .with("hostname", "dfly6\n")
            .with("sysctl -n kern.disks", "cd0 vbd0 md0 vn1\n")
            .with("diskinfo /dev/vbd0", DISKINFO)
            .with(
                "mount -p",
                "vbd0s1d@HOME\t/home\thammer2\trw\t1 1\nvbd0s1d@ROOT\t/\thammer2\trw\t1 1\ndevfs\t/dev\tdevfs\trw,nosymfollow\t0 0\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n",
            )
            .with("disklabel64 -r vbd0s1", LABEL)
            .with(
                "dumpfs -m /dev/vbd0s1a",
                "# newfs command for /dev/vbd0s1a (/dev/vbd0s1a)\nnewfs -b 32768 -f 4096 -m 8 -o time -s 256 /dev/vbd0s1a\n",
            )
            .with(
                "hammer2 pfs-list /",
                "Type        ClusterId (pfs_clid)                 Label\nMASTER      9a6ba7c6-d687-11f1-a493-010000000000 LOCAL\nMASTER      9a6ba7c6-d687-11f1-a493-010000000001 ROOT\n",
            )
            .with(
                &format!("df -Pk {}", tree.p("/").display()),
                "Filesystem   1024-blocks Used Available Capacity Mounted on\nvbd0s1d@ROOT 1000 400 500 45% /\n",
            )
            .with(
                "swapctl -l",
                "Device          512-blocks     Used    Avail Capacity  Priority\n/dev/vbd0s1b       2048        0     2048     0%    0\n/swap                16        0       16     0%    0\n",
            );
        (tree, runner)
    }

    /// The report of the system of TREE and RUNNER, its warnings and what it
    /// asks, both in order.  What its frame warns of and asks comes last.
    fn report_of(tree: &Tree, runner: FakeRunner) -> (Value, Vec<String>, Vec<String>) {
        let calls = runner.calls.clone();
        let sys = Sys::new(tree.root(), Box::new(runner), true);
        let os = crate::osrel::parse("ID=dragonfly\nVERSION_ID=\"6.4\"\n");
        let v = report(&sys, Family::DragonFly, Some(&os), "2026-12-04T00:00:00Z");
        // (df is asked of paths in TREE.)
        let root = tree.root().display().to_string();
        let calls = calls
            .borrow()
            .iter()
            .map(|c| c.replace(&root, ""))
            .collect();
        (v, sys.warnings(), calls)
    }

    /// swapctl is what the report asks last: where it gives no answer, this
    /// is the last of the report's own warnings.
    const NO_SWAPCTL: &str =
        "`swapctl -l` gives no answer: this dump doesn't say what swap is active";

    /// What V has at PATH ("disks/0/name"), on one line;
    /// "" for nothing there.
    fn at(v: &Value, path: &str) -> String {
        let keys: Vec<&str> = path.split('/').collect();
        v.at(&keys).map_or_else(String::new, Value::compact)
    }

    /// V has at each path of WANTS what is said of it.
    fn assert_at(v: &Value, wants: &[(&str, &str)]) {
        for (path, want) in wants {
            assert_eq!(at(v, path), *want, "{path}");
        }
    }

    /// The whole of what the report says of a system, and all it asks, in
    /// order.  Mounts, fstab and swap are tied to their partitions, a PFS to
    /// its HAMMER2's.
    #[test]
    fn report_of_a_dragonfly_system() {
        let (tree, runner) = dfly_system("dfly-report");
        let (v, _, calls) = report_of(&tree, runner);
        assert_at(
            &v,
            &[
                ("generated", r#""2026-12-04T00:00:00Z""#),
                ("host/hostname", r#""dfly6""#),
                ("os/family", r#""dragonfly""#),
                ("os/version_id", r#""6.4""#),
                ("firmware/mode", r#""bios""#),
                (
                    "boot",
                    r#"{"loader":{"name":"dragonfly","firmware":"bios","evidence":["DragonFly's boot0/boot1/boot2"]},"loader_conf":"autoboot_delay=\"3\"\n"}"#,
                ),
            ],
        );
        // Compared as text, for the order of the keys and a message that can
        // be read.
        let want = STORAGE.replace("\"LABEL\"", &Value::from(LABEL).compact());
        let want = crate::json::parse(&want).unwrap().pretty();
        let got = v.get("storage").unwrap().pretty();
        let differ = got.lines().zip(want.lines()).find(|(g, w)| g != w);
        assert!(
            got == want,
            "first difference (got, wanted; None: one only goes on longer): {differ:?} in\n{got}"
        );
        let (asked, by_the_frame) = calls.split_at(11);
        assert_eq!(
            asked,
            [
                "hostname",
                "sysctl -n kern.disks",
                "diskinfo /dev/vbd0",
                "mount -p",
                "disklabel64 -r vbd0s1",
                "dumpfs -m /dev/vbd0s1a",
                "hammer2 pfs-list /",
                // Not of devfs, which has no size.
                "df -Pk /home",
                "df -Pk /",
                "df -Pk /boot",
                "swapctl -l",
            ]
        );
        let ours = ["disklabel64 ", "dumpfs ", "hammer2 ", "df ", "swapctl "];
        let again = |call: &&String| ours.iter().any(|tool| call.starts_with(tool));
        assert_eq!(by_the_frame.iter().find(again), None);
    }

    /// The report's storage of `dfly_system`, but for the label's text, `LABEL`
    /// as disklabel64 printed it.
    const STORAGE: &str = r#"{
  "disks": [{
    "name": "vbd0", "path": "/dev/vbd0", "kind": "disk",
    "size_bytes": 8388608, "size": "8 MiB", "logical_sector_size": 512,
    "partition_table": {"type": "dos", "sector_size": 512, "disk_signature": "00000000", "problems": []},
    "partitions": [{
      "name": "vbd0s1", "number": 1,
      "start_lba": 2048, "sectors": 14336, "start_bytes": 1048576, "size_bytes": 7340032,
      "type": "0x6c", "type_name": null, "bootable": true, "logical": false, "extended": false,
      "uuid": "00000000-01", "content": null, "mounted_at": []
    }],
    "label_partitions": [{
      "name": "vbd0s1a", "letter": "a", "slice": 1,
      "start_bytes": 1081344, "size_bytes": 131072, "fstype": "4.2BSD",
      "content": {
        "type": "ufs", "usage": "filesystem", "uuid": "6a1b2c3d01020304", "label": null, "version": "2",
        "superblock_offset": 65536, "block_size": 32768, "fragment_size": 4096,
        "cylinder_groups": 4, "inodes_per_group": 1024, "minfree": 0, "optimization": "time",
        "extended_attributes": false, "last_mounted_on": "/"
      },
      "newfs": "newfs -b 32768 -f 4096 -m 8 -o time -s 256 DEVICE",
      "mounted_at": ["/boot"]
    }, {
      "name": "vbd0s1b", "letter": "b", "slice": 1,
      "start_bytes": 1212416, "size_bytes": 1048576, "fstype": "swap",
      "content": null, "mounted_at": []
    }, {
      "name": "vbd0s1d", "letter": "d", "slice": 1,
      "start_bytes": 2260992, "size_bytes": 2097152, "fstype": "HAMMER2",
      "content": {
        "type": "hammer2", "usage": "filesystem", "uuid": "421a271d-d687-11f1-a493-010000000000",
        "label": null, "version": "2", "volume_size": 13958643712, "volumes": 1
      },
      "pfs": ["LOCAL", "ROOT"],
      "mounted_at": ["/", "/home"]
    }],
    "disklabels64": [{"slice": 1, "text": "LABEL"}],
    "boot_code": {"kind": "none", "first_bytes": "00000000000000000000000000000000", "code_b64": null},
    "mounted_at": []
  }],
  "mounts": [
    {"target": "/home", "source": "vbd0s1d@HOME", "fstype": "hammer2", "options": "rw", "device": "vbd0s1d"},
    {"target": "/", "source": "vbd0s1d@ROOT", "fstype": "hammer2", "options": "rw", "device": "vbd0s1d",
     "size_bytes": 1024000, "used_bytes": 409600, "available_bytes": 512000},
    {"target": "/dev", "source": "devfs", "fstype": "devfs", "options": "rw,nosymfollow", "device": null},
    {"target": "/boot", "source": "/dev/vbd0s1a", "fstype": "ufs", "options": "rw", "device": "vbd0s1a"}
  ],
  "swaps": [
    {"file": "/dev/vbd0s1b", "size_bytes": 1048576, "device": "vbd0s1b"},
    {"file": "/swap", "size_bytes": 8192, "device": null}
  ],
  "fstab": [
    {"spec": "vbd0s1d@ROOT", "file": "/", "type": "hammer2", "options": "rw", "freq": 1, "passno": 1,
     "resolves_to": "vbd0s1d"},
    {"spec": "/dev/vbd0s1b", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0,
     "resolves_to": "vbd0s1b"},
    {"spec": "proc", "file": "/proc", "type": "procfs", "options": "rw", "freq": 0, "passno": 0,
     "resolves_to": null}
  ]
}"#;

    /// What the disk's report has where one of its tools gives another answer,
    /// or none.  That costs no warning, and the tool isn't asked again.
    #[test]
    fn a_tool_with_another_answer() {
        let dumpfs = "dumpfs -m /dev/vbd0s1a";
        let pfs_list = "hammer2 pfs-list /";
        let mount = "mount -p";
        let label = "disklabel64 -r vbd0s1";
        let labelled = |lines: &str| Some(format!("partitions data base: 0x8000\n{lines}"));
        let said = |text: &str| Some(text.to_string());
        let sixteen: Vec<String> = ('a'..='p').map(|c| format!("{c}: 1 0 x\n")).collect();
        for (command, answer, path, want) in [
            (dumpfs, None, "label_partitions/0/newfs", ""),
            // No newfs in it.
            (dumpfs, said("what?"), "label_partitions/0/newfs", "null"),
            (pfs_list, None, "label_partitions/2/pfs", "[]"),
            (
                pfs_list,
                said("a b header\n\nMASTER id\nMASTER id A B\n"),
                "label_partitions/2/pfs",
                r#"["A"]"#,
            ),
            // Not mounted, so its PFSs aren't asked for.
            (mount, said(""), "label_partitions/2/pfs", ""),
            // Mounted elsewhere, where hammer2 has no answer.
            (
                mount,
                said("vbd0s1d@HOME /home hammer2 rw 0 0\n"),
                "label_partitions/2/pfs",
                "[]",
            ),
            // Mounted over itself: said twice.
            (
                mount,
                said("/dev/vbd0s1a /x ufs rw 0 0\n/dev/vbd0s1a /x ufs rw 0 0\n"),
                "label_partitions/0/mounted_at",
                r#"["/x","/x"]"#,
            ),
            // A label without partitions is kept all the same.
            (
                label,
                said("?"),
                "disklabels64",
                r#"[{"slice":1,"text":"?"}]"#,
            ),
            // As many as a label has.
            (
                label,
                Some(sixteen.concat()),
                "label_partitions/15/letter",
                r#""p""#,
            ),
            // A UFS whose superblock is just past the partition's end.
            (
                label,
                labelled("a: 64 0 4.2BSD"),
                "label_partitions/0/content",
                "null",
            ),
            // UFS over an old HAMMER2: it isn't asked for PFSs.
            (
                label,
                labelled("a: 128 3200 4.2BSD"),
                "label_partitions/0/content/other_signatures",
                r#"["hammer2"]"#,
            ),
            (
                label,
                labelled("a: 128 3200 4.2BSD"),
                "label_partitions/0/pfs",
                "",
            ),
            // LUKS over an old UFS, whatever the label says: no newfs.
            (
                label,
                labelled("a: 128 3328 4.2BSD"),
                "label_partitions/0/content/other_signatures",
                r#"["ufs"]"#,
            ),
            (
                label,
                labelled("a: 128 3328 4.2BSD"),
                "label_partitions/0/newfs",
                "",
            ),
        ] {
            let (tree, mut runner) = dfly_system("dfly-report-other");
            runner.answers.remove("swapctl -l");
            runner.answers.remove(command);
            if let Some(answer) = &answer {
                runner = runner.with(command, answer);
            }
            let (v, warnings, calls) = report_of(&tree, runner);
            let case = format!("{command} says {answer:?}: {path}");
            assert_eq!(at(&v, &format!("storage/disks/0/{path}")), want, "{case}");
            assert_eq!(warnings[0], NO_SWAPCTL, "{case}");
            let times = calls.iter().filter(|c| *c == command).count();
            assert_eq!(times, 1, "{case}");
        }
    }

    /// A slice that disklabel64 says nothing of, asked twice, is warned of where
    /// it may have a label: not where its sectors are read and have none, and no
    /// partition of its is mounted.  Nor where no command runs.
    #[test]
    fn a_label_without_an_answer_is_warned_of() {
        const NONE: &str = "/dev/vbd0s10a /x ufs rw 0 0\n/dev/vbd0s1 /y ufs rw 0 0\n";
        const UFS: &str = "/dev/vbd0s1a /e ufs rw 0 0\n";
        const PFS: &str = "vbd0s1d@ROOT / hammer2 rw 0 0\n";
        for (case, has_magic, is_unread, mounts, is_warned) in [
            ("a label", true, false, NONE, true),
            ("none", false, false, NONE, false),
            ("unread", false, true, NONE, true),
            ("a's", false, false, UFS, true),
            ("a PFS", false, false, PFS, true),
        ] {
            let (tree, mut runner) = dfly_system("dfly-no-label");
            runner.answers.remove("disklabel64 -r vbd0s1");
            let mut disk = dfly_disk();
            if has_magic {
                disk[SLICE + 512..][..4].copy_from_slice(&0xc446_4c59_u32.to_le_bytes());
            }
            tree.file("/dev/vbd0", disk);
            if is_unread {
                crate::bytes::fail_read(&tree.p("/dev/vbd0"), SLICE as u64 + 512);
            }
            let (v, warnings, calls) = report_of(&tree, runner.with("mount -p", mounts));
            assert_eq!(warnings.contains(&no_label("vbd0s1")), is_warned, "{case}");
            assert!(!at(&v, "restore_refused").contains("disklabel64"), "{case}");
            let asked = calls.iter().filter(|c| c.starts_with("disklabel64"));
            assert_eq!(asked.count(), 2, "{case}");

            let sys = Sys::sysroot(tree.root(), true);
            let disk = RawDisk {
                name: "vbd0".into(),
                path: "/dev/vbd0".into(),
                size: DISK as u64,
                sector: 512,
                model: None,
                serial: None,
            };
            let seen = see_disk(&sys, disk, &mounts::parse_mount_p(mounts)).unwrap();
            assert_eq!((seen.slices.len(), seen.labels.len()), (1, 0), "{case}");
            assert!(!sys.warnings().contains(&no_label("vbd0s1")), "{case}");
        }
    }

    /// Disks come in the order of their names, whatever kern.disks' is: here
    /// one that can't be opened, one without a table, which is mounted whole,
    /// and `FreeBSD`'s, whose slice isn't asked for a disklabel64.
    #[test]
    fn report_of_several_disks() {
        let tree = Tree::new("dfly-report-disks");
        tree.file("/dev/vbd9", vec![0; DISK]);
        tree.file("/dev/vbd10", mbr_disk(&[(0xa5, 2048, 14336)]));
        let runner = FakeRunner::default()
            .with("sysctl -n kern.disks", "vbd10 vbd9 da1\n")
            .with("diskinfo /dev/vbd10", DISKINFO)
            .with("diskinfo /dev/vbd9", DISKINFO)
            .with("diskinfo /dev/da1", DISKINFO)
            .with(
                "mount -p",
                "/dev/vbd9 /whole ufs rw 0 0\n/dev/vbd10s1 /slice ufs rw 0 0\n/dev/da1 /none ufs rw 0 0\n",
            );
        let (v, warnings, calls) = report_of(&tree, runner);
        assert_at(
            v.get("storage").unwrap(),
            &[
                ("disks/0/name", r#""vbd9""#),
                ("disks/0/partition_table", "null"),
                ("disks/0/partitions", "[]"),
                ("disks/0/label_partitions", "[]"),
                ("disks/0/disklabels64", "[]"),
                ("disks/0/boot_code", ""),
                ("disks/0/mounted_at", r#"["/whole"]"#),
                ("disks/1/name", r#""vbd10""#),
                ("disks/1/partitions/0/mounted_at", r#"["/slice"]"#),
                ("disks/1/disklabels64", "[]"),
                ("disks/1/boot_code/kind", r#""none""#),
                ("disks/1/mounted_at", "[]"),
                ("disks/2", ""),
                ("mounts/0/device", r#""vbd9""#),
                ("mounts/1/device", r#""vbd10s1""#),
                ("mounts/2/device", "null"),
            ],
        );
        assert_eq!(warnings[..2], ["/dev/da1: can't read the disk", NO_SWAPCTL]);
        assert!(!calls.iter().any(|c| c.starts_with("disklabel64")));
    }

    /// Each `DragonFly` slice of a disk is asked for its label, and the
    /// partitions are told by the slice's number, though another slice comes
    /// before it and one gives no answer, which is asked again.
    #[test]
    fn report_of_several_slices() {
        let tree = Tree::new("dfly-report-slices");
        tree.file(
            "/dev/da0",
            mbr_disk(&[
                (0xa5, 2048, 2048),
                (0x6c, 4096, 2048),
                (0x6c, 6144, 2048),
                (0x6c, 8192, 2048),
            ]),
        );
        let runner = FakeRunner::default()
            .with("sysctl -n kern.disks", "da0")
            .with("diskinfo /dev/da0", DISKINFO)
            .with("disklabel64 -r da0s2", "a: 8 0 x")
            .with("disklabel64 -r da0s4", "b: 8 1 x");
        let (v, _, mut calls) = report_of(&tree, runner);
        assert_at(
            v.at(&["storage", "disks", "0"]).unwrap(),
            &[
                ("partitions/0/name", r#""da0s1""#),
                ("partitions/3/name", r#""da0s4""#),
                ("label_partitions/0/name", r#""da0s2a""#),
                ("label_partitions/0/slice", "2"),
                ("label_partitions/0/start_bytes", "2097152"),
                ("label_partitions/1/name", r#""da0s4b""#),
                ("label_partitions/1/slice", "4"),
                ("label_partitions/1/start_bytes", "4195328"),
                (
                    "disklabels64",
                    r#"[{"slice":2,"text":"a: 8 0 x"},{"slice":4,"text":"b: 8 1 x"}]"#,
                ),
            ],
        );
        calls.retain(|c| c.starts_with("disklabel64"));
        assert_eq!(
            calls,
            [
                "disklabel64 -r da0s2",
                "disklabel64 -r da0s3",
                "disklabel64 -r da0s3",
                "disklabel64 -r da0s4"
            ]
        );
    }

    /// A disklabel64 says what it likes: a partition whose place overflows
    /// is warned of and left out (`RustAudit1` H1-01), one that is past the
    /// disk's end or there twice stays.
    #[test]
    fn report_of_a_damaged_label() {
        // The last KiB of 64 bits is at 18014398509481983 KiB; the slice is
        // at 1024 KiB.
        let far_offsets = "a: 8 18014398509481983 x\nb: 18014398509481983 18014398509480959 x\nd: 8 18014398509480960 x\ne: 8 16 x\ne: 8 0 y\n";
        let far_base = "partitions data base: 0xffffffffffefffff\na: 8 0 x\nb: 8 1 x\n";
        for (label, parts, left_out) in [
            (
                far_offsets,
                vec![
                    r#""vbd0s1b" 18446744073709550592 18446744073709550592 "x" []"#,
                    r#""vbd0s1e" 1064960 8192 "x" ["/e"]"#,
                    r#""vbd0s1e" 1048576 8192 "y" ["/e"]"#,
                ],
                vec!["vbd0s1a", "vbd0s1d"],
            ),
            (
                far_base,
                vec![r#""vbd0s1a" 18446744073709551615 8192 "x" []"#],
                vec!["vbd0s1b"],
            ),
        ] {
            let (tree, mut runner) = dfly_system("dfly-report-damaged");
            runner.answers.remove("swapctl -l");
            let runner = runner
                .with("mount -p", "/dev/vbd0s1e /e ufs rw 0 0\n")
                .with("disklabel64 -r vbd0s1", label);
            let (v, warnings, _) = report_of(&tree, runner);
            let got: Vec<String> = v
                .arr_at(&["storage", "disks", "0", "label_partitions"])
                .iter()
                .map(|p| {
                    ["name", "start_bytes", "size_bytes", "fstype", "mounted_at"]
                        .map(|key| at(p, key))
                        .join(" ")
                })
                .collect();
            assert_eq!(got, parts);
            let mut want: Vec<String> = left_out
                .iter()
                .map(|p| format!("{p}: disklabel64's offset or size doesn't fit in 64 bits"))
                .collect();
            want.push(NO_SWAPCTL.to_string());
            assert_eq!(warnings[..want.len()], want);
        }
    }

    /// Without its tools' answers the report says less, and what it lacks,
    /// but still frames a dump: a list is asked for once more, a disk read as
    /// far as it goes.
    #[test]
    fn report_says_less_without_its_tools() {
        let tree = Tree::new("dfly-report-less");
        tree.file("/dev/vbd0", dfly_disk());
        // A file that can't be read as one.
        tree.dir("/etc/fstab");
        // The first sector of d.
        crate::bytes::fail_read(&tree.p("/dev/vbd0"), (SLICE + BASE + (1152 << 10)) as u64);
        let label = format!("{LABEL}  e: 8 18014398509481983 x\n");
        let runner = FakeRunner::default()
            .with("sysctl -n kern.disks", "vbd0\n")
            .with("diskinfo /dev/vbd0", DISKINFO)
            .with("disklabel64 -r vbd0s1", &label);
        let (v, warnings, calls) = report_of(&tree, runner);
        assert_at(
            &v,
            &[
                ("host/hostname", "null"),
                ("boot/loader_conf", "null"),
                ("storage/mounts", "[]"),
                ("storage/swaps", "[]"),
                ("storage/fstab", "null"),
                (
                    "storage/disks/0/label_partitions/0/content/type",
                    r#""ufs""#,
                ),
                ("storage/disks/0/label_partitions/2/content", "null"),
            ],
        );
        assert_eq!(
            warnings[..5],
            [
                "`mount -p` gives no answer: this dump doesn't say what is mounted, so make a new one",
                "vbd0s1e: disklabel64's offset or size doesn't fit in 64 bits",
                "/dev/vbd0: can't be read at byte 2260992 (Input/output error (os error 5)): this may leave out something that is on it",
                "/etc/fstab can't be read (Is a directory (os error 21)), so this dump doesn't say which file systems the system mounts when it starts: a restore can't check that the restored system finds them; make a new dump once the file can be read",
                NO_SWAPCTL,
            ]
        );
        assert_eq!(
            calls[..9],
            [
                "hostname",
                "sysctl -n kern.disks",
                "diskinfo /dev/vbd0",
                "mount -p",
                "mount -p",
                "disklabel64 -r vbd0s1",
                "dumpfs -m /dev/vbd0s1a",
                "swapctl -l",
                "swapctl -l",
            ]
        );
    }

    /// Without root's privilege no disk can be opened, and each is said so.
    /// An fstab that isn't there is no warning.
    #[test]
    fn report_without_privilege() {
        let (tree, mut runner) = dfly_system("dfly-report-unpriv");
        std::fs::remove_file(tree.p("/etc/fstab")).unwrap();
        runner.answers.remove("swapctl -l");
        let sys = Sys::new(tree.root(), Box::new(runner), false);
        let v = report(&sys, Family::DragonFly, None, "x");
        assert_at(
            v.get("storage").unwrap(),
            &[
                ("disks", "[]"),
                ("mounts/1/device", "null"),
                ("fstab", "null"),
            ],
        );
        assert_eq!(
            sys.warnings()[..2],
            ["/dev/vbd0: can't read the disk", NO_SWAPCTL]
        );
    }
}
