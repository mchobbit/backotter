//! What load makes nothing of beside an own tree: a partition of the user's
//! own on the system's disk of KDE Linux, Tiny Hat, Ubuntu Core or `SteamOS`
//! that holds what no probe knows (`BitLocker`, `ReiserFS`, HFS+), a LUKS
//! container that wasn't open, a member of an md array that wasn't running, or
//! a filesystem of another system (UFS, erofs).  A restore leaves its
//! partition empty, and no backup of such a system ever has what is on it.  On
//! an LV or an md array there, which load puts back where it was, what is left
//! of it isn't cleared; and an md array comes back without its partitions.  So
//! is what was mounted on a data disk whose volume group is on the
//! system's disk too (`unbacked::on_a_tied_disk`).
//! `dump` warns of each, and `load` notes it; where the target of a restore
//! holds it right now, load refuses the plan (load/unbacked.rs
//! `only_copy_problems`) unless `--accept-empty` names it, but for `SteamOS`'s
//! (the user's calls of 2026-12-24).  A filesystem of a type that load can't
//! make refuses the plan as on any other system, whatever the target holds;
//! `--accept-empty` lets it through too, on `SteamOS` nothing does.
//!
//! What no probe knows has no `content` in the dump, and neither has a blank
//! partition, so the dump says which it is (`unrecognised`).  A target load
//! looks at itself, as a dump older than that doesn't say it: what an earlier
//! restore made there is blank, as the partition stage clears it.
//!
//! On any other system the same goes for what udev has a name for and no probe
//! knows, where nothing had it in use (`by_name`): only what is named, as a
//! partition may well hold what is no one's (a boot loader's code).
//!
//! Nothing is said of a partition that is there for something else (`quiet`),
//! as long as neither a probe nor udev knows better, or that is the system's
//! own.

use super::codes::{Note, NoteCode, Problem, ProblemCode};
use super::commands::{Builder, ZERO_HEAD, ZERO_TAIL};
use super::layout::{Disk, Layout, Part};
use super::target::TargetDisk;
use super::unbacked::{self, FILLED, LEFT_EMPTY, Unbacked};
use crate::bytes::ByteSource;
use crate::json::{Obj, Value};
use crate::mounts::FstabEntry;
use crate::other::Family;
use crate::parttable::Table;
use crate::sys::Sys;

/// What such a partition holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Holds {
    /// What no probe knows, and the name udev or its mount has for it.
    Unknown(Option<String>),
    /// A LUKS container that wasn't open.
    Luks,
    /// A member of an md array that wasn't running.
    Md,
    /// Something of this type, which load doesn't make on Linux.
    Other(String),
    /// A partition table, on an md array (or in LUKS), with more than swap on
    /// its partitions: load makes none there.
    Table,
}

impl Holds {
    /// Its type as `only_copy` has it: empty where it has no name.
    pub(crate) fn kind(&self) -> &str {
        match self {
            Self::Unknown(name) => name.as_deref().unwrap_or_default(),
            Self::Luks => "crypto_LUKS",
            Self::Md => "linux_raid_member",
            Self::Other(ty) => ty,
            Self::Table => "",
        }
    }

    /// It, within a sentence.
    fn named(&self) -> String {
        match self {
            Self::Unknown(None) => "something that bko-holt doesn't recognise".into(),
            Self::Luks => "a LUKS container".into(),
            Self::Md => "a member of an md array".into(),
            Self::Table => "a partition table".into(),
            Self::Unknown(Some(name)) | Self::Other(name) => name.clone(),
        }
    }

    /// It is on AT, a device of a target, right now, with what IS says of it:
    /// within a sentence.
    pub(crate) fn on(&self, at: &str, is: &str) -> String {
        match self {
            // (Not looked for there by its name.)
            Self::Unknown(name) => {
                let by = name.as_ref().map(|n| format!(" ({n}, by the dump)"));
                let by = by.unwrap_or_default();
                format!("something that bko-holt doesn't recognise{by} is on {at} right now{is}")
            }
            Self::Luks => format!("its LUKS container is on {at} right now{is}"),
            Self::Md => format!("its member of an md array is on {at} right now{is}"),
            Self::Other(ty) => format!("its {ty} is on {at} right now{is}"),
            Self::Table => format!("its partition table is on {at} right now{is}"),
        }
    }

    /// It, on a target where it can't be looked for: within a sentence.
    pub(crate) fn its(&self) -> String {
        match self {
            Self::Unknown(_) => "what bko-holt doesn't recognise there".into(),
            Self::Luks => "its LUKS container".into(),
            Self::Md => "its member of an md array".into(),
            Self::Other(ty) => format!("its {ty}"),
            Self::Table => "its partition table".into(),
        }
    }

    /// Why nothing had read it when the dump was made, though no mount says
    /// so: within a sentence on it.
    pub(crate) fn unread(&self) -> &'static str {
        match self {
            Self::Unknown(_) | Self::Other(_) => "it was mounted nowhere when the dump was made",
            Self::Luks => "it wasn't open when the dump was made",
            Self::Md => "its array wasn't running when the dump was made",
            Self::Table => "bko-holt load makes no partitions on it",
        }
    }
}

/// Such a partition, or what is in LUKS, on LVM or on md there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Apart {
    /// Its source name.
    pub(crate) dev: String,
    pub(crate) holds: Holds,
    /// Where it was mounted when the dump was made; empty: nowhere.
    pub(crate) at: Vec<String>,
    /// The dump saw something on it.  (One that has no `unrecognised` may be
    /// blank, or of an older dump.)
    pub(crate) seen: bool,
}

/// Whether partition type TY (GPT's, or MBR's as "0x82") is one with nothing
/// of the user's to lose, as long as nothing tells what else is there: BIOS
/// boot, `PReP`, Microsoft's and Linux's reserved, swap, and the hashes and
/// signatures of a verity partition.
fn quiet(ty: &str) -> bool {
    const TYPES: [&str; 7] = [
        crate::parttable::BIOS_BOOT,
        "9e1a2d38-c612-4316-aa26-8b49521e5a8b",
        "e3c9e316-0b5c-4db8-817d-f92df00215ae",
        "8da63339-0007-60c0-c436-083ac8230908",
        "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
        "0x82",
        "0x41",
    ];
    let ty = ty.to_ascii_lowercase();
    let of = |name: &str, arch: &str| crate::sysupdate::dps_type(name, arch);
    TYPES.contains(&ty.as_str())
        || ["x86-64", "arm64"].iter().any(|arch| {
            [
                "root-verity",
                "root-verity-sig",
                "usr-verity",
                "usr-verity-sig",
            ]
            .iter()
            .any(|name| of(name, arch).as_deref() == Some(ty.as_str()))
        })
}

/// Whether TY, udev's name for what no probe knows, is something with no files,
/// or empty.
pub(crate) fn no_files(ty: &str) -> bool {
    matches!(ty, "" | "swap" | "swsuspend" | "DM_verity_hash")
}

/// Whether crypttab opens N, a LUKS container, for swap: by its `swap` option,
/// or for a swap line of fstab's, by the name it opens it under or, on a
/// partition of a QUIET type, a tag that nothing had while it was closed.
fn for_swap(layout: &Layout, n: &str, quiet: bool) -> bool {
    let tag = |spec: &str| spec.contains('=') || spec.starts_with("/dev/disk/by-");
    let mut tab = layout.arr(&["storage", "crypttab"]).iter();
    tab.any(|e| {
        let at = format!("/dev/mapper/{}", e.get_str("name").unwrap_or_default());
        let line = |f: &Value| {
            let spec = f.get_str("spec").unwrap_or_default();
            f.get_str("type") == Some("swap")
                && (spec == at || (quiet && f.get_str("resolves_to").is_none() && tag(spec)))
        };
        let mut options = e.arr_at(&["options"]).iter().filter_map(Value::as_str);
        e.get_str("resolves_to") == Some(n)
            && (options.any(|o| o == "swap") || layout.arr(&["storage", "fstab"]).iter().any(line))
    })
}

/// The system's own partitions, by what the dump has of Tiny Hat's and Ubuntu
/// Core's.  (One that a source of the backup is on is known by that.)
fn own(v: &Value) -> Vec<&str> {
    let of = |os: &str| v.arr_at(&["boot", os, "partitions"]).iter();
    of("tinyhat")
        .chain(of("snapcore"))
        .filter_map(|p| p.get_str("device"))
        .collect()
}

/// What device N of LAYOUT holds, if load makes nothing of it, and whether the
/// dump saw something there.  QUIET: of its partition's type.
fn holds(layout: &Layout, n: &str, quiet: bool) -> Option<(Holds, bool)> {
    let d = layout.device(n)?;
    let set = |k: &str| d.get(k).is_some_and(|x| !x.is_null());
    // (A thin pool with no thin LV yet lies on these.)
    let layer = |x: &String| {
        let x = layout.device(x);
        let x = x.and_then(|x| x.str_at(&["dm", "lv_layer"]));
        matches!(x, Some("tdata" | "tmeta"))
    };
    if set("raw_partition") || layout.slaves(n).iter().any(layer) {
        return None;
    }
    let Some(ty) = d.str_at(&["content", "type"]) else {
        if set("partition_table") {
            let mut parts = d.arr_at(&["partitions"]).iter();
            let swap = |p: &Value| p.str_at(&["content", "type"]) == Some("swap");
            let none = !d.arr_at(&["partitions"]).is_empty() && parts.all(swap);
            return (!none).then_some((Holds::Table, true));
        }
        let mut mounts = layout.arr(&["storage", "mounts"]).iter();
        let mount = mounts.find(|m| m.get_str("device") == Some(n));
        // (A FUSE filesystem's says nothing of what it is.)
        let mount = mount.and_then(|m| m.get_str("fstype"));
        let mount = mount.filter(|t| !t.starts_with("fuse"));
        let name = d.str_at(&["unrecognised", "type"]).or(mount);
        let seen = set("unrecognised") || mount.is_some();
        return Some((Holds::Unknown(name.map(str::to_string)), seen));
    };
    let of = match ty {
        "crypto_LUKS" if for_swap(layout, n, quiet) => return None,
        "crypto_LUKS" => Holds::Luks,
        // (A stale copy of what a running array has.)
        "linux_raid_member" if unbacked::array_runs(layout, n) => return None,
        "linux_raid_member" => Holds::Md,
        // Said elsewhere (an LV that wasn't active, a pool that wasn't
        // imported, bcache), or with no files of its own.
        "LVM2_member" | "zfs_member" | "bcache" | "swap" | "swsuspend" | "xfs_external_log"
        | "jbd" | "DM_verity_hash" => return None,
        // (udev's word alone, in a dump made without root.)
        _ if d.str_at(&["content", "source"]) == Some("udev")
            && !FILLED.contains(&ty)
            && !LEFT_EMPTY.contains(&ty) =>
        {
            Holds::Unknown(Some(ty.to_string()))
        }
        _ if FILLED.contains(&ty) || LEFT_EMPTY.contains(&ty) => return None,
        _ => Holds::Other(ty.to_string()),
    };
    Some((of, true))
}

/// Every such partition of LAYOUT, and what is in LUKS, on LVM or on md there;
/// and those of `by_name`.
pub(crate) fn all(layout: &Layout) -> Vec<Apart> {
    let all = by_type(layout).into_iter();
    let known = |a: &Apart| a.seen || !matches!(a.holds, Holds::Unknown(_));
    all.filter_map(|(a, quiet)| (!quiet || known(&a)).then_some(a))
        .chain(by_name(layout))
        .collect()
}

/// Each device of LAYOUT that `named` has a type for: a whole disk with no
/// table on any system but `SteamOS`; a partition, an LV, an md array and what
/// is in LUKS where the backup isn't the system's own tree.  (An md array's
/// partitions are `unbacked::lost_md_partitions`'.)
fn by_name(layout: &Layout) -> Vec<Apart> {
    // DECISION(only-copy-unknown-type): a restore in place over something with a type that udev
    // names and bko-holt doesn't know (BitLocker, ReiserFS), which nothing had in use at the
    // backup, is refused until --accept-empty. What has no name gets a note at most. Alternative:
    // only a note. User, 2026-12-28.
    if super::steamos::of(&layout.v).is_some() {
        return Vec::new();
    }
    let any = crate::covered::tree_of(&layout.v).is_none();
    let parts = layout.disks.iter().flat_map(|d| &d.parts);
    let parts = parts.filter(|p| !p.extended).map(|p| p.name.as_str());
    let over = ["md_arrays", "dm_devices"].into_iter();
    let over = over.flat_map(|k| layout.arr(&["storage", k]));
    let over = over.filter_map(|d| d.get_str("name"));
    let disks = layout.disks.iter().map(|d| d.name.as_str());
    disks
        .chain(parts.chain(over).filter(|_| any))
        .filter_map(|n| {
            Some(Apart {
                dev: n.to_string(),
                holds: Holds::Unknown(Some(named(layout, n)?)),
                at: Vec::new(),
                seen: true,
            })
        })
        .collect()
}

/// The type that the dump has for what is on device N of LAYOUT and no probe
/// knows, if no backup has it: nothing had it mounted or open, nor is it a
/// layer or a snapshot of an LV.  Not one that fstab mounts, or that was
/// mounted: load refuses that on any target (load/unrecognised.rs).
pub(crate) fn named(layout: &Layout, n: &str) -> Option<String> {
    // (Of a `FreeBSD` dump, geom.rs `unknown` has these, by the first bytes.)
    if Family::of_layout(&layout.v) == Some(Family::FreeBsd) {
        return None;
    }
    let d = layout.device(n)?;
    // (A member of firmware RAID is a part of its array.)
    let ty = d.str_at(&["unrecognised", "type"])?;
    let ty = Some(ty).filter(|t| !t.ends_with("_raid_member"))?;
    let set = |k: &str| d.get(k).is_some_and(|x| !x.is_null());
    let some = |k: &str| !d.arr_at(&[k]).is_empty();
    let on = |list: &str| {
        let mut entries = layout.arr(&["storage", list]).iter();
        entries.any(|e| e.get_str("device") == Some(n))
    };
    let layer = |d: &Value| d.str_at(&["dm", "lv_layer"]).map(str::to_string);
    let cow = |x: &String| layout.device(x).and_then(layer).as_deref() == Some("cow");
    let used = some("holders")
        || some("mounted_at")
        || ["raw_partition", "raw_volume", "esp_image"]
            .into_iter()
            .any(set)
        || ["mounts", "backup_sources", "swaps"].into_iter().any(on)
        || layer(d).is_some()
        || layout.slaves(n).iter().any(cow)
        || super::unrecognised::named(&layout.v)
            .iter()
            .any(|x| x.dev == n);
    (!used).then(|| ty.to_string())
}

/// The same, with those that aren't said for their partition's type (`quiet`),
/// each with whether it is one of that type.
fn by_type(layout: &Layout) -> Vec<(Apart, bool)> {
    if unbacked::has_extra(&layout.v).is_none() {
        return Vec::new();
    }
    let own = own(&layout.v);
    let parts = layout.disks.iter().flat_map(|d| &d.parts);
    let parts = parts.filter(|p| !p.extended);
    let over = ["md_arrays", "dm_devices"].into_iter();
    let over = over.flat_map(|k| layout.arr(&["storage", k]));
    parts
        .map(|p| (p.name.as_str(), quiet(&p.ptype)))
        .chain(over.filter_map(|d| Some((d.get_str("name")?, false))))
        .filter(|(n, _)| !own.contains(n))
        .filter_map(|(n, quiet)| {
            let (holds, seen) = holds(layout, n, quiet)?;
            let dev = n.to_string();
            let at = unbacked::extra_at(layout, n).or_else(|| unbacked::on_a_tied_disk(layout, n))?;
            let it = Apart {
                dev,
                holds,
                at,
                seen,
            };
            Some((it, quiet))
        })
        .collect()
}

/// What the dump saw on partition N of `SteamOS`'s disk that no probe knows.
pub(crate) fn unknown(layout: &Layout, n: &str) -> Option<String> {
    let mut all = all(layout).into_iter();
    let it = all.find(|a| a.dev == n && a.seen && matches!(a.holds, Holds::Unknown(_)));
    it.map(|a| a.holds.named())
}

/// What whole disk N of LAYOUT holds that no probe knows, by what the dump says
/// of it (`report::warn_unknown_disks`), or a mount of it in an older one:
/// within a sentence.
pub(crate) fn on_disk(layout: &Layout, n: &str) -> Option<String> {
    let d = layout.device(n)?;
    let mut mounts = layout.arr(&["storage", "mounts"]).iter();
    let mount = mounts.find(|m| m.get_str("device") == Some(n));
    let mount = mount.and_then(|m| m.get_str("fstype"));
    // (A FUSE filesystem's says nothing of what it is.)
    Some(match d.str_at(&["unrecognised", "type"]).or(mount)? {
        ty if ty.starts_with("fuse") => "something that bko-holt doesn't recognise".into(),
        ty => format!("{ty}, which bko-holt doesn't recognise"),
    })
}

/// Whether DEV has nothing but zeroes (or an erased flash's ones) where the
/// partition stage clears a new partition, or can't be read there.
pub(crate) fn blank(dev: &dyn ByteSource) -> bool {
    const STEP: u64 = 64 << 10;
    let size = dev.size();
    let head = 0..size.min(ZERO_HEAD);
    let tail = size.saturating_sub(ZERO_TAIL).max(head.end)..size;
    let same = |of: u8| {
        [&head, &tail].into_iter().all(|r| {
            let mut at = r
                .clone()
                .step_by(usize::try_from(STEP).unwrap_or(usize::MAX));
            at.all(|o| {
                let n = usize::try_from(STEP.min(r.end - o)).unwrap_or_default();
                dev.read_at(o, n).iter().all(|b| *b == of)
            })
        })
    };
    same(0) || same(0xff)
}

/// The same of the device at PATH, or it can't be opened.
pub(crate) fn is_blank(sys: &Sys, path: &str) -> bool {
    sys.open_dev(path).is_none_or(|f| blank(&f))
}

/// The partition of target T that is P of disk D of the source: in a GPT by
/// its PARTUUID, in an MBR by where it starts, where the disk has the same
/// identifier.
fn same_partition<'t>(
    d: &Disk,
    p: &Part,
    t: &'t TargetDisk,
) -> Option<&'t crate::blockdev::BlockDev> {
    let n = match t.table.as_ref()? {
        Table::Gpt { gpt, .. } => {
            let is = |u: &str| p.uuid.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(u));
            gpt.parts.iter().find(|g| is(&g.uuid))?.number
        }
        mbr @ Table::Mbr(m) => {
            let id = super::target::table_id(mbr);
            let same = d.table.as_ref().and_then(|t| t.id.as_deref());
            let same = same.is_some_and(|x| x.eq_ignore_ascii_case(&id));
            // (An identifier of 0 is none: then by the whole table.)
            if !same || (m.disk_signature == 0 && !super::target::partition_done(d, t)) {
                return None;
            }
            let mut there = mbr.extents().into_iter();
            there.find(|(_, start, _)| *start == p.start_lba)?.0
        }
    };
    t.parts.iter().find(|b| b.partition_number == Some(n))
}

/// Whether source disk O is a clone of disk D by its table's identifier, or has
/// a partition with P's PARTUUID: what is P's there isn't the only copy's sign.
pub(crate) fn cloned(d: &Disk, p: &Part, o: &Disk) -> bool {
    let id = |d: &Disk| d.table.as_ref().and_then(|t| t.id.clone());
    let same = |a: &Option<String>, b: &Option<String>| {
        a.as_ref()
            .is_some_and(|a| b.as_ref().is_some_and(|b| a.eq_ignore_ascii_case(b)))
    };
    same(&id(d), &id(o)) || o.parts.iter().any(|q| same(&q.uuid, &p.uuid))
}

/// The device of target T that holds right now what partition P of disk D held
/// when the dump was made (HOLDS).  What no probe knows is known by its
/// partition alone: there is something in it that no probe knows still.
pub(crate) fn found(
    sys: &Sys,
    t: &TargetDisk,
    d: &Disk,
    p: &Part,
    holds: &Holds,
) -> Option<String> {
    let same = same_partition(d, p, t);
    let id = |v: &Value| v.get_str("uuid").is_some();
    let is_it = |b: &&crate::blockdev::BlockDev| {
        let here = same.is_some_and(|s| s.name == b.name);
        let Some(f) = sys.open_dev(&b.dev_path()) else {
            return false;
        };
        let all = crate::probe::probe_all(&f);
        if matches!(holds, Holds::Unknown(_)) {
            return here && all.is_empty() && !blank(&f);
        }
        let mut same_kind = all.iter().filter(|c| c.kind == holds.kind());
        same_kind.any(|c| {
            let shows = c.to_json();
            if id(&p.content) && id(&shows) {
                unbacked::same_container(&p.content, &shows)
            } else {
                here
            }
        })
    };
    let mut on = std::iter::once(&t.b).chain(t.parts.iter());
    on.find(is_it).map(crate::blockdev::BlockDev::dev_path)
}

/// Where target T is whole disk D of the source, which holds what no probe knows
/// (`by_name`): its device, and whether it is that disk for sure, by its
/// identity; where one of the two has none, it may be, if it is as big.  Or why
/// that disk can't be read.
pub(crate) fn found_whole(
    sys: &Sys,
    t: &TargetDisk,
    d: &Disk,
) -> Option<Result<(String, bool), String>> {
    let same = super::target::same_identity(d, &t.b);
    let may = !super::target::other_disk(d, &t.b) && t.b.size_bytes == d.size_bytes;
    if !(same || may) || t.table.is_some() {
        return None;
    }
    let (there, why) = super::target::read_dev(sys, &t.b, |f| {
        let found = crate::probe::probe_all(f);
        (found.is_empty() && !blank(f), found.is_empty())
    });
    match there {
        Some((true, _)) => Some(Ok((t.b.dev_path(), same))),
        Some((_, false)) => None,
        _ => why.map(Err),
    }
}

/// How the dump's and the plan's words call device N of LAYOUT: an LV as VG/LV,
/// another by its name and the one it was opened under.
pub(crate) fn shown(layout: &Layout, n: &str) -> String {
    if let Some(lv) = unbacked::lv_name(layout, n) {
        return lv;
    }
    let d = layout.device(n);
    match d.and_then(|d| d.str_at(&["dm", "dm_name"])) {
        Some(m) if m != n => format!("{n} ({m})"),
        _ => n.to_string(),
    }
}

/// A device's path, and udev's name for what is on it, by its name.
pub(crate) type Named<'a> = &'a dyn Fn(&str) -> Option<(String, Option<String>)>;

/// `dump`'s part.  LAYOUT is what it has so far, and DEVS its lists of the
/// devices in there; DEV gives a device's path and udev's name for what is on
/// it.  Each device beside the tree with something that no probe knows gets
/// that name in DEVS (`unrecognised`).  What to warn of, by its device: each
/// of `all` that nothing had mounted.  (One that was mounted has its warning, as left out of
/// the tree.)  FSTAB: its lines, and the device of each.
pub(crate) fn dumped(
    sys: &Sys,
    layout: &Layout,
    devs: &mut [&mut Vec<Value>],
    dev: Named<'_>,
    fstab: &[(&FstabEntry, Option<String>)],
) -> Vec<(String, String)> {
    let Some((os, tree)) = unbacked::has_extra(&layout.v) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (mut a, quiet) in by_type(layout) {
        if let Holds::Unknown(name) = &mut a.holds {
            if layout.content(&a.dev).is_none() {
                let Some((path, by_udev)) = dev(&a.dev) else {
                    continue;
                };
                if quiet && name.is_none() && by_udev.as_deref().is_none_or(no_files) {
                    continue;
                }
                if is_blank(sys, &path) {
                    continue;
                }
                *name = by_udev.or(name.take());
                let is = Obj::new().set("type", name.clone()).build();
                if let Some(d) = devs.iter_mut().find_map(|l| entry(l, &a.dev)) {
                    d.put("unrecognised", is);
                }
            }
        }
        if !a.at.is_empty() || (a.holds == Holds::Table && parts_said(layout, &a.dev)) {
            continue;
        }
        let line = fstab.iter().find(|(_, d)| d.as_deref() == Some(&a.dev));
        let how = line.map_or(String::new(), |(e, _)| {
            let noauto = e.options.split(',').any(|o| o == "noauto");
            let noauto = if noauto { ", noauto" } else { "" };
            format!(" (fstab's line for {}{noauto})", e.file)
        });
        let idle = match &a.holds {
            Holds::Unknown(None) => " and that nothing had mounted",
            Holds::Unknown(_) | Holds::Other(_) => " that nothing had mounted",
            Holds::Luks => " that wasn't open",
            Holds::Md => " that wasn't running",
            Holds::Table => "",
        };
        let then = match &a.holds {
            // (No way through: `Builder::apart_problem` is the others'.)
            Holds::Other(ty) if unbacked::own_tree(&layout.v).is_none() => {
                format!("bko-holt load can't make {ty}, so it refuses this dump")
            }
            _ => unbacked::left(layout, &a.dev).to_string(),
        };
        let text = format!(
            "{} holds {}{idle}{how}: no backup of files has what is on it, and {then}; if it holds data, back it up another way (the backup of {os} is its own tree, {tree})",
            shown(layout, &a.dev),
            a.holds.named(),
        );
        out.push((a.dev.clone(), text));
    }
    out
}

/// Whether the dump says of all that is on the partitions of N, an md array,
/// that no backup has it: of each filesystem, or of partitions that the kernel
/// doesn't show.
fn parts_said(layout: &Layout, n: &str) -> bool {
    let of = |p: &Value| p.str_at(&["content", "type"]).map(str::to_string);
    let said = |t: String| t == "swap" || FILLED.contains(&&*t) || LEFT_EMPTY.contains(&&*t);
    let d = layout.device(n);
    d.is_none_or(|d| {
        d.arr_at(&["partitions"])
            .iter()
            .all(|p| of(p).is_some_and(said))
    })
}

/// Whether ONLY, the plan's `only_copy` problems, have what P refuses for its
/// type alone (`Builder::apart_problem`), with the same way through.
pub(crate) fn said_by(p: &Problem, only: &[Problem]) -> bool {
    let dev = p.str_field("dev");
    p.code == ProblemCode::Unsupported
        && dev.is_some()
        && only.iter().any(|o| o.str_field("dev") == dev)
}

/// The entry of device N in LIST, a disk's partition too.
fn entry<'v>(list: &'v mut [Value], n: &str) -> Option<&'v mut Value> {
    for d in list {
        if d.get_str("name") == Some(n) {
            return Some(d);
        }
        if let Some(Value::Arr(parts)) = d.at_mut(&["partitions"]) {
            let p = parts.iter_mut().find(|p| p.get_str("name") == Some(n));
            if p.is_some() {
                return p;
            }
        }
    }
    None
}

impl Builder<'_> {
    /// The plan problem P, which refuses SRC, one of `all`, for its type,
    /// unless `--accept-empty` names it.  (Where a target holds it, the plan
    /// has `only_copy` instead: `said_by`.)
    pub(crate) fn apart_problem(&mut self, src: &str, mut p: Problem) {
        let names = unbacked::names_of(self.layout, src);
        if names.iter().any(|n| self.opts.accept_empty.contains(n)) {
            return;
        }
        let dev = unbacked::lv_name(self.layout, src).unwrap_or_else(|| src.to_string());
        let (_, accepted) = unbacked::becomes(self.layout, src);
        p.text = format!(
            "{}; if it holds data, back it up another way, then give --accept-empty {dev} to restore {accepted}",
            p.text
        );
        self.coded(p.with("dev", dev));
    }

    /// A WARNING note, `not_restored`, for each of `all` that the dump saw
    /// something on: it comes back empty (a whole disk isn't made: target.rs's
    /// note says what is on it; `closed_lv_note` has a LUKS
    /// container's, and an md member's on an LV, commands.rs `md_partitions` a
    /// partition table's, load/steamos.rs `SteamOS`'s); and each of them for `only_copy_problems`, which looks at the target.
    pub(crate) fn apart_notes(&mut self) {
        if super::steamos::of(&self.layout.v).is_some() {
            return;
        }
        let own = unbacked::own_tree(&self.layout.v)
            .map(|(os, tree)| format!("the backup of {os} is its own tree, {tree}"));
        for a in all(self.layout) {
            // (left_out.rs has a note, and a question, of its own.)
            if super::left_out::is(self.layout, &a.dev) {
                continue;
            }
            if self.layout.disk(&a.dev).is_some() {
                self.unbacked.push(Unbacked::apart(self.layout, &a));
                continue;
            }
            let part = self.layout.disks.iter().flat_map(|d| &d.parts);
            let part = part.map(|p| &p.name).any(|n| *n == a.dev);
            // (What is in LUKS can't be seen on a target.)
            if self.names.dev(&a.dev).is_none() || !(a.seen || part) {
                continue;
            }
            let lost = Unbacked::apart(self.layout, &a);
            self.unbacked.push(lost);
            let lv = unbacked::lv_name(self.layout, &a.dev).is_some();
            if !a.seen
                || matches!(a.holds, Holds::Luks | Holds::Table)
                || (lv && a.holds == Holds::Md)
            {
                continue;
            }
            let (why, what) = if a.at.is_empty() {
                let and = own.as_ref().map_or(String::new(), |o| format!(", and {o}"));
                (format!("{}{and}", a.holds.unread()), "unmounted_fs")
            } else {
                let (at, own) = (a.at.join(", "), own.clone().unwrap_or_default());
                let why = format!("it was mounted at {at} when the dump was made, but {own}");
                (why, "not_in_tree")
            };
            let (back, erased) = if unbacked::emptied(self.layout, &a.dev) {
                ("comes back EMPTY", "erased")
            } else {
                ("comes back without it", "erased, or some of it")
            };
            let text = format!(
                "{}: WARNING: it held {}, and {back}: {why}, so no backup of files has what was on it, and whatever the target holds there is {erased}; if it holds data, back it up another way before restoring onto that disk",
                shown(self.layout, &a.dev),
                a.holds.named()
            );
            let n = Note::new(NoteCode::NotRestored, text);
            self.coded_note(n.with("device", a.dev.as_str()).with("what", what));
        }
    }
}
