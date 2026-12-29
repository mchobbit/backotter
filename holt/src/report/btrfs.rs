//! storage.btrfs: each btrfs's devices, allocation profiles, subvolumes,
//! qgroups and properties.

use super::{BackupSource, Ctx, Dev};
use crate::blockdev::Kind;
use crate::json::{Obj, Value};
use crate::mounts::Mount;
use crate::sys::{RUN_DIR, RoMountWords, Sys};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A btrfs's allocation profiles ({"data": [...], "metadata": [...],
/// "system": [...]}) from /sys/fs/btrfs/UUID/allocation, which is there
/// only while the filesystem is mounted: None when it isn't.
pub(crate) fn btrfs_allocation(sys: &Sys, uuid: &str) -> Option<Value> {
    // autorewritten
    let sysfs = format!("/sys/fs/btrfs/{uuid}");
    if !sys.is_dir(&sysfs) {
        return None;
    }
    let mut allocation = Obj::new();
    for kind in ["data", "metadata", "system"] {
        // Each profile in use is a directory there, beside files of numbers.
        let dir = format!("{sysfs}/allocation/{kind}");
        let mut profiles = sys.list(&dir);
        profiles.retain(|name| sys.is_dir(&format!("{dir}/{name}")));
        allocation.put(kind, profiles);
    }
    Some(allocation.build())
}

/// A btrfs top level's record (storage.btrfs[].`top_level`), read at PATH,
/// a mount of subvolume 5: its ro and compression, which `btrfs subvolume
/// list` (256 and up) never shows (`SteamOS`'s `holo-readonly enable` sets ro
/// on it), and, where FEATURES (sysfs's) say the filesystem has compressed
/// with zstd, what its own files take uncompressed (du's apparent size, the
/// subvolumes under it not counted): load's doesn't-fit check.  `readonly`
/// is null, and a warning, when it couldn't be read.
pub(crate) fn top_level_json(sys: &Sys, path: &str, features: Option<&[String]>) -> Value {
    // autorewritten
    // Subvolume 5 is never in `subvolume list -r`: its ro is asked.
    let (props, unread) = btrfs_properties(sys, path, None, true);
    let props = props.build();
    let readonly = ro_property(&props);
    if readonly.is_none() {
        sys.warn(format!("btrfs at {path}: `btrfs property get` failed: whether its top level is read-only isn't recorded"));
    }
    let mut uncompressed = None;
    if features.is_some_and(|all| all.iter().any(|f| f == "compress_zstd")) {
        uncompressed = apparent_size(sys, path);
        if uncompressed.is_none() {
            sys.warn(format!("btrfs at {path}: `du -sxb` failed: what its files take uncompressed isn't recorded, so bko-holt load can't check that they fit"));
        }
    }
    let mut top = Obj::new()
        .set("readonly", readonly)
        .set("properties", props)
        .set("uncompressed_bytes", uncompressed);
    if unread {
        sys.warn(format!("btrfs at {path}: `btrfs property get` failed: its top level's compression property isn't recorded"));
        top.put(COMPRESSION_UNREAD, true);
    }
    top.build()
}

/// What the files at PATH, on its filesystem alone, add up to by their sizes.
fn apparent_size(sys: &Sys, path: &str) -> Option<u64> {
    let out = sys.run_slow("du", &["-sxb", path]).ok()?;
    out.split_whitespace().next()?.parse().ok()
}

/// Set (true) on a subvolume or a top level whose compression property
/// couldn't be read: without it, "it has none".
pub(crate) const COMPRESSION_UNREAD: &str = "compression_unread";

/// A subvolume's `ro` property, where it was read.
fn ro_property(props: &Value) -> Option<bool> {
    props.get_str("ro").map(|ro| ro == "true")
}

/// The first few of NAMES, and how many more there are.
pub(crate) fn some_of(names: &[String]) -> String {
    const SHOWN: usize = 5;
    if names.len() <= SHOWN {
        return names.join(", ");
    }
    let (first, more) = names.split_at(SHOWN);
    format!("{} and {} more", first.join(", "), more.len())
}

/// The record (`top_level_json`) of the top level of the btrfs UUID on the
/// device DEV, which another mount hides at HIDDEN, and in it `own_files`:
/// whether it has files outside SUBVOLUMES (the btrfs's list of them), which no
/// backup has then (`crate::covered`).  Read through a mount of dump's own;
/// None, and said, where that fails.
fn hidden_top_level(
    sys: &Sys,
    uuid: &str,
    dev: &str,
    hidden: &str,
    subvolumes: &Value,
    features: Option<&[String]>,
) -> Option<Value> {
    // autorewritten
    let at = format!("{RUN_DIR}/btrfs-{uuid}");
    let words = RoMountWords {
        cant_make: format!(
            "btrfs {uuid}: can't make {at} to read its top level, which another mount hides at {hidden}: files that it has outside its subvolumes would be in no backup"
        ),
        mount_failed: format!(
            "btrfs {uuid}: a read-only mount of its top level, which another mount hides at {hidden}, failed at {at}: files that it has outside its subvolumes would be in no backup"
        ),
        still_mounted: format!(
            "btrfs {uuid}: its top level is still mounted read-only at {at}; `umount {at}` when this dump is done"
        ),
    };
    let subvolumes = subvolumes.as_array().map_or(&[][..], Vec::as_slice);
    let paths: Vec<&str> = subvolumes
        .iter()
        .filter_map(|s| s.get_str("path"))
        .map(|path| path.trim_start_matches("<FS_TREE>/"))
        .collect();
    let opts = "ro,noexec,nodev,nosuid,subvolid=5";
    sys.with_ro_mount("btrfs", opts, &format!("/dev/{dev}"), &at, &words, |at| {
        let mut top = top_level_json(sys, at, features);
        top.put("own_files", has_own_files(sys, at, "", &paths));
        top
    })
}

/// Whether the directory DIR ("", or its path with a slash) of a btrfs's top
/// level, mounted at AT, holds anything but SUBVOLUMES and the directories that
/// lead to them.
fn has_own_files(sys: &Sys, at: &str, dir: &str, subvolumes: &[&str]) -> bool {
    // autorewritten
    sys.list(&format!("{at}/{dir}")).iter().any(|name| {
        let path = format!("{dir}{name}");
        if subvolumes.contains(&path.as_str()) {
            return false;
        }
        let inside = format!("{path}/");
        let leads_to_one = subvolumes.iter().any(|s| s.starts_with(&inside));
        !leads_to_one || has_own_files(sys, at, &inside, subvolumes)
    })
}

/// A subvolume's properties: `btrfs property get` for the subvolume (ro)
/// and for its root directory's inode (compression).  RO is the subvolume's
/// flag from `btrfs subvolume list -r` when that answered: the same flag
/// `property get -t s` reads, without a run per subvolume (ext-audit 014).
/// With them, whether the second couldn't be read: not where PATH isn't
/// there (a subvolume deleted since the list), which is like one no mount
/// reaches.  SLOW: with `run_slow`'s limit, for a
/// query made once; one per subvolume would add up where btrfs hangs.
fn btrfs_properties(sys: &Sys, path: &str, ro: Option<bool>, slow: bool) -> (Obj, bool) {
    // autorewritten
    let get = |kind: &str| {
        let args = ["property", "get", "-t", kind, path];
        if slow {
            sys.run_slow("btrfs", &args).ok()
        } else {
            sys.run("btrfs", &args)
        }
    };
    let mut props = Obj::new();
    let mut keep = |out: &str| {
        for (name, value) in out.lines().filter_map(|l| l.trim().split_once('=')) {
            props.put(name, value);
        }
    };
    match ro {
        Some(ro) => keep(if ro { "ro=true" } else { "ro=false" }),
        None => keep(&get("s").unwrap_or_default()),
    }
    if let Some(out) = get("i") {
        keep(&out);
        return (props, false);
    }
    // (No answer within the time limit isn't "not there".)
    let gone = sys.look_within(path, None, |p| {
        p.symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    });
    (props, gone != Some(true))
}

/// What dump read of a btrfs through a mount of its own: its fsid, the
/// kernel name of the device it mounted, and the value.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub uuid: String,
    pub dev: String,
    pub value: Value,
}

/// A seed device (`btrfstune -S 1`) that another btrfs is built on.
pub(super) struct Seed {
    /// The btrfs it is of, which is another one.
    pub uuid: String,
    /// Its kernel name.
    device: String,
}

/// The mounted btrfs that are built on seed devices, by UUID: the kernel
/// lists those with its devices, though each has a UUID of its own.
pub(super) fn built_on_seeds(sys: &Sys, ctx: &Ctx<'_>) -> BTreeMap<String, Vec<Seed>> {
    let seeding = |d: &Dev| {
        let c = d.contents.first();
        c.is_some_and(|c| c.details.0.iter().any(|(k, _)| k == "seeding"))
    };
    let mut out = BTreeMap::new();
    for uuid in sys.list("/sys/fs/btrfs") {
        let names = sys.list(&format!("/sys/fs/btrfs/{uuid}/devices"));
        let seeds: Vec<Seed> = names
            .iter()
            .filter_map(|n| ctx.dev(n).filter(|d| seeding(d)))
            .filter_map(|d| {
                let device = d.b.name.clone();
                Some(Seed {
                    uuid: d.fs_uuid()?,
                    device,
                })
            })
            .filter(|s| s.uuid != uuid)
            .collect();
        if !seeds.is_empty() {
            out.insert(uuid, seeds);
        }
    }
    out
}

/// The report's line for each seed device of BUILT: a restore stops at it
/// (load/seeds.rs), and how to be rid of it.  Not for a raw volume of DM
/// (`storage.dm_devices`), whose image a restore writes back.  Where another
/// mount hides one of its mounts, or none of SOURCES is on it, it doesn't say
/// that a backup has the files (`crate::covered::warn` says of the first that it
/// hasn't).
pub(super) fn warn_seeds(
    sys: &Sys,
    ctx: &Ctx<'_>,
    built: &BTreeMap<String, Vec<Seed>>,
    dm: &[Value],
    sources: &[BackupSource],
) {
    let raw = |n: &str| {
        dm.iter().any(|d| {
            d.get_str("name") == Some(n) && d.get("raw_volume").is_some_and(|r| !r.is_null())
        })
    };
    for (uuid, seeds) in built {
        let devs: Vec<&Dev> = ctx
            .devs
            .iter()
            .filter(|d| d.fs_uuid().as_ref() == Some(uuid))
            .collect();
        let mounts = mounts_of(sys, ctx, &devs);
        let at = mounts.first().map_or("MOUNTPOINT", |m| m.target.as_str());
        let hidden = |m: &&&Mount| crate::mounts::hidden(ctx.mounts, m);
        let seen = mounts.iter().find(|m| !hidden(m));
        let read = sources
            .iter()
            .filter_map(|s| s.device.as_deref())
            .any(|n| devs.iter().any(|d| d.b.name == n) || seeds.iter().any(|s| s.device == n));
        let has = if read && !mounts.iter().any(|m| hidden(&m)) {
            "a backup has its files, but "
        } else {
            ""
        };
        let (first, on) = match seen {
            Some(m) => ("", m.target.as_str()),
            None if mounts.is_empty() => ("", "MOUNTPOINT"),
            None => ("unmount what hides it and ", at),
        };
        for Seed { uuid: seed, device } in seeds.iter().filter(|s| !raw(&s.device)) {
            let path = ctx.dev(device).map(|d| d.b.dev_path()).unwrap_or_default();
            sys.warn(format!(
                "btrfs {uuid}, mounted at {at}, is built on the seed device {device} (btrfs {seed}): {has}a restore doesn't make that again, and stops before it wipes anything; to avoid that, {first}take the seed out (btrfs device remove {path} {on}) and back up again"
            ));
        }
    }
}

/// Whether D holds a whole btrfs by itself: its superblock counts one
/// device, and D is a disk or partition with nothing over it or its disk (a
/// multipath path, an md member or an LVM layer shows another device's
/// superblock, and stays with it).
fn alone(ctx: &Ctx<'_>, d: &Dev) -> bool {
    let free = |x: &Dev| x.b.holders.is_empty();
    d.read_ok
        && matches!(d.b.kind, Kind::Disk | Kind::Partition)
        && free(d)
        && d.b
            .parent
            .as_deref()
            .and_then(|p| ctx.dev(p))
            .is_none_or(free)
        && d.contents
            .first()
            .and_then(|c| c.details.0.iter().find(|(k, _)| k == "num_devices"))
            .and_then(|(_, v)| v.as_u64())
            == Some(1)
}

/// DEVS, the devices with btrfs fsid UUID, as (its devices, the copies of
/// them): a copy is one the mounted btrfs's sysfs doesn't list
/// (/sys/fs/btrfs/UUID/devices/NAME) though one it lists has its devid,
/// mounted nowhere, with nothing over it or its disk (a thin snapshot of a
/// device, which has its superblock; audit b1 review).  A multipath path,
/// an md member or an LVM layer shows the superblock of what is over it,
/// and stays with it, as in `alone`.  Such a copy is no device of the btrfs: an entry of
/// its own, as `alone`'s twins get, so that load doesn't make the btrfs over
/// it.  None where there is no copy, or nothing mounts the btrfs (sysfs has
/// no list then).
fn copies_apart<'a>(
    sys: &Sys,
    ctx: &Ctx<'_>,
    uuid: &str,
    devs: &[&'a Dev],
) -> Option<(Vec<&'a Dev>, Vec<&'a Dev>)> {
    let dir = format!("/sys/fs/btrfs/{uuid}/devices");
    if devs.len() < 2 || !sys.is_dir(&dir) {
        return None;
    }
    let listed = |d: &Dev| sys.exists(&format!("{dir}/{}", d.b.name));
    let devid = |d: &Dev| {
        d.contents
            .first()
            .and_then(|c| c.details.0.iter().find(|(k, _)| k == "device"))
            .and_then(|(_, v)| v.get("devid"))
            .and_then(Value::as_u64)
    };
    let ids: Vec<u64> = devs
        .iter()
        .filter(|d| listed(d))
        .filter_map(|d| devid(d))
        .collect();
    let free = |x: &Dev| x.b.holders.is_empty();
    let copy = |d: &Dev| {
        !listed(d)
            && free(d)
            && d.b
                .parent
                .as_deref()
                .and_then(|p| ctx.dev(p))
                .is_none_or(free)
            && devid(d).is_some_and(|i| ids.contains(&i))
            && mounts_of(sys, ctx, &[d]).is_empty()
    };
    let (copies, members): (Vec<&Dev>, Vec<&Dev>) = devs.iter().copied().partition(|d| copy(d));
    (!copies.is_empty() && !members.is_empty()).then_some((members, copies))
}

/// Whether D is one of a thin pool's own devices (LVM's `_tdata`,
/// `_tmeta`, `-tpool` and the visible pool LV over them, `lv_layer` in
/// storage.dm_devices, and the raid1, mirror or cache sub-LVs under them:
/// `crate::probe::lvm::thin_pool_own`, which load/layout.rs's
/// `thin_pool_own` asks of a dump too): the start of its data is a thin
/// LV's first chunk, so it shows that LV's superblock (a btrfs as the
/// pool's first write) without being a device of it (audit b1 rerun, U2;
/// audit D2), nor holding what an fstab or crypttab tag names
/// (`Ctx::tag`).
pub(super) fn thin_pool_own(ctx: &Ctx<'_>, d: &Dev) -> bool {
    use crate::probe::lvm::LvDev;
    let dev = |n: &str| {
        let x = ctx.dev(n)?;
        let rest = x.b.dm_uuid.as_deref()?.strip_prefix("LVM-")?;
        Some(LvDev {
            layer: rest
                .get(64..)
                .map(|l| l.trim_start_matches('-'))
                .filter(|l| !l.is_empty()),
            vg: rest.get(..32),
            holders: x.b.holders.iter().map(String::as_str).collect(),
        })
    };
    crate::probe::lvm::thin_pool_own(&d.b.name, &dev)
}

/// The btrfs mounts of DEVS.
fn mounts_of<'a>(sys: &Sys, ctx: &Ctx<'a>, devs: &[&Dev]) -> Vec<&'a Mount> {
    ctx.mounts
        .iter()
        .filter(|m| {
            m.fstype == "btrfs"
                && devs
                    .iter()
                    .any(|d| ctx.resolve(sys, &m.source).as_deref() == Some(d.b.name.as_str()))
        })
        .collect()
}

/// storage.btrfs.  One entry per filesystem: per fsid, but for single-device
/// filesystems that share one (`SteamOS`'s two rootfs from one image, a
/// cloned partition: `alone`), each its own entry, a mounted one first.
/// A thin pool's own devices are none of a btrfs's (`thin_pool_own`).
/// KNOWN: allocation profiles read earlier while
/// a mount of dump's own was there (`ABRoot`'s future root,
/// `crate::abroot::Dump::btrfs_profiles`; `SteamOS`'s other slot,
/// `crate::steamos::Dump::btrfs_profiles`), for a filesystem sysfs no longer
/// shows; `KNOWN_TOP`: its `top_level` read the same way (`SteamOS`'s other
/// rootfs, `crate::steamos::Dump::btrfs_top_levels`), for a filesystem no
/// mount reaches now.  Of two entries with one fsid, a record is the one's
/// whose device it was read from.  BUILT: those built on seeds
/// (`built_on_seeds`).  SIZES: with how much each subvolume holds, for a dump
/// that a restore reads (`sizes_json`).
pub(super) fn btrfs_json(
    sys: &Sys,
    ctx: &Ctx<'_>,
    built: &BTreeMap<String, Vec<Seed>>,
    known: &[Record],
    known_top: &[Record],
    sizes: bool,
) -> Value {
    let mut fss: BTreeMap<String, Vec<&Dev>> = BTreeMap::new();
    for d in ctx.devs {
        if d.fs_type().as_deref() == Some("btrfs") && !thin_pool_own(ctx, d) {
            if let Some(u) = d.fs_uuid() {
                fss.entry(u).or_default().push(d);
            }
        }
    }
    // (uuid, its devices, whether another entry has the uuid too)
    let mut entries: Vec<(String, Vec<&Dev>, bool)> = Vec::new();
    for (uuid, mut devs) in fss {
        if devs.len() > 1 && devs.iter().all(|d| alone(ctx, d)) {
            devs.sort_by_key(|d| mounts_of(sys, ctx, &[d]).is_empty());
            entries.extend(devs.into_iter().map(|d| (uuid.clone(), vec![d], true)));
        } else if let Some((members, copies)) = copies_apart(sys, ctx, &uuid, &devs) {
            entries.push((uuid.clone(), members, true));
            entries.extend(copies.into_iter().map(|d| (uuid.clone(), vec![d], true)));
        } else {
            entries.push((uuid, devs, false));
        }
    }
    let mut out = Vec::new();
    for (uuid, devs, twin) in entries {
        let sysfs = format!("/sys/fs/btrfs/{uuid}");
        let record = |list: &[Record]| {
            list.iter()
                .find(|r| r.uuid == uuid && (!twin || devs.iter().any(|d| d.b.name == r.dev)))
                .map(|r| r.value.clone())
        };
        let all = mounts_of(sys, ctx, &devs);
        // Of two with one fsid, the kernel gives the name to one (the other
        // gets a temporary one while mounted): sysfs's UUID is this one's
        // only if it lists the device.
        let ours = !twin
            || devs
                .iter()
                .any(|d| sys.exists(&format!("{sysfs}/devices/{}", d.b.name)));
        let alloc = ours.then(|| btrfs_allocation(sys, &uuid)).flatten();
        let alloc = alloc.or_else(|| record(known));
        // The mounts of a subvolume's own root: not binds of a directory in
        // one (ostree's /etc, its FSROOT /root/ostree/deploy/.../etc, carries
        // the same subvol=/root as /sysroot, and may come first).
        let mut mounts: Vec<&Mount> = all
            .iter()
            .copied()
            .filter(|m| m.is_subvolume_root())
            .collect();
        if mounts.is_empty() {
            mounts = all.clone();
        }
        let mut subvols = Value::Null;
        let mut default = Value::Null;
        let mut qgroups = Value::Null;
        let features: Option<Vec<String>> =
            (ours && sys.is_dir(&sysfs)).then(|| sys.list(&format!("{sysfs}/features")));
        // Asked at a mount that is what's there: where another covers it
        // (`crate::mounts::hidden`), that one's filesystem would answer.
        // Any directory of this one will do, a file bound somewhere won't.
        // A covered place isn't even looked at, and any other within the
        // time limit: a dead network mount there, or above it, would hang.
        // One that gives no answer is never asked, by no fallback either:
        // btrfs would hang there too.
        let seen = |m: &&&Mount| !crate::mounts::hidden(ctx.mounts, m);
        let mut hung: Vec<&str> = Vec::new();
        let mut at = None;
        for m in mounts.iter().chain(&all).filter(seen) {
            if hung.contains(&m.target.as_str()) {
                continue;
            }
            match sys.look_within(&m.target, None, Path::is_dir) {
                Some(true) => {
                    at = Some(m);
                    break;
                }
                Some(false) => {}
                None => hung.push(&m.target),
            }
        }
        let answered = |m: &&&Mount| !hung.contains(&m.target.as_str());
        let at = at.or_else(|| mounts.first().filter(seen).filter(answered));
        // (Nor is a property read through it.)
        let reach: Vec<&Mount> = mounts.iter().copied().filter(|m| answered(&m)).collect();
        // The top level (subvolume 5, FS_TREE), where a mount reaches it, or
        // as read earlier through a mount of dump's own.
        let mut top_level = uncovered_path(ctx.mounts, &reach, "").map_or_else(
            || record(known_top).unwrap_or(Value::Null),
            |p| top_level_json(sys, &p, features.as_deref()),
        );
        if let Some(m) = at {
            if let Ok(out) = sys.run_slow(
                "btrfs",
                &["subvolume", "list", "-a", "-p", "-u", "-q", &m.target],
            ) {
                // The read-only subvolumes' IDs; None when the list failed.
                let ro: Option<std::collections::HashSet<u64>> = sys
                    .run_slow("btrfs", &["subvolume", "list", "-a", "-r", &m.target])
                    .ok()
                    .map(|o| {
                        o.lines()
                            .filter_map(parse_btrfs_subvol_line)
                            .filter_map(|v| v.get("id").and_then(Value::as_u64))
                            .collect()
                    });
                let (mut ro_unread, mut compression_unread) = (Vec::new(), Vec::new());
                let list = out
                    .lines()
                    .filter_map(parse_btrfs_subvol_line)
                    .map(|mut v| {
                        let id = v.get("id").and_then(Value::as_u64).unwrap_or(0);
                        let is_ro = ro.as_ref().map(|r| r.contains(&id));
                        let path = v.get("path").and_then(Value::as_str).map(str::to_string);
                        let (props, unread) = path
                            .as_deref()
                            .and_then(|p| uncovered_path(ctx.mounts, &reach, p))
                            .map(|p| btrfs_properties(sys, &p, is_ro, false))
                            .map_or((Value::Null, false), |(p, u)| (p.build(), u));
                        // Without the list, its own property says it.
                        let is_ro = is_ro.or_else(|| ro_property(&props));
                        let name = || path.clone().unwrap_or_else(|| format!("ID {id}"));
                        if is_ro.is_none() {
                            ro_unread.push(name());
                        }
                        if unread {
                            compression_unread.push(name());
                        }
                        if let Value::Obj(o) = &mut v {
                            o.push(("readonly".into(), is_ro.map_or(Value::Null, Value::Bool)));
                            o.push(("properties".into(), props));
                            if unread {
                                o.push((COMPRESSION_UNREAD.into(), Value::Bool(true)));
                            }
                        }
                        v
                    })
                    .collect();
                subvols = Value::Arr(list);
                if !ro_unread.is_empty() {
                    sys.warn(format!("btrfs {uuid}: `btrfs subvolume list -r` and `btrfs property get` failed: whether {} is read-only isn't recorded", some_of(&ro_unread)));
                }
                if !compression_unread.is_empty() {
                    sys.warn(format!("btrfs {uuid}: `btrfs property get` failed: the compression property of {} isn't recorded", some_of(&compression_unread)));
                }
            }
            match sys.run_slow("btrfs", &["subvolume", "get-default", &m.target]) {
                Ok(out) => {
                    default =
                        parse_btrfs_subvol_line(out.trim()).unwrap_or(Value::from(out.trim()));
                }
                Err(why) => sys.warn(format!("btrfs {uuid}: `btrfs subvolume get-default {}` {why}: its default subvolume isn't recorded", m.target)),
            }
            if subvols.is_null() {
                // Without its list, load can't make its subvolumes: say so
                // (NixOS's btrfs is in /run/current-system/sw/bin, Guix's in
                // /run/current-system/profile/sbin).  It makes those the
                // mounts name, but refuses a default that isn't in the list.
                let text = format!(
                    "btrfs {uuid}: `btrfs subvolume list {}` failed or btrfs isn't installed: its subvolumes aren't listed",
                    m.target
                );
                match default.get("id").and_then(Value::as_u64) {
                    Some(id) if id != 5 => sys.warn_refused(format!("{text}, its default (ID {id}) among them: bko-holt load refuses this layout; dump and back up again once that command works"), None),
                    _ => sys.warn(text),
                }
            }
            // Quotas: sysfs has a qgroups directory while they're enabled.
            if ours && sys.is_dir(&format!("{sysfs}/qgroups")) {
                qgroups = match sys.run_slow(
                    "btrfs",
                    &["qgroup", "show", "-p", "-r", "-e", "--raw", &m.target],
                ) {
                    Ok(out) => Value::Arr(parse_btrfs_qgroups(&out)),
                    Err(why) => {
                        sys.warn(format!("btrfs {uuid}: `btrfs qgroup show {}` {why}: its quota groups and limits aren't recorded, and a restore turns quotas on without them", m.target));
                        Obj::new().set("error", "btrfs qgroup show failed").build()
                    }
                };
            }
            // A top level that is mounted, but not seen (one whose mount only
            // gives no answer isn't hidden).
            let hidden = uncovered_path(ctx.mounts, &mounts, "").is_none() && sys.privileged;
            if let (true, Some(at)) = (hidden, btrfs_reachable_path(&all, "")) {
                let features = features.as_deref();
                let read = hidden_top_level(sys, &uuid, &devs[0].b.name, &at, &subvols, features);
                top_level = read.unwrap_or(top_level);
            }
        } else if let Some(m) = mounts.first() {
            let mut lost = "its subvolumes and its default subvolume";
            if ours && sys.is_dir(&format!("{sysfs}/qgroups")) {
                lost = "its subvolumes, its default subvolume, its quota groups and limits";
                qgroups = Obj::new().set("error", "no mount reaches it").build();
            }
            match hung.first() {
                Some(h) => sys.warn(format!("btrfs {uuid}: no answer at {h} within the time limit (a hung NFS or FUSE mount above it?): {lost} aren't recorded; dump again once it answers")),
                None => sys.warn(format!("btrfs {uuid}: another mount covers it at {}: {lost} aren't recorded; unmount what covers it and dump again", m.target)),
            }
        }
        let space = at.filter(|_| sizes).and_then(|m| {
            let held = sizes_json(sys, ctx, &uuid, m, &reach, &mut subvols)?;
            Some(match metadata_bytes(sys, &sysfs).filter(|_| ours) {
                Some(n) => held.set("metadata_bytes", n),
                None => held,
            })
        });
        out.push(
            Obj::new()
                .set("uuid", uuid.as_str())
                .set("label", devs.first().and_then(|d| d.fs_label()))
                .set(
                    "devices",
                    devs.iter().map(|d| d.b.name.clone()).collect::<Vec<_>>(),
                )
                .set_some(
                    "seeds",
                    built.get(&uuid).map(|l| {
                        let one = |s: &Seed| {
                            let o = Obj::new().set("uuid", s.uuid.as_str());
                            o.set("device", s.device.as_str()).build()
                        };
                        l.iter().map(one).collect::<Vec<Value>>()
                    }),
                )
                .set("mounted", !all.is_empty())
                .set("features", features)
                .set("allocation_profiles", alloc.unwrap_or(Value::Null))
                .set("mounted_subvolumes", {
                    // By mount point: the mount order isn't the layout's.
                    let mut ms: Vec<_> = mounts
                        .iter()
                        .map(|m| (m.target.clone(), m.btrfs_subvol()))
                        .collect();
                    ms.sort();
                    ms.into_iter()
                        .map(|(t, sv)| Obj::new().set("target", t).set("subvol", sv).build())
                        .collect::<Vec<_>>()
                })
                .set("subvolumes", subvols)
                .set("default_subvolume", default)
                .set("top_level", top_level)
                .set(
                    "quota_enabled",
                    (ours && sys.is_dir(&sysfs)).then(|| sys.is_dir(&format!("{sysfs}/qgroups"))),
                )
                .set("qgroups", qgroups)
                .set_some("space", space)
                .build(),
        );
    }
    Value::Arr(out)
}

/// The bytes of metadata a mounted btrfs has in use, one copy of them.
fn metadata_bytes(sys: &Sys, sysfs: &str) -> Option<u64> {
    sys.read_u64(&format!("{sysfs}/allocation/metadata/bytes_used"))
}

/// How much the subvolumes of the btrfs UUID hold (`crate::btrfs_sizes`),
/// read at the mount AT: each one's into its entry of SUBVOLS (`space`), and
/// the whole's, as it goes into the btrfs's own `space`.  First what the main
/// restore writes in any case: what the mounts REACH show but for snapshots.
/// Then the snapshots that load makes after it (`crate::load::shared`), in its order,
/// each by what it hasn't from what it is made from; then what no mount shows.
/// None where nothing measures (`Sys::btrfs_trees`).
fn sizes_json(
    sys: &Sys,
    ctx: &Ctx<'_>,
    uuid: &str,
    at: &Mount,
    reach: &[&Mount],
    subvols: &mut Value,
) -> Option<Obj> {
    use crate::btrfs_sizes::{self as sizes, Bytes, Measured, Subject, TOP_LEVEL};
    use crate::load::shared::{self, Sub};
    let open = sys.btrfs_trees?;
    let list = subvols.as_array().map_or(&[][..], Vec::as_slice);
    // (The place in SUBVOLS too: of a list with a line that says no ID.)
    let subs: Vec<(usize, Sub)> = list
        .iter()
        .enumerate()
        .filter_map(|(i, v)| Some((i, crate::load::space::sub_of(v)?)))
        .collect();
    let all: Vec<Sub> = subs.iter().map(|(_, s)| s.clone()).collect();
    let seen = |m: &&&Mount| !crate::mounts::hidden(ctx.mounts, m);
    let mounts: Vec<shared::Mount> = reach
        .iter()
        .filter(seen)
        .map(|m| shared::Mount {
            target: m.target.clone(),
            subvol: crate::covered::bare(&m.btrfs_subvol().unwrap_or_default()).to_string(),
        })
        .collect();
    let others: Vec<String> = ctx.mounts.iter().map(|m| m.target.clone()).collect();
    // As load plans it, which may restore some in full after all.
    let facts = shared::Facts {
        all: &all,
        is_needed: &|at| crate::load::elsewhere::for_the_boot(&Value::Null, at),
        not_held: &|_| None,
        is_part: &|_| false,
        needs_id: &|_| None,
        line_ids: &BTreeSet::new(),
    };
    let after = shared::plan_mounted(&all, &mounts, &others, &facts);
    // A copy that a mount shows, with what lies in it, isn't the live system's where
    // that starts without it, however load restores it.
    let old = |s: &Sub| s.readonly || shared::timeshift_name(&s.path).is_some();
    let boots = |path: &str| {
        let its = mounts.iter().filter(|m| m.subvol == path);
        its.map(|m| crate::load::elsewhere::for_the_boot(&Value::Null, &m.target))
            .reduce(|a, b| a || b)
    };
    let is_copy = |path: &str| {
        let holds = |s: &&Sub| {
            let rest = path.strip_prefix(&s.path);
            rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
        };
        boots(path) != Some(true)
            && all
                .iter()
                .filter(holds)
                .any(|s| old(s) && boots(&s.path) == Some(false))
    };
    // What each is made from, and clones from.
    let from = |path: &str| {
        let of = after.shared.iter();
        of.flat_map(|x| {
            let live = x.clone_from.as_ref().map(|c| c.1.as_str());
            let kids = x.children.iter();
            std::iter::once((x.path.as_str(), Some(x.base.as_str()), live))
                .chain(kids.map(move |c| (c.path.as_str(), c.base.as_deref(), live)))
        })
        .find(|(p, ..)| *p == path)
        .map_or((None, None), |(_, base, live)| (base, live))
    };
    let id_of = |path: &str| match path {
        "" => Some(TOP_LEVEL),
        _ => all.iter().find(|s| s.path == path)?.id,
    };
    let place = |path: &str| uncovered_path(ctx.mounts, reach, path);
    let subject = |id: u64, path: &str| {
        let shown = place(path);
        let copy = is_copy(path);
        let live = shown.is_some() && !after.is_shared(path) && !copy;
        let (base, clone_from) = from(path);
        let below = |m: &Mount| {
            let dir = shown.as_deref()?.trim_end_matches('/');
            let rest = m.target.strip_prefix(dir)?.strip_prefix('/')?;
            (!rest.is_empty()).then(|| rest.to_string())
        };
        Subject {
            id,
            live,
            seen: shown.is_some(),
            mount_points: ctx
                .mounts
                .iter()
                .filter_map(below)
                .filter(|_| live || copy)
                .collect(),
            base: base.and_then(id_of),
            clone_from: clone_from.and_then(id_of),
        }
    };
    // What to measure, and which entry of SUBVOLS it is (None: the top level).
    let mut work: Vec<(Option<usize>, Subject)> = vec![(None, subject(TOP_LEVEL, ""))];
    work.retain(|(_, s)| s.live);
    let rank = |(at, s): &(usize, Sub)| {
        let sub = subject(s.id?, &s.path);
        let made = after
            .shared
            .iter()
            .position(|x| x.path == s.path || x.children.iter().any(|c| c.path == s.path));
        let made = made.unwrap_or(usize::MAX);
        Some(((!sub.live, made, s.id), (Some(*at), sub)))
    };
    let mut ranked: Vec<_> = subs.iter().filter_map(rank).collect();
    ranked.sort_by_key(|(order, _)| *order);
    work.extend(ranked.into_iter().map(|(_, w)| w));

    let left = sys.sizes_left.get();
    let began = std::time::Instant::now();
    let Measured {
        held,
        live_sure,
        why,
    } = if sys.privileged {
        let free = crate::load::kernelfs::available_kib(sys).map(|k| k * 1024);
        let subjects = work.iter().map(|(_, s)| s.clone()).collect();
        sizes::measure(open, sys.p(&at.target), subjects, left, free)
    } else {
        Measured {
            held: vec![None; work.len()],
            why: Some("the dump wasn't run as root".into()),
            ..Measured::default()
        }
    };
    let took = began.elapsed();
    sys.sizes_left.set(left.saturating_sub(took));
    if let Some(why) = &why {
        sys.warn(format!("btrfs {uuid}: how much its subvolumes hold isn't all recorded ({why}): bko-holt load then can't always say before it writes whether they fit another disk"));
    }

    let mut live = Some(Bytes::default());
    let mut compressed = false;
    let sum = |a: Option<Bytes>, b: Option<Bytes>| {
        let (a, b) = (a?, b?);
        Some(Bytes {
            data: a.data + b.data,
            disk: a.disk + b.disk,
        })
    };
    for ((entry, s), h) in work.iter().zip(&held) {
        compressed |= s.live && h.is_some_and(|h| h.compressed);
        if s.live {
            live = sum(live, h.map(|h| h.full));
        }
        let Some(h) = h else { continue };
        let mut o = Obj::new()
            .set("live", s.live)
            .set("seen", s.seen)
            .set("full_bytes", h.full.data)
            .set("full_disk_bytes", h.full.disk)
            .set("has_files", h.files);
        if !s.live {
            o = o
                .set("adds_bytes", h.adds.data)
                .set("adds_disk_bytes", h.adds.disk)
                .set("adds_most_bytes", h.adds_most.data)
                .set("adds_most_disk_bytes", h.adds_most.disk);
        }
        let v = entry.and_then(|i| subvols.as_array_mut()?.get_mut(i));
        if let Some(Value::Obj(v)) = v {
            v.push(("space".into(), o.build()));
        }
    }
    let o = Obj::new()
        .set("live_bytes", live.map(|b| b.data))
        .set("live_disk_bytes", live.map(|b| b.disk))
        .set("live_sure_bytes", live_sure)
        .set(
            "live_compressed",
            (compressed || live.is_some()).then_some(compressed),
        )
        .set("secs", took.as_secs())
        .set("why", why);
    Some(o)
}

/// Where a subvolume (its path from the top level, as `btrfs subvolume list
/// -a` prints it) can be reached through one of the filesystem's mounts.
/// Only a mount of a subvolume's own root counts: a bind of a directory
/// inside one has the subvolume's subvol= but not its contents at its top.
pub fn btrfs_reachable_path(mounts: &[&Mount], path: &str) -> Option<String> {
    let path = path
        .strip_prefix("<FS_TREE>/")
        .unwrap_or(path)
        .trim_matches('/');
    for m in mounts.iter().filter(|m| m.is_subvolume_root()) {
        let sub = crate::covered::bare(&m.btrfs_subvol().unwrap_or_default());
        let sub = &sub[..];
        let rest = if sub.is_empty() {
            Some(path)
        } else if path == sub {
            Some("")
        } else {
            path.strip_prefix(sub).and_then(|r| r.strip_prefix('/'))
        };
        if let Some(r) = rest {
            let t = m.target.trim_end_matches('/');
            return Some(if r.is_empty() {
                m.target.clone()
            } else {
                format!("{t}/{r}")
            });
        }
    }
    None
}

/// `btrfs_reachable_path` through a mount where the subvolume is what's
/// there: not where another of ALL covers it (a tmpfs on /tmp, a subvolume),
/// whose own properties, or none, would be read for it.
fn uncovered_path(all: &[Mount], mounts: &[&Mount], path: &str) -> Option<String> {
    mounts.iter().find_map(|m| {
        btrfs_reachable_path(&[*m], path)
            .filter(|p| !crate::mounts::hidden(all, m) && shows(all, m, p))
    })
}

/// Whether PATH, at or below M's mount point, shows M's own files, whatever
/// is mounted on the way to it.  A directory bound onto itself (systemd's
/// ReadWritePaths=) shows the same ones.
fn shows(all: &[Mount], m: &Mount, path: &str) -> bool {
    let below = |dir: &str, p: &str| {
        p.strip_prefix(dir.trim_end_matches('/'))
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
            .map(str::to_string)
    };
    let mut m = m;
    for _ in 0..=all.len() {
        // The first mount point the way to PATH meets on M.
        let Some(n) = all
            .iter()
            .filter(|n| n.parent == m.id && n.id != m.id && below(&n.target, path).is_some())
            .min_by_key(|n| n.target.len())
        else {
            return true;
        };
        let same = below(&m.target, &n.target).is_some_and(|rest| {
            n.devno == m.devno
                && n.root.trim_end_matches('/')
                    == format!("{}{rest}", m.root.trim_end_matches('/')).trim_end_matches('/')
        });
        if !same {
            return false;
        }
        m = n;
    }
    false
}

/// `btrfs qgroup show -p -r -e --raw`: qgroupid, referenced, exclusive,
/// max referenced, max exclusive, parents, and (btrfs-progs 6.x) the path.
pub fn parse_btrfs_qgroups(out: &str) -> Vec<Value> {
    let num = |s: &str| match s {
        "none" | "-" => Value::Null,
        _ => s
            .parse::<u64>()
            .map_or_else(|_| Value::from(s), Value::UInt),
    };
    out.lines()
        .skip_while(|l| !l.trim_start().starts_with("--"))
        .skip(1)
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            if w.len() < 6 || !w[0].contains('/') {
                return None;
            }
            // "-" (btrfs-progs 6) or "---" (older) when there's no parent.
            let parents: Vec<String> = if w[5].chars().all(|c| c == '-') {
                vec![]
            } else {
                w[5].split(',').map(str::to_string).collect()
            };
            Some(
                Obj::new()
                    .set("qgroupid", w[0])
                    .set("referenced", num(w[1]))
                    .set("exclusive", num(w[2]))
                    .set("max_referenced", num(w[3]))
                    .set("max_exclusive", num(w[4]))
                    .set("parents", parents)
                    .set("path", (w.len() > 6).then(|| w[6..].join(" ")))
                    .build(),
            )
        })
        .collect()
}

/// "ID 256 gen 10 parent 5 top level 5 `parent_uuid` - `received_uuid` - uuid ... path @rootfs"
pub fn parse_btrfs_subvol_line(l: &str) -> Option<Value> {
    let w: Vec<&str> = l.split_whitespace().collect();
    if w.first() != Some(&"ID") {
        return None;
    }
    let mut o = Obj::new();
    let mut i = 0;
    while i + 1 < w.len() {
        let (key, n) = match (w[i], w.get(i + 1)) {
            ("top", Some(&"level")) => ("top_level", 2),
            ("path", _) => {
                // (With all the white space that is in a name.)
                o.put("path", l.split_once(" path ").map(|(_, p)| p));
                break;
            }
            (k, _) => (k, 1),
        };
        let v = w.get(i + n).copied().unwrap_or("");
        let v = match v.parse::<u64>() {
            Ok(n) => Value::UInt(n),
            Err(_) if v == "-" => Value::Null,
            Err(_) => Value::from(v),
        };
        o.put(&key.to_ascii_lowercase(), v);
        i += n + 1;
    }
    Some(o.build())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// A `property get -t i` that fails leaves the compression "not read",
    /// unless the subvolume's place is gone (deleted since the list).  A
    /// look there that gets no answer (a hung NFS mount above it) isn't
    /// "gone": not read.
    #[test]
    fn a_hung_look_is_not_read() {
        let t = Tree::new("btrfs-props-hung");
        t.dir("/srv/sub");
        let unread = |s: &Sys, p: &str| btrfs_properties(s, p, Some(false), false).1;
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert!(unread(&s, "/srv/sub"));
        assert!(!unread(&s, "/srv/gone"));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true).with_hung("/srv");
        assert!(unread(&s, "/srv/gone"));
        assert!(unread(&s, "/srv/sub"));
        // Not a place beside it.
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true).with_hung("/sr");
        assert!(!unread(&s, "/srv/gone"));
    }
}
