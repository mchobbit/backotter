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
        space = sizes_json(sys, ctx, uuid, m, &reach, &mut subvolumes);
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
/// the whole's, as it goes into the btrfs's own `space`.  None where nothing
/// measures (`Sys::btrfs_trees`).
fn sizes_json(
    sys: &Sys,
    ctx: &Ctx<'_>,
    uuid: &str,
    at: &Mount,
    reach: &[&Mount],
    subvols: &mut Value,
) -> Option<Obj> {
    // autorewritten
    use crate::btrfs_sizes::{Bytes, Measured, measure};
    let open = sys.btrfs_trees?;
    let work = to_measure(ctx, reach, subvols);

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
}

/// A subvolume to measure.
struct Work {
    /// Which entry of the btrfs's list it is; None: the top level.
    entry: Option<usize>,
    /// Its place among those that load makes after the main restore.
    made: Option<usize>,
    subject: crate::btrfs_sizes::Subject,
}

/// What to measure of a btrfs with the subvolumes SUBVOLS, in this order.
/// First what the main restore writes in any case: what the mounts REACH show
/// but for snapshots.  Then the snapshots that load makes after it
/// (`crate::load::shared`), in its order, each by what it hasn't from what it
/// is made from; then what no mount shows.
fn to_measure(ctx: &Ctx<'_>, reach: &[&Mount], subvols: &Value) -> Vec<Work> {
    // autorewritten
    // (Not all of the list's lines give one: the place in the list goes along.)
    let listed = subvols.as_array().into_iter().flatten().enumerate();
    let (places, all): (Vec<usize>, Vec<_>) = listed
        .filter_map(|(i, v)| Some((i, crate::load::space::sub_of(v)?)))
        .unzip();
    let restore = Restore::new(ctx, reach, &all);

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
    fn new(ctx: &'a Ctx<'a>, reach: &'a [&'a Mount], all: &'a [crate::load::shared::Sub]) -> Self {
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
        // As load plans it, which may restore some in full after all.
        let facts = shared::Facts {
            all,
            is_needed: &|at| crate::load::elsewhere::for_the_boot(&Value::Null, at),
            not_held: &|_| None,
            is_part: &|_| false,
            needs_id: &|_| None,
            line_ids: &BTreeSet::new(),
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
