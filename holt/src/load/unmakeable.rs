//! A disk whose partition table load can't make: the partition stage would
//! wipe every target, then stop at that one.  So the plan refuses the layout,
//! `dump` warns of it, and `--leave-out-disk` leaves the disk out
//! (`Layout::leave_out_disks`) where the system doesn't need it.
//!
//! Such a table is:
//!   - on Linux, an MBR with no partition: sfdisk writes the table but no
//!     boot code, and without either there is no table to read back
//!     (`parttable::read_table`).  The other systems' `write-table` writes the
//!     boot code with it, and such a dump always has some.
//!   - everywhere, one with a partition from sector 0, as the kernel shows for
//!     the MBR that `mkfs.vfat -I` puts in a FAT on the whole disk, and for an
//!     ISO image written to a disk: sfdisk and `write-table` refuse it.
//!   - on the other systems, one with an extended partition: `write-table`
//!     makes none.
//!   - there too, one with a partition past the target's end, as a disk copied
//!     to a smaller one has (`misfit`).
//!
//! The plan refuses the last two only where this run writes the table: one
//! that is on the target already stays.
//!
//! And a volume group with a PV on no device of the dump (`lost_pvs`), as one
//! is on a disk that keeps an older GPT: assemble would stop at its pvcreate.

use super::codes::{Problem, ProblemCode};
use super::commands::Builder;
use super::layout::{Disk, Layout};
use super::{trial, unbacked, writetable};
use crate::json::Value;
use crate::other::{Family, softraid};
use crate::report::human;
use crate::{rawpart, wholedisk};

/// The text KEY of V, if it has one.
fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get_str(key)
}

/// The list at PATH in V, empty where there is none.
fn arr<'a>(v: &'a Value, path: &[&str]) -> &'a [Value] {
    v.arr_at(path)
}

/// Why load can't make the table of the disk D of V, if it can't.
pub(crate) fn why(v: &Value, d: &Value) -> Option<String> {
    never(v, d).or_else(|| extended(v, d))
}

/// Whether `write-table` would write the table of the disk D of V: another
/// system's, and of a disk that load makes a table on.
fn by_write_table(v: &Value, d: &Value) -> bool {
    Family::of_layout(v).is_some() && !rawpart::unmapped_kind(d)
}

/// `why`, for an extended partition on a disk of another system.
fn extended(v: &Value, d: &Value) -> Option<String> {
    // autorewritten
    if !by_write_table(v, d) {
        return None;
    }
    let is = |p: &Value, key: &str| p.get_bool(key) == Some(true);
    let p = arr(d, &["partitions"])
        .iter()
        .find(|p| is(p, "extended") || is(p, "logical"))?;
    Some(format!(
        "its partition {} is an extended one, which load makes for Linux systems only",
        s(p, "name").unwrap_or_default()
    ))
}

/// What to do on the source about such a disk that the system needs.
const NO_EXTENDED: &str = "move what its logical partitions hold to primary ones or to another disk, and delete the extended one";

/// `why`, for the tables the plan refuses whatever this run does.
fn never(v: &Value, d: &Value) -> Option<String> {
    // autorewritten
    let table = d.str_at(&["partition_table", "type"])?;
    // (A disk that is a FAT itself is made as one: `wholedisk::fat_layout`.)
    if rawpart::unmapped_kind(d) || wholedisk::marked_fat(d) {
        return None;
    }
    let parts = arr(d, &["partitions"]);
    if let Some(p) = parts.iter().find(|p| starts_at_0(p)) {
        return Some(format!(
            "its partition {} starts at sector 0, over the table itself (a filesystem or an ISO image on the whole disk)",
            s(p, "name").unwrap_or_default()
        ));
    }
    let empty_mbr = matches!(table, "dos" | "mbr") && parts.is_empty();
    // (With boot code alone in the dump, load writes the sector itself.)
    let unreadable = Family::of_layout(v).is_none() && wholedisk::code_sector(d).is_none();
    (empty_mbr && unreadable).then(|| {
        "its table in the dump is an MBR with no partition (a filesystem or RAID member on the whole disk, or a table that is damaged or wiped)".to_string()
    })
}

/// Whether the partition P starts at sector 0: by its sector, or by its byte
/// where the dump has no sector.
fn starts_at_0(p: &Value) -> bool {
    let start = p.get_u64_lenient("start_lba");
    start.or_else(|| p.get_u64_lenient("start_bytes")) == Some(0)
}

/// The way out for the disk D whose table is an MBR with no partition and
/// that is a member of an md array with metadata 1.2, which leaves the first
/// 4 KiB alone: the table goes, the array stays (tested with it running:
/// the dump and the restore after are whole).  Not for a disk with a boot
/// loader there, which that signature starts.
fn clear_mbr(d: &Value) -> Option<String> {
    // autorewritten
    let content = d.get("content")?;
    let n = s(d, "name")?;
    let is_1_2 = |key: &str| s(content, key) == Some("1.2");
    let member = s(content, "type") == Some("linux_raid_member")
        && (is_1_2("metadata") || is_1_2("version"));
    let no_loader = matches!(
        d.str_at(&["boot_code", "kind"]),
        None | Some("none" | "unknown")
    );
    (member && no_loader && arr(d, &["partitions"]).is_empty()).then(|| {
        format!(
            "clear that table on the source, which the array doesn't use, on each member that has one (`wipefs /dev/{n}` lists what is on the disk; `wipefs -b -f -o 0x1fe /dev/{n}`, the offset it lists for dos and only that line, clears it with the array running and keeps a copy of it in root's home)"
        )
    })
}

/// More than a GPT's backup takes, after the last partition.
const GPT_BACKUP: u64 = 1 << 20;

/// Why `write-table` can't put the table of the disk D of V on a disk of
/// SIZE bytes, for another reason than `why`, and what to do then.
pub(crate) fn misfit(v: &Value, d: &Value, size: u64) -> Option<(String, String)> {
    // autorewritten
    let table = d.str_at(&["partition_table", "type"])?;
    if !by_write_table(v, d) || !matches!(table, "gpt" | "dos" | "mbr") {
        return None;
    }
    let refusal = writetable::check(d, size).err()?;
    let Some(enough) = bigger_that_fits(d, size) else {
        let way = "correct that table on the source, then dump and back up again";
        return Some((refusal, way.to_string()));
    };
    let past: Vec<&str> = arr(d, &["partitions"])
        .iter()
        .filter(|p| end_on(d, p).is_some_and(|end| end > size))
        .filter_map(|p| s(p, "name"))
        .collect();
    let why = if past.is_empty() {
        refusal
    } else {
        format!(
            "its partitions go past the end of a disk of {} ({})",
            human(size),
            past.join(", ")
        )
    };
    let way = format!(
        "use a disk of at least {} ({enough} bytes), or correct that table on the source (delete what is past its disk's end, if nothing needs it), then dump and back up again",
        human(enough)
    );
    Some((why, way))
}

/// A size over SIZE that `write-table` takes the table of the disk D on:
/// the end of its last partition, or `GPT_BACKUP` more.  None: more room is
/// no help.
fn bigger_that_fits(d: &Value, size: u64) -> Option<u64> {
    let ends = arr(d, &["partitions"]).iter().filter_map(|p| end_on(d, p));
    let last = ends.max().unwrap_or(0);
    [last, last.saturating_add(GPT_BACKUP)]
        .into_iter()
        .find(|&n| n > size && writetable::check(d, n).is_ok())
}

/// The byte of the disk D that its partition P ends before.
fn end_on(d: &Value, p: &Value) -> Option<u64> {
    let start = p.get_u64_lenient("start_lba")?;
    let end = start.checked_add(p.get_u64_lenient("sectors")?)?;
    end.checked_mul(writetable::sector_size(d))
}

/// The name of a device, without its /dev/, that E of a dump's list was given
/// (NAME).  HAMMER2's may come without one (da1s1d@USR).
fn given<'a>(e: &'a Value, name: &str) -> Option<&'a str> {
    let x = s(e, name)?;
    let hammer2 = s(e, "fstype").or_else(|| s(e, "type")) == Some("hammer2");
    x.strip_prefix("/dev/").or(hammer2.then_some(x))
}

/// FreeBSD's older name of its disk N, which a dump doesn't have: nda0 is
/// nvd0 too, and sdda0 mmcsd0.
fn alias(n: &str) -> Option<String> {
    [("nda", "nvd"), ("sdda", "mmcsd")]
        .into_iter()
        .find_map(|(driver, other)| Some(format!("{other}{}", n.strip_prefix(driver)?)))
}

/// Whether E, of a list of L's, is on L's disk N: by its device in the dump
/// (DEV), or, on another system, by the name it was given (NAME).  FreeBSD's
/// dump has no device for a partition of a slice's bsdlabel (/dev/ada1s1a),
/// nor for an `alias`.
fn is_on(l: &Layout, e: &Value, dev: &str, name: &str, n: &str) -> bool {
    // autorewritten
    let device = s(e, dev);
    if device.is_some_and(|d| l.on_disks(d, &[n.to_string()], 0)) {
        return true;
    }
    if Family::of_layout(&l.v).is_none() {
        return false;
    }
    let Some(part) = device.or_else(|| given(e, name)) else {
        return false;
    };
    // (A digit would go on with the unit's number: ada10s1 isn't on ada1.)
    let of = |disk: &str| {
        part.strip_prefix(disk)
            .is_some_and(|rest| rest.starts_with(|c: char| !c.is_ascii_digit()))
    };
    of(n) || alias(n).is_some_and(|other| of(&other))
}

/// The lists of what is mounted, or is by fstab, each with its fields for the
/// device, for the device's name there and for the path.
const MOUNTS: [(&str, [&str; 3]); 3] = [
    ("mounts", ["device", "source", "target"]),
    ("backup_sources", ["device", "source", "path"]),
    ("fstab", ["resolves_to", "spec", "file"]),
];

/// The entries of L's `MOUNTS`, each with the names of its fields.
fn mount_entries(l: &Layout) -> impl Iterator<Item = (&Value, [&'static str; 3])> {
    MOUNTS.into_iter().flat_map(move |(list, fields)| {
        let entries = l.arr(&["storage", list]).iter();
        entries.map(move |e| (e, fields))
    })
}

/// Where L's disk N, or a partition of it, was mounted or is by fstab, each
/// path once.
fn mounted(l: &Layout, n: &str) -> Vec<String> {
    // autorewritten
    let mut out: Vec<String> = Vec::new();
    for (e, [dev, name, at]) in mount_entries(l) {
        // (Not fstab's "none", a swap's.)
        let Some(path) = s(e, at).filter(|p| p.starts_with('/')) else {
            continue;
        };
        if !out.iter().any(|p| p == path) && is_on(l, e, dev, name, n) {
            out.push(path.to_string());
        }
    }
    out
}

/// The driver of the device N (`given`), up to the unit's number: da5s1a's
/// is da.  Of a label or a volume in a directory it's ufs/usr, mirror/gm.
fn driver(n: &str) -> &str {
    n.split(|c: char| c.is_ascii_digit()).next().unwrap_or(n)
}

/// Whether the device N (`given`) of FAM's system, which its dump has on none
/// of its disks, is on none: a FUSE filesystem's, a CD or floppy drive, a
/// memory disk, a ZFS volume (on its pool's disks), or a disk or partition by
/// its plain name, for the dump has every disk that was attached.  Not
/// NetBSD's dk7: a wedge may be on a raid.
fn is_elsewhere(fam: Family, n: &str) -> bool {
    // autorewritten
    let drives: &[&str] = match fam {
        Family::FreeBsd => &[
            "ada", "da", "nda", "nvd", "vtbd", "xbd", "mmcsd", "sdda", "aacd", "amrd", "idad",
            "ipsd", "mfid", "mfisyspd", "mlxd", "twed", "cd", "fd", "md",
        ],
        Family::DragonFly => &[
            "ad", "da", "nvme", "vbd", "vkd", "mmcsd", "aacd", "amrd", "idad", "ipsd", "mfid",
            "mlxd", "twed", "acd", "cd", "fd", "md",
        ],
        Family::NetBsd => &["wd", "sd", "ld", "xbd", "cd", "fd", "md"],
        Family::OpenBsd => &["sd", "wd", "cd", "fd", "rd"],
        _ => &[],
    };
    let driver = driver(n);
    drives.contains(&driver)
        || matches!(driver, "fuse" | "puffs")
        || n.starts_with("zvol/")
        || n.starts_with("ramdisk/")
}

/// What another system has mounted, or has by fstab, from a device that L's
/// dump has on none of its disks, but that may be on any: the path, and why.
/// FreeBSD's label or id of a partition in a slice's bsdlabel, a volume
/// (gmirror, NetBSD's raid), or an image file's device.
fn unplaced(l: &Layout) -> Vec<(String, String)> {
    // autorewritten
    let mut out = Vec::new();
    let Some(fam) = Family::of_layout(&l.v) else {
        return out;
    };
    for (e, [dev, name, at]) in mount_entries(l) {
        let (None, Some(path), Some(spec)) = (s(e, dev), s(e, at), s(e, name)) else {
            continue;
        };
        let device = given(e, name);
        let may_be_on_any = match device {
            Some(n) => !is_elsewhere(fam, n),
            // (No device, unless it's an id: tmpfs, a dataset, a server's.)
            None => spec.starts_with("NAME=") || softraid::duid_node(spec).is_some(),
        };
        if !may_be_on_any || l.disks.iter().any(|d| is_on(l, e, dev, name, &d.name)) {
            continue;
        }
        let why = if matches!(device.map(driver), Some("vnd" | "vn" | "lofi/")) {
            format!("{spec} is an image file's device, and that file may be there")
        } else {
            format!("{spec}, which the dump has on no disk")
        };
        out.push((path.to_string(), why));
    }
    out
}

/// Why the system L was dumped from needs its disk N, if it does: it can't
/// be left out then.
fn needed(l: &Layout, n: &str) -> Option<String> {
    // autorewritten
    let one = [n.to_string()];
    let on = |dev: &str| l.on_disks(dev, &one, 0);
    if let Some(stack) = stack_on(l, n, on) {
        return Some(stack);
    }
    let disk = l.disk(n)?;
    if holds_vdev(l, disk) {
        return Some("a ZFS pool's vdev is on it".to_string());
    }
    let mut logs = l.arr(&["storage", "xfs_external_logs"]).iter();
    if logs.any(|x| s(x, "log_device").is_some_and(on)) {
        return Some("another filesystem's log is on it".to_string());
    }
    if let Some(p) = mounted(l, n).iter().find(|p| is_systems(p)) {
        return Some(format!("the system's {p} is on it"));
    }
    if let Some((p, why)) = unplaced(l).iter().find(|(p, _)| is_systems(p)) {
        return Some(format!("the system's {p} may be on it ({why})"));
    }
    boots_alone(l, n).then(|| "the boot loader's first sector is on no other disk".to_string())
}

/// `needed`, for an md array, a volume, a volume group or a softraid volume
/// of L's that is on its disk N, even if on other disks too: the first.  ON:
/// whether a device is on N.
fn stack_on(l: &Layout, n: &str, on: impl Fn(&str) -> bool) -> Option<String> {
    // autorewritten
    for (list, what) in [("md_arrays", "the md array"), ("dm_devices", "the volume")] {
        let mut names = l
            .arr(&["storage", list])
            .iter()
            .filter_map(|x| s(x, "name"));
        // (ON says it of N itself too.)
        if let Some(x) = names.find(|x| *x != n && on(x)) {
            return Some(format!("{what} {x} is on it"));
        }
    }
    let has_pv = |vg: &&Value| {
        let mut pvs = arr(vg, &["physical_volumes"]).iter();
        pvs.any(|p| s(p, "device").is_some_and(&on))
    };
    let mut vgs = l.arr(&["storage", "lvm", "volume_groups"]).iter();
    if let Some(vg) = vgs.find(has_pv) {
        let name = s(vg, "name").unwrap_or_default();
        return Some(format!("the volume group {name} is on it"));
    }
    let has_chunk = |x: &&Value| {
        let chunks = arr(x, &["softraid", "chunks"]).iter();
        let mut under = chunks.chain(x.at(&["softraid", "key_disk"]));
        under.any(|c| c.as_str().is_some_and(&on))
    };
    let mut volumes = l.arr(&["storage", "softraid_volumes"]).iter();
    let x = volumes.find(has_chunk)?;
    let name = s(x, "name").unwrap_or_default();
    Some(format!("the softraid volume {name} is on it"))
}

/// Whether a ZFS pool's vdev is on DISK of L or on a partition of it, in GELI
/// too, or on a disklabel's partition.
fn holds_vdev(l: &Layout, disk: &Disk) -> bool {
    // autorewritten
    let zfs = Some("zfs_member");
    let in_geli = |name: &str| {
        let device = l.device(name);
        device.is_some_and(|d| d.str_at(&["geli", "content", "type"]) == zfs)
    };
    let on_label = |d: &Value| {
        let mut parts = arr(d, &["label_partitions"]).iter();
        parts.any(|p| p.str_at(&["content", "type"]) == zfs)
    };
    let mut parts = disk.parts.iter();
    s(&disk.content, "type") == zfs
        || in_geli(&disk.name)
        || parts.any(|p| s(&p.content, "type") == zfs || in_geli(&p.name))
        || l.device(&disk.name).is_some_and(on_label)
}

/// Whether the system can't do without what is mounted at PATH.
fn is_systems(path: &str) -> bool {
    let in_top = |top: &str| {
        let rest = path.strip_prefix(top);
        rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    matches!(path, "/" | "/efi" | "/esp" | "/var" | "/nix" | "/gnu")
        || ["/boot", "/usr", "/etc"].into_iter().any(in_top)
}

/// Whether N alone of L's disks has a boot loader's first sector, and the
/// system wasn't started by UEFI, as far as the dump says.
fn boots_alone(l: &Layout, n: &str) -> bool {
    // autorewritten
    if l.str_at(&["firmware", "mode"]) == Some("uefi") {
        return false;
    }
    let other = Family::of_layout(&l.v).is_some();
    let has_loader = |d: &&Value| match d.str_at(&["boot_code", "kind"]) {
        Some("grub2" | "grub-legacy" | "syslinux" | "lilo") => true,
        // (Another system's own code is one, whatever it is called.)
        Some(kind) => other && kind != "none",
        None => false,
    };
    let mut disks = l.arr(&["storage", "disks"]).iter().filter(has_loader);
    disks.next().is_some_and(|d| s(d, "name") == Some(n)) && disks.next().is_none()
}

/// Whether --leave-out-disk may leave out the disk N of L, of a system that
/// is no tree of its own: only one load can't make, and the system doesn't
/// need.  The note that says what comes of it, or why not.
pub(crate) fn leave_out(l: &Layout, n: &str) -> Option<Result<String, String>> {
    // autorewritten
    let mut disks = l.arr(&["storage", "disks"]).iter();
    why(&l.v, disks.find(|d| s(d, "name") == Some(n))?)?;
    if let Some(need) = needed(l, n) {
        return Some(Err(need));
    }
    let at = mounted(l, n).join(", ");
    let mut said = if at.is_empty() {
        String::new()
    } else {
        format!(
            "; it was mounted at {at}, or is by fstab: what the backup has under {at} is restored into the filesystem above, which needs the room for it"
        )
    };
    if was_swap(l, n) {
        said += "; it was swap";
    }
    let option = if Family::of_layout(&l.v).is_some() {
        "noauto"
    } else {
        "nofail"
    };
    Some(Ok(format!(
        "{said}; the restored fstab's lines for it stay, if it has any: take them out, or give them {option}, before booting without that disk"
    )))
}

/// Whether L's disk N, or a partition of it, was swap or is by fstab.
fn was_swap(l: &Layout, n: &str) -> bool {
    let mut swaps = l.arr(&["storage", "swaps"]).iter();
    let mut fstab = l.arr(&["storage", "fstab"]).iter();
    swaps.any(|e| is_on(l, e, "device", "file", n))
        || fstab.any(|e| s(e, "type") == Some("swap") && is_on(l, e, "resolves_to", "spec", n))
}

/// How to clear the older GPT under what is on N itself, a THING ("disk" or
/// "array"), none of whose partitions the kernel shows (tested with a volume
/// group in use on it: the dump and the restore after are whole).
pub(crate) fn clear_table(n: &str, thing: &str) -> String {
    format!(
        "clear what is left of the table on the source, if none of its partitions is wanted (`wipefs /dev/{n}` lists what is on the {thing}; `wipefs -b -f -o OFFSET /dev/{n}` for only the gpt lines, never another's, clears one and keeps a copy of it in root's home)"
    )
}

/// What load says besides, of a disk that an older dump lacks the content
/// of (`crate::wholedisk`).  No date: the bko-holt that says it is one that
/// dumps such a disk, whatever its build.
pub(crate) const NEWER: &str = "; an older bko-holt made this dump, and one as new as this dumps what is on such a disk itself: dump again with this one first, which may be all it takes";

/// `NEWER`, where an older bko-holt made the dump V (its `tool.features`).
pub(crate) fn newer(v: &Value) -> &'static str {
    if wholedisk::older(v) { NEWER } else { "" }
}

/// Whether a dump made now may have what is on D, whose table load can't
/// make (`why`): its content, where load can make that, or the code of an
/// MBR alone (`crate::wholedisk`: `content`, `code_only`).
fn newer_may(d: &Value) -> bool {
    let content = d.get("content").filter(|c| !c.is_null());
    let has_something = match d.str_at(&["boot_code", "kind"]) {
        Some("unknown" | "windows" | "syslinux") => true,
        None | Some("none") => content.is_some(),
        Some(_) => false,
    };
    has_something && !content.is_some_and(trial::refuses)
}

/// A PV that is on no device of the dump.
pub(crate) struct LostPv {
    vg: String,
    /// The PV's name in the group's metadata; or, where the dump has none
    /// of the group's PVs and so not the group, its LVs' devices.
    pv: Result<String, Vec<String>>,
    /// The disks and md arrays with a GPT and no partition it may be on, each
    /// with what it is ("disk", "array").
    on: Vec<(String, &'static str)>,
    /// An LV of the group is on them, rather than the size LVM has for the
    /// PV being theirs.
    sure: bool,
}

impl LostPv {
    /// What is wrong, to start a sentence with.
    fn says(&self) -> String {
        let g = &self.vg;
        match &self.pv {
            Ok(pv) => format!("volume group {g}: its PV {pv} is on no device of the dump"),
            Err(lvs) => format!(
                "volume group {g} ({}) isn't in the dump, nor is the PV it is on",
                lvs.join(", ")
            ),
        }
    }

    /// The cause, if a disk fits, and the way out.
    fn way(&self) -> String {
        // autorewritten
        let gone = format!(
            "attach the disk it is on, or, if that is gone for good, take it out of the group on the source (`vgreduce --removemissing {}`)",
            self.vg
        );
        if self.on.is_empty() {
            return gone;
        }
        let clear: Vec<String> = self.on.iter().map(|(n, t)| clear_table(n, t)).collect();
        let (is, or) = if self.sure {
            ("is", String::new())
        } else {
            ("may be", format!("; or, if it isn't there, {gone}"))
        };
        format!(
            "it {is} on {}, which has a GPT with no partition, an older one's remains, so the dump has that table and not the PV: {}{or}",
            self.places(),
            clear.join("; or ")
        )
    }

    /// `on` in words: "the disk sdb or sdc", "the disk sdb or the array md0".
    fn places(&self) -> String {
        // autorewritten
        let mut kinds: Vec<String> = Vec::new();
        for thing in ["disk", "array"] {
            let of = self.on.iter().filter(|(_, t)| *t == thing);
            let names: Vec<&str> = of.map(|(n, _)| n.as_str()).collect();
            if !names.is_empty() {
                kinds.push(format!("the {thing} {}", names.join(" or ")));
            }
        }
        kinds.join(" or ")
    }
}

/// A disk or an md array with a GPT and nothing else, as the dump has one
/// whose PV an older GPT hides.
#[derive(Clone, Copy)]
struct BareGpt<'a> {
    name: &'a str,
    /// "disk" or "array".
    thing: &'static str,
    size: Option<u64>,
}

/// The disks and then the md arrays of V that are such.
fn bare_gpts(v: &Value) -> Vec<BareGpt<'_>> {
    // autorewritten
    let bare = |d: &Value| {
        matches!(s(d, "kind"), None | Some("disk" | "md"))
            && d.str_at(&["partition_table", "type"]) == Some("gpt")
            && d.get("content").is_none_or(Value::is_null)
            && arr(d, &["partitions"]).is_empty()
    };
    let mut out = Vec::new();
    for (list, thing) in [("disks", "disk"), ("md_arrays", "array")] {
        for d in arr(v, &["storage", list]).iter().filter(|d| bare(d)) {
            if let Some(name) = s(d, "name") {
                let size = d.get_u64_lenient("size_bytes");
                out.push(BareGpt { name, thing, size });
            }
        }
    }
    out
}

/// The volume group that the mapped device D is an LV of.
fn vg_of(d: &Value) -> Option<&str> {
    d.str_at(&["dm", "vg"])
}

/// Those of GPTS that an LV of the group VG, one of the mapped devices DMS,
/// is on.
fn with_lvs<'a>(gpts: &[BareGpt<'a>], dms: &[Value], vg: &str) -> Vec<BareGpt<'a>> {
    let lvs = dms.iter().filter(|d| vg_of(d) == Some(vg));
    let slaves: Vec<&str> = lvs
        .flat_map(|d| arr(d, &["slaves"]))
        .filter_map(Value::as_str)
        .collect();
    let under = gpts.iter().filter(|g| slaves.contains(&g.name));
    under.copied().collect()
}

/// Which of GPTS the lost PV may be on.  Those an LV of its group is on,
/// `LVS_ON`, say so; of several, or with none, the size LVM has for it does.
fn may_hold<'a>(pv: &Value, lvs_on: &[BareGpt<'a>], gpts: &[BareGpt<'a>]) -> Vec<BareGpt<'a>> {
    let size = pv.get_u64_lenient("dev_size_bytes");
    let mut sized = if lvs_on.is_empty() { gpts } else { lvs_on }.to_vec();
    sized.retain(|g| size.is_some() && g.size == size);
    if sized.is_empty() {
        lvs_on.to_vec()
    } else {
        sized
    }
}

/// GPTS as `LostPv` has them.
fn named(gpts: &[BareGpt<'_>]) -> Vec<(String, &'static str)> {
    gpts.iter().map(|g| (g.name.to_string(), g.thing)).collect()
}

/// The PVs of V's volume groups that are on no device of the dump.  Not of
/// a group in a raw volume, whose bytes come back with it: load asks
/// `Builder::in_raw_volumes`.
pub(crate) fn lost_pvs(v: &Value) -> Vec<LostPv> {
    // autorewritten
    let gpts = bare_gpts(v);
    let dms = arr(v, &["storage", "dm_devices"]);
    let vgs = arr(v, &["storage", "lvm", "volume_groups"]);
    let mut out: Vec<LostPv> = Vec::new();
    for vg in vgs {
        let name = s(vg, "name").unwrap_or_default();
        let lvs_on = with_lvs(&gpts, dms, name);
        for pv in arr(vg, &["physical_volumes"]) {
            if s(pv, "device").is_some_and(|d| !d.is_empty()) {
                continue;
            }
            out.push(LostPv {
                vg: name.to_string(),
                pv: Ok(s(pv, "name").unwrap_or("(unnamed)").to_string()),
                on: named(&may_hold(pv, &lvs_on, &gpts)),
                sure: !lvs_on.is_empty(),
            });
        }
    }
    // The groups the dump lacks, each once, by its LVs.
    for vg in dms.iter().filter_map(vg_of) {
        let there = vgs.iter().any(|x| s(x, "name") == Some(vg));
        // (Said already, by another LV; or a group with no name in the dump,
        // which is there as "".)
        if there || out.iter().any(|p| p.vg == vg) {
            continue;
        }
        let lvs_on = with_lvs(&gpts, dms, vg);
        if lvs_on.is_empty() {
            continue;
        }
        let lvs = dms.iter().filter(|d| vg_of(d) == Some(vg));
        let names = lvs.map(|d| s(d, "name").unwrap_or_default().to_string());
        out.push(LostPv {
            vg: vg.to_string(),
            pv: Err(names.collect()),
            on: named(&lvs_on),
            sure: true,
        });
    }
    out
}

/// The disks and md arrays `lost_pvs` names.
pub(crate) fn disks_of_lost_pvs(v: &Value) -> Vec<String> {
    let on = lost_pvs(v).into_iter().flat_map(|p| p.on);
    on.map(|(n, _)| n).collect()
}

/// `dump`'s warnings for the report V, each with the option that answers it, if
/// bko-rescue and the stick offer that (`unbacked::way_without`).
pub(crate) fn dump_warnings(v: &Value) -> Vec<(String, Option<&'static str>)> {
    // autorewritten
    let layout = Layout::from_json(v.clone()).ok();
    let disks = arr(v, &["storage", "disks"]).iter();
    let mut out: Vec<_> = disks
        .filter_map(|d| disk_warning(v, layout.as_ref(), d))
        .collect();
    out.extend(lost_pvs(v).iter().map(|p| {
        let text = format!(
            "{}: bko-holt load can't make that group again, and refuses this layout; {}; then dump and back up again",
            p.says(),
            p.way()
        );
        (text, None)
    }));
    out
}

/// `dump_warnings`' for the disk D of V.  LAYOUT is V as load takes it, where
/// it takes it.
fn disk_warning(
    v: &Value,
    layout: Option<&Layout>,
    d: &Value,
) -> Option<(String, Option<&'static str>)> {
    // autorewritten
    let n = s(d, "name")?;
    if let Some(why) = never(v, d) {
        return Some(never_warning(layout, d, n, &why));
    }
    let text = if let Some(why) = extended(v, d) {
        format!(
            "{n}: {why}: bko-holt load refuses this layout, unless the system needs nothing on that disk and load is run by hand and told to leave it out (--leave-out-disk {n}); {NO_EXTENDED}, then dump and back up again"
        )
    } else {
        let (why, way) = misfit(v, d, d.get_u64_lenient("size_bytes")?)?;
        format!(
            "{n}: {why}: bko-holt load can't write that table on a disk of the same size, and refuses this layout there; {way}"
        )
    };
    Some((text, None))
}

/// `disk_warning`, for the disk D, named N, whose table load can never make
/// for the reason WHY (`never`).
fn never_warning(
    layout: Option<&Layout>,
    d: &Value,
    n: &str,
    why: &str,
) -> (String, Option<&'static str>) {
    // autorewritten
    let refuses =
        format!("{n}: {why}: bko-holt load can't make such a table again, and refuses this layout");
    let without = layout.and_then(|l| unbacked::way_without(l, n));
    let option = matches!(without, Some(Ok(_))).then_some("--leave-out-disk");
    let text = match (without, clear_mbr(d)) {
        (Some(Ok(with)), Some(clear)) => format!(
            "{refuses} unless told to {}; or {clear}, then dump and back up again",
            leave_together(&with)
        ),
        (Some(Ok(with)), None) => {
            let flags = with.join(" --exclude-disk ");
            let them = if with.len() == 1 { "it" } else { "them" };
            format!(
                "{refuses} unless told to {}; {ELSEWHERE} (--exclude-disk {flags} leaves {them} out)",
                leave_together(&with)
            )
        }
        (Some(Err(Some(todo))), _) => format!("{refuses}; {todo}"),
        (_, Some(clear)) => format!("{refuses}; {clear}, then dump and back up again"),
        (Some(Err(None)), None) => {
            format!("{refuses}; {IN_BACKUP}: {MOVE}, then dump and back up again")
        }
        (None, None) => format!(
            "{refuses} unless it is run by hand and told to leave that disk out (--leave-out-disk {n}); {ELSEWHERE} (--exclude-disk {n} leaves it out)"
        ),
    };
    (text, option)
}

/// What to do on the source about what such a disk holds, before dumping again.
const ELSEWHERE: &str = "if it holds anything wanted, move that to a filesystem on a partition, or on a disk with no table; then, or if it doesn't, dump again";
/// The same, shorter, where the disk can't be left out.
const MOVE: &str = "make that anew on a partition, or on a disk with no table";
/// Why a disk of a system whose backup is its own tree stays.
const IN_BACKUP: &str = "the backup has something of it, so it can't be left out";

/// Why several of its disks can only be left out together.
const TOGETHER: &str = "as parts of the same array, volume group, filesystem or pool are on them";

/// To leave out the disks WITH, together, within a sentence.
fn leave_together(with: &[String]) -> String {
    let flags = with.join(" --leave-out-disk ");
    match with {
        [_] => format!("leave that disk out (--leave-out-disk {flags})"),
        _ => format!(
            "leave out {} together (--leave-out-disk {flags}), {TOGETHER}",
            with.join(" and ")
        ),
    }
}

impl Builder<'_> {
    /// The plan's problem for the group VG where a PV of it is on no device
    /// of the dump; whether there is one.
    pub(crate) fn lost_pv_problems(&mut self, vg: &str) -> bool {
        // autorewritten
        let v = &self.layout.v;
        let mut lost = lost_pvs(v);
        lost.retain(|p| p.vg == vg);
        for p in &lost {
            // (No disk is there for it: a newer dump would find none either.)
            let again = if p.on.is_empty() { "" } else { newer(v) };
            let text = format!(
                "{}, so load can't make the group again: the restore would stop there with the disks wiped; {}; then dump and back up again{again}",
                p.says(),
                p.way()
            );
            self.coded(Problem::new(ProblemCode::Unsupported, text).with("vg", vg));
        }
        !lost.is_empty()
    }

    /// `lost_pv_problems` for the LV SRC, whose group the dump lacks: once
    /// for all of a group's.  Whether it is such an LV.
    pub(crate) fn lost_group(&mut self, src: &str) -> bool {
        let has_src = |p: &LostPv| matches!(&p.pv, Err(lvs) if lvs.iter().any(|lv| lv == src));
        let Some(p) = lost_pvs(&self.layout.v).into_iter().find(has_src) else {
            return false;
        };
        if self.lost_said.insert(p.vg.clone()) {
            self.lost_pv_problems(&p.vg);
        }
        true
    }

    /// The plan's problem where this run writes the table of the disk D,
    /// named N, on a target that `misfit` says can't have it.  (A target
    /// smaller than the source is `target_too_small`.)
    fn misfit_problem(&mut self, d: &Value, n: &str) {
        // autorewritten
        let m = self.names.mapping;
        let source = d.get_u64_lenient("size_bytes").unwrap_or(0);
        let Some(&(_, size)) = m.target_bytes.iter().find(|(src, _)| src == n) else {
            return;
        };
        if !m.partition_runs || size < source {
            return;
        }
        let Some((why, way)) = misfit(&self.layout.v, d, size) else {
            return;
        };
        let text = format!(
            "{n} -> /dev/{}: {why}: load can't write the source's partition table there, and the restore would stop there with the disks wiped; {way}",
            m.target_of(n).unwrap_or_default()
        );
        self.coded(Problem::new(ProblemCode::Unsupported, text).with("disk", n));
    }

    /// The plan's problem for each disk whose table load can't make.
    pub(crate) fn unmakeable_problems(&mut self) {
        // autorewritten
        let v = &self.layout.v;
        for d in self.layout.arr(&["storage", "disks"]) {
            let Some(n) = s(d, "name") else { continue };
            if let Some(why) = never(v, d) {
                self.unmakeable_problem(d, n, &why, MOVE);
            } else if let Some(why) = extended(v, d) {
                if self.extended_counts(n) {
                    self.unmakeable_problem(d, n, &why, NO_EXTENDED);
                }
            } else {
                self.misfit_problem(d, n);
            }
        }
    }

    /// Whether the plan refuses an extended partition on the disk N: one on a
    /// table this run doesn't write stays, and Haiku's / in one
    /// other/haiku.rs has refused.
    fn extended_counts(&self, n: &str) -> bool {
        let m = self.names.mapping;
        let written = m.partition_runs || m.target_of(n).is_none();
        let refused =
            |p: &Problem| p.code == ProblemCode::Unsupported && p.str_field("disk") == Some(n);
        written && !m.problems.iter().any(refused)
    }

    /// The plan's problem for the disk D, named N, whose table load can't make
    /// for WHY; ANEW is what to do on the source where the disk has to stay.
    fn unmakeable_problem(&mut self, d: &Value, n: &str, why: &str, anew: &str) {
        // autorewritten
        let way = self.way_out(d, n, anew);
        let again = if newer_may(d) {
            newer(&self.layout.v)
        } else {
            ""
        };
        let text = format!(
            "{n}: {why}: load can't make such a table, and the restore would stop there with the disks wiped; {way}{again}"
        );
        self.coded(Problem::new(ProblemCode::Unsupported, text).with("disk", n));
    }

    /// `unmakeable_problem`'s way out: to leave the disk out, or what to do
    /// first where that can't be.
    fn way_out(&self, d: &Value, n: &str, anew: &str) -> String {
        // autorewritten
        // (Of the disks of a system whose backup is its own tree
        // bko-rescue and the stick ask, by `disk_not_in_backup`.)
        match unbacked::way_without(self.layout, n) {
            Some(Ok(with)) => {
                let flags = with.join(" --leave-out-disk ");
                let those = if with.len() == 1 {
                    "that disk".to_string()
                } else {
                    format!("those disks, {TOGETHER}")
                };
                return format!("give load --leave-out-disk {flags} to restore without {those}");
            }
            Some(Err(Some(todo))) => return todo,
            Some(Err(None)) => return format!("{IN_BACKUP}: {anew}, then dump and back up again"),
            None => {}
        }
        if let Some(Err(need)) = leave_out(self.layout, n) {
            let clear = clear_mbr(d);
            let fix = clear.as_deref().unwrap_or(anew);
            return format!("{need}, so it can't be left out: {fix}, then dump and back up again");
        }
        let at = mounted(self.layout, n);
        let but = if at.is_empty() {
            String::new()
        } else {
            format!(
                " (what the backup has under {} is then restored into the filesystem above)",
                at.join(", ")
            )
        };
        format!(
            "give load --leave-out-disk {n} to restore without that disk{but}; bko-rescue and the rescue stick don't offer that: run bko-holt load by hand, in a shell"
        )
    }
}
