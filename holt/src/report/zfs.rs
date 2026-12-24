//! storage.zfs: pools from their vdev labels and zpool.cache, and what
//! the zfs tools say of the imported ones (the BSDs and illumos build theirs
//! with `zfs_section` too).

use super::Ctx;
use crate::json::{Obj, Value};
use crate::other::freebsd::in_pools;
use crate::probe::Content;
use crate::sys::Sys;
use crate::zfs_text;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// Why `PROG CMD` gave nothing.
fn no_answer(sys: &Sys, prog: &str, cmd: &str) -> String {
    if sys.installed(prog) {
        format!("`{prog} {cmd}` failed")
    } else {
        format!("{prog} isn't installed")
    }
}

/// Imported pools' properties and datasets, from the zfs tools.  A zpool
/// that can't be run is no ZFS (null) only while no ZFS file system is
/// mounted (`ZFS_MOUNTED`, from the mount table; a pool that only labels
/// show: `unimported_pool_warnings`); with one mounted, or with
/// pools and a zpool or zfs that can't give their settings, list their
/// datasets or say what is set on them, the section says why in its "error"
/// (and the dump warns), and load refuses the dump (`commands::build)`: no
/// pools, no datasets or the default settings would be a wrong answer.
/// The pools LEFT_OUT (by name) aren't in the dump: zpool isn't asked about
/// them, and nothing is said of them.
pub fn zfs_tools_json(sys: &Sys, zfs_mounted: bool, left_out: &[String]) -> Value {
    let tool_error = |prog: &str, why: &str, what: &str, lacks: &str| -> String {
        let e = format!(
            "{what}, but {why}, so the dump records {lacks}; bko-holt load refuses this dump: make {prog} work and dump again"
        );
        sys.warn_refused(e.clone(), None);
        e
    };
    let no_answer = |prog: &str, cmd: &str| no_answer(sys, prog, cmd);
    let Some(list) = sys.ask("zpool", &["list", "-H", "-o", "name"]) else {
        return if zfs_mounted {
            Obj::new()
                .set(
                    "error",
                    tool_error(
                        "zpool",
                        &no_answer("zpool", "list"),
                        "ZFS file systems are mounted",
                        "no pools or datasets",
                    ),
                )
                .build()
        } else {
            Value::Null
        };
    };
    // The first of what follows that gives no answer: load would make the
    // pools and datasets again with the defaults, unsaid.
    let mut error: Option<String> = None;
    let mut pools: Vec<Value> = Vec::new();
    for name in list.lines().filter(|l| !l.is_empty() && !in_pools(l, left_out)) {
        let mut props = Obj::new();
        let mut local = Obj::new();
        let mut features = Obj::new();
        // The pool's size and space in use (RT10m): `zpool list`'s SIZE,
        // ALLOC and FREE, which `zpool get -p` gives exactly.  Kept apart
        // from `properties` (what `zpool create` takes), and allocated and
        // free vary as the machine runs (judge.py's IGNORED).
        let mut space: [Option<u64>; 3] = [None; 3];
        if let Some(out) = sys.ask(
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
        } else {
            let lacks = format!("none of pool {name}'s settings");
            let why = no_answer("zpool", "get");
            let e = tool_error("zpool", &why, "ZFS pools are imported", &lacks);
            error.get_or_insert(e);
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
    let (mut datasets, unlisted) = if pools.is_empty() {
        (Vec::new(), None)
    } else {
        zfs_datasets(sys)
    };
    if let Some((why, lacks)) = unlisted {
        let e = tool_error("zfs", &why, "ZFS pools are imported", lacks);
        error.get_or_insert(e);
    }
    datasets.retain(|d| !d.get_str("name").is_some_and(|n| in_pools(n, left_out)));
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
        let why = format!(
            "ZFS: {name} is encrypted with the key of {root}, which is neither it nor one of its parents (a clone keeps its origin's key): load refuses to restore it, as it can't make it so; copy its files into a dataset that isn't a clone, under an encryption root that is it or one of its parents, then dump and back up again"
        );
        sys.warn_refused(why, None);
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

/// `zfs list`'s columns, for people to read and for what load works out of
/// a dataset; it makes one from its own properties (`own_properties`).
const COLUMNS: [&str; 27] = [
    "name",
    "type",
    "used",
    "available",
    "referenced",
    "mountpoint",
    "canmount",
    "mounted",
    "encryption",
    "encryptionroot",
    "keyformat",
    "keylocation",
    "keystatus",
    "origin",
    "compression",
    "recordsize",
    "volsize",
    "volblocksize",
    "acltype",
    "xattr",
    "dnodesize",
    "normalization",
    "utf8only",
    "casesensitivity",
    "atime",
    "relatime",
    "copies",
];

/// The user property the dump also gives as a column of each dataset, its
/// own or its nearest parent's, as `zfs list` would.
const AUTO_SNAPSHOT: &str = "com.sun:auto-snapshot";

/// How long a zfs command that goes through every dataset may run: on a
/// small machine one takes 15 to 20 ms a dataset, so with two thousand of
/// them it outlasts the runner's own limit.  (bko-rescue waits for a
/// report's dump by it: rescue's app/report.rs, REPORT_MS.)
const WALK_LIMIT: Duration = Duration::from_secs(600);

/// Why a zfs command that goes through every dataset gave nothing, and
/// whether that is for want of time.
struct NoWalk {
    why: String,
    late: bool,
}

/// What `zfs ARGS`, which goes through every dataset, prints within LIMIT.
/// One that fails is run once more, as load refuses a dump without its
/// answer; not one that ran out of its time.
fn zfs_walk(sys: &Sys, args: &[&str], limit: Duration) -> Result<String, NoWalk> {
    let cmd = args.first().copied().unwrap_or_default();
    for _ in 0..2 {
        let start = Instant::now();
        if let Some(out) = sys.run_within("zfs", args, limit) {
            return Ok(out);
        }
        if !sys.installed("zfs") {
            return Err(NoWalk { why: "zfs isn't installed".into(), late: false });
        }
        if start.elapsed() >= limit {
            let why = format!("`zfs {cmd}` hadn't ended after {} minutes", limit.as_secs() / 60);
            return Err(NoWalk { why, late: true });
        }
    }
    Err(NoWalk { why: format!("`zfs {cmd}` failed"), late: false })
}

/// A dataset's own property, by name: (dataset, property, source).
type OwnName = (String, String, String);

/// The imported pools' file systems and volumes, in zfs's order: `zfs
/// list`'s columns of each and its own properties; and, where zfs doesn't
/// say all of it, why and what the dump then lacks.  The columns and the
/// values may hold tabs and newlines (`zfs_text`), the names can't, so it
/// is by the names that both are told apart.
fn zfs_datasets(sys: &Sys) -> (Vec<Value>, Option<(String, &'static str)>) {
    let none = |e: NoWalk| (Vec::new(), Some((e.why, "none of their datasets")));
    let (cols, listed) = match zfs_list(sys) {
        Ok(l) => l,
        Err(e) => return none(e),
    };
    let get = |sources: &str, fields: &str| {
        zfs_walk(
            sys,
            &["get", "-H", "-p", "-t", "filesystem,volume", "-s", sources, "-o", fields, "all"],
            WALK_LIMIT,
        )
    };
    // (A dataset's type, say, has no source: so each dataset has a line.)
    let (names, own) = match get("local,received,none", "name,property,source") {
        Ok(out) => zfs_get_names(&out),
        Err(e) => return none(e),
    };
    let (props, error) = match get("local,received", "name,property,value,source") {
        Ok(out) => (own_properties(sys, &out, own), None),
        Err(e) => (BTreeMap::new(), Some((e.why, "none of their datasets' own properties"))),
    };
    let cell = |v: &str| {
        if v == "-" {
            Value::Null
        } else {
            v.parse::<u64>().map_or_else(|_| Value::from(v), Value::UInt)
        }
    };
    let own_value = |ds: &str| {
        let own = props.get(ds)?.0.iter().find(|(p, _)| p == AUTO_SNAPSHOT)?;
        own.1.get_str("value").map(cell)
    };
    let recs = zfs_text::records(&listed, &names, 1);
    let mut datasets = Vec::with_capacity(names.len());
    for (ds, rec) in names.iter().zip(recs) {
        let row = rec
            .map(|r| r.split('\t').map(str::to_string).collect::<Vec<_>>())
            .filter(|r| r.len() + 1 == cols.len())
            .or_else(|| zfs_list_one(sys, ds, &cols));
        let Some(row) = row else {
            sys.warn(format!("`zfs list {ds}` failed: {ds} isn't recorded, so load doesn't make it (if it was destroyed while the dump was made, that is as it should be)"));
            continue;
        };
        let mut o = Obj::new().set("name", ds.as_str());
        for (k, v) in cols[1..].iter().zip(&row) {
            o.put(k, cell(v));
        }
        let auto = std::iter::successors(Some(ds.as_str()), |d| d.rsplit_once('/').map(|(up, _)| up))
            .find_map(own_value);
        o.put(AUTO_SNAPSHOT, auto.unwrap_or(Value::Null));
        // Every property set on a dataset or received with it, user
        // properties included: the columns are for people to read, these
        // are what `zfs create -o` needs to make the dataset again.
        o.put("properties", props.get(ds).cloned().unwrap_or_default());
        datasets.push(o.build());
    }
    (datasets, error)
}

/// `zfs list -H -p`'s text for every file system and volume, and its
/// columns.  A zfs without some of COLUMNS (illumos': no acltype, no
/// relatime) refuses the list: then only the columns its datasets have.
fn zfs_list(sys: &Sys) -> Result<(Vec<&'static str>, String), NoWalk> {
    // (origin, volsize and the like show only on datasets that have one:
    // kept, as every zfs has them.)
    const CLASSIC: [&str; 10] = [
        "name",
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
    let list = |cols: &[&str]| {
        let cols = cols.join(",");
        zfs_walk(sys, &["list", "-H", "-p", "-t", "filesystem,volume", "-o", &cols], WALK_LIMIT)
    };
    let mut cols = COLUMNS.to_vec();
    let refused = match list(&cols) {
        Ok(out) => return Ok((cols, out)),
        Err(e) if e.late => return Err(e),
        Err(e) => e,
    };
    let known = ["get", "-H", "-t", "filesystem,volume", "-o", "property", "all"];
    let known = zfs_walk(sys, &known, WALK_LIMIT).map_err(|_| refused)?;
    let known: BTreeSet<&str> = known.lines().map(str::trim).collect();
    cols.retain(|c| CLASSIC.contains(c) || known.contains(c));
    list(&cols).map(|out| (cols, out))
}

/// DS's row by itself, less its name: `zfs list`'s COLS, those that hold
/// free text each asked for alone.  None when zfs doesn't say.
fn zfs_list_one(sys: &Sys, ds: &str, cols: &[&str]) -> Option<Vec<String>> {
    let plain: Vec<&str> = cols.iter().copied().filter(|c| !zfs_text::free_text(c)).collect();
    let out = sys.run("zfs", &["list", "-H", "-p", "-o", &plain.join(","), ds])?;
    let row: Vec<&str> = out.trim_end_matches('\n').split('\t').collect();
    if row.len() != plain.len() || row[0] != ds {
        return None;
    }
    let mut row = row.into_iter();
    let mut whole = Vec::with_capacity(cols.len());
    for c in cols {
        whole.push(if zfs_text::free_text(c) {
            let v = sys.run("zfs", &["get", "-H", "-p", "-o", "value", c, ds])?;
            v.strip_suffix('\n').unwrap_or(&v).to_string()
        } else {
            row.next()?.to_string()
        });
    }
    whole.remove(0);
    Some(whole)
}

/// `zfs get -H -s local,received,none -o name,property,source all`'s lines:
/// every dataset, and the properties set on each or received with it.  None
/// of the three fields can hold a tab or a newline.
fn zfs_get_names(out: &str) -> (Vec<String>, Vec<OwnName>) {
    let mut datasets: Vec<String> = Vec::new();
    let mut own = Vec::new();
    for l in out.split('\n') {
        let [ds, prop, source] = l.split('\t').collect::<Vec<_>>()[..] else {
            continue;
        };
        if datasets.last().is_none_or(|d| d != ds) {
            datasets.push(ds.to_string());
        }
        if matches!(source, "local" | "received") {
            own.push((ds.to_string(), prop.to_string(), source.to_string()));
        }
    }
    (datasets, own)
}

/// Each dataset's own properties: OWN's, their values from TEXT, what `zfs
/// get -H -s local,received -o name,property,value,source all` prints.  A
/// value TEXT doesn't settle, or whose source is another by now, is asked
/// for alone.
fn own_properties(sys: &Sys, text: &str, own: Vec<OwnName>) -> BTreeMap<String, Obj> {
    let keys: Vec<String> = own.iter().map(|(ds, prop, _)| format!("{ds}\t{prop}")).collect();
    let recs = zfs_text::records(text, &keys, 2);
    let mut props: BTreeMap<String, Obj> = BTreeMap::new();
    for ((ds, prop, source), rec) in own.into_iter().zip(recs) {
        let whole = rec
            .and_then(|r| r.strip_suffix(source.as_str())?.strip_suffix('\t'))
            .map(|v| (v.to_string(), source));
        let Some((value, source)) = whole.or_else(|| zfs_get_one(sys, &ds, &prop)) else {
            sys.warn(format!("`zfs get {prop} {ds}` failed: {ds}'s {prop}, set on it, isn't recorded; load makes {ds} without it"));
            continue;
        };
        let p = Obj::new().set("value", value).set("source", source);
        props.entry(ds).or_default().put(&prop, p);
    }
    props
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
        if let Some(t) = sys.ask("zpool", &["status", "-P", name]) {
            if let Some(v) = parse_zpool_status_text(&t, name) {
                return v;
            }
        }
        sys.warn_refused(format!("zpool status {name} failed: the pool's vdev tree (log, cache, spare vdevs) isn't recorded, and bko-holt load refuses this dump without it"), None);
        return Value::Null;
    };
    match crate::json::parse(&out) {
        Ok(v) => {
            let pool = v.at(&["pools", name]);
            let pick = |k: &str| pool.and_then(|p| p.get(k)).cloned().unwrap_or(Value::Null);
            if pick("vdevs").is_null() {
                sys.warn_refused(format!("zpool status -j {name} says nothing of its vdevs: the pool's vdev tree isn't recorded, and bko-holt load refuses this dump without it"), None);
            }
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
            sys.warn_refused(
                format!(
                    "zpool status -j {name}: unreadable JSON ({} at {}): the pool's vdev tree isn't recorded, and bko-holt load refuses this dump without it",
                    e.message, e.offset
                ),
                None,
            );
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
                // The pool's own line, by its whole name: ZFS allows
                // spaces in one, at its end too.
                let own = body
                    .strip_prefix(pool)
                    .is_some_and(|r| r.is_empty() || r.starts_with(char::is_whitespace));
                let key = match name {
                    _ if own => "vdevs",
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
        &[],
    )
}

/// The report's zfs section from the devices' signatures (name, content):
/// pools from their vdev labels, the first zpool.cache of `caches` there
/// is, and what zpool and zfs say of the imported pools (`ZFS_MOUNTED`: the
/// mount table has a file system of type zfs; see `zfs_tools_json`).  Without
/// the pools LEFT_OUT, by name, but for their zpool.cache entries: a warning
/// of one would say load refuses a dump that has nothing of it.
pub fn zfs_section(
    sys: &Sys,
    members: &[(String, &Content)],
    caches: &[&str],
    zfs_mounted: bool,
    left_out: &[String],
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
        .filter(|(_, (cfg, ..))| !cfg.get_str("name").is_some_and(|n| in_pools(n, left_out)))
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
    let tools = zfs_tools_json(sys, zfs_mounted, left_out);
    stale_pool_warnings(sys, &label_pools, &tools);
    Obj::new()
        .set("pools_from_labels", label_pools)
        .set("zpool_cache", cache)
        .set("tools", tools)
        .build()
}

/// How `unimported_pool_warnings`' text for label record L begins: its
/// devices and its name.  bko-backup knows it by that, for a pool its setup
/// left out.
pub fn unimported_pool_words(l: &Value) -> String {
    let on: Vec<&str> = l.arr_at(&["member_devices"]).iter().filter_map(Value::as_str).collect();
    let on = if on.is_empty() { "a disk".to_string() } else { on.join(", ") };
    match l.get_str("name").filter(|n| !n.is_empty()) {
        Some(n) => format!("ZFS: the labels on {on} have the pool {n} "),
        None => format!("ZFS: the labels on {on} have a pool of no name "),
    }
}

/// The pools whose labels are on the disks but that weren't imported, as
/// far as the dump knows (ZFS, its section; DM, its dm devices): load refuses
/// the dump for each (`commands::unimported_pools`, the test it uses itself),
/// so the dump says so, and what makes one that load takes.  Whether zpool
/// answers or not, and one exported or destroyed too, as load doesn't look at
/// the label's state.  Not one with a device among SAID, which
/// `crate::qubes::warn_unmounted_lvs` named: a guest's, most likely.
/// EXCLUDE: this system's dump takes --exclude-disk.
pub(crate) fn unimported_pool_warnings(sys: &Sys, zfs: &Value, dm: &[Value], said: &[String], exclude: bool) {
    let listed = zfs.at(&["tools", "imported_pools"]).is_some();
    for l in crate::load::commands::unimported_pools(zfs, dm) {
        let on: Vec<&str> = l.arr_at(&["member_devices"]).iter().filter_map(Value::as_str).collect();
        if on.iter().any(|d| said.iter().any(|s| s == d)) {
            continue;
        }
        // (POOL_STATE_EXPORTED, POOL_STATE_DESTROYED.)
        let (state, option) = match l.get("state").and_then(Value::as_u64) {
            Some(1) => ("exported", ""),
            Some(2) => ("destroyed", " -D"),
            _ => ("in use", ""),
        };
        let why = if listed {
            format!("{} it isn't imported here, so the dump records", if state == "in use" { "but" } else { "and" })
        } else {
            format!("but {}, so the dump can't tell whether it is imported and records", no_answer(sys, "zpool", "list"))
        };
        // (By GUID: another pool may have the name.)
        let guid = l.get_str("pool_guid").filter(|g| crate::sys::is_pool_id(g));
        sys.warn_refused(
            format!(
                "{}{state}, {why} none of its settings or datasets; bko-holt load refuses this dump: {}if the pool is this system's, import it (`zpool import{option}{}`), else {}, then dump and back up again",
                unimported_pool_words(l),
                if listed { "" } else { "make zpool work; " },
                guid.map_or(String::new(), |g| format!(" {g}")),
                if exclude {
                    "leave its disks out (`bko-holt dump --exclude-disk`) or, on devices that hold nothing else, clear its labels (`zpool labelclear`)"
                } else {
                    "detach its disks or, on devices that hold nothing else, clear its labels (`zpool labelclear`)"
                }
            ),
            None,
        );
    }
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
    use crate::sys::{FakeRunner, Runner, SourceChroot, ZFS_NAMES, ZFS_OWN};

    const COLS: &str = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies";

    /// rpool as `zfs` shows it imported with ALT as its altroot (none: as
    /// the running system imports it), read-only or not.
    fn runner(alt: Option<&str>, readonly: bool) -> FakeRunner {
        let a = alt.unwrap_or("");
        let row = |name: &str, used: u64, mp: &str, canmount: &str| {
            format!(
                "{name}\tfilesystem\t{used}\t1000\t96\t{mp}\t{canmount}\tyes\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\n"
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
        zfs_tools_json(&s, true, &[])
    }

    fn src() -> Option<SourceChroot> {
        Some(SourceChroot {
            altroot: "/mnt/bko-src".into(),
            etc_upper: None,
            ..Default::default()
        })
    }

    /// Tools that fail where load then refuses the dump (its tools error, or
    /// a pool without its vdev tree): marked for the backup too.
    #[test]
    fn failed_tools_are_marked_as_refused_by_load() {
        let refused = |r: FakeRunner, mounted: bool| -> Vec<String> {
            let t = crate::testutil::Tree::new("zfs-refused");
            let s = Sys::new(t.root(), Box::new(r), true);
            zfs_tools_json(&s, mounted, &[]);
            let marked: Vec<String> = s
                .restore_refused()
                .unwrap_or_default()
                .iter()
                .map(|x| x.get_str("text").unwrap().to_string())
                .collect();
            assert!(marked.iter().all(|m| s.warnings().contains(m)));
            marked
        };
        let none = refused(FakeRunner::default(), true);
        assert!(
            none.len() == 1 && none[0].contains("no pools or datasets"),
            "{none:?}"
        );
        // No ZFS here at all: nothing to say.
        assert!(refused(FakeRunner::default(), false).is_empty());
        let status = refused(runner(None, false), true);
        assert!(
            status.len() == 1 && status[0].starts_with("zpool status rpool failed"),
            "{status:?}"
        );
        // `-j` that answers with something else than the pool's tree.
        let json = "zpool status -j --json-int -P rpool";
        for (out, says) in [("{", "unreadable JSON"), (r#"{"pools": {}}"#, "says nothing of its vdevs")] {
            let got = refused(runner(None, false).with(json, out), true);
            assert!(got.len() == 1 && got[0].contains(says), "{got:?}");
        }
        let tree = r#"{"pools": {"rpool": {"vdevs": {"rpool": {"vdevs": {}}}}}}"#;
        let healthy = refused(runner(None, false).with(json, tree), true);
        assert!(healthy.is_empty(), "{healthy:?}");
        // The text of a zpool without -j is an answer.
        let text = "  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME        STATE     READ WRITE CKSUM\n\trpool       ONLINE       0     0     0\n\t  /dev/vda3  ONLINE       0     0     0\n\nerrors: No known data errors\n";
        let old = refused(runner(None, false).with("zpool status -P rpool", text), true);
        assert!(old.is_empty(), "{old:?}");
    }

    /// A pool that only labels show: load refuses the dump, and the dump says
    /// so, once for each, with what makes one that load takes; whether zpool
    /// answers or not, and whatever state the labels have it in (F2 of
    /// 904f1d11's review).  Nothing is said of a cache device or spare, of a
    /// pool inside raw volumes or one the LVs' warning named, or on a machine
    /// with no pool; an imported pool's namesake has its own warning, which
    /// is no refusal.
    #[test]
    fn a_pool_that_wasnt_imported_is_refused() {
        let label = |name: &str, guid: u64, state: Option<u64>| {
            let st = state.map(|s| format!(r#", "state": {s}"#)).unwrap_or_default();
            // (A spare's or cache device's has neither name nor pool.)
            let of = if guid == 0 { String::new() } else { format!(r#""name": "{name}", "pool_guid": {guid}, "#) };
            let cfg = crate::json::parse(&format!(r#"{{{of}"guid": 9{st}}}"#)).unwrap();
            Content {
                kind: "zfs_member".into(),
                usage: "filesystem",
                uuid: None,
                label: None,
                version: None,
                details: Obj::new(),
                extra: Some(cfg),
            }
        };
        let raw = |names: &[&str]| -> Vec<Value> {
            let dm = |n: &&str| crate::json::parse(&format!(r#"{{"name": "{n}", "raw_volume": {{"image": "x"}}}}"#)).unwrap();
            names.iter().map(dm).collect()
        };
        // (marked as refused, only warned of)
        let said = |r: FakeRunner, members: &[(&str, Content)], mounted: bool, dm: &[Value], named: &[&str], exclude: bool| {
            let t = crate::testutil::Tree::new("zfs-unimported");
            let s = Sys::new(t.root(), Box::new(r), true);
            let m: Vec<(String, &Content)> = members.iter().map(|(n, c)| (n.to_string(), c)).collect();
            let v = zfs_section(&s, &m, &[], mounted, &[]);
            let named: Vec<String> = named.iter().map(ToString::to_string).collect();
            unimported_pool_warnings(&s, &v, dm, &named, exclude);
            let marked: Vec<String> =
                s.restore_refused().unwrap_or_default().iter().map(|x| x.get_str("text").unwrap().to_string()).collect();
            let plain: Vec<String> = s.warnings().into_iter().filter(|w| !marked.contains(w)).collect();
            (marked, plain)
        };
        let tank = |state| [("sdb1", label("tank", 7, state)), ("sdc1", label("tank", 7, state))];
        let fails = FakeRunner::default;
        let none = || fails().with("zpool list -H -o name", "");
        let mut wrong = Vec::new();
        for (what, r, state, starts, fix) in [
            ("no answer", fails(), Some(0), "in use, but `zpool list` failed, so the dump can't tell whether it is imported and records none", "make zpool work; if the pool is this system's, import it (`zpool import 7`)"),
            ("no answer, no state", fails(), None, "in use, but `zpool list` failed", "`zpool import 7`"),
            ("no answer, exported", fails(), Some(1), "exported, but `zpool list` failed", "make zpool work; if the pool is this system's, import it (`zpool import 7`)"),
            ("no answer, destroyed", fails(), Some(2), "destroyed, but `zpool list` failed", "`zpool import -D 7`"),
            ("in use", none(), Some(0), "in use, but it isn't imported here, so the dump records none", "refuses this dump: if the pool is this system's, import it (`zpool import 7`)"),
            ("exported", none(), Some(1), "exported, and it isn't imported here", "refuses this dump: if the pool is this system's, import it (`zpool import 7`)"),
            ("destroyed", none(), Some(2), "destroyed, and it isn't imported here", "`zpool import -D 7`"),
        ] {
            let (w, plain) = said(r, &tank(state), false, &[], &[], true);
            let starts = format!("ZFS: the labels on sdb1, sdc1 have the pool tank {starts}");
            let says = ["bko-holt load refuses this dump", fix, "--exclude-disk", "zpool labelclear", "then dump and back up again"];
            if w.len() != 1 || !plain.is_empty() || !w[0].starts_with(&starts) || !says.iter().all(|x| w[0].contains(x)) {
                wrong.push(format!("{what}: {w:?}, {plain:?}"));
            }
        }
        // A dump without --exclude-disk (illumos's, NetBSD's, OpenBSD's).
        let (w, _) = said(none(), &tank(Some(1)), false, &[], &[], false);
        if w.len() != 1 || w[0].contains("--exclude-disk") || !w[0].contains("detach its disks") {
            wrong.push(format!("no --exclude-disk: {w:?}"));
        }
        // With ZFS mounted, zpool's failure is one more refusal of load's.
        let (w, _) = said(fails(), &tank(Some(0)), true, &[], &[], true);
        if !(w.len() == 2 && w[0].starts_with("ZFS file systems are mounted") && w[1].starts_with("ZFS: the labels on sdb1, sdc1")) {
            wrong.push(format!("ZFS mounted: {w:?}"));
        }
        // One device in a raw volume: refused still.  Two pools: two.
        let two = [("sdb1", label("tank", 7, Some(1))), ("sdc1", label("", 8, Some(0)))];
        for (what, dm, n) in [("one raw", raw(&["sdb1"]), 1), ("none raw", raw(&[]), 2)] {
            let members = if n == 1 { &tank(Some(0))[..] } else { &two[..] };
            let (w, _) = said(none(), members, false, &dm, &[], true);
            if w.len() != n || (n == 2 && !w[1].contains("on sdc1 have a pool of no name in use")) {
                wrong.push(format!("{what}: {w:?}"));
            }
        }
        let tree = "zpool status -j --json-int -P rpool";
        let rpool = || {
            let r = runner(None, false).with(tree, r#"{"pools": {"rpool": {"vdevs": {"rpool": {"vdevs": {}}}}}}"#);
            let get = r.answers["zpool get -H -p -o property,value,source all rpool"].clone();
            r.with("zpool get -H -p -o property,value,source all rpool", &format!("{get}guid\t7\t-\n"))
        };
        for (what, r, members, dm, named, warned) in [
            ("a cache device", fails(), &[("sdb1", label("", 0, Some(4)))][..], raw(&[]), &[][..], 0),
            ("a spare", none(), &[("sdb1", label("", 0, Some(3)))][..], raw(&[]), &[][..], 0),
            ("in raw volumes", fails(), &tank(Some(0))[..], raw(&["sdb1", "sdc1"]), &[][..], 0),
            ("the LVs' warning named it", none(), &tank(Some(0))[..], raw(&[]), &["sdc1"][..], 0),
            ("no ZFS at all", fails(), &[][..], raw(&[]), &[][..], 0),
            ("imported", rpool(), &[("vda3", label("rpool", 7, Some(0)))][..], raw(&[]), &[][..], 0),
            ("a namesake", rpool(), &[("sdb1", label("rpool", 8, Some(1)))][..], raw(&[]), &[][..], 1),
        ] {
            let (w, plain) = said(r, members, false, &dm, named, true);
            if !w.is_empty() || plain.len() != warned {
                wrong.push(format!("{what}: {w:?}, {plain:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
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

    /// ZFS allows spaces in a name, at its start and end too: the pool and
    /// its datasets are recorded as they are named, and the pool's vdevs
    /// found in `zpool status`'s text (`OpenZFS` before 2.3).
    #[test]
    fn names_with_spaces_are_kept() {
        let names = ["My Pool ", "My Pool /My Data", "My Pool / odd "];
        let cols = "\tfilesystem\t1\t1000\t96\t/x\ton\tyes\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\n";
        let list = names.join(cols) + cols;
        let r = FakeRunner::default()
            .with("zpool list -H -o name", "My Pool \n")
            .with("zpool get -H -p -o property,value,source all My Pool ", "size\t1000\t-\n")
            .with(
                "zpool status -P My Pool ",
                "  pool: My Pool \n state: ONLINE\nconfig:\n\n\tNAME         STATE     READ WRITE CKSUM\n\tMy Pool      ONLINE       0     0     0\n\t  /dev/vda3  ONLINE       0     0     0\n\nerrors: No known data errors\n",
            )
            .with(COLS, &list)
            .with_zfs_props("");
        let v = tools(r, None);
        let got: Vec<String> = mountpoints(&v).into_iter().map(|(n, _, _)| n).collect();
        assert_eq!(got, names);
        let p = v.at(&["imported_pools", "0"]).unwrap();
        assert_eq!(
            (p.get_str("name"), p.get_u64("size")),
            (Some("My Pool "), Some(1000))
        );
        let vdev = ["vdevs", "vdevs", "My Pool ", "vdevs", "/dev/vda3", "path"];
        assert_eq!(p.at(&vdev).and_then(Value::as_str), Some("/dev/vda3"));
    }

    /// Settings zpool or zfs doesn't tell are the section's error, which
    /// load refuses, not a pool or dataset with none (audit 2026-12-22).
    #[test]
    fn settings_without_an_answer_are_an_error() {
        assert_eq!(tools(runner(None, false), None).get("error"), None);
        for (cmd, says) in [
            (
                "zpool get -H -p -o property,value,source all rpool",
                "`zpool get` failed",
            ),
            (
                "zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all",
                "`zfs get` failed",
            ),
        ] {
            let mut r = runner(None, false);
            r.answers.remove(cmd).unwrap();
            let v = tools(r, None);
            let e = v.get_str("error").unwrap_or_default();
            assert!(e.contains(says), "{e}");
            assert_eq!(mountpoints(&v).len(), 5);
        }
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
        assert!(mounted(&zfs_tools_json(&s, true, &[])).iter().all(|(_, y)| y == "yes"));
    }

    /// Audit zfs-2: a clone of an encrypted dataset that isn't under it is
    /// said at dump (load refuses it); one under its encryption root isn't.
    #[test]
    fn an_encrypted_clone_outside_its_encryption_root_is_said() {
        let row = |name: &str, root: &str, origin: &str| {
            format!("{name}\tfilesystem\t1\t1000\t96\t/{name}\ton\tyes\taes-256-gcm\t{root}\tpassphrase\tprompt\tavailable\t{origin}\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\n")
        };
        let list = row("rpool/secure", "rpool/secure", "-")
            + &row("rpool/secure/sub", "rpool/secure", "-")
            + &row("rpool/inner", "rpool/secure", "-").replace("rpool/inner", "rpool/secure/clone")
            + &row("rpool/work", "rpool/secure", "rpool/secure@s");
        let t = crate::testutil::Tree::new("zfs-clone-key");
        let s = Sys::new(t.root(), Box::new(runner(None, false).with(COLS, &list)), true);
        zfs_tools_json(&s, true, &[]);
        let w: Vec<String> = s.warnings().into_iter().filter(|w| w.contains("key of")).collect();
        assert!(w.len() == 1 && w[0].contains("rpool/work"), "{w:?}");
        // As a refusal, which a stick's backup says and is tagged with.
        let marks = s.restore_refused().unwrap_or_default();
        assert!(marks.iter().any(|m| m.get_str("text") == Some(w[0].as_str())), "{marks:?}");
    }

    /// A dataset as the tests' zfs has it: its name, its mountpoint and
    /// keylocation, and its own properties (property, value, source).
    type Ds<'a> = (&'a str, [&'a str; 2], Vec<(&'a str, &'a str, &'a str)>);
    /// `Ds` as the dump has it.
    type Recorded = (String, [String; 2], Vec<(String, String, String)>);

    /// `Ds`'s value in `zfs list`'s column COL.
    fn column<'a>(ds: &Ds<'a>, col: &str) -> &'a str {
        match col {
            "name" | "encryptionroot" => ds.0,
            "type" => "filesystem",
            "mountpoint" => ds.1[0],
            "canmount" => "on",
            "mounted" => "yes",
            "encryption" => "aes-256-gcm",
            "keyformat" => "passphrase",
            "keylocation" => ds.1[1],
            "keystatus" => "available",
            "copies" => "1",
            _ => "-",
        }
    }

    /// The runner whose zfs has POOL, and answers each command the dump
    /// gives it as zfs does: a value as it is, whatever is in it.
    fn zfs_has(pool: &[Ds<'_>]) -> FakeRunner {
        let row = |ds: &Ds<'_>, cols: &[&str]| {
            cols.iter().map(|c| column(ds, c)).collect::<Vec<_>>().join("\t") + "\n"
        };
        let mut r = FakeRunner::default()
            .with("zpool list -H -o name", "rpool\n")
            .with(COLS, &pool.iter().map(|d| row(d, &COLUMNS)).collect::<String>());
        let plain: Vec<&str> = COLUMNS.iter().copied().filter(|c| !zfs_text::free_text(c)).collect();
        let (mut own, mut names) = (String::new(), String::new());
        for ds in pool {
            let n = ds.0;
            names += &format!("{n}\ttype\t-\n{n}\tcreation\t-\n");
            r = r.with(&format!("zfs list -H -p -o {} {n}", plain.join(",")), &row(ds, &plain));
            for c in ["mountpoint", "keylocation"] {
                r = r.with(&format!("zfs get -H -p -o value {c} {n}"), &format!("{}\n", column(ds, c)));
            }
            for (p, v, src) in &ds.2 {
                own += &format!("{n}\t{p}\t{v}\t{src}\n");
                names += &format!("{n}\t{p}\t{src}\n");
                r = r.with(&one(p, n), &format!("{v}\t{src}\n"));
            }
        }
        r.with(ZFS_OWN, &own).with(ZFS_NAMES, &names)
    }

    /// The command that asks for DS's own PROP alone.
    fn one(prop: &str, ds: &str) -> String {
        format!("zfs get -H -p -s local,received -o value,source -- {prop} {ds}")
    }

    /// Every dataset the dump V records.
    fn recorded(v: &Value) -> Vec<Recorded> {
        let text = |v: &Value, k: &str| v.get_str(k).unwrap().to_string();
        let own = |d: &Value| {
            let props = d.get("properties").and_then(Value::as_object).unwrap();
            props.iter().map(|(p, o)| (p.clone(), text(o, "value"), text(o, "source"))).collect()
        };
        v.arr_at(&["datasets"])
            .iter()
            .map(|d| (text(d, "name"), [text(d, "mountpoint"), text(d, "keylocation")], own(d)))
            .collect()
    }

    /// POOL as the dump should have it.
    fn whole(pool: &[Ds<'_>]) -> Vec<Recorded> {
        let own = |d: &Ds<'_>| {
            d.2.iter().map(|(p, v, s)| (p.to_string(), v.to_string(), s.to_string())).collect()
        };
        pool.iter().map(|d| (d.0.to_string(), d.1.map(str::to_string), own(d))).collect()
    }

    /// What the dump makes of POOL with the runner R: its section, its
    /// warnings about datasets, and the zfs commands it gave.
    fn dumped(r: FakeRunner) -> (Value, Vec<String>, Vec<String>) {
        dumped_but(r, "")
    }

    /// The same where the command FAILS does.
    fn dumped_but(r: FakeRunner, fails: &'static str) -> (Value, Vec<String>, Vec<String>) {
        struct But(FakeRunner, &'static str);
        impl Runner for But {
            fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
                let out = self.0.run(prog, args);
                out.filter(|_| format!("{prog} {}", args.join(" ")) != self.1)
            }
        }
        // (A pool whose settings zpool doesn't tell is an error too.)
        let get = "zpool get -H -p -o property,value,source all rpool";
        let r = r.with(get, "ashift\t12\tlocal\n");
        let calls = r.calls.clone();
        let r = But(r, fails);
        let t = crate::testutil::Tree::new("zfs-datasets");
        let s = Sys::new(t.root(), Box::new(r), true);
        let v = zfs_tools_json(&s, true, &[]);
        let w = s.warnings().into_iter().filter(|w| !w.starts_with("zpool status")).collect();
        let zfs = calls.borrow().iter().filter(|c| c.starts_with("zfs ")).cloned().collect();
        (v, w, zfs)
    }

    /// The pool of the tests below: eve may set user properties on her own
    /// dataset, and nothing else.
    fn eves(eve: &str) -> Vec<Ds<'_>> {
        vec![
            ("rpool", ["/", "prompt"], vec![("canmount", "off", "local")]),
            ("rpool/ROOT/debian", ["/", "none"], vec![("mountpoint", "/", "local"), ("canmount", "noauto", "local")]),
            ("rpool/eve", ["/home/eve", "none"], vec![("com.example:x", eve, "local"), ("mountpoint", "/home/eve", "local")]),
            ("rpool/secret", ["/secret", "file:///root/key"], vec![("mountpoint", "/secret", "received"), ("sharenfs", "off", "local")]),
        ]
    }

    /// Audit r2names-2: `zfs get -H` prints a value as it is, so a user
    /// property holding a newline or a tab spans lines or fields, and can
    /// read as another dataset's record.  The dump records each value whole
    /// and its source, and no record a value made up; only what the text
    /// leaves open is asked for alone.
    #[test]
    fn audit_r2names2_property_values_with_newline_or_tab_are_recorded_whole() {
        let x = one("com.example:x", "rpool/eve");
        // (eve's value, what is asked for alone)
        let cases: [(&str, Vec<String>); 9] = [
            ("line 1\nline 2", vec![x.clone()]),
            ("a\tb", vec![]),
            ("\t\t", vec![]),
            ("p\tlocal\nq", vec![x.clone()]),
            ("v\n", vec![x.clone()]),
            ("\n", vec![x.clone()]),
            // A share of a dataset that has none.
            ("a\tlocal\nrpool\tsharenfs\ton", vec![x.clone()]),
            // The next record of her own dataset, as another.
            (
                "a\tlocal\nrpool/eve\tmountpoint\t/etc",
                vec![x.clone(), one("mountpoint", "rpool/eve")],
            ),
            // Another's: the record itself and the one that ends at it.
            (
                "a\tlocal\nrpool/secret\tsharenfs\ton",
                vec![x, one("mountpoint", "rpool/secret"), one("sharenfs", "rpool/secret")],
            ),
        ];
        for (value, alone) in cases {
            let pool = eves(value);
            let (v, w, zfs) = dumped(zfs_has(&pool));
            assert_eq!(recorded(&v), whole(&pool), "{value:?}");
            assert_eq!(v.get("error"), None, "{value:?}");
            assert_eq!(zfs[..3], [COLS, ZFS_NAMES, ZFS_OWN], "{value:?}");
            assert_eq!(zfs[3..], alone, "{value:?}");
            assert!(w.is_empty(), "{w:?}");
        }
    }

    /// The same of `zfs list`'s rows: `mountpoint` and `keylocation` are
    /// free text, and a row in one, of another dataset, isn't recorded in
    /// place of its own (review F2, 2026-12-23: `zfs create` without the
    /// encryption); no user property is asked for there.
    #[test]
    fn rows_that_a_mountpoint_makes_up_are_not_recorded() {
        let made_up = COLUMNS[1..].iter().fold("rpool/secret".to_string(), |r, c| {
            r + "\t" + match *c {
                "type" => "filesystem",
                "encryption" => "off",
                "mountpoint" => "/elsewhere",
                _ => "-",
            }
        });
        // (eve's mountpoint or keylocation, how many rows are asked for
        // alone: hers, and secret's where hers has one of its name)
        for (value, alone) in [
            ("/a\nb", 1),
            ("/a\tb", 1),
            ("/a\n", 1),
            (&format!("/a\n{made_up}"), 2),
            (&format!("/a\n{made_up}\n"), 2),
        ] {
            for free in [0, 1] {
                let mut pool = eves("y");
                pool[2].1[free] = value;
                let (v, w, zfs) = dumped(zfs_has(&pool));
                assert_eq!(recorded(&v), whole(&pool), "{value:?}");
                for (d, ds) in v.arr_at(&["datasets"]).iter().zip(&pool) {
                    for c in ["type", "encryption", "encryptionroot", "keyformat", "keystatus"] {
                        assert_eq!(d.get_str(c), Some(column(ds, c)), "{value:?}: {} {c}", ds.0);
                    }
                    assert_eq!(d.get_u64("copies"), Some(1), "{value:?}: {}", ds.0);
                    assert!(d.get("origin").unwrap().is_null(), "{value:?}: {}", ds.0);
                }
                assert!(w.is_empty(), "{w:?}");
                assert_eq!(zfs.len(), 3 + 3 * alone, "{value:?}: {zfs:?}");
                let lists = zfs.iter().filter(|c| c.starts_with("zfs list"));
                assert!(lists.clone().count() == 1 + alone && lists.clone().all(|c| !c.contains(':')));
            }
        }
    }

    /// Values made of pieces that read as fields, records and the ends of
    /// records, in every free-text place at once: always the pool as it is.
    #[test]
    fn values_made_of_other_records_pieces_are_recorded_whole() {
        let piece = [
            "\n", "\t", "\n", "\tlocal", "\treceived\n", "x", "rpool/secret\t", "rpool/eve\t", "rpool\t",
            "mountpoint\t", "sharenfs\ton", "com.example:x\t", "type\t-", "filesystem\t", "local\n", "/",
        ];
        let mut n = 20_261_223_u64;
        let mut value = || {
            let mut v = String::new();
            loop {
                // (Knuth's MMIX generator; its high bits.)
                n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let i = usize::try_from(n >> 40).unwrap();
                if i % 7 == 0 {
                    return v;
                }
                v += piece[i / 7 % piece.len()];
            }
        };
        for _ in 0..400 {
            let v: [String; 6] = std::array::from_fn(|_| value());
            let mut pool = eves(&v[0]);
            pool[0].1[0] = &v[1];
            pool[2].1 = [&v[2], &v[3]];
            pool[3].1[1] = &v[4];
            pool[3].2.push(("org.example:last", &v[5], "local"));
            let (got, w, _) = dumped(zfs_has(&pool));
            assert_eq!(recorded(&got), whole(&pool));
            assert!(w.is_empty(), "{w:?}");
        }
    }

    /// Review F1, 2026-12-23: `FreeBSD` 15.1's `zfs get -j` in the C locale,
    /// which the dump runs zfs in, gives a character that isn't ASCII a
    /// byte at a time ("/donn\u00c3\u00a9es").  The dump takes no value
    /// from it: here beside a value of two lines, for which it once did.
    #[test]
    fn a_value_that_is_not_ascii_is_recorded_as_it_is() {
        let json = r#"{"output_version":{"command":"zfs get","vers_major":0,"vers_minor":1},"datasets":{"rpool/rv/a":{"name":"rpool/rv/a","type":"FILESYSTEM","pool":"rpool","createtxg":"574","properties":{"com.example:owner":{"value":"Jos\u00c3\u00a9","source":{"type":"LOCAL","data":"-"}},"com.example:notes":{"value":"line 1\nline 2","source":{"type":"LOCAL","data":"-"}}}},"rpool/rv/don":{"name":"rpool/rv/don","type":"FILESYSTEM","pool":"rpool","createtxg":"578","properties":{"mountpoint":{"value":"/donn\u00c3\u00a9es","source":{"type":"LOCAL","data":"-"}}}}}}"#;
        let pool = vec![
            ("rpool", ["/rpool", "none"], vec![]),
            ("rpool/rv/a", ["/rpool/rv/a", "none"], vec![("com.example:owner", "José", "local"), ("com.example:notes", "línea 1\nlínea 2", "local")]),
            ("rpool/rv/don", ["/données", "none"], vec![("mountpoint", "/données", "local")]),
        ];
        let r = zfs_has(&pool)
            .with("zfs get -j -p -t filesystem,volume -s local,received all", json);
        let (v, w, zfs) = dumped(r);
        assert_eq!(recorded(&v), whole(&pool));
        assert!(w.is_empty(), "{w:?}");
        assert!(zfs.iter().all(|c| !c.contains(" -j")), "{zfs:?}");
    }

    /// The usual dump: one `zfs list` and two `zfs get`s, none for a value
    /// or a dataset alone, however many there are; and with one odd value
    /// among them, that one's alone (review F5, 2026-12-23).
    #[test]
    fn a_large_pool_takes_three_commands_and_one_for_each_odd_value() {
        let list = |n: usize| -> String {
            let row = |ds: &str| COLUMNS[1..].iter().fold(ds.to_string(), |r, _| r + "\t-") + "\n";
            row("rpool") + &(0..n).map(|i| row(&format!("rpool/d{i}"))).collect::<String>()
        };
        let own = |n: usize| -> String {
            (0..n).map(|i| format!("rpool/d{i}\tcanmount\tnoauto\tlocal\nrpool/d{i}\tcom.example:n\t{i}\tlocal\n")).collect()
        };
        let r = FakeRunner::default()
            .with("zpool list -H -o name", "rpool\n")
            .with(COLS, &list(2000))
            .with_zfs_props(&own(2000));
        let (v, w, zfs) = dumped(r);
        assert_eq!(v.arr_at(&["datasets"]).len(), 2001);
        assert_eq!(v.str_at(&["datasets", "1700", "properties", "com.example:n", "value"]), Some("1699"));
        assert_eq!(zfs, [COLS, ZFS_NAMES, ZFS_OWN]);
        assert!(w.is_empty(), "{w:?}");

        let mut r = FakeRunner::default()
            .with("zpool list -H -o name", "rpool\n")
            .with(COLS, &list(2000))
            .with_zfs_props(&own(2000));
        let names = r.run("zfs", &ZFS_NAMES.split(' ').skip(1).collect::<Vec<_>>()).unwrap();
        r.calls.borrow_mut().clear();
        r = r
            .with(ZFS_NAMES, &names)
            .with(ZFS_OWN, &own(2000).replace("\t1234\t", "\t12\n34\t"))
            .with(&one("com.example:n", "rpool/d1234"), "12\n34\tlocal\n");
        let (v, w, zfs) = dumped(r);
        assert_eq!(v.str_at(&["datasets", "1235", "properties", "com.example:n", "value"]), Some("12\n34"));
        assert_eq!(zfs, [COLS, ZFS_NAMES, ZFS_OWN, &one("com.example:n", "rpool/d1234")]);
        assert!(w.is_empty(), "{w:?}");
    }

    /// `com.sun:auto-snapshot` as `zfs list` had it in a column of its own:
    /// the dataset's, else its nearest parent's that has one, else none.
    #[test]
    fn the_auto_snapshot_column_is_worked_out_from_the_own_properties() {
        let auto = |v: &'static str, s: &'static str| vec![(AUTO_SNAPSHOT, v, s)];
        let pool = vec![
            ("rpool", ["/", "none"], vec![("com.sun:auto-snapshot:daily", "x", "local")]),
            ("rpool/a", ["/a", "none"], auto("false", "local")),
            ("rpool/a/b", ["/a/b", "none"], vec![]),
            ("rpool/a/b/c", ["/a/b/c", "none"], auto("true\nfalse", "received")),
            ("rpool/a/b/c/d", ["/a/b/c/d", "none"], vec![("atime", "off", "local")]),
            ("rpool/ab", ["/ab", "none"], auto("-", "local")),
            ("rpool/n", ["/n", "none"], auto("7", "local")),
        ];
        let (v, _, _) = dumped(zfs_has(&pool));
        let got: Vec<String> = v.arr_at(&["datasets"]).iter().map(|d| d.get(AUTO_SNAPSHOT).unwrap().compact()).collect();
        assert_eq!(got, ["null", "\"false\"", "\"false\"", r#""true\nfalse""#, r#""true\nfalse""#, "null", "7"]);
    }

    /// A zfs that has some of the columns only (illumos) refuses the list:
    /// then the dump asks for those its datasets have, and records them.
    #[test]
    fn a_zfs_without_some_columns_lists_those_it_has() {
        const KNOWN: &str = "zfs get -H -t filesystem,volume -o property all";
        let lacks = ["acltype", "relatime", "keystatus"];
        let has: Vec<&str> = COLUMNS.iter().copied().filter(|c| !lacks.contains(c)).collect();
        let list = |cols: &[&str]| format!("zfs list -H -p -t filesystem,volume -o {}", cols.join(","));
        let pool = eves("y");
        let mut r = zfs_has(&pool);
        r.answers.remove(COLS);
        // (`encryption` and the like show only on a dataset that has one.)
        let known: String = has.iter().filter(|c| !c.starts_with("key") && !c.starts_with("enc")).map(|c| format!("{c}\nused\n")).collect();
        let rows: String = pool
            .iter()
            .map(|d| has.iter().map(|c| column(d, c)).collect::<Vec<_>>().join("\t") + "\n")
            .collect();
        let (v, w, zfs) = dumped(r.with(KNOWN, &known).with(&list(&has), &rows));
        assert_eq!(recorded(&v), whole(&pool));
        let keys = |d: &Value| d.as_object().unwrap().iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        let want: Vec<&str> = has.iter().copied().chain([AUTO_SNAPSHOT, "properties"]).collect();
        assert_eq!(keys(&v.arr_at(&["datasets"])[0]), want);
        assert_eq!(zfs, [COLS, COLS, KNOWN, &list(&has), ZFS_NAMES, ZFS_OWN]);
        assert!(w.is_empty() && v.get("error").is_none(), "{w:?}");
        // Nor can it say what they have: refused, as the list was.
        let mut r = zfs_has(&pool);
        r.answers.remove(COLS);
        let (v, w, _) = dumped(r);
        let e = v.get_str("error").unwrap();
        assert!(e.contains("`zfs list` failed") && w == [e], "{w:?}");
    }

    /// Review F3 and F4, 2026-12-23: datasets whose own properties zfs
    /// doesn't say would be made without them (no mountpoint=/, no
    /// canmount), so the dump is refused by load, in its "error", and it
    /// warns; after a second try.
    #[test]
    fn own_properties_that_cannot_be_read_refuse_the_dump() {
        for (cmd, lacks) in [
            (COLS, "none of their datasets"),
            (ZFS_NAMES, "none of their datasets"),
            (ZFS_OWN, "none of their datasets' own properties"),
        ] {
            let pool = eves("y");
            let (v, w, zfs) = dumped_but(zfs_has(&pool), cmd);
            let sub = cmd.split(' ').nth(1).unwrap();
            let e = format!("ZFS pools are imported, but `zfs {sub}` failed, so the dump records {lacks}; bko-holt load refuses this dump: make zfs work and dump again");
            assert_eq!(v.get_str("error"), Some(e.as_str()), "{cmd}");
            assert_eq!(w, [e], "{cmd}");
            assert_eq!(zfs.iter().filter(|c| *c == cmd).count(), 2, "{cmd}: {zfs:?}");
            // The datasets are there where only their properties aren't.
            let all = v.arr_at(&["datasets"]);
            assert_eq!(all.len(), if cmd == ZFS_OWN { pool.len() } else { 0 }, "{cmd}");
            assert!(all.iter().all(|d| d.get("properties").unwrap().as_object().unwrap().is_empty()));
            assert!(zfs.iter().all(|c| !c.contains(" -- ")), "{zfs:?}");
        }
    }

    /// One failure is tried again and forgotten; a command that ran out of
    /// its time isn't given it twice; a zfs that isn't there isn't run on.
    #[test]
    fn a_failed_walk_is_tried_once_more_a_late_one_is_not() {
        struct Fails {
            times: std::cell::Cell<u32>,
            sleeps: Duration,
            there: bool,
        }
        impl Runner for Fails {
            fn run(&self, _: &str, _: &[&str]) -> Option<String> {
                std::thread::sleep(self.sleeps);
                self.times.set(self.times.get() + 1);
                (self.times.get() > 2).then(|| "out".to_string())
            }
            fn installed(&self, _: &str) -> bool {
                self.there
            }
        }
        let t = crate::testutil::Tree::new("zfs-walk");
        // (failures before, sleep, limit, installed) and what comes of it.
        let hour = Duration::from_secs(3600);
        let ms = Duration::from_millis;
        for (times, sleeps, limit, there, want) in [
            (1, ms(0), hour, true, Ok("out")),
            (2, ms(0), hour, true, Ok("out")),
            (0, ms(0), hour, true, Err(("`zfs get` failed", false))),
            (1, ms(30), ms(20), true, Err(("`zfs get` hadn't ended after 0 minutes", true))),
            (1, ms(0), hour, false, Err(("zfs isn't installed", false))),
        ] {
            let r = Fails { times: std::cell::Cell::new(times), sleeps, there };
            let s = Sys::new(t.root(), Box::new(r), true);
            let got = zfs_walk(&s, &["get", "all"], limit);
            let got = got.as_ref().map(String::as_str).map_err(|e| (e.why.as_str(), e.late));
            assert_eq!(got, want, "{times} {sleeps:?} {limit:?} {there}");
        }
    }

    /// Datasets and properties that came or went between the commands: one
    /// the names have is asked for alone, and said where zfs has it no
    /// more; one they don't have isn't recorded.
    #[test]
    fn datasets_and_properties_that_come_or_go_meanwhile() {
        let pool = eves("y");
        let without = |r: &FakeRunner, cmd: &str, line: &str| {
            let all = r.answers[cmd].clone();
            all.split_inclusive('\n').filter(|l| !l.starts_with(line)).collect::<String>()
        };
        // Not there yet when the list and the values were read.
        let r = zfs_has(&pool);
        let list = without(&r, COLS, "rpool/secret\t");
        let own = without(&r, ZFS_OWN, "rpool/secret\tsharenfs\t");
        let (v, w, zfs) = dumped(r.with(COLS, &list).with(ZFS_OWN, &own));
        assert_eq!(recorded(&v), whole(&pool));
        assert!(w.is_empty() && zfs.contains(&one("sharenfs", "rpool/secret")), "{w:?} {zfs:?}");
        // Gone when the names were read.
        let r = zfs_has(&pool);
        let names = without(&r, ZFS_NAMES, "rpool/eve\t");
        let (v, w, _) = dumped(r.with(ZFS_NAMES, &names));
        let mut fewer = pool.clone();
        fewer.remove(2);
        assert_eq!(recorded(&v), whole(&fewer));
        assert!(w.is_empty(), "{w:?}");
        // Gone when they were asked for alone.
        let mut r = zfs_has(&pool);
        let list = without(&r, COLS, "rpool/eve\t");
        let own = without(&r, ZFS_OWN, "rpool/secret\tsharenfs\t");
        r.answers.retain(|k, _| !(k.starts_with("zfs list -H -p -o ") && k.ends_with(" rpool/eve")) && *k != one("sharenfs", "rpool/secret"));
        let (v, w, _) = dumped(r.with(COLS, &list).with(ZFS_OWN, &own));
        fewer[2].2.pop();
        assert_eq!(recorded(&v), whole(&fewer));
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].starts_with("`zfs get sharenfs rpool/secret` failed") && w[1].starts_with("`zfs list rpool/eve` failed: rpool/eve isn't recorded"), "{w:?}");
    }
}
