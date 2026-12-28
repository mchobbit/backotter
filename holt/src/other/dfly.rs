//! `DragonFly`'s report: disks from kern.disks and diskinfo, the MBR or GPT, each
//! `DragonFly` slice's disklabel64 (disklabel64 -r's text, kept for load's
//! disklabel64 -R), UFS (/boot) with dumpfs -m's newfs, HAMMER2 with its
//! PFS names, and the boot code.

use super::{Family, Found, RawDisk, found_json, open, read_disk};
use crate::bytes::{ByteSource, OffsetSource};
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
    let mut bs = None;
    let mut size = None;
    for w in text.split_whitespace() {
        if let Some(v) = w.strip_prefix("blksize=") {
            bs = v.parse().ok();
        } else if let Some(v) = w.strip_prefix("size=0x") {
            size = u64::from_str_radix(v, 16).ok();
        }
    }
    Some((bs?, size?))
}

/// A disklabel64 partition: letter, KiB offset from the data base, KiB
/// size, fstype.
#[derive(Debug, Clone, PartialEq)]
pub struct L64Part {
    pub letter: char,
    pub size_kib: u64,
    pub offset_kib: u64,
    pub fstype: String,
}

/// disklabel64 -r's text: the partitions' data base (bytes from the slice's
/// start) and the partitions (sizes and offsets in its display blocks of
/// 1 KiB).
pub fn parse_disklabel64(text: &str) -> (u64, Vec<L64Part>) {
    let mut base = 0;
    let mut block = 1024;
    let mut parts = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("partitions data base:") {
            base = v
                .split_whitespace()
                .next()
                .and_then(|h| u64::from_str_radix(h.trim_start_matches("0x"), 16).ok())
                .unwrap_or(0);
        } else if let Some(v) = t.strip_prefix("display block size:") {
            block = v
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(1024);
        } else if let Some((l, rest)) = t.split_once(':') {
            let mut c = l.chars();
            let (Some(letter), None) = (c.next(), c.next()) else {
                continue;
            };
            let f: Vec<&str> = rest.split_whitespace().collect();
            if !letter.is_ascii_lowercase() || f.len() < 3 {
                continue;
            }
            let (Ok(size), Ok(offset)) = (f[0].parse::<u64>(), f[1].parse::<u64>()) else {
                continue;
            };
            // The label is the disk's: a size or offset past 64 bits is no partition.
            let (Some(size_kib), Some(offset_kib)) = (
                size.checked_mul(block).map(|b| b / 1024),
                offset.checked_mul(block).map(|b| b / 1024),
            ) else {
                continue;
            };
            parts.push(L64Part {
                letter,
                size_kib,
                offset_kib,
                fstype: f[2].to_string(),
            });
        }
    }
    (base, parts)
}

/// Every whole disk, in kern.disks' order: but CD drives, vnode and memory
/// disks, and any diskinfo can't size.  Shared by dump and load's scan.
pub fn disks(sys: &Sys) -> Vec<RawDisk> {
    super::sysctl_disks(sys, "kern.disks")
        .split_whitespace()
        .filter(|n| {
            !["cd", "acd", "vn", "md"]
                .iter()
                .any(|p| n.starts_with(p) && n[p.len()..].chars().all(|c| c.is_ascii_digit()))
        })
        .filter_map(|n| {
            let args = [&*format!("/dev/{n}")];
            let (sector, size) = parse_diskinfo(&super::diskinfo(sys, &args, n)?)?;
            Some(RawDisk {
                name: n.to_string(),
                path: format!("/dev/{n}"),
                size,
                sector,
                model: None,
                serial: None,
            })
        })
        .collect()
}

/// The name of the slice for partition N of DISK's table: an MBR's s1 to s4
/// by its slot, a GPT's s0 on by its entry (N from 1), as the kernel's
/// `gptinit` has them.
pub fn slice_name(disk: &str, n: u32, gpt: bool) -> String {
    format!("{disk}s{}", slice_number(n, gpt))
}

pub(crate) fn is_gpt(t: &Table) -> bool {
    matches!(t, Table::Gpt { .. })
}

fn slice_number(n: u32, gpt: bool) -> u32 {
    if gpt { n.saturating_sub(1) } else { n }
}

/// The sector of SLICE with its disklabel64's fields (from `d_magic` on), if
/// it has one: in its first sectors, the second as disklabel64 writes it.
pub(crate) fn label64(slice: &dyn ByteSource) -> Option<Vec<u8>> {
    const DISKMAGIC64: u32 = 0xc446_4c59;
    (0..16u64)
        .filter_map(|i| slice.read_exact_at(i * 512, 512))
        .find(|b| crate::bytes::le32(b, 0) == DISKMAGIC64)
}

/// Whether to look for a disklabel64 on F, of table T: on an MBR's slice of
/// `DragonFly`'s type; on any of a GPT's, as the kernel does whatever its
/// type (gpt(8) puts one on a "`DragonFly` Label32").
pub(crate) fn may_have_label64(f: &Found, t: Option<&Table>) -> bool {
    t.is_some_and(is_gpt) || f.field("type") == Some("0x6c")
}

/// Whether this system started by UEFI: the kernel has the firmware's memory
/// map then, and by BIOS the sysctl is there but prints nothing.  None: no
/// answer.
pub(crate) fn by_uefi(sys: &Sys) -> Option<bool> {
    let map = sys.run("sysctl", &["-n", EFI_MAP])?;
    Some(!map.trim().is_empty())
}

const EFI_MAP: &str = "machdep.efi_map";

/// The partition a spec names: /dev/vbd0s1a, vbd0s1d@ROOT (a HAMMER2 PFS).
fn resolve(spec: &str, names: &[String]) -> Option<String> {
    let s = spec.strip_prefix("/dev/").unwrap_or(spec);
    let s = s.split('@').next()?;
    names.iter().any(|n| n == s).then(|| s.to_string())
}

/// `resolve`, by devfs's other names too (`MORE_NAMES`): device nodes of
/// their own, with the device number of the partition they are.
pub(crate) fn resolve_node(sys: &Sys, spec: &str, names: &[String]) -> Option<String> {
    if let Some(n) = resolve(spec, names) {
        return Some(n);
    }
    let s = spec.strip_prefix("/dev/").unwrap_or(spec);
    let s = s.split('@').next()?;
    if !MORE_NAMES.iter().any(|d| s.starts_with(d)) {
        return None;
    }
    let want = number(sys, s)?;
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

pub fn report(
    sys: &Sys,
    fam: Family,
    os: Option<&crate::osrel::OsRelease>,
    generated: &str,
) -> Value {
    let hostname = sys.run("hostname", &[]).map(|s| s.trim().to_string());
    let mut raw = disks(sys);
    raw.sort_by(|a, b| crate::sys::natural_cmp(&a.name, &b.name));
    let mount_list = mounts::parse_fstab(&super::listed(sys, "mount", &["-p"], super::NO_MOUNTS));
    #[derive(Debug)]
    struct Seen {
        d: RawDisk,
        found: Vec<Found>,
        labels: Vec<(u32, String, u64, Vec<L64Part>)>,
        lcontents: Vec<(String, u64, u64, L64Part, u32, Vec<Content>)>,
        table: Option<Table>,
    }
    let mut seen: Vec<Seen> = Vec::new();
    for d in raw {
        let Some(src) = open(sys, &d) else {
            sys.warn(format!("{}: can't read the disk", d.path));
            continue;
        };
        let n = d.name.as_str();
        let (table, mut found) = read_disk(&src, &d, &|k, t| slice_name(n, k, is_gpt(t)));
        // (Its slices are others: `dump_warnings`.)
        let its = Obj::new().set("partition_table", super::table_json(table.as_ref(), &d));
        if uses_mbr(&its.build()) {
            found.clear();
        }
        let gpt = table.as_ref().is_some_and(is_gpt);
        let mut labels = Vec::new();
        let mut lcontents = Vec::new();
        for f in &mut found {
            if !may_have_label64(f, table.as_ref()) {
                continue;
            }
            let slice = OffsetSource {
                inner: &src,
                start: f.start,
                len: f.size,
            };
            let labelled = label64(&slice).is_some();
            if gpt && !labelled {
                continue;
            }
            let number = slice_number(f.number, gpt);
            let Some(text) = sys.run("disklabel64", &["-r", &f.name]) else {
                sys.warn(format!(
                    "{}: disklabel64 can't read its label, so the partitions in it aren't in the dump",
                    f.name
                ));
                if labelled {
                    f.contents.clear();
                }
                continue;
            };
            // (A filesystem's signature under the label is a leftover.)
            f.contents.clear();
            let (base, parts) = parse_disklabel64(&text);
            for p in &parts {
                let (Some(start), Some(len)) = (
                    p.offset_kib
                        .checked_mul(1024)
                        .and_then(|o| o.checked_add(base))
                        .and_then(|o| o.checked_add(f.start)),
                    p.size_kib.checked_mul(1024),
                ) else {
                    sys.warn(format!(
                        "{}{}: disklabel64's offset or size doesn't fit in 64 bits",
                        f.name, p.letter
                    ));
                    continue;
                };
                let c = probe::probe_all(&OffsetSource {
                    inner: &src,
                    start,
                    len,
                });
                lcontents.push((
                    format!("{}{}", f.name, p.letter),
                    start,
                    len,
                    p.clone(),
                    number,
                    c,
                ));
            }
            labels.push((number, text, base, parts));
        }
        sys.warn_unread(&d.path, &src);
        seen.push(Seen {
            d,
            found,
            labels,
            lcontents,
            table,
        });
    }
    let all_names: Vec<String> = seen
        .iter()
        .flat_map(|s| {
            std::iter::once(s.d.name.clone())
                .chain(s.found.iter().map(|f| f.name.clone()))
                .chain(s.lcontents.iter().map(|l| l.0.clone()))
        })
        .collect();
    let node = |spec: &str| resolve_node(sys, spec, &all_names);
    // The mounted HAMMER2s and the labels of their PFSs.
    let mut volumes: Vec<(String, Vec<String>)> = Vec::new();
    for m in mount_list.iter().filter(|m| m.vfstype == "hammer2") {
        let Some(dev) = node(&m.spec).filter(|d| !volumes.iter().any(|(v, _)| v == d)) else {
            continue;
        };
        let pfs = sys.run("hammer2", &["pfs-list", &m.file]);
        let labels = pfs.unwrap_or_default();
        let labels = labels.lines().skip(1);
        let labels = labels.filter_map(|l| l.split_whitespace().nth(2).map(str::to_string));
        volumes.push((dev, labels.collect()));
    }
    // (@DATA is a PFS of a HAMMER2 that is mounted, here the only one with it.)
    let device = |spec: &str| {
        let Some(label) = spec.strip_prefix('@') else {
            return node(spec);
        };
        let mut with = volumes
            .iter()
            .filter(|(_, l)| l.iter().any(|l| l == label))
            .map(|(d, _)| d.clone());
        with.next().filter(|_| with.next().is_none())
    };
    let mounted_at = |name: &str| -> Vec<String> {
        let mut t: Vec<String> = mount_list
            .iter()
            .filter(|m| device(&m.spec).as_deref() == Some(name))
            .map(|m| m.file.clone())
            .collect();
        t.sort();
        t
    };
    // What load makes the filesystem on NAME again with.
    let remake = |name: &str, c: &[Content], o: &mut Obj| {
        let kind = c.first().map(|c| c.kind.as_ref());
        if kind == Some("ufs") {
            let dev = format!("/dev/{name}");
            if let Some(t) = sys.run("dumpfs", &["-m", &dev]) {
                o.put("newfs", super::freebsd::newfs_of(&t, &dev));
            }
        }
        if kind == Some("hammer2") {
            // Its PFSs, if it's mounted.
            if let Some((_, pfs)) = volumes.iter().find(|(d, _)| d == name) {
                o.put("pfs", pfs.clone());
            }
        }
    };
    let mut disks_json = Vec::new();
    for s in &seen {
        let src = open(sys, &s.d);
        let parts: Vec<Value> = s
            .found
            .iter()
            .map(|f| {
                let at = mounted_at(&f.name);
                let mut extra = Obj::new();
                if let Some(src) = &src {
                    super::esp_image(src, f, &at, &mut extra);
                }
                remake(&f.name, &f.contents, &mut extra);
                found_json(f, at, extra)
            })
            .collect();
        let lparts: Vec<Value> = s
            .lcontents
            .iter()
            .map(|(name, start, len, p, slice, c)| {
                let mut o = Obj::new()
                    .set("name", name.as_str())
                    .set("letter", p.letter.to_string())
                    .set("slice", *slice)
                    .set("start_bytes", *start)
                    .set("size_bytes", *len)
                    .set("fstype", p.fstype.as_str())
                    .set("content", probe::content_json(c));
                remake(name, c, &mut o);
                o.put("mounted_at", mounted_at(name));
                o.build()
            })
            .collect();
        let mut o = super::disk_obj(&s.d, "disk", Obj::new())
            .set("partition_table", super::table_json(s.table.as_ref(), &s.d))
            .set("partitions", parts)
            .set("label_partitions", lparts)
            .set(
                "disklabels64",
                s.labels
                    .iter()
                    .map(|(n, t, _, _)| Obj::new().set("slice", *n).set("text", t.as_str()).build())
                    .collect::<Vec<_>>(),
            );
        if let Some(t) = &s.table {
            o.put("boot_code", super::boot_code_json(t));
        }
        o.put("mounted_at", mounted_at(&s.d.name));
        disks_json.push(o.build());
    }
    let mut mounts_json: Vec<Value> = mount_list
        .iter()
        .map(|m| {
            Obj::new()
                .set("target", m.file.as_str())
                .set("source", m.spec.as_str())
                .set("fstype", m.vfstype.as_str())
                .set("options", m.options.as_str())
                .set("device", device(&m.spec))
                .build()
        })
        .collect();
    // Each mount's size and space used (RT10m).
    super::add_usage(&mut mounts_json, |t| sys.df_usage(t));
    let fstab = match sys.read_or_warn("/etc/fstab", mounts::FSTAB_SAYS) {
        Some(t) => Value::Arr(
            mounts::parse_fstab(&t)
                .iter()
                .map(|e| e.to_json(device(&e.spec).as_deref()))
                .collect(),
        ),
        None => Value::Null,
    };
    let swaps: Vec<Value> = super::swapctl_list(&super::swaps_listed(fam, sys))
        .into_iter()
        .map(|(file, size)| {
            Obj::new()
                .set("file", file)
                .set("size_bytes", size)
                .set("device", device(file))
                .build()
        })
        .collect();
    let storage = Obj::new()
        .set("disks", disks_json)
        .set("mounts", mounts_json)
        .set("swaps", swaps)
        .set("fstab", fstab);
    let so_far = Obj::new()
        .set("os", Obj::new().set("family", fam.name()))
        .set("storage", storage.clone())
        .build();
    for w in lost_notes(&so_far, false) {
        sys.warn(w);
    }
    for (at, dev) in mounted_fats(&so_far) {
        sys.warn(format!(
            "{at} ({dev}): DragonFly often misreads files on a mounted FAT filesystem (zeros for some of their data), so the backup may have damaged ones: unmount it, then dump and back up again; the dump keeps an unmounted EFI system partition whole"
        ));
    }
    let esp = seen.iter().flat_map(|s| &s.found).any(is_esp);
    let (firmware, evidence) = match by_uefi(sys) {
        Some(true) => (
            "uefi",
            format!("{EFI_MAP}: the kernel has the firmware's memory map"),
        ),
        Some(false) => ("bios", "DragonFly's boot0/boot1/boot2".to_string()),
        // No answer (an older kernel): without an ESP it can't have been UEFI.
        None if !esp => (
            "bios",
            format!("no {EFI_MAP} here, and no EFI system partition to start from"),
        ),
        None => (
            super::firmware_unknown(sys, "sysctl", &format!("`sysctl -n {EFI_MAP}`"), None),
            format!("no {EFI_MAP} here"),
        ),
    };
    let entries = (firmware == "uefi")
        .then(|| sys.run("efibootmgr", &["-v"]))
        .flatten();
    let fallback = firmware == "uefi" && seen.iter().any(|s| has_fallback(sys, &s.d, &s.found));
    if firmware == "uefi" && entries.is_none() && !fallback {
        sys.warn(format!(
            "efibootmgr doesn't list the firmware's boot entries, so the dump has none, and no EFI system partition here has {}: a restored system may need such an entry to start; load the kernel module it needs (kldload efirt), then dump again",
            crate::arch::X86_64.fallback
        ));
    }
    let boot = Obj::new()
        .set(
            "loader",
            Obj::new()
                .set("name", "dragonfly")
                .set("firmware", firmware)
                .set("evidence", vec![evidence]),
        )
        .set("loader_conf", sys.read("/boot/loader.conf"))
        // (It answers where the kernel has efirt.ko loaded.)
        .set_some("efibootmgr", entries)
        .set_some("efi_fallback", (firmware == "uefi").then_some(fallback));
    super::frame(sys, fam, os, generated, hostname, firmware, storage, boot)
}

/// Whether an EFI system partition of D's FOUND has the loader that firmware
/// starts without a boot entry; read from the slice, mounted or not.
fn has_fallback(sys: &Sys, d: &RawDisk, found: &[Found]) -> bool {
    let Some(src) = open(sys, d) else {
        return false;
    };
    found.iter().filter(|f| is_esp(f)).any(|f| {
        let part = OffsetSource {
            inner: &src,
            start: f.start,
            len: f.size,
        };
        let file =
            crate::fatfs::Volume::open(&part).and_then(|v| v.find(crate::arch::X86_64.fallback));
        matches!(file, Ok(Some(f)) if !f.dir)
    })
}

fn is_esp(f: &Found) -> bool {
    f.field("type")
        .is_some_and(|t| t.eq_ignore_ascii_case(crate::parttable::ESP) || t == "0xef")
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
        let runner = dfly_runner(t, runner);
        Sys::new(t.root(), Box::new(runner), true)
    }

    fn dfly_runner(
        t: &crate::testutil::Tree,
        runner: crate::sys::FakeRunner,
    ) -> crate::sys::FakeRunner {
        t.file("/dev/vbd0", dfly_disk());
        t.file("/etc/fstab", "vbd0s1d@ROOT\t/\thammer2\trw\t1\t1\n/dev/vbd0s1a\t/boot\tufs\trw\t2\t2\n/dev/vbd0s1b\tnone\tswap\tsw\t0\t0\n");
        t.file("/boot/loader.conf", "autoboot_delay=\"3\"\n");
        runner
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
            )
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
        assert_eq!(
            u(&["storage", "mounts", "0", "size_bytes"]),
            Some(1000 * 1024)
        );
        assert_eq!(
            u(&["storage", "mounts", "0", "used_bytes"]),
            Some(400 * 1024)
        );
        assert_eq!(
            u(&["storage", "mounts", "0", "available_bytes"]),
            Some(500 * 1024)
        );
        assert_eq!(at(&["storage", "mounts", "1", "size_bytes"]), None);
        assert_eq!(at(&["storage", "mounts", "2", "used_bytes"]), None);
        let calls = calls.borrow();
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with("df -Pk") && c.ends_with("/boot")),
            "{calls:?}"
        );
        assert!(
            !calls
                .iter()
                .any(|c| c.starts_with("df") && c.ends_with("/dev")),
            "{calls:?}"
        );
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
        let t = crate::testutil::Tree::new("dfly-lost");
        let runner = dfly_runner(&t, crate::sys::FakeRunner::default())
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
        let t = crate::testutil::Tree::new("dfly-whole");
        let mounts = "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n/dev/vbd1\t/data\tufs\trw\t2 2\n";
        let runner = dfly_runner(&t, crate::sys::FakeRunner::default())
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
        let t = crate::testutil::Tree::new("dfly-pfs");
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
        let t = crate::testutil::Tree::new("dfly-hand");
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
            let t = crate::testutil::Tree::new("dfly-usb");
            let fstab = "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n";
            let runner = dfly_runner(&t, crate::sys::FakeRunner::default())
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
        let t = crate::testutil::Tree::new("dfly-leftover");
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

    /// An ESP that wasn't mounted, with a line of fstab's without noauto: it
    /// comes back whole, and isn't mounted over its mount point's directory.
    #[test]
    fn an_unmounted_esp_is_not_mounted() {
        let t = crate::testutil::Tree::new("dfly-esp-line");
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
        let t = crate::testutil::Tree::new("dfly-late-ee");
        let mut img = gpt_disk(crate::parttable::DRAGONFLY_LABEL64);
        img[446..510].fill(0);
        crate::parttable::build::mbr_entry(&mut img[..512], 0, 0, 0xa5, 20480, 8192);
        crate::parttable::build::mbr_entry(&mut img[..512], 1, 0, 0xee, 1, 39);
        let mounts = "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\nvbd1s1@BIG\t/data\thammer2\trw\t2 2\n";
        let runner = dfly_runner(&t, crate::sys::FakeRunner::default())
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
        let t = crate::testutil::Tree::new("dfly-no-efirt");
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

    fn gpt_sys(
        t: &crate::testutil::Tree,
        img: Vec<u8>,
        efi_map: Option<&str>,
        mounts: &str,
    ) -> Sys {
        Sys::new(
            t.root(),
            Box::new(gpt_runner(t, img, efi_map, mounts)),
            true,
        )
    }

    fn gpt_runner(
        t: &crate::testutil::Tree,
        img: Vec<u8>,
        efi_map: Option<&str>,
        mounts: &str,
    ) -> crate::sys::FakeRunner {
        t.file("/dev/vbd0", img);
        t.file("/etc/fstab", format!("{mounts}/dev/vbd0s1b\tnone\tswap\tsw\t0\t0\n/dev/vbd0s0\t/boot/efi\tmsdos\trw,noauto\t0\t0\n"));
        t.file(
            "/boot/loader.conf",
            "vfs.root.mountfrom=\"hammer2:vbd0s1d@ROOT\"\n",
        );
        let mut r = crate::sys::FakeRunner::default()
            .with("hostname", "dfly6\n")
            .with("sysctl -n kern.disks", "vbd0\n")
            .with(
                "diskinfo /dev/vbd0",
                "/dev/vbd0 blksize=512 offset=0x0 size=0x1000000\n",
            )
            .with("mount -p", mounts)
            .with(
                "disklabel64 -r vbd0s1",
                LABEL64.split("  e:").next().unwrap(),
            )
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

    /// A GPT disk that starts by UEFI: slices by their entries from 0, the
    /// disklabel64 in the second, filesystems with no label, the unmounted
    /// ESP's bytes, and the plan that makes them all under those names.
    #[test]
    fn a_gpt_disk_by_uefi_and_its_plan() {
        let t = crate::testutil::Tree::new("dfly-gpt");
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
        let t = crate::testutil::Tree::new("dfly-gpt-bios");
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
        let t = crate::testutil::Tree::new("dfly-fw");
        let sys = gpt_sys(&t, gpt_disk(H2), None, GPT_MOUNTS);
        let v = dfly_report(&sys);
        assert_eq!(v.str_at(&["firmware", "mode"]), Some("unknown"));
        let t = crate::testutil::Tree::new("dfly-fw-mbr");
        let v = report(
            &dfly_sys(&t, crate::sys::FakeRunner::default()),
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
        let t = crate::testutil::Tree::new("dfly-gpt-old");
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
        let t = crate::testutil::Tree::new("dfly-entry");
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
        let t = crate::testutil::Tree::new("dfly-two");
        let mounts = "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n/dev/vbd1s3\t/data\tufs\trw\t2 2\n";
        let runner = dfly_runner(&t, crate::sys::FakeRunner::default())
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
        let t = crate::testutil::Tree::new("dfly-gpt-big");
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
        let t = crate::testutil::Tree::new("dfly-gpt-serno");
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
