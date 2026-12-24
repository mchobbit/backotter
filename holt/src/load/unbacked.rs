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
//!     list A item 8, A27's md and LUKS exclusions);
//!   - a container the dump found closed (a LUKS container no crypt device
//!     was open on, crypto-1; an md member of no running array), which load
//!     makes nothing on: a note (rawvol.rs `closed_lv_note`); where a target
//!     this run wipes holds it right now as the dump found it, or may hold
//!     it (its place can't be read), `only_copy` too (`closed_problems`);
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
//! ESPs); an fstab one that wasn't mounted is said by the dump, and one at
//! /boot, whose kernels nothing puts back, here too.  What bko-backup left
//! out has a question of its own (left_out.rs).

use super::codes::{Note, NoteCode, Problem, ProblemCode};
use super::commands::{Builder, Built};
use super::layout::{Disk, Layout};
use super::target::{Mapping, System, TargetDisk};
use super::{Options, Stage};
use crate::blockdev::BlockDev;
use crate::json::Value;
use crate::other::Family;
use crate::parttable::Table;
use crate::probe::Content;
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

/// The used disks that hold none of the backup's sources (name and
/// `describe`) and the names of those that hold some; None when there are
/// none of either.
fn other_disks(layout: &Layout) -> Option<(Vec<(String, String)>, Vec<String>)> {
    let devs = source_devices(layout);
    let mut others = Vec::new();
    let mut system = Vec::new();
    for d in layout.disks.iter().filter(|d| d.used) {
        if holds_no_source(layout, &devs, &d.name) {
            others.push((d.name.clone(), d.describe()));
        } else {
            system.push(d.name.clone());
        }
    }
    (!others.is_empty() && !system.is_empty()).then_some((others, system))
}

/// `dump`'s warning for the report V, whose backup is its system's own tree,
/// of the used disks none of it is on, for which load refuses it
/// (`other_disk_problems`), with the option that answers it
/// (`Sys::warn_refused`): none where load can't leave them out (one with a ZFS
/// pool's label, or with a part of what is on the system's disk too).
/// `SteamOS` says it itself.
pub(crate) fn dump_warning(v: &Value) -> Option<(String, Option<&'static str>)> {
    let (os, _) = own_tree(v)?;
    let layout = Layout::from_json(v.clone()).ok()?;
    let (others, system) = other_disks(&layout)?;
    let (names, what): (Vec<String>, Vec<String>) = others.into_iter().unzip();
    let accept = layout
        .leave_out_disks(&names)
        .problems
        .is_empty()
        .then_some("--leave-out-disk");
    let flag = accept.map_or_else(
        || ";".to_string(),
        |a| format!(" unless given {a} {}; or", names.join(&format!(" {a} "))),
    );
    let text = format!(
        "{os}: nothing of the backup's tree is on {}: its files aren't in the backup, and bko-holt load refuses this layout{flag} dump again with --only-disk {}",
        what.join("; "),
        system.join(" --only-disk ")
    );
    Some((text, accept))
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

/// Whether `HERE` (a probe of a target's device now) is filesystem C as the
/// dump found it, of type TY: not one an earlier restore made under the
/// same UUID (format gives the source's UUID, and an ext's hash seed, but
/// a new creation time).  An ext by its creation time (`mkfs_time`, when
/// both have one); else, an ext, XFS or btrfs whose space used is at least
/// what the dump saw.  With less than that it is an earlier restore's only
/// if it holds nothing (`as_made`, never a btrfs): the dump's own uses less
/// too once a file on it was deleted.  None: that, another type, or figures
/// missing, so it can't be told.
fn as_dumped(ty: &str, c: &Value, here: &Value) -> Option<bool> {
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64).filter(|&x| x != 0);
    if ty.starts_with("ext") {
        if let (Some(a), Some(b)) = (n(c, "mkfs_time"), n(here, "mkfs_time")) {
            return Some(a == b);
        }
    }
    let was = super::target::used_bytes(ty, c)?;
    if super::target::used_bytes(ty, here)? >= was {
        return Some(true);
    }
    as_made(ty, here).then_some(false)
}

/// Whether `HERE`, a filesystem of type TY, is known to hold no more than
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
    is: impl Fn(&Content) -> Option<T>,
) -> (Vec<(String, T)>, Option<String>) {
    let begins = d.parts.iter().find(|p| p.name == src);
    let begins = begins.map(|p| p.start_lba.saturating_mul(d.sector_size / 512));
    let there = |b: &BlockDev| begins.is_some() && b.start_sectors == begins;
    let own = t.parts.iter().find(|p| there(p));
    let (mut held, mut unread) = (Vec::new(), None);
    for b in std::iter::once(&t.b).chain(&t.parts) {
        let (found, why) = super::target::read_dev(sys, b, |f| crate::probe::probe_all(f));
        let found = found.unwrap_or_default();
        held.extend(found.iter().filter_map(&is).map(|x| (b.name.clone(), x)));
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

/// Whether DEV is source disk D or a partition of it.
fn is_on(d: &Disk, dev: &str) -> bool {
    d.name == dev || d.parts.iter().any(|p| p.name == dev)
}

/// Whether source disk O held C (a device's content) itself: a clone (by
/// its UUID, all there is to tell them apart by), another device of C's
/// btrfs or md array.
fn had(layout: &Layout, o: &Disk, c: &Value) -> bool {
    let id = |x: &Value| (s(x, "type"), s(x, "uuid"));
    let mut names = std::iter::once(&o.name).chain(o.parts.iter().map(|p| &p.name));
    names.any(|n| layout.content(n).is_some_and(|x| id(x) == id(c)))
}

/// The targets of MAPPING this run wipes, each with its source disk: not
/// those this session's partition stage wrote.
fn wiped<'a>(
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
    is: impl Fn(&Content) -> Option<T>,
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
/// LUKS header's `format_id`).  REMADE: load makes that container again
/// under the source's UUID, so an earlier restore's carries it too; then
/// the time is needed (not said: can't be told, false).
fn same_container(c: &Value, here: &Value, remade: bool) -> bool {
    let (Some(ty), Some(uuid)) = (s(c, "type"), s(c, "uuid")) else {
        return false;
    };
    if s(here, "type").as_deref() != Some(ty.as_str())
        || !s(here, "uuid").is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
    {
        return false;
    }
    let when = match ty.as_str() {
        "linux_raid_member" => "creation_time",
        "crypto_LUKS" => "format_id",
        _ => return !remade,
    };
    let at = |v: &Value| v.get(when).filter(|x| !x.is_null()).cloned();
    match (at(c), at(here)) {
        (Some(a), Some(b)) => a == b,
        _ => !remade,
    }
}

/// The disks and partitions whose content right now tells whether DEV's
/// container (an md array, a LUKS container's crypt device, or DEV itself
/// when it is a disk or partition) is the one the dump found, each by
/// `same_container`: an md array's members (an earlier restore's
/// `mdadm --create` gives them another creation time); a LUKS container's
/// device (luksFormat gives it another `format_id`), or the array it is
/// on.  None for a LUKS header the dump kept (luksHeaderRestore puts the
/// same header back, so an earlier restore's is not told apart from the
/// source's), nor through LVM or another device-mapper target
/// (vgcfgrestore puts the same metadata back).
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

/// Where `held_now` found a container: the target's device that holds it
/// (its node in /dev, or the name only the scan has, `scanned`), or why its
/// place there can't be read.
enum Place {
    At(String),
    Unread(String),
}

/// `Place::At`'s AT, a problem's `container_at`: the device's name.
fn at_name(at: &str) -> &str {
    at.strip_prefix("/dev/").unwrap_or(at)
}

/// Where one of LEAVES (source disks or partitions) holds its container
/// right now as the dump found it (`same_container`, REMADE), on a target
/// this run wipes (WIPED, `wiped`: the leaf's own disk's, or another source
/// disk's, `look_everywhere`): the leaf, the target disk, `Place::At` the
/// device, the container's type and UUID.  Where none does, the first leaf
/// whose place on its own disk's target can't be read, with nothing of the
/// container's type and UUID recognised there (`look_for`): `Place::Unread`,
/// why.  FAM: the system load runs on (None: Linux); off Linux also by what
/// the scan read (`scanned`), which doesn't say when a container was made,
/// so not where REMADE needs that.
fn held_now<'a>(
    fam: Option<Family>,
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&'a Disk, &'a TargetDisk)],
    leaves: &[String],
    remade: bool,
) -> Option<(String, &'a TargetDisk, Place, String, String)> {
    let mut unread = None;
    let found = leaves.iter().find_map(|leaf| {
        let c = layout.content(leaf)?;
        let (ty, uuid) = (s(c, "type")?, s(c, "uuid")?);
        let d = layout.disks.iter().find(|d| is_on(d, leaf))?;
        let twin = |o: &Disk| had(layout, o, c);
        let (held, why) = look_everywhere(fam, sys, (d, leaf), wiped, twin, |x| {
            let same = x
                .uuid
                .as_deref()
                .is_some_and(|u| u.eq_ignore_ascii_case(&uuid));
            (x.kind == ty && same).then(|| same_container(c, &x.to_json(), remade))
        });
        let at = held.iter().find(|(.., same)| *same);
        let at = at.map(|(t, n, _)| (*t, format!("/dev/{n}")));
        let at = at.or_else(|| {
            if fam.is_none() || remade || !held.is_empty() {
                return None;
            }
            // (Its own disk's target first, as `look_everywhere`.)
            let own = wiped.iter().filter(|(o, _)| o.name == d.name);
            let others = wiped.iter().filter(|(o, _)| o.name != d.name && !twin(o));
            let mut all = own.chain(others);
            all.find_map(|(_, t)| Some((*t, scanned(t, &ty, &uuid)?)))
        });
        let Some((t, at)) = at else {
            if let Some((t, why)) = why {
                unread.get_or_insert((leaf.clone(), t, Place::Unread(why), ty, uuid));
            }
            return None;
        };
        Some((leaf.clone(), t, Place::At(at), ty, uuid))
    });
    found.or(unread)
}

/// A container's type in words.
fn container_words(ty: &str) -> &'static str {
    match ty {
        "crypto_LUKS" => "LUKS container",
        "linux_raid_member" => "md array member",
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
/// source's data offset and --assume-clean, so what begins past that is
/// still there afterwards.  A figure the dump lacks counts as zeroed.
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

/// A plan problem, `only_copy`, for each filesystem format makes anew that
/// was mounted nowhere when the dump was made (BUILT's `unbacked`), when the
/// target this run wipes or formats holds it right now as the dump found
/// it: the source's own disk, restored in place or as another source disk's
/// target (`look_everywhere`), where it is the only copy (no backup of files
/// has it).  The restore would erase it and report success (audit r2stacks-3:
/// a data partition back with 0 of its files; a noauto /boot back without
/// its kernels, stopping at `grub>`).  Not where the target is blank or holds
/// something else (new disks, or the old one dead: the note says what comes
/// back empty), nor where this session's partition stage wrote the target,
/// nor on a run that wipes and formats nothing (a resume of later
/// stages).  `--accept-empty DEV` makes it anew empty all the same; the note
/// still says so.  Refused as well where that can't be told: the place it was
/// in can't be read (`unread`, why; `look_for`), or one of its type and UUID
/// is there and it doesn't show whether an earlier restore made it
/// (`undated`: `as_dumped`'s None; the user's decisions, 2026-12-22).
///
/// A filesystem on an md array or in a LUKS container (audit list A item
/// 8, A27's md and LUKS exclusions) by the container under it
/// (`marked_under`): refused where a target holds that container right now
/// as the dump found it, made at the same time (`same_container`; an
/// earlier restore's is made anew).  Not through LVM, nor in a LUKS
/// container whose header the dump kept, nor for a LUKS header from a dump
/// that doesn't say which luksFormat made it (`format_id`): the note alone.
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
    let mut out = Vec::new();
    if built.unbacked.is_empty() && built.closed.is_empty() {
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
    for src in &built.unbacked {
        if opts.accept_empty.contains(src) || super::left_out::is(layout, src) {
            continue;
        }
        let Some(c) = layout.content(src) else { continue };
        // The source disk it is on.
        let Some(d) = layout.disks.iter().find(|d| is_on(d, src)) else {
            out.extend(stacked_only_copy(layout, sys, &wiped, src, c));
            continue;
        };
        let ty = s(c, "type").unwrap_or_default();
        let uuid = s(c, "uuid").map(|u| u.to_ascii_lowercase());
        let twin = |o: &Disk| had(layout, o, c);
        // (Linux alone: only its dumps say what was mounted, `unbacked`.)
        let (held, unread) = look_everywhere(None, sys, (d, src), &wiped, twin, |x| {
            let same = x.kind == ty && uuid.is_some();
            let same = same && x.uuid.as_deref().map(str::to_ascii_lowercase) == uuid;
            same.then(|| as_dumped(&ty, c, &x.to_json()))
        });
        let at = |how: Option<bool>| {
            let (t, n, _) = held.iter().find(|(.., x)| *x == how)?;
            Some((*t, format!("/dev/{n}")))
        };
        let sure = at(Some(true));
        let undated = at(None).filter(|_| sure.is_none());
        let unread = unread.filter(|_| sure.is_none() && undated.is_none());
        let Some((t, _)) = sure.as_ref().or(undated.as_ref()).or(unread.as_ref()) else {
            continue;
        };
        let label = s(c, "label")
            .map(|l| format!(" \"{l}\""))
            .unwrap_or_default();
        let (line, mount) = fstab_line(layout, src);
        let path = t.path();
        let text = if let Some((_, at)) = &sure {
            format!(
                "{src}: its {ty}{label} is on {at} right now, as the dump found it, but it was mounted nowhere when the dump was made{line}, so no backup of files has what is on it: this is its only copy, and the restore would erase it and make it anew, EMPTY; mount it and back up again (or copy off what it holds) before restoring onto {path}, or give --accept-empty {src} to restore with it made anew empty"
            )
        } else if let Some((_, at)) = &undated {
            format!(
                "{src}: its {ty}{label} is on {at} right now, and it can't be told whether that is the one the dump found or one that an earlier restore made anew, empty; it was mounted nowhere when the dump was made{line}, so no backup of files has what was on it: this may be its only copy, and the restore would erase it and make it anew, EMPTY; mount it to see what it holds, and back up again (or copy that off) before restoring onto {path}, or give --accept-empty {src} to restore with it made anew empty"
            )
        } else {
            format!(
                "{src}: {}, so it isn't known whether its {ty}{label} is still on {path}; it was mounted nowhere when the dump was made{line}, so no backup of files has what was on it: this may be its only copy, and the restore would erase it and make it anew, EMPTY; copy off what can still be read of {path}, or restore onto another disk, or give --accept-empty {src} to restore with it made anew empty",
                unread.as_ref().map(|x| x.1.as_str()).unwrap_or_default()
            )
        };
        let mut p = Problem::new(ProblemCode::OnlyCopy, text)
            .with("dev", src.as_str())
            .with("target", t.b.name.as_str())
            .with("type", ty.as_str())
            .with("mount", mount.as_str());
        if undated.is_some() {
            p = p.with("undated", true);
        }
        if let Some((_, why)) = unread {
            p = p.with("unread", why);
        }
        out.push(p);
    }
    out
}

/// `only_copy_problems`' problem for SRC, a filesystem C that was mounted
/// nowhere when the dump was made, on an md array or in a LUKS container:
/// where a target of WIPED holds the container under it as the dump found
/// it (`marked_under`, `held_now`), or none does and its place can't be
/// read (`unread`).  Its fields as the plain one's, and the container's
/// type and where it is (`container`, `container_at`; not with `unread`),
/// as `zfs_stale_pool`'s.
fn stacked_only_copy(
    layout: &Layout,
    sys: &Sys,
    wiped: &[(&Disk, &TargetDisk)],
    src: &str,
    c: &Value,
) -> Option<Problem> {
    let leaves = marked_under(layout, src, 0);
    // (Linux alone, as `only_copy_problems`' `unbacked`.)
    let (leaf, t, place, cty, uuid) = held_now(None, layout, sys, wiped, &leaves, true)?;
    let ty = s(c, "type").unwrap_or_default();
    let label = s(c, "label")
        .map(|l| format!(" \"{l}\""))
        .unwrap_or_default();
    let what = container_words(&cty);
    let (line, mount) = fstab_line(layout, src);
    let path = t.path();
    let text = match &place {
        Place::At(at) => format!(
            "{src}: its {ty}{label} is on {src}, over the {what} {leaf} (UUID {uuid}), which is on {at} right now, as the dump found it, but it was mounted nowhere when the dump was made{line}, so no backup of files has what is on it: this is its only copy, and the restore would erase it and make it anew, EMPTY; mount it and back up again (or copy off what it holds) before restoring onto {path}, or give --accept-empty {src} to restore with it made anew empty"
        ),
        Place::Unread(why) => format!(
            "{src}: {why}, so it isn't known whether the {what} {leaf} (UUID {uuid}) under its {ty}{label} is still on {path}; it was mounted nowhere when the dump was made{line}, so no backup of files has what was on it: this may be its only copy, and the restore would erase it and make it anew, EMPTY; copy off what can still be read of {path}, or restore onto another disk, or give --accept-empty {src} to restore with it made anew empty"
        ),
    };
    let p = Problem::new(ProblemCode::OnlyCopy, text)
        .with("dev", src)
        .with("target", t.b.name.as_str())
        .with("type", ty.as_str())
        .with("mount", mount.as_str())
        .with("container", cty.as_str());
    Some(match place {
        Place::At(at) => p.with("container_at", at_name(&at)),
        Place::Unread(why) => p.with("unread", why),
    })
}

/// `only_copy_problems`' problems for the containers the dump found closed
/// (BUILT's `closed`), on a run whose partition stage wipes: where a target
/// of WIPED holds one right now as the dump found it, or none does and its
/// place can't be read (`held_now`, `unread`).  Not Linux's alone: a Linux
/// disk beside another system's own has its containers closed there.  FAM:
/// the system load runs on (None: Linux).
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
        let Some(c) = layout.content(src) else { continue };
        let ty = s(c, "type").unwrap_or_default();
        // On a disk or partition, itself; on an md array (a closed LUKS
        // container there), its members, where the stage zeroes the
        // array's start.
        let leaves = if is_leaf(layout, src) {
            vec![src.clone()]
        } else {
            let members = layout.slaves(src);
            if layout.device(src).and_then(|d| d.at(&["md", "members"])).is_none()
                || !md_front_zeroed(layout, &members)
            {
                continue;
            }
            marked_under(layout, src, 0)
        };
        let Some((leaf, t, place, cty, cuuid)) = held_now(fam, layout, sys, wiped, &leaves, false)
        else {
            continue;
        };
        let uuid = s(c, "uuid").unwrap_or_default();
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
                "open it (cryptsetup open) and mount what it holds",
            )
        } else {
            let name = s(c, "label")
                .map(|l| format!(" \"{l}\""))
                .unwrap_or_default();
            (
                format!("it is a member of an md array{name} (UUID {uuid}) that wasn't running when the dump was made"),
                "the md superblock",
                "assemble the array (mdadm --assemble) and mount what it holds",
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
        let path = t.path();
        let text = match &place {
            Place::At(at) => format!(
                "{src}: {what}, and {under} is on {at} right now, as the dump found it; the dump couldn't see inside it, so no backup of files has what is in it: this is its only copy, and the restore would erase it (load makes {src} anew with nothing on it, not even {gone}); {way}, then dump and back up again (or copy off what it holds) before restoring onto {path}, or give --accept-empty {src} to restore with it erased"
            ),
            Place::Unread(why) => format!(
                "{src}: {what}, and {why}, so it isn't known whether {under} is still on {path}; the dump couldn't see inside it, so no backup of files has what is in it: this may be its only copy, and the restore would erase it (load makes {src} anew with nothing on it, not even {gone}); copy off what can still be read of {path}, or restore onto another disk, or give --accept-empty {src} to restore with it erased"
            ),
        };
        let p = Problem::new(ProblemCode::OnlyCopy, text)
            .with("dev", src.as_str())
            .with("target", t.b.name.as_str())
            .with("type", ty.as_str())
            .with("mount", "")
            .with("container", cty.as_str());
        out.push(match place {
            Place::At(at) => p.with("container_at", at_name(&at)),
            Place::Unread(why) => p.with("unread", why),
        });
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
        let (held, unread) = look_everywhere(fam, sys, (d, &z.dev), &wiped, twin, |x| {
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

/// The device of T on which the scan found what has the type TY and UUID (a
/// ZFS pool's label: its GUID): on illumos and NetBSD a partition's name
/// isn't one in /dev, nor NetBSD's name of a whole disk, and only the scan
/// has read it.
fn scanned(t: &TargetDisk, ty: &str, uuid: &str) -> Option<String> {
    t.signatures.iter().find_map(|x| {
        let (name, rest) = x.split_once(": ")?;
        let id = rest.strip_prefix(ty)?.strip_prefix(" UUID=")?;
        let id = id.split(' ').next()?;
        id.eq_ignore_ascii_case(uuid).then(|| name.to_string())
    })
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
    let (leaf, t, place, ty, uuid) = held_now(fam, layout, sys, wiped, &leaves, false)?;
    let what = container_words(&ty);
    let (dev, pool, guid, live) = (&z.dev, &z.pool, &z.guid, &z.live_guid);
    let at = match place {
        Place::At(at) => at,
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
        .with("container_at", at_name(&at)),
    )
}

impl Builder<'_> {
    /// Whether --accept-empty's DEV names a filesystem format makes anew
    /// that was mounted nowhere when the dump was made, a container the dump
    /// found closed, or a btrfs's seed device (`only_copy`'s).
    pub(crate) fn accepts_unbacked(&self, dev: &str) -> bool {
        self.layout
            .content(dev)
            .is_some_and(|c| self.unbacked(dev, c).is_some_and(|(_, _, mounted)| !mounted))
            || self.closed_container(dev)
            || super::seeds::is_seed(&self.layout.v, dev)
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
        // A member whose array the dump has running all the same (by the
        // array's UUID) was removed from it or kicked out at assembly (a
        // degraded array): it holds a stale copy of what the running array
        // has, and the backup has that, so it isn't the only copy.
        let array_runs = || {
            let Some(u) = self
                .layout
                .content(src)
                .and_then(|c| s(c, "uuid"))
                .map(|u| crate::source::parse::norm_uuid(&u))
            else {
                return false;
            };
            self.layout
                .arr(&["storage", "md_arrays"])
                .iter()
                .filter_map(|a| a.at(&["md", "uuid"]).and_then(Value::as_str))
                .any(|a| crate::source::parse::norm_uuid(a) == u)
        };
        let made = self.names.dev(src).is_some() && !self.is_raw_volume(src);
        made && match ty.as_str() {
            "crypto_LUKS" => (leaf || md) && !on("dm_devices", true),
            "linux_raid_member" => leaf && !on("md_arrays", false) && !array_runs(),
            _ => false,
        }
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
        // No disk holds the tree: the dump's own problems say why (its
        // refusals); every filesystem gets the note below.
        let Some((others, system)) = other_disks(self.layout) else {
            return;
        };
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

    /// SRC, a filesystem C format makes (not an LV: `unmounted_lv_note`),
    /// when no backup source has it: mounted nowhere when the dump was made,
    /// or, on an own-tree system, not in the tree.  Its devices (a btrfs's
    /// all), where it was mounted and whether it was.  None where the dump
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
        // as a rule), but not the kernels of one fstab has at /boot.
        let held = d
            .get("holders")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        if held
            || d.at(&["dm", "target"]).and_then(Value::as_str) == Some("lvm")
            || d.get("esp_image").is_some()
            || (is_esp(d) && !at_boot(self.layout, src))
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
        let text = format!(
            "{src}: WARNING: its {ty}{label} is made anew, EMPTY: {why}, so no backup of files has what was on it, and whatever the target holds there is erased; if it holds data, mount it and back up again (or back it up another way) before restoring onto that disk"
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
