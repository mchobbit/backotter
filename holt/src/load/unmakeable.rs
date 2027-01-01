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
//! `dump` warns here too of the groups that LVM won't make or activate
//! (load/unseen.rs `refusals`).

use super::codes::{Problem, ProblemCode};
use super::commands::Builder;
use super::layout::{Disk, Layout};
use super::{rewrite, trial, unbacked, writetable};
use crate::json::Value;
use crate::other::{Family, dfly, softraid};
use crate::report::human;
use crate::{rawpart, store, wholedisk};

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
pub(crate) const MOUNTS: [(&str, [&str; 3]); 3] = [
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
        Family::DragonFly => &["acd", "cd", "fd", "md"],
        Family::NetBsd => &["wd", "sd", "ld", "xbd", "cd", "fd", "md"],
        Family::OpenBsd => &["sd", "wd", "cd", "fd", "rd"],
        _ => &[],
    };
    let driver = driver(n);
    drives.contains(&driver)
        || (fam == Family::DragonFly && dfly::DISK_DRIVERS.contains(&driver))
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
    if has_only_esp(l, n) {
        return Some("the only EFI system partition is on it".to_string());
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
pub(crate) fn is_systems(path: &str) -> bool {
    let in_top = |top: &str| {
        let rest = path.strip_prefix(top);
        rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    matches!(path, "/" | "/efi" | "/esp" | "/var" | "/nix" | "/gnu")
        || ["/boot", "/usr", "/etc"].into_iter().any(in_top)
}

/// Whether L's system is a `DragonFly` that was started by UEFI, and N alone
/// of its disks has an EFI system partition.
fn has_only_esp(l: &Layout, n: &str) -> bool {
    if l.str_at(&["firmware", "mode"]) != Some("uefi")
        || Family::of_layout(&l.v) != Some(Family::DragonFly)
    {
        return false;
    }
    let has_esp = |d: &&Value| arr(d, &["partitions"]).iter().any(unbacked::is_esp);
    let mut disks = l.arr(&["storage", "disks"]).iter().filter(has_esp);
    disks.next().is_some_and(|d| s(d, "name") == Some(n)) && disks.next().is_none()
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

/// What NixOS or Guix System, dumped in L, needs before it starts without
/// its disk N, if its initrd mounts something from there: what fstab says so
/// of (NixOS's: /nix/store, /var/lib and /var/log among them), and the store,
/// which Guix's fstab doesn't say it of.  That is built into the initrd, and
/// fstab is made anew, so a change to fstab, as `leave_out` advises, doesn't
/// help there.  (Elsewhere systemd's initrd reads the restored fstab.)
fn start_without(l: &Layout, n: &str) -> Option<String> {
    let system = store::system(l.str_at(&["os", "id"]))?;
    let by_fstab = |path: &str| {
        let mut fstab = l.arr(&["storage", "fstab"]).iter();
        fstab.any(|e| s(e, "file") == Some(path) && s(e, "options").is_some_and(rewrite::in_initrd))
    };
    let mut at = mounted(l, n);
    at.retain(|p| p == system.store || by_fstab(p));
    if at.is_empty() {
        return None;
    }
    let (name, how) = (system.name, system.without_a_disk);
    Some(format!(
        "without that disk the restored {name} won't start by itself until its configuration is changed (with the old disk still attached it may), as its initrd mounts {} by what was built into it: {how}; editing /etc/fstab doesn't help, as {name} makes it anew",
        at.join(", ")
    ))
}

/// Whether --leave-out-disk may leave out the disk N of L, of a system that
/// is no tree of its own: only one load can't make, or whose partitions a
/// `DragonFly` dump doesn't have right (`dfly::unread`), or that had something
/// mounted that load refuses the layout for (`dfly::has_refused`: a backup
/// drive), and the system doesn't need.  The note that says what comes of it,
/// or why not.
pub(crate) fn leave_out(l: &Layout, n: &str) -> Option<Result<String, String>> {
    // autorewritten
    let mut disks = l.arr(&["storage", "disks"]).iter();
    let disk = disks.find(|d| s(d, "name") == Some(n))?;
    if dfly::unread(&l.v, disk).is_none() && !dfly::has_refused(l, n) {
        why(&l.v, disk)?;
    }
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
    if let Some(start) = start_without(l, n) {
        return Some(Ok(format!("{said}; {start}")));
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
    out.extend(layout.iter().flat_map(super::unseen::dump_warnings));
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
        (None, None) => {
            let start = layout.filter(|l| needed(l, n).is_none());
            let start = start.and_then(|l| start_without(l, n));
            let start = start.map_or(String::new(), |s| format!("; {s}"));
            format!(
                "{refuses} unless it is run by hand and told to leave that disk out (--leave-out-disk {n}); {ELSEWHERE} (--exclude-disk {n} leaves it out){start}"
            )
        }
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
        let start = start_without(self.layout, n).map_or(String::new(), |s| format!("; {s}"));
        format!(
            "give load --leave-out-disk {n} to restore without that disk{but}{start}; bko-rescue and the rescue stick don't offer that: run bko-holt load by hand, in a shell"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::load::target::Mapping;
    use crate::load::{Parsed, commands, parse_args};

    const MIB: u64 = 1 << 20;

    fn json(text: &str) -> Value {
        parse(text).unwrap_or_else(|e| panic!("{e:?}: {text}"))
    }

    /// The dump of a system of FAMILY ("linux" is none of `Family`'s) with the
    /// lists STORAGE, and MORE beside them.
    fn dump_with(family: &str, storage: &str, more: &str) -> Value {
        json(&format!(
            r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13", "family": "{family}"}}, "storage": {{{storage}}}{more}}}"#
        ))
    }

    fn dump(family: &str, storage: &str) -> Value {
        dump_with(family, storage, "")
    }

    fn layout(family: &str, storage: &str) -> Layout {
        Layout::from_json(dump(family, storage)).unwrap()
    }

    /// A disk of 8 MiB, with the fields MORE.
    fn disk(name: &str, more: &str) -> String {
        format!(r#"{{"name": "{name}", "kind": "disk", "size_bytes": 8388608, {more}}}"#)
    }

    /// The fields of a disk whose table is an MBR with no partition.
    const EMPTY_MBR: &str = r#""partition_table": {"type": "dos"}, "partitions": []"#;
    /// Of one with an older GPT's remains.
    const BARE_GPT: &str = r#""partition_table": {"type": "gpt"}, "partitions": []"#;
    /// Of one with a table that load makes.
    const GOOD: &str = r#""partition_table": {"type": "dos"}, "partitions": [{"name": "sda1", "number": 1, "start_lba": 2048, "sectors": 4096, "type": "0x83"}]"#;
    /// Of one in an array that leaves its first sectors alone.
    const MEMBER: &str = r#""content": {"type": "linux_raid_member", "metadata": "1.2"}, "partition_table": {"type": "dos"}, "partitions": []"#;

    /// What a dump has besides that no older bko-holt made.
    const NEW: &str = r#", "tool": {"features": ["whole_disk_content"]}"#;

    const IS_EMPTY: &str = "its table in the dump is an MBR with no partition (a filesystem or RAID member on the whole disk, or a table that is damaged or wiped)";
    const AT_0: &str = "its partition sdb1 starts at sector 0, over the table itself (a filesystem or an ISO image on the whole disk)";
    const IS_EXTENDED: &str =
        "its partition sdb2 is an extended one, which load makes for Linux systems only";
    const CLEAR_SDB: &str = "clear that table on the source, which the array doesn't use, on each member that has one (`wipefs /dev/sdb` lists what is on the disk; `wipefs -b -f -o 0x1fe /dev/sdb`, the offset it lists for dos and only that line, clears it with the array running and keeps a copy of it in root's home)";

    // ---- the table ----

    #[test]
    fn tables_load_never_makes() {
        let code = format!(
            r#""boot_code": {{"code_b64": "{}="}}, "partition_table": {{"type": "dos", "disk_signature": "1234abcd"}}"#,
            "A".repeat(587)
        );
        let code_under_a_filesystem = format!(r#"{code}, "content": {{"type": "ext4"}}"#);
        let table = |kind: &str, parts: &str| {
            format!(r#""partition_table": {{"type": "{kind}"}}, "partitions": [{parts}]"#)
        };
        let at = |fields: &str| table("gpt", &format!(r#"{{"name": "sdb1", {fields}}}"#));
        let empty_fat = |mark: &str, content: &str| {
            format!(
                r#""partition_table": {{"type": "dos", "whole_disk": {mark}}}, "content": {{"type": "{content}"}}"#
            )
        };
        let both = Some(AT_0);
        let linux = Some(IS_EMPTY);
        for (what, fields, on_linux, on_freebsd) in [
            ("dos, empty", table("dos", ""), linux, None),
            ("mbr, empty", table("mbr", ""), linux, None),
            ("gpt, empty", table("gpt", ""), None, None),
            (
                "no list of partitions",
                r#""partition_table": {"type": "dos"}"#.into(),
                linux,
                None,
            ),
            ("no table", r#""partitions": []"#.into(), None, None),
            (
                "a type that is no text",
                r#""partition_table": {"type": 1}"#.into(),
                None,
                None,
            ),
            (
                "a RAM disk",
                format!(r#""kind": "ram", {EMPTY_MBR}"#),
                None,
                None,
            ),
            (
                "a ZFS volume",
                format!(r#""links": ["/dev/zvol/a/b"], {EMPTY_MBR}"#),
                None,
                None,
            ),
            ("a FAT, marked", empty_fat("true", "vfat"), None, None),
            ("a FAT, not marked", empty_fat("false", "vfat"), linux, None),
            ("another, marked", empty_fat("true", "ext4"), linux, None),
            ("boot code alone", code, None, None),
            (
                "boot code cut short",
                r#""boot_code": {"code_b64": "AAAA"}, "partition_table": {"type": "dos", "disk_signature": "1234abcd"}"#.into(),
                linux,
                None,
            ),
            (
                "boot code and a filesystem",
                code_under_a_filesystem,
                linux,
                None,
            ),
            ("sector 0", at(r#""start_lba": 0"#), both, both),
            ("sector 0 as text", at(r#""start_lba": "0x0""#), both, both),
            ("byte 0", at(r#""start_bytes": 0"#), both, both),
            (
                "byte 0, a bad sector",
                at(r#""start_lba": "x", "start_bytes": 0"#),
                both,
                both,
            ),
            (
                "sector 1, byte 0",
                at(r#""start_lba": 1, "start_bytes": 0"#),
                None,
                None,
            ),
            ("sector 1", at(r#""start_lba": 1"#), None, None),
            ("no start", at(r#""number": 1"#), None, None),
            (
                "the first at sector 0",
                table(
                    "dos",
                    r#"{"name": "a", "start_lba": 9}, {"name": "sdb1", "start_lba": 0}, {"name": "b", "start_lba": 0}"#,
                ),
                both,
                both,
            ),
        ] {
            // (Not by `disk`: the RAM disk gives its own kind.)
            let d = json(&format!(r#"{{"name": "sdb", {fields}}}"#));
            for (family, expected) in [("linux", on_linux), ("freebsd", on_freebsd)] {
                let v = dump(family, "");
                assert_eq!(never(&v, &d).as_deref(), expected, "{what}, {family}");
                assert_eq!(why(&v, &d).as_deref(), expected, "{what}, {family}");
            }
        }
        let unnamed = json(&format!("{{{}}}", table("gpt", r#"{"start_lba": 0}"#)));
        assert_eq!(
            never(&dump("linux", ""), &unnamed).unwrap(),
            "its partition  starts at sector 0, over the table itself (a filesystem or an ISO image on the whole disk)"
        );
    }

    #[test]
    fn extended_partitions() {
        let parts = |p: &str| format!(r#""partitions": [{{"name": "sdb1"}}, {p}]"#);
        let extended_one = parts(r#"{"name": "sdb2", "extended": true}"#);
        for (what, fields, expected) in [
            ("extended", extended_one.clone(), Some(IS_EXTENDED)),
            (
                "logical",
                parts(r#"{"name": "sdb2", "logical": true}"#),
                Some(IS_EXTENDED),
            ),
            (
                "the first of two",
                parts(r#"{"name": "sdb2", "logical": true}, {"name": "sdb3", "extended": true}"#),
                Some(IS_EXTENDED),
            ),
            (
                "neither",
                parts(r#"{"extended": false, "logical": "true"}"#),
                None,
            ),
            ("none", r#""partitions": []"#.into(), None),
            (
                "a RAM disk's",
                format!(r#""kind": "ram", {extended_one}"#),
                None,
            ),
            (
                "no name",
                parts(r#"{"extended": true}"#),
                Some("its partition  is an extended one, which load makes for Linux systems only"),
            ),
        ] {
            let d = json(&format!("{{{fields}}}"));
            for family in ["freebsd", "haiku", "redox"] {
                let v = dump(family, "");
                assert_eq!(extended(&v, &d).as_deref(), expected, "{what}, {family}");
                assert_eq!(why(&v, &d).as_deref(), expected, "{what}, {family}");
            }
            assert_eq!(extended(&dump("linux", ""), &d), None, "{what}");
        }
        // Sector 0 is said first.
        let d = json(
            r#"{"partition_table": {"type": "dos"}, "partitions": [{"name": "sdb2", "extended": true}, {"name": "sdb1", "start_lba": 0}]}"#,
        );
        let v = dump("freebsd", "");
        assert_eq!(why(&v, &d).as_deref(), Some(AT_0));
        assert_eq!(extended(&v, &d).as_deref(), Some(IS_EXTENDED));
        assert_eq!(
            NO_EXTENDED,
            "move what its logical partitions hold to primary ones or to another disk, and delete the extended one"
        );
    }

    #[test]
    fn a_table_an_array_does_not_use() {
        let of = |content: &str, more: &str| {
            clear_mbr(&json(&format!(
                r#"{{"name": "sdb", "content": {content}{more}}}"#
            )))
        };
        let member = r#"{"type": "linux_raid_member", "metadata": "1.2"}"#;
        for (what, content, more, cleared) in [
            ("1.2", member, "", true),
            (
                "1.2, by its other name",
                r#"{"type": "linux_raid_member", "version": "1.2"}"#,
                "",
                true,
            ),
            (
                "1.2 in one of the two",
                r#"{"type": "linux_raid_member", "metadata": "x", "version": "1.2"}"#,
                "",
                true,
            ),
            (
                "1.1, over the table",
                r#"{"type": "linux_raid_member", "metadata": "1.1"}"#,
                "",
                false,
            ),
            ("no metadata", r#"{"type": "linux_raid_member"}"#, "", false),
            (
                "no member",
                r#"{"type": "ext4", "version": "1.2"}"#,
                "",
                false,
            ),
            ("nothing", "null", "", false),
            ("no partition", member, r#", "partitions": []"#, true),
            ("a partition", member, r#", "partitions": [{}]"#, false),
            (
                "no code",
                member,
                r#", "boot_code": {"kind": "none"}"#,
                true,
            ),
            (
                "some code",
                member,
                r#", "boot_code": {"kind": "unknown"}"#,
                true,
            ),
            ("code of no kind", member, r#", "boot_code": {}"#, true),
            (
                "a loader",
                member,
                r#", "boot_code": {"kind": "grub2"}"#,
                false,
            ),
            (
                "Windows'",
                member,
                r#", "boot_code": {"kind": "windows"}"#,
                false,
            ),
        ] {
            let expected = cleared.then_some(CLEAR_SDB);
            assert_eq!(of(content, more).as_deref(), expected, "{what}");
        }
        assert_eq!(
            clear_mbr(&json(&format!(r#"{{"content": {member}}}"#))),
            None
        );
        assert_eq!(clear_mbr(&json(r#"{"name": "sdb"}"#)), None);
    }

    /// The fields of a table of TYPE whose disk was 4 MiB once, with
    /// partitions of (first sector, sectors).
    fn copied(kind: &str, parts: &[(u64, u64)]) -> String {
        let guid = "0fc63daf-8483-4772-8e79-3d69d8477de4";
        let ptype = if kind == "gpt" { guid } else { "0x83" };
        let parts: Vec<String> = (1..)
            .zip(parts)
            .map(|(n, (start, sectors))| {
                format!(
                    r#"{{"name": "ada0p{n}", "number": {n}, "start_lba": {start}, "sectors": {sectors}, "type": "{ptype}", "uuid": "cafe0000-0000-4000-8000-00000000000{n}"}}"#
                )
            })
            .collect();
        format!(
            r#""size_bytes": 4194304, "partition_table": {{"type": "{kind}", "disk_guid": "cafe0000-0000-4000-8000-0000000000d0"}}, "partitions": [{}]"#,
            parts.join(", ")
        )
    }

    #[test]
    fn tables_that_dont_fit() {
        const CORRECT: &str = "correct that table on the source, then dump and back up again";
        const A_SECTOR_MORE: &str = "use a disk of at least 4 MiB (4194816 bytes), or correct that table on the source (delete what is past its disk's end, if nothing needs it), then dump and back up again";
        const TO_8_MIB: &str = "use a disk of at least 8 MiB (8388608 bytes), or correct that table on the source (delete what is past its disk's end, if nothing needs it), then dump and back up again";
        const TO_9_MIB: &str = "use a disk of at least 9 MiB (9437184 bytes), or correct that table on the source (delete what is past its disk's end, if nothing needs it), then dump and back up again";
        // Partitions that end at 2, 4 and 8 MiB.
        let three = [(2048, 2048), (4096, 4096), (8192, 8192)];
        let huge = [(36_028_797_018_963_900, 60)];
        let past = |names: &str, size: &str| {
            format!("its partitions go past the end of a disk of {size} ({names})")
        };
        for (what, kind, parts, size, expected) in [
            ("room for all", "dos", &three[..], 8 * MIB, None),
            ("mbr is dos", "mbr", &three, 4 * MIB, Some((past("ada0p3", "4 MiB"), TO_8_MIB))),
            ("a byte less", "dos", &three, 8 * MIB - 1, Some((past("ada0p3", "8 MiB"), TO_8_MIB))),
            ("to the last sector", "dos", &[(64, 8128)], 4 * MIB, None),
            ("a sector more", "dos", &[(64, 8129)], 4 * MIB, Some((past("ada0p1", "4 MiB"), A_SECTOR_MORE))),
            ("the last one first", "dos", &[(8192, 8192), (2048, 2048)], 4 * MIB, Some((past("ada0p1", "4 MiB"), TO_8_MIB))),
            ("two past it", "dos", &three[1..], 4 * MIB, Some((past("ada0p2", "4 MiB"), TO_8_MIB))),
            ("a GPT's backup", "gpt", &three, 4 * MIB, Some((past("ada0p3", "4 MiB"), TO_9_MIB))),
            ("a GPT, room for all", "gpt", &three, 9 * MIB, None),
            (
                "a GPT, no room for the backup alone",
                "gpt",
                &three,
                8 * MIB,
                Some(("partition 3 (8192..=16383) overlaps GPT metadata or exceeds device".to_string(), TO_9_MIB)),
            ),
            (
                "smaller than the source",
                "dos",
                &three[..1],
                3 * MIB,
                Some((
                    "the device (6144 sectors) is smaller than the source disk (8192)".to_string(),
                    CORRECT,
                )),
            ),
            (
                "two that overlap",
                "dos",
                &[(2048, 4096), (4096, 4096)],
                8 * MIB,
                Some(("MBR partitions 1 and 2 overlap".to_string(), CORRECT)),
            ),
            ("no disk is that big", "gpt", &huge, 8 * MIB, Some(("partition 1 (36028797018963900..=36028797018963959) overlaps GPT metadata or exceeds device".to_string(), CORRECT))),
            ("another table", "bsd", &three, 4 * MIB, None),
        ] {
            let d = json(&format!("{{{}}}", copied(kind, parts)));
            let said = misfit(&dump("freebsd", ""), &d, size);
            let expected = expected.map(|(why, way)| (why, way.to_string()));
            assert_eq!(said, expected, "{what}");
            assert_eq!(misfit(&dump("linux", ""), &d, size), None, "{what}");
        }
        let ram = json(&format!(r#"{{"kind": "ram", {}}}"#, copied("dos", &three)));
        assert_eq!(misfit(&dump("freebsd", ""), &ram, 4 * MIB), None);
        // Every one past the end is named that has a name; a sector is as long
        // as the table says.
        let d = json(
            r#"{"size_bytes": 4194304, "partition_table": {"type": "dos", "sector_size": 4096}, "partitions": [
                {"name": "a", "number": 1, "start_lba": 1024, "sectors": 1, "type": "83"},
                {"number": 2, "start_lba": 1025, "sectors": 1, "type": "83"},
                {"name": "c", "number": 3, "start_lba": "1026", "sectors": "0x2", "type": "83"}]}"#,
        );
        let (why, way) = misfit(&dump("netbsd", ""), &d, 4 * MIB).unwrap();
        assert_eq!(
            why,
            "its partitions go past the end of a disk of 4 MiB (a, c)"
        );
        assert_eq!(
            way,
            "use a disk of at least 4 MiB (4210688 bytes), or correct that table on the source (delete what is past its disk's end, if nothing needs it), then dump and back up again"
        );
    }

    /// A GPT with no partition, of a disk whose size the dump lacks.
    #[test]
    fn a_disk_too_small_for_any_table() {
        let d = json(
            r#"{"partition_table": {"type": "gpt", "disk_guid": "cafe0000-0000-4000-8000-0000000000d0"}}"#,
        );
        let (why, way) = misfit(&dump("freebsd", ""), &d, 8192).unwrap();
        assert_eq!(
            why,
            "the device (16 sectors) is too small for a GPT with 128 entries (needs at least 67 sectors)"
        );
        assert_eq!(
            way,
            "use a disk of at least 1 MiB (1048576 bytes), or correct that table on the source (delete what is past its disk's end, if nothing needs it), then dump and back up again"
        );
    }

    // ---- what is mounted from a disk ----

    #[test]
    fn names_a_device_was_given() {
        for (entry, expected) in [
            (r#"{"source": "/dev/da0s1a"}"#, Some("da0s1a")),
            (r#"{"source": "/dev/"}"#, Some("")),
            (r#"{"source": "da1s1d@USR"}"#, None),
            (
                r#"{"source": "da1s1d@USR", "fstype": "hammer2"}"#,
                Some("da1s1d@USR"),
            ),
            (
                r#"{"source": "da1s1d@USR", "type": "hammer2"}"#,
                Some("da1s1d@USR"),
            ),
            (
                r#"{"source": "x", "fstype": "ufs", "type": "hammer2"}"#,
                None,
            ),
            (
                r#"{"source": "/dev/da1@USR", "type": "hammer2"}"#,
                Some("da1@USR"),
            ),
            (r#"{"spec": "/dev/da0"}"#, None),
        ] {
            assert_eq!(given(&json(entry), "source"), expected, "{entry}");
        }
    }

    #[test]
    fn what_is_on_a_disk() {
        let storage = r#""disks": [{"name": "ada1", "partitions": [{"name": "ada1p1", "number": 1, "start_lba": 40, "sectors": 8, "type": "83"}]}, {"name": "nda0"}, {"name": "sdda0"}],
            "dm_devices": [{"name": "dm-0", "slaves": ["ada1p1"]}]"#;
        let (linux, freebsd) = (layout("linux", storage), layout("freebsd", storage));
        for (entry, n, on_linux, on_freebsd) in [
            // By the dump's device.
            (r#"{"dev": "ada1"}"#, "ada1", true, true),
            (r#"{"dev": "ada1p1"}"#, "ada1", true, true),
            (r#"{"dev": "dm-0"}"#, "ada1", true, true),
            (r#"{"dev": "dm-0"}"#, "nda0", false, false),
            // One that the dump doesn't know there, by its name.
            (r#"{"dev": "ada1s1a"}"#, "ada1", false, true),
            (
                r#"{"dev": "nda0p1", "name": "/dev/ada1s1a"}"#,
                "ada1",
                false,
                false,
            ),
            // By the name it was given.
            (r#"{"name": "/dev/ada1s1a"}"#, "ada1", false, true),
            (r#"{"name": "/dev/ada10s1"}"#, "ada1", false, false),
            (r#"{"name": "/dev/ada1"}"#, "ada1", false, false),
            (r#"{"name": "ada1s1a"}"#, "ada1", false, false),
            (r#"{"name": "/dev/da1s1a"}"#, "ada1", false, false),
            // By an alias.
            (r#"{"name": "/dev/nvd0p1"}"#, "nda0", false, true),
            (r#"{"name": "/dev/nvd01"}"#, "nda0", false, false),
            (r#"{"name": "/dev/nda0p1"}"#, "nda0", false, true),
            (r#"{"name": "/dev/mmcsd0s1"}"#, "sdda0", false, true),
            (r#"{"name": "/dev/mmcsd0s1"}"#, "nda0", false, false),
            (r#"{"name": "/dev/nda0p1"}"#, "nvd0", false, false),
            ("{}", "ada1", false, false),
        ] {
            let e = json(entry);
            assert_eq!(
                is_on(&linux, &e, "dev", "name", n),
                on_linux,
                "{entry}, {n}"
            );
            assert_eq!(
                is_on(&freebsd, &e, "dev", "name", n),
                on_freebsd,
                "{entry}, {n}"
            );
        }
    }

    #[test]
    fn where_a_disk_was_mounted() {
        let l = layout(
            "freebsd",
            r#""disks": [{"name": "ada1"}],
            "fstab": [{"spec": "/dev/ada1s1f", "file": "/f"}, {"resolves_to": "ada1", "file": "/g"}, {"resolves_to": "ada1", "file": "none"}],
            "backup_sources": [{"device": "ada1", "path": "/b"}, {"source": "/dev/ada1s1d", "path": "/d"}, {"device": "ada1", "path": "/a"}],
            "mounts": [{"device": "ada1", "target": "/m"}, {"source": "/dev/ada1s1a", "target": "/a"}, {"device": "ada2", "target": "/x"}, {"device": "ada1"}]"#,
        );
        assert_eq!(mounted(&l, "ada1"), ["/m", "/a", "/b", "/d", "/f", "/g"]);
        assert_eq!(mounted(&l, "ada3"), [""; 0]);
    }

    /// Eight layers of volumes, which is as many as `Layout::on_disks` follows.
    #[test]
    fn a_disk_far_below() {
        let volume = |n: u8| {
            let under = if n == 1 {
                "sdb".into()
            } else {
                format!("dm-{}", n - 1)
            };
            format!(r#"{{"name": "dm-{n}", "slaves": ["{under}"]}}"#)
        };
        for (layers, on_sdb) in [(8, true), (9, false)] {
            let volumes: Vec<String> = (1..=layers).rev().map(volume).collect();
            let volumes = format!(r#""dm_devices": [{}]"#, volumes.join(", "));
            let mount = format!(r#""mounts": [{{"device": "dm-{layers}", "target": "/srv"}}]"#);
            let l = layout("linux", &two_disks(EMPTY_MBR, &[&volumes, &mount]));
            assert_eq!(!mounted(&l, "sdb").is_empty(), on_sdb, "{layers}");
            assert_eq!(
                needed(&l, "sdb").as_deref(),
                Some("the volume dm-8 is on it")
            );
        }
    }

    #[test]
    fn drivers() {
        for (n, expected) in [
            ("da5s1a", "da"),
            ("ufs/usr", "ufs/usr"),
            ("mirror/gm0s1", "mirror/gm"),
            ("lofi/1", "lofi/"),
            ("0", ""),
            ("", ""),
        ] {
            assert_eq!(driver(n), expected, "{n}");
        }
    }

    /// Each name on its own: which of the systems have such a drive.
    #[test]
    fn devices_on_no_disk() {
        use Family::{DragonFly, FreeBsd, Haiku, Illumos, NetBsd, OpenBsd};
        let all = [FreeBsd, DragonFly, NetBsd, OpenBsd, Illumos, Haiku];
        for (names, families) in [
            ("ada nda nvd vtbd sdda mfisyspd", &[FreeBsd][..]),
            ("ad nvme vbd vkd acd", &[DragonFly]),
            ("ld", &[NetBsd]),
            ("rd", &[OpenBsd]),
            (
                "da mmcsd aacd amrd idad ipsd mfid mlxd twed",
                &[FreeBsd, DragonFly],
            ),
            ("wd sd", &[NetBsd, OpenBsd]),
            ("xbd", &[FreeBsd, NetBsd]),
            ("md", &[FreeBsd, DragonFly, NetBsd]),
            ("cd fd", &[FreeBsd, DragonFly, NetBsd, OpenBsd]),
            ("fuse puffs zvol/ ramdisk/", &all),
            ("dk raid vnd vn lofi/ mirror/gm ufs/usr zvol a/zvol/ x", &[]),
        ] {
            for name in names.split(' ') {
                for fam in all {
                    let node = format!("{name}0a");
                    let expected = families.contains(&fam);
                    assert_eq!(is_elsewhere(fam, &node), expected, "{node}, {fam:?}");
                }
            }
        }
    }

    #[test]
    fn what_may_be_on_any_disk() {
        let storage = r#""disks": [{"name": "ada1"}],
            "fstab": [{"spec": "NAME=data", "file": "/name"}, {"spec": "0123456789abcdef.a", "file": "/duid"}, {"spec": "0123456789abcdef", "file": "/no-letter"}, {"spec": "server:/x", "file": "/nfs"}],
            "backup_sources": [{"source": "/dev/ufs/usr", "path": "/usr"}, {"source": "/dev/ada1s1a", "path": "/on-ada1"}, {"source": "/dev/ada2s1a", "path": "/drive"}, {"source": "tank@x", "fstype": "hammer2", "path": "/hammer2"}],
            "mounts": [{"source": "/dev/vnd0a", "target": "/vnd"}, {"source": "/dev/vn0s1", "target": "/vn"}, {"source": "/dev/lofi/1", "target": "/lofi"}, {"source": "/dev/lofi", "target": "/no-lofi"},
                {"device": "x", "source": "/dev/ufs/x", "target": "/known"}, {"source": "/dev/ufs/x"}, {"target": "/no-source"}, {"source": "tmpfs", "target": "/tmp"}]"#;
        let expected = [
            (
                "/vnd",
                "/dev/vnd0a is an image file's device, and that file may be there",
            ),
            (
                "/vn",
                "/dev/vn0s1 is an image file's device, and that file may be there",
            ),
            (
                "/lofi",
                "/dev/lofi/1 is an image file's device, and that file may be there",
            ),
            ("/no-lofi", "/dev/lofi, which the dump has on no disk"),
            ("/usr", "/dev/ufs/usr, which the dump has on no disk"),
            ("/hammer2", "tank@x, which the dump has on no disk"),
            ("/name", "NAME=data, which the dump has on no disk"),
            ("/duid", "0123456789abcdef.a, which the dump has on no disk"),
        ];
        let expected = expected.map(|(path, why)| (path.to_string(), why.to_string()));
        assert_eq!(unplaced(&layout("freebsd", storage)), expected);
        assert_eq!(unplaced(&layout("linux", storage)), []);

        // A name that no list of drives has, of one of two disks.
        let storage = r#""disks": [{"name": "c0t0d0"}, {"name": "c0t1d0"}],
            "mounts": [{"source": "/dev/c0t0d0s0", "target": "/on-disk"}, {"source": "/dev/c0t2d0s0", "target": "/x"}]"#;
        let expected = (
            "/x".into(),
            "/dev/c0t2d0s0, which the dump has on no disk".into(),
        );
        assert_eq!(unplaced(&layout("illumos", storage)), [expected]);

        // Whatever the path, and as often as the lists have it.
        let storage = r#""fstab": [{"spec": "/dev/ufs/a", "file": "none"}],
            "mounts": [{"source": "/dev/ufs/c", "target": "/c"}, {"source": "/dev/ufs/c", "target": "/c"}]"#;
        let said = unplaced(&layout("freebsd", storage));
        let paths: Vec<&str> = said.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(paths, ["/c", "/c", "none"]);
    }

    // ---- leaving a disk out ----

    /// The lists that say that a system needs its disk sdb, and what is said;
    /// the first of them that a dump has is.
    const NEEDS: [(&str, &str); 7] = [
        (
            r#""md_arrays": [{"name": "md1"}, {"name": "sdb"}, {"name": "md0", "md": {"members": [{"device": "sdb"}]}}, {"name": "md2", "md": {"members": [{"device": "sdb"}]}}]"#,
            "the md array md0 is on it",
        ),
        (
            r#""dm_devices": [{"name": "dm-1", "slaves": ["sda"]}, {"slaves": ["sdb"]}, {"name": "dm-0", "slaves": ["sdb"]}, {"name": "dm-2", "slaves": ["sdb"]}]"#,
            "the volume dm-0 is on it",
        ),
        (
            r#""lvm": {"volume_groups": [{"name": "vg0", "physical_volumes": [{"device": "sda"}]}, {"name": "vg1", "physical_volumes": [{}, {"device": "sdb"}]}, {"name": "vg2", "physical_volumes": [{"device": "sdb"}]}]}"#,
            "the volume group vg1 is on it",
        ),
        (
            r#""softraid_volumes": [{"name": "sd3", "softraid": {"chunks": ["sda"]}}, {"name": "sd4", "softraid": {"chunks": ["sda", "sdb"]}}, {"name": "sd5", "softraid": {"chunks": ["sdb"]}}]"#,
            "the softraid volume sd4 is on it",
        ),
        (
            r#""xfs_external_logs": [{"log_device": "sda"}, {"log_device": "sdb"}]"#,
            "another filesystem's log is on it",
        ),
        (
            r#""mounts": [{"device": "sdb", "target": "/srv"}, {"device": "sdb", "target": "/usr"}, {"device": "sdb", "target": "/etc"}]"#,
            "the system's /usr is on it",
        ),
        (
            r#""fstab": [{"spec": "/dev/ufs/srv", "file": "/srv"}, {"spec": "/dev/ufs/var", "file": "/var"}, {"spec": "/dev/ufs/usr", "file": "/usr"}]"#,
            "the system's /var may be on it (/dev/ufs/var, which the dump has on no disk)",
        ),
    ];

    /// Two disks, sdb with the fields MORE, and the lists LISTS.
    fn two_disks(more: &str, lists: &[&str]) -> String {
        let disks = format!(r#""disks": [{}, {}]"#, disk("sda", GOOD), disk("sdb", more));
        [&[disks.as_str()], lists].concat().join(", ")
    }

    #[test]
    fn why_a_system_needs_a_disk() {
        let boots = format!(r#"{EMPTY_MBR}, "boot_code": {{"kind": "grub2"}}"#);
        let mut lists = NEEDS.map(|(list, _)| list).to_vec();
        for (list, expected) in NEEDS {
            let family = if list.contains("ufs") {
                "freebsd"
            } else {
                "linux"
            };
            let of = |lists: &[&str]| {
                let l = layout(family, &two_disks(&boots, lists));
                needed(&l, "sdb")
            };
            // Alone, and before all that comes after it.
            assert_eq!(of(&[list]).as_deref(), Some(expected));
            assert_eq!(of(&lists).as_deref(), Some(expected));
            lists.remove(0);
        }
        let l = layout("freebsd", &two_disks(&boots, &[]));
        let last = "the boot loader's first sector is on no other disk";
        assert_eq!(needed(&l, "sdb").as_deref(), Some(last));
        assert_eq!(needed(&l, "sda"), None);
        // A disk that the dump lacks.
        assert_eq!(needed(&l, "sdc"), None);

        // Of a disk that load has nothing to do with only what is built on it
        // counts.
        let ram = r#""disks": [{"name": "ram0", "kind": "ram", "content": {"type": "zfs_member"}}],
            "mounts": [{"device": "ram0", "target": "/"}]"#;
        assert_eq!(needed(&layout("linux", ram), "ram0"), None);
        let under = format!(r#"{ram}, "dm_devices": [{{"name": "dm-0", "slaves": ["ram0"]}}]"#);
        assert_eq!(
            needed(&layout("linux", &under), "ram0").as_deref(),
            Some("the volume dm-0 is on it")
        );

        // What names no device is on no disk.
        for list in [
            r#""lvm": {"volume_groups": [{"name": "vg0", "physical_volumes": [{}, {"device": 1}]}]}"#,
            r#""softraid_volumes": [{"name": "sd4"}, {"name": "sd5", "softraid": {"chunks": [null], "key_disk": null}}]"#,
            r#""xfs_external_logs": [{}, {"log_device": null}]"#,
        ] {
            let l = layout("linux", &two_disks(BARE_GPT, &[list]));
            assert_eq!(needed(&l, "sdb"), None, "{list}");
        }

        for (list, expected) in [
            (
                r#""lvm": {"volume_groups": [{"physical_volumes": [{"device": "sdb"}]}]}"#,
                "the volume group  is on it",
            ),
            (
                r#""softraid_volumes": [{"softraid": {"key_disk": "sdb"}}]"#,
                "the softraid volume  is on it",
            ),
        ] {
            let l = layout("linux", &two_disks(BARE_GPT, &[list]));
            assert_eq!(needed(&l, "sdb").as_deref(), Some(expected));
        }
    }

    /// A pool's vdev is said before a log, and after what is built on a disk.
    #[test]
    fn a_vdev_anywhere_on_a_disk() {
        let vdev = r#""content": {"type": "zfs_member"}"#;
        let part = |fields: &str| {
            format!(
                r#""partition_table": {{"type": "gpt"}}, "partitions": [{{"name": "sdb1", "number": 1, "start_lba": 2048, "sectors": 8, "type": "83", {fields}}}]"#
            )
        };
        let label = |fields: &str| {
            format!(r#"{EMPTY_MBR}, "label_partitions": [{{"name": "sdb1"}}, {{{fields}}}]"#)
        };
        let log = NEEDS[4];
        for (what, more, is_vdev) in [
            ("the disk", format!("{EMPTY_MBR}, {vdev}"), true),
            ("a partition", part(vdev), true),
            ("a disklabel's", label(vdev), true),
            (
                "in GELI on the disk",
                format!(r#"{EMPTY_MBR}, "geli": {{{vdev}}}"#),
                true,
            ),
            (
                "in GELI on a partition",
                part(&format!(r#""geli": {{{vdev}}}"#)),
                true,
            ),
            (
                "in GELI on a disklabel's",
                label(&format!(r#""geli": {{{vdev}}}"#)),
                false,
            ),
            (
                "another content",
                part(r#""content": {"type": "ext4"}"#),
                false,
            ),
        ] {
            let l = layout("freebsd", &two_disks(&more, &[log.0]));
            let expected = if is_vdev {
                "a ZFS pool's vdev is on it"
            } else {
                log.1
            };
            assert_eq!(needed(&l, "sdb").as_deref(), Some(expected), "{what}");
        }
        let l = layout(
            "linux",
            &two_disks(&format!("{EMPTY_MBR}, {vdev}"), &[NEEDS[3].0]),
        );
        assert_eq!(needed(&l, "sdb").as_deref(), Some(NEEDS[3].1));
    }

    #[test]
    fn paths_of_the_system() {
        let system = "/ /efi /esp /var /nix /gnu /boot /boot/efi /usr /usr/local/x /etc /etc/x";
        let others = "/srv /home /var/lib /efi/x /esp/x /nix/store /gnu/store /bootx /usrlocal /etcetera /x/usr /root";
        for (paths, needs) in [(system, true), (others, false)] {
            for path in paths.split(' ') {
                let list = format!(r#""mounts": [{{"device": "sdb", "target": "{path}"}}]"#);
                let l = layout("linux", &two_disks(EMPTY_MBR, &[&list]));
                let expected = needs.then(|| format!("the system's {path} is on it"));
                assert_eq!(needed(&l, "sdb"), expected, "{path}");

                let list = format!(r#""fstab": [{{"spec": "/dev/ufs/x", "file": "{path}"}}]"#);
                let l = layout("freebsd", &two_disks(EMPTY_MBR, &[&list]));
                let expected = needs.then(|| {
                    format!("the system's {path} may be on it (/dev/ufs/x, which the dump has on no disk)")
                });
                assert_eq!(needed(&l, "sdb"), expected, "{path}");
            }
        }
    }

    #[test]
    fn the_only_disk_that_boots() {
        let code = |kind: &str| format!(r#"{EMPTY_MBR}, "boot_code": {{"kind": "{kind}"}}"#);
        let said = |family: &str, sda: &str, sdb: &str, firmware: &str| {
            let disks = [("sda", sda), ("sdb", sdb)].map(|(n, kind)| disk(n, &code(kind)));
            let disks = format!(r#""disks": [{}]"#, disks.join(", "));
            let more = format!(r#", "firmware": {{"mode": "{firmware}"}}"#);
            let l = Layout::from_json(dump_with(family, &disks, &more)).unwrap();
            needed(&l, "sdb").is_some()
        };
        for (kind, on_linux, on_openbsd) in [
            ("grub2", true, true),
            ("grub-legacy", true, true),
            ("syslinux", true, true),
            ("lilo", true, true),
            ("windows", false, true),
            ("unknown", false, true),
            ("none", false, false),
        ] {
            assert_eq!(said("linux", "none", kind, "bios"), on_linux, "{kind}");
            assert_eq!(said("openbsd", "none", kind, "bios"), on_openbsd, "{kind}");
        }
        assert!(!said("linux", "none", "grub2", "uefi"));
        assert!(!said("linux", "lilo", "grub2", "bios"));
        assert!(!said("linux", "grub2", "none", "bios"));
    }

    #[test]
    fn what_comes_of_a_disk_left_out() {
        let said = |family: &str, lists: &[&str]| {
            let l = layout(family, &two_disks(MEMBER, lists));
            leave_out(&l, "sdb").map(|r| r.map_err(|e| format!("needed: {e}")))
        };
        let nofail = "; the restored fstab's lines for it stay, if it has any: take them out, or give them nofail, before booting without that disk";
        let mounts = r#""mounts": [{"device": "sdb", "target": "/srv"}, {"device": "sdb", "target": "/data"}]"#;
        let mounted_at = "; it was mounted at /srv, /data, or is by fstab: what the backup has under /srv, /data is restored into the filesystem above, which needs the room for it";
        let swap = r#""swaps": [{"device": "sdb"}]"#;
        let by_fstab = r#""fstab": [{"resolves_to": "sdb", "type": "swap", "file": "none"}]"#;
        let no_swap = r#""fstab": [{"resolves_to": "sdb", "type": "ext4", "file": "none"}]"#;
        let elsewhere =
            r#""swaps": [{"device": "sda"}], "fstab": [{"resolves_to": "sda", "type": "swap"}]"#;
        for (lists, expected) in [
            (&[][..], nofail.to_string()),
            (&[mounts], format!("{mounted_at}{nofail}")),
            (&[swap], format!("; it was swap{nofail}")),
            (&[by_fstab], format!("; it was swap{nofail}")),
            (&[no_swap], nofail.to_string()),
            (&[elsewhere], nofail.to_string()),
            (
                &[mounts, swap],
                format!("{mounted_at}; it was swap{nofail}"),
            ),
        ] {
            assert_eq!(said("linux", lists), Some(Ok(expected)), "{lists:?}");
        }
        let need = format!("needed: {}", NEEDS[0].1);
        assert_eq!(said("linux", &[NEEDS[0].0]), Some(Err(need)));
        // Not one that load makes, nor one that the dump lacks.
        assert_eq!(said("freebsd", &[]), None);
        let l = layout("linux", &two_disks(EMPTY_MBR, &[]));
        assert_eq!(leave_out(&l, "sda"), None);
        assert_eq!(leave_out(&l, "sdc"), None);
        // Of two by one name the first counts.
        for (first, second, may) in [(EMPTY_MBR, GOOD, true), (GOOD, EMPTY_MBR, false)] {
            let disks = [disk("sdb", first), disk("sdb", second)].join(", ");
            let l = layout("linux", &format!(r#""disks": [{disks}]"#));
            assert_eq!(leave_out(&l, "sdb").is_some(), may);
        }

        // Another system's, by the names it gave too.
        let at_0 = r#""partition_table": {"type": "dos"}, "partitions": [{"name": "sdb1", "start_lba": 0}]"#;
        let swap = r#""swaps": [{"file": "/dev/sdbs1b"}]"#;
        let l = layout("freebsd", &two_disks(at_0, &[swap]));
        let noauto = "; it was swap; the restored fstab's lines for it stay, if it has any: take them out, or give them noauto, before booting without that disk";
        assert_eq!(leave_out(&l, "sdb"), Some(Ok(noauto.to_string())));
        let fstab = r#""fstab": [{"spec": "/dev/sdbs1b", "type": "swap"}]"#;
        let l = layout("freebsd", &two_disks(at_0, &[fstab]));
        assert_eq!(leave_out(&l, "sdb"), Some(Ok(noauto.to_string())));
    }

    /// Each place that the initrd mounts is named, in the mounts' order, and
    /// no other; dump says nothing of it where the disk can't be left out.
    #[test]
    fn what_starts_without_a_disk() {
        let of = |id: &str, more: &str| {
            let lists = format!(
                r#""mounts": [{{"device": "sdb", "target": "/var/log"}}, {{"device": "sdb", "target": "/srv"}}, {{"device": "sdb", "target": "/nix/store"}}, {{"device": "sda", "target": "/x"}}{more}],
                "fstab": [{{"file": "/var/log", "options": "rw,x-initrd.mount"}}, {{"file": "/srv", "options": "x-initrd.mountx"}}, {{"file": "/x", "options": "x-initrd.mount"}}, {{"file": "/srv"}}]"#
            );
            let mut v = dump("linux", &two_disks(EMPTY_MBR, &[&lists]));
            let os = v.at_mut(&["os"]).unwrap();
            os.put("id", id);
            if id == "nixos" {
                os.put("version_id", "26.05");
            }
            v
        };
        let start = |v: &Value| start_without(&Layout::from_json(v.clone()).unwrap(), "sdb");
        let v = of("nixos", "");
        let said = start(&v).unwrap();
        assert!(
            said.contains("as its initrd mounts /var/log, /nix/store by what"),
            "{said}"
        );
        assert!(dump_warnings(&v)[0].0.contains(&said));
        assert_eq!(start(&of("debian", "")), None);

        let v = of("nixos", r#", {"device": "sdb", "target": "/usr"}"#);
        assert!(start(&v).is_some());
        assert!(!dump_warnings(&v)[0].0.contains("won't start"));
        let l = Layout::from_json(v).unwrap();
        assert_eq!(
            leave_out(&l, "sdb"),
            Some(Err("the system's /usr is on it".to_string()))
        );
    }

    // ---- older tables, older dumps, lost PVs ----

    const CLEAR_DISK: &str = "clear what is left of the table on the source, if none of its partitions is wanted (`wipefs /dev/sdb` lists what is on the disk; `wipefs -b -f -o OFFSET /dev/sdb` for only the gpt lines, never another's, clears one and keeps a copy of it in root's home)";
    const CLEAR_ARRAY: &str = "clear what is left of the table on the source, if none of its partitions is wanted (`wipefs /dev/md0` lists what is on the array; `wipefs -b -f -o OFFSET /dev/md0` for only the gpt lines, never another's, clears one and keeps a copy of it in root's home)";

    #[test]
    fn clearing_an_older_gpt() {
        assert_eq!(clear_table("sdb", "disk"), CLEAR_DISK);
        assert_eq!(clear_table("md0", "array"), CLEAR_ARRAY);
    }

    #[test]
    fn dumps_an_older_bko_holt_made() {
        assert_eq!(
            NEWER,
            "; an older bko-holt made this dump, and one as new as this dumps what is on such a disk itself: dump again with this one first, which may be all it takes"
        );
        assert_eq!(newer(&dump("linux", "")), NEWER);
        assert_eq!(newer(&dump_with("linux", "", NEW)), "");
        assert_eq!(newer(&dump("freebsd", "")), "");
    }

    #[test]
    fn what_a_newer_dump_may_have() {
        let ext4 = r#"{"type": "ext4", "uuid": "11111111-2222-3333-4444-555555555555"}"#;
        let refused = r#"{"type": "nothing load knows"}"#;
        for (code, on_nothing, on_ext4) in [
            ("{}", false, true),
            (r#"{"kind": "none"}"#, false, true),
            (r#"{"kind": "unknown"}"#, true, true),
            (r#"{"kind": "windows"}"#, true, true),
            (r#"{"kind": "syslinux"}"#, true, true),
            (r#"{"kind": "grub2"}"#, false, false),
        ] {
            let of = |content: &str| {
                let d = format!(r#"{{"boot_code": {code}, "content": {content}}}"#);
                newer_may(&json(&d))
            };
            assert_eq!(of("null"), on_nothing, "{code}");
            assert_eq!(of(ext4), on_ext4, "{code}");
            assert!(!of(refused), "{code}");
        }
        assert!(!newer_may(&json("{}")));
    }

    /// `lost_pvs` of a dump with the lists LISTS: what each says, "is" or "may
    /// be", and the disks and arrays.
    fn lost(lists: &[&str]) -> Vec<String> {
        let v = dump("linux", &lists.join(", "));
        let all = lost_pvs(&v);
        let on = all.iter().flat_map(|p| &p.on);
        let on: Vec<String> = on.map(|(n, _)| n.clone()).collect();
        assert_eq!(disks_of_lost_pvs(&v), on);
        all.iter()
            .map(|p| {
                let on: Vec<String> = p.on.iter().map(|(n, t)| format!("{t} {n}")).collect();
                let is = if p.sure { "is" } else { "may be" };
                format!("{}: {is} on [{}]", p.says(), on.join(", "))
            })
            .collect()
    }

    /// The list of the mapped devices: LVs of the group VG, dm-0 on the first
    /// of DISKS and so on, and each on sdz too.
    fn lvs(vg: &str, disks: &[&str]) -> String {
        let lv = |(i, disk)| {
            format!(r#"{{"name": "dm-{i}", "dm": {{"vg": "{vg}"}}, "slaves": ["sdz", "{disk}"]}}"#)
        };
        let lvs: Vec<String> = disks.iter().enumerate().map(lv).collect();
        format!(r#""dm_devices": [{}]"#, lvs.join(", "))
    }

    /// Disks sdb and sdc of 8 MiB, sdd of 16 MiB and the array md0 of 8 MiB,
    /// each with an older GPT.
    fn remains() -> String {
        let sdd = format!(r#"{{"name": "sdd", "size_bytes": 16777216, {BARE_GPT}}}"#);
        let md0 = format!(
            r#"{{"name": "md0", "kind": "md", "size_bytes": 8388608, "content": null, {BARE_GPT}}}"#
        );
        format!(
            r#""md_arrays": [{md0}], "disks": [{}, {}, {sdd}]"#,
            disk("sdb", BARE_GPT),
            disk("sdc", BARE_GPT)
        )
    }

    #[test]
    fn pvs_on_no_device() {
        let vg = |pvs: &str| {
            format!(
                r#""lvm": {{"volume_groups": [{{"name": "vg0", "physical_volumes": [{pvs}]}}]}}"#
            )
        };
        let pv0 =
            |on: &str| format!("volume group vg0: its PV pv0 is on no device of the dump: {on}");
        let of_size = |size: u64| vg(&format!(r#"{{"name": "pv0", "dev_size_bytes": {size}}}"#));
        let no_size = vg(r#"{"name": "pv0"}"#);
        let remains = remains();
        for (what, vg, lvs, expected) in [
            ("nothing known", &no_size, None, "may be on []"),
            ("a size", &of_size(16 * MIB), None, "may be on [disk sdd]"),
            (
                "a size of three",
                &of_size(8 * MIB),
                None,
                "may be on [disk sdb, disk sdc, array md0]",
            ),
            ("a size of none", &of_size(1), None, "may be on []"),
            (
                "LVs",
                &no_size,
                Some(lvs("vg0", &["sdd", "sdb"])),
                "is on [disk sdb, disk sdd]",
            ),
            (
                "an LV on the array",
                &no_size,
                Some(lvs("vg0", &["md0"])),
                "is on [array md0]",
            ),
            (
                "LVs, and the size of one",
                &of_size(8 * MIB),
                Some(lvs("vg0", &["sdd", "sdb"])),
                "is on [disk sdb]",
            ),
            (
                "an LV, and the size of others",
                &of_size(8 * MIB),
                Some(lvs("vg0", &["sdd"])),
                "is on [disk sdd]",
            ),
            (
                "another group's LV",
                &of_size(16 * MIB),
                Some(lvs("vg1", &["md0"])),
                "may be on [disk sdd]",
            ),
        ] {
            let mut lists = vec![vg.as_str(), remains.as_str()];
            lists.extend(lvs.as_deref());
            assert_eq!(lost(&lists)[0], pv0(expected), "{what}");
        }

        // Which PVs are.
        let pvs = r#"{"name": "a", "device": "sda"}, {"name": "b", "device": ""}, {"device": null}, {"name": "d", "device": 1}"#;
        assert_eq!(
            lost(&[&vg(pvs)]),
            [
                "volume group vg0: its PV b is on no device of the dump: may be on []",
                "volume group vg0: its PV (unnamed) is on no device of the dump: may be on []",
                "volume group vg0: its PV d is on no device of the dump: may be on []",
            ]
        );
        assert_eq!(lost(&[&remains]), [""; 0]);

        // No size is not the same as no size.
        let sizeless = format!(r#""disks": [{{"name": "sdb", {BARE_GPT}}}]"#);
        assert_eq!(lost(&[&no_size, &sizeless]), [pv0("may be on []")]);
    }

    /// A PV may be on a disk of which the dump has a GPT and nothing else.
    #[test]
    fn disks_a_lost_pv_may_be_on() {
        let part = r#""partition_table": {"type": "gpt"}, "partitions": [{"name": "sdb1"}]"#;
        for (fields, fits) in [
            (BARE_GPT.to_string(), true),
            (format!(r#""kind": "disk", {BARE_GPT}"#), true),
            (format!(r#""kind": "md", {BARE_GPT}"#), true),
            (format!(r#""kind": "ram", {BARE_GPT}"#), false),
            (format!(r#""content": null, {BARE_GPT}"#), true),
            (
                format!(r#""content": {{"type": "ext4"}}, {BARE_GPT}"#),
                false,
            ),
            (part.to_string(), false),
            (EMPTY_MBR.to_string(), false),
            (r#""partitions": []"#.to_string(), false),
        ] {
            let d =
                format!(r#""disks": [{{"size_bytes": 5, {fields}}}, {{"name": "sdb", {fields}}}]"#);
            let said = lost(&[&d, &lvs("vg0", &["sdb"])]);
            let expected = "volume group vg0 (dm-0) isn't in the dump, nor is the PV it is on: is on [disk sdb]";
            assert_eq!(
                said.first().map(String::as_str),
                fits.then_some(expected),
                "{fields}"
            );
        }
    }

    #[test]
    fn groups_the_dump_lacks() {
        let remains = remains();
        assert_eq!(
            lost(&[&remains, &lvs("vg0", &["sdc", "sdq", "md0"])]),
            [
                "volume group vg0 (dm-0, dm-1, dm-2) isn't in the dump, nor is the PV it is on: is on [disk sdc, array md0]"
            ]
        );
        assert_eq!(lost(&[&remains, &lvs("vg0", &["sdq"])]), [""; 0]);
        let has = r#""lvm": {"volume_groups": [{"name": "vg0"}]}"#;
        assert_eq!(lost(&[&remains, has, &lvs("vg0", &["sdb"])]), [""; 0]);

        // Two, after the PVs of those there are, and an LV without a name.
        let there =
            r#""lvm": {"volume_groups": [{"name": "vg9", "physical_volumes": [{"name": "pv9"}]}]}"#;
        let two = r#""dm_devices": [{"name": "dm-0", "dm": {"vg": "b"}, "slaves": ["sdb"]}, {"dm": {"vg": "a"}, "slaves": ["sdc"]}, {"name": "dm-2", "dm": {"vg": "b"}}, {"name": "dm-3", "slaves": ["sdb"]}]"#;
        assert_eq!(
            lost(&[&remains, there, two]),
            [
                "volume group vg9: its PV pv9 is on no device of the dump: may be on []",
                "volume group b (dm-0, dm-2) isn't in the dump, nor is the PV it is on: is on [disk sdb]",
                "volume group a () isn't in the dump, nor is the PV it is on: is on [disk sdc]",
            ]
        );

        // A group without a name is there, as far as its PV has been said.
        let unnamed = r#""lvm": {"volume_groups": [{"physical_volumes": [{"name": "pv0"}]}]}"#;
        assert_eq!(
            lost(&[&remains, unnamed, &lvs("", &["sdb"])]),
            ["volume group : its PV pv0 is on no device of the dump: is on [disk sdb]"]
        );
    }

    #[test]
    fn the_way_out_of_a_lost_pv() {
        const GONE: &str = "attach the disk it is on, or, if that is gone for good, take it out of the group on the source (`vgreduce --removemissing vg0`)";
        const REMAINS: &str = "which has a GPT with no partition, an older one's remains, so the dump has that table and not the PV";
        let way = |on: &[(&str, &'static str)], sure: bool| {
            let on = on.iter().map(|(n, t)| ((*n).to_string(), *t)).collect();
            let (vg, pv) = ("vg0".to_string(), Ok("pv0".to_string()));
            LostPv { vg, pv, on, sure }.way()
        };
        assert_eq!(way(&[], false), GONE);
        assert_eq!(
            way(&[("sdb", "disk")], true),
            format!("it is on the disk sdb, {REMAINS}: {CLEAR_DISK}")
        );
        assert_eq!(
            way(&[("sdb", "disk"), ("md0", "array")], false),
            format!(
                "it may be on the disk sdb or the array md0, {REMAINS}: {CLEAR_DISK}; or {CLEAR_ARRAY}; or, if it isn't there, {GONE}"
            )
        );
        let clear_sdc = CLEAR_DISK.replace("sdb", "sdc");
        assert_eq!(
            way(&[("md0", "array"), ("sdb", "disk"), ("sdc", "disk")], true),
            format!(
                "it is on the disk sdb or sdc or the array md0, {REMAINS}: {CLEAR_ARRAY}; or {CLEAR_DISK}; or {clear_sdc}"
            )
        );
    }

    // ---- dump's warnings ----

    const LEAVE: Option<&str> = Some("--leave-out-disk");
    /// Puppy's backup is its own tree (`unbacked::own_tree`).
    const PUPPY: &str = r#", "boot": {"puppy": {}}"#;
    const SOURCE_SDA: &str = r#""backup_sources": [{"device": "sda1", "path": "/"}]"#;

    #[test]
    fn words_of_dump_and_load() {
        assert_eq!(
            ELSEWHERE,
            "if it holds anything wanted, move that to a filesystem on a partition, or on a disk with no table; then, or if it doesn't, dump again"
        );
        assert_eq!(
            MOVE,
            "make that anew on a partition, or on a disk with no table"
        );
        assert_eq!(
            IN_BACKUP,
            "the backup has something of it, so it can't be left out"
        );
        assert_eq!(
            TOGETHER,
            "as parts of the same array, volume group, filesystem or pool are on them"
        );
        let of = |names: &[&str]| {
            leave_together(&names.iter().map(ToString::to_string).collect::<Vec<_>>())
        };
        assert_eq!(of(&["sdb"]), "leave that disk out (--leave-out-disk sdb)");
        assert_eq!(
            of(&["sdb", "sdc", "sdd"]),
            "leave out sdb and sdc and sdd together (--leave-out-disk sdb --leave-out-disk sdc --leave-out-disk sdd), as parts of the same array, volume group, filesystem or pool are on them"
        );
    }

    /// Each way of `dump_warnings` about a disk whose table load never makes,
    /// after what all of them begin with.
    #[test]
    fn dumps_warning_of_a_table() {
        let refuses = format!(
            "sdb: {IS_EMPTY}: bko-holt load can't make such a table again, and refuses this layout"
        );
        let on_sdb = r#""backup_sources": [{"device": "sda1", "path": "/"}, {"device": "sdb", "path": "/b"}]"#;
        let array = r#""md_arrays": [{"name": "md0", "md": {"members": [{"device": "sdb"}, {"device": "sdc"}]}}]"#;
        let on_both = r#""md_arrays": [{"name": "md0", "md": {"members": [{"device": "sdb"}, {"device": "sda1"}]}}]"#;
        let clear = format!("{CLEAR_SDB}, then dump and back up again");
        for (what, fields, lists, more, expected, option) in [
            (
                "any system's",
                EMPTY_MBR,
                vec![],
                "",
                format!(" unless it is run by hand and told to leave that disk out (--leave-out-disk sdb); {ELSEWHERE} (--exclude-disk sdb leaves it out)"),
                None,
            ),
            ("in an array", MEMBER, vec![], "", format!("; {clear}"), None),
            (
                "beside an own tree",
                EMPTY_MBR,
                vec![SOURCE_SDA],
                PUPPY,
                format!(" unless told to leave that disk out (--leave-out-disk sdb); {ELSEWHERE} (--exclude-disk sdb leaves it out)"),
                LEAVE,
            ),
            (
                "beside an own tree, in an array",
                MEMBER,
                vec![SOURCE_SDA],
                PUPPY,
                format!(" unless told to leave that disk out (--leave-out-disk sdb); or {clear}"),
                LEAVE,
            ),
            (
                "with another disk",
                EMPTY_MBR,
                vec![SOURCE_SDA, array],
                PUPPY,
                format!(" unless told to leave out sdb and sdc together (--leave-out-disk sdb --leave-out-disk sdc), {TOGETHER}; {ELSEWHERE} (--exclude-disk sdb --exclude-disk sdc leaves them out)"),
                LEAVE,
            ),
            (
                "with the tree's own disk",
                MEMBER,
                vec![SOURCE_SDA, on_both],
                PUPPY,
                "; load can't leave it out, as what is there is partly on sda: dump again with --only-disk sda".to_string(),
                None,
            ),
            (
                "with a part of the backup",
                EMPTY_MBR,
                vec![on_sdb],
                PUPPY,
                format!("; {IN_BACKUP}: {MOVE}, then dump and back up again"),
                None,
            ),
            (
                "with a part of the backup, in an array",
                MEMBER,
                vec![on_sdb],
                PUPPY,
                format!("; {clear}"),
                None,
            ),
        ] {
            let disks = [disk("sda", GOOD), disk("sdb", fields), disk("sdc", r#""content": {"type": "linux_raid_member"}"#)];
            let disks = format!(r#""disks": [{}]"#, disks.join(", "));
            let storage = [vec![disks.as_str()], lists].concat().join(", ");
            let said = dump_warnings(&dump_with("linux", &storage, more));
            assert_eq!(said, [(format!("{refuses}{expected}"), option)], "{what}");
        }
        // A dump that load doesn't take has no way without the disk.
        let mut v = dump_with("linux", &two_disks(EMPTY_MBR, &[SOURCE_SDA]), PUPPY);
        v.put("format", "x");
        let text = format!(
            "{refuses} unless it is run by hand and told to leave that disk out (--leave-out-disk sdb); {ELSEWHERE} (--exclude-disk sdb leaves it out)"
        );
        assert_eq!(dump_warnings(&v), [(text, None)]);
    }

    /// The disks in the dump's order, and then the groups.
    #[test]
    fn all_of_dumps_warnings() {
        let extended = r#""partition_table": {"type": "dos"}, "partitions": [{"name": "sdb2", "extended": true}]"#;
        let too_big = format!(r#"{{"name": "ada0", {}}}"#, copied("dos", &[(2048, 14336)]));
        let no_size = too_big.replace("size_bytes", "x");
        let no_name = too_big.replace(r#""name": "ada0", "#, "");
        let bare = disk(
            "sdc",
            r#""partition_table": {"type": "gpt", "disk_guid": "cafe0000-0000-4000-8000-0000000000d0"}"#,
        );
        let storage = format!(
            r#""disks": [{too_big}, {no_size}, {no_name}, {}, {bare}], "lvm": {{"volume_groups": [{{"name": "vg0", "physical_volumes": [{{"name": "pv0", "dev_size_bytes": 8388608}}]}}, {{"name": "vg1", "physical_volumes": [{{"name": "pv1"}}]}}]}}"#,
            disk("sdb", extended)
        );
        let said = dump_warnings(&dump("freebsd", &storage));
        let expected = [
            "ada0: its partitions go past the end of a disk of 4 MiB (ada0p1): bko-holt load can't write that table on a disk of the same size, and refuses this layout there; use a disk of at least 8 MiB (8388608 bytes), or correct that table on the source (delete what is past its disk's end, if nothing needs it), then dump and back up again".to_string(),
            format!("sdb: {IS_EXTENDED}: bko-holt load refuses this layout, unless the system needs nothing on that disk and load is run by hand and told to leave it out (--leave-out-disk sdb); {NO_EXTENDED}, then dump and back up again"),
            format!("volume group vg0: its PV pv0 is on no device of the dump: bko-holt load can't make that group again, and refuses this layout; it may be on the disk sdc, which has a GPT with no partition, an older one's remains, so the dump has that table and not the PV: {}; or, if it isn't there, attach the disk it is on, or, if that is gone for good, take it out of the group on the source (`vgreduce --removemissing vg0`); then dump and back up again", CLEAR_DISK.replace("sdb", "sdc")),
            "volume group vg1: its PV pv1 is on no device of the dump: bko-holt load can't make that group again, and refuses this layout; attach the disk it is on, or, if that is gone for good, take it out of the group on the source (`vgreduce --removemissing vg1`); then dump and back up again".to_string(),
        ];
        assert_eq!(said, expected.map(|text| (text, None)));
    }

    // ---- the plan's problems ----

    fn built(v: Value, mapping: &Mapping) -> commands::Built {
        let l = Layout::from_json(v).unwrap();
        let Ok(Parsed::Run(opts)) = parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        commands::build(&l, &opts, mapping)
    }

    /// The coded problems of V's plan on MAPPING that this file's words end:
    /// the text, and the field that names the disk or the group.
    fn planned(v: Value, mapping: &Mapping) -> Vec<(String, String)> {
        let problems = built(v, mapping).coded_problems().0.into_iter();
        problems
            .filter(|p| p.text.contains("would stop there with the disks wiped"))
            .map(|p| {
                assert_eq!(p.code, ProblemCode::Unsupported);
                assert_eq!(p.fields.len(), 1, "{p:?}");
                let (key, subject) = &p.fields[0];
                (p.text, format!("{key} {}", subject.as_str().unwrap()))
            })
            .collect()
    }

    /// A run that writes the tables of sda and sdb on sdq and sdr, of TARGET
    /// bytes.
    fn writes(target: u64) -> Mapping {
        let pairs = [("sda", "sdq"), ("sdb", "sdr")];
        Mapping {
            pairs: pairs.map(|(a, b)| (a.to_string(), b.to_string())).to_vec(),
            target_bytes: pairs.map(|(a, _)| (a.to_string(), target)).to_vec(),
            partition_runs: true,
            ..Mapping::default()
        }
    }

    #[test]
    fn loads_problem_of_a_table() {
        let clear = format!("{CLEAR_SDB}, then dump and back up again");
        let array = r#""md_arrays": [{"name": "md0", "kind": "md", "md": {"members": [{"device": "sdb"}]}}]"#;
        let together =
            r#""btrfs": [{"uuid": "u", "devices": [{"device": "sdb"}, {"device": "sdc"}]}]"#;
        let on_both = r#""md_arrays": [{"name": "md0", "md": {"members": [{"device": "sdb"}, {"device": "sda1"}]}}]"#;
        let mounts = r#""mounts": [{"device": "sdb", "target": "/srv"}, {"device": "sdb", "target": "/data"}]"#;
        let on_sdb = r#""backup_sources": [{"device": "sda1", "path": "/"}, {"device": "sdb", "path": "/b"}]"#;
        let by_hand = "; bko-rescue and the rescue stick don't offer that: run bko-holt load by hand, in a shell";
        for (what, fields, lists, more, expected) in [
            (
                "any system's",
                EMPTY_MBR,
                vec![],
                "",
                format!("give load --leave-out-disk sdb to restore without that disk{by_hand}"),
            ),
            (
                "mounted",
                EMPTY_MBR,
                vec![mounts],
                "",
                format!("give load --leave-out-disk sdb to restore without that disk (what the backup has under /srv, /data is then restored into the filesystem above){by_hand}"),
            ),
            (
                "needed",
                EMPTY_MBR,
                vec![array],
                "",
                format!("the md array md0 is on it, so it can't be left out: {MOVE}, then dump and back up again"),
            ),
            (
                "needed, in an array",
                MEMBER,
                vec![array],
                "",
                format!("the md array md0 is on it, so it can't be left out: {clear}"),
            ),
            (
                "beside an own tree",
                EMPTY_MBR,
                vec![SOURCE_SDA],
                PUPPY,
                "give load --leave-out-disk sdb to restore without that disk".to_string(),
            ),
            (
                "with another disk",
                EMPTY_MBR,
                vec![SOURCE_SDA, together],
                PUPPY,
                format!("give load --leave-out-disk sdb --leave-out-disk sdc to restore without those disks, {TOGETHER}"),
            ),
            (
                "with the tree's own disk",
                EMPTY_MBR,
                vec![SOURCE_SDA, on_both],
                PUPPY,
                "load can't leave it out, as what is there is partly on sda: dump again with --only-disk sda".to_string(),
            ),
            (
                "with a part of the backup",
                EMPTY_MBR,
                vec![on_sdb],
                PUPPY,
                format!("{IN_BACKUP}: {MOVE}, then dump and back up again"),
            ),
        ] {
            let disks = [disk("sda", GOOD), disk("sdb", fields), disk("sdc", r#""content": {"type": "btrfs"}"#)];
            let disks = format!(r#""disks": [{}]"#, disks.join(", "));
            let storage = [vec![disks.as_str()], lists].concat().join(", ");
            let v = dump_with("linux", &storage, &format!("{more}{NEW}"));
            let text = format!(
                "sdb: {IS_EMPTY}: load can't make such a table, and the restore would stop there with the disks wiped; {expected}"
            );
            assert_eq!(planned(v, &writes(8 * MIB)), [(text, "disk sdb".to_string())], "{what}");
        }
    }

    /// That a newer dump may do is said where it may have what is there.
    #[test]
    fn loads_problem_in_an_older_dump() {
        for (code, said) in [("unknown", true), ("grub2", false)] {
            let fields = format!(r#"{EMPTY_MBR}, "boot_code": {{"kind": "{code}"}}"#);
            let v = dump("linux", &two_disks(&fields, &[]));
            let p = planned(v, &writes(8 * MIB));
            assert_eq!(p.len(), 1, "{p:?}");
            assert_eq!(p[0].0.ends_with(NEWER), said, "{}", p[0].0);
        }
    }

    /// Haiku's or a BSD's extended partition: refused where this run writes it.
    #[test]
    fn loads_problem_of_an_extended_partition() {
        let extended = r#""partition_table": {"type": "dos"}, "partitions": [{"name": "sdb2", "number": 2, "start_lba": 2048, "sectors": 8, "type": "05", "extended": true}]"#;
        let of =
            |lists: &[&str], m: &Mapping| planned(dump("freebsd", &two_disks(extended, lists)), m);
        let said = |why: &str, way: &str| {
            let text = format!(
                "sdb: {why}: load can't make such a table, and the restore would stop there with the disks wiped; {way}"
            );
            vec![(text, "disk sdb".to_string())]
        };
        let way = "give load --leave-out-disk sdb to restore without that disk; bko-rescue and the rescue stick don't offer that: run bko-holt load by hand, in a shell";
        let leave = said(IS_EXTENDED, way);
        let m = writes(8 * MIB);
        assert_eq!(of(&[], &m), leave);
        assert_eq!(
            of(&[NEEDS[5].0], &m),
            said(
                IS_EXTENDED,
                &format!(
                    "the system's /usr is on it, so it can't be left out: {NO_EXTENDED}, then dump and back up again"
                )
            )
        );

        // A table that this run doesn't write stays, but for a disk that has
        // no target yet.
        let mut m = writes(8 * MIB);
        m.partition_runs = false;
        assert_eq!(of(&[], &m), []);
        m.pairs.pop();
        assert_eq!(of(&[], &m), leave);

        // What the mapping has said of that disk isn't said again.
        for (code, disk, again) in [
            (ProblemCode::Unsupported, "sdb", false),
            (ProblemCode::Unsupported, "sda", true),
            (ProblemCode::Other, "sdb", true),
        ] {
            let mut m = writes(8 * MIB);
            m.problems
                .push(Problem::new(code, "said").with("disk", disk));
            assert_eq!(!of(&[], &m).is_empty(), again, "{disk}");
        }

        // One from sector 0 is refused whatever this run writes.
        let mut m = writes(8 * MIB);
        m.partition_runs = false;
        let at_0 = r#""partition_table": {"type": "dos"}, "partitions": [{"name": "sdb1", "start_lba": 0}]"#;
        let p = planned(dump("freebsd", &two_disks(at_0, &[])), &m);
        assert_eq!(p, said(AT_0, way));
    }

    #[test]
    fn loads_problem_of_a_table_that_doesnt_fit() {
        // sdb was 8 MiB once, and is 4.
        let fields = copied("dos", &[(2048, 14336)]);
        let storage = format!(r#""disks": [{{"name": "sdb", {fields}}}]"#);
        let of = |m: &Mapping| planned(dump("freebsd", &storage), m);
        let text = |to: &str, size: &str| {
            format!(
                "sdb -> /dev/{to}: its partitions go past the end of a disk of {size} (ada0p1): load can't write the source's partition table there, and the restore would stop there with the disks wiped; use a disk of at least 8 MiB (8388608 bytes), or correct that table on the source (delete what is past its disk's end, if nothing needs it), then dump and back up again"
            )
        };
        let said = |to: &str, size: &str| [(text(to, size), "disk sdb".to_string())];
        assert_eq!(of(&writes(4 * MIB)), said("sdr", "4 MiB"));
        assert_eq!(of(&writes(5 * MIB)), said("sdr", "5 MiB"));
        assert_eq!(of(&writes(8 * MIB)), []);
        // (`target_too_small` has said it.)
        assert_eq!(of(&writes(4 * MIB - 1)), []);

        let mut m = writes(4 * MIB);
        m.partition_runs = false;
        assert_eq!(of(&m), []);
        let mut m = writes(4 * MIB);
        m.target_bytes.pop();
        assert_eq!(of(&m), []);
        // Of two sizes for one disk the first counts.
        m.target_bytes = [8, 4].map(|n| ("sdb".to_string(), n * MIB)).to_vec();
        assert_eq!(of(&m), []);
        let mut m = writes(4 * MIB);
        m.pairs.pop();
        assert_eq!(of(&m), said("", "4 MiB"));

        // Of a disk whose size the dump lacks, any target's is enough to ask.
        let storage = storage.replace(r#""size_bytes": 4194304, "#, "");
        let p = planned(dump("freebsd", &storage), &writes(0));
        assert_eq!(p, said("sdr", "0 B"));
    }

    const STOPS: &str =
        "so load can't make the group again: the restore would stop there with the disks wiped";

    /// Each of a group's, and only once: what else load says of a group or of
    /// what it doesn't make isn't said then.
    #[test]
    fn loads_problem_of_a_lost_pv() {
        let group =
            |name: &str, pvs: &str| format!(r#"{{"name": "{name}", "physical_volumes": [{pvs}]}}"#);
        let groups = [
            group("vg0", r#"{"name": "a"}, {"name": "b"}"#),
            group("vg1", r#"{"name": "c"}"#),
        ];
        let groups = format!(r#""lvm": {{"volume_groups": [{}]}}"#, groups.join(", "));
        let v = dump("linux", &two_disks(EMPTY_MBR, &[&groups]));
        let said = |vg: &str, pv: &str| {
            let text = format!(
                "volume group {vg}: its PV {pv} is on no device of the dump, {STOPS}; attach the disk it is on, or, if that is gone for good, take it out of the group on the source (`vgreduce --removemissing {vg}`); then dump and back up again"
            );
            (text, format!("vg {vg}"))
        };
        let m = writes(8 * MIB);
        assert_eq!(
            planned(v.clone(), &m)[1..],
            [said("vg0", "a"), said("vg0", "b"), said("vg1", "c")]
        );
        let all = built(v, &m).problems;
        let of_groups = all.iter().filter(|p| p.starts_with("volume group "));
        assert_eq!(of_groups.count(), 3, "{all:#?}");
    }

    /// A group that the dump lacks is said once, however many LVs it has; and
    /// that a newer dump may do, as a disk fits.
    #[test]
    fn loads_problem_of_a_lost_group() {
        let lv = |n: u8, vg: &str, disk: &str| {
            format!(
                r#"{{"name": "dm-{n}", "kind": "dm", "size_bytes": 4194304, "dm": {{"vg": "{vg}", "lv": "lv{n}", "target": "linear"}}, "slaves": ["{disk}"], "content": {{"type": "ext4", "uuid": "11111111-2222-3333-4444-55555555555{n}"}}}}"#
            )
        };
        // (The disk of vg1's isn't in the dump.)
        let lvs = [
            lv(0, "vg0", "sdb"),
            lv(1, "vg1", "sdq"),
            lv(2, "vg0", "sdb"),
        ];
        let lvs = format!(r#""dm_devices": [{}]"#, lvs.join(", "));
        let storage = two_disks(BARE_GPT, &[&lvs]);
        let text = format!(
            "volume group vg0 (dm-0, dm-2) isn't in the dump, nor is the PV it is on, {STOPS}; it is on the disk sdb, which has a GPT with no partition, an older one's remains, so the dump has that table and not the PV: {CLEAR_DISK}; then dump and back up again"
        );
        for (tool, ends) in [(NEW, ""), ("", NEWER)] {
            let v = dump_with("linux", &storage, tool);
            let said = (format!("{text}{ends}"), "vg vg0".to_string());
            assert_eq!(planned(v.clone(), &writes(8 * MIB)), [said]);
            let mut others = built(v, &writes(8 * MIB)).problems;
            others.retain(|p| p.contains("nothing in this layout makes"));
            assert_eq!(
                others,
                ["dm-1 holds ext4, but nothing in this layout makes dm-1"]
            );
        }
    }
}
