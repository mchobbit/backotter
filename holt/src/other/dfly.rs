//! `DragonFly`'s report: disks from kern.disks and diskinfo, the MBR or GPT, each
//! `DragonFly` slice's disklabel64 (disklabel64 -r's text, kept for load's
//! disklabel64 -R), UFS (/boot) with dumpfs -m's newfs, HAMMER2 with its
//! PFS names, and the boot code.

use super::{Family, Found, RawDisk, found_json, open, read_disk};
use crate::bytes::{ByteSource, FileSource, OffsetSource};
use crate::json::{Obj, Value};
use crate::load::codes::{Problem, ProblemCode};
use crate::load::commands::{Builder, Cmd};
use crate::load::layout::Layout;
use crate::load::{RUN_DIR, shell_quote};
use crate::mounts;
use crate::parttable::Table;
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

/// The name of the slice for partition N of DISK's table: an MBR's s1 to s4
/// by its slot, a GPT's s0 on by its entry (N from 1), as the kernel's
/// `gptinit` has them.
pub fn slice_name(disk: &str, n: u32, gpt: bool) -> String {
    format!("{disk}s{}", slice_number(n, gpt))
}

/// The number in `slice_name`.
fn slice_number(n: u32, gpt: bool) -> u32 {
    if gpt { n.saturating_sub(1) } else { n }
}

pub(crate) fn is_gpt(table: &Table) -> bool {
    matches!(table, Table::Gpt { .. })
}

/// Whether SLICE, of TABLE, is one that may have a disklabel64: an MBR's of
/// `DragonFly`'s type; any of a GPT's, as the kernel looks there whatever its
/// type is (gpt(8) puts one on a "`DragonFly` Label32").
pub(crate) fn takes_label64(slice: &Found, table: Option<&Table>) -> bool {
    table.is_some_and(is_gpt) || slice.field("type") == Some("0x6c")
}

/// Whether this system started by UEFI: the kernel has the firmware's memory
/// map then, and by BIOS the sysctl is there but prints nothing.  None: no
/// answer.
pub(crate) fn by_uefi(sys: &Sys) -> Option<bool> {
    let map = sys.run("sysctl", &["-n", EFI_MAP])?;
    Some(!map.trim().is_empty())
}

const EFI_MAP: &str = "machdep.efi_map";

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

/// `resolve`, by devfs's other names too (`MORE_NAMES`): device nodes of
/// their own, with the device number of the partition they are.
pub(crate) fn resolve_node(sys: &Sys, spec: &str, names: &[String]) -> Option<String> {
    if let Some(name) = resolve(spec, names) {
        return Some(name);
    }
    let device = device_of(spec);
    if !MORE_NAMES.iter().any(|dir| device.starts_with(dir)) {
        return None;
    }
    let want = number(sys, device)?;
    let mut names = names.iter();
    names.find(|n| number(sys, n) == Some(want)).cloned()
}

/// The device number of /dev/N.
fn number(sys: &Sys, n: &str) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(sys.p(&format!("/dev/{n}"))).ok()?;
    Some(m.rdev()).filter(|&r| r != 0)
}

/// The minor number in the device number R: all but its second byte.
fn minor(r: u64) -> u64 {
    r & 0xffff_00ff
}

/// The devices that a mount's or swap's SPEC is on, each with /dev/: a
/// HAMMER2's volumes (/dev/da1s1d:/dev/da2s1d@DATA), and for a volume of the
/// device mapper, by whatever name, that and all that is under it.  None:
/// the volume's can't be told.
pub(crate) fn devices(sys: &Sys, spec: &str, hammer2: bool) -> Option<Vec<String>> {
    let volumes: Vec<String> = sys
        .list("/dev/mapper")
        .iter()
        .filter(|n| *n != "control")
        .map(|n| format!("mapper/{n}"))
        .collect();
    let own: Vec<&str> = if hammer2 {
        spec.split('@')
            .next()
            .unwrap_or_default()
            .split(':')
            .collect()
    } else {
        vec![spec]
    };
    let mut out = Vec::new();
    for dev in own {
        let n = dev.strip_prefix("/dev/").unwrap_or(dev);
        let its = number(sys, n);
        let volume = volumes
            .iter()
            .find(|v| *v == n || (its.is_some() && number(sys, v) == its));
        let named = n.starts_with("mapper/").then_some(n);
        if let Some(v) = volume.map(String::as_str).or(named) {
            below(sys, v, &volumes, &mut out)?;
        } else {
            out.push(dev.to_string());
        }
    }
    Some(out)
}

/// Puts the device mapper's volume V, of VOLUMES, and the devices under it
/// in OUT, through stacked ones.  `dmsetup deps` has their minor numbers, but
/// 0 for each major one (6.4.2), and da1, vbd1 and mapper's second volume
/// all have the same minor.  So the one that `dmsetup table` names is it, and
/// where that has the number only (LVM's), each device with it may be.
fn below(sys: &Sys, v: &str, volumes: &[String], out: &mut Vec<String>) -> Option<()> {
    let path = format!("/dev/{v}");
    if out.contains(&path) {
        return Some(());
    }
    out.push(path.clone());
    let deps = parse_deps(&sys.ask("dmsetup", &["deps", &path])?)?;
    let table = sys.ask("dmsetup", &["table", &path])?;
    let named: Vec<String> = table
        .split_whitespace()
        .filter_map(|w| w.strip_prefix("/dev/").map(str::to_string))
        .collect();
    let disks = super::sysctl_disks(sys, "kern.disks");
    let on_disk = |n: &String| disks.split_whitespace().any(|d| is_on(n, d));
    let every = sys.list("/dev").into_iter().filter(on_disk);
    // (Vinum's volumes aren't in kern.disks.)
    let vinum = sys.list("/dev/vinum/vol").into_iter();
    let every = every.chain(vinum.map(|n| format!("vinum/vol/{n}")));
    let every: Vec<String> = every.chain(volumes.to_vec()).collect();
    for m in deps {
        let with = |names: &[String]| -> Vec<String> {
            let has = |n: &&String| number(sys, n).map(minor) == Some(m);
            names.iter().filter(has).cloned().collect()
        };
        let mut at = with(&named);
        if at.is_empty() {
            at = with(&every);
        }
        if at.is_empty() {
            return None;
        }
        for n in at {
            if volumes.contains(&n) {
                below(sys, &n, volumes, out)?;
            } else {
                out.push(format!("/dev/{n}"));
            }
        }
    }
    Some(())
}

/// The minor numbers in `dmsetup deps`'s answer, "2 dependencies	: (0,
/// 504430607) (0, 131091)": as many as it says, and at least one.
fn parse_deps(text: &str) -> Option<Vec<u64>> {
    let (count, list) = text.split_once(':')?;
    let count: usize = count.split_whitespace().next()?.parse().ok()?;
    let minor = |d: &str| d.split(')').next()?.split_once(',')?.1.trim().parse().ok();
    let all: Option<Vec<u64>> = list.split('(').skip(1).map(minor).collect();
    all.filter(|a| !a.is_empty() && a.len() == count)
}

/// The drivers of `DragonFly`'s disks, by the names in kern.disks.
pub(crate) const DISK_DRIVERS: [&str; 13] = [
    "ad", "da", "nvme", "vbd", "vkd", "mmcsd", "aacd", "amrd", "idad", "ipsd", "mfid", "mlxd",
    "twed",
];

/// The directories of /dev with more names for its disks' partitions.
const MORE_NAMES: [&str; 6] = [
    "serno/",
    "part-by-uuid/",
    "part-by-label/",
    "slice-by-uuid/",
    "slice-by-label/",
    "mapper/",
];

/// What was in use on a device NAME that a restore doesn't make again, or
/// makes but doesn't mount.
#[derive(Debug, PartialEq)]
struct Lost {
    name: String,
    /// The mount points and their types; none for swap.
    at: Vec<(String, String)>,
    why: Why,
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Why {
    /// Mounted, so its files are in the backup, but from no partition of the
    /// dump: a label or table bko-holt doesn't read, a whole disk, a volume.
    NoPartition,
    /// Mounted from a partition of the dump, but where no line of fstab
    /// mounts it, and load goes by those.
    NoLine,
    /// Mounted from a partition of the dump, but where fstab's line names
    /// another PFS of that HAMMER2.
    OtherPfs,
    /// Mounted from an image file, memory or a FUSE program.
    Image,
    /// Swap, on no partition of the dump.
    Swap,
    /// A line of fstab's alone, for no partition of the dump.
    LineOnly,
}

impl Why {
    /// Whether load refuses the layout for it.
    fn refused(self) -> bool {
        matches!(self, Self::NoPartition | Self::NoLine | Self::OtherPfs)
    }
}

impl Lost {
    /// "/boot (ufs) and /data (ufs)"
    fn places(&self) -> String {
        let at: Vec<String> = self.at.iter().map(|(p, t)| format!("{p} ({t})")).collect();
        at.join(" and ")
    }

    /// "vbd1: /boot (ufs) was mounted from it"; WAS: in the past.
    fn mounted(&self, was: bool) -> String {
        let verb = match (was, self.at.len()) {
            (true, 0 | 1) => "was",
            (true, _) => "were",
            (false, 0 | 1) => "is",
            (false, _) => "are",
        };
        format!("{}: {} {verb} mounted from it", self.name, self.places())
    }
}

/// Whether the device N is DISK or a partition of it (vbd0s1a, vbd0).
fn is_on(n: &str, disk: &str) -> bool {
    n.strip_prefix(disk)
        .is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_digit()))
}

/// Of dump or layout V, a `DragonFly` system's: what was in use, but isn't
/// made again and mounted by a restore.  Not a CD, a `noauto` line, or one
/// for a disk that isn't attached.
fn lost(v: &Value) -> Vec<Lost> {
    let mut out: Vec<Lost> = Vec::new();
    if Family::of_layout(v) != Some(Family::DragonFly) {
        return out;
    }
    let list = |k: &str| v.arr_at(&["storage", k]).iter();
    let disk = |n: &str| list("disks").any(|d| d.get_str("name") == Some(n));
    let here = |n: &str| {
        let mut names = list("disks").filter_map(|d| d.get_str("name"));
        names.any(|d| is_on(n, d))
    };
    // The partition that E's KEY names: a whole disk is none, as load makes
    // no filesystem on one.
    let part = |e: &'_ Value, key: &str| {
        let d = e.get_str(key).filter(|d| !disk(d));
        d.map(str::to_string)
    };
    // vbd1s1d of a HAMMER2's /dev/vbd1s1d@DATA; all of @DATA.
    let bare = |spec: &str, ty: &str| {
        let s = spec.strip_prefix("/dev/").unwrap_or(spec);
        let dev = s.split('@').next();
        let dev = dev.filter(|d| ty == "hammer2" && !d.is_empty());
        dev.unwrap_or(s).to_string()
    };
    let fuse = |ty: &str| ty == "fuse" || ty.starts_with("fuse.");
    let image = |n: &str| {
        ["vn", "md"].iter().any(|p| {
            n.strip_prefix(p)
                .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
        })
    };
    let files =
        |ty: &str| crate::load::unrecognised::needs_fs(ty) && !matches!(ty, "cd9660" | "udf");
    let mut add = |name: String, why: Why, at: Option<(&str, &str)>| {
        let at = at.map(|(p, t)| (p.to_string(), t.to_string()));
        match out.iter_mut().find(|l| l.name == name && l.why == why) {
            Some(l) => l.at.extend(at),
            None => out.push(Lost {
                name,
                at: at.into_iter().collect(),
                why,
            }),
        }
    };
    let mut gone: Vec<String> = Vec::new();
    for m in list("mounts") {
        let (Some(at), Some(ty)) = (m.get_str("target"), m.get_str("fstype")) else {
            continue;
        };
        if !files(ty) {
            continue;
        }
        let (name, why) = if let Some(d) = part(m, "device") {
            let end = |p: &str| p.trim_end_matches('/').to_string();
            let lines: Vec<&Value> = list("fstab")
                .filter(|e| {
                    e.get_str("resolves_to") == Some(&d)
                        && e.get_str("file").is_some_and(|f| end(f) == end(at))
                })
                .collect();
            let own = pfs(m.get_str("source").unwrap_or_default());
            let same =
                |e: &&Value| ty != "hammer2" || pfs(e.get_str("spec").unwrap_or_default()) == own;
            if lines.iter().any(same) {
                continue;
            }
            let why = if lines.is_empty() {
                Why::NoLine
            } else {
                Why::OtherPfs
            };
            (d, why)
        } else {
            let n = bare(m.get_str("source").unwrap_or_default(), ty);
            let why = if image(&n) || fuse(ty) {
                Why::Image
            } else {
                Why::NoPartition
            };
            gone.push(at.to_string());
            (n, why)
        };
        add(name, why, Some((at, ty)));
    }
    let mut swaps: Vec<String> = Vec::new();
    for e in list("swaps").filter(|e| part(e, "device").is_none()) {
        let file = e.get_str("file").unwrap_or_default();
        let n = bare(file, "swap");
        // (Not a file's.)
        if (file.starts_with("/dev/") || disk(&n)) && !image(&n) {
            swaps.push(n);
        }
    }
    for e in list("fstab").filter(|e| part(e, "resolves_to").is_none()) {
        let (file, ty) = (e.get_str("file"), e.get_str("type").unwrap_or_default());
        let n = bare(e.get_str("spec").unwrap_or_default(), ty);
        let noauto = e
            .get_str("options")
            .is_some_and(|o| o.split(',').any(|o| o == "noauto"));
        if !here(&n) || noauto {
            continue;
        }
        if ty == "swap" {
            swaps.push(n);
        } else if let Some(at) = file.filter(|f| files(ty) && !gone.iter().any(|g| g == f)) {
            add(n, Why::LineOnly, Some((at, ty)));
        }
    }
    for n in swaps {
        add(n, Why::Swap, None);
    }
    out
}

/// The PFS that a HAMMER2's SPEC names, or that the kernel takes where it
/// names none, by the partition's letter (hammer2_vfsops.c).
fn pfs(spec: &str) -> &str {
    let (dev, label) = spec.split_once('@').unwrap_or((spec, ""));
    match (label, dev.chars().last()) {
        ("", Some('a')) => "BOOT",
        ("", Some('d')) => "ROOT",
        ("", _) => "DATA",
        _ => label,
    }
}

/// The disk of V that the device N is, or is on (mapper/bk-old, not
/// mapper/bk); none for a HAMMER2's several (vbd1s1d:/dev/vbd2s1d), which one
/// disk left out wouldn't settle.
fn disk_of<'a>(v: &'a Value, n: &str) -> Option<&'a str> {
    let disks = v.arr_at(&["storage", "disks"]).iter();
    let names = disks.filter_map(|d| d.get_str("name"));
    let on = names.filter(|d| is_on(n, d) && !n.contains(':'));
    on.max_by_key(|d| d.len())
}

/// Whether the disk N of L may be left out.
fn may_leave(l: &Layout, n: &str) -> bool {
    matches!(crate::load::unmakeable::leave_out(l, n), Some(Ok(_)))
}

/// Whether the disk N of L has something mounted that load refuses L for.
pub(crate) fn has_refused(l: &Layout, n: &str) -> bool {
    let mut lost = lost(&l.v).into_iter().filter(|x| x.why.refused());
    lost.any(|x| disk_of(&l.v, &x.name) == Some(n))
}

/// `dump`'s warnings of what is in use in the report V as load refuses V for
/// it (`layout_problems`).
pub(crate) fn dump_warnings(v: &Value) -> Vec<String> {
    let mbrs = v
        .arr_at(&["storage", "disks"])
        .iter()
        .filter(|d| Family::of_layout(v) == Some(Family::DragonFly) && uses_mbr(d))
        .map(|d| {
            format!(
                "{}: {USES_MBR}: bko-holt load refuses this layout; make that entry the first with a partitioning tool, or detach the disk if nothing on it is wanted, then dump and back up again",
                d.get_str("name").unwrap_or_default()
            )
        });
    let of_mbr = |n: &str| {
        let mut d = v.arr_at(&["storage", "disks"]).iter();
        d.any(|d| uses_mbr(d) && d.get_str("name").is_some_and(|d| is_on(n, d)))
    };
    let lost = lost(v);
    let layout = Layout::from_json(v.clone()).ok();
    let lost = lost
        .iter()
        .filter(|l| l.why.refused() && !of_mbr(&l.name))
        .map(|l| {
            let what = l.mounted(false);
            let unmount = "; if it is the backup drive, unmount it for the dump";
            let leave = match disk_of(v, &l.name) {
                Some(d) if layout.as_ref().is_some_and(|x| may_leave(x, d)) => format!(
                    "{unmount}, or leave it out at the restore (bko-holt load --leave-out-disk {d})"
                ),
                // (A volume that is no disk of the dump.)
                None if l.at.iter().all(|(p, _)| p != "/") => unmount.to_string(),
                _ => String::new(),
            };
            if l.why == Why::NoPartition {
                return format!(
                    "{what}, but it is no partition that bko-holt can make again: bko-holt load refuses this layout; move its files to a partition bko-holt finds, or unmount it if they aren't wanted, then dump and back up again{leave}"
                );
            }
            if l.why == Why::OtherPfs {
                return format!(
                    "{what}, but the line of /etc/fstab for that place names another PFS of it, so a restore would put its files into that one: bko-holt load refuses this layout; make the line name the PFS that is mounted, or mount the one it names, then dump and back up again{leave}"
                );
            }
            let todo = if l.at.iter().all(|(_, t)| t == "msdos") {
                "unmount it (dump keeps an unmounted EFI system partition whole), or give it a line there"
            } else {
                "give it a line there, or unmount it if its files aren't wanted"
            };
            format!(
                "{what}, but no line of /etc/fstab mounts it there, so a restore would make it again empty and put its files into the filesystem above: bko-holt load refuses this layout; {todo}, then dump and back up again{leave}"
            )
        });
    mbrs.chain(lost).collect()
}

/// `dump`'s other warnings of what the report V has in use, and load's notes
/// (WAS) of it: no file is lost by those.
fn lost_notes(v: &Value, was: bool) -> Vec<String> {
    lost(v)
        .iter()
        .filter_map(|l| match l.why {
            Why::NoPartition | Why::NoLine | Why::OtherPfs => None,
            Why::Image => Some(format!(
                "{}, the device of an image file, of memory or of a FUSE program: a restore makes nothing of what is behind it, a disk's partition perhaps, and puts its files into the filesystem above",
                l.mounted(was)
            )),
            Why::Swap => Some(format!(
                "{}: the system swap{} on it, but it is no partition that bko-holt can make again: a restore makes no such swap, and a line of fstab's for it stays",
                l.name,
                if was { "ped" } else { "s" }
            )),
            // (The mount stage has its own note.)
            Why::LineOnly => (!was).then(|| {
                format!(
                    "{}: fstab mounts {} from it, but bko-holt found no such partition: a restore won't make it",
                    l.name,
                    l.places()
                )
            }),
        })
        .collect()
}

/// The FAT filesystems that were mounted, and from where: 6.4.2's kernel
/// often gives zeros for some of a file's data there (a third of the reads
/// after a mount, of a 42 KB file; the slice itself reads right), and so the
/// backup may have them.
fn mounted_fats(v: &Value) -> Vec<(String, String)> {
    let mounts = v.arr_at(&["storage", "mounts"]).iter();
    mounts
        .filter(|m| m.get_str("fstype") == Some("msdos"))
        .filter_map(|m| Some((m.get_str("target")?.into(), m.get_str("device")?.into())))
        .collect()
}

/// The plan's problems with a `DragonFly` dump L: a filesystem that was
/// mounted, but that a restore wouldn't make again and mount, so that its
/// files, which the backup has, would go into the filesystem above; and a
/// disk that wasn't read right (`unread`).  Not of a disk that
/// --leave-out-disk leaves out (OUT).
pub fn layout_problems(l: &Layout, out: &[&str]) -> Vec<Problem> {
    // DECISION(dfly-lost-mount): what was mounted, and load wouldn't make again and mount, is
    // refused, by hand or by fstab, and so is a HAMMER2 PFS where fstab names another; not an image
    // file's or a FUSE mount, which the plan notes, nor a CD, swap or what only fstab names.
    // Alternative: mount what was mounted by hand, too, for the restore. Default, not asked.
    // DECISION(dfly-gpt-old-dump): a DragonFly dump of a GPT disk by an older bko-holt (its slices
    // numbered from 1, no disklabel64) is refused, unless that disk is left out. Alternative: number
    // them anew; the disklabel64, and so / most often, would still be missing. Default, not asked.
    // DECISION(dfly-gpt-late-pmbr): a disk with a GPT whose MBR has its 0xEE entry in a later slot
    // than the first is refused on DragonFly, whose kernel uses that MBR's partitions.
    // Alternative: read those. Default, not asked.
    let disks = l.arr(&["storage", "disks"]);
    let bad: Vec<(&str, &str)> = disks
        .iter()
        .filter_map(|d| Some((d.get_str("name")?, unread(&l.v, d)?)))
        .filter(|(d, _)| !out.contains(d))
        .collect();
    let problem = |dev: &str, text: String| {
        Problem::new(ProblemCode::LayoutInconsistent, text).with("dev", dev)
    };
    let mut problems: Vec<Problem> = lost(&l.v)
        .iter()
        .filter(|x| x.why.refused())
        .filter(|x| {
            disk_of(&l.v, &x.name)
                .is_none_or(|d| !out.contains(&d) && !bad.iter().any(|(b, _)| *b == d))
        })
        .map(|x| {
            let what = x.mounted(true);
            let why = match x.why {
                Why::NoPartition => "but the dump has no such partition, so it wouldn't be made again, and its files would go into the filesystem above: dump again with this bko-holt, which finds it or says what to do, and back up again",
                Why::OtherPfs => "but the line of the source's /etc/fstab for that place names another PFS of it, so its files would go into that one: make the line name the PFS that was mounted, then dump and back up again",
                _ => "but no line of the source's /etc/fstab mounts it there, so it would be made again empty, and its files would go into the filesystem above: unmount it on the source or give it such a line (dump says more), then dump and back up again",
            };
            let leave = disk_of(&l.v, &x.name).filter(|d| may_leave(l, d));
            let leave = leave.map_or(String::new(), |d| {
                format!(
                    "; or leave its disk out, a backup drive say (--leave-out-disk {d}): the plan then tells where what the backup has of it goes"
                )
            });
            let text = format!("{what}, {why}{leave}; {BY_HAND}");
            problem(&x.name, text)
        })
        .collect();
    problems.extend(bad.iter().map(|(d, why)| {
        let leave = if may_leave(l, d) {
            format!(" if nothing on it is wanted, leave it out (--leave-out-disk {d});")
        } else {
            String::new()
        };
        problem(d, format!("{d}: {why};{leave} {BY_HAND}"))
    }));
    problems
}

const BY_HAND: &str =
    "if the machine is gone, the files are still in the backup and can be restored by hand";

const USES_MBR: &str = "it has a GPT, but its MBR's 0xEE entry isn't the first, so DragonFly uses the partitions of that MBR and not the GPT's, which bko-holt can't restore";

/// Why disk D of dump V, a `DragonFly` system's, can't be restored: its
/// partitions aren't in it as the kernel has them.
pub(crate) fn unread(v: &Value, d: &Value) -> Option<&'static str> {
    if Family::of_layout(v) != Some(Family::DragonFly) {
        return None;
    }
    if uses_mbr(d) {
        return Some(USES_MBR);
    }
    misnumbered(d).then_some("an older bko-holt made this dump, and it couldn't read this disk: the dump has wrong names for the partitions of its GPT, and lacks those of its disklabel64: dump and back up again with this bko-holt")
}

/// Whether D's GPT partitions have the names an older bko-holt gave them, by
/// number (vbd0s1 for the first, the kernel's vbd0s0).
fn misnumbered(d: &Value) -> bool {
    let name = d.get_str("name").unwrap_or_default();
    d.str_at(&["partition_table", "type"]) == Some("gpt")
        && d.arr_at(&["partitions"]).iter().any(|p| {
            let n = p.get_u64("number").and_then(|n| u32::try_from(n).ok());
            n.is_some_and(|n| p.get_str("name") == Some(&slice_name(name, n, false)))
        })
}

/// Whether the kernel uses the MBR of disk D and not its GPT: it takes a GPT
/// only where the MBR's first entry is the 0xEE one (`mbrinit`).
fn uses_mbr(d: &Value) -> bool {
    let entries = d.arr_at(&["partition_table", "protective_mbr", "entries"]);
    let mut ee = entries.iter().filter(|e| e.get_str("type") == Some("0xee"));
    let first = |e: &Value| e.get_u64("number") == Some(1);
    ee.clone().next().is_some() && !ee.any(first)
}

/// Whether the partition NAME of disk D is a slice with a disklabel64: its
/// partitions are in that, and a filesystem's signature on the slice itself
/// is a leftover.
pub(crate) fn is_labelled(d: &Value, name: &str) -> bool {
    let disk = d.get_str("name").unwrap_or_default();
    d.arr_at(&["disklabels64"]).iter().any(|l| {
        l.get_u64("slice")
            .is_some_and(|n| name == format!("{disk}s{n}"))
    })
}

/// A boot entry of the firmware for a loader on a GPT partition.
#[derive(Debug, PartialEq)]
struct BootEntry {
    label: String,
    /// The partition's GUID, lower case.
    guid: String,
    /// `\EFI\dragonfly\loader.efi`.
    file: String,
}

/// `efibootmgr -v`'s entries of `BootOrder` for a file on a GPT partition, in
/// that order: " Boot0007* NAME HD(1,GPT,GUID,0x800,0x40000)/File(\EFI\...)".
fn boot_entries(text: &str) -> Vec<BootEntry> {
    let entry = |l: &str| {
        let l = l.trim_start_matches(['+', ' ']).strip_prefix("Boot")?;
        let (number, rest) = l.split_at_checked(4)?;
        number
            .chars()
            .all(|c| c.is_ascii_hexdigit())
            .then_some(())?;
        // (Not an inactive one, which has no star.)
        let (label, path) = rest.strip_prefix("* ")?.rsplit_once(" HD(")?;
        let (hd, file) = path.trim_end().split_once(")/File(")?;
        let mut hd = hd.split(',').skip(1);
        (hd.next()? == "GPT").then_some(())?;
        Some(BootEntry {
            label: label.to_string(),
            guid: hd.next()?.to_ascii_lowercase(),
            file: file.strip_suffix(')')?.to_string(),
        })
    };
    text.lines()
        .take_while(|l| !l.starts_with("Unreferenced"))
        .filter_map(entry)
        .collect()
}

impl Builder<'_> {
    /// The firmware's boot entries for the loaders on a restored ESP, as the
    /// source had them, but for the fallback path's, which needs none.  A
    /// rescue system started by BIOS can't make them: a warning says how to
    /// later.  And a warning of names by a disk's serial number, which
    /// another disk doesn't have.
    pub(crate) fn dfly_boot(&mut self) -> Vec<Cmd> {
        self.dfly_serial_names();
        for (at, dev) in mounted_fats(&self.layout.v) {
            self.notes.push(format!(
                "WARNING: {at} ({dev}) was a mounted FAT filesystem, whose files DragonFly often misreads (zeros for some of their data), so the backup may have damaged ones: check them after the restore (an EFI/BOOT/BOOTX64.EFI against /boot/boot1.efi)"
            ));
        }
        self.notes.extend(lost_notes(&self.layout.v, true));
        self.dfly_no_entries();
        let entries = boot_entries(
            self.layout
                .str_at(&["boot", "efibootmgr"])
                .unwrap_or_default(),
        );
        let mut out = Vec::new();
        // Each new one goes first in BootOrder.
        for e in entries.iter().rev() {
            let path = e.file.replace('\\', "/");
            if path.to_ascii_uppercase().starts_with("/EFI/BOOT/") || !path.starts_with('/') {
                continue;
            }
            let Some(p) = self.layout.disks.iter().flat_map(|d| &d.parts).find(|p| {
                p.uuid
                    .as_deref()
                    .is_some_and(|u| u.eq_ignore_ascii_case(&e.guid))
            }) else {
                continue;
            };
            let Some(node) = self.names.dev(&p.name) else {
                continue;
            };
            let what = format!("the boot entry {:?} ({})", e.label, e.file);
            if self.opts.no_nvram {
                self.notes
                    .push(format!("--no-nvram: {what} isn't made in the firmware"));
                continue;
            }
            out.push(
                boot_entry_cmd(e, &path, &node)
                    .why(format!("{what} in the firmware, as the source's"))
                    .may_lack(&["efibootmgr", "kldload"])
                    .warns(),
            );
        }
        out
    }

    /// The note of a UEFI source whose boot entries dump couldn't read.
    fn dfly_no_entries(&mut self) {
        let boot = |k: &str| self.layout.v.at(&["boot", k]);
        let fallback = boot("efi_fallback").and_then(Value::as_bool);
        if self.layout.str_at(&["firmware", "mode"]) != Some("uefi")
            || boot("efibootmgr").is_some()
            || fallback == Some(true)
        {
            return;
        }
        self.notes.push(if fallback.is_none() {
            "the dump has none of the firmware's boot entries, so none is made: an EFI system partition with EFI/BOOT/BOOTX64.EFI, as DragonFly's installer makes it, needs none".into()
        } else {
            format!(
                "WARNING: the dump has none of the firmware's boot entries, and the source has no {}: on another machine, or if its entry is gone, the restored system starts only once you make an entry for its loader (kldload efirt; efibootmgr -a -c -l FILE -L NAME, FILE on the mounted EFI system partition)",
                crate::arch::X86_64.fallback
            )
        });
    }

    /// The warning of fstab's and loader.conf's /dev/serno/ names.
    fn dfly_serial_names(&mut self) {
        let by_serial = |t: &str| t.contains("serno/");
        let fstab = self.layout.arr(&["storage", "fstab"]);
        let fstab = fstab
            .iter()
            .any(|e| e.get_str("spec").is_some_and(by_serial));
        let conf = self
            .layout
            .str_at(&["boot", "loader_conf"])
            .is_some_and(by_serial);
        let files = match (fstab, conf) {
            (true, true) => "/etc/fstab and /boot/loader.conf name",
            (true, false) => "/etc/fstab names",
            (false, true) => "/boot/loader.conf names",
            (false, false) => return,
        };
        let t = &self.opts.target;
        self.notes.push(format!(
            "WARNING: the source's {files} a disk by its serial number (serno/...), which another disk doesn't have: unless this restore is onto the source's own disk, the restored system won't find its filesystems until you put the new disk's name there (ls /dev/serno), under {t} before the close stage, or in the loader and single-user mode later"
        ));
    }
}

/// The script that makes a boot entry LABEL for the FILE (PATH with slashes)
/// on the ESP NODE, whose partition GUID is given, unless the firmware has
/// it.  efibootmgr takes the file where it is mounted: MNT, if it isn't yet.
/// What fails is only warned of: the restored system is whole without it.
const BOOT_ENTRY: &str = r#"node=$1 path=$2 label=$3 guid=$4 file=$5 mnt=$6 later=$7
no() { echo "warning: $1, so the firmware has no boot entry $later" >&2; exit 0; }
[ -n "$(sysctl -n machdep.efi_map | tr -d '[:space:]')" ] || no 'this rescue system was started by BIOS'
kldload -n efirt
have=$(efibootmgr -v) || no 'efibootmgr failed'
! printf '%s\n' "$have" | grep -iF "$guid" | grep -qiF "File($file)" || exit 0
at=$(mount -p | awk -v d="$node" '$1 == d { print $2; exit }') made=
if [ -z "$at" ]; then
  mkdir -p "$mnt" && mount -t msdos -o ro "$node" "$mnt" || no 'its ESP could not be mounted'
  at=$mnt made=1
fi
efibootmgr -a -c -l "$at$path" -L "$label" >/dev/null; s=$?
[ -z "$made" ] || umount "$at"
[ $s = 0 ] || no 'efibootmgr failed'"#;

/// `BOOT_ENTRY`'s step for E, whose file is PATH on the ESP NODE.
fn boot_entry_cmd(e: &BootEntry, path: &str, node: &str) -> Cmd {
    let later = format!(
        "{:?}; to make it, once the restored system runs and its ESP is mounted at /mnt: kldload -n efirt; efibootmgr -a -c -l {} -L {}",
        e.label,
        shell_quote(&format!("/mnt{path}")),
        shell_quote(&e.label)
    );
    let mnt = format!("{RUN_DIR}/esp");
    Cmd::script(
        BOOT_ENTRY,
        &[node, path, &e.label, &e.guid, &e.file, &mnt, &later],
    )
}

/// A disk as the report reads it.
struct DiskSeen {
    disk: RawDisk,
    src: FileSource,
    table: Option<Table>,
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
    /// The slice's number in its name.
    slice: u32,
    /// The label as disklabel64 -r prints it.
    text: String,
}

/// A disklabel64's partition, found on its disk.
struct LabelPart {
    /// Its device name (vbd0s1a).
    name: String,
    /// The number in the name of the slice its label is in.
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

/// What the specs of mounts, swap and fstab's lines name.
struct Devices<'a> {
    sys: &'a Sys,
    /// The disks, slices and partitions of the report.
    names: Vec<String>,
    /// The HAMMER2s that are mounted from one of those, by its name.
    hammer2s: Vec<Hammer2>,
}

/// A mounted HAMMER2.
struct Hammer2 {
    device: String,
    /// The names of its PFSs.
    pfs: Vec<String>,
}

impl<'a> Devices<'a> {
    fn new(sys: &'a Sys, names: Vec<String>, mounts: &[mounts::FstabEntry]) -> Self {
        let mut mounted: Vec<_> = mounts.iter().filter(|m| m.vfstype == "hammer2").collect();
        mounted.sort_by(|a, b| a.file.cmp(&b.file));
        let mut hammer2s: Vec<Hammer2> = Vec::new();
        for m in mounted {
            let Some(device) = resolve_node(sys, &m.spec, &names) else {
                continue;
            };
            if hammer2s.iter().all(|h| h.device != device) {
                let pfs = pfs_names(sys, &m.file);
                hammer2s.push(Hammer2 { device, pfs });
            }
        }
        Self {
            sys,
            names,
            hammer2s,
        }
    }

    /// The disk, slice or partition that SPEC names.  @DATA is a PFS of a
    /// mounted HAMMER2, here the only one that has it.
    fn of(&self, spec: &str) -> Option<String> {
        let Some(label) = spec.strip_prefix('@') else {
            return resolve_node(self.sys, spec, &self.names);
        };
        let has_it = |h: &&Hammer2| h.pfs.iter().any(|pfs| pfs == label);
        let mut with = self.hammer2s.iter().filter(has_it);
        let found = with.next()?;
        with.next().is_none().then(|| found.device.clone())
    }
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
    let devices = Devices::new(sys, names, &mounts);
    let mounted: Vec<Mount> = mounts
        .into_iter()
        .map(|entry| Mount {
            device: devices.of(&entry.spec),
            entry,
        })
        .collect();

    // In the order the tools are asked in, and so of the warnings; the report
    // itself has the swaps before fstab.
    let disk_list: Vec<Value> = seen
        .iter()
        .map(|d| disk_json(&devices, d, &mounted))
        .collect();
    let mount_list = mounts_json(sys, &mounted);
    let fstab = fstab_json(&devices);
    let swap_list = swaps_json(fam, &devices);
    let storage = Obj::new()
        .set("disks", disk_list)
        .set("mounts", mount_list)
        .set("swaps", swap_list)
        .set("fstab", fstab);
    warn_in_use(sys, fam, &storage);

    let (firmware, evidence) = firmware(sys, &seen);
    let boot = boot_json(sys, firmware, evidence, &seen);
    super::frame(sys, fam, os, generated, hostname, firmware, storage, boot)
}

/// What is on DISK: its table, slices, disklabel64s and their partitions.
/// None, with a warning, if it can't be opened.  MOUNTS: what is mounted.
fn see_disk(sys: &Sys, disk: RawDisk, mounts: &[mounts::FstabEntry]) -> Option<DiskSeen> {
    // autorewritten
    let Some(src) = open(sys, &disk) else {
        sys.warn(format!("{}: can't read the disk", disk.path));
        return None;
    };
    let name_of = |n, table: &Table| slice_name(&disk.name, n, is_gpt(table));
    let (table, mut slices) = read_disk(&src, &disk, &name_of);
    // (Its slices are others: `dump_warnings`.)
    let as_json = Obj::new().set("partition_table", super::table_json(table.as_ref(), &disk));
    if uses_mbr(&as_json.build()) {
        slices.clear();
    }
    let gpt = table.as_ref().is_some_and(is_gpt);
    let mut labels = Vec::new();
    let mut label_parts = Vec::new();
    for slice in &mut slices {
        // (Most of a GPT's slices have no label, and none is asked for.)
        if !takes_label64(slice, table.as_ref()) || gpt && !may_have_label(&src, slice, mounts) {
            continue;
        }
        let answer = sys.ask("disklabel64", &["-r", &slice.name]);
        // (A file system's signature under a label is a leftover.)
        if answer.is_some() || has_label64(&src, slice) {
            slice.contents.clear();
        }
        let Some(text) = answer else {
            if sys.runs_commands() && may_have_label(&src, slice, mounts) {
                sys.warn(no_label(&slice.name));
            }
            continue;
        };
        let number = slice_number(slice.number, gpt);
        let (base, entries) = parse_disklabel64(&text);
        for entry in entries {
            label_parts.extend(find_label_part(sys, &src, slice, number, base, entry));
        }
        labels.push(Label {
            slice: number,
            text,
        });
    }
    sys.warn_unread(&disk.path, &src);
    Some(DiskSeen {
        disk,
        src,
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
    let inside = inside(src, slice);
    let is_its = |spec: &str| {
        let letter = device_of(spec).strip_prefix(&slice.name);
        letter.is_some_and(|l| l.len() == 1 && l.bytes().all(|b| b.is_ascii_lowercase()))
    };
    // (A GPT's slice may be smaller than that.)
    let mut sectors = 0..LABEL64_SECTORS.min(slice.size / 512);
    sectors.any(|n| inside.read_exact_at(n * 512, 512).is_none())
        || label64_sectors(&inside).next().is_some()
        || mounts.iter().any(|m| is_its(&m.spec))
}

/// Whether SLICE of the disk SRC has a disklabel64.
fn has_label64(src: &dyn ByteSource, slice: &Found) -> bool {
    label64_sectors(&inside(src, slice)).next().is_some()
}

/// SLICE of the disk SRC.
fn inside<'a>(src: &'a dyn ByteSource, slice: &Found) -> OffsetSource<'a> {
    OffsetSource {
        inner: src,
        start: slice.start,
        len: slice.size,
    }
}

/// What a dump without the label of SLICE lacks, and what a restore then does.
fn no_label(slice: &str) -> String {
    format!(
        "`disklabel64 -r {slice}` gives no answer: any partitions in this slice aren't in this dump. bko-holt load makes the slice without them, or refuses the layout if one of them was mounted for this dump. Run that command to see why, and once it answers, dump and back up again"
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

/// The partition ENTRY of the disklabel64 in SLICE, by its name number NUMBER,
/// whose data base is BASE,
/// with what the disk SRC has there.  None, with a warning, if its place in
/// bytes doesn't fit in 64 bits.
fn find_label_part(
    sys: &Sys,
    src: &dyn ByteSource,
    slice: &Found,
    number: u32,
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
        slice: number,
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
fn disk_json(devices: &Devices<'_>, seen: &DiskSeen, mounted: &[Mount]) -> Value {
    // autorewritten
    let slices: Vec<Value> = seen
        .slices
        .iter()
        .map(|s| slice_json(devices, &seen.src, s, mounted_at(mounted, &s.name)))
        .collect();
    let label_parts: Vec<Value> = seen
        .label_parts
        .iter()
        .map(|p| label_part_json(devices, p, mounted_at(mounted, &p.name)))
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

/// The report of SLICE of the disk SRC, mounted at POINTS: an EFI system
/// partition with its bytes, if it isn't mounted.
fn slice_json(
    devices: &Devices<'_>,
    src: &dyn ByteSource,
    slice: &Found,
    points: Vec<String>,
) -> Value {
    let mut more = Obj::new();
    super::esp_image(src, slice, &points, &mut more);
    add_remake(devices, &slice.name, &slice.contents, &mut more);
    found_json(slice, points, more)
}

/// The report of a disklabel64's partition, mounted at POINTS.
fn label_part_json(devices: &Devices<'_>, part: &LabelPart, points: Vec<String>) -> Value {
    // autorewritten
    let mut json = Obj::new()
        .set("name", part.name.as_str())
        .set("letter", part.entry.letter.to_string())
        .set("slice", part.slice)
        .set("start_bytes", part.start)
        .set("size_bytes", part.size)
        .set("fstype", part.entry.fstype.as_str())
        .set("content", probe::content_json(&part.contents));
    add_remake(devices, &part.name, &part.contents, &mut json);
    json.set("mounted_at", points).build()
}

/// What load makes the file system on the slice or partition NAME again with,
/// by its CONTENTS: the newfs of a UFS, the names of a mounted HAMMER2's PFSs.
fn add_remake(devices: &Devices<'_>, name: &str, contents: &[Content], json: &mut Obj) {
    match contents.first().map(|c| c.kind.as_str()) {
        Some("ufs") => {
            let dev = format!("/dev/{name}");
            let text = devices.sys.run("dumpfs", &["-m", &dev]);
            json.put_some("newfs", text.map(|t| super::freebsd::newfs_of(&t, &dev)));
        }
        Some("hammer2") => {
            let mut mounted = devices.hammer2s.iter();
            let it = mounted.find(|h| h.device == name);
            json.put_some("pfs", it.map(|h| h.pfs.clone()));
        }
        _ => {}
    }
}

/// The names of the PFSs of the HAMMER2 mounted at POINT: the third column
/// of `hammer2 pfs-list`, below its header.  Empty without its answer.  (It
/// lists those of a mount point, not of a device.)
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

/// The report's fstab, each entry with the one of DEVICES it is of.  None
/// without the file.
fn fstab_json(devices: &Devices<'_>) -> Option<Vec<Value>> {
    let text = devices.sys.read_or_warn("/etc/fstab", mounts::FSTAB_SAYS)?;
    let entries = mounts::parse_fstab(&text);
    let json = entries
        .iter()
        .map(|e| e.to_json(devices.of(&e.spec).as_deref()));
    Some(json.collect())
}

/// The report's active swap, each device with the one of DEVICES it is.
fn swaps_json(fam: Family, devices: &Devices<'_>) -> Vec<Value> {
    // autorewritten
    super::swapctl_list(&super::swaps_listed(fam, devices.sys))
        .into_iter()
        .map(|(file, size)| {
            Obj::new()
                .set("file", file)
                .set("size_bytes", size)
                .set("device", devices.of(file))
                .build()
        })
        .collect()
}

/// Warns of what STORAGE, the report's, has in use and a restore doesn't make
/// again (`lost_notes`), and of the FATs that are mounted.
fn warn_in_use(sys: &Sys, fam: Family, storage: &Obj) {
    let so_far = Obj::new()
        .set("os", Obj::new().set("family", fam.name()))
        .set("storage", storage.clone())
        .build();
    for note in lost_notes(&so_far, false) {
        sys.warn(note);
    }
    for (at, dev) in mounted_fats(&so_far) {
        sys.warn(format!(
            "{at} ({dev}): DragonFly often misreads files on a mounted FAT filesystem (zeros for some of their data), so the backup may have damaged ones: unmount it, then dump and back up again; the dump keeps an unmounted EFI system partition whole"
        ));
    }
}

/// The firmware that started this system, "uefi", "bios" or, with a warning,
/// "unknown", and what says so.
fn firmware(sys: &Sys, seen: &[DiskSeen]) -> (&'static str, String) {
    let has_esp = seen.iter().flat_map(|d| &d.slices).any(is_esp);
    match by_uefi(sys) {
        Some(true) => (
            "uefi",
            format!("{EFI_MAP}: the kernel has the firmware's memory map"),
        ),
        Some(false) => ("bios", "DragonFly's boot0/boot1/boot2".to_string()),
        // No answer (an older kernel): without an ESP it can't have been UEFI.
        None if !has_esp => (
            "bios",
            format!("no {EFI_MAP} here, and no EFI system partition to start from"),
        ),
        None => (
            super::firmware_unknown(sys, "sysctl", &format!("`sysctl -n {EFI_MAP}`"), None),
            format!("no {EFI_MAP} here"),
        ),
    }
}

/// The report's boot section, of a system that FIRMWARE started, by EVIDENCE;
/// by UEFI, with the firmware's boot entries, or a warning where a restored
/// system may lack them.
fn boot_json(sys: &Sys, firmware: &str, evidence: String, seen: &[DiskSeen]) -> Obj {
    let loader = Obj::new()
        .set("name", "dragonfly")
        .set("firmware", firmware)
        .set("evidence", vec![evidence]);
    let boot = Obj::new()
        .set("loader", loader)
        .set("loader_conf", sys.read("/boot/loader.conf"));
    if firmware != "uefi" {
        return boot;
    }
    // (It answers where the kernel has efirt.ko loaded.)
    let entries = sys.run("efibootmgr", &["-v"]);
    let has_fallback = seen.iter().any(has_fallback);
    if entries.is_none() && !has_fallback {
        sys.warn(format!(
            "efibootmgr doesn't list the firmware's boot entries, so the dump has none, and no EFI system partition here has {}: a restored system may need such an entry to start; load the kernel module it needs (kldload efirt), then dump again",
            crate::arch::X86_64.fallback
        ));
    }
    boot.set_some("efibootmgr", entries)
        .set("efi_fallback", has_fallback)
}

/// Whether an EFI system partition of the disk SEEN has the loader that
/// firmware starts without a boot entry; read from the slice, mounted or not.
fn has_fallback(seen: &DiskSeen) -> bool {
    seen.slices.iter().filter(|s| is_esp(s)).any(|s| {
        let esp = inside(&seen.src, s);
        let volume = crate::fatfs::Volume::open(&esp);
        let file = volume.and_then(|v| v.find(crate::arch::X86_64.fallback));
        matches!(file, Ok(Some(f)) if !f.dir)
    })
}

fn is_esp(slice: &Found) -> bool {
    slice
        .field("type")
        .is_some_and(|t| t.eq_ignore_ascii_case(crate::parttable::ESP) || t == "0xef")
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
            .with("sysctl -n machdep.efi_map", "\n")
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
        let (asked, by_the_frame) = calls.split_at(12);
        assert_eq!(
            asked,
            [
                "hostname",
                "sysctl -n kern.disks",
                "diskinfo /dev/vbd0",
                "mount -p",
                "disklabel64 -r vbd0s1",
                "hammer2 pfs-list /",
                "dumpfs -m /dev/vbd0s1a",
                // Not of devfs, which has no size.
                "df -Pk /home",
                "df -Pk /",
                "df -Pk /boot",
                "swapctl -l",
                "sysctl -n machdep.efi_map",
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

    // ---- a system that restores whole, and what a restore refuses --------

    /// RUNNER with the answers of a system on `dfly_disk` in T, each of whose
    /// mounts fstab has.
    fn dfly_runner(t: &Tree, runner: FakeRunner) -> FakeRunner {
        let mounts = "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n";
        t.file("/dev/vbd0", dfly_disk());
        t.file(
            "/etc/fstab",
            format!("{mounts}/dev/vbd0s1b\tnone\tswap\tsw\t0\t0\n"),
        );
        t.file("/boot/loader.conf", "autoboot_delay=\"3\"\n");
        runner
            .with("hostname", "dfly6\n")
            .with("sysctl -n kern.disks", "cd0 vbd0 md0 vn1\n")
            .with("diskinfo /dev/vbd0", DISKINFO)
            .with("mount -p", mounts)
            .with("disklabel64 -r vbd0s1", LABEL)
            .with(
                "swapctl -l",
                "Device 512-blocks Used Avail Capacity Priority\n/dev/vbd0s1b 2048 0 2048 0% 0\n",
            )
    }

    fn problems(l: &Layout) -> Vec<Problem> {
        layout_problems(l, &[])
    }

    /// What a disk that dump reads no label of leaves out: a filesystem
    /// mounted from it is refused, by dump's warning and by load, with all
    /// its mount points; swap, an image file's device and a line of fstab's
    /// alone are warned of.  Not a CD, a `noauto` line, or one for a disk
    /// that isn't here.
    #[test]
    fn a_mount_on_no_partition_of_the_dump() {
        let t = Tree::new("dfly-lost");
        let runner = dfly_runner(&t, FakeRunner::default())
            .with("sysctl -n kern.disks", "cd0 vbd0 vbd1 md0 vn1\n")
            .with(
                "diskinfo /dev/vbd1",
                "/dev/vbd1 blksize=512 offset=0x0 size=0x100000\n",
            )
            .with(
                "mount -p",
                "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n/dev/vbd1s1a\t/data\tufs\trw\t2 2\nserno/X1.s1d@DATA\t/more\thammer2\trw\t0 0\nserno/X1.s1d@HOME\t/home\thammer2\trw\t0 0\n/dev/cd0\t/mnt/cd\tcd9660\tro\t0 0\n/dev/vn0s1a\t/mnt/img\tufs\trw\t0 0\ntmpfs\t/tmp\ttmpfs\trw\t0 0\n",
            )
            .with(
                "swapctl -l",
                "Device 512-blocks Used Avail Capacity Priority\n/dev/vbd1s1b 2048 0 2048 0% 0\n/usr/swapfile 2048 0 2048 0% 0\n",
            );
        let sys = Sys::new(t.root(), Box::new(runner), true);
        t.file("/dev/vbd1", vec![0u8; 1 << 20]);
        t.file("/etc/fstab", "vbd0s1d@ROOT\t/\thammer2\trw\t1\t1\n/dev/vbd0s1a\t/boot\tufs\trw\t2\t2\n/dev/vbd1s1a\t/data\tufs\trw\t2\t2\n/dev/vbd1s1b\tnone\tswap\tsw\t0\t0\n/dev/vbd1s1e\t/old\tufs\trw\t2\t2\n/dev/vbd1s1f\t/usb\tufs\trw,noauto\t0\t0\n/dev/da9s1a\t/gone\tufs\trw\t0\t0\n");
        let os = crate::osrel::parse("ID=dragonfly\nVERSION_ID=6.4\n");
        let v = report(&sys, Family::DragonFly, Some(&os), "x");
        let warned = sys.warnings();
        let lost: Vec<&String> = warned
            .iter()
            .filter(|w| {
                ["mounted from it, ", "swaps on it, ", "no such partition"]
                    .iter()
                    .any(|x| w.contains(x))
            })
            .collect();
        let of = |n: &str| {
            let mut w = lost.iter().filter(|w| w.starts_with(&format!("{n}: ")));
            let one = w.next().unwrap_or_else(|| panic!("{n}: {warned:?}"));
            assert!(w.next().is_none(), "{n}: {warned:?}");
            one.contains("load refuses")
        };
        assert!(of("vbd1s1a"));
        assert!(of("serno/X1.s1d"));
        assert!(!of("vbd1s1b"));
        assert!(!of("vbd1s1e"));
        assert!(!of("vn0s1a"));
        assert_eq!(lost.len(), 5, "{warned:?}");
        assert!(warned.iter().any(|w| w.contains(
            "serno/X1.s1d: /more (hammer2) and /home (hammer2) are mounted from it, but"
        )));
        let refused = v.get("restore_refused").map(|r| r.compact());
        assert!(refused.is_some_and(|r| r.contains("vbd1s1a") && !r.contains("vbd1s1b")));

        let l = Layout::from_json(v).unwrap();
        let p = problems(&l);
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!(p[0].code, ProblemCode::LayoutInconsistent);
        assert!(
            p[0].text.starts_with(
                "vbd1s1a: /data (ufs) was mounted from it, but the dump has no such partition"
            ),
            "{p:?}"
        );
    }

    /// The corpus's `DragonFly`, with MOUNTS (source, mount point, type,
    /// device) more.
    fn with_mounts(mounts: &[(&str, &str, &str, Option<&str>)]) -> Value {
        let p = format!(
            "{}/tests/corpus/dragonfly6/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut v = crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap();
        let Some(Value::Arr(a)) = v.at_mut(&["storage", "mounts"]) else {
            panic!();
        };
        for (source, target, ty, device) in mounts {
            let m = Obj::new()
                .set("source", *source)
                .set("target", *target)
                .set("fstype", *ty)
                .set("device", *device);
            a.push(m.build());
        }
        v
    }

    /// Whatever a filesystem is mounted from that isn't a partition of the
    /// dump, it is refused: a whole disk, a volume, a HAMMER1 by its label
    /// alone.  Exceptions by name only.
    #[test]
    fn a_mount_from_anything_but_a_partition_is_refused() {
        for (source, ty, device) in [
            ("/dev/vbd0", "ufs", Some("vbd0")),
            ("/dev/mapper/data", "hammer2", None),
            ("@GONE", "hammer2", None),
            ("DATA", "hammer", None),
            ("/dev/vbd0s1e:/dev/vbd1s1d@TWO", "hammer2", None),
            ("/dev/by-label/X", "ufs", None),
            ("/dev/vinum/v1", "ufs", None),
            ("/dev/vg0/lv", "ext2fs", None),
            ("/dev/ccd0s1a", "ufs", None),
        ] {
            let v = with_mounts(&[(source, "/data", ty, device)]);
            let warned = dump_warnings(&v);
            assert_eq!(warned.len(), 1, "{source}: {warned:?}");
            assert!(warned[0].contains(&format!("/data ({ty}) is mounted from it")));
            let p = problems(&Layout::from_json(v).unwrap());
            assert_eq!(p.len(), 1, "{source}: {p:?}");
        }
        let v = with_mounts(&[
            ("/usr/home", "/home", "null", None),
            ("nas:/data", "/nas", "nfs", None),
            ("tmpfs", "/tmp", "tmpfs", None),
            ("/dev/cd0", "/cd", "cd9660", None),
            ("/dev/cd0", "/dvd", "udf", None),
            ("/dev/vn0s1a", "/img", "ufs", None),
            ("/dev/fuse0", "/ntfs", "fuse", None),
            ("me@nas:/data", "/s3", "fuse.s3fs", None),
            ("/dev/fuse1", "/ssh", "fuse.sshfs", None),
        ]);
        assert_eq!(dump_warnings(&v), Vec::<String>::new());
        let notes = lost_notes(&v, false);
        assert_eq!(notes.len(), 3, "{notes:?}");
        assert!(notes[0].starts_with("vn0s1a: /img (ufs) is mounted from it"));
        // A FUSE program's own name for its mount isn't cut at an @.
        assert!(notes[1].starts_with("fuse0: /ntfs (fuse) is"));
        assert!(notes[2].starts_with("me@nas:/data: /s3 (fuse.s3fs) is"));
        assert_eq!(problems(&Layout::from_json(v).unwrap()).len(), 0);
    }

    /// A filesystem on a whole disk, by the report: refused, though the dump
    /// has that disk; swap on one is a warning and the plan's note.
    #[test]
    fn a_whole_disk_in_use() {
        let t = Tree::new("dfly-whole");
        let mounts = "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n/dev/vbd1\t/data\tufs\trw\t2 2\n";
        let runner = dfly_runner(&t, FakeRunner::default())
            .with("sysctl -n kern.disks", "vbd0 vbd1 vbd2\n")
            .with(
                "diskinfo /dev/vbd1",
                "/dev/vbd1 blksize=512 offset=0x0 size=0x100000\n",
            )
            .with(
                "diskinfo /dev/vbd2",
                "/dev/vbd2 blksize=512 offset=0x0 size=0x100000\n",
            )
            .with("mount -p", mounts)
            .with("dumpfs -m /dev/vbd0s1a", "newfs -b 32768 /dev/vbd0s1a\n")
            .with("swapctl -l", "Device 512-blocks\n/dev/vbd2 2048\n");
        for d in ["/dev/vbd1", "/dev/vbd2"] {
            t.file(d, vec![0u8; 1 << 20]);
        }
        t.file(
            "/etc/fstab",
            format!("{mounts}/dev/vbd2\tnone\tswap\tsw\t0\t0\n"),
        );
        let sys = Sys::new(t.root(), Box::new(runner), true);
        let v = dfly_report(&sys);
        let warned = sys.warnings();
        assert_eq!(v.arr_at(&["restore_refused"]).len(), 1, "{warned:?}");
        assert!(warned.iter().any(|w| {
            w.starts_with("vbd1: /data (ufs) is mounted from it, but it is no partition")
        }));
        assert!(
            warned
                .iter()
                .any(|w| w.starts_with("vbd2: the system swaps on it"))
        );
        let p = problems(&Layout::from_json(v.clone()).unwrap());
        assert_eq!(p.len(), 1, "{p:?}");
        let b = plan(&v, &[]);
        assert!(
            b.notes
                .iter()
                .any(|n| n.starts_with("vbd2: the system swapped on it")),
            "{:?}",
            b.notes
        );
    }

    /// HAMMER2's short form, @LABEL: a PFS of the one mounted volume that has
    /// it, made and mounted again; no volume's where two have it.
    #[test]
    fn a_pfs_by_its_label_alone() {
        let t = Tree::new("dfly-pfs");
        let img = || gpt_disk(crate::parttable::DRAGONFLY_LABEL64);
        let mounts = format!("{GPT_MOUNTS}@BIG2\t/big2\thammer2\trw\t0 0\n");
        let pfs = "Type ClusterId Label\nMASTER 1 LOCAL\nMASTER 2 BIG\nMASTER 3 BIG2\n";
        let r = gpt_runner(&t, img(), UEFI, &mounts).with("hammer2 pfs-list /big", pfs);
        let v = dfly_report(&Sys::new(t.root(), Box::new(r), true));
        assert_eq!(
            v.str_at(&["storage", "mounts", "4", "device"]),
            Some("vbd0s4")
        );
        assert_eq!(dump_warnings(&v), Vec::<String>::new());
        let text = text(&plan(&v, &[]));
        for c in [
            "newfs_hammer2 -L BIG -L BIG2 /dev/sdqs4",
            "mount -t hammer2 -o rw /dev/sdqs4@BIG2 /mnt/bko-target/big2",
        ] {
            assert!(text.contains(c), "{c}: {text}");
        }
        let r = gpt_runner(&t, img(), UEFI, &mounts)
            .with("hammer2 pfs-list /big", pfs)
            .with("hammer2 pfs-list /", &pfs.replace("BIG\n", "ROOT\n"));
        let v = dfly_report(&Sys::new(t.root(), Box::new(r), true));
        assert_eq!(dump_warnings(&v).len(), 1);
    }

    /// Mounted where no line of fstab mounts it: made again empty, its files
    /// in the filesystem above.  Refused, but not where that disk isn't
    /// restored.
    #[test]
    fn a_mount_by_hand_is_refused() {
        let t = Tree::new("dfly-hand");
        let mounts = format!("{GPT_MOUNTS}/dev/vbd0s0\t/mnt/esp\tmsdos\trw\t0 0\n");
        let img = gpt_disk(crate::parttable::DRAGONFLY_LABEL64);
        let sys = gpt_sys(&t, img, UEFI, &mounts);
        // (fstab's line of the ESP is for /boot/efi, noauto; /big has none.)
        let fstab = GPT_MOUNTS.replace("vbd0s4@BIG\t/big\thammer2\trw\t2 2\n", "");
        t.file(
            "/etc/fstab",
            format!("{fstab}/dev/vbd0s0\t/boot/efi\tmsdos\trw,noauto\t0\t0\n"),
        );
        let v = dfly_report(&sys);
        let warned = dump_warnings(&v);
        assert_eq!(warned.len(), 2, "{warned:?}");
        assert_eq!(v.arr_at(&["restore_refused"]).len(), 2);
        assert!(warned[0].starts_with(
            "vbd0s4: /big (hammer2) is mounted from it, but no line of /etc/fstab mounts it there"
        ));
        assert!(warned[0].contains("; give it a line there"));
        assert!(warned[1].starts_with("vbd0s0: /mnt/esp (msdos) is"));
        assert!(warned[1].contains("; unmount it"));
        let l = Layout::from_json(v).unwrap();
        let p = problems(&l);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p.iter().all(|p| p.code == ProblemCode::LayoutInconsistent));
        assert_eq!(layout_problems(&l, &["vbd0"]).len(), 0);
    }

    /// A HAMMER2 where fstab's line names another PFS of it (a system started
    /// from a snapshot): its files would go into that one.  Refused, but not
    /// where the line names none.
    #[test]
    fn a_pfs_that_fstab_does_not_name() {
        let with = |spec: &str| {
            let mut v = with_mounts(&[]);
            assert_eq!(
                v.str_at(&["storage", "mounts", "0", "source"]),
                Some("vbd0s1d@ROOT")
            );
            v.at_mut(&["storage", "mounts", "0"])
                .unwrap()
                .put("source", spec);
            v
        };
        assert_eq!(dump_warnings(&with("vbd0s1d")), Vec::<String>::new());
        // Without a label, the kernel's own for that partition.
        for (mount, line, warned) in [
            ("vbd0s1d", "vbd0s1d", 0),
            ("vbd0s1d@ROOT", "/dev/vbd0s1d", 0),
            ("vbd0s1d@ROOT", "vbd0s1d@", 0),
            ("vbd0s1d@DATA", "vbd0s1d", 1),
            ("vbd0s1d", "vbd0s1d@DATA", 1),
        ] {
            let mut v = with(mount);
            let lines = v.arr_at(&["storage", "fstab"]);
            let i = lines.iter().position(|e| e.get_str("file") == Some("/"));
            let i = i.unwrap().to_string();
            let line_at = v.at_mut(&["storage", "fstab", &i]).unwrap();
            line_at.put("spec", line);
            assert_eq!(dump_warnings(&v).len(), warned, "{mount} {line}");
        }
        let of = ["da1s1a", "da1s1d", "da1s1e", "da1", "@HOME"].map(pfs);
        assert_eq!(of, ["BOOT", "ROOT", "DATA", "DATA", "HOME"]);
        let v = with("vbd0s1d@ROOT.1");
        let says = "vbd0s1d: / (hammer2) is mounted from it, but the line of /etc/fstab for that place names another PFS";
        let warned = dump_warnings(&v);
        assert_eq!(warned.len(), 1);
        assert!(warned[0].starts_with(says), "{warned:?}");
        assert!(!warned[0].contains("--leave-out-disk"), "{warned:?}");
        let p = problems(&Layout::from_json(v).unwrap());
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].text.contains("names another PFS of it"), "{p:?}");
        assert!(!p[0].text.contains("--leave-out-disk"), "{p:?}");
    }

    /// A backup drive that was mounted by hand for the dump, with a partition
    /// or whole: refused, but it can be left out, as both messages say, and
    /// the plan tells where the backup's files of it go.  Not the system's
    /// own disk.
    #[test]
    fn a_backup_drive_can_be_left_out() {
        for (dev, img) in [
            ("vbd1s3", gpt_disk(crate::parttable::MS_BASIC_DATA)),
            ("vbd1", vec![0; 16 << 20]),
        ] {
            let t = Tree::new("dfly-usb");
            let fstab = "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n";
            let runner = dfly_runner(&t, FakeRunner::default())
                .with("sysctl -n kern.disks", "vbd0 vbd1\n")
                .with(
                    "diskinfo /dev/vbd1",
                    "/dev/vbd1 blksize=512 offset=0x0 size=0x1000000\n",
                )
                .with(
                    "mount -p",
                    &format!("{fstab}/dev/{dev}\t/mnt/usb\tufs\trw\t0 0\n"),
                );
            t.file("/dev/vbd1", img);
            t.file("/etc/fstab", fstab);
            let v = dfly_report(&Sys::new(t.root(), Box::new(runner), true));
            let warned = dump_warnings(&v);
            assert_eq!(warned.len(), 1, "{warned:?}");
            assert!(warned[0].contains("unmount it for the dump, or leave it out at the restore (bko-holt load --leave-out-disk vbd1)"), "{warned:?}");
            let l = Layout::from_json(v).unwrap();
            let p = problems(&l);
            assert_eq!(p.len(), 1, "{p:?}");
            assert!(p[0].text.contains("(--leave-out-disk vbd1)"), "{p:?}");
            // (Not where a second disk has the rest of it.)
            assert_eq!(disk_of(&l.v, "vbd1s1d:/dev/vbd2s1d"), None);
            let left = l.leave_out_disks(&["vbd1".to_string()]);
            assert_eq!(left.problems, Vec::<String>::new());
            assert!(
                left.notes[0].contains(
                    "what the backup has under /mnt/usb is restored into the filesystem above"
                ),
                "{:?}",
                left.notes
            );
            assert_eq!(layout_problems(&l, &["vbd1"]).len(), 0);
            let own = l.leave_out_disks(&["vbd0".to_string()]);
            assert_eq!(own.problems.len(), 1);
            if dev == "vbd1" {
                continue;
            }
            // Started by UEFI, from the one EFI system partition there is.
            let mut v = l.v.clone();
            v.at_mut(&["firmware"]).unwrap().put("mode", "uefi");
            let warned = dump_warnings(&v);
            assert_eq!(warned.len(), 1, "{warned:?}");
            assert!(!warned[0].contains("--leave-out-disk"), "{warned:?}");
            let l = Layout::from_json(v.clone()).unwrap();
            let p = problems(&l);
            assert_eq!(p.len(), 1, "{p:?}");
            assert!(!p[0].text.contains("--leave-out-disk"), "{p:?}");
            let left = l.leave_out_disks(&["vbd1".to_string()]).problems;
            assert_eq!(left.len(), 1, "{left:?}");
            assert!(
                left[0].contains("the only EFI system partition is on it"),
                "{left:?}"
            );
            // Not where another disk has one too.
            let disks = v.arr_at(&["storage", "disks"]).iter();
            let i = disks
                .map(|d| d.get_str("name"))
                .position(|n| n == Some("vbd0"));
            let i = i.unwrap().to_string();
            let part = v.at_mut(&["storage", "disks", &i, "partitions", "0"]);
            part.unwrap().put("type", "0xef");
            assert!(dump_warnings(&v)[0].contains("--leave-out-disk vbd1"));
        }
    }

    /// The same on a volume of the device mapper: left out by its own name
    /// where kern.disks, and so the dump, has it as a disk (6.4.2 does); else
    /// it can only be unmounted.
    #[test]
    fn a_backup_on_a_volume_is_to_be_unmounted() {
        let hint = "; if it is the backup drive, unmount it for the dump";
        let v = with_mounts(&[("/dev/mapper/bk-old@DATA", "/mnt/bk", "hammer2", None)]);
        let warned = dump_warnings(&v);
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(warned[0].ends_with(hint), "{warned:?}");
        let l = Layout::from_json(v.clone()).unwrap();
        assert!(!problems(&l)[0].text.contains("--leave-out-disk"));
        let mut v = v;
        let mut disks = v.arr_at(&["storage", "disks"]).to_vec();
        for n in ["mapper/bk", "mapper/bk-old"] {
            let disk = format!(r#"{{"name": "{n}", "size_bytes": 1048576, "partitions": []}}"#);
            disks.push(crate::json::parse(&disk).unwrap());
        }
        v.at_mut(&["storage"]).unwrap().put("disks", disks);
        let warned = dump_warnings(&v);
        assert!(
            warned[0].contains(&format!("{hint}, or leave it out")),
            "{warned:?}"
        );
        assert!(
            warned[0].ends_with("--leave-out-disk mapper/bk-old)"),
            "{warned:?}"
        );
        // Root is no backup drive.
        let v = with_mounts(&[("/dev/mapper/r", "/", "ufs", None)]);
        assert!(!dump_warnings(&v).iter().any(|w| w.contains("backup drive")));
    }

    /// `dmsetup deps` as 6.4.2 prints it, and the numbers its stat(1) has for
    /// the devices: the minor one is the same, the major one isn't.
    #[test]
    fn dmsetups_deps() {
        let deps = "1 dependencies\t: (0, 504430607)\n";
        assert_eq!(parse_deps(deps), Some(vec![504_430_607]));
        // /dev/vbd1, mapper/bk and vbd2s1d.
        assert_eq!(minor(504_437_263), 504_430_607);
        assert_eq!(minor(504_439_559), 504_430_599);
        assert_eq!(minor(0x1a13 | 0x20000), 131_091);
        let two = "2 dependencies\t: (0, 131091) (0, 7)\n";
        assert_eq!(parse_deps(two), Some(vec![131_091, 7]));
        for bad in [
            "",
            "0 dependencies\t:\n",
            "2 dependencies\t: (0, 7)\n",
            "1 dependencies\t: (vbd1)\n",
        ] {
            assert_eq!(parse_deps(bad), None, "{bad}");
        }
    }

    /// An old filesystem's signature under a slice's disklabel64 is no
    /// filesystem to make: not in the dump, nor from an older one.
    #[test]
    fn a_labelled_slice_is_never_formatted() {
        let t = Tree::new("dfly-leftover");
        let mut img = gpt_disk(crate::parttable::DRAGONFLY_LABEL64);
        let ufs = probe::ufs::sample::image("");
        // (Not over the label's sector, nor its partitions.)
        let (from, to) = (65536, 65536 + 2048);
        img[(1 << 20) + from..(1 << 20) + to].copy_from_slice(&ufs[from..to]);
        let mut v = dfly_report(&gpt_sys(&t, img, UEFI, GPT_MOUNTS));
        let slice = v
            .at_mut(&["storage", "disks", "0", "partitions", "1"])
            .unwrap();
        assert_eq!(slice.get("content"), Some(&Value::Null));
        slice.put("content", Obj::new().set("type", "hammer2").build());
        slice.put("pfs", vec!["OLD".to_string()]);
        let b = plan(&v, &[]);
        assert_eq!(b.problems, Vec::<String>::new());
        let text = text(&b);
        assert!(!text.contains("/dev/sdqs1\n"), "{text}");
        assert!(
            text.contains("newfs_hammer2 -L ROOT /dev/sdqs1d\n"),
            "{text}"
        );
    }

    /// On a GPT disk only the slice with a disklabel64 is asked for it, twice
    /// without an answer, and warned of.  The old filesystem's signature under
    /// the label stays out of the dump then too.  What was mounted from there
    /// is refused.
    #[test]
    fn a_gpt_disks_label_without_an_answer() {
        let t = Tree::new("dfly-gpt-no-label");
        let mut img = gpt_disk(crate::parttable::DRAGONFLY_LABEL64);
        let ufs = probe::ufs::sample::image("");
        let (from, to) = (65536, 65536 + 2048);
        img[(1 << 20) + from..(1 << 20) + to].copy_from_slice(&ufs[from..to]);
        let mut runner = gpt_runner(&t, img, UEFI, GPT_MOUNTS);
        runner.answers.remove("disklabel64 -r vbd0s1");
        let calls = runner.calls.clone();
        let sys = Sys::new(t.root(), Box::new(runner), true);
        let v = dfly_report(&sys);
        let asked = calls.borrow();
        let asked = asked.iter().filter(|c| c.starts_with("disklabel64"));
        assert_eq!(asked.collect::<Vec<_>>(), ["disklabel64 -r vbd0s1"; 2]);
        assert!(sys.warnings().contains(&no_label("vbd0s1")));
        let slice = v.at(&["storage", "disks", "0", "partitions", "1"]).unwrap();
        assert_eq!(slice.get_str("name"), Some("vbd0s1"));
        assert_eq!(slice.get("content"), Some(&Value::Null));
        let problems = problems(&Layout::from_json(v).unwrap());
        let lost: Vec<&str> = problems.iter().map(|p| &p.text[..8]).collect();
        assert_eq!(lost, ["vbd0s1d:", "vbd0s1a:"]);
    }

    /// An ESP that wasn't mounted, with a line of fstab's without noauto: it
    /// comes back whole, and isn't mounted over its mount point's directory.
    #[test]
    fn an_unmounted_esp_is_not_mounted() {
        let t = Tree::new("dfly-esp-line");
        let img = gpt_disk(crate::parttable::DRAGONFLY_LABEL64);
        let mut v = dfly_report(&gpt_sys(&t, img, UEFI, GPT_MOUNTS));
        let line = v.at_mut(&["storage", "fstab", "5"]).unwrap();
        assert_eq!(line.get_str("file"), Some("/boot/efi"));
        line.put("options", "rw");
        let b = plan(&v, &[]);
        assert!(!text(&b).contains("bko-target/boot/efi"));
        let says = "fstab's /boot/efi (vbd0s0) wasn't mounted";
        assert!(b.notes.iter().any(|n| n.starts_with(says)), "{:?}", b.notes);
    }

    /// A hybrid MBR whose 0xEE entry isn't the first: the kernel uses its
    /// partitions, so the GPT's names would be others'.  Refused for that
    /// alone, by dump and by load, unless the disk is left out.
    #[test]
    fn a_gpt_the_kernel_does_not_use() {
        let t = Tree::new("dfly-late-ee");
        let mut img = gpt_disk(crate::parttable::DRAGONFLY_LABEL64);
        img[446..510].fill(0);
        mbr_entry(&mut img[..512], 0, 0, 0xa5, 20480, 8192);
        mbr_entry(&mut img[..512], 1, 0, 0xee, 1, 39);
        let mounts = "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\nvbd1s1@BIG\t/data\thammer2\trw\t2 2\n";
        let runner = dfly_runner(&t, FakeRunner::default())
            .with("sysctl -n kern.disks", "vbd0 vbd1\n")
            .with(
                "diskinfo /dev/vbd1",
                "/dev/vbd1 blksize=512 offset=0x0 size=0x1000000\n",
            )
            .with("mount -p", mounts);
        t.file("/dev/vbd1", img);
        t.file("/etc/fstab", mounts);
        let sys = Sys::new(t.root(), Box::new(runner), true);
        let v = dfly_report(&sys);
        let refused = v.arr_at(&["restore_refused"]);
        assert_eq!(refused.len(), 1, "{:?}", sys.warnings());
        let says = "vbd1: it has a GPT, but its MBR's 0xEE entry isn't the first";
        assert!(refused[0].get_str("text").unwrap().starts_with(says));
        let l = Layout::from_json(v).unwrap();
        let p = problems(&l);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].text.starts_with(says), "{p:?}");
        assert!(p[0].text.contains("--leave-out-disk vbd1"), "{p:?}");
        assert_eq!(layout_problems(&l, &["vbd1"]).len(), 0);
    }

    /// Started by UEFI, but no answer from efibootmgr: a warning and the
    /// plan's, unless an ESP has the loader that needs no boot entry.
    #[test]
    fn no_answer_about_the_boot_entries() {
        use crate::fatfs::testimg::{Geometry, dir, fat, file};
        let t = Tree::new("dfly-no-efirt");
        let no_answer = |img: Vec<u8>| {
            let mut r = gpt_runner(&t, img, UEFI, GPT_MOUNTS);
            r.answers.remove("efibootmgr -v");
            let sys = Sys::new(t.root(), Box::new(r), true);
            let v = dfly_report(&sys);
            assert_eq!(v.at(&["boot", "efibootmgr"]), None);
            (v, sys.warnings())
        };
        let entries = |v: &Value| {
            let n = plan(v, &[]).notes.into_iter();
            let mut n = n.filter(|n| n.contains("none of the firmware's boot entries"));
            n.next().unwrap_or_default()
        };
        let mut img = gpt_disk(crate::parttable::DRAGONFLY_LABEL64);
        let (mut v, warned) = no_answer(img.clone());
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(warned[0].contains("kldload efirt"));
        assert!(entries(&v).starts_with("WARNING: "));
        // A dump from before it says.
        if let Some(Value::Obj(kv)) = v.at_mut(&["boot"]) {
            kv.retain(|(k, _)| k != "efi_fallback");
        }
        assert!(entries(&v).starts_with("the dump has none"));
        let esp = fat(
            Geometry {
                kind: crate::fatfs::Kind::Fat12,
                total: 2008,
                spc: 4,
                reserved: 4,
                fatsz: 4,
                root_entries: 512,
                first: 2,
            },
            1,
            "EFI",
            &[dir(
                "EFI",
                vec![dir("BOOT", vec![file("BOOTX64.EFI", b"MZ")])],
            )],
        );
        img[40 * 512..][..esp.len()].copy_from_slice(&esp);
        let (v, warned) = no_answer(img);
        assert_eq!(warned, Vec::<String>::new());
        assert_eq!(entries(&v), "");
    }

    /// A dump whose every mount is on a partition of it: nothing to say.
    #[test]
    fn a_whole_dump_has_no_lost_mount() {
        let v = with_mounts(&[]);
        assert_eq!(lost(&v), []);
        let l = Layout::from_json(v).unwrap();
        assert_eq!(problems(&l).len(), 0);
    }

    const DISK_GUID: &str = "11111111-2222-3333-4444-555555555555";
    const ESP_GUID: &str = "aaaaaaaa-0000-0000-0000-000000000001";
    const UFS1: &str = "9d94ce7c-1ca5-11dc-8817-01301bb8a9f5";
    const H2: &str = "5cbb9ad1-862d-11dc-a94d-01301bb8a9f5";

    /// A GPT disk of `DragonFly`'s, 16 MiB: entry 1 the ESP, entry 2 the
    /// disklabel64 of `dfly_disk` (its TYPE given), entry 3 empty, entry 4 a
    /// UFS and entry 5 a HAMMER2 with no label.
    fn gpt_disk(label_type: &str) -> Vec<u8> {
        use crate::parttable::build::{GptSpec, write_gpt};
        let mut img = vec![0u8; 16 << 20];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: DISK_GUID,
                parts: vec![
                    (crate::parttable::ESP, ESP_GUID, 40, 2047, 0, "EFI"),
                    (
                        label_type,
                        "aaaaaaaa-0000-0000-0000-000000000002",
                        2048,
                        16383,
                        0,
                        "",
                    ),
                    (
                        "00000000-0000-0000-0000-000000000000",
                        "00000000-0000-0000-0000-000000000000",
                        0,
                        0,
                        0,
                        "",
                    ),
                    (
                        UFS1,
                        "aaaaaaaa-0000-0000-0000-000000000004",
                        16384,
                        20479,
                        0,
                        "",
                    ),
                    (
                        H2,
                        "aaaaaaaa-0000-0000-0000-000000000005",
                        20480,
                        28671,
                        0,
                        "",
                    ),
                ],
            },
        );
        let mut put = |at: usize, b: &[u8]| img[at..at + b.len()].copy_from_slice(b);
        let esp = probe::fat::sample::fat16(2008, 0x1234_5678, "EFI");
        put(40 * 512, &esp[..esp.len().min(2008 * 512)]);
        let slice = 1 << 20;
        put(slice + 512, &0xc446_4c59u32.to_le_bytes());
        let (ufs, h2) = (
            probe::ufs::sample::image(""),
            probe::hammer2::sample::image(),
        );
        put(slice + 0x8000, &ufs);
        put(slice + 0x8000 + 1152 * 1024, &h2);
        put(16384 * 512, &ufs);
        put(20480 * 512, &h2);
        img
    }

    /// The mounts of `gpt_disk`, fstab's too.
    const GPT_MOUNTS: &str = "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n/dev/vbd0s3\t/data\tufs\trw\t2 2\nvbd0s4@BIG\t/big\thammer2\trw\t2 2\n";
    const EFI: &str = "Boot to FW : false\nBootCurrent: 0001\nBootOrder  : 0007, 0008, 0001\n Boot0007* DragonFly BSD HD(1,GPT,aaaaaaaa-0000-0000-0000-000000000001,0x28,0x7d8)/File(\\EFI\\dfly\\loader.efi)\n                            /dev/vbd0s0:/EFI/dfly/loader.efi (null)\n Boot0008* Old HD(1,GPT,aaaaaaaa-0000-0000-0000-000000000001,0x28,0x7d8)/File(\\EFI\\BOOT\\BOOTX64.EFI)\n+Boot0001* UEFI Misc Device PciRoot(0x0)/Pci(0x3,0x0)\n\n\nUnreferenced Variables:\n Boot0009* Gone HD(1,GPT,aaaaaaaa-0000-0000-0000-000000000001,0x28,0x7d8)/File(\\EFI\\x\\x.efi)\n";

    fn gpt_sys(t: &Tree, img: Vec<u8>, efi_map: Option<&str>, mounts: &str) -> Sys {
        Sys::new(
            t.root(),
            Box::new(gpt_runner(t, img, efi_map, mounts)),
            true,
        )
    }

    fn gpt_runner(t: &Tree, img: Vec<u8>, efi_map: Option<&str>, mounts: &str) -> FakeRunner {
        t.file("/dev/vbd0", img);
        t.file("/etc/fstab", format!("{mounts}/dev/vbd0s1b\tnone\tswap\tsw\t0\t0\n/dev/vbd0s0\t/boot/efi\tmsdos\trw,noauto\t0\t0\n"));
        t.file(
            "/boot/loader.conf",
            "vfs.root.mountfrom=\"hammer2:vbd0s1d@ROOT\"\n",
        );
        let mut r = FakeRunner::default()
            .with("hostname", "dfly6\n")
            .with("sysctl -n kern.disks", "vbd0\n")
            .with(
                "diskinfo /dev/vbd0",
                "/dev/vbd0 blksize=512 offset=0x0 size=0x1000000\n",
            )
            .with("mount -p", mounts)
            .with("disklabel64 -r vbd0s1", LABEL)
            .with(
                "swapctl -l",
                "Device 512-blocks Used Avail Capacity Priority\n/dev/vbd0s1b 2048 0 2048 0% 0\n",
            )
            .with(
                "dumpfs -m /dev/vbd0s1a",
                "newfs -b 32768 -f 4096 -s 256 /dev/vbd0s1a\n",
            )
            .with(
                "dumpfs -m /dev/vbd0s3",
                "newfs -b 32768 -f 4096 -s 512 /dev/vbd0s3\n",
            )
            .with(
                "hammer2 pfs-list /",
                "Type ClusterId Label\nMASTER 1 LOCAL\nMASTER 2 ROOT\n",
            )
            .with(
                "hammer2 pfs-list /big",
                "Type ClusterId Label\nMASTER 1 LOCAL\nMASTER 2 BIG\n",
            )
            .with("efibootmgr -v", EFI);
        if let Some(m) = efi_map {
            r = r.with("sysctl -n machdep.efi_map", m);
        }
        r
    }

    fn dfly_report(sys: &Sys) -> Value {
        let os = crate::osrel::parse("ID=dragonfly\nVERSION_ID=6.4\n");
        report(sys, Family::DragonFly, Some(&os), "x")
    }

    const UEFI: Option<&str> =
        Some("\n                   Type     Physical\n     ConventionalMemory 000000000000\n");

    /// The plan of V onto sdq.
    fn plan(v: &Value, args: &[&str]) -> crate::load::commands::Built {
        let l = Layout::from_json(v.clone()).unwrap();
        let mut a = vec!["l.json".to_string()];
        a.extend(args.iter().map(ToString::to_string));
        let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&a) else {
            panic!("{args:?}");
        };
        let m = crate::load::target::Mapping {
            pairs: vec![("vbd0".into(), "sdq".into())],
            ..Default::default()
        };
        crate::load::commands::build(&l, &o, &m)
    }

    fn text(b: &crate::load::commands::Built) -> String {
        let cmds = b.stages.iter().flat_map(|(_, c)| c);
        cmds.map(|c| c.shell() + "\n").collect()
    }

    /// A /boot made with newfs -i 65536 (dragonfly6-uefi's), which dumpfs -m
    /// doesn't print: the plan gives newfs that, also from a dump that hasn't
    /// the groups' size.  (The corpus's own /boot is by newfs's defaults.)
    #[test]
    fn a_ufs_gets_its_sources_inodes() {
        let dump = crate::json::parse(include_str!("../../tests/corpus/dragonfly6/src.json"));
        let mut v = dump.unwrap();
        let newfs = |v: &Value| {
            let text = text(&plan(v, &[]));
            let line = text.lines().find(|l| l.starts_with("newfs -a 7 "));
            line.unwrap_or_else(|| panic!("{text}")).to_string()
        };
        let same = "newfs -a 7 -b 16384 -e 4096 -f 2048 -g 16384 -h 64 -m 8 -o time";
        assert_eq!(newfs(&v), format!("{same} /dev/sdqs1a"));
        let part = ["storage", "disks", "0", "label_partitions", "0", "content"];
        for fragments in [Value::Null, Value::from(107_520)] {
            let content = v.at_mut(&part).unwrap();
            content.put("cylinder_groups", 5);
            content.put("inodes_per_group", 3328);
            content.put("fragments_per_group", fragments);
            assert_eq!(newfs(&v), format!("{same} -i 65536 /dev/sdqs1a"));
        }
    }

    /// A GPT disk that starts by UEFI: slices by their entries from 0, the
    /// disklabel64 in the second, filesystems with no label, the unmounted
    /// ESP's bytes, and the plan that makes them all under those names.
    #[test]
    fn a_gpt_disk_by_uefi_and_its_plan() {
        let t = Tree::new("dfly-gpt");
        let sys = gpt_sys(
            &t,
            gpt_disk(crate::parttable::DRAGONFLY_LABEL64),
            UEFI,
            GPT_MOUNTS,
        );
        let v = dfly_report(&sys);
        assert_eq!(sys.warnings(), Vec::<String>::new());
        assert_eq!(v.str_at(&["firmware", "mode"]), Some("uefi"));
        assert_eq!(v.str_at(&["boot", "loader", "firmware"]), Some("uefi"));
        assert_eq!(v.str_at(&["boot", "efibootmgr"]), Some(EFI));
        let disk = v.at(&["storage", "disks", "0"]).unwrap();
        let names = |k: &str, f: &str| -> Vec<String> {
            let a = disk.get(k).and_then(Value::as_array).unwrap();
            a.iter()
                .map(|p| p.get_str(f).unwrap_or("-").to_string())
                .collect()
        };
        assert_eq!(
            names("partitions", "name"),
            ["vbd0s0", "vbd0s1", "vbd0s3", "vbd0s4"]
        );
        assert_eq!(
            names("partitions", "type_name"),
            [
                "EFI System",
                "DragonFly Label64",
                "DragonFly UFS1",
                "DragonFly HAMMER2"
            ]
        );
        assert_eq!(
            names("label_partitions", "name"),
            ["vbd0s1a", "vbd0s1b", "vbd0s1d"]
        );
        let at = |p: &[&str]| disk.at(p).cloned();
        assert_eq!(
            at(&["disklabels64", "0", "slice"]).and_then(|x| x.as_u64()),
            Some(1)
        );
        assert_eq!(
            at(&["label_partitions", "0", "slice"]).and_then(|x| x.as_u64()),
            Some(1)
        );
        // The numbers stay the table's.
        assert_eq!(
            at(&["partitions", "3", "number"]).and_then(|x| x.as_u64()),
            Some(5)
        );
        assert!(at(&["partitions", "0", "esp_image"]).is_some());
        assert_eq!(
            at(&["partitions", "3", "pfs"]),
            Some(Value::Arr(vec!["LOCAL".into(), "BIG".into()]))
        );
        assert_eq!(
            v.str_at(&["storage", "fstab", "5", "resolves_to"]),
            Some("vbd0s0")
        );

        let b = plan(&v, &[]);
        assert_eq!(b.problems, Vec::<String>::new());
        let text = text(&b);
        for c in [
            "disklabel64 -R -B sdqs1 ",
            "newfs -b 32768 -f 4096 /dev/sdqs1a",
            "newfs_hammer2 -L ROOT /dev/sdqs1d",
            "newfs -b 32768 -f 4096 /dev/sdqs3",
            "newfs_hammer2 -L BIG /dev/sdqs4",
            "mount -t hammer2 -o rw /dev/sdqs1d@ROOT /mnt/bko-target\n",
            "mount -t hammer2 -o rw /dev/sdqs4@BIG /mnt/bko-target/big",
            "mount -t ufs -o rw /dev/sdqs3 /mnt/bko-target/data",
            "the boot code (MBR) was written",
        ] {
            assert!(text.contains(c), "{c}: {text}");
        }
        assert!(!text.contains("newfs_msdos"), "{text}");
        assert!(!text.contains("sdqp"), "{text}");
        // The ESP comes back whole; its mount point's directory isn't hidden.
        assert!(!text.contains("bko-target/boot/efi"), "{text}");
        // One boot entry: not the fallback path's, nor one out of BootOrder.
        assert_eq!(text.matches("efibootmgr -a -c").count(), 2, "{text}");
        assert!(text.contains("/EFI/dfly/loader.efi"), "{text}");
        let b = plan(&v, &["--no-nvram"]);
        assert!(
            b.notes
                .iter()
                .any(|n| n.starts_with("--no-nvram: the boot entry \"DragonFly BSD\""))
        );
        assert!(!self::text(&b).contains("efibootmgr"));
    }

    /// By BIOS on a GPT disk (gpt(8)'s way): the label is on a slice of
    /// another type, and the kernel has no EFI memory map.  A mounted ESP's
    /// files are in the backup, so its bytes aren't kept.
    #[test]
    fn a_gpt_disk_by_bios() {
        const LABEL32: &str = "9d087404-1ca5-11dc-8817-01301bb8a9f5";
        let t = Tree::new("dfly-gpt-bios");
        let mounts = format!("{GPT_MOUNTS}/dev/vbd0s0\t/boot/efi\tmsdos\trw\t0 0\n");
        let sys = gpt_sys(&t, gpt_disk(LABEL32), Some(""), &mounts);
        let v = dfly_report(&sys);
        assert_eq!(v.str_at(&["firmware", "mode"]), Some("bios"));
        assert_eq!(v.at(&["boot", "efibootmgr"]), None);
        let disk = v.at(&["storage", "disks", "0"]).unwrap();
        assert_eq!(
            disk.str_at(&["label_partitions", "2", "name"]),
            Some("vbd0s1d")
        );
        assert_eq!(disk.at(&["partitions", "0", "esp_image"]), None);
        let w = sys.warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("/boot/efi (vbd0s0): DragonFly often misreads"));
        let b = plan(&v, &["--repo", "/r", "--archiver", "/a/rustic-bko"]);
        assert_eq!(b.problems, Vec::<String>::new());
        let warns = |n: &String| n.starts_with("WARNING: /boot/efi (vbd0s0)");
        assert!(b.notes.iter().any(warns), "{:?}", b.notes);
        let text = text(&b);
        for c in [
            // (msdos takes no owner, mode or times on its root.)
            "[WARN] restore boot/efi: chmod failed.",
            "disklabel64 -R -B sdqs1 ",
            "newfs_msdos",
            "mount -t msdos -o rw /dev/sdqs0 /mnt/bko-target/boot/efi",
        ] {
            assert!(text.contains(c), "{c}: {text}");
        }
    }

    /// No answer about the firmware: BIOS where no disk has an ESP, else
    /// unknown, which load refuses.
    #[test]
    fn the_firmware_without_an_answer() {
        let t = Tree::new("dfly-fw");
        let sys = gpt_sys(&t, gpt_disk(H2), None, GPT_MOUNTS);
        let v = dfly_report(&sys);
        assert_eq!(v.str_at(&["firmware", "mode"]), Some("unknown"));
        let t = Tree::new("dfly-fw-mbr");
        let v = report(
            &Sys::new(
                t.root(),
                Box::new(dfly_runner(&t, FakeRunner::default())),
                true,
            ),
            Family::DragonFly,
            None,
            "x",
        );
        assert_eq!(v.str_at(&["firmware", "mode"]), Some("bios"));
        let evidence = v.str_at(&["boot", "loader", "evidence", "0"]).unwrap();
        assert!(
            evidence.starts_with("no machdep.efi_map here"),
            "{evidence}"
        );
    }

    /// An older bko-holt's dump of a GPT disk is refused for what it is, not
    /// for each filesystem it lacks.
    #[test]
    fn an_older_dump_of_a_gpt_disk_is_refused() {
        let t = Tree::new("dfly-gpt-old");
        let sys = gpt_sys(
            &t,
            gpt_disk(crate::parttable::DRAGONFLY_LABEL64),
            UEFI,
            GPT_MOUNTS,
        );
        let mut v = dfly_report(&sys);
        assert_eq!(problems(&Layout::from_json(v.clone()).unwrap()).len(), 0);
        let d = v.at_mut(&["storage", "disks", "0"]).unwrap();
        d.put("label_partitions", Vec::<Value>::new());
        d.put("disklabels64", Vec::<Value>::new());
        for (i, old) in ["vbd0s1", "vbd0s2", "vbd0s4", "vbd0s5"].iter().enumerate() {
            let p = d.at_mut(&["partitions", &i.to_string()]).unwrap();
            p.put("name", *old);
        }
        for m in ["0", "1"] {
            let m = v.at_mut(&["storage", "mounts", m]).unwrap();
            m.put("device", Value::Null);
        }
        let p = problems(&Layout::from_json(v).unwrap());
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].text
                .starts_with("vbd0: an older bko-holt made this dump"),
            "{p:?}"
        );
    }

    #[test]
    fn efibootmgrs_entries() {
        let e = boot_entries(EFI);
        assert_eq!(e.len(), 2, "{e:?}");
        assert_eq!(
            e[0],
            BootEntry {
                label: "DragonFly BSD".into(),
                guid: ESP_GUID.into(),
                file: "\\EFI\\dfly\\loader.efi".into()
            }
        );
    }

    /// The boot entry's script with stand-ins for the system's commands: it
    /// makes the entry where the firmware lacks it, and only warns when it
    /// can't.
    #[test]
    fn a_boot_entry_is_made_once() {
        let t = Tree::new("dfly-entry");
        let bin = t.root().join("bin");
        let log = t.root().join("log").display().to_string();
        let odd = BootEntry {
            label: "It's \"$x\"".into(),
            guid: ESP_GUID.into(),
            file: "\\EFI\\dfly\\loader.efi".into(),
        };
        let run = |uefi: &str, has: &str, makes: &str| {
            std::fs::create_dir_all(&bin).unwrap();
            let _ = std::fs::remove_file(&log);
            for (name, text) in [
                ("sysctl", format!("echo '{uefi}'")),
                ("kldload", String::new()),
                (
                    "mount",
                    format!("[ \"$1\" = -p ] || echo \"mount $*\" >>'{log}'"),
                ),
                ("umount", format!("echo \"umount $*\" >>'{log}'")),
                (
                    "efibootmgr",
                    format!(
                        "[ \"$1\" != -v ] || {{ echo '{has}'; exit 0; }}; echo \"efibootmgr $*\" >>'{log}'; {makes}"
                    ),
                ),
            ] {
                use std::os::unix::fs::PermissionsExt;
                let p = bin.join(name);
                std::fs::write(&p, format!("#!/bin/sh\n{text}\n")).unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let mut c = boot_entry_cmd(&odd, "/EFI/dfly/loader.efi", "/dev/vbd1s0");
            let mnt = c.argv.iter().position(|a| a.ends_with("/esp")).unwrap();
            c.argv[mnt] = t.root().join("esp").display().to_string();
            let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
            let out = std::process::Command::new(&c.argv[0])
                .args(&c.argv[1..])
                .env("PATH", path)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            (
                std::fs::read_to_string(&log).unwrap_or_default(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            )
        };
        let esp = t.root().join("esp").display().to_string();
        let made = format!(
            "mount -t msdos -o ro /dev/vbd1s0 {esp}\nefibootmgr -a -c -l {esp}/EFI/dfly/loader.efi -L It's \"$x\"\numount {esp}\n"
        );
        assert_eq!(
            run("map", "BootCurrent: 0001", "true"),
            (made.clone(), String::new())
        );
        let entry =
            format!("Boot0007* a HD(1,GPT,{ESP_GUID},0x28,0x7d8)/File(\\EFI\\dfly\\loader.efi)");
        assert_eq!(run("map", &entry, "true"), (String::new(), String::new()));
        let (did, said) = run("", "", "true");
        assert_eq!(did, "");
        assert!(
            said.starts_with("warning: this rescue system was started by BIOS, so"),
            "{said}"
        );
        let (did, said) = run("map", "", "exit 1");
        assert_eq!(did, made);
        assert!(said.starts_with("warning: efibootmgr failed, so"), "{said}");
    }

    /// The system on an MBR disk, its data on a second disk with a GPT: both
    /// in the dump and the plan.  The dump an older bko-holt made, with the
    /// data's partition named by its number, is refused though / is whole.
    #[test]
    fn an_mbr_system_with_a_gpt_data_disk() {
        let t = Tree::new("dfly-two");
        let mounts = "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n/dev/vbd1s3\t/data\tufs\trw\t2 2\n";
        let runner = dfly_runner(&t, FakeRunner::default())
            .with("sysctl -n kern.disks", "vbd0 vbd1\n")
            .with(
                "diskinfo /dev/vbd1",
                "/dev/vbd1 blksize=512 offset=0x0 size=0x1000000\n",
            )
            .with("mount -p", mounts)
            .with("sysctl -n machdep.efi_map", "\n")
            .with("dumpfs -m /dev/vbd0s1a", "newfs -b 32768 /dev/vbd0s1a\n")
            .with("dumpfs -m /dev/vbd1s3", "newfs -b 32768 /dev/vbd1s3\n")
            .with(
                "hammer2 pfs-list /",
                "Type ClusterId Label\nMASTER 2 ROOT\n",
            );
        t.file("/dev/vbd1", gpt_disk(crate::parttable::MS_BASIC_DATA));
        t.file("/etc/fstab", mounts);
        let mut v = dfly_report(&Sys::new(t.root(), Box::new(runner), true));
        assert_eq!(
            v.str_at(&["storage", "mounts", "2", "device"]),
            Some("vbd1s3")
        );
        let two = |v: &Value| {
            let l = Layout::from_json(v.clone()).unwrap();
            let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()])
            else {
                panic!();
            };
            let m = crate::load::target::Mapping {
                pairs: vec![("vbd0".into(), "sdq".into()), ("vbd1".into(), "sdr".into())],
                ..Default::default()
            };
            crate::load::commands::build(&l, &o, &m)
        };
        let b = two(&v);
        assert_eq!(b.problems, Vec::<String>::new());
        let text = text(&b);
        for c in [
            "newfs_hammer2 -L ROOT /dev/sdqs1d",
            "newfs -b 32768 /dev/sdrs3",
            "mount -t ufs -o rw /dev/sdrs3 /mnt/bko-target/data",
        ] {
            assert!(text.contains(c), "{c}: {text}");
        }
        for (i, old) in ["vbd1s1", "vbd1s2", "vbd1s4", "vbd1s5"].iter().enumerate() {
            v.at_mut(&["storage", "disks", "1", "partitions", &i.to_string()])
                .unwrap()
                .put("name", *old);
        }
        v.at_mut(&["storage", "mounts", "2"])
            .unwrap()
            .put("device", Value::Null);
        let p = problems(&Layout::from_json(v.clone()).unwrap());
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].text.starts_with("vbd1: an older bko-holt"), "{p:?}");
        // With nothing in use on it, that disk may be left out, and only it.
        for k in ["mounts", "fstab"] {
            if let Some(Value::Arr(a)) = v.at_mut(&["storage", k]) {
                a.pop();
            }
        }
        let l = Layout::from_json(v).unwrap();
        let p = problems(&l);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].text.contains("(--leave-out-disk vbd1)"), "{p:?}");
        let left = l.leave_out_disks(&["vbd1".to_string()]);
        assert_eq!(left.problems, Vec::<String>::new());
        assert_eq!(left.layout.disks.len(), 1);
        assert_eq!(layout_problems(&l, &["vbd1"]).len(), 0);
    }

    /// An unmounted ESP too big to keep comes back empty, as nothing puts
    /// `DragonFly`'s loader there: refused.
    #[test]
    fn an_esp_too_big_to_keep() {
        let t = Tree::new("dfly-gpt-big");
        let img = gpt_disk(crate::parttable::DRAGONFLY_LABEL64);
        let mut v = dfly_report(&gpt_sys(&t, img, UEFI, GPT_MOUNTS));
        let p = v
            .at_mut(&["storage", "disks", "0", "partitions", "0"])
            .unwrap();
        p.put("esp_image", Value::Null);
        if let Value::Obj(kv) = p {
            kv.retain(|(k, _)| k != "esp_image");
        }
        p.put("esp_image_too_big", true);
        let b = plan(&v, &[]);
        assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
        assert!(b.problems[0].contains("--accept-empty vbd0s0"));
    }

    /// Names by a disk's serial number: a warning, as another disk has none.
    #[test]
    fn serial_names_are_warned_of() {
        let t = Tree::new("dfly-gpt-serno");
        let img = gpt_disk(crate::parttable::DRAGONFLY_LABEL64);
        let mut v = dfly_report(&gpt_sys(&t, img, UEFI, GPT_MOUNTS));
        let warns = |v: &Value| {
            let b = plan(v, &[]);
            assert_eq!(b.problems, Vec::<String>::new());
            let n = b.notes.into_iter().find(|n| n.contains("serial number"));
            n.unwrap_or_default()
        };
        assert_eq!(warns(&v), "");
        v.at_mut(&["storage", "fstab", "1"])
            .unwrap()
            .put("spec", "/dev/serno/X1.s1a");
        assert!(
            warns(&v).starts_with("WARNING: the source's /etc/fstab names a disk by its serial")
        );
    }
}
