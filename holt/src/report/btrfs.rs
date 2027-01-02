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

/// A seed device (`btrfstune -S 1`) that another btrfs is built on.
pub(super) struct Seed {
    /// The btrfs it is of, which is another one.
    pub uuid: String,
    /// Its kernel name.
    device: String,
}

/// What the superblock on D says under KEY.
fn detail<'a>(d: &'a Dev, key: &str) -> Option<&'a Value> {
    let details = &d.contents.first()?.details.0;
    details.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// The mounted btrfs that are built on seed devices, by UUID: the kernel
/// lists those with its devices, though each has a UUID of its own.
pub(super) fn built_on_seeds(sys: &Sys, ctx: &Ctx<'_>) -> BTreeMap<String, Vec<Seed>> {
    // autorewritten
    let mut built = BTreeMap::new();
    for uuid in sys.list("/sys/fs/btrfs") {
        let mut seeds = Vec::new();
        for device in sys.list(&format!("/sys/fs/btrfs/{uuid}/devices")) {
            let seeding = ctx.dev(&device).filter(|d| detail(d, "seeding").is_some());
            match seeding.and_then(Dev::fs_uuid) {
                Some(its) if its != uuid => seeds.push(Seed { uuid: its, device }),
                _ => {}
            }
        }
        if !seeds.is_empty() {
            built.insert(uuid, seeds);
        }
    }
    built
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
    // autorewritten
    let is_raw = |name: &str| {
        dm.iter().any(|d| {
            d.get_str("name") == Some(name) && d.get("raw_volume").is_some_and(|r| !r.is_null())
        })
    };
    let hidden = |m: &Mount| crate::mounts::hidden(ctx.mounts, m);
    for (uuid, seeds) in built {
        let devs = ctx.devs.iter();
        let devs: Vec<&Dev> = devs
            .filter(|d| d.fs_uuid().as_ref() == Some(uuid))
            .collect();
        let mounts = mounts_of(sys, ctx, &devs);

        let is_its = |name: &str| {
            devs.iter().any(|d| d.b.name == name) || seeds.iter().any(|s| s.device == name)
        };
        let mut backed_up = sources.iter().filter_map(|s| s.device.as_deref());
        let has = if backed_up.any(is_its) && !mounts.iter().any(|m| hidden(m)) {
            "a backup has its files, but "
        } else {
            ""
        };

        // The seed is taken out at a mount that is seen.  Where none is, one has
        // to be uncovered, or made (MOUNTPOINT), first.
        let at = mounts.first().map_or("MOUNTPOINT", |m| m.target.as_str());
        let (first, on) = match mounts.iter().find(|m| !hidden(m)) {
            Some(seen) => ("", seen.target.as_str()),
            None if mounts.is_empty() => ("", at),
            None => ("unmount what hides it and ", at),
        };
        for Seed { uuid: seed, device } in seeds.iter().filter(|s| !is_raw(&s.device)) {
            let path = ctx.dev(device).map(|d| d.b.dev_path()).unwrap_or_default();
            sys.warn(format!(
                "btrfs {uuid}, mounted at {at}, is built on the seed device {device} (btrfs {seed}): {has}a restore doesn't make that again, and stops before it wipes anything; to avoid that, {first}take the seed out (btrfs device remove {path} {on}) and back up again"
            ));
        }
    }
}

/// Whether nothing is over D or its disk.  A multipath path, an md member or
/// an LVM layer shows the superblock of what is over it, and stays with that.
fn nothing_over(ctx: &Ctx<'_>, d: &Dev) -> bool {
    let disk = d.b.parent.as_deref().and_then(|p| ctx.dev(p));
    d.b.holders.is_empty() && disk.is_none_or(|disk| disk.b.holders.is_empty())
}

/// Whether D holds a whole btrfs by itself: its superblock counts one
/// device, and D is a disk or partition with nothing over it or its disk
/// (`nothing_over`).
fn alone(ctx: &Ctx<'_>, d: &Dev) -> bool {
    d.read_ok
        && matches!(d.b.kind, Kind::Disk | Kind::Partition)
        && nothing_over(ctx, d)
        && detail(d, "num_devices").and_then(Value::as_u64) == Some(1)
}

/// DEVS, the devices with btrfs fsid UUID, as (its devices, the copies of
/// them): a copy is one the mounted btrfs's sysfs doesn't list
/// (/sys/fs/btrfs/UUID/devices/NAME) though one it lists has its devid,
/// mounted nowhere, with nothing over it or its disk (`nothing_over`), as a
/// thin snapshot of a device is, which has its superblock (audit b1 review).  Such a
/// copy is no device of the btrfs: an entry of its own, as `alone`'s twins
/// get, so that load doesn't make the btrfs over it.  None where there is no
/// copy, or nothing mounts the btrfs (sysfs has no list then).
fn copies_apart<'a>(
    sys: &Sys,
    ctx: &Ctx<'_>,
    uuid: &str,
    devs: &[&'a Dev],
) -> Option<(Vec<&'a Dev>, Vec<&'a Dev>)> {
    // autorewritten
    let dir = format!("/sys/fs/btrfs/{uuid}/devices");
    if devs.len() < 2 || !sys.is_dir(&dir) {
        return None;
    }
    let is_listed = |d: &Dev| sys.exists(&format!("{dir}/{}", d.b.name));
    let devid = |d: &Dev| detail(d, "device")?.get_u64("devid");
    let listed = devs.iter().filter(|d| is_listed(d));
    let listed_ids: Vec<u64> = listed.filter_map(|d| devid(d)).collect();
    let is_copy = |d: &Dev| {
        !is_listed(d)
            && nothing_over(ctx, d)
            && devid(d).is_some_and(|id| listed_ids.contains(&id))
            && mounts_of(sys, ctx, &[d]).is_empty()
    };
    let (copies, members): (Vec<&Dev>, Vec<&Dev>) = devs.iter().copied().partition(|d| is_copy(d));
    (!copies.is_empty() && !members.is_empty()).then_some((members, copies))
}

/// Whether D is one of a thin pool's own devices (LVM's `_tdata`,
/// `_tmeta`, `-tpool` and the visible pool LV over them, `lv_layer` in
/// `storage.dm_devices`, and the raid1, mirror or cache sub-LVs under them:
/// `crate::probe::lvm::thin_pool_own`, which load/layout.rs's
/// `thin_pool_own` asks of a dump too): the start of its data is a thin
/// LV's first chunk, so it shows that LV's superblock (a btrfs as the
/// pool's first write) without being a device of it (audit b1 rerun, U2;
/// audit D2), nor holding what an fstab or crypttab tag names
/// (`Ctx::tag`).
pub(super) fn thin_pool_own(ctx: &Ctx<'_>, d: &Dev) -> bool {
    // autorewritten
    use crate::probe::lvm::LvDev;
    let lv = |name: &str| {
        let b = &ctx.dev(name)?.b;
        // The VG's UUID and the LV's, of 32 characters each, then "-LAYER".
        let uuids = b.dm_uuid.as_deref()?.strip_prefix("LVM-")?;
        let layer = uuids.get(64..).map(|l| l.trim_start_matches('-'));
        Some(LvDev {
            layer: layer.filter(|l| !l.is_empty()),
            vg: uuids.get(..32),
            holders: b.holders.iter().map(String::as_str).collect(),
        })
    };
    crate::probe::lvm::thin_pool_own(&d.b.name, &lv)
}

/// What dump read of a btrfs through a mount of its own: its fsid, the
/// kernel name of the device it mounted, and the value.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub uuid: String,
    pub dev: String,
    pub value: Value,
}

/// A btrfs that gets an entry of its own in storage.btrfs.
struct Entry<'a> {
    uuid: String,
    devs: Vec<&'a Dev>,
    /// Whether another entry has the UUID too.
    twin: bool,
}

impl Entry<'_> {
    /// Its record in LIST: of two with one fsid, a record is the one's whose
    /// device it was read from.
    fn record(&self, list: &[Record]) -> Option<Value> {
        let has = |name: &str| self.devs.iter().any(|d| d.b.name == name);
        list.iter()
            .find(|r| r.uuid == self.uuid && (!self.twin || has(&r.dev)))
            .map(|r| r.value.clone())
    }
}

/// storage.btrfs, an entry for each of `entries`.  KNOWN: allocation profiles
/// read earlier while a mount of dump's own was there (`ABRoot`'s future root,
/// `crate::abroot::Dump::btrfs_profiles`; `SteamOS`'s other slot,
/// `crate::steamos::Dump::btrfs_profiles`), for a filesystem sysfs no longer
/// shows; `KNOWN_TOP`: its `top_level` read the same way (`SteamOS`'s other
/// rootfs, `crate::steamos::Dump::btrfs_top_levels`), for a filesystem no
/// mount reaches now.  BUILT: those built on seeds (`built_on_seeds`).
/// SIZES: with how much each subvolume holds, for a dump that a restore reads
/// (`sizes_json`).
pub(super) fn btrfs_json(
    sys: &Sys,
    ctx: &Ctx<'_>,
    built: &BTreeMap<String, Vec<Seed>>,
    known: &[Record],
    known_top: &[Record],
    sizes: bool,
) -> Value {
    // autorewritten
    let json = |e: &Entry<'_>| {
        let seeds = built.get(&e.uuid).map(Vec::as_slice);
        entry_json(sys, ctx, e, seeds, known, known_top, sizes)
    };
    let entries = entries(sys, ctx);
    Value::Arr(entries.iter().map(json).collect())
}

/// One entry per filesystem: per fsid, but for single-device filesystems
/// that share one (`SteamOS`'s two rootfs from one image, a cloned
/// partition: `alone`), each its own entry, a mounted one first, and for
/// copies of a btrfs's devices (`copies_apart`).  A thin pool's own devices
/// are none of a btrfs's (`thin_pool_own`).
fn entries<'a>(sys: &Sys, ctx: &Ctx<'a>) -> Vec<Entry<'a>> {
    // autorewritten
    let mut by_uuid: BTreeMap<String, Vec<&Dev>> = BTreeMap::new();
    for d in ctx.devs {
        if d.fs_type().as_deref() == Some("btrfs") && !thin_pool_own(ctx, d) {
            if let Some(uuid) = d.fs_uuid() {
                by_uuid.entry(uuid).or_default().push(d);
            }
        }
    }
    let mut entries = Vec::new();
    for (uuid, mut devs) in by_uuid {
        let entry = |devs, twin| Entry {
            uuid: uuid.clone(),
            devs,
            twin,
        };
        if devs.len() > 1 && devs.iter().all(|d| alone(ctx, d)) {
            devs.sort_by_key(|d| mounts_of(sys, ctx, &[d]).is_empty());
            entries.extend(devs.into_iter().map(|d| entry(vec![d], true)));
        } else if let Some((members, copies)) = copies_apart(sys, ctx, &uuid, &devs) {
            entries.push(entry(members, true));
            entries.extend(copies.into_iter().map(|d| entry(vec![d], true)));
        } else {
            entries.push(entry(devs, false));
        }
    }
    entries
}

/// ENTRY's JSON; SEEDS are those it is built on, the rest is `btrfs_json`'s.
fn entry_json(
    sys: &Sys,
    ctx: &Ctx<'_>,
    entry: &Entry<'_>,
    seeds: Option<&[Seed]>,
    known: &[Record],
    known_top: &[Record],
    sizes: bool,
) -> Value {
    // autorewritten
    let Entry { uuid, devs, twin } = entry;
    let sysfs = format!("/sys/fs/btrfs/{uuid}");
    let all = mounts_of(sys, ctx, devs);
    // Of two with one fsid, the kernel gives the name to one (the other
    // gets a temporary one while mounted): sysfs's UUID is this one's
    // only if it lists the device.
    let is_listed = |d: &&Dev| sys.exists(&format!("{sysfs}/devices/{}", d.b.name));
    let ours = !twin || devs.iter().any(is_listed);
    let allocation = ours.then(|| btrfs_allocation(sys, uuid)).flatten();
    let allocation = allocation.or_else(|| entry.record(known));
    let features = (ours && sys.is_dir(&sysfs)).then(|| sys.list(&format!("{sysfs}/features")));
    // Quotas: sysfs has a qgroups directory while they're enabled.
    let has_quotas = || sys.is_dir(&format!("{sysfs}/qgroups"));

    // The mounts of a subvolume's own root: not binds of a directory in
    // one (ostree's /etc, its FSROOT /root/ostree/deploy/.../etc, carries
    // the same subvol=/root as /sysroot, and may come first).
    let roots = all.iter().copied().filter(|m| m.is_subvolume_root());
    let roots: Vec<&Mount> = roots.collect();
    let mounts = if roots.is_empty() { &all } else { &roots };
    let (asked, hung) = mount_to_ask(sys, ctx, mounts, &all);
    // (Nor is a property read through one that gave no answer.)
    let mut reach = mounts.clone();
    reach.retain(|m| !hung.contains(&m.target.as_str()));

    // The top level (subvolume 5, FS_TREE), where a mount reaches it, or
    // as read earlier through a mount of dump's own.
    let mut top_level = match uncovered_path(ctx.mounts, &reach, "") {
        Some(path) => top_level_json(sys, &path, features.as_deref()),
        None => entry.record(known_top).unwrap_or(Value::Null),
    };
    let mut subvolumes = Value::Null;
    let mut default = Value::Null;
    let mut qgroups = Value::Null;
    if let Some(m) = asked {
        subvolumes = subvolumes_json(sys, ctx, uuid, &m.target, &reach);
        default = default_json(sys, uuid, &m.target);
        if subvolumes.is_null() {
            warn_unlisted(sys, uuid, &m.target, &default);
        }
        if ours && has_quotas() {
            qgroups = qgroups_json(sys, uuid, &m.target);
        }
        // A top level that is mounted, but not seen (one whose mount only
        // gives no answer isn't hidden).
        if uncovered_path(ctx.mounts, mounts, "").is_none() && sys.privileged {
            if let Some(hidden) = btrfs_reachable_path(&all, "") {
                let (dev, features) = (&devs[0].b.name, features.as_deref());
                let read = hidden_top_level(sys, uuid, dev, &hidden, &subvolumes, features);
                top_level = read.unwrap_or(top_level);
            }
        }
    } else if let Some(m) = mounts.first() {
        let mut lost = "its subvolumes and its default subvolume";
        if ours && has_quotas() {
            lost = "its subvolumes, its default subvolume, its quota groups and limits";
            qgroups = Obj::new().set("error", "no mount reaches it").build();
        }
        match hung.first() {
            Some(h) => sys.warn(format!("btrfs {uuid}: no answer at {h} within the time limit (a hung NFS or FUSE mount above it?): {lost} aren't recorded; dump again once it answers")),
            None => sys.warn(format!("btrfs {uuid}: another mount covers it at {}: {lost} aren't recorded; unmount what covers it and dump again", m.target)),
        }
    }
    let mut space = None;
    if let Some(m) = asked.filter(|_| sizes) {
        let default = default.get_u64("id");
        space = sizes_json(sys, ctx, uuid, m, &reach, default, &mut subvolumes);
        if let Some(space) = &mut space {
            let metadata = metadata_bytes(sys, &sysfs);
            space.put_some("metadata_bytes", metadata.filter(|_| ours));
        }
    }
    let quota_enabled = (ours && sys.is_dir(&sysfs)).then(has_quotas);

    let names: Vec<&str> = devs.iter().map(|d| d.b.name.as_str()).collect();
    Obj::new()
        .set("uuid", uuid.as_str())
        .set("label", devs.first().and_then(|d| d.fs_label()))
        .set("devices", names)
        .set_some("seeds", seeds.map(seeds_json))
        .set("mounted", !all.is_empty())
        .set("features", features)
        .set("allocation_profiles", allocation)
        .set("mounted_subvolumes", mounted_json(mounts))
        .set("subvolumes", subvolumes)
        .set("default_subvolume", default)
        .set("top_level", top_level)
        .set("quota_enabled", quota_enabled)
        .set("qgroups", qgroups)
        .set_some("space", space)
        .build()
}

/// The mount to ask a btrfs's commands at, one of MOUNTS or else of ALL, and
/// the mount points that gave no answer.  One that is what's there: where
/// another covers it (`crate::mounts::hidden`), that one's filesystem would
/// answer.  Any directory of this one will do, a file bound somewhere won't.
/// A covered place isn't even looked at, and any other within the time limit:
/// a dead network mount there, or above it, would hang.  One that gives no
/// answer is never asked, by no fallback either: btrfs would hang there too.
fn mount_to_ask<'a>(
    sys: &Sys,
    ctx: &Ctx<'_>,
    mounts: &[&'a Mount],
    all: &[&'a Mount],
) -> (Option<&'a Mount>, Vec<&'a str>) {
    // autorewritten
    let is_hidden = |m: &Mount| crate::mounts::hidden(ctx.mounts, m);
    let mut hung = Vec::new();
    for &m in mounts.iter().chain(all) {
        let at = m.target.as_str();
        if is_hidden(m) || hung.contains(&at) {
            continue;
        }
        match sys.look_within(at, None, Path::is_dir) {
            Some(true) => return (Some(m), hung),
            Some(false) => {}
            None => hung.push(at),
        }
    }
    // None is a directory: the first all the same, where it can be asked.
    let first = mounts.first().copied();
    let first = first.filter(|m| !is_hidden(m) && !hung.contains(&m.target.as_str()));
    (first, hung)
}

/// The subvolumes of the btrfs UUID, as listed at the mount point AT, each
/// with whether it is read-only and its properties, read where a mount of
/// REACH shows it.  Null when the list failed.
fn subvolumes_json(sys: &Sys, ctx: &Ctx<'_>, uuid: &str, at: &str, reach: &[&Mount]) -> Value {
    // autorewritten
    let list = ["subvolume", "list", "-a", "-p", "-u", "-q", at];
    let Ok(out) = sys.run_slow("btrfs", &list) else {
        return Value::Null;
    };
    let id_of = |subvolume: &Value| subvolume.get_u64("id");
    // The read-only ones' IDs; None when that list failed.
    let readonly = sys.run_slow("btrfs", &["subvolume", "list", "-a", "-r", at]);
    let readonly = readonly.ok().map(|out| {
        let listed = out.lines().filter_map(parse_btrfs_subvol_line);
        listed
            .filter_map(|s| id_of(&s))
            .collect::<std::collections::HashSet<u64>>()
    });

    let mut subvolumes = Vec::new();
    let (mut ro_unread, mut compression_unread) = (Vec::new(), Vec::new());
    for mut subvolume in out.lines().filter_map(parse_btrfs_subvol_line) {
        let id = id_of(&subvolume).unwrap_or(0);
        let path = subvolume.get_str("path").map(str::to_string);
        let ro = readonly.as_ref().map(|ids| ids.contains(&id));
        let shown = path.as_deref();
        let shown = shown.and_then(|p| uncovered_path(ctx.mounts, reach, p));
        let (properties, unread) = match shown {
            Some(shown) => {
                let (properties, unread) = btrfs_properties(sys, &shown, ro, false);
                (properties.build(), unread)
            }
            None => (Value::Null, false),
        };
        // Without the list, its own property says it.
        let ro = ro.or_else(|| ro_property(&properties));
        if let Value::Obj(o) = &mut subvolume {
            o.push(("readonly".into(), ro.into()));
            o.push(("properties".into(), properties));
            if unread {
                o.push((COMPRESSION_UNREAD.into(), true.into()));
            }
        }
        subvolumes.push(subvolume);
        let name = || path.clone().unwrap_or_else(|| format!("ID {id}"));
        if ro.is_none() {
            ro_unread.push(name());
        }
        if unread {
            compression_unread.push(name());
        }
    }
    if !ro_unread.is_empty() {
        sys.warn(format!("btrfs {uuid}: `btrfs subvolume list -r` and `btrfs property get` failed: whether {} is read-only isn't recorded", some_of(&ro_unread)));
    }
    if !compression_unread.is_empty() {
        sys.warn(format!("btrfs {uuid}: `btrfs property get` failed: the compression property of {} isn't recorded", some_of(&compression_unread)));
    }
    Value::Arr(subvolumes)
}

/// The default subvolume of the btrfs UUID, mounted at AT, as btrfs prints
/// it where that is no line of a list; null, and a warning, when it couldn't
/// be read.
fn default_json(sys: &Sys, uuid: &str, at: &str) -> Value {
    // autorewritten
    match sys.run_slow("btrfs", &["subvolume", "get-default", at]) {
        Ok(out) => {
            let out = out.trim();
            parse_btrfs_subvol_line(out).unwrap_or_else(|| out.into())
        }
        Err(why) => {
            sys.warn(format!("btrfs {uuid}: `btrfs subvolume get-default {at}` {why}: its default subvolume isn't recorded"));
            Value::Null
        }
    }
}

/// Says that the subvolumes of the btrfs UUID couldn't be listed at AT.
/// Without its list, load can't make them (NixOS's btrfs is in
/// /run/current-system/sw/bin, Guix's in /run/current-system/profile/sbin).
/// It makes those the mounts name, but refuses a DEFAULT that isn't in the
/// list.
fn warn_unlisted(sys: &Sys, uuid: &str, at: &str, default: &Value) {
    let text = format!(
        "btrfs {uuid}: `btrfs subvolume list {at}` failed or btrfs isn't installed: its subvolumes aren't listed"
    );
    match default.get_u64("id") {
        Some(id) if id != 5 => sys.warn_refused(format!("{text}, its default (ID {id}) among them: bko-holt load refuses this layout; dump and back up again once that command works"), None),
        _ => sys.warn(text),
    }
}

/// The quota groups of the btrfs UUID, mounted at AT.
fn qgroups_json(sys: &Sys, uuid: &str, at: &str) -> Value {
    let show = ["qgroup", "show", "-p", "-r", "-e", "--raw", at];
    match sys.run_slow("btrfs", &show) {
        Ok(out) => parse_btrfs_qgroups(&out).into(),
        Err(why) => {
            sys.warn(format!("btrfs {uuid}: `btrfs qgroup show {at}` {why}: its quota groups and limits aren't recorded, and a restore turns quotas on without them"));
            Obj::new().set("error", "btrfs qgroup show failed").build()
        }
    }
}

/// The seed devices a btrfs is built on.
fn seeds_json(seeds: &[Seed]) -> Vec<Obj> {
    let one = |s: &Seed| {
        let o = Obj::new().set("uuid", s.uuid.as_str());
        o.set("device", s.device.as_str())
    };
    seeds.iter().map(one).collect()
}

/// Which subvolume MOUNTS have where, by mount point: the mount order isn't
/// the layout's.
fn mounted_json(mounts: &[&Mount]) -> Vec<Obj> {
    let of = |m: &&Mount| (m.target.clone(), m.btrfs_subvol());
    let mut mounted: Vec<_> = mounts.iter().map(of).collect();
    mounted.sort();
    mounted
        .into_iter()
        .map(|(target, subvol)| Obj::new().set("target", target).set("subvol", subvol))
        .collect()
}

/// The bytes of metadata a mounted btrfs has in use, one copy of them.
fn metadata_bytes(sys: &Sys, sysfs: &str) -> Option<u64> {
    sys.read_u64(&format!("{sysfs}/allocation/metadata/bytes_used"))
}

/// How much the subvolumes of the btrfs UUID hold (`crate::btrfs_sizes`),
/// read at the mount AT: each one's into its entry of SUBVOLS (`space`), and
/// the whole's, as it goes into the btrfs's own `space`.  DEFAULT is the default
/// subvolume's ID.  None where nothing measures (`Sys::btrfs_trees`).
fn sizes_json(
    sys: &Sys,
    ctx: &Ctx<'_>,
    uuid: &str,
    at: &Mount,
    reach: &[&Mount],
    default: Option<u64>,
    subvols: &mut Value,
) -> Option<Obj> {
    // autorewritten
    use crate::btrfs_sizes::{Bytes, Measured, measure};
    let open = sys.btrfs_trees?;
    let work = to_measure(ctx, reach, default, subvols);

    let left = sys.sizes_left.get();
    let began = std::time::Instant::now();
    let measured = if sys.privileged {
        let free = crate::load::kernelfs::available_kib(sys).map(|kib| kib * 1024);
        let subjects = work.iter().map(|w| w.subject.clone()).collect();
        measure(open, sys.p(&at.target), subjects, left, free)
    } else {
        Measured {
            held: vec![None; work.len()],
            why: Some("the dump wasn't run as root".into()),
            ..Measured::default()
        }
    };
    let took = began.elapsed();
    sys.sizes_left.set(left.saturating_sub(took));
    if let Some(why) = &measured.why {
        sys.warn(format!("btrfs {uuid}: how much its subvolumes hold isn't all recorded ({why}): bko-holt load then can't always say before it writes whether they fit another disk"));
    }

    // Of the live ones together: unknown once one of them wasn't measured.
    let mut live = Some(Bytes::default());
    let mut compressed = false;
    for (Work { entry, subject, .. }, held) in work.iter().zip(&measured.held) {
        if subject.live {
            live = live.zip(*held).map(|(sum, held)| Bytes {
                data: sum.data + held.full.data,
                disk: sum.disk + held.full.disk,
            });
            compressed |= held.is_some_and(|h| h.compressed);
        }
        let Some(held) = held else { continue };
        let entry = entry.and_then(|i| subvols.as_array_mut()?.get_mut(i));
        if let Some(Value::Obj(o)) = entry {
            o.push(("space".into(), held_json(subject, held).build()));
        }
    }
    // One that is compressed says so for all of them, whatever wasn't measured.
    let compressed = (compressed || live.is_some()).then_some(compressed);
    let whole = Obj::new()
        .set("live_bytes", live.map(|b| b.data))
        .set("live_disk_bytes", live.map(|b| b.disk))
        .set("live_sure_bytes", measured.live_sure)
        .set("live_compressed", compressed)
        .set("secs", took.as_secs())
        .set("why", measured.why);
    Some(whole)
}

/// The `space` of SUBJECT, a subvolume that holds HELD.
fn held_json(subject: &crate::btrfs_sizes::Subject, held: &crate::btrfs_sizes::Held) -> Obj {
    // autorewritten
    let space = Obj::new()
        .set("live", subject.live)
        .set("seen", subject.seen)
        .set("full_bytes", held.full.data)
        .set("full_disk_bytes", held.full.disk)
        .set("has_files", held.files);
    if subject.live {
        return space;
    }
    space
        .set("adds_bytes", held.adds.data)
        .set("adds_disk_bytes", held.adds.disk)
        .set("adds_most_bytes", held.adds_most.data)
        .set("adds_most_disk_bytes", held.adds_most.disk)
        .set("made_from", subject.base)
}

/// A subvolume to measure.
struct Work {
    /// Which entry of the btrfs's list it is; None: the top level.
    entry: Option<usize>,
    /// Its place among those that load makes after the main restore.
    made: Option<usize>,
    subject: crate::btrfs_sizes::Subject,
}

/// What to measure of a btrfs with the subvolumes SUBVOLS, DEFAULT the default one's
/// ID, in this order.
/// First what the main restore writes in any case: what the mounts REACH show
/// but for snapshots.  Then the snapshots that load makes after it
/// (`crate::load::shared`), in its order, each by what it hasn't from what it
/// is made from; then what no mount shows.
fn to_measure(ctx: &Ctx<'_>, reach: &[&Mount], default: Option<u64>, subvols: &Value) -> Vec<Work> {
    // autorewritten
    // (Not all of the list's lines give one: the place in the list goes along.)
    let listed = subvols.as_array().into_iter().flatten().enumerate();
    let (places, all): (Vec<usize>, Vec<_>) = listed
        .filter_map(|(i, v)| Some((i, crate::load::space::sub_of(v)?)))
        .unzip();
    let restore = Restore::new(ctx, reach, default, &all);

    let mut work = Vec::new();
    let top = restore.subject(crate::btrfs_sizes::TOP_LEVEL, "");
    if top.live {
        work.push(Work {
            entry: None,
            made: None,
            subject: top,
        });
    }
    for (place, s) in places.into_iter().zip(&all) {
        // One whose line says no ID can't be asked for.
        let Some(id) = s.id else { continue };
        work.push(Work {
            entry: Some(place),
            made: restore.made(&s.path),
            subject: restore.subject(id, &s.path),
        });
    }
    work.sort_by_key(|w| {
        let made = w.made.unwrap_or(usize::MAX);
        (w.entry.is_some(), !w.subject.live, made, w.subject.id)
    });
    work
}

/// How load will restore a btrfs's subvolumes, which go by their paths here.
struct Restore<'a> {
    ctx: &'a Ctx<'a>,
    reach: &'a [&'a Mount],
    all: &'a [crate::load::shared::Sub],
    /// Those of REACH that no other mount hides, as load has them.
    mounts: Vec<crate::load::shared::Mount>,
    after: crate::load::shared::Plan,
}

impl<'a> Restore<'a> {
    fn new(
        ctx: &'a Ctx<'a>,
        reach: &'a [&'a Mount],
        default: Option<u64>,
        all: &'a [crate::load::shared::Sub],
    ) -> Self {
        // autorewritten
        use crate::load::shared;
        let mounts: Vec<shared::Mount> = reach
            .iter()
            .filter(|m| !crate::mounts::hidden(ctx.mounts, m))
            .map(|m| shared::Mount {
                target: m.target.clone(),
                subvol: crate::covered::bare(&m.btrfs_subvol().unwrap_or_default()),
            })
            .collect();
        let others: Vec<String> = ctx.mounts.iter().map(|m| m.target.clone()).collect();
        // As load plans it, which may restore some in full after all, and knows more of
        // what the system needs (fstab, the boot entries): then the order is another, and
        // what each adds an estimate.
        let started = all.iter().filter(|s| s.id.is_some() && s.id == default);
        let started = started.map(|s| s.path.clone()).collect();
        let facts = shared::Facts {
            all,
            is_needed: &|at| crate::load::elsewhere::for_the_boot(&Value::Null, at),
            not_held: &|_| None,
            is_part: &|_| false,
            needs_id: &|_| None,
            line_ids: &BTreeSet::new(),
            is_live: &|path, readonly| shared::is_live(&started, path, readonly),
            in_row: &shared::InRow::new(),
            // (Load finds that out from these figures.)
            is_short: false,
        };
        let after = shared::plan_mounted(all, &mounts, &others, &facts);
        Self {
            ctx,
            reach,
            all,
            mounts,
            after,
        }
    }

    /// The place of PATH among what load makes after the main restore: a
    /// snapshot's, or that of the one it lies in.
    fn made(&self, path: &str) -> Option<usize> {
        self.after
            .shared
            .iter()
            .position(|s| s.path == path || s.children.iter().any(|c| c.path == path))
    }

    /// What load makes PATH from, and what it clones from.
    fn sources(&self, path: &str) -> (Option<&str>, Option<&str>) {
        // autorewritten
        let Some(made) = self.made(path).map(|i| &self.after.shared[i]) else {
            return (None, None);
        };
        let base = if made.path == path {
            Some(made.base.as_str())
        } else {
            let child = made.children.iter().find(|c| c.path == path);
            child.and_then(|c| c.base.as_deref())
        };
        let clone_from = made.clone_from.as_ref();
        (base, clone_from.map(|(_, subvolume)| subvolume.as_str()))
    }

    /// Whether the system needs a mount of PATH to start; None: it has none.
    fn boots(&self, path: &str) -> Option<bool> {
        self.mounts
            .iter()
            .filter(|m| m.subvol == path)
            .map(|m| crate::load::elsewhere::for_the_boot(&Value::Null, &m.target))
            .reduce(|a, b| a || b)
    }

    /// Whether PATH is or lies in a copy that a mount shows: that isn't the
    /// live system's where that starts without it, however load restores it.
    fn is_copy(&self, path: &str) -> bool {
        // autorewritten
        let holds = |s: &crate::load::shared::Sub| {
            let rest = path.strip_prefix(&s.path);
            rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
        };
        self.boots(path) != Some(true)
            && self.all.iter().any(|s| {
                holds(s)
                    && (s.readonly || crate::load::shared::timeshift_name(&s.path).is_some())
                    && self.boots(&s.path) == Some(false)
            })
    }

    fn id_of(&self, path: &str) -> Option<u64> {
        if path.is_empty() {
            return Some(crate::btrfs_sizes::TOP_LEVEL);
        }
        self.all.iter().find(|s| s.path == path)?.id
    }

    /// The subvolume PATH, whose ID is ID, as something to measure.
    fn subject(&self, id: u64, path: &str) -> crate::btrfs_sizes::Subject {
        // autorewritten
        let shown = uncovered_path(self.ctx.mounts, self.reach, path);
        let copy = self.is_copy(path);
        let live = shown.is_some() && !copy && self.made(path).is_none();
        let mut mount_points = Vec::new();
        if let Some(dir) = shown.as_deref().filter(|_| live || copy) {
            let dir = dir.trim_end_matches('/');
            let below = |m: &'a Mount| m.target.strip_prefix(dir)?.strip_prefix('/');
            let below = self.ctx.mounts.iter().filter_map(below);
            mount_points.extend(below.filter(|p| !p.is_empty()).map(str::to_string));
        }
        let (base, clone_from) = self.sources(path);
        crate::btrfs_sizes::Subject {
            id,
            live,
            seen: shown.is_some(),
            mount_points,
            base: base.and_then(|path| self.id_of(path)),
            clone_from: clone_from.and_then(|path| self.id_of(path)),
        }
    }
}

/// The btrfs mounts of DEVS.
fn mounts_of<'a>(sys: &Sys, ctx: &Ctx<'a>, devs: &[&Dev]) -> Vec<&'a Mount> {
    let is_on = |m: &Mount, d: &Dev| ctx.resolve(sys, &m.source).as_ref() == Some(&d.b.name);
    let mounts = ctx.mounts.iter().filter(|m| m.fstype == "btrfs");
    mounts
        .filter(|m| devs.iter().any(|d| is_on(m, d)))
        .collect()
}

/// Where a subvolume (its path from the top level, as `btrfs subvolume list
/// -a` prints it) can be reached through one of the filesystem's mounts.
/// Only a mount of a subvolume's own root counts: a bind of a directory
/// inside one has the subvolume's subvol= but not its contents at its top.
pub fn btrfs_reachable_path(mounts: &[&Mount], path: &str) -> Option<String> {
    // autorewritten
    let path = path.strip_prefix("<FS_TREE>/").unwrap_or(path);
    let path = path.trim_matches('/');
    let mut roots = mounts.iter().filter(|m| m.is_subvolume_root());
    roots.find_map(|m| {
        let subvol = crate::covered::bare(&m.btrfs_subvol().unwrap_or_default());
        if path == subvol {
            return Some(m.target.clone());
        }
        let below = if subvol.is_empty() {
            path
        } else {
            path.strip_prefix(&subvol)?.strip_prefix('/')?
        };
        Some(format!("{}/{below}", m.target.trim_end_matches('/')))
    })
}

/// `btrfs_reachable_path` through a mount where the subvolume is what's
/// there: not where another of ALL covers it (a tmpfs on /tmp, a subvolume),
/// whose own properties, or none, would be read for it.
fn uncovered_path(all: &[Mount], mounts: &[&Mount], path: &str) -> Option<String> {
    mounts.iter().find_map(|&m| {
        let place = btrfs_reachable_path(&[m], path)?;
        (!crate::mounts::hidden(all, m) && shows(all, m, &place)).then_some(place)
    })
}

/// Whether PATH, at or below M's mount point, shows M's own files, whatever
/// is mounted on the way to it.  A directory bound onto itself (systemd's
/// `ReadWritePaths=`) shows the same ones.
fn shows(all: &[Mount], m: &Mount, path: &str) -> bool {
    // autorewritten
    /// What of PATH follows the directory DIR, where it is that or below it.
    fn below<'a>(dir: &str, path: &'a str) -> Option<&'a str> {
        let rest = path.strip_prefix(dir.trim_end_matches('/'))?;
        (rest.is_empty() || rest.starts_with('/')).then_some(rest)
    }
    let mut m = m;
    // (More steps than mounts: their IDs run in a loop.)
    for _ in 0..=all.len() {
        // The first mount point the way to PATH meets on M.
        let on_the_way = all
            .iter()
            .filter(|n| n.parent == m.id && n.id != m.id && below(&n.target, path).is_some());
        let Some(next) = on_the_way.min_by_key(|n| n.target.len()) else {
            return true;
        };
        let shows_the_same = below(&m.target, &next.target).is_some_and(|rest| {
            let there = format!("{}{rest}", m.root.trim_end_matches('/'));
            next.devno == m.devno && next.root.trim_end_matches('/') == there.trim_end_matches('/')
        });
        if !shows_the_same {
            return false;
        }
        m = next;
    }
    false
}

/// A word of btrfs's as a number, where it is one; `-` is its null.
fn number_or_text(word: &str) -> Value {
    match word.parse::<u64>() {
        Ok(n) => Value::UInt(n),
        Err(_) if word == "-" => Value::Null,
        Err(_) => Value::from(word),
    }
}

/// `btrfs qgroup show -p -r -e --raw`: qgroupid, referenced, exclusive,
/// max referenced, max exclusive, parents, and (btrfs-progs 6.x) the path.
pub fn parse_btrfs_qgroups(out: &str) -> Vec<Value> {
    // autorewritten
    let bytes = |word: &str| match word {
        "none" => Value::Null,
        _ => number_or_text(word),
    };
    let qgroup = |line: &str| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [
            id,
            referenced,
            exclusive,
            max_referenced,
            max_exclusive,
            parents,
            path @ ..,
        ] = &words[..]
        else {
            return None;
        };
        if !id.contains('/') {
            return None;
        }
        // "-" (btrfs-progs 6) or "---" (older) when there's no parent.
        let parents: Vec<&str> = if parents.chars().all(|c| c == '-') {
            vec![]
        } else {
            parents.split(',').collect()
        };
        let qgroup = Obj::new()
            .set("qgroupid", *id)
            .set("referenced", bytes(referenced))
            .set("exclusive", bytes(exclusive))
            .set("max_referenced", bytes(max_referenced))
            .set("max_exclusive", bytes(max_exclusive))
            .set("parents", parents)
            .set("path", (!path.is_empty()).then(|| path.join(" ")));
        Some(qgroup.build())
    };
    // They come after the line of dashes under the columns' names.
    out.lines()
        .skip_while(|line| !line.trim_start().starts_with("--"))
        .skip(1)
        .filter_map(qgroup)
        .collect()
}

/// "ID 256 gen 10 parent 5 top level 5 `parent_uuid` - `received_uuid` - uuid ... path @rootfs"
pub fn parse_btrfs_subvol_line(line: &str) -> Option<Value> {
    // autorewritten
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.first() != Some(&"ID") {
        return None;
    }
    let mut subvolume = Obj::new();
    let mut rest = &words[..];
    while let [key, value, after @ ..] = rest {
        match (*key, *value) {
            ("path", _) => {
                // (With all the white space that is in a name.)
                let path = line.split_once(" path ").map(|(_, path)| path);
                subvolume.put("path", path);
                break;
            }
            ("top", "level") => {
                let (id, after) = after.split_first().unwrap_or((&"", &[]));
                subvolume.put("top_level", number_or_text(id));
                rest = after;
            }
            _ => {
                subvolume.put(&key.to_ascii_lowercase(), number_or_text(value));
                rest = after;
            }
        }
    }
    Some(subvolume.build())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::btrfs_sizes::Open;
    use crate::btrfs_sizes::fake::{Fake, X};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// The partition NAME with a btrfs UUID on it, whose superblock says
    /// DETAILS too.
    fn dev(name: &str, uuid: &str, details: &str) -> Dev {
        // autorewritten
        let Ok(Value::Obj(details)) = crate::json::parse(details) else {
            panic!("{details}");
        };
        Dev {
            b: crate::blockdev::BlockDev {
                name: name.into(),
                kind: Kind::Partition,
                ..Default::default()
            },
            contents: vec![crate::probe::Content {
                kind: "btrfs".into(),
                usage: "filesystem",
                uuid: Some(uuid.into()),
                label: Some(format!("on {name}")),
                version: None,
                details: Obj(details),
                extra: None,
            }],
            read_ok: true,
            table: None,
            boot_code: None,
            partition_boot_code: None,
            first_partition_lba: None,
            fat_itself: false,
            code_only: false,
            beside: vec![],
            hidden: None,
        }
    }

    /// The mounts of LINES, each "ID PARENT FSROOT TARGET DEVICE SUBVOL" (with
    /// a SUBVOL of `-`, a tmpfs).
    fn mounts(lines: &[&str]) -> Vec<Mount> {
        // autorewritten
        let mount = |line: &&str| {
            let words: Vec<&str> = line.split(' ').collect();
            let [id, parent, root, target, device, subvol] = words[..] else {
                panic!("{line}");
            };
            let (devno, rest) = match subvol {
                "-" => ("0:9", format!("tmpfs {device} rw")),
                _ => ("0:30", format!("btrfs /dev/{device} rw,subvol={subvol}")),
            };
            format!("{id} {parent} {devno} {root} {target} rw - {rest}\n")
        };
        crate::mounts::parse_mountinfo(&lines.iter().map(mount).collect::<String>())
    }

    fn runner(answers: &[(&str, &str)]) -> FakeRunner {
        let none = FakeRunner::default();
        answers.iter().fold(none, |r, (cmd, out)| r.with(cmd, out))
    }

    fn sys(t: &Tree, answers: &[(&str, &str)]) -> Sys {
        Sys::new(t.root(), Box::new(runner(answers)), true)
    }

    /// storage.btrfs of DEVS and the mounts of LINES, without sizes.
    fn report(s: &Sys, devs: &[Dev], lines: &[&str]) -> Value {
        let mounts = &mounts(lines);
        btrfs_json(s, &Ctx { devs, mounts }, &BTreeMap::new(), &[], &[], false)
    }

    /// KEYS of V, on one line.
    fn text(v: &Value, keys: &[&str]) -> String {
        v.at(keys).map_or("no such key".into(), Value::compact)
    }

    fn names(devs: &[&Dev]) -> Vec<String> {
        devs.iter().map(|d| d.b.name.clone()).collect()
    }

    const LIST: &str = "btrfs subvolume list -a -p -u -q /";
    const LIST_RO: &str = "btrfs subvolume list -a -r /";
    const DEFAULT: &str = "btrfs subvolume get-default /";
    const QGROUPS: &str = "btrfs qgroup show -p -r -e --raw /";

    // Properties and the top level.

    /// A `property get -t i` that fails leaves the compression "not read",
    /// unless the subvolume's place is gone (deleted since the list).  A
    /// look there that gets no answer (a hung NFS mount above it) isn't
    /// "gone": not read.
    #[test]
    fn a_hung_look_is_not_read() {
        // autorewritten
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

    /// The subvolume's own properties come first, or the flag that the list
    /// gave in their place; of a key said twice the later value stays, at the
    /// first one's place.  Only the compression can be "not read".
    #[test]
    fn properties_as_btrfs_prints_them() {
        // autorewritten
        const RO: &str = "btrfs property get -t s /sub";
        const COMPRESSION: &str = "btrfs property get -t i /sub";
        let t = Tree::new("btrfs-props");
        t.dir("/sub");
        let get = |answers: &[(&str, &str)], ro: Option<bool>| {
            let r = runner(answers);
            let calls = r.calls.clone();
            let s = Sys::new(t.root(), Box::new(r), true);
            let (props, unread) = btrfs_properties(&s, "/sub", ro, false);
            (props.build().compact(), unread, calls.take().len())
        };
        let both = [
            (RO, " a=1 \nno property\nro=false\n"),
            (COMPRESSION, "compression=zstd=9\na=2\n"),
        ];
        let said = r#"{"a":"2","ro":"false","compression":"zstd=9"}"#;
        assert_eq!(get(&both, None), (said.into(), false, 2));
        let said = r#"{"ro":"true","compression":"zstd=9","a":"2"}"#;
        assert_eq!(get(&both, Some(true)), (said.into(), false, 1));
        let said = r#"{"compression":"zstd=9","a":"2"}"#;
        assert_eq!(get(&both[1..], None), (said.into(), false, 2));
        assert_eq!(get(&[], Some(false)), (r#"{"ro":"false"}"#.into(), true, 1));
    }

    /// What isn't known of a top level is null, and said; its size is asked
    /// for only where the btrfs has compressed with zstd.
    #[test]
    fn top_level_records() {
        // autorewritten
        const RO: &str = "btrfs property get -t s /top";
        const COMPRESSION: &str = "btrfs property get -t i /top";
        const SIZE: &str = "du -sxb /top";
        let t = Tree::new("btrfs-top");
        t.dir("/top");
        let read = |answers: &[(&str, &str)], features: Option<&str>| {
            let s = sys(&t, answers);
            let features = features.map(|f| vec!["raid56".to_string(), f.to_string()]);
            let v = top_level_json(&s, "/top", features.as_deref());
            (v.compact(), s.warnings())
        };
        let all = [(RO, "ro=true\n"), (COMPRESSION, ""), (SIZE, "4096\t/top\n")];
        let known = |bytes: &str| {
            format!(
                r#"{{"readonly":true,"properties":{{"ro":"true"}},"uncompressed_bytes":{bytes}}}"#
            )
        };
        let zstd = Some("compress_zstd");
        assert_eq!(read(&all, zstd), (known("4096"), vec![]));
        assert_eq!(read(&all, Some("compress_lzo")), (known("null"), vec![]));
        assert_eq!(read(&all, None), (known("null"), vec![]));
        // Anything but "true" is no.
        let (v, warnings) = read(&[(RO, "ro=1\n"), (COMPRESSION, "")], None);
        assert_eq!(
            v,
            r#"{"readonly":false,"properties":{"ro":"1"},"uncompressed_bytes":null}"#
        );
        assert_eq!(warnings, Vec::<String>::new());

        let (v, warnings) = read(&[(SIZE, "du: no\n")], zstd);
        assert_eq!(
            v,
            r#"{"readonly":null,"properties":{},"uncompressed_bytes":null,"compression_unread":true}"#
        );
        assert_eq!(
            warnings,
            [
                "btrfs at /top: `btrfs property get` failed: whether its top level is read-only isn't recorded",
                "btrfs at /top: `du -sxb` failed: what its files take uncompressed isn't recorded, so bko-holt load can't check that they fit",
                "btrfs at /top: `btrfs property get` failed: its top level's compression property isn't recorded",
            ]
        );
    }

    #[test]
    fn the_first_five_names() {
        let of = |n: usize| some_of(&["a", "b", "c", "d", "e", "f", "g"].map(String::from)[..n]);
        assert_eq!(of(0), "");
        assert_eq!(of(1), "a");
        assert_eq!(of(5), "a, b, c, d, e");
        assert_eq!(of(6), "a, b, c, d, e and 1 more");
        assert_eq!(of(7), "a, b, c, d, e and 2 more");
    }

    /// A profile is a directory; the files beside it are figures.
    #[test]
    fn allocation_profiles() {
        // autorewritten
        let t = Tree::new("btrfs-allocation");
        t.dir("/sys/fs/btrfs/u1/allocation/data/single")
            .dir("/sys/fs/btrfs/u1/allocation/metadata/dup")
            .dir("/sys/fs/btrfs/u1/allocation/metadata/raid1")
            .file("/sys/fs/btrfs/u1/allocation/metadata/bytes_used", "7\n");
        let s = sys(&t, &[]);
        let of = |uuid: &str| btrfs_allocation(&s, uuid).map(|v| v.compact());
        assert_eq!(
            of("u1").as_deref(),
            Some(r#"{"data":["single"],"metadata":["dup","raid1"],"system":[]}"#)
        );
        assert_eq!(of("u2"), None);
    }

    /// Files of a hidden top level's own are those beside the subvolumes and
    /// the directories that lead to one.
    #[test]
    fn a_hidden_top_levels_own_files() {
        // autorewritten
        const AT: &str = "/run/bko-holt/btrfs-u1";
        const MOUNT: &str =
            "mount -t btrfs -o ro,noexec,nodev,nosuid,subvolid=5 /dev/sda1 /run/bko-holt/btrfs-u1";
        const UMOUNT: &str = "umount /run/bko-holt/btrfs-u1";
        let paths = ["@", "<FS_TREE>/<FS_TREE>/snaps/old/1"].map(|p| Obj::new().set("path", p));
        let listed = Value::from(paths.to_vec());
        let own = |files: &[&str], listed: &Value| {
            let t = Tree::new("btrfs-own-files");
            t.dir(&format!("{AT}/@/etc"))
                .dir(&format!("{AT}/snaps/old/1/etc"));
            for f in files {
                t.file(&format!("{AT}/{f}"), "");
            }
            let s = sys(&t, &[(MOUNT, ""), (UMOUNT, "")]);
            let top = hidden_top_level(&s, "u1", "sda1", "/top", listed, None).unwrap();
            let (last, own) = top.as_object().unwrap().last().unwrap();
            assert_eq!(last, "own_files");
            own.as_bool().unwrap()
        };
        assert!(!own(&[], &listed));
        assert!(!own(&["@/file", "snaps/old/1/file"], &listed));
        for file in ["file", "@2/file", "snaps/file", "snaps/old/10/file"] {
            assert!(own(&[file], &listed), "{file}");
        }
        // Where the list failed, any name may be a file's.
        assert!(own(&[], &Value::Null));

        let t = Tree::new("btrfs-own-files");
        let s = sys(&t, &[]);
        assert!(hidden_top_level(&s, "u1", "sda1", "/top", &listed, None).is_none());
        assert_eq!(
            s.warnings(),
            [
                "btrfs u1: a read-only mount of its top level, which another mount hides at /top, failed at /run/bko-holt/btrfs-u1: files that it has outside its subvolumes would be in no backup"
            ]
        );
    }

    // Devices, seeds and copies.

    /// A seed is a seeding device of another btrfs that sysfs lists with this
    /// one's.
    #[test]
    fn seeds_and_their_warnings() {
        // autorewritten
        let t = Tree::new("btrfs-seeds");
        for d in ["sda1", "sdb1", "sdc1", "sdd1", "sdz1"] {
            t.file(&format!("/sys/fs/btrfs/u1/devices/{d}"), "");
        }
        t.file("/sys/fs/btrfs/u2/devices/sdd1", "");
        let seeding = r#"{"seeding": true}"#;
        let devs = [
            dev("sda1", "u1", seeding),
            dev("sdb1", "s2", seeding),
            dev("sdc1", "s1", seeding),
            dev("sdd1", "u2", "{}"),
        ];
        let warnings = |lines: &[&str], dm: &str, source: &str| {
            let mounts = mounts(lines);
            let ctx = Ctx {
                devs: &devs,
                mounts: &mounts,
            };
            let s = sys(&t, &[]);
            let built = built_on_seeds(&s, &ctx);
            assert_eq!(built.keys().collect::<Vec<_>>(), ["u1"]);
            let seeds = built["u1"].iter();
            let seeds: Vec<_> = seeds.map(|s| (&s.uuid[..], &s.device[..])).collect();
            assert_eq!(seeds, [("s2", "sdb1"), ("s1", "sdc1")]);
            let source = BackupSource {
                path: "/".into(),
                from: None,
                device: Some(source.into()),
                fstype: "btrfs".into(),
                source: String::new(),
                subvol: None,
                mount: None,
                note: None,
            };
            let dm = crate::json::parse(dm).unwrap();
            warn_seeds(&s, &ctx, &built, &[dm], &[source]);
            s.warnings()
        };
        let line = |at: &str, seed: &str, has: &str, first: &str, dev: &str, on: &str| {
            format!(
                "btrfs u1, mounted at {at}, is built on the seed device {seed}: {has}a restore doesn't make that again, and stops before it wipes anything; to avoid that, {first}take the seed out (btrfs device remove /dev/{dev} {on}) and back up again"
            )
        };
        let has = "a backup has its files, but ";
        let (one, two) = ("sdb1 (btrfs s2)", "sdc1 (btrfs s1)");
        let root = "21 1 /@ / sda1 /@";
        let data = "22 21 /@data /data sda1 /@data";
        let over = "23 22 / /data none -";
        // Its own device or a seed is a source; one of the two is a raw volume.
        for source in ["sda1", "sdc1"] {
            assert_eq!(
                warnings(&[root], r#"{"name": "sdb1", "raw_volume": null}"#, source),
                [
                    line("/", one, has, "", "sdb1", "/"),
                    line("/", two, has, "", "sdc1", "/")
                ]
            );
        }
        let raw = r#"{"name": "sdb1", "raw_volume": {}}"#;
        assert_eq!(
            warnings(&[root], raw, "sdd1"),
            [line("/", two, "", "", "sdc1", "/")]
        );
        // One of its mounts is hidden, or all are.
        let first_hidden = [data, over, root];
        assert_eq!(
            warnings(&first_hidden, raw, "sda1"),
            [line("/data", two, "", "", "sdc1", "/")]
        );
        let unmount = "unmount what hides it and ";
        assert_eq!(
            warnings(&first_hidden[..2], raw, "sda1"),
            [line("/data", two, "", unmount, "sdc1", "/data")]
        );
        assert_eq!(
            warnings(&[], raw, "sda1"),
            [line("MOUNTPOINT", two, has, "", "sdc1", "MOUNTPOINT")]
        );
    }

    /// What isn't a whole btrfs by itself: one of several devices, and what
    /// something is over, or over its disk.
    #[test]
    fn a_btrfs_alone_on_its_device() {
        // autorewritten
        let is_alone = |change: &dyn Fn(&mut Dev, &mut Dev)| {
            let mut disk = dev("sda", "u0", "{}");
            let mut d = dev("sda1", "u1", r#"{"num_devices": 1}"#);
            d.b.parent = Some("sda".into());
            change(&mut d, &mut disk);
            let devs = [disk, d];
            let ctx = Ctx {
                devs: &devs,
                mounts: &[],
            };
            alone(&ctx, &devs[1])
        };
        let over = || vec!["dm-0".to_string()];
        assert!(is_alone(&|_, _| ()));
        assert!(is_alone(&|d, _| d.b.kind = Kind::Disk));
        assert!(is_alone(&|d, disk| {
            // A disk that the dump doesn't know.
            d.b.parent = Some("sdb".into());
            disk.b.holders = over();
        }));
        assert!(!is_alone(&|_, disk| disk.b.holders = over()));
        assert!(!is_alone(&|d, _| d.b.holders = over()));
        assert!(!is_alone(&|d, _| d.b.kind = Kind::Dm));
        assert!(!is_alone(&|d, _| d.read_ok = false));
        assert!(!is_alone(&|d, _| d.contents.clear()));
        assert!(!is_alone(&|d, _| d.contents[0].details = Obj::new()));
        assert!(!is_alone(&|d, _| d.contents[0]
            .details
            .put("num_devices", 2u64)));
    }

    /// A copy is a device that sysfs doesn't list, with a listed one's devid.
    #[test]
    fn copies_of_a_btrfs_device() {
        // autorewritten
        let t = Tree::new("btrfs-copies");
        t.dir("/sys/fs/btrfs/u2/devices");
        for d in ["sdb", "sdd"] {
            // As sysfs has them, links; what they name doesn't matter.
            t.symlink(&format!("/sys/fs/btrfs/u1/devices/{d}"), "../gone");
        }
        let apart = |uuid: &str, change: &dyn Fn(&mut [Dev; 4]), lines: &[&str]| {
            let of = |name, devid| {
                let details = format!(r#"{{"num_devices": 2, "device": {{"devid": {devid}}}}}"#);
                dev(name, uuid, &details)
            };
            let mut devs = [of("sda", 1), of("sdb", 1), of("sdc", 2), of("sdd", 2)];
            change(&mut devs);
            let mounts = mounts(lines);
            let ctx = Ctx {
                devs: &devs,
                mounts: &mounts,
            };
            let of_it: Vec<&Dev> = devs.iter().collect();
            let found = copies_apart(&sys(&t, &[]), &ctx, uuid, &of_it);
            found.map(|(its, copies)| (names(&its).join(" "), names(&copies).join(" ")))
        };
        let are = |its: &str, copies: &str| Some((its.to_string(), copies.to_string()));
        let over = || vec!["dm-0".to_string()];
        let devid = |d: &mut Dev, id: u64| {
            let device = Obj::new().set("devid", id);
            d.contents[0].details.put("device", device);
        };
        assert_eq!(apart("u1", &|_| (), &[]), are("sdb sdd", "sda sdc"));
        // Not a copy: held, mounted by its name, or with a devid of its own.
        assert_eq!(
            apart("u1", &|d| d[0].b.holders = over(), &[]),
            are("sda sdb sdd", "sdc")
        );
        assert_eq!(
            apart("u1", &|_| (), &["21 1 / / sda /"]),
            are("sda sdb sdd", "sdc")
        );
        assert_eq!(
            apart("u1", &|d| devid(&mut d[2], 3), &[]),
            are("sdb sdc sdd", "sda")
        );
        let both_own = |d: &mut [Dev; 4]| {
            devid(&mut d[0], 3);
            devid(&mut d[2], 4);
        };
        assert_eq!(apart("u1", &both_own, &[]), None);
        // sysfs lists none of them, or doesn't have the btrfs.
        assert_eq!(apart("u2", &|_| (), &[]), None);
        assert_eq!(apart("u3", &|_| (), &[]), None);
    }

    /// By the layer after the two UUIDs in its dm UUID, or its holders'.
    #[test]
    fn a_thin_pools_own_devices() {
        // autorewritten
        let (vg, lv) = ("a".repeat(32), "b".repeat(32));
        let own = |uuids: &[&str]| {
            // Each holds the one before it.
            let of = |(i, uuid): (usize, &&str)| {
                let mut d = dev(&format!("dm-{i}"), "u1", "{}");
                d.b.dm_uuid = Some((*uuid).to_string());
                d.b.holders = (i > 0)
                    .then(|| format!("dm-{}", i - 1))
                    .into_iter()
                    .collect();
                d
            };
            let devs: Vec<Dev> = uuids.iter().enumerate().map(of).collect();
            let ctx = Ctx {
                devs: &devs,
                mounts: &[],
            };
            thin_pool_own(&ctx, &devs[devs.len() - 1])
        };
        let plain = format!("LVM-{vg}{lv}");
        let data = format!("{plain}-tdata");
        assert!(own(&[&data]));
        assert!(!own(&[&plain]));
        assert!(!own(&[&format!("{plain}-real")]));
        assert!(!own(&[&data[4..]]));
        assert!(own(&[&data, &plain]));
        assert!(!own(&[&data, &format!("LVM-{lv}{lv}")]));
        // A UUID that ends inside a character is none.
        let odd = format!("LVM-{}é", "a".repeat(31));
        assert!(!own(&[&odd]));
        assert!(!own(&[&data, &odd]));
    }

    // The report.

    /// All that is recorded of a mounted btrfs, its keys and the commands in
    /// their order.
    #[test]
    fn a_mounted_btrfs() {
        // autorewritten
        let t = Tree::new("btrfs-whole");
        t.dir("/srv")
            .dir("/sys/fs/btrfs/u1/allocation/data/single")
            .file("/sys/fs/btrfs/u1/features/raid56", "1")
            .dir("/sys/fs/btrfs/u1/qgroups");
        let r = runner(&[
            (
                LIST,
                "ID 256 gen 9 top level 5 path @\nID 257 gen 8 top level 5 path @srv\nID 258 gen 7 top level 5 path old\n",
            ),
            (LIST_RO, "ID 257 gen 8 top level 5 path @srv\n"),
            ("btrfs property get -t i /", "compression=zstd\n"),
            ("btrfs property get -t i /srv", ""),
            (DEFAULT, " ID 5 (FS_TREE)\n"),
            (QGROUPS, "--\n0/5 1 2 none 4 1/0\n"),
        ]);
        let calls = r.calls.clone();
        let s = Sys::new(t.root(), Box::new(r), true);
        let devs = [dev("sda1", "u1", "{}")];
        // The last shows a directory in @: no subvolume's own mount.
        let mounts = mounts(&[
            "21 1 /@ / sda1 /@",
            "22 21 /@srv /srv sda1 /@srv",
            "23 21 /@srv /home sda1 /@srv",
            "24 21 /@/x /etc sda1 /@",
        ]);
        let ctx = Ctx {
            devs: &devs,
            mounts: &mounts,
        };
        let seed = Seed {
            uuid: "s1".into(),
            device: "sdb1".into(),
        };
        let built = BTreeMap::from([("u1".to_string(), vec![seed])]);
        // (With the sizes, had anything measured them.)
        let v = btrfs_json(&s, &ctx, &built, &[], &[], true);
        let expected = [
            r#"[{"uuid":"u1","label":"on sda1","devices":["sda1"],"#,
            r#""seeds":[{"uuid":"s1","device":"sdb1"}],"mounted":true,"features":["raid56"],"#,
            r#""allocation_profiles":{"data":["single"],"metadata":[],"system":[]},"#,
            r#""mounted_subvolumes":[{"target":"/","subvol":"/@"},"#,
            r#"{"target":"/home","subvol":"/@srv"},{"target":"/srv","subvol":"/@srv"}],"#,
            r#""subvolumes":[{"id":256,"gen":9,"top_level":5,"path":"@","#,
            r#""readonly":false,"properties":{"ro":"false","compression":"zstd"}},"#,
            r#"{"id":257,"gen":8,"top_level":5,"path":"@srv","#,
            r#""readonly":true,"properties":{"ro":"true"}},"#,
            r#"{"id":258,"gen":7,"top_level":5,"path":"old","#,
            r#""readonly":false,"properties":null}],"#,
            r#""default_subvolume":{"id":5},"top_level":null,"quota_enabled":true,"#,
            r#""qgroups":[{"qgroupid":"0/5","referenced":1,"exclusive":2,"#,
            r#""max_referenced":null,"max_exclusive":4,"parents":["1/0"],"path":null}]}]"#,
        ];
        assert_eq!(v.compact(), expected.concat());
        assert_eq!(s.warnings(), Vec::<String>::new());
        assert_eq!(
            calls.take(),
            [
                LIST,
                LIST_RO,
                "btrfs property get -t i /",
                "btrfs property get -t i /srv",
                DEFAULT,
                QGROUPS
            ]
        );
    }

    /// Of one that isn't mounted: what was read of it earlier, and no warning.
    #[test]
    fn an_unmounted_btrfs() {
        // autorewritten
        let t = Tree::new("btrfs-unmounted");
        let s = sys(&t, &[]);
        let mut other = dev("sdc1", "u0", "{}");
        other.contents[0].kind = "ext4".into();
        let mut pools_own = dev("dm-0", "u1", "{}");
        pools_own.b.dm_uuid = Some(format!("LVM-{}-tdata", "a".repeat(64)));
        let devs = [
            dev("sda1", "u1", "{}"),
            dev("sdb1", "u1", "{}"),
            // Neither is a btrfs's device.
            other,
            pools_own,
        ];
        let ctx = Ctx {
            devs: &devs,
            mounts: &[],
        };
        let known = |uuid: &str, value: &str| Record {
            uuid: uuid.into(),
            dev: "sdz1".into(),
            value: value.into(),
        };
        let profiles = [known("u2", "no"), known("u1", "profiles")];
        let tops = [known("u1", "top"), known("u1", "later")];
        let v = btrfs_json(&s, &ctx, &BTreeMap::new(), &profiles, &tops, true);
        let expected = [
            r#"[{"uuid":"u1","label":"on sda1","devices":["sda1","sdb1"],"mounted":false,"#,
            r#""features":null,"allocation_profiles":"profiles","mounted_subvolumes":[],"#,
            r#""subvolumes":null,"default_subvolume":null,"top_level":"top","#,
            r#""quota_enabled":null,"qgroups":null}]"#,
        ];
        assert_eq!(v.compact(), expected.concat());
        assert_eq!(s.warnings(), Vec::<String>::new());
    }

    /// Two whole btrfs with one UUID, and a btrfs beside a copy of its device,
    /// are entries of their own, each with its own records: sysfs's are of the
    /// one that it lists.
    #[test]
    fn two_entries_with_one_uuid() {
        // autorewritten
        let t = Tree::new("btrfs-twins");
        t.dir("/sys/fs/btrfs/u1/qgroups")
            .file("/sys/fs/btrfs/u1/devices/sdb1", "")
            .file("/sys/fs/btrfs/u1/devices/sdd1", "");
        let known = |dev: &str| Record {
            uuid: "u1".into(),
            dev: dev.into(),
            value: dev.into(),
        };
        let known = [known("sdc1"), known("sda1")];
        let entries = |devs: &[Dev], lines: &[&str]| {
            let s = sys(&t, &[]);
            let mounts = &mounts(lines);
            let v = btrfs_json(
                &s,
                &Ctx { devs, mounts },
                &BTreeMap::new(),
                &known,
                &known,
                false,
            );
            let one = |e: &Value| {
                let keys = [
                    "devices",
                    "allocation_profiles",
                    "top_level",
                    "features",
                    "qgroups",
                ];
                keys.map(|k| text(e, &[k])).join(" ")
            };
            v.as_array().unwrap().iter().map(one).collect::<Vec<_>>()
        };
        let of_sysfs = r#"{"data":[],"metadata":[],"system":[]}"#;
        let whole = r#"{"num_devices": 1}"#;
        let twins = ["sda1", "sdb1", "sdc1"].map(|n| dev(n, "u1", whole));
        let failed = r#"{"error":"btrfs qgroup show failed"}"#;
        // A mounted one comes first.
        assert_eq!(
            entries(&twins, &["21 1 /@ / sdb1 /@"]),
            [
                format!(r#"["sdb1"] {of_sysfs} null [] {failed}"#),
                r#"["sda1"] "sda1" "sda1" null null"#.into(),
                r#"["sdc1"] "sdc1" "sdc1" null null"#.into(),
            ]
        );
        // The quotas are those of the one that sysfs lists.
        for lines in [
            &["21 1 /@ /a sda1 /@"][..],
            &["21 1 /@ /a sda1 /@", "22 21 / /a none -"],
        ] {
            let first = &entries(&twins, lines)[0];
            assert_eq!(first, r#"["sda1"] "sda1" "sda1" null null"#);
        }
        let of_two = |name: &str, devid: u64| {
            let details = format!(r#"{{"num_devices": 2, "device": {{"devid": {devid}}}}}"#);
            dev(name, "u1", &details)
        };
        let copied = [of_two("sda1", 1), of_two("sdb1", 1), of_two("sdd1", 2)];
        assert_eq!(
            entries(&copied, &[]),
            [
                format!(r#"["sdb1","sdd1"] {of_sysfs} null [] null"#),
                r#"["sda1"] "sda1" "sda1" null null"#.into(),
            ]
        );
    }

    /// Without the list of the read-only ones each one's own property says it.
    /// What can't be said is named: by the path, or the ID of a line without
    /// one (0 where that is no number).
    #[test]
    fn subvolumes_that_cant_be_read() {
        // autorewritten
        let t = Tree::new("btrfs-unread");
        t.dir("/a").dir("/b");
        let s = sys(
            &t,
            &[
                (
                    LIST,
                    "ID 256 path @/a\nID 257 path @/b\nID 258\nID x path @/gone\nID none\nnoise\n",
                ),
                ("btrfs property get -t s /a", "ro=true\n"),
                ("btrfs property get -t i /b", "compression=no\n"),
                (DEFAULT, "ID 5"),
            ],
        );
        let v = report(&s, &[dev("sda1", "u1", "{}")], &["21 1 /@ / sda1 /@"]);
        let expected = [
            r#"[{"id":256,"path":"@/a","readonly":true,"properties":{"ro":"true"},"compression_unread":true},"#,
            r#"{"id":257,"path":"@/b","readonly":null,"properties":{"compression":"no"}},"#,
            r#"{"id":258,"readonly":null,"properties":null},"#,
            r#"{"id":"x","path":"@/gone","readonly":null,"properties":{}},"#,
            r#"{"id":"none","readonly":null,"properties":null}]"#,
        ];
        assert_eq!(text(&v, &["0", "subvolumes"]), expected.concat());
        assert_eq!(
            s.warnings(),
            [
                "btrfs u1: `btrfs subvolume list -r` and `btrfs property get` failed: whether @/b, ID 258, @/gone, ID 0 is read-only isn't recorded",
                "btrfs u1: `btrfs property get` failed: the compression property of @/a isn't recorded",
            ]
        );
    }

    /// Load refuses a default that isn't in the list, so not the top level.
    #[test]
    fn commands_that_fail() {
        // autorewritten
        let t = Tree::new("btrfs-failed");
        t.dir("/sys/fs/btrfs/u1/qgroups");
        let default = |said: Option<&str>| {
            let answers: Vec<_> = said.iter().map(|out| (DEFAULT, *out)).collect();
            let s = sys(&t, &answers);
            let v = report(&s, &[dev("sda1", "u1", "{}")], &["21 1 /@ / sda1 /@"]);
            assert_eq!(text(&v, &["0", "subvolumes"]), "null");
            assert_eq!(
                text(&v, &["0", "qgroups"]),
                r#"{"error":"btrfs qgroup show failed"}"#
            );
            let refused = s.restore_refused().map(Value::from);
            let refused = refused.map(|all| text(&all, &["0", "text"]));
            (text(&v, &["0", "default_subvolume"]), s.warnings(), refused)
        };
        let unlisted = "btrfs u1: `btrfs subvolume list /` failed or btrfs isn't installed: its subvolumes aren't listed";
        let no_quotas = "btrfs u1: `btrfs qgroup show /` failed: its quota groups and limits aren't recorded, and a restore turns quotas on without them";
        for (said, recorded) in [
            ("ID 5 (FS_TREE)\n", r#"{"id":5}"#),
            (" what?\n", r#""what?""#),
            ("", r#""""#),
        ] {
            let warnings = vec![unlisted.to_string(), no_quotas.to_string()];
            assert_eq!(default(Some(said)), (recorded.into(), warnings, None));
        }
        let (recorded, warnings, refused) = default(None);
        assert_eq!((&recorded[..], refused), ("null", None));
        let no_default = "btrfs u1: `btrfs subvolume get-default /` failed: its default subvolume isn't recorded";
        assert_eq!(warnings, [no_default, unlisted, no_quotas]);

        let (recorded, warnings, refused) = default(Some("ID 256 gen 7 top level 5 path @\n"));
        assert_eq!(recorded, r#"{"id":256,"gen":7,"top_level":5,"path":"@"}"#);
        let lost = format!(
            "{unlisted}, its default (ID 256) among them: bko-holt load refuses this layout; dump and back up again once that command works"
        );
        assert_eq!(refused, Some(Value::from(&lost).compact()));
        assert_eq!(warnings, [&lost, no_quotas]);
    }

    /// Where a btrfs is asked: the first mount that is a directory and what's
    /// there; none that is hidden, or once gave no answer.
    #[test]
    fn the_mount_that_is_asked() {
        // autorewritten
        let t = Tree::new("btrfs-asked");
        t.file("/file", "").dir("/a").dir("/b").dir("/hung/c");
        let asked = |lines: &[&str]| {
            let r = runner(&[]);
            let calls = r.calls.clone();
            let s = Sys::new(t.root(), Box::new(r), true).with_hung("/hung");
            report(&s, &[dev("sda1", "u1", "{}")], lines);
            let calls = calls.take();
            let list = "btrfs subvolume list -a -p -u -q ";
            let at = calls.iter().find_map(|c| c.strip_prefix(list));
            // Nor is a property asked for there.
            assert!(!calls.iter().any(|c| c.contains("/hung")), "{calls:?}");
            at.map(str::to_string)
        };
        let (a, b) = ("31 1 /@ /a sda1 /@", "32 1 /@b /b sda1 /@b");
        let file = "33 1 /@f /file sda1 /@f";
        let hung = "34 1 / /hung/c sda1 /";
        let dir_of_b = "35 1 /@b/x /b sda1 /@b";
        assert_eq!(asked(&[a, b]).as_deref(), Some("/a"));
        assert_eq!(asked(&[file, hung, b, a]).as_deref(), Some("/b"));
        // Hidden; and a directory of a subvolume, which will do at last.
        let over_a = "36 31 / /a none -";
        assert_eq!(asked(&[a, over_a, b]).as_deref(), Some("/b"));
        assert_eq!(asked(&[dir_of_b, a]).as_deref(), Some("/a"));
        assert_eq!(asked(&[dir_of_b, file]).as_deref(), Some("/b"));
        assert_eq!(asked(&[dir_of_b]).as_deref(), Some("/b"));
        // None is a directory: the first, if that answered.
        assert_eq!(asked(&[file]).as_deref(), Some("/file"));
        assert_eq!(asked(&[file, hung]).as_deref(), Some("/file"));
        assert_eq!(asked(&[hung, file]), None);
        assert_eq!(asked(&[hung]), None);
        assert_eq!(asked(&[a, over_a]), None);
        // Another btrfs's device, or no btrfs.
        assert_eq!(asked(&["31 1 /@ /a sdb1 /@"]), None);
        assert_eq!(asked(&["31 1 / /a /dev/sda1 -"]), None);
    }

    /// With no mount of a subvolume's own root, those there are.
    #[test]
    fn mounts_of_directories() {
        // autorewritten
        let t = Tree::new("btrfs-directories");
        let mounted = |lines: &[&str]| {
            let v = report(&sys(&t, &[]), &[dev("sda1", "u1", "{}")], lines);
            text(&v, &["0", "mounted_subvolumes"])
        };
        let (root, dir) = ("31 1 /@ / sda1 /@", "32 31 /@b/x /b sda1 /@b");
        let of_root = r#"[{"target":"/","subvol":"/@"}]"#;
        let of_dir = r#"[{"target":"/b","subvol":"/@b"}]"#;
        assert_eq!(mounted(&[dir, root]), of_root);
        assert_eq!(mounted(&[dir]), of_dir);
    }

    /// What is asked once may take long; one property for each subvolume must
    /// not.
    #[test]
    fn queries_that_may_take_long() {
        // autorewritten
        #[derive(Default)]
        struct Limits(std::rc::Rc<std::cell::RefCell<Vec<String>>>);
        impl crate::sys::Runner for Limits {
            fn run(&self, _: &str, args: &[&str]) -> Option<String> {
                self.0
                    .borrow_mut()
                    .push(format!("soon: {}", args.join(" ")));
                None
            }
            fn run_slow(&self, _: &str, args: &[&str]) -> Result<String, String> {
                let args = args.join(" ");
                let listed = args.starts_with("subvolume list -a -p");
                self.0.borrow_mut().push(args);
                listed
                    .then(|| "ID 256 path @".into())
                    .ok_or("failed".into())
            }
        }
        let t = Tree::new("btrfs-limits");
        t.dir("/top")
            .dir("/sys/fs/btrfs/u1/qgroups")
            .file("/sys/fs/btrfs/u1/features/compress_zstd", "1");
        let limits = Limits::default();
        let calls = limits.0.clone();
        let s = Sys::new(t.root(), Box::new(limits), true);
        let lines = ["21 1 / /top sda1 /", "22 1 /@ / sda1 /@"];
        report(&s, &[dev("sda1", "u1", "{}")], &lines);
        assert_eq!(
            calls.take(),
            [
                "property get -t s /top",
                "property get -t i /top",
                "-sxb /top",
                "subvolume list -a -p -u -q /top",
                "subvolume list -a -r /top",
                "soon: property get -t s /top/@",
                "soon: property get -t i /top/@",
                "subvolume get-default /top",
                "qgroup show -p -r -e --raw /top",
            ]
        );
    }

    /// One that no mount reaches: why, and what isn't recorded.
    #[test]
    fn a_btrfs_out_of_reach() {
        // autorewritten
        let lost = |quotas: bool, lines: &[&str]| {
            let t = Tree::new("btrfs-lost");
            t.dir("/sys/fs/btrfs/u1");
            if quotas {
                t.dir("/sys/fs/btrfs/u1/qgroups");
            }
            let s = sys(&t, &[]).with_hung("/hung");
            let v = report(&s, &[dev("sda1", "u1", "{}")], lines);
            assert_eq!(text(&v, &["0", "mounted"]), "true");
            assert_eq!(text(&v, &["0", "quota_enabled"]), quotas.to_string());
            (text(&v, &["0", "qgroups"]), s.warnings().concat())
        };
        let hidden = ["21 1 /@ /a sda1 /@", "22 21 / /a none -"];
        let both = [hidden[0], hidden[1], "23 1 /@b /hung/b sda1 /@b"];
        let covers = |lost: &str| {
            format!(
                "btrfs u1: another mount covers it at /a: {lost} aren't recorded; unmount what covers it and dump again"
            )
        };
        let two = "its subvolumes and its default subvolume";
        let all = "its subvolumes, its default subvolume, its quota groups and limits";
        let error = r#"{"error":"no mount reaches it"}"#;
        assert_eq!(lost(false, &hidden), ("null".into(), covers(two)));
        assert_eq!(lost(true, &hidden), (error.into(), covers(all)));
        let no_answer = format!(
            "btrfs u1: no answer at /hung/b within the time limit (a hung NFS or FUSE mount above it?): {two} aren't recorded; dump again once it answers"
        );
        assert_eq!(lost(false, &both), ("null".into(), no_answer));
    }

    /// A hidden top level is read through a mount of dump's own, by root; else
    /// what was known of it stays.
    #[test]
    fn a_hidden_top_level_in_the_report() {
        // autorewritten
        const MOUNT: &str =
            "mount -t btrfs -o ro,noexec,nodev,nosuid,subvolid=5 /dev/sda1 /run/bko-holt/btrfs-u1";
        let t = Tree::new("btrfs-hidden-top");
        t.file("/run/bko-holt/btrfs-u1/file", "").dir("/top");
        let mounts = mounts(&[
            "21 1 /@ / sda1 /@",
            "22 21 / /top sda1 /",
            "23 22 / /top none -",
        ]);
        let hung = self::mounts(&["22 21 / /hung sda1 /", "21 1 /@ / sda1 /@"]);
        let known = [Record {
            uuid: "u1".into(),
            dev: "sda1".into(),
            value: "known".into(),
        }];
        let top = |answers: &[(&str, &str)], root: bool, mounts: &[Mount]| {
            let s = Sys::new(t.root(), Box::new(runner(answers)), root).with_hung("/hung");
            let ctx = Ctx {
                devs: &[dev("sda1", "u1", "{}")],
                mounts,
            };
            let v = btrfs_json(&s, &ctx, &BTreeMap::new(), &[], &known, false);
            let own = text(&v, &["0", "top_level", "own_files"]);
            let is_known = v.at(&["0", "top_level"]) == Some(&known[0].value);
            (is_known, own)
        };
        let own = |is_known: bool, own: &str| (is_known, own.to_string());
        let none = "no such key";
        let mounted = [(MOUNT, ""), ("umount /run/bko-holt/btrfs-u1", "")];
        assert_eq!(top(&mounted, true, &mounts), own(false, "true"));
        assert_eq!(top(&mounted, false, &mounts), own(true, none));
        assert_eq!(top(&[], true, &mounts), own(true, none));
        // One that gives no answer isn't hidden, nor one that isn't mounted.
        assert_eq!(top(&mounted, true, &hung), own(true, none));
        assert_eq!(top(&mounted, true, &mounts[..1]), own(true, none));
        // Seen at /top.
        assert_eq!(top(&mounted, true, &mounts[..2]), own(false, none));
    }

    // Sizes.

    const A: u64 = 1 << 30;
    const KIB: u64 = 1024;
    const FLAG_COMPRESS: u64 = 1 << 11;

    /// A system whose btrfs u1, asked at /, has SUBVOLUMES, each "ID GEN
    /// PARENT ro|rw PATH" (PARENT as `parent_uuid` has it), and the trees that
    /// OPEN gives.
    fn measuring(open: Open, root: bool, subvolumes: &[&str]) -> (Tree, Sys) {
        // autorewritten
        let t = Tree::new("btrfs-sizes");
        t.file("/sys/fs/btrfs/u1/allocation/metadata/bytes_used", "77\n")
            .file("/proc/meminfo", "MemAvailable:    4000 kB\n");
        let (mut all, mut readonly) = (String::new(), String::new());
        for subvolume in subvolumes {
            let words: Vec<&str> = subvolume.split(' ').collect();
            let [id, age, of, ro, path] = words[..] else {
                panic!("{subvolume}");
            };
            let line =
                format!("ID {id} gen {age} top level 5 parent_uuid {of} uuid U{id} path {path}\n");
            all += &line;
            if ro == "ro" {
                readonly += &line;
            }
        }
        let answers = runner(&[(LIST, &all), (LIST_RO, &readonly)]);
        let mut s = Sys::new(t.root(), Box::new(answers), root);
        s.btrfs_trees = Some(open);
        (t, s)
    }

    /// The entry of storage.btrfs of that btrfs on sda1 with the mounts of
    /// LINES, and why its sizes aren't all known, if it says so.
    fn sized(s: &Sys, lines: &[&str]) -> (Value, Option<String>) {
        // autorewritten
        let ctx = Ctx {
            devs: &[dev("sda1", "u1", "{}")],
            mounts: &mounts(lines),
        };
        let v = btrfs_json(s, &ctx, &BTreeMap::new(), &[], &[], true);
        // The time it took is off what is left for the other btrfs.
        assert!(s.sizes_left.get() < crate::btrfs_sizes::LIMIT);
        let warnings = s.warnings();
        let said = warnings.iter().find_map(|w| {
            let rest = w.strip_prefix("btrfs u1: how much its subvolumes hold isn't all recorded (")?;
            rest.strip_suffix("): bko-holt load then can't always say before it writes whether they fit another disk")
        });
        (v.as_array().unwrap()[0].clone(), said.map(str::to_string))
    }

    const SNAPSHOTS: [&str; 8] = [
        "262 8 - rw older",
        "259 9 - rw old",
        "260 12 U256 ro @snapshots/2",
        "261 11 U256 ro @snapshots/1",
        "x 1 - rw no-id",
        "258 20 - rw @home",
        "256 20 - rw @",
        "257 13 - rw @snapshots",
    ];
    const THEIR_MOUNTS: [&str; 3] = [
        "21 1 /@ / sda1 /@",
        "22 21 /@home /home sda1 /@home",
        "23 21 /@snapshots /.snapshots sda1 /@snapshots",
    ];

    /// The trees of `SNAPSHOTS`, but for that of 257: @ has a file in the
    /// home that @home hides.
    fn snapshots() -> Fake {
        // autorewritten
        let mut f = Fake::default();
        f.file(5, 300, 0, &[X::Plain(6 * A, 256)])
            .dir(256, 256, 0, &[("home", 257, false), ("a", 259, false)])
            .dir(256, 257, 0, &[("b", 258, false)])
            .file(256, 258, 0, &[X::Plain(A, 4)])
            .file(256, 259, 0, &[X::Plain(2 * A, 1024)])
            .dir(258, 256, FLAG_COMPRESS, &[])
            .file(258, 257, 0, &[X::Packed(5 * A, 4, 128, 0, 128)])
            // The first snapshot has a reflink of the file too.
            .file(261, 259, 0, &[X::Plain(2 * A, 1024)])
            .file(261, 260, 0, &[X::Plain(3 * A, 2048)])
            .file(261, 261, 0, &[X::Plain(2 * A, 1024)])
            .file(260, 259, 0, &[X::Plain(2 * A, 1024)])
            .file(260, 260, 0, &[X::Plain(3 * A, 2048)])
            .file(260, 270, 0, &[X::Plain(4 * A, 512)])
            .file(259, 270, 0, &[X::Plain(4 * A, 512), X::Plain(6 * A, 256)])
            .file(262, 270, 0, &[X::Plain(6 * A, 256)]);
        f
    }

    /// The `space` of a subvolume restored after the live ones, in KiB; `MADE_FROM` is an
    /// ID, or null.
    fn later(seen: bool, full: u64, adds: u64, adds_most: u64, made_from: &str) -> String {
        let [full, adds, most] = [full, adds, adds_most].map(|n| n * KIB);
        format!(
            r#"{{"live":false,"seen":{seen},"full_bytes":{full},"full_disk_bytes":{full},"has_files":true,"adds_bytes":{adds},"adds_disk_bytes":{adds},"adds_most_bytes":{most},"adds_most_disk_bytes":{most},"made_from":{made_from}}}"#
        )
    }

    /// What the main restore writes comes first, without what a mount hides,
    /// then the snapshots in load's order, by what each adds, and last what no
    /// mount shows, by ID.
    #[test]
    fn how_much_each_subvolume_holds() {
        // autorewritten
        let trees: Open = |at| {
            assert!(at.is_dir());
            let mut f = snapshots();
            f.dir(257, 256, 0, &[]);
            Ok(Box::new(f))
        };
        let (_t, s) = measuring(trees, true, &SNAPSHOTS);
        let (v, why) = sized(&s, &THEIR_MOUNTS);
        assert_eq!(why, None);
        let live = |data: u64, disk: u64, files: bool| {
            let (data, disk) = (data * KIB, disk * KIB);
            format!(
                r#"{{"live":true,"seen":true,"full_bytes":{data},"full_disk_bytes":{disk},"has_files":{files}}}"#
            )
        };
        let expected = [
            later(false, 256, 0, 256, "null"),
            later(false, 768, 256, 768, "null"),
            later(true, 3584, 512, 512, "261"),
            later(true, 4096, 2048, 2048, "256"),
            "no such key".into(),
            live(128, 4, true),
            live(1024, 1024, true),
            live(0, 0, false),
        ];
        for (i, space) in expected.iter().enumerate() {
            let its = text(&v, &["subvolumes", &i.to_string(), "space"]);
            assert_eq!(its, *space, "{}", SNAPSHOTS[i]);
        }
        let (data, disk) = ((128 + 1024) * KIB, (4 + 1024) * KIB);
        let secs = text(&v, &["space", "secs"]);
        assert_eq!(
            text(&v, &["space"]),
            format!(
                r#"{{"live_bytes":{data},"live_disk_bytes":{disk},"live_sure_bytes":{data},"live_compressed":true,"secs":{secs},"why":null,"metadata_bytes":77}}"#
            )
        );
    }

    /// The top level's files are the first of the live ones where a mount shows
    /// them.
    #[test]
    fn the_size_of_the_top_level() {
        // autorewritten
        let trees: Open = |_| {
            let mut f = Fake::default();
            f.dir(256, 256, 0, &[])
                .file(5, 300, 0, &[X::Plain(A, 64)])
                .file(260, 300, 0, &[X::Plain(A, 64), X::Plain(2 * A, 16)]);
            Ok(Box::new(f))
        };
        let (_t, s) = measuring(trees, true, &["256 9 - rw @", "260 9 - rw hidden/a"]);
        let (v, why) = sized(&s, &["21 1 / / sda1 /", "22 21 / /hidden none -"]);
        assert_eq!(why, None);
        let live = (64 * KIB).to_string();
        assert_eq!(text(&v, &["space", "live_bytes"]), live);
        assert_eq!(text(&v, &["space", "live_compressed"]), "false");
        let hidden = text(&v, &["subvolumes", "1", "space"]);
        assert_eq!(hidden, later(false, 80, 16, 80, "null"));
    }

    /// The sums are null where a live one isn't measured; one that is
    /// compressed says so all the same.
    #[test]
    fn sizes_that_arent_known() {
        // autorewritten
        // The walk ends at 257, which it doesn't find, before @home.
        let some: Open = |_| {
            let mut f = snapshots();
            f.dir(256, 256, FLAG_COMPRESS, &[]);
            Ok(Box::new(f))
        };
        let none: Open = |_| Ok(Box::new(Fake::default()));
        let failed = "reading the btrfs's trees failed: entity not found";
        for (open, root, why, compressed, measured) in [
            (some, true, failed, "true", "true"),
            (none, true, failed, "null", "no such key"),
            (
                none,
                false,
                "the dump wasn't run as root",
                "null",
                "no such key",
            ),
        ] {
            let (_t, s) = measuring(open, root, &SNAPSHOTS);
            let (v, said) = sized(&s, &THEIR_MOUNTS);
            assert_eq!(said.as_deref(), Some(why));
            assert_eq!(v.str_at(&["space", "why"]), Some(why));
            assert_eq!(text(&v, &["space", "live_bytes"]), "null");
            assert_eq!(text(&v, &["space", "live_disk_bytes"]), "null");
            assert_eq!(text(&v, &["space", "live_compressed"]), compressed);
            // @'s, and @home's.
            assert_eq!(text(&v, &["subvolumes", "6", "space", "live"]), measured);
            assert_eq!(text(&v, &["subvolumes", "5", "space"]), "no such key");
        }
    }

    /// No sizes where none are wanted, nor sysfs's of another btrfs with the
    /// same UUID.
    #[test]
    fn sizes_that_arent_its_own() {
        // autorewritten
        let trees: Open = |_| Ok(Box::new(Fake::default()));
        let (t, s) = measuring(trees, true, &SNAPSHOTS);
        t.file("/sys/fs/btrfs/u1/devices/sdb1", "");
        let whole = r#"{"num_devices": 1}"#;
        let ctx = Ctx {
            devs: &["sda1", "sdb1"].map(|n| dev(n, "u1", whole)),
            mounts: &mounts(&THEIR_MOUNTS),
        };
        let space = |sizes: bool, key: &str| {
            let v = btrfs_json(&s, &ctx, &BTreeMap::new(), &[], &[], sizes);
            assert_eq!(text(&v, &["0", "devices"]), r#"["sda1"]"#);
            text(&v, &["0", "space", key])
        };
        assert_eq!(space(false, "why"), "no such key");
        assert_ne!(space(true, "why"), "no such key");
        assert_eq!(space(true, "metadata_bytes"), "no such key");
    }

    /// Which subvolumes the main restore writes: those a mount shows, but for
    /// load's snapshots and for a read-only one, or Timeshift's, that is mounted
    /// where the system starts without it.
    #[test]
    fn what_is_live() {
        // autorewritten
        let trees: Open = |_| {
            let mut f = Fake::default();
            for id in 256..270 {
                f.dir(id, 256, 0, &[("x", 257, false)])
                    .dir(id, 257, 0, &[("file", 258, false)])
                    .file(id, 258, 0, &[X::Plain(A, 4)]);
            }
            Ok(Box::new(f))
        };
        let kinds = |subvolumes: &[&str], lines: &[&str]| {
            let (_t, s) = measuring(trees, true, subvolumes);
            let (v, why) = sized(&s, lines);
            assert_eq!(why, None);
            let kind = |s: &Value| match ["live", "seen"].map(|k| text(s, &["space", k]) == "true")
            {
                [true, true] => "live",
                [false, true] => "later",
                [_, false] => "unseen",
            };
            let of = |s: &Value| {
                let bytes = s.u64_at(&["space", "full_bytes"]).unwrap();
                format!("{} {} {bytes}", s.get_str("path").unwrap(), kind(s))
            };
            let all = v.arr_at(&["subvolumes"]).iter().map(of);
            all.collect::<Vec<_>>()
        };
        let subvolumes = [
            "256 9 - ro @",
            "257 9 - rw @/in",
            "258 9 - rw @snapshots",
            "259 9 - ro @snapshots/no-copy",
            "260 9 U256 ro @snapshots/1",
            "261 9 - ro @ro",
            "262 9 - rw @ro/in",
            "263 9 - ro @ro2",
            "264 9 - ro @usr",
            "265 9 - rw gone",
            "266 9 - rw @ro/boot",
            "267 9 - rw timeshift-btrfs/snapshots/1/@",
            "268 9 - rw @rolling",
        ];
        let lines = [
            "21 1 /@ / sda1 /@",
            "22 21 /@snapshots /snapshots sda1 /@snapshots",
            "23 21 /@ro /srv/ro sda1 /@ro",
            // Its files in x are hidden.
            "24 23 / /srv/ro/x none -",
            "25 21 /@usr /mnt/usr sda1 /@usr",
            "26 21 /@usr /usr sda1 /@usr",
            // One that can't be seen says nothing of its subvolume.
            "27 21 /@ro2 /etc/ro sda1 /@ro2",
            "28 27 / /etc/ro none -",
            "29 21 /@ro2 /srv/ro2 sda1 /@ro2",
            "30 21 /@ro/boot /boot sda1 /@ro/boot",
            "31 21 /timeshift-btrfs/snapshots/1/@ /srv/ts sda1 /timeshift-btrfs/snapshots/1/@",
            "32 21 /@rolling /srv/rolling sda1 /@rolling",
        ];
        assert_eq!(
            kinds(&subvolumes, &lines),
            [
                "@ live 4096",
                "@/in live 4096",
                "@snapshots live 4096",
                "@snapshots/no-copy live 4096",
                "@snapshots/1 later 4096",
                "@ro later 0",
                "@ro/in later 4096",
                "@ro2 later 4096",
                "@usr live 4096",
                "gone unseen 4096",
                "@ro/boot live 4096",
                "timeshift-btrfs/snapshots/1/@ later 4096",
                "@rolling live 4096",
            ]
        );
        // What lies in one of snapper's snapshots is made with it.
        let slots = [
            "256 9 - rw @/.snapshots",
            "257 9 - rw @/.snapshots/1/snapshot",
            "258 9 - rw @/.snapshots/1/snapshot/etc",
            "259 9 U257 ro @/.snapshots/2/snapshot",
            "260 9 U258 rw @/.snapshots/2/snapshot/etc",
        ];
        let lines = [
            "21 1 /@/.snapshots/1/snapshot / sda1 /@/.snapshots/1/snapshot",
            "22 21 /@/.snapshots /.snapshots sda1 /@/.snapshots",
        ];
        assert_eq!(
            kinds(&slots, &lines),
            [
                "@/.snapshots live 4096",
                "@/.snapshots/1/snapshot live 4096",
                "@/.snapshots/1/snapshot/etc live 4096",
                "@/.snapshots/2/snapshot later 4096",
                "@/.snapshots/2/snapshot/etc later 4096",
            ]
        );
    }

    // Mounts and paths.

    /// Slashes at its ends don't count in a path, nor `<FS_TREE>/` before it
    /// once; the first mount that has it wins.
    #[test]
    fn paths_as_btrfs_prints_them() {
        // autorewritten
        let all = mounts(&[
            "21 1 /@ /at/ sda1 /@",
            "22 1 / /top/ sda1 /",
            "23 1 /@/x /x sda1 /@/x",
            "24 1 /a\\040b /b sda1 /a\\040b",
        ]);
        let all: Vec<&Mount> = all.iter().collect();
        let at = |mounts: &[&Mount], path: &str| {
            btrfs_reachable_path(mounts, path).unwrap_or_else(|| "nowhere".into())
        };
        for (path, place) in [
            ("@", "/at/"),
            ("/@/", "/at/"),
            ("@/x", "/at/x"),
            ("<FS_TREE>/@/x/", "/at/x"),
            ("<FS_TREE>/<FS_TREE>/@", "/top/<FS_TREE>/@"),
            ("@home", "/top/@home"),
            ("", "/top/"),
        ] {
            assert_eq!(at(&all, path), place, "{path}");
        }
        assert_eq!(at(&all[..1], ""), "nowhere");
        assert_eq!(at(&all[2..], "@/x/y"), "/x/y");
        assert_eq!(at(&all[2..], "a b/c"), "/b/c");
    }

    /// Not through a mount that is hidden, or where another is on the way; but
    /// a directory bound onto itself shows the same files.
    #[test]
    fn paths_that_a_mount_covers() {
        // autorewritten
        let place = |lines: &[&str]| {
            let all = mounts(lines);
            let btrfs: Vec<&Mount> = all.iter().filter(|m| m.fstype == "btrfs").collect();
            uncovered_path(&all, &btrfs, "@/var/lib").unwrap_or_else(|| "nowhere".into())
        };
        let root = "21 1 /@ / sda1 /@";
        let top = "22 21 / /top sda1 /";
        assert_eq!(place(&[root]), "/var/lib");
        assert_eq!(place(&[root, top]), "/var/lib");
        assert_eq!(place(&[root, "23 21 / /var none -"]), "nowhere");
        assert_eq!(place(&[root, "23 21 / /var none -", top]), "/top/@/var/lib");
        assert_eq!(place(&[root, "23 1 / / none -"]), "/var/lib");
        assert_eq!(place(&[root, "23 21 / / none -"]), "nowhere");
        // What it is mounted on is hidden itself.
        let below_a = ["20 1 / /a none -", "21 20 /@ /a/b sda1 /@"];
        assert_eq!(place(&below_a), "/a/b/var/lib");
        let over_a = "22 20 / /a none -";
        assert_eq!(place(&[below_a[0], below_a[1], over_a]), "nowhere");
        // Beside the way, or below its end.
        for beside in ["/va", "/var/lib/x", "/var/li"] {
            let over = format!("23 21 / {beside} none -");
            assert_eq!(place(&[root, &over]), "/var/lib", "{beside}");
        }
        // Bound onto itself, and what is on that; another directory, and one of
        // that name on another filesystem.
        let bound = "23 21 /@/var /var sda1 /@";
        assert_eq!(place(&[root, bound]), "/var/lib");
        assert_eq!(place(&[root, bound, "24 23 / /var/lib none -"]), "nowhere");
        assert_eq!(place(&[root, "23 21 /@/srv /var sda1 /@"]), "nowhere");
        assert_eq!(place(&[root, "23 21 /@/var /var none -"]), "nowhere");
        // The one nearest the root is met first.
        let deeper = "24 21 / /var/lib none -";
        assert_eq!(place(&[root, deeper, bound]), "/var/lib");
        // Mounts on each other in a circle; and a list without mount IDs.
        let circle = ["21 22 /@ / sda1 /@", "22 21 /@ / sda1 /@"];
        assert_eq!(place(&circle), "nowhere");
        assert_eq!(
            place(&["0 0 /@ / sda1 /@", "0 0 / /var none -"]),
            "/var/lib"
        );
    }

    // btrfs's output.

    #[test]
    fn odd_qgroup_lines() {
        // autorewritten
        let of = |out: &str| Value::from(parse_btrfs_qgroups(out)).compact();
        let table = |line: &str| of(&format!("0/1 1 1 1 1 -\n  -- --\n{line}\n"));
        let row = |numbers: &str, parents: &str, path: &str| {
            let names = ["referenced", "exclusive", "max_referenced", "max_exclusive"];
            let numbers = names.iter().zip(numbers.split(' '));
            let numbers: Vec<_> = numbers.map(|(n, v)| format!(r#""{n}":{v},"#)).collect();
            let numbers = numbers.concat();
            format!(r#"[{{"qgroupid":"0/5",{numbers}"parents":{parents},"path":{path}}}]"#)
        };
        assert_eq!(
            table(" 0/5 +5 - none 18446744073709551616 1/0,2/0"),
            row(
                r#"5 null null "18446744073709551616""#,
                r#"["1/0","2/0"]"#,
                "null"
            )
        );
        assert_eq!(
            table("0/5 1 2 3 4 --- @a  b"),
            row("1 2 3 4", "[]", r#""@a b""#)
        );
        // Too short, no qgroup, and what stands above the dashes.
        assert_eq!(table("0/5 1 2 3 4\n5 1 2 3 4 -\n"), "[]");
        assert_eq!(of("0/5 1 2 3 4 -\n"), "[]");
        // Only the first line that starts with dashes is one, whatever follows.
        assert_eq!(of("--/5 1 2 3 4 -\n"), "[]");
        assert_eq!(table("--\n0/5 1 2 3 4 -"), row("1 2 3 4", "[]", "null"));
    }

    #[test]
    fn odd_subvolume_lines() {
        // autorewritten
        let of = |line: &str| parse_btrfs_subvol_line(line).map_or("none".into(), |v| v.compact());
        for (line, read) in [
            ("", "none"),
            ("id 5", "none"),
            ("xID 5", "none"),
            ("ID", "{}"),
            ("  ID 5", r#"{"id":5}"#),
            // A key without a value, but for the top level's.
            ("ID 5 gen", r#"{"id":5}"#),
            ("ID 5 top level", r#"{"id":5,"top_level":""}"#),
            ("ID 5 top 6 level 7", r#"{"id":5,"top":6,"level":7}"#),
            ("ID 5 path", r#"{"id":5}"#),
            // The later one, at the first one's place.
            ("ID 5 gen 1 id 6", r#"{"id":6,"gen":1}"#),
            (
                "ID -5 GEN - cgen none",
                r#"{"id":"-5","gen":null,"cgen":"none"}"#,
            ),
            (
                "ID 18446744073709551616",
                r#"{"id":"18446744073709551616"}"#,
            ),
            // All that is after the first " path ".
            (
                "ID 5 path  a  b path c ",
                r#"{"id":5,"path":" a  b path c "}"#,
            ),
            ("ID 5 path\ta", r#"{"id":5,"path":null}"#),
        ] {
            assert_eq!(of(line), read, "{line:?}");
        }
    }
}
