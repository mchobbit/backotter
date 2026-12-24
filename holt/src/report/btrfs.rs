//! storage.btrfs: each btrfs's devices, allocation profiles, subvolumes,
//! qgroups and properties.

use super::{Ctx, Dev};
use crate::blockdev::Kind;
use crate::json::{Obj, Value};
use crate::mounts::Mount;
use crate::source::parse;
use crate::sys::Sys;
use std::collections::BTreeMap;
use std::path::Path;

/// A btrfs's allocation profiles ({"data": [...], "metadata": [...],
/// "system": [...]}) from /sys/fs/btrfs/UUID/allocation, which is there
/// only while the filesystem is mounted: None when it isn't.
pub(crate) fn btrfs_allocation(sys: &Sys, uuid: &str) -> Option<Value> {
    let sysfs = format!("/sys/fs/btrfs/{uuid}");
    if !sys.is_dir(&sysfs) {
        return None;
    }
    let mut alloc = Obj::new();
    for kind in ["data", "metadata", "system"] {
        let profiles: Vec<String> = sys
            .list(&format!("{sysfs}/allocation/{kind}"))
            .into_iter()
            .filter(|p| sys.is_dir(&format!("{sysfs}/allocation/{kind}/{p}")))
            .collect();
        alloc.put(kind, profiles);
    }
    Some(alloc.build())
}

/// A btrfs top level's record (storage.btrfs[].`top_level`), read at PATH,
/// a mount of subvolume 5: its ro and compression, which `btrfs subvolume
/// list` (256 and up) never shows (`SteamOS`'s `holo-readonly enable` sets ro
/// on it), and, where FEATURES (sysfs's) say the filesystem has compressed
/// with zstd, what its own files take uncompressed (du's apparent size, the
/// subvolumes under it not counted): load's doesn't-fit check.  `readonly`
/// is null, and a warning, when it couldn't be read.
pub(crate) fn top_level_json(sys: &Sys, path: &str, features: Option<&[String]>) -> Value {
    // Subvolume 5 is never in `subvolume list -r`: its ro is asked.
    let (props, unread) = btrfs_properties(sys, path, None, true);
    let props = props.build();
    let ro = ro_property(&props);
    if ro.is_none() {
        sys.warn(format!("btrfs at {path}: `btrfs property get` failed: whether its top level is read-only isn't recorded"));
    }
    let zstd = features.is_some_and(|f| f.iter().any(|x| x == "compress_zstd"));
    let uncompressed = zstd
        .then(|| sys.run_slow("du", &["-sxb", path]).ok())
        .flatten()
        .and_then(|o| o.split_whitespace().next()?.parse::<u64>().ok());
    if zstd && uncompressed.is_none() {
        sys.warn(format!("btrfs at {path}: `du -sxb` failed: what its files take uncompressed isn't recorded, so bko-holt load can't check that they fit"));
    }
    let mut o = Obj::new()
        .set("readonly", ro)
        .set("properties", props)
        .set("uncompressed_bytes", uncompressed);
    if unread {
        sys.warn(format!("btrfs at {path}: `btrfs property get` failed: its top level's compression property isn't recorded"));
        o.put(COMPRESSION_UNREAD, true);
    }
    o.build()
}

/// Set (true) on a subvolume or a top level whose compression property
/// couldn't be read: without it, "it has none".
pub(crate) const COMPRESSION_UNREAD: &str = "compression_unread";

/// A subvolume's `ro` property, where it was read.
fn ro_property(props: &Value) -> Option<bool> {
    props.get("ro").and_then(Value::as_str).map(|r| r == "true")
}

/// The first few of NAMES, and how many more there are.
pub(crate) fn some_of(names: &[String]) -> String {
    const SHOWN: usize = 5;
    let first = names[..names.len().min(SHOWN)].join(", ");
    match names.len().saturating_sub(SHOWN) {
        0 => first,
        n => format!("{first} and {n} more"),
    }
}

/// What dump read of a btrfs through a mount of its own: its fsid, the
/// kernel name of the device it mounted, and the value.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub uuid: String,
    pub dev: String,
    pub value: Value,
}

/// A seed device (`btrfstune -S 1`) another btrfs is built on: a device of
/// it, read-only, though it keeps the UUID of the btrfs it is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Seed {
    /// Its ID in the btrfs built on it.
    pub devid: u64,
    /// The btrfs it is of.
    pub uuid: String,
    /// Its kernel name; None where the dump hasn't got it, or has two.
    pub device: Option<String>,
}

impl Seed {
    fn to_json(&self) -> Value {
        Obj::new()
            .set("devid", self.devid)
            .set("uuid", self.uuid.as_str())
            .set("device", self.device.as_deref())
            .build()
    }
}

/// A btrfs built on seeds; one with a device missing has none.
#[derive(Debug, Clone)]
pub(super) struct Built {
    pub seeds: Vec<Seed>,
    /// Its allocation profiles where sysfs has none, it not being mounted.
    profiles: Option<Value>,
    /// How much of its used bytes is metadata, where it is mounted.
    metadata: Option<u64>,
}

impl Built {
    fn to_json(&self) -> Vec<Value> {
        self.seeds.iter().map(Seed::to_json).collect()
    }

    fn metadata(&self) -> Option<Value> {
        let n = self.metadata?;
        Some(Obj::new().set("bytes_used", n).build())
    }
}

/// D's number in the btrfs it is a device of, and how many that counts.
fn numbers(d: &Dev) -> Option<(u64, u64)> {
    let get = |k: &str| {
        let c = d.contents.first()?;
        c.details.0.iter().find(|(x, _)| x == k).map(|(_, v)| v)
    };
    Some((
        get("device")?.get("devid")?.as_u64()?,
        get("num_devices")?.as_u64()?,
    ))
}

/// The btrfs of the dump that are built on seeds, by UUID.  One counts more
/// devices than have its UUID; which they are, the kernel says while it is
/// mounted (sysfs: each device's own `fsid`, from Linux 5.17, else the
/// devices' names), and its chunk tree while it isn't.  A device that is
/// missing is no seed: where they tell of every device and none is one, the
/// btrfs is here too, with none.
pub(super) fn built_on_seeds(sys: &Sys, ctx: &Ctx<'_>) -> BTreeMap<String, Built> {
    let mut fss: BTreeMap<String, Vec<&Dev>> = BTreeMap::new();
    let btrfs = |d: &&Dev| d.fs_type().as_deref() == Some("btrfs") && !thin_pool_own(ctx, d);
    for d in ctx.devs.iter().filter(btrfs) {
        if let Some(u) = d.fs_uuid() {
            fss.entry(u).or_default().push(d);
        }
    }
    let mut out = BTreeMap::new();
    for (uuid, devs) in &fss {
        let ids: BTreeMap<u64, u64> = devs.iter().filter_map(|d| numbers(d)).collect();
        let count = ids.values().max().copied().unwrap_or(0);
        if count <= ids.len() as u64 {
            continue;
        }
        let sysfs = format!("/sys/fs/btrfs/{uuid}");
        let names = sys.list(&format!("{sysfs}/devices"));
        let (mut profiles, mut told) = (None, 0);
        let found: Vec<(u64, String)> = if sys.is_dir(&sysfs) {
            let own: Vec<(u64, String)> = sys
                .list(&format!("{sysfs}/devinfo"))
                .iter()
                .filter_map(|id| {
                    let fsid = sys.read_trim(&format!("{sysfs}/devinfo/{id}/fsid"))?;
                    Some((id.parse().ok()?, fsid))
                })
                .collect();
            if own.is_empty() {
                names
                    .iter()
                    .filter_map(|n| ctx.dev(n))
                    .filter_map(|d| Some((numbers(d)?.0, d.fs_uuid()?)))
                    .collect()
            } else {
                told = own.len() as u64;
                own
            }
        } else {
            let paths: Vec<String> = devs
                .iter()
                .chain(fss.iter().filter(|(u, _)| *u != uuid).flat_map(|(_, d)| d))
                .map(|d| d.b.dev_path())
                .collect();
            let tree = chunk_tree(sys, &paths);
            profiles = tree.as_ref().map(|t| {
                ["data", "metadata", "system"]
                    .iter()
                    .fold(Obj::new(), |o, k| {
                        o.set(k, parse::btrfs_chunk_profiles(t, &k.to_uppercase()))
                    })
                    .build()
            });
            let id = devs.first().and_then(|d| numbers(d)).map(|n| n.0);
            let tree = tree.unwrap_or_default();
            told = parse::btrfs_chunk_devs(&tree).len() as u64;
            parse::btrfs_seed_devs(&tree, id)
        };
        let mut seeds: Vec<Seed> = found
            .into_iter()
            .filter(|(_, u)| !u.eq_ignore_ascii_case(uuid))
            .map(|(devid, u)| {
                let mut are: Vec<&Dev> = fss
                    .get(&u)
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|d| numbers(d).is_some_and(|n| n.0 == devid))
                    .collect();
                if are.iter().any(|d| names.contains(&d.b.name)) {
                    are.retain(|d| names.contains(&d.b.name));
                } else if are.len() > 1 {
                    // What a mapping (multipath, md) sits on shows its superblock.
                    are.retain(|d| d.b.holders.is_empty());
                }
                Seed {
                    devid,
                    uuid: u,
                    device: (are.len() == 1).then(|| are[0].b.name.clone()),
                }
            })
            .collect();
        seeds.sort_by_key(|s| s.devid);
        if !seeds.is_empty() || told >= count {
            let metadata = sys
                .read_trim(&format!("{sysfs}/allocation/metadata/bytes_used"))
                .and_then(|n| n.parse().ok());
            let b = Built {
                seeds,
                profiles,
                metadata,
            };
            out.insert(uuid.clone(), b);
        }
    }
    out
}

/// The chunk tree of the btrfs on the first of PATHS, as btrfs-progs prints
/// it.  By its root block: `-t chunk` opens the other trees too, which may be
/// on a seed that isn't here.  The others of PATHS are looked at for its
/// devices, and no other is (`--noscan`).
fn chunk_tree(sys: &Sys, paths: &[String]) -> Option<String> {
    let first = paths.first()?;
    let dump = sys.run("btrfs", &["inspect-internal", "dump-super", first])?;
    let root = parse::btrfs_chunk_root(&dump)?;
    let mut argv = vec!["inspect-internal", "dump-tree", "--noscan"];
    argv.extend(["--follow", "-b", root]);
    argv.extend(paths.iter().map(String::as_str));
    sys.run("btrfs", &argv)
}

/// The line of the report for each btrfs of BUILT: which devices it is built
/// on, and what no backup has of them.
pub(super) fn warn_seeds(sys: &Sys, ctx: &Ctx<'_>, built: &BTreeMap<String, Built>) {
    for (uuid, b) in built.iter().filter(|(_, b)| !b.seeds.is_empty()) {
        // A seed that is built on seeds: the line of what is built on it
        // names them all.
        let mut seeds = built.values().flat_map(|x| &x.seeds);
        if seeds.any(|s| s.uuid == *uuid) {
            continue;
        }
        let own: Vec<&Dev> = ctx
            .devs
            .iter()
            .filter(|d| d.fs_type().as_deref() == Some("btrfs"))
            .filter(|d| d.fs_uuid().as_ref() == Some(uuid) && !thin_pool_own(ctx, d))
            .collect();
        // (dm-0 is another one after a reboot.)
        let named = |d: &Dev| match d.b.dm_name.as_ref().filter(|m| **m != d.b.name) {
            Some(m) => format!("{} ({m})", d.b.name),
            None => d.b.name.clone(),
        };
        let on: Vec<String> = own.iter().map(|d| named(d)).collect();
        let seeds: Vec<String> = b
            .seeds
            .iter()
            .map(|s| {
                let at = ctx
                    .devs
                    .iter()
                    .find(|d| Some(&d.b.name) == s.device.as_ref());
                let at = at.map_or_else(|| "not in this dump".to_string(), &named);
                format!("{at} (its device {}, btrfs {})", s.devid, s.uuid)
            })
            .collect();
        let has = if sys.is_dir(&format!("/sys/fs/btrfs/{uuid}")) {
            "a backup has its files as they are now, those on the seed too, but not what it has changed or deleted of the seed's"
        } else {
            "nothing had it mounted, so no backup of files has what is on them"
        };
        sys.warn(format!(
            "btrfs {uuid} ({}) is built on {}: {}; {has}, and a restore makes no seed device",
            on.join(", "),
            if seeds.len() == 1 {
                "a seed device"
            } else {
                "seed devices"
            },
            seeds.join(", ")
        ));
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
/// (`built_on_seeds`).
pub(super) fn btrfs_json(
    sys: &Sys,
    ctx: &Ctx<'_>,
    built: &BTreeMap<String, Built>,
    known: &[Record],
    known_top: &[Record],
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
        let on_seeds = built.get(&uuid);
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
        let alloc = alloc.or_else(|| on_seeds?.profiles.clone());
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
        let top_level = uncovered_path(ctx.mounts, &reach, "").map_or_else(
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
        out.push(
            Obj::new()
                .set("uuid", uuid.as_str())
                .set("label", devs.first().and_then(|d| d.fs_label()))
                .set(
                    "devices",
                    devs.iter().map(|d| d.b.name.clone()).collect::<Vec<_>>(),
                )
                .set_some("seeds", on_seeds.map(Built::to_json))
                .set("mounted", !all.is_empty())
                .set("features", features)
                .set("allocation_profiles", alloc.unwrap_or(Value::Null))
                .set_some("metadata", on_seeds.and_then(Built::metadata))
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
                .build(),
        );
    }
    Value::Arr(out)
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
        let sub = m.btrfs_subvol().unwrap_or_default();
        let sub = sub.trim_matches('/');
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

/// A subvolume's properties: `btrfs property get` for the subvolume (ro)
/// and for its root directory's inode (compression).  RO is the subvolume's
/// flag from `btrfs subvolume list -r` when that answered: the same flag
/// `property get -t s` reads, without a run per subvolume (ext-audit 014).
/// With them, whether the second couldn't be read: not where PATH isn't
/// there (a subvolume deleted since the list), which is like one no mount
/// reaches.  SLOW: with `run_slow`'s limit, for a
/// query made once; one per subvolume would add up where btrfs hangs.
fn btrfs_properties(sys: &Sys, path: &str, ro: Option<bool>, slow: bool) -> (Obj, bool) {
    let mut o = Obj::new();
    let mut unread = false;
    let kinds: &[&str] = match ro {
        Some(r) => {
            o.put("ro", if r { "true" } else { "false" });
            &["i"]
        }
        None => &["s", "i"],
    };
    for &t in kinds {
        let args = ["property", "get", "-t", t, path];
        let out = if slow {
            sys.run_slow("btrfs", &args).ok()
        } else {
            sys.run("btrfs", &args)
        };
        if let Some(out) = out {
            for (k, v) in out.lines().filter_map(|l| l.trim().split_once('=')) {
                o.put(k, v);
            }
        } else if t == "i" {
            // (No answer within the time limit isn't "not there".)
            let gone = sys.look_within(path, None, |p| {
                p.symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            });
            unread = gone != Some(true);
        }
    }
    (o, unread)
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
                o.put("path", w[i + 1..].join(" "));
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
