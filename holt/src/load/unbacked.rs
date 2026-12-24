//! What a restore would make anew with nothing of the backup to put in it
//! (docs/design/clonezilla-lessons.md CL1; audit 2026-12-14 r2stacks-3,
//! r2bugreport-1, -2 and -5).
//!
//! A backup of files has only what its sources were: the mounts, or on a
//! system whose backup is its own tree (KDE Linux, Tiny Hat, Puppy,
//! `EasyOS`, Ubuntu Core, `ZimaOS`) that tree alone.  A filesystem the dump
//! saw but no source covers (mounted nowhere: no fstab line, `noauto`, an
//! idle automount; or left out of an own tree) is made again by format, under
//! its own UUID, and nothing is restored into it.  On the source's own
//! disks that erases the only copy.  One format can't make (NTFS, a BSD's
//! UFS beside Linux) has its partition left empty (`unmakeable`), which
//! loses as much.  So it is never done unsaid:
//!
//!   - a filesystem: a WARNING note, `not_restored` (`unbacked_note`, from
//!     format); one mounted nowhere that a target this run wipes holds
//!     right now as the dump found it (the source's own disk: its only
//!     copy), a plan problem, `only_copy`, unless `--accept-empty` names it
//!     (`only_copy_problems`, audit r2stacks-3);
//!   - an exported ZFS pool under an imported pool's name but with another
//!     GUID (nothing restores it, commands.rs's WARNING note): where a
//!     target this run wipes holds its label right now, or, for a pool on
//!     LUKS or md, the container whose wipe erases it, a plan problem,
//!     `zfs_stale_pool`, unless `--accept-empty` names its device
//!     (`stale_pool_problems`, audit list A entry 6; review-today P-5);
//!   - a ZFS pool that wasn't imported when the dump was made, nor another
//!     of its name: a plan problem, `zfs_not_imported`, unless
//!     `--accept-empty` names one of its devices (`pool_not_imported`);
//!   - on an own-tree system, a whole other disk none of the tree is on: a
//!     plan problem, as `SteamOS`'s (the user's call of 2026-12-03,
//!     docs/design/steamos.md), with `--leave-out-disk` to leave it
//!     untouched (`other_disk_problems`; layout.rs `leave_out_disks`).
//!
//! `SteamOS` has its own of both (load/steamos.rs `steamos_layout_problems`).
//! An LV has its own note (rawvol.rs `unmounted_lv_note`).  An ESP is
//! left to the boot stage, which puts the boot loader back into it (an
//! unmounted one is the rule on Proxmox, `TrueNAS` and a mirror's other
//! ESPs), unless bko-backup's setup left it out; an fstab one that wasn't
//! mounted is said by the dump, and one at /boot, whose kernels nothing puts
//! back, here too.  What setup left out is asked about by a rule of its own
//! (`left_out.rs`).

use super::codes::{Note, NoteCode, Problem, ProblemCode};
use super::commands::{Builder, Built, MADE_BY_ASSEMBLE};
use super::layout::Layout;
use super::left_out;
use super::target::{Mapping, System, TargetDisk};
use super::{Options, Stage};
use crate::blockdev::BlockDev;
use crate::json::Value;
use crate::sys::Sys;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// A system whose backup is its own tree, not its mounts: its name and what
/// that tree is.  Not `SteamOS`, which has its own checks.
pub(crate) fn own_tree(v: &Value) -> Option<(&'static str, &'static str)> {
    if super::kdelinux::of(v).is_some() {
        Some(("KDE Linux", "the btrfs top level and the ESP only"))
    } else if super::tinyhat::of(v).is_some() {
        Some((
            "Tiny Hat",
            "the three Tiny Hat partitions only (TINYHAT, the ESP, THDATA)",
        ))
    } else if super::puppy::of(v).is_some() {
        Some(("Puppy", "the frugal install's partition and the ESP only"))
    } else if super::easyos::of(v).is_some() {
        Some(("EasyOS", "the working partition and the FAT only"))
    } else if super::snapcore::of(v).is_some() {
        Some(("Ubuntu Core", "the gadget's four partitions only"))
    } else if super::zimaos::of(v).is_some_and(|z| super::zimaos::part(z, 0).is_some()) {
        // (A dump without p1 found no single disk with the eight partitions,
        // and refused: it has no tree.)
        Some(("ZimaOS", "the eight ZimaOS partitions only"))
    } else {
        None
    }
}

/// The devices the backup's sources are on (`storage.backup_sources`'
/// `device`s).
pub(crate) fn source_devices(layout: &Layout) -> Vec<String> {
    layout
        .arr(&["storage", "backup_sources"])
        .iter()
        .filter_map(|b| s(b, "device"))
        .collect()
}

/// Whether the used disk DISK holds none of the backup's sources (nothing
/// of an own tree is on it).  On `ZimaOS`, whether it isn't the disk with p1,
/// whatever DEVS are: a raw LV on a data disk is a source too (qubes.rs
/// `raw_volumes`), so that disk would pass for the system's, and a mounted
/// LV beside it would come back empty with nothing said.
pub(crate) fn holds_no_source(layout: &Layout, devs: &[String], disk: &str) -> bool {
    if let Some(z) = super::zimaos::of(&layout.v) {
        return super::zimaos::disk_of(layout, z).is_none_or(|d| d.name != disk);
    }
    let d = [disk.to_string()];
    !devs.iter().any(|x| layout.on_disks(x, &d, 0))
}

/// Whether the partition D is an ESP by its type (GPT's or MBR's 0xef).
pub(crate) fn is_esp(d: &Value) -> bool {
    d.get("type")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .is_some_and(|t| matches!(t.as_str(), crate::parttable::ESP | "0xef" | "ef"))
}

/// Whether fstab mounts the device DEV at /boot (`/boot/` is that too).
fn at_boot(layout: &Layout, dev: &str) -> bool {
    layout.arr(&["storage", "fstab"]).iter().any(|e| {
        s(e, "file").is_some_and(|f| f.trim_end_matches('/') == "/boot")
            && s(e, "resolves_to").as_deref() == Some(dev)
    })
}

/// What format makes and then fills from the backup: a filesystem it
/// records (`Builder::filesystems`), swap aside.
pub(crate) const FILLED: [&str; 11] = [
    "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "nilfs2", "jfs", "vfat", "msdos",
];

/// Whether format can't make filesystem C on Linux: NTFS, exFAT, another
/// system's (UFS, HAMMER2, BeFS), or the encrypted bcachefs and the JFS with
/// its log elsewhere that commands.rs refuses.  Not a bcache's device: what
/// is on it is on the bcache.
pub(super) fn cant_make(c: &Value) -> bool {
    let yes = |k: &str| c.get(k).and_then(Value::as_bool) == Some(true);
    match s(c, "type").unwrap_or_default().as_str() {
        "bcachefs" => yes("encrypted"),
        "jfs" => yes("external_log"),
        "swap" | "bcache" => false,
        t => !FILLED.contains(&t) && !MADE_BY_ASSEMBLE.contains(&t),
    }
}

/// Whether `HERE` (a probe of a target's device now) is filesystem C as the
/// dump found it, of type TY: not one an earlier restore made under the
/// same UUID (format gives the source's UUID, and an ext's hash seed, but
/// a new creation time).  An ext by its creation time (`mkfs_time`, when
/// both have one); else, an ext, XFS or btrfs whose space used is at least
/// what the dump saw (an earlier restore's, which nothing was restored
/// into, uses less, unless the source's was as empty).  One no restore
/// makes (`cant_make`) is the source's.  Another type, or figures missing,
/// can't be told: false, and the note alone says it.
fn as_dumped(ty: &str, c: &Value, here: &Value) -> bool {
    if cant_make(c) {
        return true;
    }
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64).filter(|&x| x != 0);
    if ty.starts_with("ext") {
        if let (Some(a), Some(b)) = (n(c, "mkfs_time"), n(here, "mkfs_time")) {
            return a == b;
        }
    }
    match (
        super::target::used_bytes(ty, c),
        super::target::used_bytes(ty, here),
    ) {
        (Some(was), Some(is)) => is >= was,
        _ => false,
    }
}

/// The device of target T (the disk itself or one of its partitions) that
/// holds filesystem C right now as the dump found it (`as_dumped`): same
/// type, same UUID.  None where nothing does, or nothing can be read.
fn holding(sys: &Sys, t: &TargetDisk, c: &Value) -> Option<String> {
    let ty = s(c, "type")?;
    let uuid = s(c, "uuid")?.to_ascii_lowercase();
    std::iter::once(&t.b)
        .chain(t.parts.iter())
        .find(|b| {
            sys.open_dev(&b.dev_path()).is_some_and(|f| {
                crate::probe::probe_all(&f).iter().any(|x| {
                    x.kind == ty
                        && x.uuid.as_deref().map(str::to_ascii_lowercase).as_deref()
                            == Some(uuid.as_str())
                        && as_dumped(&ty, c, &x.to_json())
                })
            })
        })
        .map(BlockDev::dev_path)
}

/// A plan problem, `only_copy`, for each filesystem format makes anew that
/// was mounted nowhere when the dump was made (BUILT's `unbacked`), when the
/// target this run wipes or formats holds it right now as the dump found
/// it: the source's own disk, restored in place, where it is the only copy
/// (no backup of files has it).  The restore would erase it and report
/// success (audit r2stacks-3: a data partition back with 0 of its files; a
/// noauto /boot back without its kernels, stopping at `grub>`).  Not where
/// the target is blank or holds something else (new disks, or the old one
/// dead: the note says what comes back empty), nor where this session's
/// partition stage wrote the target, nor on a run that wipes and formats
/// nothing (a resume of later stages).  `--accept-empty DEV` makes it
/// anew empty all the same; the note still says so.  What bko-backup's setup
/// left out: `left_out::problems`.
pub(crate) fn only_copy_problems(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
    built: &Built,
) -> Vec<Problem> {
    let mut out = Vec::new();
    if built.unbacked.is_empty()
        || !(super::target::partition_runs(layout, opts, system, sys, mapping)
            || opts.only == Some(Stage::Format))
    {
        return out;
    }
    for src in &built.unbacked {
        if opts.accept_empty.contains(src) || layout.device(src).and_then(left_out::held).is_some() {
            continue;
        }
        let Some(c) = layout.content(src) else { continue };
        // The source disk it is on, and that disk's target.
        let Some(d) = layout
            .disks
            .iter()
            .find(|d| d.name == *src || d.parts.iter().any(|p| p.name == *src))
        else {
            continue;
        };
        let Some(t) = mapping.target_of(&d.name).and_then(|n| system.disk(n)) else {
            continue;
        };
        if super::target::load_wrote(layout, d, t, sys) {
            continue;
        }
        let Some(at) = holding(sys, t, c) else { continue };
        let ty = s(c, "type").unwrap_or_default();
        let label = s(c, "label")
            .map(|l| format!(" \"{l}\""))
            .unwrap_or_default();
        let (line, mount) = match layout
            .arr(&["storage", "fstab"])
            .iter()
            .find(|e| s(e, "resolves_to").as_deref() == Some(src.as_str()))
            .and_then(|e| Some((s(e, "file")?, s(e, "options").unwrap_or_default())))
        {
            Some((file, o)) => {
                let how = if o.split(',').any(|x| x == "noauto") {
                    ", noauto"
                } else {
                    ""
                };
                (format!(" (fstab's line for {file}{how})"), file)
            }
            None => (String::new(), String::new()),
        };
        let (would, keep, with) = if cant_make(c) {
            (
                "leave its partition EMPTY",
                "back it up another way",
                "its partition left empty",
            )
        } else {
            (
                "make it anew, EMPTY",
                "mount it and back up again",
                "it made anew empty",
            )
        };
        out.push(
            Problem::new(
                ProblemCode::OnlyCopy,
                format!(
                    "{src}: its {ty}{label} is on {at} right now, as the dump found it, but it was mounted nowhere when the dump was made{line}, so no backup of files has what is on it: this is its only copy, and the restore would erase it and {would}; {keep} (or copy off what it holds) before restoring onto {}, or give --accept-empty {src} to restore with {with}",
                    t.path()
                ),
            )
            .with("dev", src.as_str())
            .with("target", t.b.name.as_str())
            .with("type", ty.as_str())
            .with("mount", mount.as_str()),
        );
    }
    out
}

/// A device of an exported ZFS pool that has an imported pool's name but
/// another GUID (commands.rs, the WARNING note "isn't the imported ...";
/// `Built::zfs_stale`): DEV (a source name), the pool's name POOL, its
/// GUID and the imported pool's `LIVE_GUID`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StalePool {
    pub dev: String,
    pub pool: String,
    pub guid: String,
    pub live_guid: String,
}

/// A plan problem, `zfs_stale_pool`, for each device of such a pool
/// (BUILT's `zfs_stale`) whose target this run's partition stage wipes
/// while it holds that pool's label right now (a `zfs_member` of the
/// stale GUID): the source's own disk restored in place with --erase.
/// No backup has that pool (the dump didn't read it: it wasn't imported),
/// and the partition stage zeroes its labels, so the restore would erase
/// it and report success (audit list A entry 6, FIXES Batch 3 concern 2).
/// A pool on LUKS or md (no disk or partition of the layout): by the
/// container under it whose wipe erases it (`stacked_stale_problem`;
/// review-today P-5).
/// Not where the target is blank or holds something else (the WARNING
/// note alone, as before), nor where this session's partition stage wrote
/// the target, nor on a run whose partition stage doesn't run (nothing
/// else touches the device: nothing is made on it).  `--accept-empty DEV`
/// lets it be erased; the note still says so.
pub(crate) fn stale_pool_problems(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
    built: &Built,
) -> Vec<Problem> {
    let mut out = Vec::new();
    if built.zfs_stale.is_empty()
        || !super::target::partition_runs(layout, opts, system, sys, mapping)
    {
        return out;
    }
    for z in &built.zfs_stale {
        if opts.accept_empty.contains(&z.dev) || z.guid.is_empty() {
            continue;
        }
        let Some(d) = layout
            .disks
            .iter()
            .find(|d| d.name == z.dev || d.parts.iter().any(|p| p.name == z.dev))
        else {
            // On LUKS, md or LVM: what is under it (review-today P-5).
            out.extend(stacked_stale_problem(layout, sys, system, mapping, z));
            continue;
        };
        let Some(t) = mapping.target_of(&d.name).and_then(|n| system.disk(n)) else {
            continue;
        };
        if super::target::load_wrote(layout, d, t, sys) {
            continue;
        }
        let Some(at) = std::iter::once(&t.b)
            .chain(t.parts.iter())
            .find(|b| {
                sys.open_dev(&b.dev_path()).is_some_and(|f| {
                    crate::probe::probe_all(&f).iter().any(|x| {
                        x.kind == "zfs_member" && x.uuid.as_deref() == Some(z.guid.as_str())
                    })
                })
            })
            .map(BlockDev::dev_path)
        else {
            continue;
        };
        let (dev, pool, guid, live) = (&z.dev, &z.pool, &z.guid, &z.live_guid);
        out.push(
            Problem::new(
                ProblemCode::ZfsStalePool,
                format!(
                    "{dev}: the exported ZFS pool {pool} (GUID {guid}) is on {at} right now, and it is not the imported {pool} (GUID {live}) that the backup has: it wasn't imported when the dump was made, so no backup has it, and the restore would erase it (the partition stage wipes {}); if it holds data, import it under another name (`zpool import {guid} NEWNAME`) and dump and back up again, or restore onto another disk; if it is an old install's leftover, clear its labels (`zpool labelclear`) or give --accept-empty {dev} to restore with it erased",
                    t.path()
                ),
            )
            .with("dev", dev.as_str())
            .with("target", t.b.name.as_str())
            .with("pool", pool.as_str())
            .with("guid", guid.as_str())
            .with("live_guid", live.as_str()),
        );
    }
    out
}

/// Whether DEV is one of LAYOUT's disks or partitions.
pub(super) fn is_leaf(layout: &Layout, dev: &str) -> bool {
    layout
        .disks
        .iter()
        .any(|d| d.name == dev || d.parts.iter().any(|p| p.name == dev))
}

/// The disks and partitions DEV sits on (DEV itself when it is one), its
/// slaves followed down (md members, device-mapper slaves).
fn leaves(layout: &Layout, dev: &str, depth: usize, out: &mut Vec<String>) {
    if is_leaf(layout, dev) {
        if !out.iter().any(|x| x == dev) {
            out.push(dev.to_string());
        }
        return;
    }
    if depth > 8 {
        return;
    }
    for x in layout.slaves(dev) {
        leaves(layout, &x, depth + 1, out);
    }
}

/// Whether the partition stage, restoring in place, zeroes both pairs of
/// ZFS labels of a pool on md array MD (its members MEMBERS): on every
/// member that is a disk or partition, the array's data begins in the
/// member's first `ZERO_HEAD` bytes (labels 0 and 1; metadata 0.90 and 1.0
/// have no data offset) and ends in its last `ZERO_TAIL` (labels 2 and 3).
/// Assemble makes the array again with the source's data offset and
/// --assume-clean, so a pool whose labels the stage leaves (a data offset
/// past 4 MiB, mdadm's for bigger members) is still there after the
/// restore.  Figures the dump lacks count as zeroed.
fn md_labels_zeroed(layout: &Layout, members: &[String]) -> bool {
    use super::commands::{ZERO_HEAD, ZERO_TAIL};
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64);
    let disks: Vec<&String> = members.iter().filter(|m| is_leaf(layout, m)).collect();
    !disks.is_empty()
        && disks.iter().all(|m| {
            let c = layout.content(m).cloned().unwrap_or(Value::Null);
            let off = n(&c, "data_offset_bytes");
            let front = off.is_none_or(|o| o < ZERO_HEAD);
            let used = n(&c, "component_size_bytes").or_else(|| n(&c, "data_size_bytes"));
            let size = layout.device(m).and_then(|d| n(d, "size_bytes"));
            let end = match (off, used, size) {
                (Some(o), Some(u), Some(s)) => o.saturating_add(u).saturating_add(ZERO_TAIL) > s,
                _ => true,
            };
            front && end
        })
}

/// The md array or device-mapper device whose partition DEV is (md9p1:
/// ZFS partitions an md device it is given whole).
pub(super) fn array_of_partition(layout: &Layout, dev: &str) -> Option<String> {
    ["md_arrays", "dm_devices"].iter().find_map(|sect| {
        layout
            .v
            .at(&["storage", sect])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|a| {
                a.get("partitions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|p| p.get("name").and_then(Value::as_str) == Some(dev))
            })
            .and_then(|a| s(a, "name"))
    })
}

/// The disks and partitions under DEV (a stale pool's device that is no
/// disk or partition: a LUKS container's, an md array, an LV, a partition
/// of an array) whose wipe by the partition stage erases what is on DEV,
/// each checked later by its own content (a LUKS header, an md member's
/// superblock):
///   - under a LUKS container that load formats anew (luksFormat: a new
///     volume key, so nothing that was in it can be read again), whatever
///     it sits on;
///   - under an md array whose pool labels the stage zeroes on every
///     member (`md_labels_zeroed`); for a partition of the array, the
///     array's table goes with its front (load makes no partitions inside
///     an md array), and with it the partition.
///
/// Not an LV on a plain PV, nor a LUKS2 header the dump kept: vgcfgrestore
/// and luksHeaderRestore put them back where they were, and the stage zeroes
/// only the first 4 MiB and last 1 MiB of what they are on, so the pool's
/// front labels are left as a rule.
fn erased_under(layout: &Layout, dev: &str, depth: usize) -> Vec<String> {
    let mut out = Vec::new();
    if depth > 8 || is_leaf(layout, dev) {
        return out;
    }
    if let Some(a) = array_of_partition(layout, dev) {
        return erased_under(layout, &a, depth + 1);
    }
    let slaves = layout.slaves(dev);
    for x in &slaves {
        for l in erased_under(layout, x, depth + 1) {
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    let md = layout
        .device(dev)
        .and_then(|d| d.at(&["md", "members"]))
        .is_some();
    let luks = !md
        && slaves.len() == 1
        && layout
            .content(&slaves[0])
            .and_then(|c| s(c, "type"))
            .as_deref()
            == Some("crypto_LUKS")
        && crate::luksheader::kept(&layout.v, &slaves[0]).is_none();
    if luks || (md && md_labels_zeroed(layout, &slaves)) {
        for x in &slaves {
            leaves(layout, x, depth + 1, &mut out);
        }
    }
    out
}

/// Whether container C as the dump found it and HERE (a probe of it now)
/// were made at the same time, where both say when (an md member's
/// superblock does: an earlier restore's `mdadm --create` gives a new one;
/// a LUKS header doesn't say).
fn same_creation(c: &Value, here: &Value) -> bool {
    let n = |v: &Value| v.get("creation_time").and_then(Value::as_u64);
    match (n(c), n(here)) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

/// LA6's `zfs_stale_pool` for a stale pool whose device Z is no disk or
/// partition (ZFS on LUKS, on md; review-today P-5): refused when a
/// disk or partition under it whose wipe erases the pool (`erased_under`)
/// is on a target this run's partition stage wipes, not written by this
/// session's partition stage, and holds right now the container it held
/// when the dump was made (its LUKS header or md superblock: the same type
/// and UUID; an md member's creation time too, `same_creation`).  What is
/// inside a LUKS container can't be read without its key, so the container
/// stands for the pool: an earlier restore's disk, which carries the
/// source's LUKS UUID too, is refused as well, and `--accept-empty DEV`
/// goes on.  Plain dm-crypt (no header to know it by)
/// isn't something load restores.
fn stacked_stale_problem(
    layout: &Layout,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
    z: &StalePool,
) -> Option<Problem> {
    let found = erased_under(layout, &z.dev, 0)
        .into_iter()
        .find_map(|leaf| {
            let c = layout.content(&leaf)?;
            let (ty, uuid) = (s(c, "type")?, s(c, "uuid")?);
            let d = layout
                .disks
                .iter()
                .find(|d| d.name == leaf || d.parts.iter().any(|p| p.name == leaf))?;
            let t = mapping.target_of(&d.name).and_then(|n| system.disk(n))?;
            if super::target::load_wrote(layout, d, t, sys) {
                return None;
            }
            let at = std::iter::once(&t.b).chain(t.parts.iter()).find(|b| {
                sys.open_dev(&b.dev_path()).is_some_and(|f| {
                    crate::probe::probe_all(&f).iter().any(|x| {
                        x.kind == ty
                            && x.uuid
                                .as_deref()
                                .is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
                            && same_creation(c, &x.to_json())
                    })
                })
            })?;
            Some((leaf, t, at.name.clone(), at.dev_path(), ty, uuid))
        })?;
    let (leaf, t, at_name, at, ty, uuid) = found;
    let what = match ty.as_str() {
        "crypto_LUKS" => "LUKS container",
        "linux_raid_member" => "md array member",
        _ => "container",
    };
    let (dev, pool, guid, live) = (&z.dev, &z.pool, &z.guid, &z.live_guid);
    Some(
        Problem::new(
            ProblemCode::ZfsStalePool,
            format!(
                "{dev}: the exported ZFS pool {pool} (GUID {guid}) is on {dev}, over the {what} {leaf} (UUID {uuid}), which is on {at} right now, and it is not the imported {pool} (GUID {live}) that the backup has: it wasn't imported when the dump was made, so no backup has it, and the restore would erase it (the partition stage wipes {}, and with it that {what}); if it holds data, open what it is on, import it under another name (`zpool import {guid} NEWNAME`) and dump and back up again, or restore onto another disk; if it is an old install's leftover, clear its labels (`zpool labelclear`) or give --accept-empty {dev} to restore with it erased",
                t.path()
            ),
        )
        .with("dev", dev.as_str())
        .with("target", t.b.name.as_str())
        .with("pool", pool.as_str())
        .with("guid", guid.as_str())
        .with("live_guid", live.as_str())
        .with("container", ty.as_str())
        .with("container_at", at_name.as_str()),
    )
}

impl Builder<'_> {
    /// Whether --accept-empty's DEV names a filesystem format makes anew
    /// that was mounted nowhere when the dump was made (`only_copy`'s).
    pub(crate) fn accepts_unbacked(&self, dev: &str) -> bool {
        self.layout
            .content(dev)
            .is_some_and(|c| self.unbacked(dev, c).is_some_and(|(_, _, mounted)| !mounted))
    }

    /// Whether SRC holds a filesystem format can't make (`cant_make`) and no
    /// backup has: its partition is left empty, as `unbacked_note` says.
    /// One a backup has is a plan problem (NTFS and exFAT aside: commands.rs
    /// `left_empty`).
    pub(crate) fn unmakeable(&self, src: &str) -> bool {
        self.layout
            .content(src)
            .is_some_and(|c| cant_make(c) && self.unbacked(src, c).is_some())
    }

    /// Pool NAME of label record P, which wasn't imported when the dump was
    /// made (WHY), nor was another of its name: a plan problem unless
    /// --accept-empty names one of its devices, then a note; a note too for
    /// a destroyed one.  Nothing is made on its devices, so status's close
    /// check doesn't look for its label there (`Built::zfs_set_aside`).
    pub(crate) fn pool_not_imported(&mut self, p: &Value, name: &str, why: &str) {
        const DESTROYED: u64 = 2; // OpenZFS's POOL_STATE_DESTROYED
        let on: Vec<String> = p
            .get("member_devices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let devs = on.join(", ");
        let asked: Vec<String> = on
            .iter()
            .filter(|d| self.opts.accept_empty.contains(d))
            .cloned()
            .collect();
        if p.get("state").and_then(Value::as_u64) == Some(DESTROYED) {
            self.notes.push(format!(
                "ZFS pool {name} (on {devs}) was destroyed before the dump was made: nothing is made there"
            ));
        } else if asked.is_empty() {
            let dev = on.first().map_or("", String::as_str);
            self.coded(
                Problem::new(
                    ProblemCode::ZfsNotImported,
                    format!(
                        "{why}: no backup has what is in it, and load would make nothing on {devs}; import it, then dump and back up again, or give --accept-empty {dev} to restore without it, {devs} left empty"
                    ),
                )
                .with("dev", dev)
                .with("pool", name)
                .with("guid", s(p, "pool_guid").unwrap_or_default()),
            );
            return;
        } else {
            self.accepted.extend(asked);
            self.notes.push(format!(
                "--accept-empty: ZFS pool {name} (on {devs}) isn't made again: it wasn't imported when the dump was made, so no backup has what was in it, and whatever the target holds there is erased"
            ));
        }
        for d in on {
            if !self.zfs_set_aside.contains(&d) {
                self.zfs_set_aside.push(d);
            }
        }
    }

    /// On an own-tree system, a plan problem for each used disk that holds
    /// none of the tree: its files aren't in the backup, and a restore would
    /// erase its target and leave it empty.  `--leave-out-disk` leaves it
    /// out of the layout, and so out of this check.
    pub(crate) fn other_disk_problems(&mut self) {
        let Some((os, tree)) = own_tree(&self.layout.v) else {
            return;
        };
        let devs = source_devices(self.layout);
        let mut others = Vec::new();
        let mut system = Vec::new();
        for d in self.layout.disks.iter().filter(|d| d.used) {
            if holds_no_source(self.layout, &devs, &d.name) {
                others.push((d.name.clone(), d.describe()));
            } else {
                system.push(d.name.clone());
            }
        }
        // No disk holds the tree: the dump's own problems say why (its
        // refusals); every filesystem gets the note below.
        if others.is_empty() || system.is_empty() {
            return;
        }
        let names: Vec<&str> = others.iter().map(|(n, _)| n.as_str()).collect();
        let what: Vec<&str> = others.iter().map(|(_, d)| d.as_str()).collect();
        let text = format!(
            "{os}: the dump has {} too, which holds nothing of the backup's tree: its files aren't in the backup ({tree}), so a restore would erase its target and leave it empty; to leave it out (no target, nothing erased or written there), give load --leave-out-disk {}; or dump again with --only-disk {}",
            what.join("; "),
            names.join(" --leave-out-disk "),
            system.join(" --only-disk ")
        );
        // `disks`: what --leave-out-disk takes, one a disk (bko-rescue's
        // offer to leave them out, holt-json.md "Plan problems").
        self.coded(
            Problem::new(ProblemCode::DiskNotInBackup, text)
                .with("disks", names)
                .with("system", system)
                .with("os", os),
        );
    }

    /// SRC, a filesystem C (not an LV: `unmounted_lv_note`), when no
    /// backup source has it: mounted nowhere when the dump was made,
    /// or, on an own-tree system, not in the tree.  Its devices (a btrfs's
    /// all), where it was mounted and whether it was.  None where the dump
    /// doesn't record what was mounted (`mounted_at`: Linux's dumps have
    /// it) or what a backup has (`backup_sources`: Sculpt's has none), nor
    /// on `SteamOS`, which says it itself.
    fn unbacked(&self, src: &str, c: &Value) -> Option<(Vec<String>, Vec<String>, bool)> {
        let ty = s(c, "type").unwrap_or_default();
        if !(FILLED.contains(&ty.as_str()) || (self.fam.is_none() && cant_make(c)))
            || super::steamos::of(&self.layout.v).is_some()
        {
            return None;
        }
        let d = self.layout.device(src)?;
        // Something sitting on it (bcache, a member whose array's data
        // starts at its start) is what holds the files, as the dump has it.
        // An ESP: the boot stage puts the boot loader back into it
        // (Proxmox's, TrueNAS's, a mirror's other ESPs are mounted nowhere
        // as a rule), but not into one left out, nor the kernels of one
        // fstab has at /boot.
        let held = d
            .get("holders")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        if held
            || d.at(&["dm", "target"]).and_then(Value::as_str) == Some("lvm")
            || d.get("esp_image").is_some()
            || (is_esp(d) && left_out::held(d).is_none() && !at_boot(self.layout, src))
        {
            return None;
        }
        let mounted_at = |n: &str| -> Option<Vec<String>> {
            self.layout
                .device(n)?
                .get("mounted_at")?
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
        };
        let at = mounted_at(src)?;
        self.layout
            .v
            .at(&["storage", "backup_sources"])
            .and_then(Value::as_array)?;
        // Every device of a btrfs of several.
        let uuid = s(c, "uuid");
        let mut devs = vec![src.to_string()];
        if ty == "btrfs" {
            devs.extend(
                self.layout
                    .arr(&["storage", "btrfs"])
                    .iter()
                    .filter(|f| uuid.is_some() && s(f, "uuid") == uuid)
                    .filter_map(|f| f.get("devices").and_then(Value::as_array))
                    .flatten()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .filter(|x| x != src),
            );
        }
        // A seed device that stays by itself: the backup of what is built on
        // it has its files, and `btrfs_seeds` says what it is made as.
        let on_it = uuid
            .filter(|_| ty == "btrfs")
            .map_or_else(Vec::new, |u| super::seeds::built_on(&self.layout.v, &u));
        if source_devices(self.layout)
            .iter()
            .any(|x| devs.contains(x) || on_it.contains(x))
        {
            return None;
        }
        let mounted = devs
            .iter()
            .any(|n| mounted_at(n).is_some_and(|a| !a.is_empty()))
            || self
                .layout
                .arr(&["storage", "mounts"])
                .iter()
                .any(|m| s(m, "device").is_some_and(|n| devs.contains(&n)));
        // Elsewhere a mount is a backup source, or left out on purpose
        // (report/sources.rs `not_backed_up`).
        if mounted && own_tree(&self.layout.v).is_none() {
            return None;
        }
        Some((devs, at, mounted))
    }

    /// A WARNING note, `not_restored`, for SRC (content C) when `unbacked`
    /// finds no backup source has it.
    pub(crate) fn unbacked_note(&mut self, src: &str, c: &Value) {
        let Some((devs, at, mounted)) = self.unbacked(src, c) else {
            return;
        };
        let ty = s(c, "type").unwrap_or_default();
        let label = s(c, "label")
            .map(|l| format!(" \"{l}\""))
            .unwrap_or_default();
        let fstab: Vec<(String, String)> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| s(e, "resolves_to").is_some_and(|r| devs.contains(&r)))
            .filter_map(|e| Some((s(e, "file")?, s(e, "options").unwrap_or_default())))
            .collect();
        let (why, what) = match own_tree(&self.layout.v) {
            Some((os, tree)) if mounted => (
                format!(
                    "it was mounted at {} when the dump was made, but the backup of {os} is its own tree, {tree}",
                    at.join(", ")
                ),
                "not_in_tree",
            ),
            _ => {
                let line = match fstab.first() {
                    Some((file, opts)) => {
                        let o: Vec<&str> = opts.split(',').collect();
                        let how = if o.contains(&"x-systemd.automount") {
                            ", an automount nothing had used"
                        } else if o.contains(&"noauto") {
                            ", noauto"
                        } else {
                            ""
                        };
                        format!(" (fstab's line for {file}{how})")
                    }
                    None => String::new(),
                };
                (
                    format!("it was mounted nowhere when the dump was made{line}"),
                    "unmounted_fs",
                )
            }
        };
        if !mounted && !self.unbacked.iter().any(|x| x == src) {
            self.unbacked.push(src.to_string());
        }
        let (made, keep) = if cant_make(c) {
            (
                "isn't made again, its partition is left EMPTY",
                "back it up another way",
            )
        } else {
            (
                "is made anew, EMPTY",
                "mount it and back up again (or back it up another way)",
            )
        };
        let text = format!(
            "{src}: WARNING: its {ty}{label} {made}: {why}, so no backup of files has what was on it, and whatever the target holds there is erased; if it holds data, {keep} before restoring onto that disk"
        );
        let mut n = Note::new(NoteCode::NotRestored, text)
            .with("device", src)
            .with("what", what);
        if let Some((file, _)) = fstab.first() {
            n = n.with("mount", file.as_str());
        }
        self.coded_note(n);
    }
}
