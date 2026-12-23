//! storage.zfs: pools from their vdev labels and zpool.cache, and what
//! the zfs tools say of the imported ones (the BSDs and illumos build theirs
//! with `zfs_section` too).

use super::Ctx;
use crate::json::{Obj, Value};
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
    for (ds, prop, value, source) in zfs_own_props(sys) {
        props
            .entry(ds)
            .or_default()
            .put(&prop, Obj::new().set("value", value).set("source", source));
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
    clone_key_warnings(sys, &datasets);
    Obj::new()
        .set("imported_pools", pools)
        .set("datasets", datasets)
        .set_some("error", error)
        .build()
}

/// A clone keeps its origin's key, so its encryption root can be neither it
/// nor a parent of it; load can't make such a dataset and refuses the plan
/// (audit zfs-2).  Said now, while the source is there to change.
fn clone_key_warnings(sys: &Sys, datasets: &[Value]) {
    for d in datasets {
        let get = |k: &str| d.get(k).and_then(Value::as_str).filter(|v| !v.is_empty() && *v != "-");
        let (Some(name), Some(root)) = (get("name"), get("encryptionroot")) else {
            continue;
        };
        if root == name || name.starts_with(&format!("{root}/")) || get("encryption") == Some("off") {
            continue;
        }
        sys.warn(format!(
            "ZFS: {name} is encrypted with the key of {root}, which is neither it nor one of its parents (a clone keeps its origin's key): load refuses to restore it, as it can't make it so; copy its files into a dataset that isn't a clone, under an encryption root that is it or one of its parents, then dump and back up again"
        ));
    }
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

/// A dataset's own property: (dataset, property, value, source).
type ZfsProp = (String, String, String, String);

/// Every property set on a dataset or received with it (`zfs get -s
/// local,received`), in zfs's order.  `-H` prints a value as it is, so one
/// holding a tab or a newline can pass for more fields or more records
/// (audit r2names-2): records of other datasets among them, from a value
/// anyone may set whom `zfs allow` lets set a user property, which load
/// would give `zfs create -o`.  Names, properties and sources hold neither,
/// so `-o name,property,source` gives the records, one line each; when the
/// values' lines are those, one for one, each with a value but no tab
/// between, no value held a tab or a newline (`one_line_each`).  Else `zfs
/// get -j` (`OpenZFS` 2.3 and later), whose JSON gives each value whole;
/// else each value alone, `zfs get -o value,source PROPERTY DATASET`.
/// Nothing when `zfs get` fails, as before.
fn zfs_own_props(sys: &Sys) -> Vec<ZfsProp> {
    let get = |o: &str| {
        sys.run(
            "zfs",
            &["get", "-H", "-p", "-t", "filesystem,volume", "-s", "local,received", "-o", o, "all"],
        )
    };
    let Some(text) = get("name,property,value,source") else {
        return Vec::new();
    };
    let names = get("name,property,source").map(|o| zfs_get_names(&o));
    if let Some(recs) = names.as_ref().and_then(|n| one_line_each(&text, n)) {
        return recs;
    }
    let json = sys
        .run("zfs", &["get", "-j", "-p", "-t", "filesystem,volume", "-s", "local,received", "all"])
        .and_then(|o| crate::json::parse(&o).ok());
    let Some(names) = names else {
        // The names unread: the JSON's own records, else none (the
        // values' lines can't be split without them).
        let recs = json.as_ref().map(zfs_get_json_records);
        if recs.is_none() {
            sys.warn("`zfs get -o name,property,source` failed and `zfs get -j` gave no JSON: the datasets' own properties (what zfs create -o takes) aren't recorded, so load makes the datasets without them");
        }
        return recs.unwrap_or_default();
    };
    names
        .into_iter()
        .filter_map(|(ds, prop, source)| {
            let from_json = json.as_ref().and_then(|j| {
                let p = j.at(&["datasets", ds.as_str(), "properties", prop.as_str()])?;
                p.str_at(&["source", "type"])
                    .is_some_and(|t| t.eq_ignore_ascii_case(&source))
                    .then(|| p.get_str("value"))
                    .flatten()
                    .map(|v| (v.to_string(), source.clone()))
            });
            let (value, source) = match from_json {
                Some(vs) => vs,
                None => {
                    let one = zfs_get_one(sys, &ds, &prop);
                    if one.is_none() {
                        sys.warn(format!("`zfs get {prop} {ds}` failed: {ds}'s {prop}, set on it, isn't recorded; load makes {ds} without it"));
                    }
                    one?
                }
            };
            Some((ds, prop, value, source))
        })
        .collect()
}

/// `zfs get -H -o name,property,source` lines: (dataset, property, source)
/// each.  None of these can hold a tab or a newline; a line that isn't
/// three fields is passed over.
fn zfs_get_names(out: &str) -> Vec<(String, String, String)> {
    out.split('\n')
        .filter_map(|l| match l.split('\t').collect::<Vec<_>>()[..] {
            [n, p, s] => Some((n.to_string(), p.to_string(), s.to_string())),
            _ => None,
        })
        .collect()
}

/// `zfs get -H -o name,property,value,source`'s TEXT as records, when its
/// lines are NAMES', one for one, each with a value holding no tab between
/// the property and the source: then no value held a tab or a newline
/// (each would make a field or a line more).  A value set between the two
/// commands may change the lines: then None, and the caller reads the
/// values some other way.
fn one_line_each(text: &str, names: &[(String, String, String)]) -> Option<Vec<ZfsProp>> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = if text.is_empty() { Vec::new() } else { text.split('\n').collect() };
    if lines.len() != names.len() {
        return None;
    }
    lines
        .iter()
        .zip(names)
        .map(|(l, (n, p, s))| {
            let v = l
                .strip_prefix(n.as_str())?
                .strip_prefix('\t')?
                .strip_prefix(p.as_str())?
                .strip_prefix('\t')?
                .strip_suffix(s.as_str())?
                .strip_suffix('\t')?;
            (!v.contains('\t')).then(|| (n.clone(), p.clone(), v.to_string(), s.clone()))
        })
        .collect()
}

/// `zfs get -j`'s records of the datasets' own properties, in its order:
/// {"datasets": {NAME: {"properties": {PROP: {"value": V, "source":
/// {"type": "LOCAL"}}}}}}, the source's type in lower case.
fn zfs_get_json_records(j: &Value) -> Vec<ZfsProp> {
    let mut recs = Vec::new();
    for (ds, d) in j.get("datasets").and_then(Value::as_object).into_iter().flatten() {
        for (prop, p) in d.get("properties").and_then(Value::as_object).into_iter().flatten() {
            let src = p.str_at(&["source", "type"]).map(str::to_ascii_lowercase);
            if let (Some(v), Some(s)) = (p.get_str("value"), src.filter(|s| s == "local" || s == "received")) {
                recs.push((ds.clone(), prop.clone(), v.to_string(), s));
            }
        }
    }
    recs
}

/// DS's own PROP, alone: `zfs get -H -p -s local,received -o value,source
/// -- PROP DS` (a user property's name may start with a dash), which
/// prints the value as it is, then a tab and the source.  None when it
/// fails or prints nothing (the property is no longer set there).
fn zfs_get_one(sys: &Sys, ds: &str, prop: &str) -> Option<(String, String)> {
    let out = sys.run("zfs", &["get", "-H", "-p", "-s", "local,received", "-o", "value,source", "--", prop, ds])?;
    let out = out.strip_suffix('\n').unwrap_or(&out);
    let (v, s) = out.rsplit_once('\t')?;
    Some((v.to_string(), s.to_string()))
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
            .with_zfs_props(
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

    /// Audit zfs-2: a clone of an encrypted dataset that isn't under it is
    /// said at dump (load refuses it); one under its encryption root isn't.
    #[test]
    fn an_encrypted_clone_outside_its_encryption_root_is_said() {
        let row = |name: &str, root: &str, origin: &str| {
            format!("{name}\tfilesystem\t1\t1000\t96\t/{name}\ton\tyes\taes-256-gcm\t{root}\tpassphrase\tprompt\tavailable\t{origin}\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\t-\n")
        };
        let list = row("rpool/secure", "rpool/secure", "-")
            + &row("rpool/secure/sub", "rpool/secure", "-")
            + &row("rpool/inner", "rpool/secure", "-").replace("rpool/inner", "rpool/secure/clone")
            + &row("rpool/work", "rpool/secure", "rpool/secure@s");
        let t = crate::testutil::Tree::new("zfs-clone-key");
        let s = Sys::new(t.root(), Box::new(runner(None, false).with(COLS, &list)), true);
        zfs_tools_json(&s, true);
        let w: Vec<String> = s.warnings().into_iter().filter(|w| w.contains("key of")).collect();
        assert!(w.len() == 1 && w[0].contains("rpool/work"), "{w:?}");
    }

    /// rpool's datasets' own properties with values `-H` text can't split
    /// (audit r2names-2): a newline, a tab, a line ending in a tab and
    /// `local` (the dump cut the value there before), a trailing newline,
    /// and one whose lines read as a record of rpool/ROOT/ubuntu's, a
    /// sharenfs it doesn't have: anyone `zfs allow` lets set a user property
    /// on rpool/data could so have load share another dataset.
    const HOSTILE: [(&str, &str, &str); 8] = [
        ("rpool", "mountpoint", "/"),
        ("rpool/ROOT/ubuntu", "mountpoint", "/"),
        ("rpool/data", "com.example:notes", "line 1\nline 2"),
        ("rpool/data", "com.example:tabbed", "a\tb"),
        ("rpool/data", "com.example:cut", "p\tlocal\nq"),
        ("rpool/data", "com.example:trail", "v\n"),
        ("rpool/data", "com.example:evil", "a\tlocal\nrpool/ROOT/ubuntu\tsharenfs\ton"),
        ("rpool/data", "mountpoint", "legacy"),
    ];

    const GET_TEXT: &str = "zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all";
    const GET_NAMES: &str = "zfs get -H -p -t filesystem,volume -s local,received -o name,property,source all";
    const GET_JSON: &str = "zfs get -j -p -t filesystem,volume -s local,received all";

    /// `zfs get -j`'s JSON of HOSTILE, as OpenZFS 2.3 prints it.
    fn hostile_json() -> String {
        let mut by: Vec<(&str, Obj)> = Vec::new();
        for (d, p, v) in HOSTILE {
            let prop = Obj::new()
                .set("value", v)
                .set("source", Obj::new().set("type", "LOCAL").set("data", "-").build())
                .build();
            match by.iter_mut().find(|(n, _)| *n == d) {
                Some((_, o)) => o.put(p, prop),
                None => by.push((d, Obj::new().set(p, prop))),
            }
        }
        let mut ds = Obj::new();
        for (d, o) in by {
            ds.put(d, Obj::new().set("name", d).set("type", "FILESYSTEM").set("properties", o.build()).build());
        }
        Obj::new()
            .set("output_version", Obj::new().set("command", "zfs get").build())
            .set("datasets", ds.build())
            .build()
            .compact()
    }

    /// The runner with HOSTILE's `-H` text; NAMES: its names too; JSON:
    /// `zfs get -j` (OpenZFS 2.3 on); ONE: each value alone.
    fn hostile(names: bool, json: bool, one: bool) -> FakeRunner {
        let text: String = HOSTILE.iter().map(|(d, p, v)| format!("{d}\t{p}\t{v}\tlocal\n")).collect();
        let mut r = runner(None, false).with(GET_TEXT, &text);
        r.answers.remove(GET_NAMES);
        if names {
            let n: String = HOSTILE.iter().map(|(d, p, _)| format!("{d}\t{p}\tlocal\n")).collect();
            r = r.with(GET_NAMES, &n);
        }
        if json {
            r = r.with(GET_JSON, &hostile_json());
        }
        if one {
            for (d, p, v) in HOSTILE {
                r = r.with(&format!("zfs get -H -p -s local,received -o value,source -- {p} {d}"), &format!("{v}\tlocal\n"));
            }
        }
        r
    }

    /// Every dataset's own properties as the dump records them, in its
    /// order: (dataset, property, value, source).
    fn own_props(v: &Value) -> Vec<(String, String, String, String)> {
        let mut out = Vec::new();
        for d in v.get("datasets").and_then(Value::as_array).unwrap() {
            let n = d.get_str("name").unwrap();
            for (p, o) in d.get("properties").and_then(Value::as_object).unwrap() {
                out.push((n.to_string(), p.clone(), o.get_str("value").unwrap().to_string(), o.get_str("source").unwrap().to_string()));
            }
        }
        out
    }

    /// The dump's warnings of `zfs get` (runner() has no `zpool status`).
    fn zfs_get_warnings(s: &Sys) -> Vec<String> {
        s.warnings().into_iter().filter(|w| w.contains("zfs get")).collect()
    }

    fn hostile_props() -> Vec<(String, String, String, String)> {
        HOSTILE.iter().map(|(d, p, v)| (d.to_string(), p.to_string(), v.to_string(), "local".to_string())).collect()
    }

    /// Audit r2names-2: `zfs get -H` prints a value as it is, so a user
    /// property holding a newline or a tab spans lines or fields, and can
    /// read as another dataset's record.  The dump records each value whole
    /// and its source, from `zfs get -j` where this zfs has it, else from
    /// each value alone, and no record a value made up.
    #[test]
    fn audit_r2names2_property_values_with_newline_or_tab_are_recorded_whole() {
        for (json, one) in [(true, false), (false, true), (true, true)] {
            let r = hostile(true, json, one);
            let calls = r.calls.clone();
            let t = crate::testutil::Tree::new("zfs-r2names2");
            let s = Sys::new(t.root(), Box::new(r), true);
            let v = zfs_tools_json(&s, true);
            assert_eq!(own_props(&v), hostile_props(), "json {json}, one {one}");
            let alone = calls.borrow().iter().filter(|c| c.contains(" -- ")).count();
            assert_eq!(alone, if json { 0 } else { HOSTILE.len() }, "json {json}: {:?}", calls.borrow());
            assert!(zfs_get_warnings(&s).is_empty(), "{:?}", s.warnings());
        }
    }

    /// The values' `-H` lines are the names', one for one, with a value
    /// holding no tab between (the usual dump): read as they are, with no
    /// `zfs get -j` and no value asked for alone.
    #[test]
    fn plain_property_values_are_read_from_one_zfs_get() {
        let r = runner(None, false);
        let calls = r.calls.clone();
        let v = tools(r, None);
        let got: Vec<(String, String, String)> = own_props(&v).into_iter().map(|(d, p, v, _)| (d, p, v)).collect();
        assert_eq!(
            got,
            [("rpool", "mountpoint", "/"), ("rpool/ROOT/ubuntu", "mountpoint", "/"), ("rpool/data", "mountpoint", "legacy")]
                .map(|(d, p, v)| (d.to_string(), p.to_string(), v.to_string()))
        );
        let gets: Vec<String> = calls.borrow().iter().filter(|c| c.starts_with("zfs get")).cloned().collect();
        assert_eq!(gets, [GET_TEXT, GET_NAMES]);
    }

    /// With the names unread, the values' text can't be split: `zfs get
    /// -j`'s records alone, else none and a warning, never the text's.
    #[test]
    fn without_the_names_only_json_values_are_recorded() {
        let t = crate::testutil::Tree::new("zfs-nonames");
        let s = Sys::new(t.root(), Box::new(hostile(false, true, true)), true);
        assert_eq!(own_props(&zfs_tools_json(&s, true)), hostile_props());
        assert!(zfs_get_warnings(&s).is_empty(), "{:?}", s.warnings());
        let s = Sys::new(t.root(), Box::new(hostile(false, false, true)), true);
        assert!(own_props(&zfs_tools_json(&s, true)).is_empty());
        let w = zfs_get_warnings(&s);
        assert!(w.len() == 1 && w[0].contains("-o name,property,source") && w[0].contains("aren't recorded"), "{w:?}");
    }

    /// A value asked for alone that zfs no longer gives (unset since): not
    /// recorded, and said; the others are.
    #[test]
    fn a_value_zfs_no_longer_gives_is_said() {
        let mut r = hostile(true, false, true);
        r.answers.remove("zfs get -H -p -s local,received -o value,source -- com.example:evil rpool/data");
        let t = crate::testutil::Tree::new("zfs-gone");
        let s = Sys::new(t.root(), Box::new(r), true);
        let got = own_props(&zfs_tools_json(&s, true));
        let want: Vec<_> = hostile_props().into_iter().filter(|r| r.1 != "com.example:evil").collect();
        assert_eq!(got, want);
        let w = zfs_get_warnings(&s);
        assert!(w.len() == 1 && w[0].contains("com.example:evil") && w[0].contains("rpool/data"), "{w:?}");
    }

    /// `one_line_each`: the text's lines are the names', one for one, each
    /// with a value holding no tab, or None.
    #[test]
    fn one_line_each_takes_only_lines_that_match_the_names() {
        let names = zfs_get_names("a\tp\tlocal\na/b\tq\treceived\n");
        let rec = |d: &str, p: &str, v: &str, s: &str| (d.to_string(), p.to_string(), v.to_string(), s.to_string());
        assert_eq!(one_line_each("a\tp\tx y\tlocal\na/b\tq\t\treceived\n", &names), Some(vec![rec("a", "p", "x y", "local"), rec("a/b", "q", "", "received")]));
        // A tab in a value, a newline in one, the lines in another order, a
        // line more or less: not these names' values.
        for text in [
            "a\tp\tx\ty\tlocal\na/b\tq\tz\treceived\n",
            "a\tp\tx\nb\tlocal\na/b\tq\tz\treceived\n",
            "a/b\tq\tz\treceived\na\tp\tx\tlocal\n",
            "a\tp\tx\tlocal\n",
            "a\tp\tx\tlocal\na/b\tq\tz\treceived\nc\tr\tw\tlocal\n",
            "a\tp\tx\treceived\na/b\tq\tz\treceived\n",
        ] {
            assert_eq!(one_line_each(text, &names), None, "{text:?}");
        }
        assert_eq!(one_line_each("", &[]), Some(Vec::new()));
        assert_eq!(zfs_get_names("a\tp\nb\tq\tlocal\textra\nc\tr\tlocal"), [("c".to_string(), "r".to_string(), "local".to_string())]);
    }
}
