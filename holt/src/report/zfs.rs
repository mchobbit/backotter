//! storage.zfs: pools from their vdev labels and zpool.cache, and what
//! the zfs tools say of the imported ones (the BSDs and illumos build theirs
//! with `zfs_section` too).

use super::Ctx;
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
    stale_pool_warnings(sys, &label_pools, &tools);
    Obj::new()
        .set("pools_from_labels", label_pools)
        .set("zpool_cache", cache)
        .set("tools", tools)
        .build()
}

/// A warning for each pool of the labels (LABEL_POOLS) that has an
/// imported pool's name (TOOLS' `imported_pools`) but another GUID: an
/// exported pool, an earlier install's rpool or a real one, that nothing
/// reads, so the backup doesn't have it, and load makes nothing on it
/// (load/commands.rs's WARNING note) and refuses to wipe it in place
/// (load/unbacked.rs `stale_pool_problems`; audit list A entry 6).  Said
/// now, while saving it is cheapest.
fn stale_pool_warnings(sys: &Sys, label_pools: &[Value], tools: &Value) {
    let text = |v: Option<&Value>| {
        v.and_then(|g| {
            g.as_str()
                .map(str::to_string)
                .or_else(|| g.as_u64().map(|n| n.to_string()))
        })
        .filter(|t| !t.is_empty() && t != "-")
    };
    let imported: Vec<(String, Option<String>)> = tools
        .get("imported_pools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let n = p.get("name").and_then(Value::as_str)?.to_string();
            Some((n, text(p.at(&["properties", "guid"]))))
        })
        .collect();
    for l in label_pools {
        let (Some(name), Some(guid)) = (
            l.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()),
            text(l.get("pool_guid")),
        ) else {
            continue;
        };
        if imported.iter().any(|(_, g)| g.as_deref() == Some(guid.as_str())) {
            continue;
        }
        let Some(live) = imported
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, g)| g.clone())
        else {
            continue;
        };
        let on: Vec<&str> = l
            .get("member_devices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let on = if on.is_empty() {
            "a disk".to_string()
        } else {
            on.join(", ")
        };
        sys.warn(format!(
            "ZFS: an exported ZFS pool {name} (GUID {guid}, on {on}) has the imported {name}'s name but isn't it (GUID {live}): it isn't imported, so nothing reads it and it isn't in the backup; load makes nothing on it, and refuses to restore in place onto a disk that holds it unless --accept-empty names its device; if it holds data, import it under another name (`zpool import {guid} NEWNAME`) and dump and back up again; if it is an old install's leftover, clear its labels (`zpool labelclear`)"
        ));
    }
}

/// A warning for each pool of dump V's labels that isn't imported, for which
/// load refuses the dump (load/commands.rs: "has labels on disk but wasn't
/// imported when the dump was made"): no backup has what is in it, and else
/// only a restore would say so.  FAM is the system, None for Linux.  Load's
/// own exceptions hold: a spare's or a cache device's label (`aux_label`), a
/// pool in raw volumes alone, and one with an imported pool's name, which
/// `stale_pool_warnings` says.  Where the zfs tools failed with ZFS mounted
/// nobody knows what is imported, and `zfs_tools_json` said that.
///
/// The ways out: import it; or leave its disks out of the dump, where that
/// is taken (`may_leave_out`), and clear its labels where it isn't.  Neither
/// import it nor clear them where a device of it is in use for something
/// else now (`in_use`): both would write there.
pub(crate) fn idle_pool_warnings(sys: &Sys, fam: Option<Family>, v: &Value) {
    use crate::load::commands::{aux_label, guid_text, imported_guid};
    let error = v.at(&["storage", "zfs", "tools", "error"]);
    if error.is_some_and(|e| !e.is_null()) {
        return;
    }
    let pools = v.arr_at(&["storage", "zfs", "tools", "imported_pools"]);
    let devs = devices_of(v);
    let dev = |n: &str| devs.iter().copied().find(|d| d.get_str("name") == Some(n));
    let raw = |(_, d): &(&str, Option<&Value>)| {
        let v = d.and_then(|d| d.get("raw_volume"));
        v.is_some_and(|r| !r.is_null())
    };
    for p in v.arr_at(&["storage", "zfs", "pools_from_labels"]) {
        let name = p.get_str("name").filter(|n| !n.is_empty());
        let guid = guid_text(p.get("pool_guid"));
        let on: Vec<(&str, Option<&Value>)> = p
            .arr_at(&["member_devices"])
            .iter()
            .filter_map(Value::as_str)
            .map(|n| (n, dev(n)))
            .collect();
        let imported = pools.iter().any(|q| {
            name.is_some() && q.get_str("name") == name
                || guid.is_some() && imported_guid(q) == guid
        });
        if imported || aux_label(p) || !on.is_empty() && on.iter().all(raw) {
            continue;
        }
        let mut disks: Vec<String> = Vec::new();
        for d in on.iter().flat_map(|(n, _)| disks_under(sys, fam, v, n)) {
            if !disks.contains(&d) {
                disks.push(d);
            }
        }
        let (those, them) = match disks.len() {
            1 => ("that disk", "it"),
            _ => ("those disks", "them"),
        };
        let without = may_leave_out(sys, fam, &disks).map(|()| {
            format!(
                "dump again without {those} (--exclude-disk {}), which leaves out everything on {them}",
                disks.join(" --exclude-disk ")
            )
        });
        let who = match &guid {
            Some(g) => format!("{} (GUID {g})", name.unwrap_or("without a name")),
            None => name.unwrap_or("without a name").to_string(),
        };
        let state = p.get_u64("state");
        let destroyed = state == Some(2);
        if let Some((n, now)) = on.iter().find_map(|(n, d)| Some((n, in_use(v, n, (*d)?)?))) {
            let refuses = if destroyed { "may refuse" } else { "refuses" };
            let or = without.map_or_else(|_| String::new(), |w| format!("; or {w}"));
            sys.warn(format!(
                "ZFS: {n} is in use ({now}), but still has the labels of an older ZFS pool, {who}, that isn't imported: bko-holt load {refuses} this dump as it stands; don't import that pool or clear its labels (`zpool labelclear`), which would destroy what {n} holds now: save that, wipe {n} and make it anew, then dump and back up again{or}"
            ));
            continue;
        }
        let place = place_of(&on, &disks);
        let ways = if fam == Some(Family::OpenBsd) {
            "this system has no ZFS: if it holds data, save that on one that has; if it isn't wanted, clear its labels there (`zpool labelclear`), and dump again".to_string()
        } else {
            let id = guid.as_deref().or(name).unwrap_or_default();
            ways_out(id, destroyed, &on, without)
        };
        if destroyed {
            sys.warn(format!(
                "ZFS: the ZFS pool {who} on {place} was destroyed, but its labels are still there: nothing that was in it is in the backup, and bko-holt load may refuse this dump as it stands; {ways}"
            ));
        } else {
            let how = if state == Some(1) { "exported " } else { "" };
            sys.warn(format!(
                "ZFS: the {how}ZFS pool {who} on {place} isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump as it stands; {ways}"
            ));
        }
    }
}

/// ON, a pool's devices (each with its entry in the dump), and the DISKS
/// they are on where those are others.
fn place_of(on: &[(&str, Option<&Value>)], disks: &[String]) -> String {
    let names: Vec<String> = on
        .iter()
        .map(
            |(n, d)| match d.and_then(|d| d.str_at(&["dm", "dm_name"])) {
                Some(m) if m != *n => format!("{n} ({m})"),
                _ => (*n).to_string(),
            },
        )
        .collect();
    let names = names.join(", ");
    if disks.iter().all(|d| on.iter().any(|(n, _)| d == n)) {
        return names;
    }
    let s = if disks.len() == 1 { "" } else { "s" };
    format!("{names} of disk{s} {}", disks.join(", "))
}

/// The ways out for a pool, ID (its GUID, else its name), that isn't
/// imported and whose devices ON nothing uses: import it, or be rid of it:
/// WITHOUT its disks, or why those can't be left out (`may_leave_out`).
fn ways_out(
    id: &str,
    destroyed: bool,
    on: &[(&str, Option<&Value>)],
    without: Result<String, String>,
) -> String {
    let (want, import) = if destroyed {
        ("to have it back", "zpool import -D")
    } else {
        ("if it holds data", "zpool import")
    };
    // A guest's disk: the next dump has an image of an LV it finds inactive
    // (crate::qubes `raw_volumes`).
    let lvs: Vec<String> = on
        .iter()
        .filter_map(|(_, d)| {
            let (vg, lv) = ((*d)?.str_at(&["dm", "vg"])?, (*d)?.str_at(&["dm", "lv"])?);
            Some(format!("{vg}/{lv}"))
        })
        .collect();
    let guest = if lvs.is_empty() {
        String::new()
    } else {
        format!(
            "if a virtual machine uses it, stop that and deactivate the volume (`lvchange -an {}`), so that the next dump has an image of it; ",
            lvs.join(" ")
        )
    };
    let rid = without.unwrap_or_else(|why| {
        let why = if why.is_empty() {
            why
        } else {
            format!(" ({why})")
        };
        format!("clear its labels (`zpool labelclear`) and dump again{why}")
    });
    let twice = on
        .iter()
        .find_map(|(n, d)| Some((n, other_signature((*d)?)?)))
        .map_or_else(String::new, |(n, t)| {
            format!("; {n} has the signature of {t} too: make sure first which of the two it holds")
        });
    format!(
        "{want}, import it (`{import} {id}`), then dump and back up again; {guest}if it isn't wanted, {rid}{twice}"
    )
}

/// Every device of dump V, each with its partitions.
fn devices_of(v: &Value) -> Vec<&Value> {
    let mut out = Vec::new();
    for k in [
        "disks",
        "softraid_volumes",
        "md_arrays",
        "dm_devices",
        "loop_devices",
    ] {
        for d in v.arr_at(&["storage", k]) {
            out.push(d);
            out.extend(d.arr_at(&["partitions"]));
            out.extend(d.arr_at(&["label_partitions"]));
        }
    }
    out
}

/// The whole disks that device DEV of dump V is on.
fn disks_under(sys: &Sys, fam: Option<Family>, v: &Value, dev: &str) -> Vec<String> {
    if fam.is_none() {
        return crate::load::release::bases(&crate::blockdev::scan(sys), dev);
    }
    // (A GELI provider has its partition's name, and .eli.)
    let dev = dev.strip_suffix(".eli").unwrap_or(dev);
    let is = |x: &Value| x.get_str("name") == Some(dev);
    v.arr_at(&["storage", "disks"])
        .iter()
        .filter(|d| {
            is(d)
                || d.arr_at(&["partitions"]).iter().any(is)
                || d.arr_at(&["label_partitions"]).iter().any(is)
        })
        .filter_map(|d| d.get_str("name").map(str::to_string))
        .collect()
}

/// Whether a dump may leave DISKS out, all of them (--exclude-disk).  Err:
/// why not; empty where there is nothing to say of it (a loop device is no
/// disk; on NetBSD, OpenBSD and illumos dump has no such option).
fn may_leave_out(sys: &Sys, fam: Option<Family>, disks: &[String]) -> Result<(), String> {
    use crate::other::freebsd;
    let (taken, needed) = match fam {
        None => (
            super::choose_disks(sys, &[], disks).is_ok(),
            super::needed_by_system(sys, disks, true),
        ),
        Some(Family::FreeBsd) => (
            freebsd::choose_disks(sys, &[], disks).is_ok(),
            freebsd::needed_by_system(sys, disks, true),
        ),
        Some(_) => (false, Vec::new()),
    };
    match needed.first() {
        Some((d, why)) => Err(format!("{d} can't be left out: {why}")),
        None if taken && !disks.is_empty() => Ok(()),
        None => Err(String::new()),
    }
}

/// What device D of dump V, named N, is in use for, where the dump shows it.
fn in_use(v: &Value, n: &str, d: &Value) -> Option<String> {
    let list = |k: &str| {
        let l: Vec<&str> = d.arr_at(&[k]).iter().filter_map(Value::as_str).collect();
        l.join(", ")
    };
    let (at, by, ty) = (list("mounted_at"), list("holders"), other_signature(d));
    if !at.is_empty() {
        Some(format!("{} mounted at {at}", ty.unwrap_or("a filesystem")))
    } else if !by.is_empty() {
        let ty = ty.map_or_else(String::new, |t| format!("{t}, "));
        Some(format!("{ty}with {by} on it"))
    } else if !d.arr_at(&["partitions"]).is_empty() {
        Some("it has partitions".to_string())
    } else {
        let swaps = v.arr_at(&["storage", "swaps"]);
        let swap = swaps.iter().any(|s| s.get_str("device") == Some(n));
        swap.then(|| "active swap".to_string())
    }
}

/// The first signature on device D other than ZFS's.
fn other_signature(d: &Value) -> Option<&str> {
    let c = d.get("content")?;
    c.get_str("type")
        .into_iter()
        .chain(
            c.arr_at(&["other_signatures"])
                .iter()
                .filter_map(Value::as_str),
        )
        .find(|t| *t != "zfs_member")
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
