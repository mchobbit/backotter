//! storage.zfs: pools from their vdev labels and zpool.cache, and what
//! the zfs tools say of the imported ones (the BSDs and illumos build theirs
//! with `zfs_section` too).

use super::Ctx;
use crate::blockdev::BlockDev;
use crate::bytes::{ByteSource, FileSource, OffsetSource};
use crate::json::{Obj, Value};
use crate::other::Family;
use crate::probe::Content;
use crate::sys::Sys;
use std::collections::BTreeMap;

/// Imported pools' properties and datasets, from the zfs tools.  A zpool
/// that can't be run is no ZFS (null) only while no ZFS file system is
/// mounted (`ZFS_MOUNTED`, from the mount table); with one mounted, or with
/// pools and a zfs that can't list their datasets, the section says why in
/// its "error" (and the dump warns), and load refuses the dump
/// (`commands::build)`: no pools or no datasets would be a wrong answer.
pub fn zfs_tools_json(sys: &Sys, zfs_mounted: bool) -> Value {
    let tool_error = |prog: &str, what: &str, lacks: &str| -> String {
        let why = if sys.installed(prog) {
            format!("`{prog} list` failed")
        } else {
            format!("{prog} isn't installed")
        };
        let e = format!(
            "{what}, but {why}, so the dump records {lacks}; bko-holt load refuses this dump: make {prog} work and dump again"
        );
        sys.warn(e.clone());
        e
    };
    let Some(list) = sys.run("zpool", &["list", "-H", "-o", "name"]) else {
        return if zfs_mounted {
            Obj::new()
                .set(
                    "error",
                    tool_error(
                        "zpool",
                        "ZFS file systems are mounted",
                        "no pools or datasets",
                    ),
                )
                .build()
        } else {
            Value::Null
        };
    };
    let mut pools: Vec<Value> = Vec::new();
    for name in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let mut props = Obj::new();
        let mut local = Obj::new();
        let mut features = Obj::new();
        // The pool's size and space in use (RT10m): `zpool list`'s SIZE,
        // ALLOC and FREE, which `zpool get -p` gives exactly.  Kept apart
        // from `properties` (what `zpool create` takes), and allocated and
        // free vary as the machine runs (judge.py's IGNORED).
        let mut space: [Option<u64>; 3] = [None; 3];
        if let Some(out) = sys.run(
            "zpool",
            &[
                "get",
                "-H",
                "-p",
                "-o",
                "property,value,source",
                "all",
                name,
            ],
        ) {
            for l in out.lines() {
                let f: Vec<&str> = l.split('\t').collect();
                if f.len() < 3 {
                    continue;
                }
                if let Some(i) = ["size", "allocated", "free"].iter().position(|k| *k == f[0]) {
                    space[i] = f[1].parse().ok();
                }
                if let Some(feat) = f[0].strip_prefix("feature@") {
                    features.put(feat, f[1]);
                } else if !matches!(
                    f[0],
                    "free"
                        | "allocated"
                        | "fragmentation"
                        | "capacity"
                        | "freeing"
                        | "leaked"
                        | "expandsize"
                        | "checkpoint"
                        | "dedupratio"
                        | "load_guid"
                        | "bcloneused"
                        | "bclonesaved"
                        | "bcloneratio"
                        | "dedup_table_size"
                        | "dedupcached"
                        | "dedupsaved"
                        | "dedupused"
                ) {
                    props.put(f[0], f[1]);
                    // What `zpool create -o` must set again: the properties
                    // set on this pool rather than defaulted.
                    if f[2] == "local" {
                        local.put(f[0], f[1]);
                    }
                }
            }
        }
        pools.push(
            Obj::new()
                .set("name", name)
                .set("size", space[0])
                .set("allocated", space[1])
                .set("free", space[2])
                .set("properties", props)
                .set("local_properties", local)
                .set("features", features)
                .set("vdevs", zpool_vdevs(sys, name))
                .build(),
        );
    }
    let cols = "name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot";
    // A zfs without some of them (illumos': no acltype, no relatime)
    // refuses the list: then only the columns its datasets have.
    let first = list
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string();
    let cols: String = match sys.run(
        "zfs",
        &["list", "-H", "-p", "-t", "filesystem,volume", "-o", cols],
    ) {
        Some(_) => cols.to_string(),
        None => {
            // Every dataset's: a volume's (volsize) aren't a filesystem's.
            let known: Vec<String> = sys
                .run("zfs", &["get", "-H", "-o", "property", "all"])
                .unwrap_or_default()
                .lines()
                .map(|l| l.trim().to_string())
                .collect();
            let _ = &first;
            // (origin, volsize and the like show only on datasets that have
            // one: kept, as every zfs has them.)
            const CLASSIC: [&str; 9] = [
                "type",
                "origin",
                "volsize",
                "volblocksize",
                "mounted",
                "encryption",
                "encryptionroot",
                "keyformat",
                "keylocation",
            ];
            cols.split(',')
                .filter(|c| {
                    *c == "name"
                        || c.contains(':')
                        || CLASSIC.contains(c)
                        || known.iter().any(|k| k == c)
                })
                .collect::<Vec<_>>()
                .join(",")
        }
    };
    let cols = cols.as_str();
    let listed = sys.run(
        "zfs",
        &["list", "-H", "-p", "-t", "filesystem,volume", "-o", cols],
    );
    let error = (listed.is_none() && !pools.is_empty())
        .then(|| tool_error("zfs", "ZFS pools are imported", "none of their datasets"));
    let datasets: Vec<Value> = listed
        .map(|out| {
            let names: Vec<&str> = cols.split(',').collect();
            out.lines()
                .map(|l| {
                    let mut o = Obj::new();
                    for (k, v) in names.iter().zip(l.split('\t')) {
                        let v = if v == "-" {
                            Value::Null
                        } else {
                            v.parse::<u64>()
                                .map_or_else(|_| Value::from(v), Value::UInt)
                        };
                        o.put(k, v);
                    }
                    o.build()
                })
                .collect()
        })
        .unwrap_or_default();
    // Every property set on a dataset or received with it, user properties
    // included: the fixed columns above are for people to read, these are
    // what `zfs create -o` needs to make the dataset again.
    let mut props: BTreeMap<String, Obj> = BTreeMap::new();
    if let Some(out) = sys.run(
        "zfs",
        &[
            "get",
            "-H",
            "-p",
            "-t",
            "filesystem,volume",
            "-s",
            "local,received",
            "-o",
            "name,property,value,source",
            "all",
        ],
    ) {
        for (ds, prop, value, source) in parse_zfs_get(&out) {
            props
                .entry(ds)
                .or_default()
                .put(&prop, Obj::new().set("value", value).set("source", source));
        }
    }
    let mut datasets: Vec<Value> = datasets
        .into_iter()
        .map(|mut d| {
            let name = d
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if let Value::Obj(o) = &mut d {
                o.push((
                    "properties".into(),
                    props
                        .remove(&name)
                        .map_or_else(|| Obj::new().build(), Obj::build),
                ));
            }
            d
        })
        .collect();
    if let Some(src) = sys.source() {
        offline_pools(&mut pools, &mut datasets, &src.altroot);
        unmounted_bes(&mut datasets, &src.tree_bes);
    }
    Obj::new()
        .set("imported_pools", pools)
        .set("datasets", datasets)
        .set_some("error", error)
        .build()
}

/// In a source the rescue stick opened (`Sys::source`) the opener imported
/// each pool read-only under its altroot ALTROOT (`zpool import -R ALTROOT
/// -o readonly=on`), which the running system's import doesn't have: the
/// datasets' mountpoints (the column and a set `mountpoint` property) are
/// given back without it, as load and the boot environments
/// (`crate::zfs_be`) read them, and a read-only pool's `allocated`, which
/// the import reports as 0 (its space maps aren't loaded), is taken from
/// its root dataset's `used`, `free` from that.  Only the pools whose
/// altroot is ALTROOT; never on the running system.
fn offline_pools(pools: &mut [Value], datasets: &mut [Value], altroot: &str) {
    let alt = altroot.trim_end_matches('/');
    if alt.is_empty() {
        return;
    }
    let ours: Vec<String> = pools
        .iter()
        .filter(|p| {
            p.at(&["properties", "altroot"])
                .and_then(Value::as_str)
                .is_some_and(|a| a.trim_end_matches('/') == alt)
        })
        .filter_map(|p| p.get_str("name").map(str::to_string))
        .collect();
    let strip = |v: &mut Value| {
        let Some(mp) = v.as_str() else {
            return;
        };
        if let Some(rest) = mp.strip_prefix(alt) {
            if rest.is_empty() {
                *v = Value::from("/");
            } else if rest.starts_with('/') {
                *v = Value::from(rest);
            }
        }
    };
    for d in datasets.iter_mut() {
        let pool = d
            .get_str("name")
            .and_then(|n| n.split('/').next())
            .unwrap_or("")
            .to_string();
        if !ours.contains(&pool) {
            continue;
        }
        if let Some(v) = d.get_mut("mountpoint") {
            strip(v);
        }
        if let Some(v) = d
            .get_mut("properties")
            .and_then(|p| p.get_mut("mountpoint"))
            .and_then(|m| m.get_mut("value"))
        {
            strip(v);
        }
    }
    for p in pools.iter_mut() {
        let Some(name) = p.get_str("name").map(str::to_string) else {
            continue;
        };
        if !ours.contains(&name)
            || p.at(&["properties", "readonly"]).and_then(Value::as_str) != Some("on")
            || p.get("allocated").and_then(Value::as_u64) != Some(0)
        {
            continue;
        }
        let used = datasets
            .iter()
            .find(|d| d.get_str("name") == Some(name.as_str()))
            .and_then(|d| d.get("used"))
            .and_then(Value::as_u64);
        if let (Some(used), Some(size)) = (used, p.get("size").and_then(Value::as_u64)) {
            p.put("allocated", used);
            p.put("free", size.saturating_sub(used));
        }
    }
}

/// In a source the rescue stick opened, the inactive boot environments'
/// datasets the opener mounted on the stick for the backup (BES, the
/// state's `tree_bes`; F6) are given back as the running system has them,
/// `mounted` no: so the dump lists them as the inactive BEs they are
/// (`crate::zfs_be::list`), with their backup sources, which the backup
/// has.
fn unmounted_bes(datasets: &mut [Value], bes: &[crate::sys::TreeBe]) {
    for d in datasets.iter_mut() {
        let ours = d
            .get_str("name")
            .is_some_and(|n| bes.iter().any(|b| b.dataset == n));
        if ours && d.get("mounted").is_some() {
            d.put("mounted", "no");
        }
    }
}

/// `zfs get -H -o name,property,value,source` lines.
pub fn parse_zfs_get(out: &str) -> Vec<(String, String, String, String)> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(4, '\t').collect();
            (f.len() == 4).then(|| {
                (
                    f[0].to_string(),
                    f[1].to_string(),
                    f[2].to_string(),
                    f[3].to_string(),
                )
            })
        })
        .collect()
}

/// An imported pool's whole vdev tree (data, log, special, dedup, cache and
/// spare vdevs), from `zpool status -j` (`OpenZFS` 2.3 and later): the labels
/// carry only the data and log vdevs, and each only its own top-level one.
fn zpool_vdevs(sys: &Sys, name: &str) -> Value {
    let Some(out) = sys.run("zpool", &["status", "-j", "--json-int", "-P", name]) else {
        // OpenZFS before 2.3 (Ubuntu 24.04's 2.2) has no -j: read the text.
        if let Some(t) = sys.run("zpool", &["status", "-P", name]) {
            if let Some(v) = parse_zpool_status_text(&t, name) {
                return v;
            }
        }
        sys.warn(format!("zpool status {name} failed: the pool's vdev tree (log, cache, spare vdevs) isn't recorded"));
        return Value::Null;
    };
    match crate::json::parse(&out) {
        Ok(v) => {
            let pool = v.at(&["pools", name]);
            let pick = |k: &str| pool.and_then(|p| p.get(k)).cloned().unwrap_or(Value::Null);
            Obj::new()
                .set("vdevs", pick("vdevs"))
                .set("logs", pick("logs"))
                .set("l2cache", pick("l2cache"))
                .set("spares", pick("spares"))
                .set("special", pick("special"))
                .set("dedup", pick("dedup"))
                .build()
        }
        Err(e) => {
            sys.warn(format!(
                "zpool status -j {name}: unreadable JSON ({} at {})",
                e.message, e.offset
            ));
            Value::Null
        }
    }
}

/// `zpool status -P POOL`'s config section, shaped as `zpool status -j`'s
/// vdev tree: {"vdevs": {POOL: {"`vdev_type"`: "root", "vdevs": {...}}},
/// "logs": {...}, "l2cache", "spares", "special", "dedup"}.  Each level of
/// the tree is indented two spaces more than its parent.
pub fn parse_zpool_status_text(text: &str, pool: &str) -> Option<Value> {
    fn vtype(name: &str) -> &'static str {
        let word = name.rsplit_once('-').map_or(name, |(w, _)| w);
        match word {
            "mirror" => "mirror",
            "replacing" => "replacing",
            "spare" => "spare",
            w if w.starts_with("raidz") => "raidz",
            w if w.starts_with("draid") => "draid",
            _ if name.starts_with('/') => "disk",
            // illumos names a leaf by its device alone (c3t0d0s1), as do
            // FreeBSD (vtbd0p3) and others without -P.
            _ if name.chars().any(|c| c.is_ascii_digit()) && !name.contains('-') => "disk",
            _ => "unknown",
        }
    }
    fn vdev(name: &str, kids: Vec<(String, Value)>) -> Value {
        let ty = vtype(name);
        let mut o = Obj::new().set("name", name).set("vdev_type", ty);
        if ty == "disk" {
            o.put("path", name);
        }
        if !kids.is_empty() {
            let mut k = Obj::new();
            for (n, v) in kids {
                k.put(&n, v);
            }
            o.put("vdevs", k.build());
        }
        o.build()
    }
    let mut lines = text.lines().skip_while(|l| l.trim() != "config:").skip(1);
    // Sections: (key, top-level vdevs as (name, children)).
    // (section, its top-level vdevs as (name, their children as (name, grandchildren))).
    type Kids = Vec<(String, Vec<(String, Value)>)>;
    let mut sections: Vec<(&str, Vec<(String, Kids)>)> = Vec::new();
    let mut seen_header = false;
    for l in lines.by_ref() {
        let body = l.trim_start_matches('\t');
        let name = body.split_whitespace().next().unwrap_or("");
        if !seen_header {
            seen_header = name == "NAME";
            continue;
        }
        if name.is_empty() || l.starts_with("errors:") {
            break;
        }
        let indent = body.len() - body.trim_start().len();
        match indent {
            0 => {
                let key = match name {
                    n if n == pool => "vdevs",
                    "logs" => "logs",
                    "cache" => "l2cache",
                    "spares" => "spares",
                    "special" => "special",
                    "dedup" => "dedup",
                    _ => return None,
                };
                sections.push((key, Vec::new()));
            }
            2 => sections.last_mut()?.1.push((name.to_string(), Vec::new())),
            4 => sections
                .last_mut()?
                .1
                .last_mut()?
                .1
                .push((name.to_string(), Vec::new())),
            // A replacing or spare vdev inside a mirror or raidz.
            6 => sections
                .last_mut()?
                .1
                .last_mut()?
                .1
                .last_mut()?
                .1
                .push((name.to_string(), vdev(name, vec![]))),
            _ => return None,
        }
    }
    if !sections.iter().any(|(k, _)| *k == "vdevs") {
        return None;
    }
    let mut out = Obj::new();
    for key in ["vdevs", "logs", "l2cache", "spares", "special", "dedup"] {
        let Some((_, tops)) = sections.iter().find(|(k, _)| *k == key) else {
            out.put(key, Value::Null);
            continue;
        };
        let mut t = Obj::new();
        for (n, kids) in tops {
            let kids: Vec<(String, Value)> = kids
                .iter()
                .map(|(cn, gk)| (cn.clone(), vdev(cn, gk.clone())))
                .collect();
            t.put(n, vdev(n, kids));
        }
        let t = t.build();
        if key == "vdevs" {
            out.put(
                key,
                Obj::new()
                    .set(
                        pool,
                        Obj::new()
                            .set("name", pool)
                            .set("vdev_type", "root")
                            .set("vdevs", t)
                            .build(),
                    )
                    .build(),
            );
        } else {
            out.put(key, t);
        }
    }
    Some(out.build())
}

pub(super) fn zfs_json(sys: &Sys, ctx: &Ctx<'_>) -> Value {
    let members: Vec<(String, &Content)> = ctx
        .devs
        .iter()
        .flat_map(|d| d.contents.iter().map(move |c| (d.b.name.clone(), c)))
        .collect();
    zfs_section(
        sys,
        &members,
        &["/etc/zfs/zpool.cache"],
        ctx.mounts.iter().any(|m| m.fstype == "zfs"),
    )
}

/// The report's zfs section from the devices' signatures (name, content):
/// pools from their vdev labels, the first zpool.cache of `caches` there
/// is, and what zpool and zfs say of the imported pools (`ZFS_MOUNTED`: the
/// mount table has a file system of type zfs; see `zfs_tools_json`).
pub fn zfs_section(
    sys: &Sys,
    members: &[(String, &Content)],
    caches: &[&str],
    zfs_mounted: bool,
) -> Value {
    // Pools from the labels of their vdevs: each label has the pool's
    // config with its own top-level vdev; merge top-level vdevs by id.
    // pool GUID -> (first label's config, top-level vdevs by id, member devices)
    type Pool = (Value, BTreeMap<u64, Value>, Vec<String>);
    let mut pools: BTreeMap<String, Pool> = BTreeMap::new();
    for (name, c) in members {
        let (Some(cfg), "zfs_member") = (&c.extra, c.kind.as_str()) else {
            continue;
        };
        let guid = cfg
            .get("pool_guid")
            .and_then(Value::as_u64)
            .map(|g| g.to_string())
            .unwrap_or_default();
        let e = pools
            .entry(guid)
            .or_insert_with(|| (cfg.clone(), BTreeMap::new(), Vec::new()));
        e.2.push(name.clone());
        if let Some(t) = cfg.get("vdev_tree") {
            let id = t.get("id").and_then(Value::as_u64).unwrap_or(0);
            e.1.entry(id).or_insert_with(|| t.clone());
        }
    }
    let label_pools: Vec<Value> = pools
        .into_iter()
        .map(|(guid, (cfg, tops, devs))| {
            let g = |k: &str| cfg.get(k).cloned().unwrap_or(Value::Null);
            Obj::new()
                .set("name", g("name"))
                .set("pool_guid", guid)
                .set("state", g("state"))
                .set("txg", g("txg"))
                .set("version", g("version"))
                .set("hostname", g("hostname"))
                .set("hostid", g("hostid"))
                .set("vdev_children", g("vdev_children"))
                .set("top_level_vdevs", tops.into_values().collect::<Vec<_>>())
                .set("features_for_read", g("features_for_read"))
                .set("member_devices", devs)
                .build()
        })
        .collect();
    let cache = caches.iter().find_map(|p| sys.read_bytes(p)).map(|b| {
        match crate::probe::zfs::unpack(&b) {
            Ok(v) => v,
            Err(e) => Obj::new().set("error", e).build(),
        }
    });
    let tools = zfs_tools_json(sys, zfs_mounted);
    Obj::new()
        .set("pools_from_labels", label_pools)
        .set("zpool_cache", cache)
        .set("tools", tools)
        .build()
}

/// A warning for each pool of dump V's labels that isn't imported, for which
/// load refuses the dump (load/commands.rs: "has labels on disk but wasn't
/// imported when the dump was made"): no backup has what is in it, and else
/// only a restore would say so.  FAM is the system, None for Linux.  Load's
/// own exceptions hold: a spare's or a cache device's label (`aux_label`), a
/// pool in raw volumes alone, and one with an imported pool's name, which has
/// a warning of its own (`Here::stale_pool`).  Where the zfs tools failed with
/// ZFS mounted nobody knows what is imported, and `zfs_tools_json` said that.
///
/// What it advises must lose nothing when it is followed to the letter:
///
/// - Import without mounting.  Another system's pool has its own /home and
///   /var/log, which would hide this system's, and the next backup would
///   have those for these, unsaid.  Mounting them elsewhere (by hand, or
///   with an altroot) is no way out: a restore mounts each dataset where its
///   mountpoint property says, which is what the dump has of it.
/// - Don't import what another system may be using (`caution`), nor what
///   load couldn't make again: a pool on a loop device, on the partition of a
///   ZFS volume or of an md array.  Nor on a system whose backup is its own
///   tree, or has no more than its own filesystems: no dump of that has a
///   pool's files (`in_vain`).
/// - A device that it lost is to be detached once it is imported (`lost`):
///   load would make the pool on what is there now.  Not before what that
///   holds is saved, where it still has the pool's labels (`remade`): ZFS
///   takes it back by those, and writes there.
/// - Neither import a pool nor clear its labels where a device of it is in
///   use for something else (`reused`) or may hold something else
///   (`other_signature`), before that is saved: both write there.
/// - Leave its disks out only where load takes the dump without them
///   (`without`).  Else there is no way but to clear its labels, once nobody
///   needs the pool: that destroys it.
pub(crate) fn idle_pool_warnings(sys: &Sys, fam: Option<Family>, v: &Value) {
    let error = v.at(&["storage", "zfs", "tools", "error"]);
    let failed = error.is_some_and(|e| !e.is_null());
    let mut here: Option<Here<'_>> = None;
    for p in v.arr_at(&["storage", "zfs", "pools_from_labels"]) {
        let stale = stale(v, p);
        let idle = !failed && !imported(v, p) && !crate::load::commands::aux_label(p);
        if stale.is_none() && !idle {
            continue;
        }
        let here = here.get_or_insert_with(|| Here {
            sys,
            fam,
            v,
            all: if fam.is_none() {
                crate::blockdev::scan(sys)
            } else {
                Vec::new()
            },
        });
        let raw = |n: &&str| {
            let r = here.dev(n).and_then(|d| d.get("raw_volume"));
            r.is_some_and(|r| !r.is_null())
        };
        let on = members(p);
        if on.is_empty() || !on.iter().all(raw) {
            sys.warn(match &stale {
                Some(live) => here.stale_pool(p, live),
                None => here.idle_pool(p),
            });
        }
    }
}

/// The GUID of the imported pool that has the name of pool P of dump V's
/// labels but is another; None: P is imported, or has a name of its own.
fn stale(v: &Value, p: &Value) -> Option<String> {
    use crate::load::commands::{guid_text, imported_guid};
    let name = p.get_str("name").filter(|n| !n.is_empty())?;
    let guid = guid_text(p.get("pool_guid"))?;
    let pools = v.arr_at(&["storage", "zfs", "tools", "imported_pools"]);
    let guids: Vec<String> = pools.iter().filter_map(imported_guid).collect();
    if guids.contains(&guid) {
        return None;
    }
    let mut same = pools.iter().filter(|q| q.get_str("name") == Some(name));
    same.next().and_then(imported_guid)
}

/// Whether pool P of dump V's labels is imported, or has the name of one
/// that is.
fn imported(v: &Value, p: &Value) -> bool {
    use crate::load::commands::{guid_text, imported_guid};
    let name = p.get_str("name").filter(|n| !n.is_empty());
    let guid = guid_text(p.get("pool_guid"));
    let pools = v.arr_at(&["storage", "zfs", "tools", "imported_pools"]);
    pools.iter().any(|q| {
        name.is_some() && q.get_str("name") == name || guid.is_some() && imported_guid(q) == guid
    })
}

/// The devices of pool P of a dump's labels.
fn members(p: &Value) -> Vec<&str> {
    let on = p.arr_at(&["member_devices"]);
    on.iter().filter_map(Value::as_str).collect()
}

/// A name off a disk as a message has it: as it is where it is a plain word,
/// else in quotes, with its control characters spelled out.
fn shown(name: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "-_.:/+@".contains(c);
    if !name.is_empty() && name.chars().all(plain) {
        name.to_string()
    } else {
        format!("{name:?}")
    }
}

/// The name of pool P of a dump's labels as a shell's word; "POOL" where it is
/// none that a pool can have: letters, digits, -_.: and spaces, a letter first.
fn pool_word(p: &Value) -> String {
    let word = |n: &&str| {
        n.starts_with(|c: char| c.is_ascii_alphabetic())
            && n.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.: ".contains(c))
    };
    let name = p.get_str("name").filter(word);
    name.map_or_else(|| "POOL".into(), crate::load::shell_quote)
}

/// What `zpool import` takes to import pool P without mounting it, under the
/// name NEW if it can't have its own.
fn import_args(p: &Value, new: Option<&str>) -> String {
    let destroyed = p.get_u64("state") == Some(2);
    let id = crate::load::commands::guid_text(p.get("pool_guid"));
    let id = id.unwrap_or_else(|| pool_word(p));
    let new = new.map_or_else(String::new, |n| format!(" {n}"));
    format!("{}-N {id}{new}", if destroyed { "-D " } else { "" })
}

/// "it" for one of LIST, "them" for more.
fn it_or_them<T>(list: &[T]) -> &'static str {
    if list.len() == 1 { "it" } else { "them" }
}

/// Two systems that both have a pool imported each write over what the
/// other wrote.
const TWO: &str = "as two systems using one pool destroy it";

/// The system a dump is of, for the warnings of the pools it hasn't
/// imported.
struct Here<'a> {
    sys: &'a Sys,
    /// None for Linux.
    fam: Option<Family>,
    /// The dump.
    v: &'a Value,
    /// Linux's block devices.
    all: Vec<BlockDev>,
}

/// A device that a pool has lost, and that still has its labels
/// (`Here::remade`).
struct Remade {
    dev: String,
    /// In bytes.
    size: u64,
    /// What it holds now, where that shows.
    now: Option<String>,
    /// It was a cache or spare device, of this GUID: whose, its label doesn't
    /// say.
    aux: Option<u64>,
    /// The pool can't be imported without it: none of the devices here is in
    /// the same top-level vdev, which was no log.
    vital: bool,
}

impl Here<'_> {
    /// The warning of pool P of the labels.
    fn idle_pool(&self, p: &Value) -> String {
        let name = p.get_str("name").filter(|n| !n.is_empty());
        let mut who = name.map_or_else(|| "without a name".to_string(), shown);
        if let Some(g) = crate::load::commands::guid_text(p.get("pool_guid")) {
            who = format!("{who} (GUID {g})");
        }
        let on = self.top(&members(p));
        let mut disks: Vec<String> = Vec::new();
        for d in on.iter().flat_map(|n| self.disks(n)) {
            if !disks.contains(&d) {
                disks.push(d);
            }
        }
        let state = p.get_u64("state");
        let destroyed = state == Some(2);
        let refuses = self.refuses(destroyed);
        let used = self.used(&on);
        if !used.is_empty() {
            return self.reused(&who, &on, &used, &disks, &refuses);
        }
        let place = self.place(&on, &disks);
        let what = if destroyed {
            format!("the ZFS pool {who} on {place} was destroyed, but its labels are still there")
        } else {
            let how = if state == Some(1) { "exported " } else { "" };
            format!("the {how}ZFS pool {who} on {place} isn't imported")
        };
        // A file of this system as a disk: that file is in the backup, or
        // not, like any other.
        if !disks.is_empty() && disks.iter().all(|d| self.backing_file(d).is_some()) {
            let files = if disks.len() == 1 {
                "that file"
            } else {
                "those files"
            };
            let nodes: Vec<String> = disks.iter().map(|d| format!("/dev/{d}")).collect();
            return format!(
                "ZFS: {what}: the backup has no more of it than {files}, and {refuses}; detach {} (`losetup -d {}`), then dump and back up again",
                it_or_them(&disks),
                nodes.join(" ")
            );
        }
        let in_it = if destroyed {
            "nothing that was in it"
        } else {
            "nothing in it"
        };
        format!(
            "ZFS: {what}: {in_it} is in the backup, and {refuses}; {}",
            self.ways_out(p, &on, &disks).join("; ")
        )
    }

    /// The warning of pool P of the labels, which has the name of an imported
    /// one, whose GUID is LIVE, but isn't it: an exported pool, an earlier
    /// install's rpool or a real one, that nothing reads, so the backup
    /// doesn't have it, and load makes nothing on it (load/commands.rs's
    /// WARNING note) and refuses to wipe it in place (load/unbacked.rs
    /// `stale_pool_problems`; audit list A entry 6).  Said now, while saving
    /// it is cheapest, and with the care that any pool to be imported takes
    /// (`idle_pool_warnings`).
    fn stale_pool(&self, p: &Value, live: &str) -> String {
        let name = p.get_str("name").unwrap_or_default();
        let guid = crate::load::commands::guid_text(p.get("pool_guid")).unwrap_or_default();
        let (all, on) = (members(p), self.top(&members(p)));
        let used = self.used(&on);
        let mut disks: Vec<String> = Vec::new();
        for d in on.iter().flat_map(|n| self.disks(n)) {
            if !disks.contains(&d) {
                disks.push(d);
            }
        }
        if !used.is_empty() {
            let who = format!("{} (GUID {guid})", shown(name));
            let isnt = format!(
                "it has the imported {}'s name but isn't it (GUID {live}), and a restore makes nothing of it",
                shown(name)
            );
            return self.reused(&who, &on, &used, &disks, &isnt);
        }
        let all = if all.is_empty() {
            "a disk".to_string()
        } else {
            all.join(", ")
        };
        let (ways, _) = self.to_keep(p, &on, &disks, Some("NEWNAME"));
        format!(
            "ZFS: an exported ZFS pool {name} (GUID {guid}, on {all}) has the imported {name}'s name but isn't it (GUID {live}): it isn't imported, so nothing reads it and it isn't in the backup; load makes nothing on it, and refuses to restore in place onto a disk that holds it unless --accept-empty names its device; {}; if it is an old install's leftover, clear its labels (`zpool labelclear`)",
            ways.join("; ")
        )
    }

    /// Those of a pool's devices ON that are in use, each with what for.
    fn used<'n>(&self, on: &[&'n str]) -> Vec<(&'n str, String)> {
        let used = on.iter().filter_map(|n| Some((*n, self.in_use(n)?)));
        used.collect()
    }

    /// The ways out for pool P, whose devices ON, on DISKS, nothing uses.
    fn ways_out(&self, p: &Value, on: &[&str], disks: &[String]) -> Vec<String> {
        let (mut ways, it) = self.to_keep(p, on, disks, None);
        if self.fam == Some(Family::OpenBsd) {
            return ways;
        }
        ways.push(match self.without(disks) {
            Ok(how) => format!("to leave {it} out, {how}"),
            Err(why) => {
                let why = if why.is_empty() {
                    why
                } else {
                    format!(" ({why})")
                };
                format!(
                    "once the pool isn't needed any more (it is backed up another way, or nothing in it is wanted), clear its labels ({}), which destroys it, and dump again{why}",
                    self.clear(on)
                )
            }
        });
        ways
    }

    /// What to do if pool P, whose devices ON, on DISKS, nothing uses, has
    /// something to keep, and what to call the pool after that.  NEW: the name
    /// to import it under, where it can't have its own.
    fn to_keep(
        &self,
        p: &Value,
        on: &[&str],
        disks: &[String],
        new: Option<&str>,
    ) -> (Vec<String>, &'static str) {
        let mut ways = Vec::new();
        let mut it = "it";
        let other = on.iter().find_map(|n| Some((n, self.other_signature(n)?)));
        if let Some((n, t)) = other {
            ways.push(format!(
                "{n} has the signature of {t} too: make sure first which of the two it holds; if it isn't the pool, don't import that or clear its labels yet, which both write there: save what {n} holds first, then clear them ({}; a new filesystem alone leaves them there), make {n} anew, then dump and back up again",
                self.clear(&[n])
            ));
        }
        if self.fam == Some(Family::OpenBsd) {
            let remade = self.remade(p);
            ways.push(if remade.is_empty() {
                "this system has no ZFS: if it holds data, save that on one that has; if it isn't wanted, clear its labels there (`zpool labelclear -f DEVICE`), and dump again".into()
            } else {
                self.not_yet(p, &remade, new)
            });
            return (ways, it);
        }
        if disks.iter().any(|d| self.zvol(d).is_some()) {
            ways.push(format!(
                "a ZFS volume is most likely a virtual machine's disk: don't import the pool here, {TWO}; back it up from inside that machine (a restore makes the volume anew, but empty)"
            ));
        } else {
            let caution = self.caution(p, on);
            let remade = self.remade(p);
            let after = if other.is_some() || caution.is_some() {
                "otherwise, "
            } else {
                ""
            };
            ways.extend(caution);
            if !remade.is_empty() {
                it = "the pool";
            }
            ways.push(match self.in_vain(on) {
                _ if !remade.is_empty() => format!("{after}{}", self.not_yet(p, &remade, new)),
                None => format!("{after}{}", self.import(p, new)),
                Some(why) => {
                    let want = if p.get_u64("state") == Some(2) {
                        "if what was in it is wanted"
                    } else {
                        "if it holds data"
                    };
                    format!("{after}{want}, back it up another way, as {why}")
                }
            });
        }
        (ways, it)
    }

    /// Why to import a pool that is on ON has no use here, within a sentence:
    /// no backup of this system has a pool's files, or load refuses the dump
    /// of one there all the same.
    fn in_vain(&self, on: &[&str]) -> Option<String> {
        if let Some((os, tree)) = crate::covered::tree_of(self.v) {
            return Some(format!("the backup of {os} is its own tree, {tree}"));
        }
        if crate::load::gnomeos::of(self.v).is_some() {
            return Some("a restore of GNOME OS mounts its root and its ESP only".into());
        }
        let n = on.iter().find(|n| !self.makes(n))?;
        Some(format!(
            "bko-holt load can't make a pool on {} again",
            self.named(n)
        ))
    }

    /// Whether load makes device N again, so that a pool can be on it
    /// (load/commands.rs `assemble`): not a partition of an md array or of a
    /// mapped device, nor a mapped device that is no LV and no LUKS container.
    fn makes(&self, n: &str) -> bool {
        let of = |k: &str| self.v.arr_at(&["storage", k]).iter();
        let is = |d: &Value| d.get_str("name") == Some(n);
        let mut stacks = of("md_arrays").chain(of("dm_devices"));
        if stacks.any(|d| d.arr_at(&["partitions"]).iter().any(is)) {
            return false;
        }
        let mapped = of("dm_devices").find(|d| is(d));
        mapped.is_none_or(|d| match d.str_at(&["dm", "target"]) {
            Some("crypt") => d.str_at(&["dm", "luks_uuid"]).is_some(),
            target => target == Some("lvm"),
        })
    }

    /// What clears a pool's labels on each of DEVS: `zpool labelclear`, and
    /// where there is none, what takes away the signatures and zeroes the two
    /// labels at the front, the ones that the dump looks for (probe/zfs.rs).
    /// `wipefs` alone may leave those: an older one takes no more than the
    /// uberblocks' magic numbers.
    fn clear(&self, devs: &[&str]) -> String {
        let how = |dev: &str| match self.fam {
            None if !self.sys.installed("zpool") => {
                format!("`wipefs -a {dev} && dd if=/dev/zero of={dev} bs=1M count=1`")
            }
            Some(Family::OpenBsd) => format!("`dd if=/dev/zero of={dev} bs=1m count=1`"),
            _ => format!("`zpool labelclear -f {dev}`"),
        };
        // (OpenBSD has a GPT partition by another name than the dump.)
        let obsd = self.fam == Some(Family::OpenBsd);
        match devs {
            [_] if obsd => how("DEVICE"),
            [one] => how(&self.node(one)),
            all => {
                let node = |n: &&str| if obsd { self.named(n) } else { self.node(n) };
                let all: Vec<String> = all.iter().map(node).collect();
                format!("{} for each of {}", how("DEVICE"), all.join(", "))
            }
        }
    }

    /// Device N as `clear`'s commands take it, a shell's word.
    fn node(&self, n: &str) -> String {
        let dm = self.dev(n).and_then(|d| d.str_at(&["dm", "dm_name"]));
        crate::load::shell_quote(&match (self.fam, dm) {
            (None, Some(m)) => format!("/dev/mapper/{m}"),
            // (There zpool looks a device up by its name.)
            (Some(Family::NetBsd | Family::Illumos), _) => n.to_string(),
            _ => format!("/dev/{n}"),
        })
    }

    /// The devices that pool P's labels name but that aren't here, each by its
    /// GUID and whether `zpool detach` takes it, being one of a mirror (or in
    /// place of another): put to another use (`reused`), or broken, or on a
    /// disk that this run leaves out.
    fn absent(&self, p: &Value) -> Vec<(u64, bool)> {
        fn leaves(v: &Value, detach: bool, out: &mut Vec<(u64, bool)>) {
            let kids = v.arr_at(&["children"]);
            for k in kids {
                let of = v.get_str("type").unwrap_or_default();
                leaves(k, ["mirror", "replacing", "spare"].contains(&of), out);
            }
            if kids.is_empty() && v.get_str("type") == Some("disk") {
                out.extend(v.get_u64("guid").map(|g| (g, detach)));
            }
        }
        let of = |n: &&str| self.content(n)?.get_str("vdev_guid")?.parse().ok();
        let here: Option<Vec<u64>> = members(p).iter().map(of).collect();
        let Some(here) = here else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for top in p.arr_at(&["top_level_vdevs"]) {
            leaves(top, false, &mut out);
        }
        out.retain(|(g, _)| !here.contains(g));
        out
    }

    /// Those that pool P has lost: `absent`, but none where this run leaves
    /// out a disk, which may have it.
    fn lost(&self, p: &Value) -> Vec<(u64, bool)> {
        if self.left_out().is_empty() {
            self.absent(p)
        } else {
            Vec::new()
        }
    }

    /// The devices here that ZFS would take for pool P's, or may, by a label of
    /// theirs, but that aren't its `members` as the dump sees them: those hold
    /// something else now, and the labels are at their end, where the dump
    /// doesn't look (probe/zfs.rs), or are on a disk that this run leaves out.
    /// Whatever the pool's other labels say of its vdevs, which is no more than
    /// the one that each is in: any label with the pool's GUID counts, and a
    /// cache or spare device's, which has none, unless an imported pool has it.
    fn remade(&self, p: &Value) -> Vec<Remade> {
        let pool = crate::load::commands::guid_text(p.get("pool_guid"));
        let Some(pool) = pool.and_then(|g| g.parse::<u64>().ok()) else {
            return Vec::new();
        };
        let tops = p.arr_at(&["top_level_vdevs"]);
        let has = |top: u64| tops.iter().any(|t| t.get_u64("guid") == Some(top));
        let members = members(p);
        let mut found = Vec::new();
        self.each_device(&mut |name, src| {
            if members.iter().any(|m| self.stacked(m, name)) {
                return;
            }
            let mut labels = crate::probe::zfs::labels_of(src);
            labels.retain(|l| match l.pool {
                Some(of) => of == pool,
                None => !self.has_aux(name, l.guid),
            });
            // (Its own before one that may be any pool's.)
            labels.sort_by_key(|l| l.pool.is_none());
            let Some(first) = labels.first() else {
                return;
            };
            let others = crate::probe::probe_all(src).into_iter();
            let others = others.filter(|c| {
                let of = c.uuid.as_deref();
                c.kind != "zfs_member" || of.is_some_and(|u| u != pool.to_string())
            });
            let now = others.map(|c| {
                let label = c.label.filter(|l| !l.is_empty());
                let label = label.map_or_else(String::new, |l| format!(" {l:?}"));
                format!("{}{label}", c.kind)
            });
            let parts = self.all.iter().any(|b| b.parent.as_deref() == Some(name))
                || self
                    .dev(name)
                    .is_some_and(|d| !d.arr_at(&["partitions"]).is_empty());
            let now = now.reduce(|a, b| format!("{a}, {b}"));
            let now = now.or_else(|| self.by_udev(name).map(str::to_string));
            let remade = Remade {
                dev: name.to_string(),
                size: src.size(),
                now: now.or_else(|| parts.then(|| "partitions".to_string())),
                aux: first.pool.is_none().then_some(first.guid),
                vital: first.data.is_some_and(|top| !has(top)),
            };
            // One with its labels at the start, and nothing else, is whole.
            let whole = labels.iter().any(|l| l.front) && remade.now.is_none();
            found.push((remade, whole));
        });
        // (A disk ends where its last partition does: that has the labels.)
        let names: Vec<&str> = found.iter().map(|(r, _)| r.dev.as_str()).collect();
        let top = self.top(&names);
        let in_disk = |n: &str| {
            let d = self.dev(n).into_iter();
            let mut parts = d.flat_map(|d| d.arr_at(&["partitions"]));
            parts.any(|q| q.get_str("name").is_some_and(|q| names.contains(&q)))
        };
        let keep = |(r, whole): &(Remade, bool)| {
            let n = r.dev.as_str();
            !whole && top.contains(&n) && !in_disk(n)
        };
        let keep: Vec<bool> = found.iter().map(keep).collect();
        let found = found.into_iter().zip(keep);
        found.filter_map(|((r, _), k)| k.then_some(r)).collect()
    }

    /// Whether devices A and B are one, or one lies on the other: a disk and
    /// its partition, or what is on that.
    fn stacked(&self, a: &str, b: &str) -> bool {
        let over = |a: &str, b: &str| {
            let parts = self.dev(a).into_iter();
            let mut parts = parts.flat_map(|d| d.arr_at(&["partitions"]));
            parts.any(|q| q.get_str("name") == Some(b))
                || crate::load::release::stack(&self.all, a)
                    .iter()
                    .any(|x| x == b)
        };
        a == b || over(a, b) || over(b, a)
    }

    /// Whether an imported pool has device N, or the vdev GUID, as a cache or
    /// a spare.
    fn has_aux(&self, n: &str, guid: u64) -> bool {
        let pools = self
            .v
            .arr_at(&["storage", "zfs", "tools", "imported_pools"]);
        let lists = pools
            .iter()
            .flat_map(|q| ["l2cache", "spares"].map(|k| q.at(&["vdevs", k])));
        let mut all = lists.flatten().filter_map(Value::as_object).flatten();
        let path = format!("/dev/{n}");
        all.any(|(name, d)| {
            let is = crate::load::commands::guid_text(d.get("guid"));
            is == Some(guid.to_string()) || *name == path || d.get_str("path") == Some(&path)
        })
    }

    /// Calls F with each device here that may be one of a pool, by its name:
    /// of Linux each block device, those that this run leaves out too, else
    /// the dump's disks and their partitions.
    fn each_device(&self, f: &mut dyn FnMut(&str, &dyn ByteSource)) {
        if !self.sys.privileged {
            return;
        }
        for b in &self.all {
            // (ZFS takes none that is smaller.  What can't be read was said.)
            if b.size_bytes >= 64 << 20 {
                if let Ok(src) = FileSource::open(&self.sys.p(&b.dev_path())) {
                    f(&b.name, &src);
                }
            }
        }
        if self.fam.is_none() {
            return;
        }
        for d in self.v.arr_at(&["storage", "disks"]) {
            let (Some(name), Some(path)) = (d.get_str("name"), d.get_str("path")) else {
                continue;
            };
            let size = d.get_u64("size_bytes").unwrap_or(0);
            let Ok(src) = FileSource::open_sized(&self.sys.p(path), size) else {
                continue;
            };
            f(name, &src);
            for q in d.arr_at(&["partitions"]) {
                let of = |k: &str| q.get_u64(k);
                if let (Some(name), Some(start), Some(len)) =
                    (q.get_str("name"), of("start_bytes"), of("size_bytes"))
                {
                    let inner = &src;
                    f(name, &OffsetSource { inner, start, len });
                }
            }
        }
    }

    /// What to do before pool P is imported that has lost these, `remade`.
    /// Once their labels are cleared the next dump says how to import it, as
    /// NEW if that isn't its own name.
    fn not_yet(&self, p: &Value, remade: &[Remade], new: Option<&str>) -> String {
        let named = |aux: bool| -> Vec<String> {
            let of = remade.iter().filter(|r| r.aux.is_some() == aux);
            of.map(|r| self.named(&r.dev)).collect()
        };
        let (own, aux) = (named(false), named(true));
        let devs: Vec<&str> = remade.iter().map(|r| r.dev.as_str()).collect();
        let now: Vec<String> = remade
            .iter()
            .map(|r| {
                let n = &r.dev;
                let at = self.dev(n).map_or(&[][..], |d| d.arr_at(&["mounted_at"]));
                let at: Vec<&str> = at.iter().filter_map(Value::as_str).collect();
                let at = if at.is_empty() {
                    String::new()
                } else {
                    format!(", mounted at {}", at.join(", "))
                };
                match &r.now {
                    Some(now) => format!("{n} holds {now} now{at}"),
                    None => format!("{n} may hold something else now"),
                }
            })
            .collect();
        let (have, hold) = if remade.len() == 1 {
            ("has", "holds")
        } else {
            ("have", "hold")
        };
        let of = |its: &[String], one: &str, more: &str| {
            let were = if its.len() == 1 { one } else { more };
            format!("{} {were} of this pool", its.join(", "))
        };
        let of_it = format!("{} too", of(&own, "was a device", "were devices"));
        let (one, more) = (
            "was a cache or spare device, maybe",
            "were cache or spare devices, maybe",
        );
        let maybe = of(&aux, one, more);
        let (were, would) = match (own.len(), aux.len()) {
            (_, 0) => (format!("{of_it} and still {have} its labels"), "would"),
            (0, 1) => (format!("{maybe}, and still has its labels"), "may"),
            (0, _) => (format!("{maybe}, and still have their labels"), "may"),
            _ => {
                let both = format!("{of_it}, {maybe}, and they still have their labels");
                (both, "would")
            }
        };
        // (An older wipefs leaves what ZFS goes by, at the end too.)
        let obsd = self.fam == Some(Family::OpenBsd);
        let clear = if obsd || self.fam.is_none() && !self.sys.installed("zpool") {
            let how = |r: &Remade| {
                let dev = self.node(&r.dev);
                let ends = crate::probe::zfs::zero_end_labels(&dev, r.size);
                if obsd {
                    // (OpenBSD has a GPT partition by another name.)
                    let dd = format!("dd if=/dev/zero of={dev} bs=1m count=1 && {ends}");
                    let dd = dd.replace(&dev, "DEVICE").replace("256K", "256k");
                    return format!("`{dd}` for {}", r.dev);
                }
                format!("`wipefs -a {dev} && dd if=/dev/zero of={dev} bs=1M count=1 && {ends}`")
            };
            let how: Vec<String> = remade.iter().map(how).collect();
            how.join(", ")
        } else {
            self.clear(&devs)
        };
        let devs = devs.join(", ");
        let name = new.map_or_else(|| pool_word(p), str::to_string);
        // Without the last labels of a stripe's half what is left of the pool
        // is out of reach.
        let vital: Vec<&str> = remade
            .iter()
            .filter(|r| r.vital)
            .map(|r| r.dev.as_str())
            .collect();
        let salvage = if vital.is_empty() {
            String::new()
        } else {
            let there = " on a system that has ZFS";
            let there = if obsd { there } else { "" };
            format!(
                " (the pool can't be imported without {}: if what may be left in it is wanted, import it after that{there}, `zpool import {}`, which writes over {devs}, back it up another way and export it again)",
                vital.join(", "),
                import_args(p, new)
            )
        };
        let taken: Vec<String> = remade
            .iter()
            .filter_map(|r| Some(format!("`zpool remove {name} {}`", r.aux?)))
            .collect();
        let taken = if taken.is_empty() {
            String::new()
        } else {
            format!(
                "; a cache or spare device that was its own is to be taken out of it once it is imported ({})",
                taken.join(", ")
            )
        };
        format!(
            "{were}, but {}: don't import the pool yet, here or elsewhere, as ZFS {would} take {devs} back by them and write over that; save what {devs} {hold} first{salvage}, then clear them ({clear}; a new filesystem alone leaves them there), make {devs} anew, then dump again, which says what to do about the pool{taken}",
            now.join(", ")
        )
    }

    /// How to have pool P in the next backup, its datasets hiding nothing of
    /// this system's.  A device that it has lost stays in its config, by the
    /// path it was at, which may be another filesystem's now: load would make
    /// both there, or refuse a device that it doesn't know.
    /// NEW: the name to import it under, where it can't have its own.
    fn import(&self, p: &Value, new: Option<&str>) -> String {
        let want = if p.get_u64("state") == Some(2) {
            "to have it back"
        } else {
            "if it holds data"
        };
        let name = new.map_or_else(|| pool_word(p), str::to_string);
        let under = new.map_or("", |_| " under another name");
        // (That counts what has been taken out of the pool too.)
        let tops = p.arr_at(&["top_level_vdevs"]).len();
        let all = p.get_u64("vdev_children").unwrap_or(0);
        let log = if usize::try_from(all).is_ok_and(|n| n > tops) {
            ", with -m too if a log device of it is missing, which `zpool remove` takes out then"
        } else {
            ""
        };
        // (NetBSD's zfs has no encryption.)
        let keys = if self.fam == Some(Family::NetBsd) {
            ""
        } else {
            ",keystatus"
        };
        let dump = if self.left_out().is_empty() {
            "dump"
        } else {
            "dump with all of its disks"
        };
        let lost = self.lost(p);
        let mut mend = String::new();
        for (word, new, detach) in [("detach", "", true), ("replace", " NEWDISK", false)] {
            let its = lost.iter().filter(|(_, d)| *d == detach);
            let how = its.map(|(g, _)| format!("`zpool {word} {name} {g}{new}`"));
            let how: Vec<String> = how.collect();
            if !how.is_empty() {
                mend = format!(
                    "{mend}{word} what it has lost, which `zpool status` shows as UNAVAIL ({}), ",
                    how.join(", ")
                );
            }
        }
        format!(
            "{want}, import it{under} without mounting it (`zpool import {}`{log}) and see where its datasets go (`zfs list -o name,mountpoint,canmount{keys}`): if one would hide files of this system, export the pool again and back it up another way; else load the keys it needs, mount everything in it, {mend}then {dump} and back up again",
            import_args(p, new)
        )
    }

    /// What to do instead of importing pool P, on ON, where another system
    /// may be using it: a virtual machine whose disk an LV is, or, unless the
    /// pool was exported or destroyed, the one its labels name.  None where
    /// they name this one.
    fn caution(&self, p: &Value, on: &[&str]) -> Option<String> {
        let lvs: Vec<(&str, &str)> = on
            .iter()
            .filter_map(|n| {
                let d = self.dev(n)?;
                Some((d.str_at(&["dm", "vg"])?, d.str_at(&["dm", "lv"])?))
            })
            .collect();
        if !lvs.is_empty() {
            let list = |f: &dyn Fn(&str) -> String, by: &str| {
                let l: Vec<String> = lvs
                    .iter()
                    .map(|(vg, lv)| f(&format!("{vg}/{lv}")))
                    .collect();
                l.join(by)
            };
            let image = if lvs.iter().all(|(vg, lv)| self.imaged(vg, lv)) {
                let s = if lvs.len() == 1 { "" } else { "s" };
                format!(
                    ", or stop it and deactivate the volume{s} (`lvchange -an {}`), so that the next dump has an image of {}",
                    list(&crate::load::shell_quote, " "),
                    it_or_them(&lvs)
                )
            } else {
                String::new()
            };
            return Some(format!(
                "if a virtual machine uses {}, don't import the pool here, {TWO}: back it up from inside that machine{image}",
                list(&shown, ", ")
            ));
        }
        if matches!(p.get_u64("state"), Some(1 | 2)) {
            return None;
        }
        let host = p
            .get_str("hostname")
            .filter(|h| !h.is_empty() && *h != "(none)");
        let id = p.get_u64("hostid").filter(|i| *i != 0);
        let other_host = host.is_some() && host != self.v.str_at(&["host", "hostname"]);
        let own_id = id.and(self.hostid());
        let labels = match host {
            Some(h) if other_host => format!(" (its labels name {})", shown(h)),
            Some(_) if own_id.is_none() || own_id == id => return None,
            None if own_id.is_some() && own_id == id => return None,
            _ if own_id.is_some() => " (its labels have another hostid)".into(),
            _ => String::new(),
        };
        Some(format!(
            "if another system, such as a virtual machine, still uses it{labels}, don't import it here, {TWO}: back it up there"
        ))
    }

    /// This system's hostid as `zpool import` goes by it: on Linux spl's
    /// (not the rescue stick's, for a system that it opened), else
    /// /etc/hostid's, else 0.  None where it isn't known.
    fn hostid(&self) -> Option<u64> {
        match self.fam {
            None => {
                let spl = (!self.sys.offline_source())
                    .then(|| self.sys.read_trim("/sys/module/spl/parameters/spl_hostid"))
                    .flatten()
                    .and_then(|t| t.parse().ok())
                    .filter(|i| *i != 0);
                let file = || {
                    let b = self.sys.read_bytes("/etc/hostid")?;
                    Some(u32::from_ne_bytes(b.get(..4)?.try_into().ok()?).into())
                };
                Some(spl.or_else(file).unwrap_or(0))
            }
            Some(Family::FreeBsd) => {
                let t = self.sys.run("sysctl", &["-n", "kern.hostid"])?;
                t.trim().parse().ok()
            }
            Some(_) => None,
        }
    }

    /// Whether the next dump has an image of LV VG/LV once nothing has it
    /// active.
    fn imaged(&self, vg: &str, lv: &str) -> bool {
        let vgs = self.v.arr_at(&["storage", "lvm", "volume_groups"]);
        let pvs: Vec<String> = vgs
            .iter()
            .filter(|g| g.get_str("name") == Some(vg))
            .flat_map(|g| g.arr_at(&["physical_volumes"]))
            .filter_map(|p| Some(format!("/dev/{}", p.get_str("device")?)))
            .collect();
        crate::qubes::imaged_once_inactive(self.sys, vg, lv, &pvs)
    }

    /// The warning of pool WHO, on ON, some of which, USED (each with what
    /// for), are in use for something else now: an older pool, or a mirror
    /// that lost a disk to that and may still be whole on the others.  To
    /// import it or to clear those labels would destroy what is there now.
    fn reused(
        &self,
        who: &str,
        on: &[&str],
        used: &[(&str, String)],
        disks: &[String],
        refuses: &str,
    ) -> String {
        let names: Vec<&str> = used.iter().map(|(n, _)| *n).collect();
        let (free, names) = (
            on.iter()
                .filter(|n| !names.contains(n))
                .map(|n| self.named(n))
                .collect::<Vec<_>>()
                .join(", "),
            names.join(", "),
        );
        let (is, hold) = if let [(n, now)] = used {
            (format!("{n} is in use ({now}), but still has"), "holds")
        } else {
            let each: Vec<String> = used.iter().map(|(n, w)| format!("{n} ({w})")).collect();
            (
                format!("{} are in use, but still have", each.join(", ")),
                "hold",
            )
        };
        let (pool, then) = if free.is_empty() {
            (
                format!("an older ZFS pool, {who}, that isn't imported: "),
                "then dump and back up again".to_string(),
            )
        } else {
            (
                format!(
                    "the ZFS pool {who}, which isn't imported and may still be on {free}: nothing in it is in the backup, and "
                ),
                format!("then dump again, which says what to do about {free}"),
            )
        };
        let what = match (self.without(disks), self.in_vain(&[])) {
            // (There the backup has nothing of those disks as it is.)
            (Ok(how), Some(why)) => format!("{how} ({why})"),
            (without, _) => {
                let or = without.map_or_else(|_| String::new(), |how| format!("; or {how}"));
                let used: Vec<&str> = used.iter().map(|(n, _)| *n).collect();
                format!(
                    "save that first, then clear them ({}; a new filesystem alone leaves them there), make {names} anew, {then}{or}",
                    self.clear(&used)
                )
            }
        };
        format!(
            "ZFS: {is} the labels of {pool}{refuses}; don't import that pool or clear its labels on {names} yet, which would destroy what {names} {hold} now: {what}"
        )
    }

    /// That load refuses the dump (a DESTROYED pool's: may), and its option
    /// that leaves the pools that aren't imported alone, with all of their
    /// disks (`Layout::only_pools`): where it has pools to keep, and those
    /// disks have nothing the system needs.
    fn refuses(&self, destroyed: bool) -> String {
        let may = if destroyed { "may refuse" } else { "refuses" };
        let refuses = format!("bko-holt load {may} this dump as it stands");
        let pools: Vec<String> = self
            .v
            .arr_at(&["storage", "zfs", "tools", "imported_pools"])
            .iter()
            .filter_map(|p| p.get_str("name").map(str::to_string))
            .collect();
        // (A backup that has no pool's files has none to keep.)
        if pools.is_empty() || self.in_vain(&[]).is_some() {
            return refuses;
        }
        let Ok(layout) = crate::load::layout::Layout::from_json(self.v.clone()) else {
            return refuses;
        };
        let only = layout.only_pools(&pools);
        if !only.problems.is_empty() || only.disks.is_empty() {
            return refuses;
        }
        let mut lost: Vec<&str> = Vec::new();
        for m in self.v.arr_at(&["storage", "mounts"]) {
            if let (Some(at), Some(d)) = (m.get_str("target"), m.get_str("device")) {
                if layout.on_disks(d, &only.disks, 0) && !lost.contains(&at) {
                    lost.push(at);
                }
            }
        }
        if lost.iter().any(|at| super::system_mount(at)) {
            return refuses;
        }
        let too = if lost.is_empty() {
            String::new()
        } else {
            format!(", {} too", lost.join(", "))
        };
        format!(
            "{refuses} (--pools {} leaves all of {} out of the restore instead{too})",
            crate::load::shell_quote(&pools.join(",")),
            only.disks.join(", ")
        )
    }

    /// How to dump again without DISKS, which leaves out this run's own
    /// left-out ones too.  Err: why that is no way out, empty where there is
    /// nothing to say of it (on NetBSD and illumos dump has no such option).
    fn without(&self, disks: &[String]) -> Result<String, String> {
        if disks.is_empty() || !matches!(self.fam, None | Some(Family::FreeBsd)) {
            return Err(String::new());
        }
        if let Some((d, why)) = self.needed(disks).or_else(|| self.stays(disks)) {
            return Err(format!("{d} can't be left out: {why}"));
        }
        let left = self.left_out();
        let out: Vec<String> = left.iter().chain(disks).cloned().collect();
        let list = |flag: &str, ds: &[String]| {
            let l: Vec<String> = ds.iter().map(|d| format!("{flag} {d}")).collect();
            l.join(" ")
        };
        let how = if self.takes(&[], &out) {
            list("--exclude-disk", &out)
        } else {
            // --exclude-disk takes no disk with active swap; --only-disk,
            // which this run had then, leaves it out.
            let kept: Vec<String> = self
                .v
                .arr_at(&["storage", "disks"])
                .iter()
                .filter_map(|d| d.get_str("name").map(str::to_string))
                .filter(|d| !disks.contains(d) && self.zvol(d).is_none())
                .collect();
            let zvols = disks.iter().any(|d| self.zvol(d).is_some());
            if left.is_empty() || kept.is_empty() || zvols || !self.takes(&kept, &[]) {
                return Err(String::new());
            }
            list("--only-disk", &kept)
        };
        let those = if disks.len() == 1 {
            "that disk"
        } else {
            "those disks"
        };
        let too = if left.is_empty() { "" } else { " too" };
        Ok(format!(
            "dump again without {those}{too} ({how}), which leaves out everything on {}",
            it_or_them(disks)
        ))
    }

    /// Whether dump takes these disks to keep and to leave out.
    fn takes(&self, only: &[String], exclude: &[String]) -> bool {
        match self.fam {
            None => super::choose_disks(self.sys, only, exclude).is_ok(),
            Some(Family::FreeBsd) => {
                crate::other::freebsd::choose_disks(self.sys, only, exclude).is_ok()
            }
            Some(_) => false,
        }
    }

    /// The first of DISKS that the system needs, and what for.
    fn needed(&self, disks: &[String]) -> Option<(String, String)> {
        let needed = match self.fam {
            None => super::needed_by_system(self.sys, disks, true),
            Some(Family::FreeBsd) => crate::other::freebsd::needed_by_system(self.sys, disks, true),
            Some(_) => Vec::new(),
        };
        needed.into_iter().next()
    }

    /// The first of DISKS that a dump can't do without, and why: dump leaves
    /// out the disks and their partitions alone, so an md array or a
    /// device-mapper device (an open LUKS container) on one stays, on
    /// nothing, and so does an imported pool, and load refuses that; and of
    /// a volume group or a filesystem on other disks too half would stay.
    fn stays(&self, disks: &[String]) -> Option<(String, String)> {
        let on = |n: &str| self.disks(n).into_iter().find(|d| disks.contains(d));
        let elsewhere = |n: &str| self.disks(n).iter().any(|d| !disks.contains(d));
        for k in ["md_arrays", "dm_devices"] {
            for n in self.v.arr_at(&["storage", k]) {
                let n = n.get_str("name").unwrap_or_default();
                if let Some(d) = on(n) {
                    return Some((d, format!("{} is on it", self.named(n))));
                }
            }
        }
        let zfs = |k: &[&str]| self.v.arr_at(&[&["storage", "zfs"], k].concat());
        let aux = zfs(&["tools", "imported_pools"]).iter().any(|q| {
            ["spares", "l2cache"]
                .iter()
                .any(|k| q.at(&["vdevs", k]).is_some_and(|x| !x.is_null()))
        });
        for p in zfs(&["pools_from_labels"]) {
            let of = if imported(self.v, p) {
                format!(
                    "of the imported pool {}",
                    shown(p.get_str("name").unwrap_or_default())
                )
            } else if aux && crate::load::commands::aux_label(p) {
                "a pool has as a spare or a cache".to_string()
            } else {
                continue;
            };
            let m = members(p);
            // (FreeBSD's dump drops a pool that is on those disks alone.)
            if self.fam.is_some() && !m.iter().any(|n| elsewhere(n)) {
                continue;
            }
            if let Some((n, d)) = m.iter().find_map(|n| Some((n, on(n)?))) {
                return Some((d, format!("{n} is a device {of}")));
            }
        }
        let devices = |v: &Value, k: &str| -> Vec<String> {
            let name = |d: &Value| {
                d.as_str()
                    .or_else(|| d.get_str("device"))
                    .map(str::to_string)
            };
            v.arr_at(&[k]).iter().filter_map(name).collect()
        };
        let groups = self.v.arr_at(&["storage", "lvm", "volume_groups"]).iter();
        let groups = groups.map(|g| {
            let n = shown(g.get_str("name").unwrap_or_default());
            (format!("volume group {n}"), devices(g, "physical_volumes"))
        });
        let btrfs = self.v.arr_at(&["storage", "btrfs"]).iter();
        let btrfs = btrfs.map(|b| ("a btrfs".to_string(), devices(b, "devices")));
        let xfs = self.v.arr_at(&["storage", "xfs_external_logs"]).iter();
        let xfs = xfs.map(|x| {
            let devs = ["filesystem_device", "log_device"].iter();
            let devs = devs.filter_map(|k| x.get_str(k).map(str::to_string));
            ("an xfs with its log".to_string(), devs.collect())
        });
        // (The dump doesn't say which devices a bcachefs has.)
        let mounts = self.sys.read("/proc/self/mountinfo").unwrap_or_default();
        let mounts = crate::mounts::parse_mountinfo(&mounts);
        let bcachefs = mounts.iter().filter(|m| m.fstype == "bcachefs");
        let bcachefs = bcachefs.map(|m| {
            (
                "a bcachefs".to_string(),
                super::multi_device(self.sys, m, None),
            )
        });
        let mut several = groups.chain(btrfs).chain(xfs).chain(bcachefs);
        several.find_map(|(what, devs)| {
            let d = devs.iter().find_map(|n| on(n))?;
            devs.iter().any(|n| elsewhere(n)).then(|| {
                (
                    d,
                    format!("{what} is on {}, not on that disk alone", devs.join(", ")),
                )
            })
        })
    }

    /// The whole disks here that the dump hasn't: those this run was told
    /// to leave out, and not a ZFS volume that went with its pool.
    fn left_out(&self) -> Vec<String> {
        let here: Vec<String> = match self.fam {
            None => {
                let labels = self.v.arr_at(&["storage", "zfs", "pools_from_labels"]);
                let has = |p: String| labels.iter().any(|l| l.get_str("name") == Some(&p));
                self.all
                    .iter()
                    .filter(|b| super::is_whole_disk(b) && super::zvol_pool(b).is_none_or(has))
                    .map(|b| b.name.clone())
                    .collect()
            }
            Some(Family::FreeBsd) => crate::other::freebsd::disks(self.sys)
                .into_iter()
                .map(|d| d.name)
                .collect(),
            Some(_) => Vec::new(),
        };
        let disks = self.v.arr_at(&["storage", "disks"]);
        here.into_iter()
            .filter(|n| !disks.iter().any(|d| d.get_str("name") == Some(n)))
            .collect()
    }

    /// ON less the devices that another of them lies on, by however many
    /// layers: an md member (metadata 1.0 is at the end), a mirrored LV's
    /// legs and a multipath disk's paths show the labels of what is on the
    /// device above them.
    fn top<'n>(&self, on: &[&'n str]) -> Vec<&'n str> {
        let below = |n: &str| {
            crate::load::release::stack(&self.all, n)
                .iter()
                .skip(1)
                .any(|u| on.contains(&u.as_str()))
        };
        on.iter().filter(|n| !below(n)).copied().collect()
    }

    /// The dump's entry of device N (a GELI provider's is its partition's).
    fn dev(&self, n: &str) -> Option<&Value> {
        let n = n.strip_suffix(".eli").unwrap_or(n);
        [
            "disks",
            "softraid_volumes",
            "md_arrays",
            "dm_devices",
            "loop_devices",
        ]
        .iter()
        .flat_map(|k| self.v.arr_at(&["storage", k]))
        .flat_map(|d| {
            std::iter::once(d)
                .chain(d.arr_at(&["partitions"]))
                .chain(d.arr_at(&["label_partitions"]))
        })
        .find(|d| d.get_str("name") == Some(n))
    }

    /// The whole disks that device N is on.
    fn disks(&self, n: &str) -> Vec<String> {
        if self.fam.is_none() {
            return crate::load::release::bases(&self.all, n);
        }
        let n = n.strip_suffix(".eli").unwrap_or(n);
        let is = |x: &Value| x.get_str("name") == Some(n);
        self.v
            .arr_at(&["storage", "disks"])
            .iter()
            .filter(|d| {
                is(d)
                    || d.arr_at(&["partitions"]).iter().any(is)
                    || d.arr_at(&["label_partitions"]).iter().any(is)
            })
            .filter_map(|d| d.get_str("name").map(str::to_string))
            .collect()
    }

    /// The ZFS volume that whole disk N is, by udev's link.
    fn zvol(&self, n: &str) -> Option<String> {
        let b = self.all.iter().find(|b| b.name == n)?;
        let mut links = b.udev.links.iter();
        links.find_map(|l| l.strip_prefix("/dev/zvol/").map(str::to_string))
    }

    /// The file that loop device N is.
    fn backing_file(&self, n: &str) -> Option<String> {
        let b = self.all.iter().find(|b| b.name == n)?;
        b.loop_backing_file.clone()
    }

    /// Device N and what else it is known by: a device-mapper device's name,
    /// a ZFS volume, a loop device's file.
    fn named(&self, n: &str) -> String {
        let dm = self.dev(n).and_then(|d| d.str_at(&["dm", "dm_name"]));
        let also = dm
            .filter(|m| *m != n)
            .map(str::to_string)
            .or_else(|| self.zvol(n))
            .or_else(|| self.backing_file(n));
        also.map_or_else(|| n.to_string(), |a| format!("{n} ({})", shown(&a)))
    }

    /// A pool's devices ON, and the DISKS they are on where those are
    /// others.
    fn place(&self, on: &[&str], disks: &[String]) -> String {
        let names = |l: &[&str]| {
            let l: Vec<String> = l.iter().map(|n| self.named(n)).collect();
            l.join(", ")
        };
        if disks.iter().all(|d| on.contains(&d.as_str())) {
            return names(on);
        }
        let s = if disks.len() == 1 { "" } else { "s" };
        let disks: Vec<&str> = disks.iter().map(String::as_str).collect();
        format!("{} of disk{s} {}", names(on), names(&disks))
    }

    /// What device N is in use for, where the dump shows it.
    fn in_use(&self, n: &str) -> Option<String> {
        let d = self.dev(n)?;
        let list = |k: &str| {
            let l: Vec<&str> = d.arr_at(&[k]).iter().filter_map(Value::as_str).collect();
            l.join(", ")
        };
        let (at, by, ty) = (list("mounted_at"), list("holders"), self.other_signature(n));
        if !at.is_empty() {
            Some(format!("{} mounted at {at}", ty.unwrap_or("a filesystem")))
        } else if !by.is_empty() {
            let ty = ty.map_or_else(String::new, |t| format!("{t}, "));
            Some(format!("{ty}with {by} on it"))
        } else if !d.arr_at(&["partitions"]).is_empty() {
            Some("it has partitions".to_string())
        } else {
            let n = n.strip_suffix(".eli").unwrap_or(n);
            let swaps = self.v.arr_at(&["storage", "swaps"]);
            let swap = swaps.iter().any(|s| s.get_str("device") == Some(n));
            swap.then(|| "active swap".to_string())
        }
    }

    /// What the dump found on device N.
    fn content(&self, n: &str) -> Option<&Value> {
        let d = self.dev(n)?;
        if n.strip_suffix(".eli").is_some() {
            d.at(&["geli", "content"])
        } else {
            d.get("content")
        }
    }

    /// The first signature on device N other than ZFS's: one that a probe here
    /// knows, or udev's name for what none does (`BitLocker`, written over the
    /// first of the labels).
    fn other_signature(&self, n: &str) -> Option<&str> {
        let c = self.content(n)?;
        let others = c.arr_at(&["other_signatures"]).iter();
        c.get_str("type")
            .into_iter()
            .chain(others.filter_map(Value::as_str))
            .find(|t| *t != "zfs_member")
            .or_else(|| self.by_udev(n))
    }

    /// Udev's name for what is on device N, where no probe here knows such a
    /// thing.  (One that a probe does know, and didn't find, isn't there any
    /// more.)
    fn by_udev(&self, n: &str) -> Option<&str> {
        let b = self.all.iter().find(|b| b.name == n)?;
        crate::probe::only_udevs(b.udev.get("ID_FS_TYPE"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::{FakeRunner, SourceChroot};

    const COLS: &str = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot";

    /// rpool as `zfs` shows it imported with ALT as its altroot (none: as
    /// the running system imports it), read-only or not.
    fn runner(alt: Option<&str>, readonly: bool) -> FakeRunner {
        let a = alt.unwrap_or("");
        let row = |name: &str, used: u64, mp: &str, canmount: &str| {
            format!(
                "{name}\tfilesystem\t{used}\t1000\t96\t{mp}\t{canmount}\tyes\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\t-\n"
            )
        };
        let root_mp = if a.is_empty() {
            "/".to_string()
        } else {
            a.to_string()
        };
        let list = row("rpool", 2_590_957_568, &root_mp, "off")
            + &row("rpool/ROOT", 2_500_000_000, "none", "off")
            + &row("rpool/ROOT/ubuntu", 2_400_000_000, &root_mp, "noauto")
            + &row(
                "rpool/ROOT/ubuntu/var",
                400_000_000,
                &format!("{a}/var"),
                "on",
            )
            + &row("rpool/data", 1, "legacy", "on");
        let (alloc, free) = if readonly {
            (0, 11_811_160_064u64)
        } else {
            (2_603_696_128u64, 9_207_463_936)
        };
        let get = format!(
            "size\t11811160064\t-\nallocated\t{alloc}\t-\nfree\t{free}\t-\naltroot\t{}\t{}\nreadonly\t{}\t-\nashift\t12\tlocal\n",
            if a.is_empty() { "-" } else { a },
            if a.is_empty() { "default" } else { "local" },
            if readonly { "on" } else { "off" }
        );
        FakeRunner::default()
            .with("zpool list -H -o name", "rpool\n")
            .with("zpool get -H -p -o property,value,source all rpool", &get)
            .with(COLS, &list)
            .with(
                "zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all",
                &format!("rpool\tmountpoint\t{root_mp}\tlocal\nrpool/ROOT/ubuntu\tmountpoint\t{root_mp}\tlocal\nrpool/data\tmountpoint\tlegacy\tlocal\n"),
            )
    }

    fn tools(r: FakeRunner, source: Option<SourceChroot>) -> Value {
        let t = crate::testutil::Tree::new("zfs-offline");
        let s = Sys::new(t.root(), Box::new(r), true).with_source(source);
        zfs_tools_json(&s, true)
    }

    fn src() -> Option<SourceChroot> {
        Some(SourceChroot {
            altroot: "/mnt/bko-src".into(),
            etc_upper: None,
            ..Default::default()
        })
    }

    fn mountpoints(v: &Value) -> Vec<(String, String, Option<String>)> {
        v.get("datasets")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|d| {
                (
                    d.get_str("name").unwrap().to_string(),
                    d.get_str("mountpoint").unwrap_or("-").to_string(),
                    d.at(&["properties", "mountpoint", "value"])
                        .and_then(Value::as_str)
                        .map(str::to_string),
                )
            })
            .collect()
    }

    /// stick-stacks S3: the opener's read-only import under its altroot,
    /// dumped from the chroot, gives the running system's mountpoints, boot
    /// environments and space in use; the running system's dump, a pool
    /// with an altroot of its own included, is as before.
    #[test]
    fn offline_import_reads_as_the_running_pool() {
        let running = tools(runner(None, false), None);
        let offline = tools(runner(Some("/mnt/bko-src"), true), src());
        assert_eq!(mountpoints(&offline), mountpoints(&running));
        assert_eq!(
            mountpoints(&running)[2],
            ("rpool/ROOT/ubuntu".into(), "/".into(), Some("/".into()))
        );
        let names = |v: &Value| -> Vec<String> {
            crate::zfs_be::list(v)
                .iter()
                .map(|b| b.dataset.clone())
                .collect()
        };
        assert_eq!(names(&running), vec!["rpool/ROOT/ubuntu".to_string()]);
        assert_eq!(names(&offline), names(&running));
        // allocated: the root dataset's used, not the import's 0.
        let pool = |v: &Value, k: &str| v.at(&["imported_pools", "0", k]).and_then(Value::as_u64);
        assert_eq!(pool(&offline, "allocated"), Some(2_590_957_568));
        assert_eq!(pool(&offline, "free"), Some(11_811_160_064 - 2_590_957_568));
        assert_eq!(pool(&running, "allocated"), Some(2_603_696_128));
        // The same import read on the running system (no source): as
        // `zfs` says, altroot and all.
        let mine = tools(runner(Some("/mnt/bko-src"), true), None);
        assert_eq!(mountpoints(&mine)[0].1, "/mnt/bko-src");
        assert_eq!(pool(&mine, "allocated"), Some(0));
        // Another altroot than the opener's: left as it is.
        let other = tools(runner(Some("/mnt/x"), true), src());
        assert_eq!(mountpoints(&other)[3].1, "/mnt/x/var");
        assert_eq!(pool(&other, "allocated"), Some(0));
    }

    /// F6 (the user, 2026-12-16): the datasets of an inactive boot
    /// environment the opener mounted on the stick for the backup (the
    /// state's `tree_bes`) read as the running system has them, not
    /// mounted, so the BE is an inactive one with its backup sources; every
    /// other dataset, and the dump of a running system, as `zfs` says.
    #[test]
    fn the_openers_boot_environment_mounts_read_as_unmounted() {
        let be = |ds: &str, path: &str| crate::sys::TreeBe {
            dataset: ds.into(),
            path: path.into(),
            options: "ro,zfsutil,nodev,nosuid,noexec".into(),
            at: format!("/run/bko-holt/source/be{}", path.trim_start_matches("/run/bko-be")),
        };
        let with_bes = Some(SourceChroot {
            tree_bes: vec![
                be("rpool/ROOT/ubuntu", "/run/bko-be/ubuntu"),
                be("rpool/ROOT/ubuntu/var", "/run/bko-be/ubuntu/var"),
            ],
            ..src().unwrap()
        });
        let mounted = |v: &Value| -> Vec<(String, String)> {
            v.get("datasets")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .map(|d| (d.get_str("name").unwrap().into(), d.get_str("mounted").unwrap().into()))
                .collect()
        };
        let off = tools(runner(Some("/mnt/bko-src"), true), with_bes.clone());
        let m = mounted(&off);
        assert_eq!(
            m.iter().map(|(n, y)| format!("{n}={y}")).collect::<Vec<_>>(),
            ["rpool=yes", "rpool/ROOT=yes", "rpool/ROOT/ubuntu=no", "rpool/ROOT/ubuntu/var=no", "rpool/data=yes"]
        );
        let bes = crate::zfs_be::list(&off);
        assert!(bes.len() == 1 && bes[0].inactive() && bes[0].path == "/run/bko-be/ubuntu", "{bes:?}");
        assert!(mounted(&tools(runner(Some("/mnt/bko-src"), true), src())).iter().all(|(_, y)| y == "yes"));
        // Not on the running system, whatever a state file says.
        let t = crate::testutil::Tree::new("zfs-offline-running");
        let s = Sys::new(t.root(), Box::new(runner(None, false)), true);
        assert!(mounted(&zfs_tools_json(&s, true)).iter().all(|(_, y)| y == "yes"));
    }

    /// Audit r2names-2: `zfs get -H` prints a value as it is, so a user
    /// property holding a newline or a tab spans lines or fields.  The dump
    /// records the whole value and its source, or the restored dataset
    /// lacks what the source had.
    #[test]
    #[ignore = "r2names-2: a ZFS property holding a newline or tab is recorded cut"]
    fn audit_r2names2_property_values_with_newline_or_tab_are_recorded_whole() {
        let r = runner(None, false).with(
            "zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all",
            "rpool/data\tcom.example:notes\tline 1\nline 2\tlocal\n\
             rpool/data\tcom.example:tabbed\ta\tb\tlocal\n\
             rpool/data\tmountpoint\tlegacy\tlocal\n",
        );
        let v = tools(r, None);
        let data = v
            .get("datasets")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .find(|d| d.get_str("name") == Some("rpool/data"))
            .unwrap();
        let prop = |p: &str| {
            let at = |k: &str| data.at(&["properties", p, k]).and_then(Value::as_str);
            (at("value"), at("source"))
        };
        assert_eq!(
            [
                prop("com.example:notes"),
                prop("com.example:tabbed"),
                prop("mountpoint"),
            ],
            [
                (Some("line 1\nline 2"), Some("local")),
                (Some("a\tb"), Some("local")),
                (Some("legacy"), Some("local")),
            ]
        );
    }
}
