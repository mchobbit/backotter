//! `DragonFly`'s report: disks from kern.disks and diskinfo, the MBR, each
//! `DragonFly` slice's disklabel64 (disklabel64 -r's text, kept for load's
//! disklabel64 -R), UFS (/boot) with dumpfs -m's newfs, HAMMER2 with its
//! PFS names, and the boot code.

use super::{Family, Found, RawDisk, found_json, open, read_disk};
use crate::bytes::OffsetSource;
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
    let node = spec.strip_prefix("/dev/").unwrap_or(spec);
    let device = node.split_once('@').map_or(node, |(device, _pfs)| device);
    names.iter().find(|name| *name == device).cloned()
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

    let seen: Vec<DiskSeen> = raw.into_iter().filter_map(|d| see_disk(sys, d)).collect();
    let names: Vec<String> = seen.iter().flat_map(DiskSeen::names).cloned().collect();
    let mounted: Vec<Mount> = mounts::parse_mount_p(&mount_p)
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
/// None, with a warning, if it can't be opened.
fn see_disk(sys: &Sys, disk: RawDisk) -> Option<DiskSeen> {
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
        let Some(text) = sys.run("disklabel64", &["-r", &slice.name]) else {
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

/// The partition ENTRY of the disklabel64 in SLICE, whose data base is BASE,
/// with what the disk SRC has there.  None, with a warning, if its place in
/// bytes doesn't fit in 64 bits.
fn find_label_part(
    sys: &Sys,
    src: &dyn crate::bytes::ByteSource,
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

/// The report's mounts, each with its size and space used (RT10m).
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

    #[test]
    fn diskinfo_and_label64() {
        assert_eq!(
            parse_diskinfo(
                "/dev/vbd0        blksize=512  offset=0x000000000000 size=0x000400000000 16384.00 MB\n"
            ),
            Some((512, 1 << 34))
        );
        let t = "# /dev/vbd0s1:\ndiskid: 4214edb6-d687-11f1-a493-010000000000\nboot2 data base:      0x000000001000\npartitions data base: 0x0000000f8200\ndisplay block size: 1024\t# for partition display and edit only\n\n16 partitions:\n#          size     offset    fstype   fsuuid\n  a:    1048576          0    4.2BSD\t#    1024.000MB\n  b:    2097152    1048576      swap\t#    2048.000MB\n  d:   13629440    3145728   HAMMER2\t#   13310.000MB\n  a-stor_uuid: 42158474-d687-11f1-a493-010000000000\n";
        let (base, parts) = parse_disklabel64(t);
        assert_eq!(base, 0xf8200);
        assert_eq!(parts.len(), 3);
        assert_eq!(
            parts[2],
            L64Part {
                letter: 'd',
                size_kib: 13_629_440,
                offset_kib: 3_145_728,
                fstype: "HAMMER2".into()
            }
        );
        assert_eq!(
            resolve("vbd0s1d@ROOT", &["vbd0s1d".to_string()]).as_deref(),
            Some("vbd0s1d")
        );
    }

    /// `RustAudit1` H1-01: a disklabel64 line whose size or offset in bytes
    /// doesn't fit in 64 bits is no partition, not an overflow.
    #[test]
    fn label64_past_64_bits() {
        let t = "partitions data base: 0x0000000f8200\ndisplay block size: 4096\n  a:    1048576          0    4.2BSD\n  b:   18446744073709551615    1048576      swap\n  d:   1024    18446744073709551615   HAMMER2\n";
        let (_, parts) = parse_disklabel64(t);
        assert_eq!(
            parts,
            vec![L64Part {
                letter: 'a',
                size_kib: 4_194_304,
                offset_kib: 0,
                fstype: "4.2BSD".into()
            }]
        );
    }

    /// The `DragonFly` image the report tests read: an 8 MiB disk, one MBR
    /// slice (type 0x6c) from 1 MiB, its disklabel64's data base 32 KiB in,
    /// with UFS at a (/boot), swap at b and HAMMER2 at d (the root's PFS).
    fn dfly_disk() -> Vec<u8> {
        use crate::parttable::build::mbr_entry;
        let mut img = vec![0u8; 8 << 20];
        mbr_entry(&mut img[..512], 0, 0x80, 0x6c, 2048, 14336);
        img[510] = 0x55;
        img[511] = 0xaa;
        let base = (1 << 20) + 0x8000;
        let ufs = probe::ufs::sample::image("");
        img[base..base + ufs.len()].copy_from_slice(&ufs);
        let h2 = probe::hammer2::sample::image();
        let d = base + 1152 * 1024;
        img[d..d + h2.len()].copy_from_slice(&h2);
        img
    }

    const LABEL64: &str = "# /dev/vbd0s1:\ndiskid: 4214edb6-d687-11f1-a493-010000000000\npartitions data base: 0x000000008000\ndisplay block size: 1024\n\n16 partitions:\n#          size     offset    fstype   fsuuid\n  a:        128          0    4.2BSD\n  b:       1024        128      swap\n  d:       2048       1152   HAMMER2\n  e:          8 18014398509481983    4.2BSD\n";

    fn dfly_sys(t: &crate::testutil::Tree, runner: crate::sys::FakeRunner) -> Sys {
        t.file("/dev/vbd0", dfly_disk());
        t.file("/etc/fstab", "vbd0s1d@ROOT\t/\thammer2\trw\t1\t1\n/dev/vbd0s1a\t/boot\tufs\trw\t2\t2\n/dev/vbd0s1b\tnone\tswap\tsw\t0\t0\n");
        t.file("/boot/loader.conf", "autoboot_delay=\"3\"\n");
        let runner = runner
            .with("hostname", "dfly6\n")
            .with("sysctl -n kern.disks", "cd0 vbd0 md0 vn1\n")
            .with(
                "diskinfo /dev/vbd0",
                "/dev/vbd0        blksize=512  offset=0x000000000000 size=0x000000800000 8.00 MB\n",
            )
            .with(
                "mount -p",
                "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\ndevfs\t/dev\tdevfs\trw,nosymfollow\t0 0\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n",
            )
            .with("disklabel64 -r vbd0s1", LABEL64)
            .with(
                "swapctl -l",
                "Device          512-blocks     Used    Avail Capacity  Priority\n/dev/vbd0s1b       2048        0     2048     0%    0\n",
            );
        Sys::new(t.root(), Box::new(runner), true)
    }

    /// `DragonFly`'s whole report off a disk image and its tools' answers:
    /// the disk (CD, memory and vnode disks left out), the slice, the
    /// disklabel64's partitions found inside it at the label's data base
    /// with their contents, UFS's newfs from dumpfs -m, HAMMER2's PFS names
    /// from where it's mounted, the mounts, fstab and swap tied to their
    /// partitions, and the label's text kept for load.
    #[test]
    fn report_of_a_dragonfly_disk() {
        let t = crate::testutil::Tree::new("dfly-report");
        // / answers df (RT10m); /boot doesn't, and devfs isn't asked.
        let df_root = format!("df -Pk {}", t.root().join("").display());
        let runner = crate::sys::FakeRunner::default()
            .with(
                &df_root,
                "Filesystem   1024-blocks Used Available Capacity Mounted on\nvbd0s1d@ROOT 1000 400 500 45% /\n",
            )
            .with(
                "dumpfs -m /dev/vbd0s1a",
                "# newfs command for /dev/vbd0s1a (/dev/vbd0s1a)\nnewfs -b 32768 -f 4096 -m 8 -o time -s 256 /dev/vbd0s1a\n",
            )
            .with(
                "hammer2 pfs-list /",
                "Type        ClusterId (pfs_clid)                 Label\nMASTER      9a6ba7c6-d687-11f1-a493-010000000000 LOCAL\nMASTER      9a6ba7c6-d687-11f1-a493-010000000001 ROOT\n",
            );
        let calls = runner.calls.clone();
        let sys = dfly_sys(&t, runner);
        let v = report(&sys, Family::DragonFly, None, "2026-12-04T00:00:00Z");
        let at = |p: &[&str]| v.at(p).cloned();
        let s = |p: &[&str]| at(p).and_then(|x| x.as_str().map(str::to_string));
        let u = |p: &[&str]| at(p).and_then(|x| x.as_u64());
        assert_eq!(s(&["host", "hostname"]).as_deref(), Some("dfly6"));
        assert_eq!(s(&["firmware", "mode"]).as_deref(), Some("bios"));
        assert_eq!(s(&["boot", "loader", "name"]).as_deref(), Some("dragonfly"));
        assert_eq!(
            s(&["boot", "loader_conf"]).as_deref(),
            Some("autoboot_delay=\"3\"\n")
        );
        let disks = at(&["storage", "disks"]).unwrap();
        assert_eq!(disks.as_array().map(Vec::len), Some(1), "{disks:?}");
        assert_eq!(
            s(&["storage", "disks", "0", "name"]).as_deref(),
            Some("vbd0")
        );
        assert_eq!(u(&["storage", "disks", "0", "size_bytes"]), Some(8 << 20));
        // The slice, and the label's text as disklabel64 -r printed it.
        assert_eq!(
            s(&["storage", "disks", "0", "partitions", "0", "name"]).as_deref(),
            Some("vbd0s1")
        );
        assert_eq!(
            u(&["storage", "disks", "0", "disklabels64", "0", "slice"]),
            Some(1)
        );
        assert_eq!(
            s(&["storage", "disks", "0", "disklabels64", "0", "text"]).as_deref(),
            Some(LABEL64)
        );
        // The label's partitions: a, b and d; e, whose offset is past 64
        // bits once in bytes, is warned of and left out.
        let lp = |i: &str, k: &str| at(&["storage", "disks", "0", "label_partitions", i, k]);
        let names: Vec<String> = at(&["storage", "disks", "0", "label_partitions"])
            .and_then(|a| a.as_array().cloned())
            .unwrap()
            .iter()
            .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        assert_eq!(names, ["vbd0s1a", "vbd0s1b", "vbd0s1d"]);
        assert!(
            sys.warnings()
                .iter()
                .any(|w| w.contains("vbd0s1e") && w.contains("64 bits")),
            "{:?}",
            sys.warnings()
        );
        let base = (1u64 << 20) + 0x8000;
        assert_eq!(lp("0", "start_bytes").and_then(|x| x.as_u64()), Some(base));
        assert_eq!(
            lp("0", "size_bytes").and_then(|x| x.as_u64()),
            Some(128 * 1024)
        );
        assert_eq!(lp("0", "slice").and_then(|x| x.as_u64()), Some(1));
        assert_eq!(
            lp("0", "content")
                .and_then(|c| c.get("type").and_then(Value::as_str).map(str::to_string))
                .as_deref(),
            Some("ufs")
        );
        assert_eq!(
            lp("0", "newfs")
                .and_then(|x| x.as_str().map(str::to_string))
                .as_deref(),
            Some("newfs -b 32768 -f 4096 -m 8 -o time -s 256 DEVICE")
        );
        assert_eq!(
            lp("0", "mounted_at"),
            Some(Value::Arr(vec!["/boot".into()]))
        );
        assert_eq!(
            lp("1", "fstype")
                .and_then(|x| x.as_str().map(str::to_string))
                .as_deref(),
            Some("swap")
        );
        assert_eq!(
            lp("1", "start_bytes").and_then(|x| x.as_u64()),
            Some(base + 128 * 1024)
        );
        assert_eq!(
            lp("2", "start_bytes").and_then(|x| x.as_u64()),
            Some(base + 1152 * 1024)
        );
        assert_eq!(
            lp("2", "content")
                .and_then(|c| c.get("type").and_then(Value::as_str).map(str::to_string))
                .as_deref(),
            Some("hammer2")
        );
        assert_eq!(
            lp("2", "pfs"),
            Some(Value::Arr(vec!["LOCAL".into(), "ROOT".into()]))
        );
        assert_eq!(lp("2", "mounted_at"), Some(Value::Arr(vec!["/".into()])));
        // Mounts, fstab and swap name their partitions (a PFS by its own).
        assert_eq!(
            s(&["storage", "mounts", "0", "device"]).as_deref(),
            Some("vbd0s1d")
        );
        assert_eq!(at(&["storage", "mounts", "1", "device"]), Some(Value::Null));
        // The mounts' figures (RT10m).
        assert_eq!(u(&["storage", "mounts", "0", "size_bytes"]), Some(1000 * 1024));
        assert_eq!(u(&["storage", "mounts", "0", "used_bytes"]), Some(400 * 1024));
        assert_eq!(u(&["storage", "mounts", "0", "available_bytes"]), Some(500 * 1024));
        assert_eq!(at(&["storage", "mounts", "1", "size_bytes"]), None);
        assert_eq!(at(&["storage", "mounts", "2", "used_bytes"]), None);
        let calls = calls.borrow();
        assert!(calls.iter().any(|c| c.starts_with("df -Pk") && c.ends_with("/boot")), "{calls:?}");
        assert!(!calls.iter().any(|c| c.starts_with("df") && c.ends_with("/dev")), "{calls:?}");
        assert_eq!(
            s(&["storage", "mounts", "2", "device"]).as_deref(),
            Some("vbd0s1a")
        );
        assert_eq!(
            s(&["storage", "swaps", "0", "device"]).as_deref(),
            Some("vbd0s1b")
        );
        assert_eq!(
            u(&["storage", "swaps", "0", "size_bytes"]),
            Some(2048 * 512)
        );
        assert_eq!(
            at(&["storage", "fstab"]).and_then(|f| f.as_array().map(Vec::len)),
            Some(3)
        );
        assert!(at(&["storage", "disks", "0", "boot_code"]).is_some());
    }

    /// Without the root's privilege, or without its tools' answers, the
    /// report says less but still frames a dump: no disk it can't read, no
    /// PFS names or newfs it wasn't told, no fstab it can't read.
    #[test]
    fn report_says_less_without_its_tools() {
        let t = crate::testutil::Tree::new("dfly-report-less");
        let sys = dfly_sys(&t, crate::sys::FakeRunner::default());
        let v = report(&sys, Family::DragonFly, None, "x");
        let lp = |i: &str, k: &str| {
            v.at(&["storage", "disks", "0", "label_partitions", i, k])
                .cloned()
        };
        assert!(lp("0", "content").is_some());
        assert!(lp("0", "newfs").is_none());
        assert!(lp("2", "pfs").is_some_and(|p| p == Value::Arr(Vec::new())));
        // Not privileged: the disk can't be opened, and is said so.
        let t2 = crate::testutil::Tree::new("dfly-report-unpriv");
        t2.file("/dev/vbd0", dfly_disk());
        let sys = Sys::new(
            t2.root(),
            Box::new(
                crate::sys::FakeRunner::default()
                    .with("sysctl -n kern.disks", "vbd0\n")
                    .with(
                        "diskinfo /dev/vbd0",
                        "/dev/vbd0 blksize=512 offset=0x0 size=0x800000\n",
                    ),
            ),
            false,
        );
        let v = report(&sys, Family::DragonFly, None, "x");
        assert_eq!(
            v.at(&["storage", "disks"])
                .and_then(|d| d.as_array().map(Vec::len)),
            Some(0)
        );
        assert_eq!(v.at(&["storage", "fstab"]), Some(&Value::Null));
        assert!(
            sys.warnings()
                .iter()
                .any(|w| w == "/dev/vbd0: can't read the disk"),
            "{:?}",
            sys.warnings()
        );
    }
}
