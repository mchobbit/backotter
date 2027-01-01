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
//! disks that erases the only copy.  So it is never done unsaid:
//!
//!   - a filesystem: a WARNING note, `not_restored` (`unbacked_note`, from
//!     format); one mounted nowhere that a target this run wipes holds
//!     right now as the dump found it (the source's own disk: its only
//!     copy), or may hold (it can't be read, or it can't be told whether
//!     that one is there or one an earlier restore made), a plan problem,
//!     `only_copy`, unless `--accept-empty` names it
//!     (`only_copy_problems`, audit r2stacks-3); on an md array or in a
//!     LUKS container, where a target holds that container right now as
//!     the dump found it, or may hold it (its place can't be read; audit
//!     list A item 8, A27's md and LUKS exclusions).  So are, since
//!     2026-12-24 (the user's calls), one that was mounted but that another
//!     mount hid, or whose rest no backup has (its note is
//!     load/covered.rs's; since 2026-12-25 also where only a directory of it
//!     was mounted, `partly_mounted`), and on KDE Linux, Tiny Hat and Ubuntu Core one on
//!     the system's own disk that isn't of its tree, mounted or not, whatever
//!     its type (`extra_partition`), in LUKS, on LVM or on md too, and what
//!     load makes nothing of there (apart.rs);
//!   - a container the dump found closed (a LUKS container no crypt device
//!     was open on, crypto-1; an md member of no running array), which load
//!     makes nothing on: a note (rawvol.rs `closed_lv_note`); where a target
//!     this run wipes holds it right now as the dump found it, or may hold
//!     it (its place can't be read), `only_copy` too (`closed_problems`;
//!     beside an own tree it is one of apart.rs's);
//!   - an exported ZFS pool under an imported pool's name but with another
//!     GUID (nothing restores it, commands.rs's WARNING note): where a
//!     target this run wipes holds its label right now, or, for a pool on
//!     LUKS or md, the container whose wipe erases it, a plan problem,
//!     `zfs_stale_pool`, unless `--accept-empty` names its device
//!     (`stale_pool_problems`, audit list A entry 6; review-today P-5);
//!   - a ZFS pool that wasn't imported when the dump was made, nor another
//!     of its name: a plan problem, `zfs_not_imported`, unless
//!     `--accept-empty` names one of its devices (`pool_not_imported`); with
//!     something else on one of them, no answer takes it;
//!   - on an own-tree system, a whole other disk none of the tree is on: a
//!     plan problem, as `SteamOS`'s (the user's call of 2026-12-03,
//!     docs/design/steamos.md), with `--leave-out-disk` to leave it
//!     untouched (`other_disk_problems`; layout.rs `leave_out_disks`).  So
//!     is one that the backup has only raw volumes' images of, where a
//!     filesystem beside them was mounted (the user's call of 2026-12-24;
//!     `outside`), or a ZFS pool there was imported, with a dataset of it
//!     mounted or not (the user, 2026-12-25).  Where nothing beside them was
//!     mounted or imported, that disk is made, and what is on another LV there
//!     (a filesystem mounted nowhere, a closed LUKS container, an md member) is
//!     `only_copy` as on any system, until `--accept-empty` or
//!     `--leave-out-disk` (`has_own_rule`; the user, 2026-12-28).  So is what
//!     an md array has on a partition there (`lost_md_partitions`), and what
//!     was mounted on a disk whose volume group is on the system's own disk
//!     too, so that it can't be left out (`on_a_tied_disk`; both the user,
//!     2026-12-28);
//!   - on an own-tree system, an imported ZFS pool whose disk can't be left
//!     out, as one on the system's own disk (a partition, an LV or a LUKS
//!     container there): a plan problem on any target, `disk_not_in_backup`
//!     too, unless `--accept-empty` names it (`kept_pools`; the user,
//!     2026-12-25).  Not one that load can't make, which it refuses for that.
//!
//! `SteamOS` has its own of both (load/steamos.rs `steamos_layout_problems`).
//! An LV mounted nowhere has its own note (rawvol.rs `unmounted_lv_note`),
//! and the same refusal (`lost_lv`, `as_one`: the user, 2026-12-25); a mounted one left out of an own
//! tree gets `unbacked_note`'s.  One that another mount hid, mounted but not
//! read, is load/covered.rs's.  An ESP is left to the boot stage, which puts
//! the boot loader back into it (an unmounted one is the rule on Proxmox,
//! `TrueNAS` and a mirror's other ESPs), but for another system's beside an own
//! tree (`extra_esp`); an fstab one that wasn't mounted is said by the dump,
//! and one at /boot, whose kernels nothing puts back, here too.  What
//! bko-backup left out has a question of its own (left_out.rs).

use super::apart::{self, Apart, Holds};
use super::codes::{Note, NoteCode, Problem, ProblemCode};
use super::commands::{Builder, Built};
use super::layout::{Disk, Layout};
use super::target::{Mapping, System, TargetDisk};
use super::{Options, Stage};
use crate::blockdev::BlockDev;
use crate::bytes::ByteSource;
use crate::covered;
use crate::json::{Obj, Value};
use crate::other::Family;
use crate::parttable::Table;
use crate::probe::Content;
use crate::sys::Sys;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// The own-tree systems whose disk may have partitions of the user's own
/// beside the system's.  (The dump refuses such a disk of Puppy, `EasyOS` and
/// `ZimaOS`.)
const TAKES_EXTRA: [&str; 3] = ["KDE Linux", "Tiny Hat", "Ubuntu Core"];

/// The system of dump V, if its disk may have such partitions, and what its
/// tree is: one of those, whose plan refuses to erase them where they are, or
/// `SteamOS`, whose plan only warns of them (the user's call).
pub(crate) fn has_extra(v: &Value) -> Option<(&'static str, &'static str)> {
    // DECISION(steamos-extra-partition): SteamOS: a partition of the user's own beside the system's
    // gets only a warning, and a restore in place erases it. Alternative: refuse until
    // --accept-empty, as KDE Linux, Tiny Hat and Ubuntu Core do. User, 2026-12-24.
    let warns = |os: &str| os == "SteamOS";
    crate::covered::tree_of(v).filter(|(os, _)| TAKES_EXTRA.contains(os) || warns(os))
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

/// Whether the backup of a system whose os-release's ID is ID is its own tree
/// (`own_tree`, and `SteamOS`), so that load makes no other disk of it, and can
/// only leave one out: for dump, which looks at the disks first.
pub(crate) fn own_tree_id(id: Option<&str>) -> bool {
    let ids = [
        crate::sysupdate::KDE_OS_ID,
        crate::tinyhat::OS_ID,
        crate::puppy::OS_ID,
        crate::easyos::OS_ID,
        crate::snapcore::OS_ID,
        crate::zimaos::OS_ID,
        crate::steamos::OS_ID,
    ];
    id.is_some_and(|id| ids.contains(&id))
}

/// What the dump says to do for a filesystem on another disk of such a system:
/// mounting it, or starting what it is on, gets it into no backup.
pub(crate) const ANOTHER_WAY: &str =
    "back it up another way, as the backup of this system is its own partitions only";

/// The devices the backup's sources are on (`storage.backup_sources`'
/// `device`s).
pub(crate) fn source_devices(layout: &Layout) -> Vec<String> {
    layout
        .arr(&["storage", "backup_sources"])
        .iter()
        .filter_map(|b| s(b, "device"))
        .collect()
}

/// The devices of the backup's sources but for the raw volumes: on an
/// own-tree system, its tree's.
pub(crate) fn tree_devices(layout: &Layout) -> Vec<String> {
    let raw = raw_volumes(layout);
    let mut devs = source_devices(layout);
    devs.retain(|d| !raw.contains(d));
    devs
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

/// The used disks of an own-tree system that a restore isn't to make, as the
/// files on them aren't in the backup:
///   - those that hold none of its sources (`holds_no_source`);
///   - those whose only sources are raw volumes (a virtual machine's disk on
///     LVM), where a filesystem beside them was mounted, or a ZFS pool
///     imported: it would come back empty.  With neither there, what a
///     backup of that disk can have is in this one, and it is made (what
///     nothing had mounted or open on an LV there is refused where a target
///     holds it, `has_own_rule`); or where such a volume is on a partition of
///     an array, which load doesn't make.
///
/// Disks that can only be left out together (`Layout::tied_disks`) are named
/// together.  With one of the tree's own among them there is no way out:
/// `Builder::unbacked_note` says what comes back empty, `on_a_tied_disk` has what
/// was mounted there, and `kept_pools` the pools.
pub(crate) fn outside(layout: &Layout) -> Vec<String> {
    let devs = source_devices(layout);
    let files = tree_devices(layout);
    let of_tree = |d: &str| !holds_no_source(layout, &files, d);
    let lost = mounted_outside(layout, false);
    let empty = |d: &str| {
        let d = [d.to_string()];
        let unmade = |x: &String| on_arrays_part(layout, x, 0) && layout.on_disks(x, &d, 0);
        holds_no_source(layout, &devs, &d[0])
            || lost.iter().any(|x| layout.on_disks(&x.on[0], &d, 0))
            || devs.iter().any(unmade)
    };
    let used: Vec<&str> = layout
        .disks
        .iter()
        .filter(|d| d.used)
        .map(|d| d.name.as_str())
        .collect();
    // (A dump that refused has no disk with the tree.)
    let tree = used.iter().any(|d| of_tree(d));
    // DECISION(raw-volume-disk-beside-own-tree): where the backup is the system's own tree, a data
    // disk of which it has only a volume's image is refused until --leave-out-disk. Alternative:
    // restore the image, and note that the rest comes back empty. User, 2026-12-24.
    let refused = |d: &str| {
        let with = layout.tied_disks(d);
        tree && !with.iter().any(|x| of_tree(x)) && with.iter().any(|x| empty(x))
    };
    used.into_iter()
        .filter(|d| holds_no_source(layout, &devs, d) || refused(d))
        .map(str::to_string)
        .collect()
}

/// Whether DEV is on a partition of an md array (or of a mapped device),
/// however many layers up.
fn on_arrays_part(layout: &Layout, dev: &str, depth: usize) -> bool {
    let up = |x: &String| on_arrays_part(layout, x, depth + 1);
    array_of_partition(layout, dev).is_some() || (depth < 8 && layout.slaves(dev).iter().any(up))
}

/// The used disks of an own-tree system that a restore isn't to make
/// (`outside`; name and `describe`) and the names of the others; None when
/// there are none of either.
fn other_disks(layout: &Layout) -> Option<(Vec<(String, String)>, Vec<String>)> {
    let out = outside(layout);
    let mut others = Vec::new();
    let mut system = Vec::new();
    for d in layout.disks.iter().filter(|d| d.used) {
        if out.contains(&d.name) {
            others.push((d.name.clone(), d.describe()));
        } else {
            system.push(d.name.clone());
        }
    }
    (!others.is_empty() && !system.is_empty()).then_some((others, system))
}

/// `dump`'s warning for the report V, whose backup is its system's own tree,
/// of the used disks that load refuses it for (`other_disk_problems`), with
/// the option that answers it (`Sys::warn_refused`): none where load can't
/// leave them out, and what to do then (`cant_leave_out`).
/// `SteamOS` has its own (`steamos::dump_warnings`).
pub(crate) fn dump_warning(v: &Value) -> Option<(String, Option<&'static str>)> {
    let (os, _) = own_tree(v)?;
    let layout = Layout::from_json(v.clone()).ok()?;
    let (others, system) = other_disks(&layout)?;
    let (names, what): (Vec<String>, Vec<String>) = others.into_iter().unzip();
    let stuck = cant_leave_out(&layout, &names, &system);
    let accept = stuck.is_none().then_some("--leave-out-disk");
    let flag = accept.map_or_else(String::new, |a| {
        format!(" unless given {a} {}", names.join(&format!(" {a} ")))
    });
    let images = raw_images_on(&layout, &names).map_or_else(String::new, |(images, _)| {
        format!(", and the backup has only the {images}")
    });
    // (dump --only-disk refuses to leave out a volume group in use, as one with
    // raw volumes is.)
    let again = match stuck {
        Some(todo) => format!("; {todo}"),
        None if !images.is_empty() => String::new(),
        None => format!(
            "; or dump again with --only-disk {}",
            system.join(" --only-disk ")
        ),
    };
    let text = format!(
        "{os}: nothing of the backup's tree is on {}{images}: its files aren't in the backup, and bko-holt load refuses this layout{flag}{again}",
        what.join("; ")
    );
    Some((text, accept))
}

/// The used disks of such a system or of `SteamOS` that load refuses, and the
/// others.  None: it isn't one, or has none of either.
fn beside(layout: &Layout) -> Option<(Vec<String>, Vec<String>)> {
    let Some(st) = super::steamos::of(&layout.v) else {
        own_tree(&layout.v)?;
        let (others, system) = other_disks(layout)?;
        return Some((others.into_iter().map(|(n, _)| n).collect(), system));
    };
    let used = layout.disks.iter().filter(|d| d.used);
    let (system, others): (Vec<_>, Vec<_>) =
        used.partition(|d| !super::steamos::roles_on(st, d).is_empty());
    let names = |l: Vec<&Disk>| -> Vec<String> { l.iter().map(|d| d.name.clone()).collect() };
    (!system.is_empty() && !others.is_empty()).then(|| (names(others), names(system)))
}

/// What load and dump say of the disk N of such a system or of `SteamOS`,
/// whose table load can't make: the disks to leave out together, which load
/// takes, or what to do as it takes none (`cant_leave_out`; None: the backup
/// has something of N, if only a raw volume's image, for which nothing asks
/// whether to leave N out).  None: it is no such system.
pub(crate) fn way_without(l: &Layout, n: &str) -> Option<Result<Vec<String>, Option<String>>> {
    if super::steamos::of(&l.v).is_none() && own_tree(&l.v).is_none() {
        return None;
    }
    let with = l.tied_disks(n);
    let of = beside(l).filter(|(others, _)| others.iter().any(|d| d == n));
    let asked = of.is_some() || holds_no_source(l, &source_devices(l), n);
    if asked && l.leave_out_disks(&with).problems.is_empty() {
        return Some(Ok(with));
    }
    Some(Err(of.and_then(|(_, system)| {
        let mut out = with;
        out.retain(|d| !system.contains(d));
        cant_leave_out(l, &out, &system)
    })))
}

/// LAYOUT without the disks that load refuses it for until --leave-out-disk
/// names them, which the dump says with that option (`dump_warning`, and
/// `SteamOS`'s own): nothing on those is refused for anything else then.  None:
/// it has none, or load can't leave them out.
pub(crate) fn without_outside(layout: &Layout) -> Option<Layout> {
    let (names, _) = beside(layout)?;
    let left = layout.leave_out_disks(&names);
    (!names.is_empty() && left.problems.is_empty()).then_some(left.layout)
}

/// The devices of LAYOUT's raw volumes, whose images the backup has
/// (`crate::qubes`).
fn raw_volumes(layout: &Layout) -> Vec<String> {
    let raw = |d: &&Value| d.get("raw_volume").is_some_and(|r| !r.is_null());
    let all = layout.arr(&["storage", "dm_devices"]).iter();
    all.filter(raw).filter_map(|d| s(d, "name")).collect()
}

/// The images that the backup has of raw volumes and raw partitions on DISKS,
/// within a sentence, and whether they are several; None: it has none.
fn raw_images_on(layout: &Layout, disks: &[String]) -> Option<(String, bool)> {
    let on = |d: &String| layout.on_disks(d, disks, 0);
    let volumes = raw_volumes(layout).into_iter().filter(on);
    let volumes: Vec<String> = volumes.filter_map(|d| lv_name(layout, &d)).collect();
    let parts = crate::rawpart::of_layout(&layout.v).into_iter();
    let parts: Vec<String> = parts.map(|(name, _, _)| name).filter(on).collect();
    let named = |what: &str, all: &[String]| match all {
        [] => None,
        [one] => Some(format!("raw {what} {one}")),
        _ => Some(format!("raw {what}s {}", all.join(", "))),
    };
    let of = [named("volume", &volumes), named("partition", &parts)];
    let of: Vec<String> = of.into_iter().flatten().collect();
    let many = volumes.len() + parts.len() > 1;
    let s = if many { "s" } else { "" };
    (!of.is_empty()).then(|| (format!("image{s} of the {}", of.join(" and the ")), many))
}

/// `disk_not_in_backup`'s `images`: what the backup has an image of on DISKS,
/// each with those of them that it is on.  With them left out no such image is
/// written.
pub(crate) fn images_on(layout: &Layout, disks: &[String]) -> Value {
    let sources = layout.arr(&["storage", "backup_sources"]).iter();
    let raw = sources.filter(|b| b.get_str("fstype") == Some("raw"));
    let images = raw.filter_map(|b| s(b, "device")).filter_map(|dev| {
        let mut on = disks.to_vec();
        on.retain(|d| layout.on_disks(&dev, std::slice::from_ref(d), 0));
        let name = lv_name(layout, &dev).unwrap_or(dev);
        (!on.is_empty()).then(|| Obj::new().set("name", name).set("disks", on).build())
    });
    Value::Arr(images.collect())
}

/// What `--leave-out-disk` DISK says of the images that the backup has of what
/// is on it.
pub(crate) fn images_stay(layout: &Layout, disk: &str) -> String {
    match raw_images_on(layout, &[disk.to_string()]) {
        None => String::new(),
        Some((image, false)) => format!("; the {image} isn't written, and stays in the backup"),
        Some((images, true)) => format!("; the {images} aren't written, and stay in the backup"),
    }
}

/// Whether DEV lies on raw volumes alone (RAW), however many layers up, as a
/// partition of one that kpartx maps does: it is in the images that the backup
/// has of them.
fn in_an_image(layout: &Layout, raw: &[String], dev: &str, depth: usize) -> bool {
    let under = layout.slaves(dev);
    raw.iter().any(|r| r == dev)
        || (depth < 8
            && !under.is_empty()
            && under.iter().all(|x| in_an_image(layout, raw, x, depth + 1)))
}

/// A filesystem or ZFS pool of `mounted_outside`.
struct Lost {
    /// Its devices (a btrfs's or a pool's all; never none).
    on: Vec<String>,
    /// Where it was mounted; empty: a pool with no dataset mounted.
    at: Vec<String>,
    /// The pool's name.
    pool: Option<String>,
}

/// The filesystems that were mounted, and the ZFS pools that were imported,
/// when an own-tree system's dump was made but that no source of the backup is
/// on.  Not one that was read at the tree's own place (load/covered.rs), or
/// that is inside a raw volume's image; an ESP only with ESPS (the module doc).
/// Nor a pool that the dump knows no device of, which load can't make and
/// refuses on any system.
fn mounted_outside(layout: &Layout, esps: bool) -> Vec<Lost> {
    let v = &layout.v;
    let sources = source_devices(layout);
    let raw = raw_volumes(layout);
    let hidden = crate::covered::Hidden::of(v);
    let mut out: Vec<Lost> = Vec::new();
    for e in layout.arr(&["storage", "mounts"]) {
        let devs = crate::covered::devices(v, e);
        let devs: Vec<String> = devs.iter().map(ToString::to_string).collect();
        let Some(at) = s(e, "target").filter(|_| !devs.is_empty()) else {
            continue;
        };
        if devs.iter().any(|d| sources.contains(d))
            || hidden.has_read(v, &devs)
            || devs.iter().all(|d| in_an_image(layout, &raw, d, 0))
            || (crate::covered::is_esp(v, e) && !esps)
        {
            continue;
        }
        match out.iter_mut().find(|x| x.on.contains(&devs[0])) {
            Some(x) => x.at.push(at),
            None => out.push(Lost {
                on: devs,
                at: vec![at],
                pool: None,
            }),
        }
    }
    // (The mount of a dataset names no device.)
    for p in layout.arr(&["storage", "zfs", "tools", "imported_pools"]) {
        let (on, _) = super::commands::pool_devices(layout, p);
        if !on.iter().all(|d| in_an_image(layout, &raw, d, 0)) {
            let name = s(p, "name").unwrap_or_default();
            let at = layout.pool_mounts(&name);
            let pool = Some(name);
            out.push(Lost { on, at, pool });
        }
    }
    out
}

/// What was in use on its devices (`mounted_outside`), within a sentence.
fn lost_text(layout: &Layout, Lost { on, at, pool }: &Lost) -> String {
    let c = layout.content(&on[0]);
    let of = |k: &str| c.and_then(|c| s(c, k));
    let what = pool.as_ref().map(|p| format!("ZFS pool {p}"));
    let what = what.unwrap_or_else(|| {
        let ty = of("type").unwrap_or_else(|| "filesystem".into());
        let label = of("label").map(|l| format!(" \"{l}\"")).unwrap_or_default();
        ty + &label
    });
    let was = if at.is_empty() {
        "imported".to_string()
    } else {
        format!("mounted at {}", at.join(", "))
    };
    let on = on
        .iter()
        .map(|d| lv_name(layout, d).unwrap_or_else(|| d.clone()));
    let on: Vec<String> = on.collect();
    format!("the {what} on {}, which was {was}", on.join(" and "))
}

/// What to do about the disks NAMES, which `disk_not_in_backup` refuses,
/// where load can't leave them out (`Layout::leave_out_disks`: a pool of
/// theirs is on another disk too, as the system's own, or on one that the dump
/// lacks): why, and to dump again with the system's, SYSTEM, alone; within a
/// sentence.  None: it can.
pub(crate) fn cant_leave_out(l: &Layout, names: &[String], system: &[String]) -> Option<String> {
    let left = l.leave_out_disks(names);
    if left.problems.is_empty() {
        return None;
    }
    let too = &l.tied(names)[names.len()..];
    let why = if !left.why.is_empty() {
        format!(", as {}", left.why.join(" and "))
    } else if too.is_empty() {
        String::new()
    } else {
        format!(", as what is there is partly on {}", too.join(" and "))
    };
    // (dump --only-disk refuses to leave out a volume group in use.)
    let on = |g: &&Value| {
        let mut pvs = g.arr_at(&["physical_volumes"]).iter();
        pvs.any(|p| s(p, "device").is_some_and(|d| l.on_disks(&d, names, 0)))
    };
    let vgs = l.arr(&["storage", "lvm", "volume_groups"]).iter();
    let vgs: Vec<String> = vgs.filter(on).filter_map(|g| s(g, "name")).collect();
    // (Nor does load take a dump with a pool that was imported on them.)
    let pools = l.arr(&["storage", "zfs", "tools", "imported_pools"]).iter();
    let pools = pools.filter(|p| {
        let (on, _) = super::commands::pool_devices(l, p);
        on.iter().any(|d| l.on_disks(d, names, 0))
    });
    let pools: Vec<String> = pools.filter_map(|p| s(p, "name")).collect();
    let steps = [
        ("ZFS pool", "zpool export", pools),
        ("volume group", "vgchange -an", vgs),
    ];
    let steps = steps.iter().filter(|(_, _, on)| !on.is_empty());
    let (what, how): (Vec<&str>, Vec<String>) = steps
        .map(|(what, how, on)| (*what, format!("`{how} {}`", on.join(" "))))
        .unzip();
    let first = if what.is_empty() {
        String::new()
    } else {
        format!(
            " once no {} there is in use ({})",
            what.join(" or "),
            how.join(", then ")
        )
    };
    Some(format!(
        "load can't leave {} out{why}: dump again with --only-disk {}{first}",
        if names.len() == 1 { "it" } else { "them" },
        system.join(" --only-disk ")
    ))
}

/// Adds to OUT the disks and partitions that DEVS, a pool's devices, are on,
/// through a volume of another pool too (which `Layout::on_disks` doesn't
/// follow).  Whether load makes all that is between:
/// no partition of an array or of a volume, and no mapping but an LV and a LUKS
/// container (commands.rs `items`).
fn pool_is_on(layout: &Layout, devs: &[String], depth: usize, out: &mut Vec<String>) -> bool {
    use super::commands::{pool_devices, vdev_refusals, zvols_of};
    let pools = layout.arr(&["storage", "zfs", "tools", "imported_pools"]);
    let has = |z: &str, d: &str| {
        let parts = layout.device(z).map(|z| z.arr_at(&["partitions"]));
        let mut parts = parts.into_iter().flatten();
        parts.any(|p| p.get_str("name") == Some(d))
    };
    let mut made = true;
    for d in devs {
        if is_leaf(layout, d) {
            out.push(d.clone());
            continue;
        }
        let volume = pools.iter().find_map(|p| {
            let of = zvols_of(layout, p.get_str("name")?).into_iter();
            let mut of = of.map(|(z, _)| z);
            of.find(|z| z == d || has(z, d)).map(|z| (p, z))
        });
        let (under, makes) = if let Some((p, z)) = volume {
            let makes = z == *d && vdev_refusals(layout, p).is_empty();
            (pool_devices(layout, p).0, makes)
        } else if let Some(array) = array_of_partition(layout, d) {
            (vec![array], false)
        } else {
            let under = layout.slaves(d);
            let on = under.first().and_then(|u| layout.content(u));
            let luks = on.and_then(|c| c.get_str("type")) == Some("crypto_LUKS");
            let dm = layout.device(d).and_then(|x| x.str_at(&["dm", "target"]));
            let makes = dm.is_none_or(|t| t == "lvm" || (t == "crypt" && luks));
            (under, makes)
        };
        let below = depth >= 8 || pool_is_on(layout, &under, depth + 1, out);
        made &= makes && below;
    }
    made
}

/// One of `kept_pools`.
struct Kept {
    /// What is said of it.
    text: String,
    /// Its devices, by the name that --accept-empty is told first.
    names: Vec<String>,
    /// Whether load can make it.  If not, load refuses the layout for that, and
    /// --accept-empty is no answer.
    made: bool,
}

/// The imported pools of an own-tree system (`mounted_outside`) that a restore
/// would make again empty, but that no disk `outside` has is on: their disks
/// can't be left out.  The pool is on the tree's disk, wholly or with a device
/// alone, if only a cache, or the backup has a raw partition's image of its
/// disk.  (None of these systems has its tree on ZFS.)  Not one with a device
/// that the dump doesn't have, which has its own refusal (`pool_warnings`).
fn kept_pools(layout: &Layout) -> Vec<Kept> {
    let Some((os, tree)) = own_tree(&layout.v) else {
        return Vec::new();
    };
    let out = outside(layout);
    let pools = layout.arr(&["storage", "zfs", "tools", "imported_pools"]);
    let kept = mounted_outside(layout, false).into_iter().filter_map(|x| {
        let name = x.pool.as_deref()?;
        let p = pools.iter().find(|p| p.get_str("name") == Some(name))?;
        let mut on = Vec::new();
        let made = pool_is_on(layout, &x.on, 0, &mut on)
            && super::commands::vdev_refusals(layout, p).is_empty();
        if on.iter().any(|d| layout.on_disks(d, &out, 0))
            || !super::commands::unknown_vdevs(layout, p).is_empty()
        {
            return None;
        }
        let what = lost_text(layout, &x);
        let empty = made.then_some(" and would come back EMPTY");
        let empty = empty.unwrap_or_default();
        let first = lv_name(layout, &x.on[0]).unwrap_or_else(|| x.on[0].clone());
        let names = x.on.iter().flat_map(|d| names_of(layout, d));
        Some(Kept {
            text: format!("{os}: {what}, isn't in the backup ({tree}){empty}"),
            names: std::iter::once(first).chain(names).collect(),
            made,
        })
    });
    kept.collect()
}

/// `dump`'s warnings for the report V, whose backup is its system's own tree,
/// of the imported pools that load refuses it for: `kept_pools`, and one with a
/// device that the dump doesn't have, as one still imported on a disk that
/// --only-disk left out; with the option that answers it, if one does.
pub(crate) fn pool_warnings(v: &Value) -> Vec<(String, Option<&'static str>)> {
    let Some((os, _)) = crate::covered::tree_of(v) else {
        return Vec::new();
    };
    let Ok(layout) = Layout::from_json(v.clone()) else {
        return Vec::new();
    };
    let kept = kept_pools(&layout).into_iter().map(|Kept { text, names, made }| {
        if !made {
            return (format!("{text}, and bko-holt load refuses this layout, whatever option it is given, as it can't make that pool again: copy off what it holds, take it and what it is on away, then dump and back up again"), None);
        }
        let text = format!(
            "{text}: bko-holt load refuses this layout unless given --accept-empty {}",
            names[0]
        );
        (text, Some("--accept-empty"))
    });
    let pools = layout
        .arr(&["storage", "zfs", "tools", "imported_pools"])
        .iter();
    let unknown = pools.filter_map(|p| {
        let unknown = super::commands::unknown_vdevs(&layout, p);
        let name = s(p, "name").filter(|_| !unknown.is_empty())?;
        Some((format!("{os}: the ZFS pool {name} is imported, but the dump has no device for its {}: bko-holt load refuses this layout; its files aren't in the backup, so export it (`zpool export {name}`), then dump and back up again", unknown.join(" and ")), None))
    });
    kept.chain(unknown).collect()
}

/// The disks and partitions that SRC is on, through the LUKS containers, LVs
/// and md arrays (or the partition of one) between; SRC, if it is one itself.
fn under(layout: &Layout, src: &str) -> Vec<String> {
    let array = array_of_partition(layout, src);
    let mut out = Vec::new();
    leaves(layout, array.as_deref().unwrap_or(src), 0, &mut out);
    out
}

/// Whether SRC is a disk or partition of the disk that the tree of a system is
/// on that has partitions of the user's own beside it (`has_extra`), or what
/// is on one, however many layers up.
pub(crate) fn on_the_trees_disk(layout: &Layout, src: &str) -> bool {
    if has_extra(&layout.v).is_none() {
        return false;
    }
    let tree = tree_devices(layout);
    let under = under(layout, src);
    let mut disks = under.iter().filter_map(|n| disk_of(layout, n));
    disks.any(|d| !holds_no_source(layout, &tree, &d.name))
}

/// Whether a restore empties SRC where load makes nothing on it: a partition,
/// whose start and end are zeroed, or what a LUKS container has inside, as that
/// gets another key (or, with its header kept, is cleared: load/keptwipe.rs).
/// An LV or an md array is put back where it was, with what is left there of its
/// content.
pub(crate) fn emptied(layout: &Layout, src: &str) -> bool {
    is_leaf(layout, src) || in_luks(layout, src)
}

/// Whether SRC is an opened LUKS container.
fn in_luks(layout: &Layout, src: &str) -> bool {
    let uuid = layout.device(src).and_then(|d| d.at(&["dm", "luks_uuid"]));
    uuid.is_some_and(|u| !u.is_null())
}

/// What `--accept-empty` may call SRC, a filesystem beside an own tree
/// (`beside_the_tree`) that is refused where it is: SRC, or what it is on, each
/// by its name, a LUKS container's by the one it was opened under too, an LV's
/// as VG/LV.
pub(crate) fn names_of(layout: &Layout, src: &str) -> Vec<String> {
    let mut on = vec![src.to_string()];
    let mut i = 0;
    while beside_the_tree(layout, src) && i < on.len() {
        if !is_leaf(layout, &on[i]) {
            let under = layout.slaves(&on[i]).into_iter();
            for x in under.chain(array_of_partition(layout, &on[i])) {
                if !on.contains(&x) {
                    on.push(x);
                }
            }
        }
        i += 1;
    }
    let also = |n: &String| {
        let d = layout.device(n);
        let mapped = d.and_then(|d| d.str_at(&["dm", "dm_name"]));
        [mapped.map(str::to_string), lv_name(layout, n)]
    };
    let mut names: Vec<String> = on.iter().flat_map(also).flatten().collect();
    names.extend(on);
    names
}

/// The same of a system whose plan refuses to erase one where it is
/// (`TAKES_EXTRA`).
fn beside_the_tree(layout: &Layout, src: &str) -> bool {
    own_tree(&layout.v).is_some_and(|(os, _)| TAKES_EXTRA.contains(&os))
        && on_the_trees_disk(layout, src)
}

/// `extra_at` of a system whose plan refuses to erase one where it is.
fn extra_partition(layout: &Layout, src: &str) -> Option<Vec<String>> {
    extra_at(layout, src).filter(|_| beside_the_tree(layout, src))
}

/// Where SRC was mounted when the dump was made, if it is on a data disk of an
/// own-tree system, however many layers up, and no backup has its files, but that
/// disk can't be left out: its volume group is on the system's disk too.  (One that
/// can be is to be: `outside`.)
pub(super) fn on_a_tied_disk(layout: &Layout, src: &str) -> Option<Vec<String>> {
    // DECISION(mounted-lv-of-a-group-on-both-disks): where the backup is the system's own tree, a
    // volume group is on the system's disk and on a data disk, and a file system on that data
    // disk was mounted, on a logical volume or beside the group: a restore in place is refused
    // until --accept-empty. Alternative: only a note. User, 2026-12-28.
    if !on_a_data_disk(layout, src) || has_own_rule(layout, src) {
        return None;
    }
    let mut lost = mounted_outside(layout, false).into_iter();
    let its = lost.find(|x| x.pool.is_none() && x.on.iter().any(|d| d == src))?;
    Some(its.at)
}

/// Whether SRC is on a disk of an own-tree system that has nothing of its tree,
/// or partly on one.
fn on_a_data_disk(layout: &Layout, src: &str) -> bool {
    let tree = tree_devices(layout);
    let on = under(layout, src);
    let mut disks = on.iter().filter_map(|x| disk_of(layout, x));
    own_tree(&layout.v).is_some() && disks.any(|d| holds_no_source(layout, &tree, &d.name))
}

/// Where SRC was mounted when the dump was made (empty: nowhere), if it is a
/// partition of the user's own on the system's disk (`on_the_trees_disk`): no
/// backup of that system ever has its files.
pub(crate) fn extra_at(layout: &Layout, src: &str) -> Option<Vec<String>> {
    let d = layout.device(src)?;
    if !on_the_trees_disk(layout, src) || (is_esp(d) && !extra_esp(layout, src)) {
        return None;
    }
    // (Its bytes are in the backup; or it is one of LVM's own layers.)
    let set = |k: &[&str]| d.at(k).is_some_and(|x| !x.is_null());
    if set(&["raw_volume"]) || set(&["dm", "lv_layer"]) {
        return None;
    }
    let mut outside = mounted_outside(layout, true).into_iter();
    if let Some(x) = outside.find(|x| x.on.iter().any(|d| d == src)) {
        return Some(x.at);
    }
    // One read at a place of the tree's own is mounted too; and what is on a
    // device with holders isn't a filesystem's files.
    let none = |k: &str| d.get(k).and_then(Value::as_array).map(Vec::is_empty);
    let read = source_devices(layout).iter().any(|x| x == src);
    let mut mounts = layout.arr(&["storage", "mounts"]).iter();
    let nowhere = none("mounted_at") == Some(true)
        && !mounts.any(|e| crate::covered::devices(&layout.v, e).contains(&src));
    let its = !read && !is_held(layout, d) && d.get("esp_image").is_none();
    (nowhere && its).then(Vec::new)
}

/// Whether something sits on device D: not an md array that isn't running,
/// which udev may have begun with the one member that is here.  (That has no
/// size, so the dump doesn't have it.)
fn is_held(layout: &Layout, d: &Value) -> bool {
    let mut holders = d.arr_at(&["holders"]).iter().filter_map(Value::as_str);
    holders.any(|n| match layout.device(n) {
        Some(h) => h.str_at(&["md", "array_state"]) != Some("inactive"),
        None => crate::blockdev::kind_of(n) != crate::blockdev::Kind::Md,
    })
}

/// Whether SRC is an ESP beside the system's own on its disk
/// (`on_the_trees_disk`), mounted or not: another system's, which the boot
/// stage puts nothing back into.
fn extra_esp(layout: &Layout, src: &str) -> bool {
    layout.device(src).is_some_and(is_esp)
        && on_the_trees_disk(layout, src)
        && !source_devices(layout).iter().any(|x| x == src)
        && own_esp(layout).is_some_and(|x| x != src)
}

/// The own ESP of a system whose backup is its own tree: the one that the
/// backup reads.  KDE Linux's dump reads the ESP that was mounted, which is
/// another system's where its own wasn't: there it is the one it was started
/// from (its boot loader's `LoaderDevicePartUUID`), else that one if it has
/// KDE Linux's UKIs.  None: that can't be told.
fn own_esp(layout: &Layout) -> Option<String> {
    if let Some(k) = super::kdelinux::of(&layout.v) {
        let from = ["boot", "efi", "loader_interface", "loader_device_partuuid"];
        let from = layout.str_at(&from).filter(|u| !u.is_empty());
        let mut parts = layout.disks.iter().flat_map(|d| &d.parts);
        let from = from.and_then(|u| {
            let is_it = |id: &String| id.eq_ignore_ascii_case(u);
            parts.find(|p| p.uuid.as_ref().is_some_and(is_it))
        });
        if let Some(p) = from {
            return Some(p.name.clone());
        }
        let mut images = k.arr_at(&["images"]).iter();
        images.find(|i| i.get_str("uki").is_some())?;
    }
    let mut own = source_devices(layout).into_iter();
    own.find(|x| layout.device(x).is_some_and(is_esp))
}

/// What a restore does to SRC, whose files no backup has: within a sentence,
/// and as `--accept-empty` has it.
pub(crate) fn becomes(layout: &Layout, src: &str) -> (&'static str, &'static str) {
    let ty = layout.content(src).and_then(|c| s(c, "type"));
    if ty.is_some_and(|t| FILLED.contains(&t.as_str())) {
        let then = if extra_esp(layout, src) {
            "erase it and make it anew, EMPTY, so that a system that starts from it wouldn't any more"
        } else {
            "erase it and make it anew, EMPTY"
        };
        (then, "with it made anew empty")
    } else if in_luks(layout, src) {
        (
            "erase it and leave its LUKS container EMPTY",
            "with its LUKS container left empty",
        )
    } else if layout.disk(src).is_some_and(|d| !d.used) {
        // (No target is asked for it: that is another disk's.)
        ("erase it, for another disk of the backup", "without it")
    } else if is_leaf(layout, src) {
        (
            "erase it and leave its partition EMPTY",
            "with its partition left empty",
        )
    } else {
        (
            "erase it, or some of it, and put nothing of it back",
            "without it",
        )
    }
}

/// Whether SRC holds an NTFS or exFAT that nothing had mounted when the dump was made,
/// and that is in no backup: not as a source, nor byte for byte (a raw volume or
/// partition).  Not where something sits on it, or it has partitions (its table is what
/// counts), nor on `SteamOS`, which says it itself.
pub(crate) fn idle_left_empty(layout: &Layout, src: &str) -> bool {
    // DECISION(only-copy-ntfs-exfat): a restore in place over an NTFS or exFAT that nothing had
    // mounted, on any system, is refused until --accept-empty, as over any filesystem. Alternative:
    // only a note, as before. User, 2026-12-28.
    let there = |d: &Value| {
        let ty = d.str_at(&["content", "type"]);
        let set = |k: &str| d.get(k).is_some_and(|x| !x.is_null());
        let nowhere = d.get("mounted_at").and_then(Value::as_array);
        ty.is_some_and(|t| LEFT_EMPTY.contains(&t))
            && nowhere.is_some_and(Vec::is_empty)
            && ["holders", "partitions"]
                .iter()
                .all(|k| d.arr_at(&[k]).is_empty())
            && !["raw_volume", "raw_partition", "esp_image"]
                .iter()
                .any(|k| set(k))
    };
    let recorded = |k: &str| layout.v.at(&["storage", k]).and_then(Value::as_array);
    // (`FreeBSD`'s and OpenBSD's mounts by FUSE, as ntfs-3g makes, don't say of which
    // device; Linux's do.)
    let off_linux = Family::of_layout(&layout.v).is_some();
    let fuse = |m: &Value| matches!(m.get_str("source"), Some("/dev/fuse" | "fusefs"));
    let known = match recorded("mounts") {
        Some(m) if off_linux && m.iter().any(fuse) => false,
        Some(m) if !m.is_empty() => true,
        _ => recorded("backup_sources").is_some(),
    };
    known
        && layout.device(src).is_some_and(there)
        && !mounted_by_letter(layout, src)
        && !source_devices(layout).iter().any(|x| x == src)
        && super::steamos::of(&layout.v).is_none()
}

/// Whether partition SRC was mounted, or is in the backup, by the letter that its disk's
/// disklabel has for it: OpenBSD and `NetBSD` mount an MBR's partition by that alone, and
/// their dumps list it in both.
fn mounted_by_letter(layout: &Layout, src: &str) -> bool {
    let disks = layout.arr(&["storage", "disks"]).iter();
    let mut parts = disks.flat_map(|d| d.arr_at(&["partitions"]).iter().map(move |p| (d, p)));
    let found = parts.find(|(_, p)| p.get_str("name") == Some(src));
    let Some((d, start)) = found.and_then(|(d, p)| Some((d, p.get_u64("start_lba")?))) else {
        return false;
    };
    let sources = source_devices(layout);
    let its = |l: &Value| {
        let read = || sources.iter().any(|x| l.get_str("name") == Some(x));
        l.get_u64("start_lba") == Some(start) && (!l.arr_at(&["mounted_at"]).is_empty() || read())
    };
    d.arr_at(&["label_partitions"]).iter().any(its)
}

/// What a restore does to SRC, which load makes nothing on, as the dump says
/// it.
pub(crate) fn left(layout: &Layout, src: &str) -> &'static str {
    if in_luks(layout, src) {
        "a restore leaves its LUKS container empty"
    } else if is_leaf(layout, src) {
        "a restore leaves its partition empty"
    } else {
        "a restore puts nothing of it back"
    }
}

/// What the dump says of a partition SRC that nothing had mounted, if it is
/// one of the user's own on the disk of a system that has its own tree backed
/// up (`extra_at`): what a restore makes of it, and what to do.  Mounting it
/// doesn't help there.
pub(crate) fn extra_unmounted(layout: &Layout, src: &str) -> Option<(&'static str, String)> {
    let (os, tree) = has_extra(&layout.v)?;
    extra_at(layout, src).filter(Vec::is_empty)?;
    let ty = layout.content(src).and_then(|c| s(c, "type"))?;
    let (left, filled) = (
        LEFT_EMPTY.contains(&ty.as_str()),
        FILLED.contains(&ty.as_str()),
    );
    let anew = if left {
        self::left(layout, src)
    } else {
        "a restore makes it anew, empty"
    };
    let if_used = if extra_esp(layout, src) {
        "if another system starts from it"
    } else {
        "if it holds data"
    };
    (left || filled).then(|| {
        (
            anew,
            format!(
                "{if_used}, back it up another way (the backup of {os} is its own tree, {tree})"
            ),
        )
    })
}

/// The LV that SRC is, as VG/LV; None: it isn't one.
pub(crate) fn lv_name(layout: &Layout, src: &str) -> Option<String> {
    let d = layout.device(src)?;
    let dm = |k: &str| d.at(&["dm", k]).and_then(Value::as_str);
    (dm("target")? == "lvm").then(|| match (dm("vg"), dm("lv")) {
        (Some(vg), Some(lv)) => format!("{vg}/{lv}"),
        _ => src.to_string(),
    })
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

/// The filesystems whose partition format leaves empty: `BackOtter` makes
/// neither.
pub(crate) const LEFT_EMPTY: [&str; 2] = ["ntfs", "exfat"];

/// What `as_dumped` says of what a target holds: in `only_copy`'s words, and
/// whether it is what the dump found, or that can't be told (`undated`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Is {
    pub(super) says: &'static str,
    pub(super) sure: bool,
}

const fn sure(says: &'static str) -> Is {
    Is { says, sure: true }
}

const fn unsure(says: &'static str) -> Is {
    Is { says, sure: false }
}

/// It is the one that the dump found.
const FOUND: Is = sure(", as the dump found it");
/// It may be that one, or one that an earlier restore made in its place.
const UNSURE: Is =
    unsure(" (or one that a restore has made there since: it doesn't show which)");
/// Of the LUKS container that it is in, whose header says which luksFormat
/// made it (`format_id`); and where that isn't known, or load puts the source's
/// header back: load makes it with the source's UUID too.
const SAME_LUKS: Is = sure(", in the LUKS container that the dump found");
const IN_LUKS: Is =
    unsure(", in LUKS (or one that a restore has made there since: it doesn't show which)");
/// Of the LVM physical volume that it is on, whose UUID load gives it too.
const ON_LVM: Is =
    unsure(", on LVM (or one that a restore has made there since: it doesn't show which)");
/// Of the md array that it is on: a member says when that was made, but for one
/// in a dump that was made without root.
const ON_MD: Is = sure(", on the md array that the dump found");
const ON_SOME_MD: Is =
    unsure(", on md (or one that a restore has made there since: it doesn't show which)");
/// Of the GELI provider that it is in, whose metadata has no ID.
const IN_GELI: Is =
    unsure(", in GELI (or one that a restore has made there since: it doesn't show which)");
/// It is a FAT beside an own tree, where a restore puts nothing.
const WITH_FILES: Is = sure(", with files on it");
/// It is a partition's content that no probe knows.
const THERE: Is = sure("");
/// The same on what may be another disk.
const MAYBE_THERE: Is = unsure("");

/// The generation below which a btrfs is young: it goes up with each commit,
/// one in 30 seconds while something is written, so that a new one is there
/// after some days in use.
const YOUNG: u64 = 10_000;

/// What `only_copy` says of the filesystem C of the dump, of type TY and
/// missing from the backup as LACK says, where DEV holds one of its type and
/// UUID right now, HERE (a probe of it).  None: it isn't C.  An earlier
/// restore made it anew, under the same UUID (format gives the source's, and
/// an ext's hash seed), and what no backup had isn't on it.  Told by what a
/// new filesystem has anew:
///   - ext: the time it was made (`mkfs_time`; 0 in one that mke2fs didn't
///     make);
///   - XFS: the same; one of the older format has none, and an older dump
///     doesn't say it: then one with nothing on it is new, if the dump's had
///     more.  With another time than the dump's, only one with nothing on it
///     is new: `xfs_repair` can make the root inode anew, whose time it is;
///   - btrfs: its `generation`, which only ever rises, and is low in a new
///     one; a new one soon reaches that of a young one (`YOUNG`);
///   - bcachefs: its internal UUID, which format can't choose;
///   - NTFS and exFAT: load makes none;
///   - what a filesystem beside an own tree, or one `unmarked`, is in or on: a member of an md
///     array by the time that was made, a LUKS container by its `format_id`
///     unless KEPT (the dump kept its header, which load puts back), an LVM
///     physical volume by nothing;
///   - a device of a ZFS pool: its own GUID, which `zpool create` chooses;
///   - FAT: nothing, but one that load made and put no files on has none.
///
/// Not by the space used, which grows with the size, and falls once a file is
/// deleted (the user's decision, 2026-12-22: `undated`).  Where that can't
/// tell, it is taken for C, and the text says so.
/// One that was mounted nowhere is asked about beyond this
/// (`may_hold_more`).
fn as_dumped(
    ty: &str,
    lack: Lack,
    kept: bool,
    c: &Value,
    here: &Value,
    dev: &dyn ByteSource,
) -> Option<Is> {
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64);
    let both = |k: &str| (n(c, k), n(here, k));
    let used = |v: &Value| super::target::used_bytes(ty, v);
    let less = matches!((used(c), used(here)), (Some(was), Some(is)) if is < was);
    match ty {
        "ext2" | "ext3" | "ext4" => match both("mkfs_time") {
            (Some(was), Some(is)) => (was == is).then_some(FOUND),
            _ if less && as_made(ty, here) => None,
            _ => Some(UNSURE),
        },
        "xfs" => match both("mkfs_time") {
            (Some(was), Some(is)) if was == is => Some(FOUND),
            (Some(_), Some(_)) if as_made(ty, here) => None,
            _ if less && as_made(ty, here) => None,
            _ => Some(UNSURE),
        },
        "btrfs" => match both("generation") {
            (Some(was), Some(is)) if is < was => None,
            (Some(YOUNG..), Some(_)) => Some(FOUND),
            _ => Some(UNSURE),
        },
        "bcachefs" => match (s(c, "internal_uuid"), s(here, "internal_uuid")) {
            (Some(was), Some(is)) => (was == is).then_some(FOUND),
            _ => Some(UNSURE),
        },
        "ntfs" | "exfat" => Some(FOUND),
        "vfat" | "msdos" => match crate::fatfs::Volume::open(dev).and_then(|v| v.read_dir(None)) {
            Ok(files) if files.is_empty() => None,
            Ok(_) if lack == Lack::OwnTree => Some(WITH_FILES),
            _ => Some(UNSURE),
        },
        "crypto_LUKS" => match (s(c, "format_id"), s(here, "format_id")) {
            (Some(was), Some(is)) if was != is => None,
            (Some(_), Some(_)) if !kept => Some(SAME_LUKS),
            _ => Some(IN_LUKS),
        },
        "LVM2_member" => Some(ON_LVM),
        "zfs_member" => match (s(c, "vdev_guid"), s(here, "vdev_guid")) {
            (Some(was), Some(is)) if was == is => Some(FOUND),
            _ => Some(UNSURE),
        },
        "linux_raid_member" => match both("creation_time") {
            (Some(was), Some(is)) => (was == is).then_some(ON_MD),
            _ => Some(ON_SOME_MD),
        },
        _ => Some(UNSURE),
    }
}

/// Whether a filesystem of type TY that has the UUID of C, which was mounted
/// nowhere when the dump was made, is asked about before it is erased though it
/// is a newer one (`as_dumped`): HERE, a probe of it, doesn't say that it holds
/// nothing, and what came onto it since an earlier restore is in no backup
/// either.  Not an ext that was made at another time.
fn may_hold_more(ty: &str, c: &Value, here: &Value) -> bool {
    let made = |v: &Value| v.get("mkfs_time").and_then(Value::as_u64).filter(|&t| t != 0);
    if ty.starts_with("ext") && made(c).is_some() && made(here).is_some() {
        return false;
    }
    let used = |v: &Value| super::target::used_bytes(ty, v);
    match (used(c), used(here)) {
        (Some(was), Some(is)) if is < was => !as_made(ty, here),
        _ => true,
    }
}

/// Whether HERE, a filesystem of type TY, is known to hold no more than
/// mkfs puts there, as an earlier restore's does.  By the inodes in use: an
/// ext's first ten, lost+found and the orphan file, XFS's root and its
/// realtime part's two.  Not by the space used, which grows with the size (a
/// fresh XFS's log takes 64 MiB of 20 GiB, 2 GiB of 4 TiB).  An ext only
/// with a creation time (mke2fs, so load, always gives one) and no log to
/// replay (the counts may be old; an XFS's superblock doesn't say so).
/// (Image files of 100 MiB to 10 TiB, 2026-12-22: mkfs.xfs 6.13.0, mke2fs
/// 1.47.2.)  Never a btrfs: its superblock, all the probe reads, counts no
/// inodes, and neither its nodes in use nor its generation tell small files,
/// which are inside those nodes, from the subvolumes format makes in it
/// (`btrfs_inside`).
fn as_made(ty: &str, here: &Value) -> bool {
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64);
    let features = here.get("features").and_then(Value::as_array);
    let has = |k: &str| features.is_some_and(|f| f.iter().any(|x| x.as_str() == Some(k)));
    let most = if ty == "xfs" {
        3
    } else if !ty.starts_with("ext")
        || n(here, "mkfs_time").unwrap_or(0) == 0
        || has("needs_recovery")
    {
        return false;
    } else {
        11 + u64::from(has("orphan_file"))
    };
    let used = n(here, "inodes").zip(n(here, "free_inodes"));
    let used = used.and_then(|(all, free)| all.checked_sub(free));
    used.is_some_and(|u| (1..=most).contains(&u))
}

/// Where target T holds what IS knows by its probe: each device (the disk
/// itself or one of its partitions) with IS's answer.  Beside them, why it
/// can't be said that T hasn't what was on SRC, source disk D or a
/// partition of it: a device where it would be can't be read, and nothing
/// was recognised there.  That is the partition that begins where SRC did.
/// T has none there: any, or the disk itself (whatever is recognised on it),
/// whose table may name one this system doesn't show: a GPT read from its
/// backup, which Linux doesn't use, a logical partition whose link can't be
/// read.  A table that does name it says so with no read error too.  Not
/// where T is known to be another disk than D (the user's decision,
/// 2026-12-22).  Off Linux (FAM), where a partition of the scan has no such
/// node in /dev as a rule, by the scan's own reading.
fn look_for<T>(
    fam: Option<Family>,
    sys: &Sys,
    (d, src): (&Disk, &str),
    t: &TargetDisk,
    is: impl Fn(&Content, &dyn ByteSource) -> Option<T>,
) -> (Vec<(String, T)>, Option<String>) {
    let begins = d.parts.iter().find(|p| p.name == src);
    let begins = begins.map(|p| p.start_lba.saturating_mul(d.sector_size / 512));
    let there = |b: &BlockDev| begins.is_some() && b.start_sectors == begins;
    let own = same_start((d, src), t);
    let (mut held, mut unread) = (Vec::new(), None);
    for b in std::iter::once(&t.b).chain(&t.parts) {
        let (found, why) = super::target::read_dev(sys, b, |f| {
            let found = crate::probe::probe_all(f);
            let its: Vec<T> = found.iter().filter_map(|x| is(x, f)).collect();
            (found, its)
        });
        let (found, its) = found.unwrap_or_default();
        held.extend(its.into_iter().map(|x| (b.name.clone(), x)));
        if b.name == t.b.name {
            // (The scan's: it read the table too.)
            let of_disk = |w: &&String| w.starts_with(&format!("{} ", b.name));
            let table = t.unread.as_ref().filter(of_disk).cloned();
            // (Beside a table only what was on the disk itself is looked
            // for there: over an older one, `wholedisk`.)
            let itself = t.table.is_none() || src == d.name;
            let why = table.or(why.filter(|_| itself));
            let asked = own.is_none() && (begins.is_some() || found.is_empty());
            unread = why.filter(|_| asked);
        } else if found.is_empty() && begins.is_some() && (own.is_none() || there(b)) {
            unread = unread.or(why);
        }
    }
    let unit = t.b.logical_block_size.max(512) / 512;
    let listed = |x: &Table| {
        let mut starts = x.extents().into_iter().map(|e| e.1.saturating_mul(unit));
        starts.any(|s| Some(s) == begins)
    };
    if own.is_none() && t.table.as_ref().is_some_and(listed) {
        let why = "table lists a partition there that this system doesn't show";
        unread = unread.or(Some(format!("{}'s {why}", t.b.name)));
    }
    if fam.is_some() {
        let own = own.or(Some(&t.b).filter(|_| src == d.name));
        let seen = own.map(|p| format!("{}: ", p.name));
        let seen = seen.is_some_and(|n| t.signatures.iter().any(|x| x.starts_with(&n)));
        unread = t.unread.clone().filter(|_| !seen);
    }
    (held, unread.filter(|_| !super::target::other_disk(d, &t.b)))
}

/// The partition of target T that begins where SRC did, a partition of source disk D.
fn same_start<'t>((d, src): (&Disk, &str), t: &'t TargetDisk) -> Option<&'t BlockDev> {
    let p = d.parts.iter().find(|p| p.name == src)?;
    let at = p.start_lba.saturating_mul(d.sector_size / 512);
    t.parts.iter().find(|b| b.start_sectors == Some(at))
}

/// Whether DEV is source disk D or a partition of it.
fn is_on(d: &Disk, dev: &str) -> bool {
    d.name == dev || d.parts.iter().any(|p| p.name == dev)
}

/// Whether source disk O held C (a device's content, as the dump has it) itself: a clone (by
/// its UUID, all there is to tell them apart by), another device of C's
/// btrfs or md array.
fn had(layout: &Layout, o: &Disk, c: &Value) -> bool {
    let id = |x: &Value| (s(x, "type"), s(x, "uuid"));
    let mut names = std::iter::once(&o.name).chain(o.parts.iter().map(|p| &p.name));
    names.any(|n| super::reformat::dumped_content(layout, n).is_some_and(|x| id(x) == id(c)))
}

/// Whether AT, a device of target T, may be the one of source disk O itself that `had`
/// C: T isn't known to be another disk, and AT is where O's was, and of its size.
fn had_there(layout: &Layout, o: &Disk, c: &Value, t: &TargetDisk, at: &str) -> bool {
    let id = |x: &Value| (s(x, "type"), s(x, "uuid"));
    let has = |n: &str| super::reformat::dumped_content(layout, n).is_some_and(|x| id(x) == id(c));
    let whole = at == t.b.name && t.b.size_bytes == o.size_bytes && has(&o.name);
    let mut parts = o.parts.iter().filter(|p| has(&p.name));
    let part = parts.any(|p| {
        let size = p.sectors.saturating_mul(o.sector_size);
        let there = same_start((o, &p.name), t);
        there.is_some_and(|b| b.name == at && b.size_bytes == size)
    });
    (whole || part) && !super::target::other_disk(o, &t.b)
}

/// The targets of MAPPING this run wipes, each with its source disk: not
/// those this session's partition stage wrote.
pub(super) fn wiped<'a>(
    layout: &'a Layout,
    sys: &Sys,
    system: &'a System,
    mapping: &Mapping,
) -> Vec<(&'a Disk, &'a TargetDisk)> {
    let pairs = mapping.pairs.iter();
    pairs
        .filter_map(|(d, t)| Some((layout.disk(d)?, system.disk(t)?)))
        .filter(|(d, t)| !super::target::load_wrote(layout, d, t, sys))
        .collect()
}

/// `look_for` on every target of WIPED, D's own first, each find with its
/// target: kernel names move, so the disk SRC was on may be another source
/// disk's target here, and is wiped all the same.  Not on the target of a
/// source disk that had the same itself (TWIN): that is in the backup, or
/// looked for there on its own account.  What can't be read (with its
/// target) counts on D's own alone: elsewhere it says nothing of SRC.
fn look_everywhere<'a, T>(
    fam: Option<Family>,
    sys: &Sys,
    (d, src): (&Disk, &str),
    wiped: &[(&'a Disk, &'a TargetDisk)],
    twin: impl Fn(&Disk) -> bool,
    is: impl Fn(&Content, &dyn ByteSource) -> Option<T>,
) -> (
    Vec<(&'a TargetDisk, String, T)>,
    Option<(&'a TargetDisk, String)>,
) {
    let (mut held, mut unread) = (Vec::new(), None);
    if let Some((_, t)) = wiped.iter().find(|(o, _)| o.name == d.name) {
        let (found, why) = look_for(fam, sys, (d, src), t, &is);
        unread = why.filter(|_| found.is_empty()).map(|w| (*t, w));
        held.extend(found.into_iter().map(|(n, x)| (*t, n, x)));
    }
    for (o, t) in wiped {
        if o.name != d.name && !twin(o) {
            let (found, _) = look_for(fam, sys, (o, ""), t, &is);
            held.extend(found.into_iter().map(|(n, x)| (*t, n, x)));
        }
    }
    (held, unread)
}

/// Whether HERE (a probe of a target's device now) is container C (the
/// content of a disk or partition in the dump: an md member's superblock, a
/// LUKS header) as the dump found it: the same type and UUID, and made at
/// the same time where both say when (an md member's `creation_time`, a
/// LUKS header's `format_id`).
pub(super) fn same_container(c: &Value, here: &Value) -> bool {
    which_container(c, here).is_some()
}

/// The same, and whether that is sure: load makes a container again under the
/// source's UUID, so an earlier restore's carries it too, and only the time
/// tells them apart.
fn which_container(c: &Value, here: &Value) -> Option<Is> {
    let (Some(ty), Some(uuid)) = (s(c, "type"), s(c, "uuid")) else {
        return None;
    };
    if s(here, "type").as_deref() != Some(ty.as_str())
        || !s(here, "uuid").is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
    {
        return None;
    }
    let when = match ty.as_str() {
        "linux_raid_member" => "creation_time",
        "crypto_LUKS" => "format_id",
        _ => return Some(UNSURE),
    };
    let at = |v: &Value| v.get(when).filter(|x| !x.is_null()).cloned();
    match (at(c), at(here)) {
        (Some(a), Some(b)) => (a == b).then_some(FOUND),
        _ => Some(UNSURE),
    }
}

/// Whether the dump has the array running that SRC, a member of one, is of (by
/// the array's UUID): SRC was removed from it or kicked out at assembly (a
/// degraded array), and holds a stale copy of what the running array has, so
/// it isn't the only copy.
pub(super) fn array_runs(layout: &Layout, src: &str) -> bool {
    let uuid = layout.content(src).and_then(|c| s(c, "uuid"));
    let Some(u) = uuid.map(|u| crate::source::parse::norm_uuid(&u)) else {
        return false;
    };
    let arrays = layout.arr(&["storage", "md_arrays"]).iter();
    arrays
        .filter_map(|a| a.at(&["md", "uuid"]).and_then(Value::as_str))
        .any(|a| crate::source::parse::norm_uuid(a) == u)
}

/// The disks and partitions whose content right now tells whether DEV's
/// container (an md array, a LUKS container's crypt device, or DEV itself
/// when it is a disk or partition) is the one the dump found, each by
/// `which_container`: an md array's members (an earlier restore's
/// `mdadm --create` gives them another creation time); a LUKS container's
/// device (luksFormat gives it another `format_id`), or the array it is
/// on.  None for a LUKS header the dump kept (luksHeaderRestore puts the
/// same header back, so an earlier restore's is not told apart from the
/// source's), nor through LVM or another device-mapper target
/// (vgcfgrestore puts the same metadata back): `unmarked`.
fn marked_under(layout: &Layout, dev: &str, depth: usize) -> Vec<String> {
    let mut out = Vec::new();
    if is_leaf(layout, dev) {
        out.push(dev.to_string());
        return out;
    }
    if depth > 8 {
        return out;
    }
    let d = layout.device(dev);
    let slaves = layout.slaves(dev);
    if d.and_then(|d| d.at(&["md", "members"])).is_some() {
        for x in &slaves {
            for l in marked_under(layout, x, depth + 1) {
                if !out.contains(&l) {
                    out.push(l);
                }
            }
        }
        return out;
    }
    let crypt = d.and_then(|d| d.at(&["dm", "target"])).and_then(Value::as_str) == Some("crypt");
    if let ([x], true) = (slaves.as_slice(), crypt) {
        let luks = layout.content(x).and_then(|c| s(c, "type")).as_deref() == Some("crypto_LUKS");
        if !luks || (is_leaf(layout, x) && crate::luksheader::kept(&layout.v, x).is_some()) {
            return out;
        }
        return marked_under(layout, x, depth + 1);
    }
    out
}

/// Whether what tells an earlier restore's from the source's isn't there of the
/// filesystem on SRC (`marked_under`): on an LV, or in a LUKS container or on an
/// md array on an LV (in more layers, where nothing between tells it), or on a disk
/// or partition whose header the dump kept.  Then `only_copy`
/// goes by what is under it (`held_of`), and may ask again after a restore (the
/// user, 2026-12-25 and 28).
fn unmarked(layout: &Layout, src: &str) -> bool {
    unmarked_within(layout, src, 1)
        || marked_under(layout, src, 0).is_empty() && unmarked_within(layout, src, 8)
}

/// The same, with an LV up to DEPTH layers under SRC.
fn unmarked_within(layout: &Layout, src: &str, depth: usize) -> bool {
    let kept = |x: &String| is_leaf(layout, x) && crate::luksheader::kept(&layout.v, x).is_some();
    (on_lv(layout, src, depth) || layout.slaves(src).iter().any(kept)) && !has_own_rule(layout, src)
}

/// Whether SRC is an LV, or on one up to DEPTH layers down.
fn on_lv(layout: &Layout, src: &str, depth: usize) -> bool {
    let mut under = layout.slaves(src).into_iter();
    lv_name(layout, src).is_some() || depth > 0 && under.any(|x| on_lv(layout, &x, depth - 1))
}

/// Whether what is on SRC is refused, or not, by a rule of its system's own
/// rather than by any system's: on `SteamOS` (load/steamos.rs); on the disk of
/// an own tree (`beside_the_tree`); and on another disk of such a system that
/// has to be left out (`outside`).
fn has_own_rule(layout: &Layout, src: &str) -> bool {
    if own_tree(&layout.v).is_none() {
        return covered::tree_of(&layout.v).is_some();
    }
    // DECISION(idle-lv-beside-own-tree): where the backup is the system's own tree, a data disk of
    // which it has a raw volume's image is restored in place over what nothing had mounted or open
    // on another LV there: refuse, until --accept-empty or --leave-out-disk. Alternative: only a
    // note. User, 2026-12-28.
    let left_out = || {
        let (out, on) = (outside(layout), under(layout, src));
        on.iter().any(|x| layout.on_disks(x, &out, 0))
    };
    beside_the_tree(layout, src) || left_out()
}

/// P, an `only_copy` of what is on SRCS, with the other way on a system whose
/// backup is its own tree: to leave the disks out that they are on, with those
/// that go with them.  Its text says so, and `disks`, `os` and `images` are as
/// `disk_not_in_backup`'s, for bko-rescue and the stick to offer it by.  As it
/// is where load can't, or refuses those disks for more than that (`outside`),
/// or where the target (of WIPED) of another disk holds it, or another member of
/// what it is on: that one is wiped, and refused, all the same.
fn or_leave_out(
    (layout, sys): (&Layout, &Sys),
    srcs: &[&str],
    wiped: &[(&Disk, &TargetDisk)],
    p: Problem,
) -> Problem {
    let Some((os, _)) = own_tree(&layout.v) else {
        return p;
    };
    let on: Vec<String> = srcs.iter().flat_map(|x| under(layout, x)).collect();
    let its = layout.disks.iter().filter(|d| on.iter().any(|x| is_on(d, x)));
    let its: Vec<String> = its.map(|d| d.name.clone()).collect();
    let (disks, out) = (layout.tied(&its), outside(layout));
    // (Of several LVs, each one's.)
    let lvs = p.field("lvs").and_then(Value::as_array);
    let mut lvs = lvs.into_iter().flatten().map(|l| l.get_str("target"));
    let theirs = |t: &str| {
        let mut on = wiped.iter().filter(|(d, _)| disks.contains(&d.name));
        on.any(|(_, on)| on.b.name == t)
    };
    let on_theirs = p.str_field("target").is_some_and(theirs) && lvs.all(|t| t.is_some_and(theirs));
    let others = wiped.iter().filter(|(d, _)| !disks.contains(&d.name));
    let others: Vec<_> = others.copied().collect();
    if disks.is_empty()
        || !on_theirs
        || held_now(None, layout, sys, &others, &on).is_some()
        || disks.iter().any(|d| out.contains(d))
        || !layout.leave_out_disks(&disks).problems.is_empty()
    {
        return p;
    }
    let that = match disks.len() {
        1 => "that disk",
        _ => "those disks",
    };
    let images = raw_images_on(layout, &disks);
    let images = images.map_or_else(String::new, |(i, _)| format!(", so not the {i} either"));
    let text = format!(
        "{}; or give --leave-out-disk {} to leave {that} out (no target, nothing erased or written there{images})",
        p.text,
        disks.join(" --leave-out-disk ")
    );
    let images = images_on(layout, &disks);
    Problem { text, ..p }
        .with("disks", disks)
        .with("os", os)
        .with("images", images)
}

/// Whether `only_copy_problems` can refuse a filesystem on DEV.
pub(crate) fn refusable(layout: &Layout, dev: &str) -> bool {
    unmarked(layout, dev) || !marked_under(layout, dev, 0).is_empty()
}

/// Where `held_now` found a container: the target's device that holds it
/// (its node in /dev, or the name only the scan has, `scanned`), and whether that
/// is the one the dump found; or why its place there can't be read.
enum Place {
    At(String, Is),
    Unread(String),
}

/// `Place::At`'s AT, a problem's `container_at`: the device's name.
fn at_name(at: &str) -> &str {
    at.strip_prefix("/dev/").unwrap_or(at)
}

/// Where one of LEAVES (source disks or partitions) holds its container
/// right now as the dump found it (`which_container`), on a target
/// this run wipes (WIPED, `wiped`: the leaf's own disk's, or another source
/// disk's, `look_everywhere`): the leaf, the target disk, `Place::At` the
/// device, the container's type and UUID.  Where none does, the first leaf
/// whose place on its own disk's target can't be read, with nothing of the
/// container's type and UUID recognised there (`look_for`): `Place::Unread`,
/// why.  FAM: the system load runs on (None: Linux); off Linux also by what
/// the scan read (`scanned`), which doesn't say when a container was made.
fn held_now<'a>(
    fam: Option<Family>,
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&'a Disk, &'a TargetDisk)],
    leaves: &[String],
) -> Option<(String, &'a TargetDisk, Place, String, String)> {
    let mut unread = None;
    let found = leaves.iter().find_map(|leaf| {
        let c = layout.content(leaf)?;
        let (ty, uuid) = (s(c, "type")?, s(c, "uuid")?);
        let d = layout.disks.iter().find(|d| is_on(d, leaf))?;
        let twin = |o: &Disk| had(layout, o, c);
        let (held, why) = look_everywhere(fam, sys, (d, leaf), wiped, twin, |x, _| {
            let same = x
                .uuid
                .as_deref()
                .is_some_and(|u| u.eq_ignore_ascii_case(&uuid));
            (x.kind == ty && same).then(|| which_container(c, &x.to_json()))
        });
        let at = held
            .iter()
            .filter_map(|(t, n, is)| Some((*t, format!("/dev/{n}"), (*is)?)));
        let at = at.min_by_key(|(.., is)| !is.sure);
        let at = at.or_else(|| {
            let (t, at) = fam
                .filter(|_| held.is_empty())
                .and_then(|_| scanned_on(d, wiped, twin, &ty, &uuid))?;
            Some((t, at, UNSURE))
        });
        let Some((t, at, is)) = at else {
            if let Some((t, why)) = why {
                unread.get_or_insert((leaf.clone(), t, Place::Unread(why), ty, uuid));
            }
            return None;
        };
        Some((leaf.clone(), t, Place::At(at, is), ty, uuid))
    });
    found.or(unread)
}

/// Where a target of WIPED has, by the scan (`scanned`), what has the type TY and UUID,
/// which was on source disk D: as `look_everywhere`, D's own target first, and none of a
/// disk that had the same itself (TWIN).
fn scanned_on<'a>(
    d: &Disk,
    wiped: &[(&'a Disk, &'a TargetDisk)],
    twin: impl Fn(&Disk) -> bool,
    ty: &str,
    uuid: &str,
) -> Option<(&'a TargetDisk, String)> {
    let own = wiped.iter().filter(|(o, _)| o.name == d.name);
    let others = wiped.iter().filter(|(o, _)| o.name != d.name && !twin(o));
    let mut all = own.chain(others);
    all.find_map(|(_, t)| Some((*t, scanned(t, ty, uuid)?)))
}

/// A container's type in words.
fn container_words(ty: &str) -> &'static str {
    match ty {
        "crypto_LUKS" => "LUKS container",
        "linux_raid_member" => "md array member",
        "LVM2_member" => "LVM physical volume",
        _ => "container",
    }
}

/// fstab's line for SRC, in words (" (fstab's line for /x, noauto)"), and
/// its mount point; empty where none names it.
fn fstab_line(layout: &Layout, src: &str) -> (String, String) {
    match layout
        .arr(&["storage", "fstab"])
        .iter()
        .find(|e| s(e, "resolves_to").as_deref() == Some(src))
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
    }
}

/// Whether the partition stage, restoring in place, zeroes the start of
/// the data of md array MD's members MEMBERS on every member that is a
/// disk or partition (it zeroes their first `ZERO_HEAD` bytes; metadata
/// 0.90 and 1.0 have no data offset): what sits at the array's start (a
/// LUKS header) goes with it.  Assemble makes the array again with the
/// source's data offset, and md writes no more than parity, so what begins
/// past that is still there afterwards.  A figure the dump lacks counts as
/// zeroed.
fn md_front_zeroed(layout: &Layout, members: &[String]) -> bool {
    use super::commands::ZERO_HEAD;
    let disks: Vec<&String> = members.iter().filter(|m| is_leaf(layout, m)).collect();
    !disks.is_empty()
        && disks.iter().all(|m| {
            layout
                .content(m)
                .and_then(|c| c.get("data_offset_bytes"))
                .and_then(Value::as_u64)
                .is_none_or(|o| o < ZERO_HEAD)
        })
}

/// Why no backup has the files of a filesystem, or not all of them:
/// `only_copy`'s `why`, by which bko-rescue and bko-stick-restore choose what
/// they say before it is erased.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lack {
    /// It was mounted nowhere: the backup has none of them.
    Unmounted,
    /// Another mount hid it: the backup has none of them.
    Hidden,
    /// Another mount hid it, or subvolumes of it, but the backup has others of
    /// its files.
    HiddenPart,
    /// Only directories of it were mounted: the backup has those.
    Part,
    /// It isn't of the system's own tree, which is all that a backup of that
    /// system ever has.
    OwnTree,
    /// Something was mounted by FUSE on `FreeBSD`, and it isn't known from which
    /// device: it may be this, and the backup has its files then.
    Fuse,
}

impl Lack {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unmounted => "unmounted",
            Self::Hidden => "hidden",
            Self::HiddenPart => "hidden_part",
            Self::Part => "part",
            Self::OwnTree => "own_tree",
            Self::Fuse => "fuse",
        }
    }
}

/// A filesystem format makes anew though no backup has its files, or not all
/// of them: what `only_copy_problems` says where a target holds it.
#[derive(Debug, Clone)]
pub struct Unbacked {
    /// Its device, a source name.
    pub dev: String,
    /// Fstab's mount point for it; empty: it has none.
    pub mount: String,
    pub lack: Lack,
    /// Within a sentence: why they are in no backup.
    pub why: String,
    /// What this is, then, of what is on it: "its only copy", say.
    pub copy: &'static str,
    /// Within a sentence: what the restore would do to it.
    pub then: String,
    /// Within a sentence: what to do for the next backup to have them; None:
    /// there is no simple way.
    pub way: Option<String>,
    /// How `--accept-empty` DEV has it restored.
    pub accepted: &'static str,
}

impl Unbacked {
    /// Why they are in no backup, and what the restore would do to them:
    /// within a sentence.  SURE: it is known to be what the dump found.
    fn reason(&self, sure: bool) -> String {
        let is = if sure { "is" } else { "may be" };
        let (why, copy, then) = (&self.why, self.copy, &self.then);
        format!("{why}: this {is} {copy}, and the restore would {then}")
    }

    /// What to do about DEV, its name for `--accept-empty`, before a restore
    /// onto ON.  SURE: as `reason`'s.
    fn todo(&self, dev: &str, on: &str, sure: bool) -> String {
        let accepted = self.accepted;
        let (then, off) = match self.lack {
            Lack::Unmounted if sure => (" and", "copy off what it holds"),
            Lack::Unmounted => (" to see what it holds, and", "copy that off"),
            _ => (", then dump and", "copy off what it holds"),
        };
        match &self.way {
            Some(way) => format!(
                "{way}{then} back up again (or {off}) before restoring onto {on}, or give --accept-empty {dev} to restore {accepted}"
            ),
            // (A new backup hasn't it either, so that it is refused again.)
            None => format!(
                "back it up another way (or copy off what it holds), then give --accept-empty {dev} to restore onto {on} {accepted}"
            ),
        }
    }

    /// `only_copy`, TEXT, of what target T holds: DEV, its name, of type TY.
    fn problem(&self, text: String, dev: &str, t: &TargetDisk, ty: &str) -> Problem {
        Problem::new(ProblemCode::OnlyCopy, text)
            .with("dev", dev)
            .with("target", t.b.name.as_str())
            .with("type", ty)
            .with("mount", self.mount.as_str())
            .with("why", self.lack.as_str())
            .with("way", self.way.clone())
    }

    /// A of LAYOUT, which load leaves empty (load/apart.rs).
    pub(crate) fn apart(layout: &Layout, a: &Apart) -> Self {
        if a.at.is_empty() {
            // (Mounted, what no probe knows has no files in a restore as it
            // was, and an open BitLocker refuses the layout.)
            Self {
                way: None,
                ..Self::nowhere(layout, &a.dev, a.holds.unread())
            }
        } else {
            Self::extra(layout, &a.dev, &a.at)
        }
    }

    /// SRC of LAYOUT, mounted nowhere when the dump was made.
    fn unmounted(layout: &Layout, src: &str) -> Self {
        // DECISION(unmounted-fs-only-copy): a restore in place over a file system that was mounted
        // nowhere at the backup is refused until --accept-empty; onto other disks there is only a
        // note. Alternative: always only a note. Default, not asked.
        Self::nowhere(layout, src, "it was mounted nowhere when the dump was made")
    }

    /// SRC of LAYOUT, which nothing had read when the dump was made, as UNREAD
    /// says.
    fn nowhere(layout: &Layout, src: &str, unread: &str) -> Self {
        let (then, accepted) = becomes(layout, src);
        let (line, mount) = fstab_line(layout, src);
        // (Mounted, one beside an own tree is in no backup either: `extra`.  And load
        // doesn't make an NTFS again.)
        let tree = own_tree(&layout.v);
        let ty = layout.content(src).and_then(|c| s(c, "type"));
        let made = ty.is_none_or(|t| !LEFT_EMPTY.contains(&t.as_str()));
        let and = tree.map_or_else(String::new, |(os, tree)| {
            format!(", and the backup of {os} is its own tree, {tree}")
        });
        Self {
            dev: src.to_string(),
            mount,
            lack: Lack::Unmounted,
            why: format!("{unread}{line}{and}, so no backup of files has what is on it"),
            copy: "its only copy",
            then: then.to_string(),
            way: (tree.is_none() && made).then(|| "mount it".to_string()),
            accepted,
        }
    }

    /// SRC of LAYOUT, which was mounted at each of AT outside the tree that is
    /// the backup (`extra_partition`).
    fn extra(layout: &Layout, src: &str, at: &[String]) -> Self {
        let (os, tree) = own_tree(&layout.v).unwrap_or_default();
        let mut fstab = layout.arr(&["storage", "fstab"]).iter();
        let line = fstab.find(|e| s(e, "resolves_to").as_deref() == Some(src));
        let (then, accepted) = becomes(layout, src);
        Self {
            dev: src.to_string(),
            mount: line.and_then(|e| s(e, "file")).unwrap_or_default(),
            lack: Lack::OwnTree,
            why: format!(
                "the backup of {os} is its own tree, {tree}, so no backup of files has what is on it, though it was mounted at {} when the dump was made",
                at.join(", ")
            ),
            copy: "its only copy",
            then: then.to_string(),
            way: None,
            accepted,
        }
    }

    /// SRC of LAYOUT, if it is an `extra_partition`, or `on_a_tied_disk`.
    pub(super) fn beside(layout: &Layout, src: &str) -> Option<Self> {
        if let Some(at) = on_a_tied_disk(layout, src) {
            return Some(Self::extra(layout, src, &at));
        }
        // DECISION(extra-partition-beside-system): KDE Linux, Tiny Hat, Ubuntu Core: a restore in
        // place that would erase a partition of the user's own is refused until --accept-empty.
        // Alternative: only warn, as on SteamOS. User, 2026-12-24.
        let at = extra_partition(layout, src)?;
        Some(if at.is_empty() {
            Self::unmounted(layout, src)
        } else {
            Self::extra(layout, src, &at)
        })
    }
}

/// The source disk that DEV is, or is a partition of: the one whose target
/// `only_copy_problems` looks at.
fn disk_of<'a>(layout: &'a Layout, dev: &str) -> Option<&'a Disk> {
    let mut disks = layout.disks.iter();
    disks.find(|d| d.name == dev || d.parts.iter().any(|p| p.name == dev))
}

/// The target of WIPED that holds right now what no backup has of X, and the
/// device there with what that says of it (`as_dumped`); or, where none does,
/// one whose place for it can't be read (`look_for`'s reason), so that isn't
/// known.  C: what the dump has on X's device; HOLDS: what that is, if load
/// makes nothing of it (apart.rs).  FAM: the system load runs on (None: Linux), as in
/// `held_now`.
fn held_of<'a>(
    fam: Option<Family>,
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&'a Disk, &'a TargetDisk)],
    x: &Unbacked,
    c: Option<&Value>,
    holds: Option<&Holds>,
) -> Option<(&'a TargetDisk, Result<(String, Is), String>)> {
    let src = &x.dev;
    if let (Some(_), Some(d)) = (holds, layout.disk(src)) {
        let there = wiped.iter().filter_map(|(_, t)| {
            let at = apart::found_whole(sys, t, d)?;
            let is = |same: bool| if same { THERE } else { MAYBE_THERE };
            Some((*t, at.map(|(at, same)| (at, is(same)))))
        });
        return there.min_by_key(|(_, x)| rank(x));
    }
    // (Beside an own tree nothing is put back, mounted or not.)
    let beside = beside_the_tree(layout, src);
    let lack = match x.lack {
        Lack::Unmounted if beside => Lack::OwnTree,
        lack => lack,
    };
    // In LUKS there, on LVM or on md, that is what a target shows.
    let on = if beside || unmarked(layout, src) {
        under(layout, src)
    } else {
        vec![src.clone()]
    };
    let mut all = Vec::new();
    for on in &on {
        // The source disk it is on: that disk's target first.
        let Some(d) = disk_of(layout, on) else {
            continue;
        };
        let part = d.parts.iter().find(|p| p.name == *src);
        if let (Some(holds), Some(part)) = (holds, part) {
            let is = match holds {
                Holds::Unknown(_) => THERE,
                _ => FOUND,
            };
            let twin = |o: &Disk| c.is_some_and(|c| had(layout, o, c)) || apart::cloned(d, part, o);
            let own = wiped.iter().filter(|(o, _)| o.name == d.name);
            let others = wiped.iter().filter(|(o, _)| o.name != d.name && !twin(o));
            let mut there = own.chain(others);
            let at = there.find_map(|(_, t)| Some((*t, apart::found(sys, t, d, part, holds)?)));
            let nothing = |_: &Content, _: &dyn ByteSource| None::<()>;
            // (Linux alone: only its dumps have these.)
            all.push(match at {
                Some((t, at)) => (t, Ok((at, is))),
                None => match look_everywhere(None, sys, (d, on), wiped, |_| true, nothing).1 {
                    Some((t, why)) => (t, Err(why)),
                    None => continue,
                },
            });
            continue;
        }
        let shows = if on == src { c } else { layout.content(on) };
        let Some((shows, ty)) = shows.and_then(|x| Some((x, s(x, "type")?))) else {
            continue;
        };
        // (One without, a FAT with no volume ID, is found nowhere; but its
        // place may be one that can't be read.)
        let uuid = s(shows, "uuid");
        let kept = crate::luksheader::kept(&layout.v, on).is_some();
        let twin = |o: &Disk| had(layout, o, shows);
        // (Not a container that it is in, nor an ESP, which the boot stage fills.)
        let asked = x.lack == Lack::Unmounted
            && on == src
            && !layout.device(src).is_some_and(is_esp);
        let (held, unread) = look_everywhere(fam, sys, (d, on), wiped, twin, |here, f| {
            let ids = here.uuid.as_deref().zip(uuid.as_deref());
            let same = here.kind == ty && ids.is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
            same.then(|| {
                let here = here.to_json();
                let is = as_dumped(&ty, lack, kept, shows, &here, f);
                is.or((asked && may_hold_more(&ty, shows, &here)).then_some(UNSURE))
            })
        });
        let found = !held.is_empty();
        let held = held.into_iter();
        let mut held: Vec<_> = held
            .filter_map(|(t, n, is)| Some((t, Ok((format!("/dev/{n}"), is?)))))
            .collect();
        // (An NTFS or exFAT with that UUID is the dump's: load makes none.)
        let is = if LEFT_EMPTY.contains(&ty.as_str()) {
            FOUND
        } else {
            UNSURE
        };
        let id = uuid.filter(|_| fam.is_some() && !found);
        let seen = id.and_then(|u| scanned_on(d, wiped, twin, &ty, &u));
        held.extend(seen.map(|(t, at)| (t, Ok((at, is)))));
        // DECISION(unread-only-copy): a target that can't be read well enough to tell counts as
        // holding the only copy, so it is refused until --accept-empty. Alternative: go on with a
        // warning. User, 2026-12-22.
        if held.is_empty() {
            all.extend(unread.map(|(t, why)| (t, Err(why))));
        }
        all.append(&mut held);
    }
    all.into_iter().min_by_key(|(_, x)| rank(x))
}

/// Where a target of WIPED has one of ON, the devices of an imported pool, right
/// now, as `held_of` has it: the pool's label, or what that is in or on.  FAM: the
/// system load runs on (None: Linux); off Linux the scan's word counts too, which
/// has no more than the pool's GUID (`scanned`).  Of a device that the dump doesn't
/// say enough of to look for, it isn't known (`unread`), where its disk's target
/// isn't blank or known to be another disk.
pub(super) fn pool_now<'a>(
    fam: Option<Family>,
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&'a Disk, &'a TargetDisk)],
    on: &[String],
) -> Option<(&'a TargetDisk, Result<(String, Is), String>)> {
    let mut all = Vec::new();
    for on in on.iter().flat_map(|d| places(layout, d)) {
        let d = disk_of(layout, &on);
        let shows = layout.content(&on).filter(|_| d.is_some());
        let shows = shows.and_then(|x| Some((x, s(x, "type")?, s(x, "uuid"))));
        let (d, (shows, ty, uuid)) = match (d, shows) {
            (Some(d), Some((shows, ty, Some(uuid)))) => (d, (shows, ty, uuid)),
            (Some(d), Some((shows, ty, None))) if ty == "geli" => {
                all.extend(in_geli(fam, layout, sys, wiped, (d, &on), shows));
                continue;
            }
            // (Not known what to look for, or where: asked about, not passed over.)
            _ => {
                let t = wiped.iter().find(|(o, t)| {
                    let its = d.map_or(!super::target::other_disk(o, &t.b), |d| is_its(d, o, t));
                    its && !super::left_out::blank(sys, t)
                });
                let why = format!("the dump doesn't say how to find what is on {on}");
                all.extend(t.map(|(_, t)| (*t, Err(why))));
                continue;
            }
        };
        let kept = crate::luksheader::kept(&layout.v, &on).is_some();
        let twin = |o: &Disk| had(layout, o, shows);
        let (held, unread) = look_everywhere(fam, sys, (d, &on), wiped, twin, |here, f| {
            let same = here.kind == ty
                && here
                    .uuid
                    .as_ref()
                    .is_some_and(|u| u.eq_ignore_ascii_case(&uuid));
            same.then(|| {
                let is = as_dumped(&ty, Lack::Unmounted, kept, shows, &here.to_json(), f);
                // (A pool that came into it since an earlier restore is asked about
                // too, as one straight on a partition is.)
                is.or(match ty.as_str() {
                    "crypto_LUKS" => Some(IN_LUKS),
                    "linux_raid_member" => Some(ON_SOME_MD),
                    _ => None,
                })
            })
        });
        let found = held.len();
        let held = held.into_iter();
        all.extend(held.filter_map(|(t, n, is)| Some((t, Ok((format!("/dev/{n}"), is?))))));
        // (As `scanned_on`, but for a disk's own device alone, where it was: disks may have
        // changed places, and of a log or a cache nobody asks on its own account.)
        let mut there = wiped.iter().filter(|_| fam.is_some() && found == 0);
        let there = there.find_map(|(o, t)| {
            let mut at = all_scanned(t, &ty, &uuid);
            let at = at.find(|at| o.name == d.name || !had_there(layout, o, shows, t, at))?;
            Some((*t, at.to_string()))
        });
        // (illumos' zpool can't give a pool a GUID: it is the source's.)
        let is = if fam == Some(Family::Illumos) {
            FOUND
        } else {
            UNSURE
        };
        match there {
            Some((t, at)) => all.push((t, Ok((at, is)))),
            None => all.extend(unread.map(|(t, why)| (t, Err(why)))),
        }
    }
    all.into_iter().min_by_key(|(_, x)| rank(x))
}

/// The disks and partitions that tell whether a target has DEV, a device of a
/// pool (`under`): that of a GELI provider, and the slice that ZFS is on where
/// illumos names the disk.  DEV itself, if the dump has none.
pub(crate) fn places(layout: &Layout, dev: &str) -> Vec<String> {
    let all = layout.disks.iter();
    let mut all = all.flat_map(|d| std::iter::once(&d.name).chain(d.parts.iter().map(|p| &p.name)));
    let provider = |n: &String| {
        let geli = layout
            .device(n)
            .and_then(|d| d.str_at(&["geli", "provider"]));
        geli == Some(dev)
    };
    let geli = all.find(|n| provider(n)).cloned();
    let on = under(layout, geli.as_deref().unwrap_or(dev));
    if on.is_empty() {
        return vec![dev.to_string()];
    }
    let slices = |n: String| {
        let disk = layout.disk(&n).filter(|_| layout.content(&n).is_none());
        let parts = disk.into_iter().flat_map(|d| &d.parts);
        let zfs = parts.filter(|p| p.content.get_str("type") == Some("zfs_member"));
        let zfs: Vec<String> = zfs.map(|p| p.name.clone()).collect();
        if zfs.is_empty() { vec![n] } else { zfs }
    };
    on.into_iter().flat_map(slices).collect()
}

/// Whether T, the target of source disk O, is D, or may be: D's own target, but
/// one that is known to be another disk, or any that is D by its identity.
fn is_its(d: &Disk, o: &Disk, t: &TargetDisk) -> bool {
    o.name == d.name && !super::target::other_disk(d, &t.b) || super::target::same_identity(d, &t.b)
}

/// Where a target of WIPED has the GELI provider on ON, disk D or a partition of it,
/// whose metadata SHOWS has: by its size and cipher, as it has no ID.  On a disk that is
/// known to be D (`target::same_disk`), where ON was, by its cipher alone: `geli resize`
/// changes the size.  On the target of another source disk too, as in `look_everywhere`:
/// not on one that is known to be another disk, nor what is that source disk's own by all
/// that the metadata says.  (By size and cipher alone, that may be of another pool.)
fn in_geli<'a>(
    fam: Option<Family>,
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&'a Disk, &'a TargetDisk)],
    (d, on): (&Disk, &str),
    shows: &Value,
) -> Option<(&'a TargetDisk, Result<(String, Is), String>)> {
    const CIPHER: &[&str] = &["type", "sectorsize", "ealgo", "keylen"];
    const EACH: &[&str] = &["provsize", "iterations", "keys", "flags_raw"];
    let alike = |a: &Value, b: &Value, by: &[&str]| by.iter().all(|k| a.get(k) == b.get(k));
    let same = |a: &Value, b: &Value| alike(a, b, CIPHER) && alike(a, b, EACH);
    let owns = |o: &Disk, here: &Value| {
        let mut names = std::iter::once(&o.name).chain(o.parts.iter().map(|p| &p.name));
        !same(here, shows) && names.any(|n| layout.content(n).is_some_and(|c| same(here, c)))
    };
    let on_target = |(o, t): &(&'a Disk, &'a TargetDisk)| {
        let its = is_its(d, o, t);
        if !its && super::target::other_disk(d, &t.b) {
            return None;
        }
        let at = if its { (d, on) } else { (*o, "") };
        let (read, unread) = look_for(fam, sys, at, t, |here, _| {
            (here.kind == "geli").then(|| here.to_json())
        });
        let unread = unread.filter(|_| its);
        let place = same_start(at, t).or((on == d.name).then_some(&t.b));
        let place = place.filter(|_| its).map(|b| b.name.as_str());
        let resized = super::target::same_disk(d, &t.b);
        let held = read.iter().find(|(n, here)| {
            let size = alike(here, shows, &["provsize"]) || resized && place == Some(n);
            size && alike(here, shows, CIPHER) && (its || !owns(o, here))
        });
        // (Off Linux the scan's word counts too, as in `pool_now`: not of a device whose
        // GELI was read here, and is another.)
        let scan = t.signatures.iter().filter(|_| fam.is_some() && its);
        let mut scan = scan
            .filter_map(|x| Some(x.split_once(": geli")?.0))
            .filter(|n| {
                !read.iter().any(|(r, _)| r == n) && (place == Some(n) || unread.is_none())
            });
        let at = held.map(|(n, _)| n.as_str()).or_else(|| scan.next());
        let at = at.map(|n| Ok((format!("/dev/{n}"), IN_GELI)));
        Some((*t, at.or(unread.map(Err))?))
    };
    // (Its own first, so that the problem names the right one.)
    let (own, others): (Vec<_>, Vec<_>) = wiped.iter().partition(|(o, t)| is_its(d, o, t));
    let there = own.into_iter().chain(others).filter_map(on_target);
    there.min_by_key(|(_, x)| rank(x))
}

/// How sure X is, as `held_of` and `pool_now` have it: the surest first.
fn rank(x: &Result<(String, Is), String>) -> u8 {
    match x {
        Ok((_, is)) if is.sure => 0,
        Ok(_) => 1,
        Err(_) => 2,
    }
}

/// A plan problem, `only_copy`, for each filesystem format makes anew whose
/// files are in no backup, or not all (BUILT's `unbacked`: mounted nowhere
/// when the dump was made, hidden by another mount, or outside the system's
/// own tree), when a target this run wipes or formats holds it right now as
/// the dump found it: the source's own disk, restored in place or as another
/// source disk's target (`look_everywhere`), where it is the only copy (no
/// backup of files has it).  The restore would erase it and report success
/// (audit r2stacks-3: a data partition back with 0 of its files; a noauto
/// /boot back without its kernels, stopping at `grub>`).  Not where the
/// target is blank or holds something else (new disks, or the old one dead:
/// the note says what comes back empty), nor where this session's partition
/// stage wrote the target, nor on a run that wipes and formats nothing (a
/// resume of later stages).  `--accept-empty DEV` makes it anew empty all the
/// same; the note still says so.  Refused as well where that can't be told:
/// the place it was in can't be read (`unread`, why; `look_for`), or one of
/// its type and UUID is there and it doesn't show whether an earlier restore
/// made it (`undated`: `as_dumped`; the user's decisions, 2026-12-22).
///
/// A filesystem on an md array or in a LUKS container (audit list A item
/// 8, A27's md and LUKS exclusions) by the container under it
/// (`marked_under`): refused where a target holds that container right now
/// as the dump found it, made at the same time (`which_container`; an
/// earlier restore's is made anew), or where that isn't said (`undated`: a dump
/// from before `format_id`, or one made without root).  On an LV, or in a LUKS container whose
/// header the dump kept, by what is under it, which an earlier restore's has
/// too (`unmarked`, `held_of`; the user, 2026-12-25): the text says so, and
/// those on LVs are one problem (`as_one`).
///
/// And a container the dump found closed, which load makes nothing on
/// (BUILT's `closed`: a LUKS container no crypt device was open on, crypto-1;
/// an md member of no running array), where a target this run's partition
/// stage wipes holds it right now as the dump found it: the dump couldn't
/// see inside it, so this is its only copy, and the stage erases it (on an
/// md array, a LUKS header in the array's first `ZERO_HEAD` bytes,
/// `md_front_zeroed`).  `--accept-empty DEV` lets it be erased.
///
/// Both by `held_now`: on any target this run wipes, as the plain one, and
/// refused as well where no target holds the container and its place can't
/// be read (`unread`, as the plain one's).  FAM: the system load runs on
/// (None: Linux).
pub(crate) fn only_copy_problems(
    fam: Option<Family>,
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
    built: &Built,
) -> Vec<Problem> {
    let (mut out, mut lvs) = (Vec::new(), Vec::new());
    let beside = crate::other::geom::lost(&layout.v);
    let unknown = crate::other::geom::unknown(&layout.v);
    let none = built.unbacked.is_empty() && built.closed.is_empty();
    if none && beside.is_empty() && unknown.is_empty() {
        return out;
    }
    let wipes = super::target::partition_runs(layout, opts, system, sys, mapping);
    if !(wipes || opts.only == Some(Stage::Format)) {
        return out;
    }
    let wiped = wiped(layout, sys, system, mapping);
    if wipes {
        out.extend(closed_problems(fam, layout, opts, sys, &wiped, built));
    }
    for (x, is, foreign) in &beside {
        let said = built.closed.contains(&x.dev) || opts.accept_empty.contains(&x.dev);
        if !said && !super::left_out::is(layout, &x.dev) {
            out.extend(freebsd_lost(fam, layout, sys, &wiped, wipes, (x, is, *foreign)));
        }
    }
    for (x, is, seen) in unknown.iter().filter(|_| wipes) {
        if !opts.accept_empty.contains(&x.dev) && !super::left_out::is(layout, &x.dev) {
            out.extend(freebsd_unknown(layout, sys, &wiped, (x, is, *seen)));
        }
    }
    let apart = apart::all(layout);
    for x in &built.unbacked {
        let src = &x.dev;
        if super::left_out::is(layout, src) {
            continue;
        }
        let holds = apart.iter().find(|a| a.dev == *src).map(|a| &a.holds);
        let names = names_of(layout, src);
        if names.iter().any(|n| opts.accept_empty.contains(n)) {
            continue;
        }
        // (As the dump has it, not as --reformat makes it: that is what the
        // target still holds.)
        let c = super::reformat::dumped_content(layout, src);
        let ty = c.and_then(|c| s(c, "type"));
        let ty = ty
            .or(holds.map(|h| h.kind().to_string()))
            .unwrap_or_default();
        // (Format makes nothing on it.)
        if !wipes && !FILLED.contains(&ty.as_str()) {
            continue;
        }
        let unmarked = unmarked(layout, src);
        if disk_of(layout, src).is_none() && !beside_the_tree(layout, src) && !unmarked {
            let c = c.unwrap_or(&Value::Null);
            let p = stacked_only_copy(fam, layout, sys, &wiped, x, (c, &ty));
            out.extend(p.map(|p| marked(p, holds, &ty)));
            continue;
        }
        let Some((t, held)) = held_of(fam, layout, sys, &wiped, x, c, holds) else {
            continue;
        };
        let dev = lv_name(layout, src).unwrap_or_else(|| src.clone());
        let label = c
            .and_then(|c| s(c, "label"))
            .map(|l| format!(" \"{l}\""))
            .unwrap_or_default();
        let (on, accepted) = (t.path(), x.accepted);
        let kind = match ty.as_str() {
            "crypto_LUKS" | "linux_raid_member" => container_words(&ty),
            ty => ty,
        };
        let text = match &held {
            Ok((at, is)) => {
                let is_on = match holds {
                    Some(h) => h.on(at, is.says),
                    None => format!("its {kind}{label} is on {at} right now{}", is.says),
                };
                format!(
                    "{dev}: {is_on}, but {}; {}",
                    x.reason(is.sure),
                    x.todo(&dev, &on, is.sure)
                )
            }
            Err(why) => {
                let its = holds.map_or_else(|| format!("its {kind}{label}"), Holds::its);
                format!(
                    "{dev}: {why}, so it isn't known whether {its} is still on {on}; {}; copy off what can still be read of {on}, or restore onto another disk, or give --accept-empty {dev} to restore {accepted}",
                    x.reason(false)
                )
            }
        };
        let mut p = marked(x.problem(text, &dev, t, &ty), holds, &ty);
        match &held {
            Ok((_, is)) if !is.sure => p = p.with("undated", true),
            Ok(_) => {}
            Err(why) => p = p.with("unread", why.as_str()),
        }
        if unmarked && lv_name(layout, src).is_some() {
            let name = format!("{dev} ({kind}{label})");
            lvs.push(LostLv { x, dev, name, on, held, p });
        } else {
            out.push(or_leave_out((layout, sys), &[src], &wiped, p));
        }
    }
    out.extend(as_one(layout, sys, &wiped, lvs));
    out
}

/// Where SRC, source disk D or a partition of it, was, on each target of WIPED
/// that may be D itself: D's own target, unless that is known to be another
/// disk, and any that is known to be D (two disks that `--map` swaps).
fn own_places<'a>(
    (d, src): (&Disk, &str),
    wiped: &[(&'a Disk, &'a TargetDisk)],
) -> Vec<(&'a TargetDisk, &'a BlockDev)> {
    use super::target::{known_same, other_disk};
    let part = d.parts.iter().find(|p| p.name == src);
    let begins = part.map(|p| p.start_lba.saturating_mul(d.sector_size / 512));
    wiped
        .iter()
        .filter(|(o, t)| known_same(d, &t.b) || o.name == d.name && !other_disk(d, &t.b))
        .filter_map(|(_, t)| {
            let at = match begins {
                None => Some(&t.b),
                Some(_) => t.parts.iter().find(|p| p.start_sectors == begins),
            };
            Some((*t, at?))
        })
        .collect()
}

/// `only_copy_problems`' problem for X, a partition of a `FreeBSD` dump that
/// holds IS (`geom::unknown`), where its place on its own disk (`own_places`)
/// isn't blank, or can't be read.  SEEN: the dump saw something there; else it
/// was blank then (an older dump doesn't say), and what is there is newer.
fn freebsd_unknown(
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&Disk, &TargetDisk)],
    (x, is, seen): (&Unbacked, &str, bool),
) -> Option<Problem> {
    let (dev, accepted) = (&x.dev, x.accepted);
    own_places((disk_of(layout, dev)?, dev), wiped).into_iter().find_map(|(t, b)| {
        let (blank, why) = super::target::read_dev(sys, b, |f| apart::blank(f));
        let on = t.path();
        let (text, why) = if blank == Some(false) {
            let now = if seen {
                format!("it held {is}, and /dev/{}, its place, isn't blank right now, but", b.name)
            } else {
                format!("the dump names nothing on it, but something is on /dev/{}, its place, now;", b.name)
            };
            let text = format!(
                "{dev}: {now} {}; {}",
                x.reason(false),
                x.todo(dev, &on, false)
            );
            (text, None)
        } else {
            let why = why?;
            let what = if seen {
                format!("what it held ({is}) is still")
            } else {
                "something is there now,".to_string()
            };
            let text = format!(
                "{dev}: {why}, so it isn't known whether {what} on {on}; {}; copy off what can still be read of {on}, or restore onto another disk, or give --accept-empty {dev} to restore {accepted}",
                x.reason(false)
            );
            (text, Some(why))
        };
        let p = x.problem(text, dev, t, "");
        let p = p.with("unrecognised", true);
        Some(match why {
            Some(why) => p.with("unread", why.as_str()),
            None => p.with("undated", true),
        })
    })
}

/// `only_copy_problems`' problem for X of a `FreeBSD` dump (`geom::lost`: what
/// it IS, whether it is FOREIGN), where a target of WIPED holds it right now,
/// or its place there can't be read.  By its type and UUID; what has none (a
/// GELI provider, BitLocker) by its place on its own disk, unless that is known
/// to be another.  Load makes nothing that is FOREIGN, so that is what the dump
/// found; a UFS or a GELI provider may be an earlier restore's.  Where it isn't
/// known whether the backup has it (`Lack::Fuse`), `undated` too.  WIPES: the
/// partition stage runs, else format alone.
fn freebsd_lost(
    fam: Option<Family>,
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&Disk, &TargetDisk)],
    wipes: bool,
    (x, is, foreign): (&Unbacked, &str, bool),
) -> Option<Problem> {
    let src = &x.dev;
    let c = layout.content(src)?;
    let (ty, uuid) = (s(c, "type")?, s(c, "uuid"));
    if !(wipes || matches!(ty.as_str(), "ufs" | "vfat" | "msdos")) {
        return None;
    }
    let d = disk_of(layout, src)?;
    let same_id = |here: &str| uuid.as_ref().is_none_or(|u| u.eq_ignore_ascii_case(here));
    let twin = |o: &Disk| uuid.is_none() || had(layout, o, c);
    let known = std::cell::Cell::new(false);
    let (held, unread) = look_everywhere(fam, sys, (d, src), wiped, twin, |here, f| {
        if here.kind != ty || !same_id(here.uuid.as_deref().unwrap_or_default()) {
            return None;
        }
        known.set(true);
        if foreign {
            return Some(FOUND);
        }
        as_dumped(&ty, x.lack, false, c, &here.to_json(), f)
    });
    let held = held.into_iter().next().filter(|_| uuid.is_some());
    // (What has no UUID: at its own place.)
    let held = held.or_else(|| {
        let mut own = own_places((d, src), wiped).into_iter().filter(|_| uuid.is_none());
        own.find_map(|(t, b)| {
            let (there, _) = super::target::read_dev(sys, b, |f| {
                crate::probe::probe_all(f).iter().any(|c| c.kind == ty)
            });
            let is = if foreign { FOUND } else { UNSURE };
            (there == Some(true)).then(|| (t, b.name.clone(), is))
        })
    });
    let held = held.or_else(|| {
        let id = uuid.as_ref().filter(|_| !known.get())?;
        let mut all = wiped.iter().filter(|(o, _)| o.name == d.name || !twin(o));
        let (t, n) = all.find_map(|(_, t)| Some((*t, scanned(t, &ty, id)?)))?;
        Some((t, n, if foreign { FOUND } else { UNSURE }))
    });
    let (dev, accepted) = (src, x.accepted);
    Some(if let Some((t, n, found)) = held {
        let on = t.path();
        let sure = found.sure && x.lack != Lack::Fuse;
        let text = format!(
            "{dev}: its {is} is on /dev/{n} right now{}, but {}; {}",
            found.says,
            x.reason(sure),
            x.todo(dev, &on, sure)
        );
        let p = marked(x.problem(text, dev, t, &ty), None, &ty);
        if sure { p } else { p.with("undated", true) }
    } else {
        let (t, why) = unread.filter(|_| !known.get())?;
        let on = t.path();
        let text = format!(
            "{dev}: {why}, so it isn't known whether its {is} is still on {on}; {}; copy off what can still be read of {on}, or restore onto another disk, or give --accept-empty {dev} to restore {accepted}",
            x.reason(false)
        );
        marked(x.problem(text, dev, t, &ty), None, &ty).with("unread", why.as_str())
    })
}

/// P, of a filesystem of type TY, with `unrecognised` where it HOLDS what no probe
/// knows, or `left_empty` where load doesn't make that type: no filesystem is made there
/// again, and mounting it may not help.
fn marked(p: Problem, holds: Option<&Holds>, ty: &str) -> Problem {
    match holds {
        Some(Holds::Unknown(_)) => p.with("unrecognised", true),
        _ if LEFT_EMPTY.contains(&ty) && p.field("way").is_none_or(Value::is_null) => {
            p.with("left_empty", true)
        }
        _ => p,
    }
}

/// An LV that `only_copy_problems` refuses.
struct LostLv<'a> {
    x: &'a Unbacked,
    /// As `--accept-empty` takes it, and with its filesystem.
    dev: String,
    name: String,
    /// The target, and what is there (`held_of`).
    on: String,
    held: Result<(String, Is), String>,
    /// The problem, if it is the only one, without `or_leave_out`'s way.
    p: Problem,
}

/// The problems of LVS: one for all that a target holds, or may hold, alike,
/// with the first one's fields, and each one's own problem in `lvs`.
fn as_one(
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&Disk, &TargetDisk)],
    lvs: Vec<LostLv<'_>>,
) -> Vec<Problem> {
    let how = |l: &LostLv<'_>| l.held.clone().map(|(_, is)| is);
    let alone = |l: &LostLv<'_>| or_leave_out((layout, sys), &[&l.x.dev], wiped, l.p.clone());
    let mut groups: Vec<Vec<LostLv<'_>>> = Vec::new();
    for l in lvs {
        match groups.iter_mut().find(|g| how(&g[0]) == how(&l)) {
            Some(g) => g.push(l),
            None => groups.push(vec![l]),
        }
    }
    let one = |g: Vec<LostLv<'_>>| match g.as_slice() {
        [only] => alone(only),
        all => {
            let own = all.iter().map(|l| alone(l).to_json()).collect();
            let on: Vec<&str> = all.iter().map(|l| l.x.dev.as_str()).collect();
            let text = lvs_text(all, own_tree(&layout.v).is_some());
            let p = Problem { text, ..all[0].p.clone() }.with("lvs", Value::Arr(own));
            or_leave_out((layout, sys), &on, wiped, p)
        }
    };
    groups.into_iter().map(one).collect()
}

/// What the problem of LVS, several, says.  OWN: no backup of the system ever
/// has them, mounted or not.
fn lvs_text(lvs: &[LostLv<'_>], own: bool) -> String {
    let each = |of: &dyn Fn(&LostLv<'_>) -> String| {
        let mut all: Vec<String> = Vec::new();
        for l in lvs.iter().map(of) {
            if !all.contains(&l) {
                all.push(l);
            }
        }
        all
    };
    // (What to do for each but one mounted nowhere: that is said of all.)
    let why = |l: &LostLv<'_>| match &l.x.way {
        Some(way) if l.x.lack != Lack::Unmounted => format!("{} ({way})", l.x.why),
        _ => l.x.why.clone(),
    };
    let list = each(&why).into_iter().map(|w| {
        let names = lvs.iter().filter(|l| why(l) == w);
        let names: Vec<&str> = names.map(|l| l.name.as_str()).collect();
        let each = if names.len() > 1 { ", each" } else { "" };
        format!("{}{each}: {w}", names.join(", "))
    });
    let list = list.collect::<Vec<_>>().join("; ");
    let on = each(&|l| l.on.clone()).join(" and ");
    let flags = each(&|l| format!("--accept-empty {}", l.dev)).join(" ");
    let what = format!("{} LVs with files that no backup has", lvs.len());
    let is = match &lvs[0].held {
        Ok((_, is)) => is,
        Err(why) => {
            return format!(
                "{why}, so it isn't known whether {what} are still on {on}: {list}; copy off what can still be read of {on}, or restore onto another disk, or give {flags} to restore without those files"
            );
        }
    };
    let (says, be) = if is.sure {
        (is.says, "is")
    } else {
        (" (or ones that a restore has made there since: it doesn't show which)", "may be")
    };
    let at = each(&|l| l.held.as_ref().map_or(String::new(), |(at, _)| at.clone()));
    let todo = if own {
        format!(
            "back them up another way (or copy off what they hold), then give {flags} to restore onto {on} without those files"
        )
    } else {
        format!(
            "mount those that are this system's own, then dump and back up again (or copy off what they hold) before restoring onto {on}, or give {flags} to restore without those files"
        )
    };
    format!(
        "{what} are on {} right now{says}: {list}; this {be} the only copy of those files, and the restore would erase them; {todo}",
        at.join(" and ")
    )
}

/// `only_copy_problems`' problem for X, a filesystem C, of type TY, on an md array
/// or in a LUKS container: where a target of WIPED holds the container under it as the
/// dump found it (`marked_under`, `held_now`), or none does and its place can't
/// be read (`unread`).  Its fields as the plain one's, and the container's
/// type and where it is (`container`, `container_at`; not with `unread`),
/// as `zfs_stale_pool`'s.  FAM: the system load runs on (None: Linux).
fn stacked_only_copy(
    fam: Option<Family>,
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&Disk, &TargetDisk)],
    x: &Unbacked,
    (c, ty): (&Value, &str),
) -> Option<Problem> {
    let src = &x.dev;
    let leaves = marked_under(layout, src, 0);
    let (leaf, t, place, cty, uuid) = held_now(fam, layout, sys, wiped, &leaves)?;
    let label = s(c, "label")
        .map(|l| format!(" \"{l}\""))
        .unwrap_or_default();
    let what = container_words(&cty);
    let path = t.path();
    let text = match &place {
        Place::At(at, is) => format!(
            "{src}: its {ty}{label} is on {src}, over the {what} {leaf} (UUID {uuid}), which is on {at} right now{}, but {}; {}",
            is.says,
            x.reason(is.sure),
            x.todo(src, &path, is.sure)
        ),
        Place::Unread(why) => format!(
            "{src}: {why}, so it isn't known whether the {what} {leaf} (UUID {uuid}) under its {ty}{label} is still on {path}; {}; copy off what can still be read of {path}, or restore onto another disk, or give --accept-empty {src} to restore {}",
            x.reason(false),
            x.accepted
        ),
    };
    let p = x.problem(text, src, t, ty).with("container", cty.as_str());
    let p = match place {
        Place::At(at, is) => {
            let p = p.with("container_at", at_name(&at));
            if is.sure { p } else { p.with("undated", true) }
        }
        Place::Unread(why) => p.with("unread", why),
    };
    Some(or_leave_out((layout, sys), &[src], wiped, p))
}

/// The partitions of the md array MD that hold something no backup has: nothing
/// mounted or backed them up, or, if there is none of those, they were mounted
/// outside an own tree. Load makes none there (`md_partitions`, which
/// refuses a layout that needs one).  Each with its type; not swap, nor one
/// the dump recognised nothing on.  On the disk of an own tree load/apart.rs has
/// it, and a data disk of such a system may have to be left out (`has_own_rule`).
pub(crate) fn lost_md_partitions(layout: &Layout, md: &str) -> Vec<String> {
    let own = on_a_data_disk(layout, md) && !has_own_rule(layout, md);
    let arrays = layout.arr(&["storage", "md_arrays"]).iter();
    let mut arrays = arrays.filter(|a| s(a, "name").as_deref() == Some(md));
    let array = arrays
        .next()
        .filter(|_| covered::tree_of(&layout.v).is_none() || own);
    let parts = array.map_or(&[][..], |a| a.arr_at(&["partitions"]));
    let on = |list: &str, dev: &str| {
        let mut entries = layout.arr(&["storage", list]).iter();
        entries.any(|e| e.get_str("device") == Some(dev))
    };
    let lost = parts.iter().filter_map(|p| {
        let dev = p.get_str("name")?;
        let ty = p.str_at(&["content", "type"]).map(str::to_string);
        let ty = ty.or_else(|| apart::named(layout, dev))?;
        let is_lost = ty != "swap"
            && !on("mounts", dev)
            && !on("backup_sources", dev)
            && layout.md_partition_use(dev).is_none();
        is_lost.then(|| format!("{dev} ({ty})"))
    });
    let lost: Vec<String> = lost.collect();
    if !lost.is_empty() || !own {
        return lost;
    }
    let more = more_md_partitions(layout, md).into_iter();
    more.filter_map(|(text, mounted)| mounted.then_some(text))
        .collect()
}

/// The partitions of the md array MD that go with `lost_md_partitions` on a system
/// whose backup is its own tree: mounted (true; one that load refuses the layout
/// for is not among those), or of a type that the dump doesn't know.  Each with
/// what is known of it.
fn more_md_partitions(layout: &Layout, md: &str) -> Vec<(String, bool)> {
    let array = layout.device(md);
    let parts = array.map_or(&[][..], |a| a.arr_at(&["partitions"]));
    let (mounted, sources) = (mounted_outside(layout, true), source_devices(layout));
    let more = parts.iter().filter_map(|p| {
        let none = |k: &str| matches!(p.get(k), None | Some(Value::Null | Value::Bool(false)));
        let dev = p.get_str("name")?;
        if !none("extended") || !none("raw_volume") {
            return None;
        }
        let at = mounted.iter().find(|x| x.on.iter().any(|d| d == dev));
        let mut mounts = layout.arr(&["storage", "mounts"]).iter();
        let mount = mounts.find(|m| m.get_str("device") == Some(dev));
        let by_mount = mount.and_then(|m| m.get_str("fstype"));
        let known = p.str_at(&["content", "type"]);
        let ty = known.or(by_mount.filter(|t| !t.starts_with("fuse")));
        let ty = ty.unwrap_or("unknown type");
        let made = layout.md_partition_use(dev).is_none();
        match at {
            Some(x) => Some((
                format!("{dev} ({ty}, mounted at {})", x.at.join(", ")),
                made,
            )),
            None => (known.is_none() && !sources.iter().any(|x| x == dev))
                .then(|| (format!("{dev} ({ty})"), false)),
        }
    });
    more.collect()
}

/// `only_copy_problems`' problems for the containers the dump found closed,
/// and the md arrays with `lost_md_partitions` (BUILT's `closed`), on a run
/// whose partition stage wipes: where a target of WIPED holds one right now as
/// the dump found it, or none does and its place can't be read (`held_now`,
/// `unread`).  Not Linux's alone: a Linux disk beside another system's own has
/// its containers closed there.  FAM: the system load runs on (None: Linux).
fn closed_problems(
    fam: Option<Family>,
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    wiped: &[(&Disk, &TargetDisk)],
    built: &Built,
) -> Vec<Problem> {
    let mut out = Vec::new();
    for src in &built.closed {
        if opts.accept_empty.contains(src) {
            continue;
        }
        let parts = lost_md_partitions(layout, src);
        let own = own_tree(&layout.v).filter(|_| !parts.is_empty());
        let more = own.map_or_else(Vec::new, |_| more_md_partitions(layout, src));
        let c = layout.content(src).unwrap_or(&Value::Null);
        // (A partition table has no type of its own here.)
        let ty = s(c, "type")
            .filter(|_| parts.is_empty())
            .unwrap_or_default();
        // On a disk or partition, itself; on an md array its members: with a
        // closed LUKS container there where the stage zeroes the array's
        // start, with a partition table anyway.
        let mut sure = true;
        let leaves = if is_leaf(layout, src) {
            vec![src.clone()]
        } else {
            let members = layout.slaves(src);
            if layout.device(src).and_then(|d| d.at(&["md", "members"])).is_none()
                || parts.is_empty() && !md_front_zeroed(layout, &members)
            {
                continue;
            }
            let marked = marked_under(layout, src, 0);
            // (An array on an LV: by what is under that, as `held_of`; an earlier
            // restore's has the same UUID.  Its start isn't zeroed.)
            sure = !marked.is_empty();
            if sure { marked } else { under(layout, src) }
        };
        let Some((leaf, t, place, cty, cuuid)) = held_now(fam, layout, sys, wiped, &leaves) else {
            continue;
        };
        let uuid = s(c, "uuid").unwrap_or_default();
        let path = t.path();
        if !parts.is_empty() {
            // (A member without a time in the dump doesn't show it either.)
            let sure = sure && !matches!(&place, Place::At(_, is) if !is.sure);
            let undated = !sure && matches!(place, Place::At(..));
            let member = (container_words(&cty), leaf.as_str(), cuuid.as_str());
            let is = if sure { FOUND } else { UNSURE };
            let way = match parts.len() {
                1 => "mount it",
                _ => "mount them",
            };
            let all_idle = more.is_empty();
            // (None that nothing had mounted: `parts` are the mounted ones.)
            let idle = more.iter().all(|(text, _)| !parts.contains(text));
            let lack = if idle { Lack::Unmounted } else { Lack::OwnTree };
            let more = more.into_iter().map(|(text, _)| text);
            let more: Vec<String> = more.filter(|text| !parts.contains(text)).collect();
            let parts = [parts, more].concat();
            let its = (src.as_str(), &parts[..], all_idle);
            let text = md_partitions_text(its, member, &path, (&place, is), own);
            let mut p = Problem::new(ProblemCode::OnlyCopy, text)
                .with("partitions", parts)
                .with("why", lack.as_str())
                .with("way", own.is_none().then_some(way));
            if undated {
                p = p.with("undated", true);
            }
            let p = at_place(p, (src, "", &cty), t, place);
            out.push(or_leave_out((layout, sys), &[src], wiped, p));
            continue;
        }
        let (what, gone, way) = if ty == "crypto_LUKS" {
            let tab = layout
                .arr(&["storage", "crypttab"])
                .iter()
                .find(|e| {
                    s(e, "resolves_to").as_deref() == Some(src.as_str())
                        || s(e, "device").is_some_and(|d| {
                            !uuid.is_empty() && d.eq_ignore_ascii_case(&format!("UUID={uuid}"))
                        })
                })
                .and_then(|e| s(e, "name"))
                .map(|n| format!(" (crypttab's {n})"))
                .unwrap_or_default();
            (
                format!("it holds a LUKS container{tab} (UUID {uuid}) that was closed when the dump was made"),
                "the LUKS header",
                "open it (cryptsetup open)",
            )
        } else {
            let name = s(c, "label")
                .map(|l| format!(" \"{l}\""))
                .unwrap_or_default();
            (
                format!("it is a member of an md array{name} (UUID {uuid}) that wasn't running when the dump was made"),
                "the md superblock",
                "assemble the array (mdadm --assemble)",
            )
        };
        let under = if leaf == *src {
            "it".to_string()
        } else {
            format!(
                "the {} {leaf} (UUID {cuuid}) under it",
                container_words(&cty)
            )
        };
        // (Opened, no backup of such a system has it either.)
        let foreign = layout.device(src).and_then(|x| crate::other::geom::foreign_on(&layout.v, x));
        let way = match crate::covered::tree_of(&layout.v) {
            _ if foreign.is_some() => format!(
                "it is another system's: back up what it holds from there (or copy it off) before restoring onto {path}, or restore onto another disk, or"
            ),
            None => format!(
                "{way} and mount what it holds, then dump and back up again (or copy off what it holds) before restoring onto {path}, or"
            ),
            Some((os, tree)) => format!(
                "the backup of {os} is its own tree, {tree}: {way} and copy off what it holds, then"
            ),
        };
        let text = match &place {
            Place::At(at, _) => format!(
                "{src}: {what}, and {under} is on {at} right now, as the dump found it; the dump couldn't see inside it, so no backup of files has what is in it: this is its only copy, and the restore would erase it (load makes {src} anew with nothing on it, not even {gone}); {way} give --accept-empty {src} to restore with it erased"
            ),
            Place::Unread(why) => format!(
                "{src}: {what}, and {why}, so it isn't known whether {under} is still on {path}; the dump couldn't see inside it, so no backup of files has what is in it: this may be its only copy, and the restore would erase it (load makes {src} anew with nothing on it, not even {gone}); copy off what can still be read of {path}, or restore onto another disk, or give --accept-empty {src} to restore with it erased"
            ),
        };
        let p = Problem::new(ProblemCode::OnlyCopy, text);
        let p = at_place(p, (src, &ty, &cty), t, place);
        out.push(or_leave_out((layout, sys), &[src], wiped, p));
    }
    out
}

/// P with the fields of `closed_problems`' SRC, of the type TY, whose container
/// CTY is at PLACE on T.
fn at_place(
    p: Problem,
    (src, ty, cty): (&str, &str, &str),
    t: &TargetDisk,
    place: Place,
) -> Problem {
    let p = p
        .with("dev", src)
        .with("target", t.b.name.as_str())
        .with("type", ty)
        .with("mount", "")
        .with("container", cty);
    match place {
        Place::At(at, _) => p.with("container_at", at_name(&at)),
        Place::Unread(why) => p.with("unread", why),
    }
}

/// What `closed_problems` says of the md array SRC with the `lost_md_partitions`
/// PARTS (and, not ALL_IDLE, `more_md_partitions`), whose member, or the PV under it
/// (what LEAF is, its UUID), is at PLACE on the disk PATH, the dump's or not, as FOUND
/// says.  OWN: the system's name and tree, if the backup is that alone.
fn md_partitions_text(
    (src, parts, all_idle): (&str, &[String], bool),
    (kind, leaf, uuid): (&str, &str, &str),
    path: &str,
    (place, found): (&Place, Is),
    own: Option<(&str, &str)>,
) -> String {
    // DECISION(md-partition-not-in-backup): a restore in place over an md array with a partition
    // that was mounted nowhere: refuse, unless --accept-empty, also where the restore may leave
    // the partitions as they are, and on a data disk of a system whose backup is its own tree.
    // Alternative: only a note. User, 2026-12-28.
    let (its, was, them) = match parts.len() {
        1 => ("partition", "was", "it"),
        _ => ("partitions", "were", "them"),
    };
    let and = own.map_or_else(String::new, |(os, tree)| {
        format!(", and the backup of {os} is its own tree, {tree}")
    });
    let nowhere = if all_idle {
        "nowhere"
    } else {
        "nowhere, or outside the system's own tree,"
    };
    let what = format!(
        "{src}: its {its} {} {was} mounted {nowhere} when the dump was made{and}, so no backup of files has what is in {them}",
        parts.join(", ")
    );
    let member = format!("the {kind} {leaf} (UUID {uuid})");
    let may = "and the restore may erase it (load makes the array anew, without partitions)";
    match place {
        Place::At(at, _) => {
            let is = if found.sure { "is" } else { "may be" };
            let todo = match own {
                None => format!(
                    "mount {them}, then dump and back up again (or copy off what is in {them}) before restoring onto {path}, or give --accept-empty {src} to restore"
                ),
                // (A new backup hasn't it either.)
                Some(_) => format!(
                    "back {them} up another way (or copy off what is in {them}), then give --accept-empty {src} to restore onto {path}"
                ),
            };
            format!(
                "{what}; {member} is on {at} right now{}: this {is} its only copy, {may}; {todo} without {them}",
                found.says
            )
        }
        Place::Unread(why) => format!(
            "{what}; {why}, so it isn't known whether {member} is still on {path}: this may be its only copy, {may}; copy off what can still be read of {path}, or restore onto another disk, or give --accept-empty {src} to restore without {them}"
        ),
    }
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
/// (BUILT's `zfs_stale`) where a target this run's partition stage wipes
/// holds that pool's label right now (a `zfs_member` of the stale GUID):
/// the source's own disk restored in place with --erase, or as another
/// source disk's target (`look_everywhere`).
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
/// lets it be erased; the note still says so.  Refused as well where the
/// place it was in can't be read (`unread`, why; `look_for`).  FAM: the
/// system load runs on (None: Linux).
pub(crate) fn stale_pool_problems(
    fam: Option<Family>,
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
    let wiped = wiped(layout, sys, system, mapping);
    for z in &built.zfs_stale {
        // DECISION(stale-same-name-pool): an old exported pool on a target, with an imported pool's
        // name, is refused until --accept-empty. Alternative: only a note. Default, not asked.
        if opts.accept_empty.contains(&z.dev) || z.guid.is_empty() {
            continue;
        }
        let Some(d) = layout.disks.iter().find(|d| is_on(d, &z.dev)) else {
            // On LUKS, md or LVM: what is under it (review-today P-5).
            out.extend(stacked_stale_problem(fam, layout, sys, &wiped, z));
            continue;
        };
        // (The pool's other devices.)
        let twin = |o: &Disk| {
            let mut pool = built.zfs_stale.iter().filter(|x| x.guid == z.guid);
            o.name != d.name && pool.any(|x| is_on(o, &x.dev))
        };
        let (held, unread) = look_everywhere(fam, sys, (d, &z.dev), &wiped, twin, |x, _| {
            (x.kind == "zfs_member" && x.uuid.as_deref() == Some(z.guid.as_str())).then_some(())
        });
        let at = held.first().map(|(t, n, ())| (*t, format!("/dev/{n}")));
        let at = at.or_else(|| {
            let mut there = wiped.iter().filter(|(o, _)| !twin(o));
            there.find_map(|(_, t)| Some((*t, scanned(t, "zfs_member", &z.guid)?)))
        });
        let (dev, pool, guid, live) = (&z.dev, &z.pool, &z.guid, &z.live_guid);
        let Some((t, at)) = at else {
            let Some((t, why)) = unread else { continue };
            out.push(
                Problem::new(
                    ProblemCode::ZfsStalePool,
                    format!(
                        "{dev}: {why}, so it isn't known whether the exported ZFS pool {pool} (GUID {guid}) is still there; it is not the imported {pool} (GUID {live}) that the backup has: it wasn't imported when the dump was made, so no backup has it, and the restore would erase it (the partition stage wipes {}); copy off what can still be read of that disk, or restore onto another one, or give --accept-empty {dev} to restore with it erased",
                        t.path()
                    ),
                )
                .with("dev", dev.as_str())
                .with("target", t.b.name.as_str())
                .with("pool", pool.as_str())
                .with("guid", guid.as_str())
                .with("live_guid", live.as_str())
                .with("unread", why),
            );
            continue;
        };
        out.push(
            Problem::new(
                ProblemCode::ZfsStalePool,
                format!(
                    "{dev}: the exported ZFS pool {pool} (GUID {guid}) is on {at} right now, and it is not the imported {pool} (GUID {live}) that the backup has: it wasn't imported when the dump was made, so no backup has it, and the restore would erase it (the partition stage wipes {}); if it holds data, dump again on the system that the backup is of: that says how to have it in the next backup, under another name (`zpool import -N {guid} NEWNAME`), or restore onto another disk; if it is an old install's leftover, clear its labels (`zpool labelclear`) or give --accept-empty {dev} to restore with it erased",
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

/// The device of T on which the scan found what has the type TY and UUID (a
/// ZFS pool's label: its GUID): on illumos and NetBSD a partition's name
/// isn't one in /dev, nor NetBSD's name of a whole disk, and only the scan
/// has read it.
fn scanned(t: &TargetDisk, ty: &str, uuid: &str) -> Option<String> {
    all_scanned(t, ty, uuid).next().map(str::to_string)
}

/// The same, every such device of T.
fn all_scanned<'t>(t: &'t TargetDisk, ty: &str, uuid: &str) -> impl Iterator<Item = &'t str> {
    t.signatures.iter().filter_map(move |x| {
        let (name, rest) = x.split_once(": ")?;
        let id = rest.strip_prefix(ty)?.strip_prefix(" UUID=")?;
        let id = id.split(' ').next()?;
        id.eq_ignore_ascii_case(uuid).then_some(name)
    })
}

/// Whether NAME is a device's in LAYOUT: the kernel's, or a mapping's or an LV's own.
pub(super) fn is_device(layout: &Layout, name: &str) -> bool {
    let mut dms = layout.arr(&["storage", "dm_devices"]).iter();
    layout.device(name).is_some()
        || dms.any(|d| {
            let lv = d.get_str("name").and_then(|n| lv_name(layout, n));
            d.str_at(&["dm", "dm_name"]) == Some(name) || lv.as_deref() == Some(name)
        })
}

/// Whether DEV is in a raw volume, whose image the backup has.
pub(super) fn in_a_raw_volume(layout: &Layout, dev: &str) -> bool {
    in_an_image(layout, &raw_volumes(layout), dev, 0)
}

/// Whether DEV is one of LAYOUT's disks or partitions.
pub(crate) fn is_leaf(layout: &Layout, dev: &str) -> bool {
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
/// Assemble makes the array again with the source's data offset, and md
/// writes no more than parity, so a pool whose labels the stage leaves (a
/// data offset past 4 MiB, mdadm's for bigger members) is still there after
/// the restore.  Figures the dump lacks count as zeroed.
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
pub(crate) fn array_of_partition(layout: &Layout, dev: &str) -> Option<String> {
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

/// LA6's `zfs_stale_pool` for a stale pool whose device Z is no disk or
/// partition (ZFS on LUKS, on md; review-today P-5): refused when a
/// disk or partition under it whose wipe erases the pool (`erased_under`)
/// is on a target this run's partition stage wipes, not written by this
/// session's partition stage, and holds right now the container it held
/// when the dump was made (its LUKS header or md superblock: the same type
/// and UUID; an md member's creation time and a LUKS header's `format_id`
/// too, where both say, `same_container`).  What is inside a LUKS
/// container can't be read without its key, so the container stands for
/// the pool: an earlier restore's disk, which carries the source's LUKS
/// UUID too, is refused as well where the dump doesn't say which
/// luksFormat made it (dumps before `format_id`), and `--accept-empty DEV`
/// goes on.  Plain dm-crypt (no header to know it by) isn't something load
/// restores.  Refused as well where the container isn't found and its
/// place can't be read (`unread`, `held_now`).  WIPED: the targets this
/// run wipes (`wiped`).
fn stacked_stale_problem(
    fam: Option<Family>,
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&Disk, &TargetDisk)],
    z: &StalePool,
) -> Option<Problem> {
    let leaves = erased_under(layout, &z.dev, 0);
    let (leaf, t, place, ty, uuid) = held_now(fam, layout, sys, wiped, &leaves)?;
    let what = container_words(&ty);
    let (dev, pool, guid, live) = (&z.dev, &z.pool, &z.guid, &z.live_guid);
    let at = match place {
        Place::At(at, _) => at,
        Place::Unread(why) => {
            return Some(
                Problem::new(
                    ProblemCode::ZfsStalePool,
                    format!(
                        "{dev}: {why}, so it isn't known whether the {what} {leaf} (UUID {uuid}) is still there, with the exported ZFS pool {pool} (GUID {guid}) in it; it is not the imported {pool} (GUID {live}) that the backup has: it wasn't imported when the dump was made, so no backup has it, and the restore would erase it (the partition stage wipes {}, and with it that {what}); copy off what can still be read of that disk, or restore onto another one, or give --accept-empty {dev} to restore with it erased",
                        t.path()
                    ),
                )
                .with("dev", dev.as_str())
                .with("target", t.b.name.as_str())
                .with("pool", pool.as_str())
                .with("guid", guid.as_str())
                .with("live_guid", live.as_str())
                .with("container", ty.as_str())
                .with("unread", why),
            );
        }
    };
    Some(
        Problem::new(
            ProblemCode::ZfsStalePool,
            format!(
                "{dev}: the exported ZFS pool {pool} (GUID {guid}) is on {dev}, over the {what} {leaf} (UUID {uuid}), which is on {at} right now, and it is not the imported {pool} (GUID {live}) that the backup has: it wasn't imported when the dump was made, so no backup has it, and the restore would erase it (the partition stage wipes {}, and with it that {what}); if it holds data, open what it is on and dump again on the system that the backup is of: that says how to have it in the next backup, under another name (`zpool import -N {guid} NEWNAME`), or restore onto another disk; if it is an old install's leftover, clear its labels (`zpool labelclear`) or give --accept-empty {dev} to restore with it erased",
                t.path()
            ),
        )
        .with("dev", dev.as_str())
        .with("target", t.b.name.as_str())
        .with("pool", pool.as_str())
        .with("guid", guid.as_str())
        .with("live_guid", live.as_str())
        .with("container", ty.as_str())
        .with("container_at", at_name(&at)),
    )
}

impl Builder<'_> {
    /// Whether --accept-empty's DEV names a filesystem format makes anew
    /// that `only_copy` may refuse: it was mounted nowhere when the dump was
    /// made, or only in part, or another mount hid it, or it is an
    /// `extra_partition`, by any of `names_of`, as is one that is `unmarked`;
    /// or a container the dump found closed, an md array with
    /// `lost_md_partitions`, or a btrfs's seed device (load/seeds.rs).
    pub(crate) fn accepts_unbacked(&self, dev: &str) -> bool {
        let lost = |n: &str| {
            self.layout.content(n).is_some_and(|c| {
                let ty = s(c, "type").unwrap_or_default();
                let hidden = || {
                    (LEFT_EMPTY.contains(&ty.as_str()) || FILLED.contains(&ty.as_str()))
                        && refusable(self.layout, n)
                        && (self.is_hidden(n) || self.partly_mounted(n).is_some())
                };
                let lost = self.unbacked(n, c);
                lost.is_some_and(|(_, _, mounted)| !mounted)
                    || idle_left_empty(self.layout, n)
                    || self.lost_lv(n, c).is_some()
                    || hidden()
            })
        };
        let dms = self.layout.arr(&["storage", "dm_devices"]).iter();
        let mut dms = dms.filter_map(|d| d.get_str("name"));
        let named = |n: &str| {
            unmarked(self.layout, n) && names_of(self.layout, n).iter().any(|x| x == dev)
        };
        lost(dev)
            || dms.any(|n| named(n) && !self.is_raw_volume(n) && lost(n))
            || self.closed_container(dev)
            || !lost_md_partitions(self.layout, dev).is_empty()
            || self.accepts_beside(dev)
            || kept_pools(self.layout)
                .iter()
                .any(|x| x.made && x.names.iter().any(|n| n == dev))
            || super::seeds::is_seed(&self.layout.v, dev)
            || crate::other::geom::lost(&self.layout.v).iter().any(|(x, ..)| x.dev == dev)
            || crate::other::geom::unknown(&self.layout.v).iter().any(|(x, ..)| x.dev == dev)
            || super::zfslost::accepts(self.layout, dev)
    }

    /// The same of what is beside an own tree, and of what only udev has a name
    /// for on any system.
    fn accepts_beside(&self, dev: &str) -> bool {
        if super::steamos::of(&self.layout.v).is_some() {
            return false;
        }
        let own = own_tree(&self.layout.v).is_some();
        let apart = apart::all(self.layout);
        let made = |n: &str| {
            if !own {
                return false;
            }
            let ty = self.layout.content(n).and_then(|c| s(c, "type"));
            ty.is_some_and(|t| FILLED.contains(&t.as_str()) || LEFT_EMPTY.contains(&t.as_str()))
                && Unbacked::beside(self.layout, n).is_some()
        };
        let parts = self.layout.disks.iter().flat_map(|d| &d.parts);
        let over = ["md_arrays", "dm_devices"].into_iter();
        let over = over.flat_map(|k| self.layout.arr(&["storage", k]));
        let disks = self.layout.disks.iter().map(|d| d.name.as_str());
        let mut all = disks
            .chain(parts.map(|p| p.name.as_str()))
            .chain(over.filter_map(|d| d.get_str("name")));
        all.any(|n| {
            (apart.iter().any(|a| a.dev == n) || made(n))
                && names_of(self.layout, n).iter().any(|x| x == dev)
        })
    }

    /// Whether SRC, a disk, partition or md array load makes, holds a
    /// container the dump found closed, which assemble doesn't make and
    /// format makes nothing on: a LUKS container no crypt device was open
    /// on (crypto-1), or, on a disk or partition, a member of no md array
    /// the dump has (one that wasn't running; not a member removed or
    /// kicked out of an array the dump has running, by the array's UUID:
    /// a stale copy of what that array holds).  Not an LV's (`closed_lv_note`
    /// says that: vgcfgrestore puts the LV back where it was), nor a raw
    /// volume's (its bytes come back).
    pub(crate) fn closed_container(&self, src: &str) -> bool {
        let Some(ty) = self.layout.content(src).and_then(|c| s(c, "type")) else {
            return false;
        };
        let on = |sect: &str, crypt: bool| {
            self.layout
                .arr(&["storage", sect])
                .iter()
                .filter(|d| {
                    !crypt || d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt")
                })
                .filter_map(|d| s(d, "name"))
                .any(|n| self.sits_on(&n, src, 0))
        };
        let leaf = is_leaf(self.layout, src);
        let md = self
            .layout
            .device(src)
            .and_then(|d| d.at(&["md", "members"]))
            .is_some();
        let made = self.names.dev(src).is_some() && !self.is_raw_volume(src);
        made && match ty.as_str() {
            "crypto_LUKS" => (leaf || md) && !on("dm_devices", true),
            "linux_raid_member" => leaf && !on("md_arrays", false) && !array_runs(self.layout, src),
            _ => false,
        }
    }

    /// Pool NAME of label record P, which wasn't imported when the dump was
    /// made (WHY), nor was another of its name: a plan problem unless
    /// --accept-empty names one of its devices, then a note; a destroyed one
    /// too.  (One with something else on a device has no way through:
    /// `label_taken`.)  Nothing is made on its devices, so status's close check
    /// doesn't look for its label there (`Built::zfs_set_aside`).
    pub(crate) fn pool_not_imported(&mut self, p: &Value, name: &str, why: &str) {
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
        // DECISION(pool-not-imported): a ZFS pool that wasn't imported at the backup is refused
        // until --accept-empty. Alternative: only a note. User, 2026-12-25.
        if asked.is_empty() {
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
        }
        self.accepted.extend(asked);
        self.notes.push(format!(
            "--accept-empty: ZFS pool {name} (on {devs}) isn't made again: it wasn't imported when the dump was made, so no backup has what was in it, and whatever the target holds there is erased"
        ));
        for d in on {
            if !self.zfs_set_aside.contains(&d) {
                self.zfs_set_aside.push(d);
            }
        }
    }

    /// On an own-tree system, a plan problem for the used disks that hold
    /// none of the tree (`outside`): their files aren't in the backup, and a
    /// restore would erase their targets and leave them empty.
    /// `--leave-out-disk` leaves one out of the layout, and so out of this
    /// check; with it the raw volumes on it, whose images the backup has.
    /// And one for each of `kept_pools`, until `--accept-empty` names it; one
    /// that load can't make has load's own problem for that.
    pub(crate) fn other_disk_problems(&mut self) {
        let Some((os, tree)) = own_tree(&self.layout.v) else {
            return;
        };
        // DECISION(own-tree-pool): a ZFS pool on the disk of a system that is backed up as its own
        // tree is refused until --accept-empty. Alternative: make it again empty, with a note.
        // User, 2026-12-25.
        let kept = kept_pools(self.layout).into_iter().filter(|x| x.made);
        for Kept { text, names, .. } in kept {
            if names.iter().any(|n| self.opts.accept_empty.contains(n)) {
                self.notes
                    .push(format!("{text}: --accept-empty was given for it"));
                continue;
            }
            let text = format!(
                "{text}; load can't leave its disks out, as they have what the backup is of too: copy off what it holds, then give --accept-empty {} to restore with the pool made anew, empty",
                names[0]
            );
            self.coded(
                Problem::new(ProblemCode::DiskNotInBackup, text)
                    .with("disks", Vec::<String>::new())
                    .with("system", Vec::<String>::new())
                    .with("os", os)
                    .with("images", Value::Arr(Vec::new())),
            );
        }
        // No disk holds the tree: the dump's own problems say why (its
        // refusals); every filesystem gets the note below.
        let Some((others, system)) = other_disks(self.layout) else {
            return;
        };
        let out: Vec<String> = others.iter().map(|(n, _)| n.clone()).collect();
        // DECISION(data-disk-beside-own-tree): where the backup is the system's own tree, a second
        // disk stops the plan until --leave-out-disk (SteamOS: steamos.rs). Alternative: leave it
        // out by itself, with a note. User, 2026-12-03.
        let stuck = cant_leave_out(self.layout, &out, &system);
        let text = self.images_text(os, tree, &others, stuck.as_deref());
        let text = text.unwrap_or_else(|| {
            let what: Vec<&str> = others.iter().map(|(_, d)| d.as_str()).collect();
            let todo = stuck.clone().unwrap_or_else(|| {
                format!(
                    "to leave it out (no target, nothing erased or written there), give load --leave-out-disk {}; or dump again with --only-disk {}",
                    out.join(" --leave-out-disk "),
                    system.join(" --only-disk ")
                )
            });
            format!(
                "{os}: the dump has {} too, which holds nothing of the backup's tree: its files aren't in the backup ({tree}), so a restore would erase its target and leave it empty; {todo}",
                what.join("; ")
            )
        });
        // `disks`: what --leave-out-disk takes, one a disk (bko-rescue's
        // offer to leave them out, holt-json.md "Plan problems").
        // None where load leaves them all in: nothing to offer.
        let images = images_on(self.layout, &out);
        let out = if stuck.is_some() { Vec::new() } else { out };
        self.coded(
            Problem::new(ProblemCode::DiskNotInBackup, text)
                .with("disks", out)
                .with("system", system)
                .with("os", os)
                .with("images", images),
        );
    }

    /// What `disk_not_in_backup` says of OTHERS, disks that system OS's backup,
    /// TREE, has only images of (each one's name, and its description): those
    /// images, what would come back empty beside them, and what to do (STUCK:
    /// `cant_leave_out`'s).  None: the backup has no image of what is on them.
    pub(crate) fn images_text(
        &self,
        os: &str,
        tree: &str,
        others: &[(String, String)],
        stuck: Option<&str>,
    ) -> Option<String> {
        let names: Vec<String> = others.iter().map(|(n, _)| n.clone()).collect();
        let what: Vec<&str> = others.iter().map(|(_, d)| d.as_str()).collect();
        let (images, many) = raw_images_on(self.layout, &names)?;
        let that = if many { "those images" } else { "that image" };
        let (its, targets, disks) = if others.len() == 1 {
            ("its", "its target", "the disk")
        } else {
            ("their", "their targets", "the disks")
        };
        let mut lost = mounted_outside(self.layout, false);
        lost.retain(|x| self.layout.on_disks(&x.on[0], &names, 0));
        let lost: Vec<String> = lost.iter().map(|x| lost_text(self.layout, x)).collect();
        let empty = if lost.is_empty() {
            String::new()
        } else {
            format!(", and {}, would come back EMPTY", lost.join(", and "))
        };
        // (dump --only-disk refuses to leave out a volume group in use.)
        let todo = stuck.map_or_else(
            || {
                format!(
                    "to leave {disks} out (no target, nothing erased or written there, so not {that} either), give load --leave-out-disk {}",
                    names.join(" --leave-out-disk ")
                )
            },
            str::to_string,
        );
        Some(format!(
            "{os}: the dump has {} too, of which the backup has only the {images}: {its} files aren't in the backup ({tree}), so a restore would erase {targets} and write nothing back but {that}{empty}; {todo}",
            what.join("; ")
        ))
    }

    /// SRC, a filesystem C format makes, when no backup source has it:
    /// mounted nowhere when the dump was made (not an LV: that has
    /// `unmounted_lv_note`'s note), or, on an own-tree system, not in the
    /// tree.  Its devices (a btrfs's all), where it was mounted (with an LV
    /// among them, where any of them was: the mount table names only one)
    /// and whether it was.  None where the dump
    /// doesn't record what was mounted (`mounted_at`: Linux's dumps have
    /// it) or what a backup has (`backup_sources`; an older Linux dump without
    /// it goes by its mounts, but not beside an own tree; Sculpt's has
    /// neither), nor on `SteamOS`, which says it itself.
    fn unbacked(&self, src: &str, c: &Value) -> Option<(Vec<String>, Vec<String>, bool)> {
        let ty = s(c, "type").unwrap_or_default();
        if !FILLED.contains(&ty.as_str()) || super::steamos::of(&self.layout.v).is_some() {
            return None;
        }
        let d = self.layout.device(src)?;
        // Something sitting on it (bcache, a member whose array's data
        // starts at its start) is what holds the files, as the dump has it.
        // An ESP: the boot stage puts the boot loader back into it
        // (Proxmox's, TrueNAS's, a mirror's other ESPs are mounted nowhere
        // as a rule), but not into another system's beside an own tree, nor
        // the kernels into one that fstab has at /boot.
        let held = d
            .get("holders")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        let left_to_boot = is_esp(d) && !extra_esp(self.layout, src) && !at_boot(self.layout, src);
        if held || d.get("esp_image").is_some() || left_to_boot {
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
        let mut at = mounted_at(src)?;
        let v = &self.layout.v;
        let recorded = v
            .at(&["storage", "backup_sources"])
            .is_some_and(|b| b.as_array().is_some());
        let by_mounts =
            || !v.arr_at(&["storage", "mounts"]).is_empty() && covered::tree_of(v).is_none();
        if !recorded && !by_mounts() {
            return None;
        }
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
        if source_devices(self.layout).iter().any(|x| devs.contains(x)) {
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
        if !mounted && self.lv_name(src).is_some() {
            return None;
        }
        if self.on_lv(&devs) {
            at = devs
                .iter()
                .filter_map(|n| mounted_at(n))
                .flatten()
                .collect();
        }
        Some((devs, at, mounted))
    }

    /// The LV that SRC is, as VG/LV; None: it isn't one.
    pub(crate) fn lv_name(&self, src: &str) -> Option<String> {
        lv_name(self.layout, src)
    }

    /// SRC, if it is an LV with a filesystem C that load makes, or leaves empty,
    /// and that was mounted nowhere when the dump was made, or with a LUKS
    /// container or an md member that nothing was open on; not a Qubes volatile
    /// volume, a snapshot (its origin at another time), nor a layer of an LV.
    pub(crate) fn lost_lv(&self, src: &str, c: &Value) -> Option<Unbacked> {
        let ty = s(c, "type")?;
        let name = self.lv_name(src)?;
        let (vg, lv) = name.split_once('/')?;
        let layer = |n: &str| self.layout.device(n).and_then(|d| d.str_at(&["dm", "lv_layer"]));
        let snapshot = || self.layout.slaves(src).iter().any(|x| layer(x) == Some("cow"));
        // (A stale member of an array that the dump has is no only copy.)
        let shut = ["crypto_LUKS", "linux_raid_member"].contains(&ty.as_str())
            && !array_runs(self.layout, src)
            && !["dm_devices", "md_arrays"].iter().any(|k| {
                let mut on = self
                    .layout
                    .arr(&["storage", k])
                    .iter()
                    .filter_map(|d| s(d, "name"));
                on.any(|n| self.sits_on(&n, src, 0))
            });
        let is_one = (shut || FILLED.contains(&ty.as_str()) || LEFT_EMPTY.contains(&ty.as_str()))
            && unmarked(self.layout, src)
            && self.names.dev(src).is_some()
            && layer(src).is_none()
            && !snapshot()
            && !self.has_files(src, c)
            && !self.volatile(vg, lv);
        // DECISION(lvm-not-in-backup): a restore in place over a file system on a logical volume
        // that no backup has is refused until --accept-empty, and may be again after a restore.
        // Alternative: only a note. User, 2026-12-25.
        // DECISION(luks-on-lvm-not-in-backup): the same for a LUKS container or an md member on a
        // logical volume, and for what is in one: refuse, unless --accept-empty. Alternative: only
        // a note. User, 2026-12-28.
        is_one.then(|| {
            if !shut {
                let unread = "it was mounted nowhere when the dump was made (a running container's is mounted in the container alone)";
                return Unbacked::nowhere(self.layout, src, unread);
            }
            let open = match ty.as_str() {
                "crypto_LUKS" => "open it (cryptsetup open)",
                _ => "assemble its array (mdadm --assemble)",
            };
            // (Opened, one beside an own tree is in no backup either.)
            let way = own_tree(&self.layout.v).is_none();
            Unbacked {
                way: way.then(|| format!("{open} and mount it")),
                ..Unbacked::nowhere(self.layout, src, "it was closed when the dump was made")
            }
        })
    }

    /// Whether an LV is among DEVS, a filesystem's devices.
    fn on_lv(&self, devs: &[String]) -> bool {
        devs.iter().any(|n| self.lv_name(n).is_some())
    }

    /// Whether a `not_restored` note names one of DEVS already (a seed
    /// device's says what it comes back as, not whether its files do).
    pub(crate) fn said_unbacked(&self, devs: &[String]) -> bool {
        self.note_codes.iter().any(|n| {
            n.code == NoteCode::NotRestored
                && n.str_field("what") != Some(super::seeds::WHAT)
                && n.str_field("device")
                    .is_some_and(|d| devs.iter().any(|x| x == d))
        })
    }

    /// Whether a `not_restored` note is of SRC already.
    pub(crate) fn not_restored(&self, src: &str) -> bool {
        self.note_codes
            .iter()
            .any(|n| n.code == NoteCode::NotRestored && n.str_field("device") == Some(src))
    }

    /// A WARNING note, `not_restored`, for SRC (content C) when `unbacked`
    /// finds no backup source has it.  Format comes here for each device of
    /// a btrfs of several: a mounted one with an LV among them is said once,
    /// the others named.  Of an NTFS or exFAT format says it itself.
    pub(crate) fn unbacked_note(&mut self, src: &str, c: &Value) {
        if self.fam == Some(Family::FreeBsd) {
            self.bsd_unmounted_note(src);
            return;
        }
        self.unbacked.extend(self.partly_mounted(src));
        if s(c, "type").is_some_and(|t| LEFT_EMPTY.contains(&t.as_str())) {
            let idle = || idle_left_empty(self.layout, src);
            let lost = Unbacked::beside(self.layout, src);
            let lost = lost.or_else(|| idle().then(|| Unbacked::unmounted(self.layout, src)));
            self.unbacked.extend(lost);
            return;
        }
        let Some((devs, at, mounted)) = self.unbacked(src, c) else {
            return;
        };
        // One mounted over the tree's own place: the backup has its files
        // (load/covered.rs says so).
        if mounted && self.read_as_cover(&devs) {
            return;
        }
        let lost = if mounted {
            Unbacked::beside(self.layout, src)
        } else {
            Some(Unbacked::unmounted(self.layout, src))
        };
        if !self.unbacked.iter().any(|x| x.dev == src) {
            self.unbacked.extend(lost);
        }
        let once = mounted && self.on_lv(&devs);
        if once && self.said_unbacked(&devs) {
            return;
        }
        let name = |n: &str| self.lv_name(n).unwrap_or_else(|| n.to_string());
        let shown = name(src);
        let others: Vec<String> = devs[1..].iter().map(|n| name(n)).collect();
        let too = if once && !others.is_empty() {
            format!(" (on {} too)", others.join(", "))
        } else {
            String::new()
        };
        let c = super::reformat::dumped_content(self.layout, src).unwrap_or(c);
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
        // (Mounted, it would be in no backup of such a system either.)
        let own = own_tree(&self.layout.v);
        let (and, how) = match own {
            Some((os, tree)) => (
                format!("the backup of {os} is its own tree, {tree}"),
                "back it up another way",
            ),
            None => (
                String::new(),
                "mount it and back up again (or back it up another way)",
            ),
        };
        let (why, what) = match own {
            Some(_) if mounted => (
                format!(
                    "it was mounted at {} when the dump was made, but {and}",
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
                let and = own.map_or_else(String::new, |_| format!(", and {and}"));
                (
                    format!("it was mounted nowhere when the dump was made{line}{and}"),
                    "unmounted_fs",
                )
            }
        };
        let if_used = if extra_esp(self.layout, src) {
            "if another system starts from it"
        } else {
            "if it holds data"
        };
        let text = format!(
            "{shown}: WARNING: its {ty}{label}{too} is made anew, EMPTY: {why}, so no backup of files has what was on it, and whatever the target holds there is erased; {if_used}, {how} before restoring onto that disk"
        );
        let mut n = Note::new(NoteCode::NotRestored, text)
            .with("device", src)
            .with("what", what);
        if let Some((file, _)) = fstab.first() {
            n = n.with("mount", file.as_str());
        }
        self.coded_note(n);
    }

    /// SRC, if only directories of its filesystem were mounted when the dump was
    /// made (`covered::only_parts`), or it is a btrfs with subvolumes that were
    /// mounted nowhere (`covered::lost_subvolumes`); the dump warns of both.
    /// Their notes are load/unlisted.rs's and `btrfs`'s.
    fn partly_mounted(&self, src: &str) -> Option<Unbacked> {
        // (`only_copy_of` says it with what was hidden.)
        let (parts, subs) = (self.only_parts(src), self.lost_subvolumes(src));
        if parts.is_empty() && subs.is_empty() || self.is_hidden(src) {
            return None;
        }
        // (Of a btrfs the subvolume's line, not the first of its device.)
        let v = &self.dumped.v;
        let fstab = v.arr_at(&["storage", "fstab"]);
        let of_part = |l: &&Value| parts.iter().any(|e| covered::names(v, l, e));
        // (/ is mounted, so that a line of it is of no such one.)
        let of_sub = |l: &&Value| {
            s(l, "file").is_some_and(|f| f != "/")
                && s(l, "resolves_to").is_some_and(|dev| {
                    let opts = crate::mounts::unescape(&s(l, "options").unwrap_or_default());
                    dev == src && subs.contains(&covered::subvol_by(v, &dev, &opts))
                })
        };
        let line = fstab.iter().find(of_part);
        let line = line.or_else(|| fstab.iter().find(of_sub));
        let (mut why, mut ways) = (Vec::new(), Vec::new());
        // DECISION(partly-read-disk): a restore in place over a disk of which only a directory was
        // mounted at the backup is refused until --accept-empty. Alternative: only a note.
        // User, 2026-12-25.
        if !parts.is_empty() {
            why.push(format!(
                "it was mounted {} when the dump was made, and the files beside that nowhere",
                covered::parts_at(&parts)
            ));
            ways.push("mount it whole".to_string());
        }
        // DECISION(subvolume-not-in-backup): a restore in place over a btrfs with a subvolume that
        // was mounted nowhere: refuse, unless --accept-empty; not for a snapshot. Alternative: only
        // a note. User, 2026-12-28.
        if !subs.is_empty() {
            let (names, many) = covered::name_subvolumes(&subs);
            let was = if many { "were" } else { "was" };
            why.push(format!(
                "{names} {was} mounted nowhere when the dump was made"
            ));
            ways.push(format!("mount {}", covered::first_subvolumes(&subs)));
        }
        let what = match (parts.is_empty(), subs.len()) {
            (false, _) => "those",
            (true, 1) => "the files in it",
            (true, _) => "the files in them",
        };
        Some(Unbacked {
            dev: src.to_string(),
            mount: line.and_then(|l| s(l, "file")).unwrap_or_default(),
            lack: Lack::Part,
            why: format!("{}, so no backup of files has {what}", why.join(", and ")),
            copy: "their only copy",
            then: "erase them".to_string(),
            way: Some(ways.join(" and ")),
            accepted: "without them",
        })
    }
}
