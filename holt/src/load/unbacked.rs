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
//!     copy), a plan problem, `only_copy`, unless `--accept-empty` names it
//!     (`only_copy_problems`, audit r2stacks-3).  So are, since 2026-12-24
//!     (the user's calls), one that was mounted but that another mount hid,
//!     or whose rest no backup has (its note is load/covered.rs's), and on
//!     KDE Linux, Tiny Hat and Ubuntu Core one on the system's own disk that
//!     isn't of its tree, mounted or not, whatever its type
//!     (`extra_partition`), in LUKS, on LVM or on md too, and what load makes
//!     nothing of there (apart.rs);
//!   - an exported ZFS pool under an imported pool's name but with another
//!     GUID (nothing restores it, commands.rs's WARNING note): where a
//!     target this run wipes holds its label right now, or, for a pool on
//!     LUKS or md, the container whose wipe erases it, a plan problem,
//!     `zfs_stale_pool`, unless `--accept-empty` names its device
//!     (`stale_pool_problems`, audit list A entry 6; review-today P-5);
//!   - on an own-tree system, a whole other disk none of the tree is on: a
//!     plan problem, as `SteamOS`'s (the user's call of 2026-12-03,
//!     docs/design/steamos.md), with `--leave-out-disk` to leave it
//!     untouched (`other_disk_problems`; layout.rs `leave_out_disks`).  So
//!     is one that the backup has only raw volumes' images of, where a
//!     filesystem beside them was mounted (the user's call of 2026-12-24;
//!     `outside`).
//!
//! `SteamOS` has its own of both (load/steamos.rs `steamos_layout_problems`).
//! An LV mounted nowhere has its own note (rawvol.rs `unmounted_lv_note`),
//! and beside an own tree the same refusal; a mounted one left out of an own
//! tree gets `unbacked_note`'s.  One that another mount hid, mounted but not
//! read, is load/covered.rs's.  An ESP is left to the boot stage, which puts
//! the boot loader back into it (an unmounted one is the rule on Proxmox,
//! `TrueNAS` and a mirror's other ESPs), but for another system's beside an own
//! tree (`extra_esp`); an fstab one that wasn't mounted is said by the dump.

use super::apart::{self, Apart, Holds};
use super::codes::{Note, NoteCode, Problem, ProblemCode};
use super::commands::{Builder, Built};
use super::layout::{Disk, Layout};
use super::target::{Mapping, System, TargetDisk};
use super::{Options, Stage};
use crate::blockdev::BlockDev;
use crate::bytes::ByteSource;
use crate::json::{Obj, Value};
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
fn tree_devices(layout: &Layout) -> Vec<String> {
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
///     LVM), where a filesystem beside them was mounted: it would come back
///     empty.  With nothing mounted there, what a backup of that disk can
///     have is in this one, and it is made.
///
/// Disks that can only be left out together (`Layout::tied_disks`) are named
/// together.  With one of the tree's own among them there is no way out, and
/// `Builder::unbacked_note` alone says what comes back empty.
pub(crate) fn outside(layout: &Layout) -> Vec<String> {
    let devs = source_devices(layout);
    let files = tree_devices(layout);
    let of_tree = |d: &str| !holds_no_source(layout, &files, d);
    let lost = mounted_outside(layout, false);
    let empty = |d: &str| {
        let d = [d.to_string()];
        holds_no_source(layout, &devs, &d[0])
            || lost.iter().any(|(on, _)| layout.on_disks(&on[0], &d, 0))
    };
    let used: Vec<&str> = layout
        .disks
        .iter()
        .filter(|d| d.used)
        .map(|d| d.name.as_str())
        .collect();
    // (A dump that refused has no disk with the tree.)
    let tree = used.iter().any(|d| of_tree(d));
    let refused = |d: &str| {
        let with = layout.tied_disks(d);
        tree && !with.iter().any(|x| of_tree(x)) && with.iter().any(|x| empty(x))
    };
    used.into_iter()
        .filter(|d| holds_no_source(layout, &devs, d) || refused(d))
        .map(str::to_string)
        .collect()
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

/// The filesystems that were mounted when an own-tree system's dump was made
/// but that no source of the backup is on: the devices of each (a btrfs's
/// all), and where it was mounted.  Not one that was read at the tree's own
/// place (load/covered.rs), or that is inside a raw volume's image; an ESP
/// only with ESPS (the module doc).
fn mounted_outside(layout: &Layout, esps: bool) -> Vec<(Vec<String>, Vec<String>)> {
    let v = &layout.v;
    let sources = source_devices(layout);
    let raw = raw_volumes(layout);
    let hidden = crate::covered::Hidden::of(v);
    let mut out: Vec<(Vec<String>, Vec<String>)> = Vec::new();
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
        match out.iter_mut().find(|(d, _)| d.contains(&devs[0])) {
            Some((_, all)) => all.push(at),
            None => out.push((devs, vec![at])),
        }
    }
    out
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
fn on_the_trees_disk(layout: &Layout, src: &str) -> bool {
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
fn names_of(layout: &Layout, src: &str) -> Vec<String> {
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
    if let Some((_, at)) = outside.find(|(on, _)| on.iter().any(|d| d == src)) {
        return Some(at);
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
fn becomes(layout: &Layout, src: &str) -> (&'static str, &'static str) {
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

/// What format makes and then fills from the backup: a filesystem it
/// records (`Builder::filesystems`), swap aside.
pub(crate) const FILLED: [&str; 11] = [
    "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "nilfs2", "jfs", "vfat", "msdos",
];

/// The filesystems whose partition format leaves empty: `BackOtter` makes
/// neither.
pub(crate) const LEFT_EMPTY: [&str; 2] = ["ntfs", "exfat"];

/// What `only_copy` says of a filesystem that a target holds: it is the one
/// that the dump found.
const FOUND: &str = ", as the dump found it";
/// It may be that one, or one that an earlier restore made in its place.
const UNSURE: &str = " (or one that a restore has made there since: it doesn't show which)";
/// The same, of the LUKS container that it is in: load makes that with the
/// source's UUID too.
const IN_LUKS: &str =
    ", in LUKS (or one that a restore has made there since: it doesn't show which)";
/// Of the LVM physical volume that it is on, whose UUID load gives it too.
const ON_LVM: &str = ", on LVM (or one that a restore has made there since: it doesn't show which)";
/// Of the md array that it is on: a member says when that was made, but for one
/// in a dump that was made without root.
const ON_MD: &str = ", on the md array that the dump found";
const ON_SOME_MD: &str =
    ", on md (or one that a restore has made there since: it doesn't show which)";
/// It is a FAT beside an own tree, where a restore puts nothing.
const WITH_FILES: &str = ", with files on it";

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
///   - what a filesystem beside an own tree is in or on: a member of an md
///     array by the time that was made, a LUKS container and an LVM physical
///     volume by nothing;
///   - FAT: nothing, but one that load made beside an own tree has no files.
///
/// Where that can't tell, it is taken for C, and the text says so.  Of one
/// that was mounted nowhere, only an ext, XFS or btrfs: the note alone says
/// the others.  (Not so of one beside an own tree: `only_copy_problems`.)
fn as_dumped(
    ty: &str,
    lack: Lack,
    c: &Value,
    here: &Value,
    dev: &dyn ByteSource,
) -> Option<&'static str> {
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64);
    let both = |k: &str| (n(c, k), n(here, k));
    let used = |v: &Value| super::target::used_bytes(ty, v);
    let less = matches!((used(c), used(here)), (Some(was), Some(is)) if is < was);
    match ty {
        "ext2" | "ext3" | "ext4" => match both("mkfs_time") {
            (Some(was), Some(is)) => (was == is).then_some(FOUND),
            _ => Some(UNSURE),
        },
        "xfs" => match both("mkfs_time") {
            (Some(was), Some(is)) if was == is => Some(FOUND),
            // (A new one's three inodes: the root, and two for real time.)
            (Some(_), Some(_)) if in_use(here) == Some(3) => None,
            _ if less && in_use(here) == Some(3) => None,
            _ => Some(UNSURE),
        },
        "btrfs" => match both("generation") {
            (Some(was), Some(is)) if is < was => None,
            (Some(YOUNG..), Some(_)) => Some(FOUND),
            _ => Some(UNSURE),
        },
        _ if lack == Lack::Unmounted => None,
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
        "f2fs" | "nilfs2" | "jfs" => Some(UNSURE),
        "crypto_LUKS" => Some(IN_LUKS),
        "LVM2_member" => Some(ON_LVM),
        "linux_raid_member" => match both("creation_time") {
            (Some(was), Some(is)) => (was == is).then_some(ON_MD),
            _ => Some(ON_SOME_MD),
        },
        _ => None,
    }
}

/// How many inodes the XFS of probe V has in use.
fn in_use(v: &Value) -> Option<u64> {
    let n = |k: &str| v.get(k).and_then(Value::as_u64);
    n("inodes")?.checked_sub(n("free_inodes")?)
}

/// The device of target T (the disk itself or one of its partitions) that
/// holds right now what is filesystem C (`as_dumped`), missing from the backup
/// as LACK says, and what to say of that: same type, same UUID.  None where
/// nothing does, or nothing can be read.
fn holding(sys: &Sys, t: &TargetDisk, c: &Value, lack: Lack) -> Option<(String, &'static str)> {
    let ty = s(c, "type")?;
    let uuid = s(c, "uuid")?.to_ascii_lowercase();
    std::iter::once(&t.b).chain(t.parts.iter()).find_map(|b| {
        let path = b.dev_path();
        let f = sys.open_dev(&path)?;
        let is = crate::probe::probe_all(&f).into_iter().find_map(|x| {
            let of_it = x.kind == ty
                && x.uuid.as_deref().map(str::to_ascii_lowercase).as_deref() == Some(uuid.as_str());
            of_it.then(|| as_dumped(&ty, lack, c, &x.to_json(), &f))?
        })?;
        Some((path, is))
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
    /// It isn't of the system's own tree, which is all that a backup of that
    /// system ever has.
    OwnTree,
}

impl Lack {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unmounted => "unmounted",
            Self::Hidden => "hidden",
            Self::HiddenPart => "hidden_part",
            Self::OwnTree => "own_tree",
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
    /// Within a sentence: why they are in no backup, and what the restore
    /// would do to them.
    pub why: String,
    /// Within a sentence: what to do for the next backup to have them; None:
    /// there is no simple way.
    pub way: Option<String>,
    /// How `--accept-empty` DEV has it restored.
    pub accepted: &'static str,
}

impl Unbacked {
    /// A of LAYOUT, which load leaves empty (load/apart.rs).
    pub(crate) fn apart(layout: &Layout, a: &Apart) -> Self {
        if a.at.is_empty() {
            Self::nowhere(layout, &a.dev, a.holds.unread())
        } else {
            Self::extra(layout, &a.dev, &a.at)
        }
    }

    /// SRC of LAYOUT, mounted nowhere when the dump was made.
    fn unmounted(layout: &Layout, src: &str) -> Self {
        Self::nowhere(layout, src, "it was mounted nowhere when the dump was made")
    }

    /// SRC of LAYOUT, which nothing had read when the dump was made, as UNREAD
    /// says.
    fn nowhere(layout: &Layout, src: &str, unread: &str) -> Self {
        let mut fstab = layout.arr(&["storage", "fstab"]).iter();
        let line = fstab
            .find(|e| s(e, "resolves_to").as_deref() == Some(src))
            .and_then(|e| Some((s(e, "file")?, s(e, "options").unwrap_or_default())));
        let (then, accepted) = becomes(layout, src);
        let (line, mount) = match line {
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
        // (Mounted, one beside an own tree is in no backup either: `extra`.)
        let tree = own_tree(&layout.v);
        let and = tree.map_or_else(String::new, |(os, tree)| {
            format!(", and the backup of {os} is its own tree, {tree}")
        });
        Self {
            dev: src.to_string(),
            mount,
            lack: Lack::Unmounted,
            why: format!(
                "{unread}{line}{and}, so no backup of files has what is on it: this is its only copy, and the restore would {then}"
            ),
            way: tree.is_none().then(|| "mount it".to_string()),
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
                "the backup of {os} is its own tree, {tree}, so no backup of files has what is on it, though it was mounted at {} when the dump was made: this is its only copy, and the restore would {then}",
                at.join(", ")
            ),
            way: None,
            accepted,
        }
    }

    /// SRC of LAYOUT, if it is an `extra_partition`.
    pub(super) fn beside(layout: &Layout, src: &str) -> Option<Self> {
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

/// A plan problem, `only_copy`, for each filesystem format makes anew whose
/// files are in no backup, or not all (BUILT's `unbacked`: mounted nowhere
/// when the dump was made, hidden by another mount, or outside the system's
/// own tree), when the target this run wipes or formats holds it right now
/// as the dump found it: the source's own disk, restored in place, where it
/// is the only copy (no backup of files has it).  The restore would erase
/// it and report
/// success (audit r2stacks-3: a data partition back with 0 of its files; a
/// noauto /boot back without its kernels, stopping at `grub>`).  Not where
/// the target is blank or holds something else (new disks, or the old one
/// dead: the note says what comes back empty), nor where this session's
/// partition stage wrote the target, nor on a run that wipes and formats
/// nothing (a resume of later stages).  `--accept-empty DEV` makes it
/// anew empty all the same; the note still says so.
pub(crate) fn only_copy_problems(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
    built: &Built,
) -> Vec<Problem> {
    let mut out = Vec::new();
    let wipes = super::target::partition_runs(layout, opts, system, sys, mapping);
    if built.unbacked.is_empty() || !(wipes || opts.only == Some(Stage::Format)) {
        return out;
    }
    let apart = apart::all(layout);
    for x in &built.unbacked {
        let src = &x.dev;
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
        // (Beside an own tree nothing is put back, mounted or not.)
        let beside = beside_the_tree(layout, src);
        let lack = match x.lack {
            Lack::Unmounted if beside => Lack::OwnTree,
            lack => lack,
        };
        // In LUKS there, on LVM or on md, that is what a target shows.
        let on = if beside {
            under(layout, src)
        } else {
            vec![src.clone()]
        };
        let found = on.iter().find_map(|on| {
            // The source disk it is on, and that disk's target.
            let d = disk_of(layout, on)?;
            let t = mapping.target_of(&d.name).and_then(|n| system.disk(n))?;
            if super::target::load_wrote(layout, d, t, sys) {
                return None;
            }
            let shows = if on == src { c } else { layout.content(on) };
            let part = d.parts.iter().find(|p| p.name == *src);
            let (at, is) = match (holds, part) {
                (Some(holds), Some(part)) => {
                    let known = !matches!(holds, Holds::Unknown(_));
                    let at = apart::found(sys, t, d, part, holds)?;
                    (at, if known { FOUND } else { "" })
                }
                _ => holding(sys, t, shows?, lack)?,
            };
            Some((t, at, is))
        });
        let Some((t, at, is)) = found else {
            continue;
        };
        let dev = lv_name(layout, src).unwrap_or_else(|| src.clone());
        let label = c
            .and_then(|c| s(c, "label"))
            .map(|l| format!(" \"{l}\""))
            .unwrap_or_default();
        let is_on = match holds {
            Some(h) => h.on(&at, is),
            None => format!("its {ty}{label} is on {at} right now{is}"),
        };
        let (on, accepted) = (t.path(), x.accepted);
        let then = match x.lack {
            Lack::Unmounted => " and",
            _ => ", then dump and",
        };
        let todo = match &x.way {
            Some(way) => format!(
                "{way}{then} back up again (or copy off what it holds) before restoring onto {on}, or give --accept-empty {dev} to restore {accepted}"
            ),
            // (A new backup hasn't it either, so that it is refused again.)
            None => format!(
                "back it up another way (or copy off what it holds), then give --accept-empty {dev} to restore onto {on} {accepted}"
            ),
        };
        out.push(
            Problem::new(
                ProblemCode::OnlyCopy,
                format!("{dev}: {is_on}, but {}; {todo}", x.why),
            )
            .with("dev", dev.as_str())
            .with("target", t.b.name.as_str())
            .with("type", ty.as_str())
            .with("mount", x.mount.as_str())
            .with("why", x.lack.as_str())
            .with("way", x.way.clone()),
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

/// Whether DEV is one of LAYOUT's disks or partitions.
fn is_leaf(layout: &Layout, dev: &str) -> bool {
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
fn array_of_partition(layout: &Layout, dev: &str) -> Option<String> {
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
        .with("container_at", at_name.as_str()),
    )
}

impl Builder<'_> {
    /// Whether --accept-empty's DEV names a filesystem format makes anew
    /// that `only_copy` may refuse: it was mounted nowhere when the dump was
    /// made, or another mount hid it, or it is an `extra_partition`, by any of
    /// `names_of`.
    pub(crate) fn accepts_unbacked(&self, dev: &str) -> bool {
        self.layout.content(dev).is_some_and(|c| {
            let ty = s(c, "type").unwrap_or_default();
            let hidden = || {
                (LEFT_EMPTY.contains(&ty.as_str()) || FILLED.contains(&ty.as_str()))
                    && disk_of(self.layout, dev).is_some()
                    && self.is_hidden(dev)
            };
            let lost = self.unbacked(dev, c);
            lost.is_some_and(|(_, _, mounted)| !mounted) || hidden()
        }) || self.accepts_beside(dev)
    }

    /// The same of what is beside an own tree.
    fn accepts_beside(&self, dev: &str) -> bool {
        if own_tree(&self.layout.v).is_none() {
            return false;
        }
        let apart = apart::all(self.layout);
        let made = |n: &str| {
            let ty = self.layout.content(n).and_then(|c| s(c, "type"));
            ty.is_some_and(|t| FILLED.contains(&t.as_str()) || LEFT_EMPTY.contains(&t.as_str()))
                && extra_partition(self.layout, n).is_some()
        };
        let parts = self.layout.disks.iter().flat_map(|d| &d.parts);
        let over = ["md_arrays", "dm_devices"].into_iter();
        let over = over.flat_map(|k| self.layout.arr(&["storage", k]));
        let mut all = parts
            .map(|p| p.name.as_str())
            .chain(over.filter_map(|d| d.get_str("name")));
        all.any(|n| {
            (apart.iter().any(|a| a.dev == n) || made(n))
                && names_of(self.layout, n).iter().any(|x| x == dev)
        })
    }

    /// On an own-tree system, a plan problem for the used disks that hold
    /// none of the tree (`outside`): their files aren't in the backup, and a
    /// restore would erase their targets and leave them empty.
    /// `--leave-out-disk` leaves one out of the layout, and so out of this
    /// check; with it the raw volumes on it, whose images the backup has.
    pub(crate) fn other_disk_problems(&mut self) {
        let Some((os, tree)) = own_tree(&self.layout.v) else {
            return;
        };
        let out = outside(self.layout);
        let mut others = Vec::new();
        let mut system = Vec::new();
        for d in self.layout.disks.iter().filter(|d| d.used) {
            if out.contains(&d.name) {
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
        let text = self.images_text(os, tree, &others).unwrap_or_else(|| {
            let what: Vec<&str> = others.iter().map(|(_, d)| d.as_str()).collect();
            format!(
                "{os}: the dump has {} too, which holds nothing of the backup's tree: its files aren't in the backup ({tree}), so a restore would erase its target and leave it empty; to leave it out (no target, nothing erased or written there), give load --leave-out-disk {}; or dump again with --only-disk {}",
                what.join("; "),
                out.join(" --leave-out-disk "),
                system.join(" --only-disk ")
            )
        });
        // `disks`: what --leave-out-disk takes, one a disk (bko-rescue's
        // offer to leave them out, holt-json.md "Plan problems").
        let images = images_on(self.layout, &out);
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
    /// images, and what would come back empty beside them.  None: the backup
    /// has no image of what is on them.
    pub(crate) fn images_text(
        &self,
        os: &str,
        tree: &str,
        others: &[(String, String)],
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
        lost.retain(|(on, _)| self.layout.on_disks(&on[0], &names, 0));
        let lost: Vec<String> = lost
            .iter()
            .map(|(on, at)| self.lost_mount(on, at))
            .collect();
        let empty = if lost.is_empty() {
            String::new()
        } else {
            format!(", and {}, would come back EMPTY", lost.join(", and "))
        };
        // (dump --only-disk refuses to leave out a volume group in use.)
        Some(format!(
            "{os}: the dump has {} too, of which the backup has only the {images}: {its} files aren't in the backup ({tree}), so a restore would erase {targets} and write nothing back but {that}{empty}; to leave {disks} out (no target, nothing erased or written there, so not {that} either), give load --leave-out-disk {}",
            what.join("; "),
            names.join(" --leave-out-disk ")
        ))
    }

    /// The filesystem on the devices ON that was mounted at each of AT
    /// (`mounted_outside`), within a sentence.
    fn lost_mount(&self, on: &[String], at: &[String]) -> String {
        let c = self.layout.content(&on[0]);
        let of = |k: &str| c.and_then(|c| s(c, k));
        let ty = of("type").unwrap_or_else(|| "filesystem".into());
        let label = of("label").map(|l| format!(" \"{l}\"")).unwrap_or_default();
        let on = on
            .iter()
            .map(|d| self.lv_name(d).unwrap_or_else(|| d.clone()));
        let on: Vec<String> = on.collect();
        format!(
            "the {ty}{label} on {}, which was mounted at {}",
            on.join(" and "),
            at.join(", ")
        )
    }

    /// SRC, a filesystem C format makes, when no backup source has it:
    /// mounted nowhere when the dump was made (not an LV: that has
    /// `unmounted_lv_note`'s note), or, on an own-tree system, not in the
    /// tree.  Its devices (a btrfs's all), where it was mounted (with an LV
    /// among them, where any of them was: the mount table names only one)
    /// and whether it was.  None where the dump
    /// doesn't record what was mounted (`mounted_at`: Linux's dumps have
    /// it) or what a backup has (`backup_sources`: Sculpt's has none), nor
    /// on `SteamOS`, which says it itself.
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
        // as a rule), but not into another system's beside an own tree.
        let held = d
            .get("holders")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        let left_to_boot = is_esp(d) && !extra_esp(self.layout, src);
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

    /// Whether an LV is among DEVS, a filesystem's devices.
    fn on_lv(&self, devs: &[String]) -> bool {
        devs.iter().any(|n| self.lv_name(n).is_some())
    }

    /// Whether a `not_restored` note names one of DEVS already.
    pub(crate) fn said_unbacked(&self, devs: &[String]) -> bool {
        self.note_codes.iter().any(|n| {
            n.code == NoteCode::NotRestored
                && n.str_field("device")
                    .is_some_and(|d| devs.iter().any(|x| x == d))
        })
    }

    /// A WARNING note, `not_restored`, for SRC (content C) when `unbacked`
    /// finds no backup source has it.  Format comes here for each device of
    /// a btrfs of several: a mounted one with an LV among them is said once,
    /// the others named.  Of an NTFS or exFAT format says it itself.
    pub(crate) fn unbacked_note(&mut self, src: &str, c: &Value) {
        if s(c, "type").is_some_and(|t| LEFT_EMPTY.contains(&t.as_str())) {
            self.unbacked.extend(Unbacked::beside(self.layout, src));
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
}
