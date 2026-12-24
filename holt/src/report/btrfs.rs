//! storage.btrfs: each btrfs's devices, allocation profiles, subvolumes,
//! qgroups and properties.

use super::{Ctx, Dev};
use crate::blockdev::Kind;
use crate::json::{Obj, Value};
use crate::mounts::{self, Mount};
use crate::sys::{RUN_DIR, RoMountWords, Sys};
use std::collections::BTreeMap;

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
/// subvolumes under it not counted): load's doesn't-fit check.
pub(crate) fn top_level_json(sys: &Sys, path: &str, features: Option<&[String]>) -> Value {
    // Subvolume 5 is never in `subvolume list -r`: its ro is asked.
    let props = btrfs_properties(sys, path, None).build();
    let ro = props.get("ro").and_then(Value::as_str) == Some("true");
    let zstd = features.is_some_and(|f| f.iter().any(|x| x == "compress_zstd"));
    let uncompressed = zstd
        .then(|| sys.run("du", &["-sxb", path]))
        .flatten()
        .and_then(|o| o.split_whitespace().next()?.parse::<u64>().ok());
    Obj::new()
        .set("readonly", ro)
        .set("properties", props)
        .set("uncompressed_bytes", uncompressed)
        .build()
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
    let paths = subvolumes.as_array().into_iter().flatten();
    let paths = paths.filter_map(|s| s.get_str("path"));
    let paths: Vec<&str> = paths.map(|p| p.trim_start_matches("<FS_TREE>/")).collect();
    let opts = "ro,noexec,nodev,nosuid,subvolid=5";
    sys.with_ro_mount("btrfs", opts, &format!("/dev/{dev}"), &at, &words, |at| {
        let mut top = top_level_json(sys, at, features);
        if let Value::Obj(o) = &mut top {
            let own = has_own_files(sys, at, "", &paths);
            o.push(("own_files".into(), Value::Bool(own)));
        }
        top
    })
}

/// Whether the directory DIR ("", or its path with a slash) of a btrfs's top
/// level, mounted at AT, holds anything but SUBVOLUMES and the directories that
/// lead to them.
fn has_own_files(sys: &Sys, at: &str, dir: &str, subvolumes: &[&str]) -> bool {
    sys.list(&format!("{at}/{dir}")).iter().any(|name| {
        let (path, inside) = (format!("{dir}{name}"), format!("{dir}{name}/"));
        let leads = || subvolumes.iter().any(|s| s.starts_with(&inside));
        !subvolumes.contains(&path.as_str())
            && (!leads() || has_own_files(sys, at, &inside, subvolumes))
    })
}

/// What dump read of a btrfs through a mount of its own: its fsid, the
/// kernel name of the device it mounted, and the value.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub uuid: String,
    pub dev: String,
    pub value: Value,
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
/// KNOWN: allocation profiles read earlier while
/// a mount of dump's own was there (`ABRoot`'s future root,
/// `crate::abroot::Dump::btrfs_profiles`; `SteamOS`'s other slot,
/// `crate::steamos::Dump::btrfs_profiles`), for a filesystem sysfs no longer
/// shows; `KNOWN_TOP`: its `top_level` read the same way (`SteamOS`'s other
/// rootfs, `crate::steamos::Dump::btrfs_top_levels`), for a filesystem no
/// mount reaches now.  Of two entries with one fsid, a record is the one's
/// whose device it was read from.
pub(super) fn btrfs_json(
    sys: &Sys,
    ctx: &Ctx<'_>,
    known: &[Record],
    known_top: &[Record],
) -> Value {
    let mut fss: BTreeMap<String, Vec<&Dev>> = BTreeMap::new();
    for d in ctx.devs {
        if d.fs_type().as_deref() == Some("btrfs") {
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
        // Those that it can be asked at: where another mount hides one, that
        // one's filesystem would answer, or none.
        let seen = |m: &&Mount| !mounts::hidden(ctx.mounts, m);
        let mut reached: Vec<&Mount> = mounts.iter().copied().filter(seen).collect();
        if reached.is_empty() {
            reached = all.iter().copied().filter(seen).collect();
        }
        let mut subvols = Value::Null;
        let mut default = Value::Null;
        let mut qgroups = Value::Null;
        let features: Option<Vec<String>> =
            (ours && sys.is_dir(&sysfs)).then(|| sys.list(&format!("{sysfs}/features")));
        // The top level (subvolume 5, FS_TREE), where a mount reaches it, or
        // as read earlier through a mount of dump's own.
        let mut top_level = btrfs_reachable_path(&reached, "").map_or_else(
            || record(known_top).unwrap_or(Value::Null),
            |p| top_level_json(sys, &p, features.as_deref()),
        );
        if reached.is_empty() && !mounts.is_empty() {
            let at: Vec<&str> = mounts.iter().map(|m| m.target.as_str()).collect();
            sys.warn(format!(
                "btrfs {uuid}: another mount hides it at {}: its subvolumes aren't listed",
                at.join(" and ")
            ));
        }
        if let Some(m) = reached.first() {
            if let Some(out) = sys.run(
                "btrfs",
                &["subvolume", "list", "-a", "-p", "-u", "-q", &m.target],
            ) {
                // The read-only subvolumes' IDs; None when the list failed.
                let ro: Option<std::collections::HashSet<u64>> = sys
                    .run("btrfs", &["subvolume", "list", "-a", "-r", &m.target])
                    .map(|o| {
                        o.lines()
                            .filter_map(parse_btrfs_subvol_line)
                            .filter_map(|v| v.get("id").and_then(Value::as_u64))
                            .collect()
                    });
                let list = out
                    .lines()
                    .filter_map(parse_btrfs_subvol_line)
                    .map(|mut v| {
                        let id = v.get("id").and_then(Value::as_u64).unwrap_or(0);
                        let is_ro = ro.as_ref().map(|r| r.contains(&id));
                        let path = v.get("path").and_then(Value::as_str).map(str::to_string);
                        let props = path
                            .and_then(|p| btrfs_reachable_path(&reached, &p))
                            .map(|p| btrfs_properties(sys, &p, is_ro));
                        if let Value::Obj(o) = &mut v {
                            o.push(("readonly".into(), Value::Bool(is_ro.unwrap_or(false))));
                            o.push(("properties".into(), props.map_or(Value::Null, Obj::build)));
                        }
                        v
                    })
                    .collect();
                subvols = Value::Arr(list);
            } else {
                // Without its list, load can't make its subvolumes: say so
                // (NixOS's btrfs is in /run/current-system/sw/bin, Guix's in
                // /run/current-system/profile/sbin).
                sys.warn(format!("btrfs {uuid}: `btrfs subvolume list {}` failed or btrfs isn't installed: its subvolumes aren't listed", m.target));
            }
            if let Some(out) = sys.run("btrfs", &["subvolume", "get-default", &m.target]) {
                default = parse_btrfs_subvol_line(out.trim()).unwrap_or(Value::from(out.trim()));
            }
            // Quotas: sysfs has a qgroups directory while they're enabled.
            if ours && sys.is_dir(&format!("{sysfs}/qgroups")) {
                qgroups = match sys.run(
                    "btrfs",
                    &["qgroup", "show", "-p", "-r", "-e", "--raw", &m.target],
                ) {
                    Some(out) => Value::Arr(parse_btrfs_qgroups(&out)),
                    None => Obj::new().set("error", "btrfs qgroup show failed").build(),
                };
            }
            // A top level that is mounted, but not seen.
            let hidden = btrfs_reachable_path(&reached, "").is_none() && sys.privileged;
            if let (true, Some(at)) = (hidden, btrfs_reachable_path(&all, "")) {
                let features = features.as_deref();
                let read = hidden_top_level(sys, &uuid, &devs[0].b.name, &at, &subvols, features);
                top_level = read.unwrap_or(top_level);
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

/// A subvolume's properties: `btrfs property get` for the subvolume (ro)
/// and for its root directory's inode (compression).  RO is the subvolume's
/// flag from `btrfs subvolume list -r` when that answered: the same flag
/// `property get -t s` reads, without a run per subvolume (ext-audit 014).
fn btrfs_properties(sys: &Sys, path: &str, ro: Option<bool>) -> Obj {
    let mut o = Obj::new();
    let kinds: &[&str] = match ro {
        Some(r) => {
            o.put("ro", if r { "true" } else { "false" });
            &["i"]
        }
        None => &["s", "i"],
    };
    for &t in kinds {
        if let Some(out) = sys.run("btrfs", &["property", "get", "-t", t, path]) {
            for (k, v) in out.lines().filter_map(|l| l.trim().split_once('=')) {
                o.put(k, v);
            }
        }
    }
    o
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
