//! storage.zfs: pools from their vdev labels and zpool.cache, and what
//! the zfs tools say of the imported ones (the BSDs and illumos build theirs
//! with `zfs_section` too).

use super::Ctx;
use crate::blockdev::BlockDev;
use crate::bytes::{ByteSource, FileSource, OffsetSource};
use crate::json::{Obj, Value};
use crate::other::Family;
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
/// show: `idle_pool_warnings`); with one mounted, or with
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
            for l in pool_prop_records(&out) {
                let Some((prop, (value, source))) = l
                    .split_once('\t')
                    .and_then(|(p, r)| Some((p, r.rsplit_once('\t')?)))
                else {
                    continue;
                };
                let f = [prop, value, source];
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
        if let Some(w) = vdev_props_warning(sys, name) {
            sys.warn(w);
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

/// Gives each pool's own dataset in DATASETS what its snapshots hold, where that is
/// anything (`usedbysnapshots`).  Any other's follows from its `used`, but a pool's own
/// has ZFS's data in that too (load/zfslost.rs).
fn top_snapshots(sys: &Sys, datasets: &mut [Value]) {
    if datasets.is_empty() {
        return;
    }
    let out = sys.run("zfs", &["list", "-H", "-p", "-d", "0", "-t", "filesystem", "-o", "name,usedbysnapshots"]);
    for l in out.unwrap_or_default().lines() {
        let Some((name, Ok(n))) = l.split_once('\t').map(|(a, n)| (a, n.parse::<u64>())) else {
            continue;
        };
        if let Some(d) = datasets.iter_mut().find(|d| n > 0 && d.get_str("name") == Some(name)) {
            d.put("usedbysnapshots", n);
        }
    }
}

/// OUT, `zpool get -H -o property,value,source`'s, by property: a user
/// property's value (`zpool set org.x:y=...`) may have line breaks.
fn pool_prop_records(out: &str) -> Vec<String> {
    let whole = |r: &str| {
        let mut f = r.rsplit('\t');
        matches!(f.next(), Some("-" | "local" | "default" | "received")) && f.count() >= 2
    };
    let mut recs: Vec<String> = Vec::new();
    let mut open = false;
    for l in out.lines() {
        match recs.last_mut().filter(|_| open) {
            Some(r) => {
                r.push('\n');
                r.push_str(l);
            }
            None => recs.push(l.to_string()),
        }
        let r = recs.last().map_or("", String::as_str);
        open = r.split('\t').next().is_some_and(|p| p.contains(':')) && !whole(r);
    }
    recs
}

/// Of pool NAME's devices with settings of their own (`zpool set checksum_n=5
/// POOL DEVICE`, ZFS 2.2 and newer): that load doesn't make those again.
fn vdev_props_warning(sys: &Sys, name: &str) -> Option<String> {
    let args = ["get", "-H", "-o", "name,property,value,source", "all", name, "all-vdevs"];
    let out = sys.run("zpool", &args)?;
    let set: Vec<String> = out
        .lines()
        .filter_map(|l| {
            let (dev, rest) = l.split_once('\t')?;
            let (prop, _) = rest.split_once('\t')?;
            // (ZFS sets org.zfsonlinux:allocation_bias itself, on a log.)
            let own = l.ends_with("\tlocal") && !prop.starts_with("org.zfsonlinux:");
            own.then(|| format!("{prop} of {dev}"))
        })
        .collect();
    (!set.is_empty()).then(|| {
        format!("ZFS pool {name}: a restore doesn't set again what was set on its devices: {}; after a restore, set it by hand (`zpool set`)", set.join(", "))
    })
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

/// Whether dataset N is of another boot environment than the booted one, whose
/// dataset is ROOT: beside that, or below one that is.
pub(crate) fn other_be(n: &str, root: Option<&str>) -> bool {
    let of = |up: &str| n.strip_prefix(up);
    root.is_some_and(|r| {
        // (zroot/ROOT/default's, never a pool's own dataset's.)
        let beside = r.rsplit_once('/').filter(|(up, _)| up.contains('/'));
        beside.is_some_and(|(up, _)| of(up).is_some_and(|x| x.starts_with('/')))
            && !of(r).is_some_and(|x| x.is_empty() || x.starts_with('/'))
    })
}

/// Whether D, a file system that isn't mounted, is known to hold no file: ZFS
/// counts two objects at most in it (`objects`, report/zfs_rules.rs: its top
/// directory and one of its own), and it refers to no more than an empty one may.
/// (More than that is something, whatever the count says.)
pub(crate) fn holds_none(d: &Value) -> bool {
    let number = |k: &str| d.get(k).and_then(Value::as_u64);
    number("objects").is_some_and(|n| n <= 2) && number("referenced").is_some_and(|r| r <= 1 << 20)
}

/// What a backup of the mounted file systems lacks of DATASETS (`zfs list`'s,
/// as the dump has them), as a sentence each for the dump's warnings (load's
/// own, by its rule, are load/zfslost.rs's): the file systems that aren't mounted and hold something, and
/// apart from them the boot environments beside ROOT, the booted one's
/// dataset, which load makes too, but which can't be started then.  One holds
/// something unless ZFS counts none in it (`holds_none`) or,
/// where that isn't known (its key isn't loaded, an old pool), when it refers
/// to more than the pool's emptiest file system does: an empty one refers to
/// as much as any other empty one of its pool (96 KiB with an ashift of 12,
/// more on a raidz).
pub(crate) fn unmounted_data(datasets: &[Value], root: Option<&str>) -> Vec<String> {
    let pool = |n: &str| n.split('/').next().unwrap_or_default().to_string();
    let fs = |d: &&Value| d.get_str("type") == Some("filesystem");
    let refers = |d: &Value| d.get("referenced").and_then(Value::as_u64);
    let mut least: BTreeMap<String, u64> = BTreeMap::new();
    for d in datasets.iter().filter(fs) {
        if let (Some(n), Some(r)) = (d.get_str("name"), refers(d)) {
            least.entry(pool(n)).and_modify(|l| *l = r.min(*l)).or_insert(r);
        }
    }
    let (mut data, mut bes) = (Vec::new(), Vec::new());
    for d in datasets.iter().filter(fs).filter(|d| d.get_str("mounted") == Some("no")) {
        let (Some(n), Some(r)) = (d.get_str("name"), refers(d)) else {
            continue;
        };
        let holds = d.get("objects").and_then(Value::as_u64).map(|_| !holds_none(d));
        if holds.unwrap_or(r > least.get(&pool(n)).copied().unwrap_or(0).min(1 << 20)) {
            let to = if other_be(n, root) { &mut bes } else { &mut data };
            to.push(format!("{n} ({})", crate::report::human(r)));
        }
    }
    let list = |v: &[String]| {
        let more = v.len().saturating_sub(10);
        let more = if more == 0 { String::new() } else { format!(" and {more} more") };
        format!("{}{more}", v[..v.len().min(10)].join(", "))
    };
    let mut out = Vec::new();
    if !data.is_empty() {
        out.push(format!(
            "ZFS datasets that weren't mounted when the dump was made, so the backup has none of their files: {}; they are made empty (mount them, or load their keys and mount them, and dump and back up again to have them)",
            list(&data)
        ));
    }
    if !bes.is_empty() {
        out.push(format!(
            "ZFS boot environments that weren't the running one when the dump was made, so the backup has none of their files: {}; they are made empty, so none of them can be started (to have one, start it, and dump and back up that too)",
            list(&bes)
        ));
    }
    out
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
    // The state of each that isn't there (`vdev_gone` asks).
    let mut closed: BTreeMap<String, String> = BTreeMap::new();
    fn vdev(name: &str, state: Option<&String>, kids: Vec<(String, Value)>) -> Value {
        let ty = vtype(name);
        let mut o = Obj::new().set("name", name).set("vdev_type", ty);
        if ty == "disk" {
            o.put("path", name);
            if let Some(state) = state {
                o.put("state", state.as_str());
            }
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
        let state = body.split_whitespace().nth(1).unwrap_or_default();
        if matches!(state, "UNAVAIL" | "REMOVED" | "FAULTED" | "OFFLINE") {
            closed.insert(name.to_string(), state.to_string());
        }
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
                .push((name.to_string(), vdev(name, closed.get(name), vec![]))),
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
                .map(|(cn, gk)| (cn.clone(), vdev(cn, closed.get(cn), gk.clone())))
                .collect();
            t.put(n, vdev(n, closed.get(n), kids));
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

/// The section of a dump without the imported pools LEFT_OUT (`zfs_section`).
pub(super) fn zfs_json(sys: &Sys, ctx: &Ctx<'_>, left_out: &[String]) -> Value {
    let members: Vec<(String, &Content)> = ctx
        .devs
        .iter()
        .flat_map(|d| d.contents.iter().map(move |c| (d.b.name.clone(), c)))
        .collect();
    let zfs = zfs_section(
        sys,
        &members,
        &["/etc/zfs/zpool.cache"],
        ctx.mounts.iter().any(|m| m.fstype == "zfs"),
        left_out,
    );
    super::zfs_rules::warn_not_kept(sys, &zfs);
    zfs
}

/// The report's zfs section from the devices' signatures (name, content):
/// pools from their vdev labels, the first zpool.cache of `caches` there
/// is, and what zpool and zfs say of the imported pools (`ZFS_MOUNTED`: the
/// mount table has a file system of type zfs; see `zfs_tools_json`).  Without
/// the imported pools LEFT_OUT, by name: a warning of one would say load
/// refuses a dump that has nothing of it.  A pool of MEMBERS' labels is no
/// such one, whatever its name: they are of the dump's own devices.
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
    let mut tools = zfs_tools_json(sys, zfs_mounted, left_out);
    if let Some(sets) = tools.at_mut(&["datasets"]).and_then(Value::as_array_mut) {
        top_snapshots(sys, sets);
    }
    Obj::new()
        .set("pools_from_labels", label_pools)
        .set("zpool_cache", cache)
        .set("tools", tools)
        .build()
}

/// How much each dataset of ZFS (`zfs_section`'s) holds, put into its entry
/// of `tools.datasets` as `space`, for load's space check
/// (docs/design/backup-all-zfs-snapshots.md): ZFS's own properties, nothing
/// measured, within what `Sys::sizes_left` leaves; half of it where a btrfs is
/// to be measured too (WITH_BTRFS).
pub(crate) fn add_sizes(sys: &Sys, zfs: &mut Value, with_btrfs: bool) {
    let began = Instant::now();
    let all = sys.sizes_left.get();
    let limit = if with_btrfs { all / 2 } else { all };
    let listed = zfs
        .at(&["tools", "datasets"])
        .and_then(Value::as_array)
        .is_some_and(|d| !d.is_empty());
    if all.is_zero() || !listed {
        return;
    }
    let sizes = [
        "get",
        "-H",
        "-p",
        "-t",
        "filesystem,volume",
        "-o",
        "name,value",
        "logicalreferenced",
    ];
    let out = sys.run_within("zfs", &sizes, limit);
    // (A test's runner that wasn't told of it: nothing to say.)
    let late = began.elapsed() >= limit;
    let why = (out.is_none() && (late || sys.fails("zfs", &sizes))).then(|| {
        if late {
            format!("`zfs get` wasn't done after {} seconds", limit.as_secs())
        } else {
            "`zfs get` failed".to_string()
        }
    });
    let mut of: BTreeMap<String, u64> = BTreeMap::new();
    for l in out.unwrap_or_default().lines() {
        if let Some((name, Ok(n))) = l.split_once('\t').map(|(a, n)| (a, n.parse())) {
            of.insert(name.to_string(), n);
        }
    }
    if let Value::Obj(top) = zfs {
        if let Some((_, tools)) = top.iter_mut().find(|(k, _)| k == "tools") {
            let list = tools.get_mut("datasets").and_then(Value::as_array_mut);
            for d in list.into_iter().flatten() {
                let n = d.get_str("name").and_then(|n| of.remove(n));
                if let (Some(n), Value::Obj(d)) = (n, d) {
                    let o = Obj::new().set("logical_referenced_bytes", n);
                    d.push(("space".into(), o.build()));
                }
            }
            if let (Some(why), Value::Obj(t)) = (&why, tools) {
                t.push(("space_why".into(), Value::from(why.as_str())));
            }
        }
    }
    if let Some(why) = why {
        sys.warn(format!("ZFS: how much the datasets hold isn't all recorded ({why}): bko-holt load then can't always say before it writes whether they fit another disk"));
    }
    sys.sizes_left.set(all.saturating_sub(began.elapsed()));
}

/// Dump V's entry of device N (a GELI provider's is its partition's).
fn entry<'v>(v: &'v Value, n: &str) -> Option<&'v Value> {
    let n = n.strip_suffix(".eli").unwrap_or(n);
    [
        "disks",
        "softraid_volumes",
        "md_arrays",
        "dm_devices",
        "loop_devices",
        "other_devices",
    ]
    .iter()
    .flat_map(|k| v.arr_at(&["storage", k]))
    .flat_map(|d| {
        std::iter::once(d)
            .chain(d.arr_at(&["partitions"]))
            .chain(d.arr_at(&["label_partitions"]))
    })
    .find(|d| d.get_str("name") == Some(n))
}

/// What dump V found on device N.
fn content<'v>(v: &'v Value, n: &str) -> Option<&'v Value> {
    let d = entry(v, n)?;
    if n.strip_suffix(".eli").is_some() {
        d.at(&["geli", "content"])
    } else {
        d.get("content")
    }
}

/// The first signature that dump V has of device N other than ZFS's.
fn other_signature<'v>(v: &'v Value, n: &str) -> Option<&'v str> {
    let c = content(v, n)?;
    let others = c.arr_at(&["other_signatures"]).iter();
    c.get_str("type")
        .into_iter()
        .chain(others.filter_map(Value::as_str))
        .find(|t| *t != "zfs_member")
}

/// What device N, which has the signature TY other than ZFS's, is in use for,
/// where dump V shows it.
fn in_use(v: &Value, n: &str, ty: Option<&str>) -> Option<String> {
    let d = entry(v, n)?;
    let list = |k: &str| {
        let l: Vec<&str> = d.arr_at(&[k]).iter().filter_map(Value::as_str).collect();
        l.join(", ")
    };
    let (at, by) = (list("mounted_at"), list("holders"));
    if !at.is_empty() {
        Some(format!("{} mounted at {at}", ty.unwrap_or("a filesystem")))
    } else if !by.is_empty() {
        let ty = ty.map_or_else(String::new, |t| format!("{t}, "));
        Some(format!("{ty}with {by} on it"))
    } else if !d.arr_at(&["partitions"]).is_empty() {
        Some("it has partitions".to_string())
    } else {
        let n = n.strip_suffix(".eli").unwrap_or(n);
        let swaps = v.arr_at(&["storage", "swaps"]);
        let swap = swaps.iter().any(|s| s.get_str("device") == Some(n));
        swap.then(|| "active swap".to_string())
    }
}

/// What a device with a pool's labels, which has something else on it now, is
/// said to be (`pool_device_taken`).
pub(crate) enum Now {
    /// What the dump shows it in use for.
    InUse(String),
    /// It isn't in use, and has this signature too.
    Has(String),
    /// The dump has no such device.
    Gone,
}

/// The first of ON, the devices that dump V found a pool's labels on, that has
/// something else on it: it is in use, or has another signature; or that the
/// dump doesn't describe.  Not one of SKIP.  mkswap, `mkfs.xfs -K` and
/// `mkfs.ntfs -Q` leave an older pool's labels, and the dump then takes the
/// device for the pool's (`load::commands::label_taken`).
pub(crate) fn pool_device_taken(v: &Value, on: &[String], skip: &[String]) -> Option<(String, Now)> {
    // (An md member, a multipath disk's path: what is on it is the pool's.)
    let below = |n: &String| {
        let (mut at, mut i) = (vec![n.clone()], 0);
        while i < at.len() {
            let d = entry(v, &at[i]);
            // (The partitions of an array are on its members; a disk's own
            // are no part of a pool on the whole of it.)
            let parts = d.filter(|_| i > 0).map_or(&[][..], |d| d.arr_at(&["partitions"]));
            let up = d.map_or(&[][..], |d| d.arr_at(&["holders"])).iter();
            let up = up.filter_map(Value::as_str);
            let up: Vec<String> = up
                .chain(parts.iter().filter_map(|p| p.get_str("name")))
                .map(str::to_string)
                .filter(|u| !at.contains(u))
                .collect();
            at.extend(up);
            i += 1;
        }
        at[1..].iter().any(|u| on.contains(u))
    };
    on.iter().filter(|n| !skip.contains(n) && !below(n)).find_map(|n| {
        let other = other_signature(v, n);
        let now = match (entry(v, n), in_use(v, n, other)) {
            (None, _) => Now::Gone,
            (_, Some(used)) => Now::InUse(used),
            _ => Now::Has(other?.to_string()),
        };
        Some((n.clone(), now))
    })
}

/// Whether TEXT is `idle_pool_warnings`' of the pool of label record L, which
/// isn't imported: by its devices where the dump can't tell that
/// (`Here::unknown_pool`), else by its name and GUID (`Here::idle_pool`,
/// `Here::reused`).  bko-backup asks, for a pool its setup left out.
pub fn warns_of_unimported_pool(text: &str, l: &Value) -> bool {
    if text.starts_with(&format!("ZFS: {}", labels_on(l))) {
        return true;
    }
    let Some(g) = crate::load::commands::guid_text(l.get("pool_guid")) else {
        return false;
    };
    let name = l.get_str("name").filter(|n| !n.is_empty());
    let who = name.map_or_else(|| "without a name".to_string(), shown);
    text.starts_with("ZFS: ")
        && [
            format!("ZFS pool {who} (GUID {g}) on "),
            format!("ZFS pool {who} (GUID {g}), "),
            format!("ZFS pool, {who} (GUID {g}), "),
        ]
        .iter()
        .any(|w| text.contains(w))
}

/// The pool of label record L and the devices with its labels, within a
/// sentence, with a space after it.
fn labels_on(l: &Value) -> String {
    let on = members(l);
    let pool = match l.get_str("name").filter(|n| !n.is_empty()) {
        Some(n) => format!("the pool {}", shown(n)),
        None => "a pool of no name".to_string(),
    };
    format!(
        "the labels on {} have {pool} ",
        if on.is_empty() { "a disk".to_string() } else { on.join(", ") }
    )
}

/// Warns of each imported pool of POOLS, the dump V's, with a device that is
/// gone or empty: what load makes it without, or that load refuses it.
fn dead_vdev_warnings(sys: &Sys, v: &Value, pools: &[Value]) {
    if pools.is_empty() {
        return;
    }
    let Ok(l) = crate::load::layout::Layout::from_json(v.clone()) else {
        return;
    };
    for p in pools {
        for w in crate::load::commands::made_without(&l, p) {
            sys.warn(w);
        }
        let mut refused = crate::load::commands::vdev_refusals(&l, p);
        // (`zpool status -j` has no path of one that isn't there any more.)
        refused.retain(|r| r.contains(crate::load::commands::GONE) || crate::load::commands::vanished(p, r));
        if !refused.is_empty() {
            let n = p.get_str("name").unwrap_or("?");
            sys.warn_refused(format!("ZFS: bko-holt load refuses this layout, before it erases anything, for its pool {n}: {}.  Replace the device (`zpool replace {n}`), then dump and back up again", refused.join("; ")), None);
        }
    }
}

/// A warning for each pool of dump V's labels that isn't imported, for which
/// load refuses the dump (`commands::unimported_pools`, the test it uses
/// itself), and the mark for that: no backup has what is in it, and else only
/// a restore would say so.  Whether zpool answers or not, and one exported or
/// destroyed too, as load doesn't look at the label's state.  FAM is the
/// system, None for Linux.  One with an imported pool's name has a warning of
/// its own (`Here::stale_pool`), which is a refusal only where a part of it is
/// on a raw volume.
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
/// - Nor where nobody knows whether it is imported (`Here::unknown`): first
///   zpool has to work.
/// - Leave its disks out only where load takes the dump without them
///   (`without`).  Else there is no way but to clear its labels, once nobody
///   needs the pool: that destroys it.
pub(crate) fn idle_pool_warnings(sys: &Sys, fam: Option<Family>, v: &Value) {
    use crate::load::commands::{imported_guid, label_pool, LabelPool};
    let zfs = v.at(&["storage", "zfs"]).unwrap_or(&Value::Null);
    let pools = zfs.arr_at(&["tools", "imported_pools"]);
    for w in pools.iter().filter_map(|p| crate::load::zfs_be::wont_fit(p, v)) {
        sys.warn(w);
    }
    // (FreeBSD's says more: `freebsd::warn_split_pools`.)
    if fam != Some(Family::FreeBsd) {
        dead_vdev_warnings(sys, v, pools);
    }
    // Of those with a name or a GUID of their own, not what is in raw volumes
    // alone.
    let idle = crate::load::commands::unimported_pools(zfs, v.arr_at(&["storage", "dm_devices"]));
    let mut here: Option<Here<'_>> = None;
    let labels = zfs.arr_at(&["pools_from_labels"]);
    let layout = (labels.len() > idle.len()).then(|| v.clone());
    let layout = layout.and_then(|v| crate::load::layout::Layout::from_json(v).ok());
    for p in labels {
        let stale = match label_pool(p, pools) {
            LabelPool::Namesake(q) => imported_guid(q),
            _ => None,
        };
        let is_idle = idle.iter().any(|q| std::ptr::eq(*q, p));
        let taken = layout.as_ref().filter(|_| !is_idle);
        let taken = taken.and_then(|l| crate::load::commands::label_taken(l, p));
        // (Of another pool than the imported ones, `Here` says more.)
        if let Some(t) = taken.as_ref().filter(|_| stale.is_none()) {
            let text = format!("ZFS: {}, and {REFUSES}; {}", t.why, t.todo);
            sys.warn_refused(text, None);
            continue;
        }
        let on = members(p);
        if stale.is_none() && !is_idle {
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
        let raw = |n: &&str| here.raw(n).is_some();
        match &stale {
            Some(live) if on.is_empty() || !on.iter().all(raw) => {
                let text = here.stale_pool(p, live, taken.is_some());
                if taken.is_some() || on.iter().any(raw) {
                    sys.warn_refused(text, None);
                } else {
                    sys.warn(text);
                }
            }
            Some(_) => {}
            None if here.unknown() => sys.warn_refused(here.unknown_pool(p), None),
            None => {
                let out = here.leaves_out(p).map(|_| "--leave-out-disk");
                sys.warn_refused(here.idle_pool(p), out);
            }
        }
    }
}

/// Whether pool P of dump V's labels is imported, or has the name of one
/// that is.
fn imported(v: &Value, p: &Value) -> bool {
    use crate::load::commands::{label_pool, LabelPool};
    let pools = v.arr_at(&["storage", "zfs", "tools", "imported_pools"]);
    matches!(
        label_pool(p, pools),
        LabelPool::Imported | LabelPool::Namesake(_)
    )
}

/// The devices of pool P of a dump's labels.
fn members(p: &Value) -> Vec<&str> {
    let on = p.arr_at(&["member_devices"]);
    on.iter().filter_map(Value::as_str).collect()
}

/// A name off a disk as a message has it: as it is where it is a plain word,
/// else in quotes, with its control characters spelled out.
pub(super) fn shown(name: &str) -> String {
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

const REFUSES: &str = "bko-holt load refuses this dump as it stands";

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
    /// Whether the dump can't tell which pools are imported: zpool gave no
    /// answer, with ZFS mounted, or on Linux with its module loaded.  (Else
    /// none is.)
    fn unknown(&self) -> bool {
        let of = |k: &str| {
            let v = self.v.at(&["storage", "zfs", "tools", k]);
            v.is_some_and(|v| !v.is_null())
        };
        let loaded = || self.fam.is_none() && self.sys.exists("/sys/module/zfs");
        !of("imported_pools") && (of("error") || loaded())
    }

    /// The warning of pool P of the labels where nobody knows whether it is
    /// imported (`unknown`): not what to do with it, as that depends.
    fn unknown_pool(&self, p: &Value) -> String {
        let on = members(p);
        // (POOL_STATE_EXPORTED, POOL_STATE_DESTROYED.)
        let state = match p.get_u64("state") {
            Some(1) => "exported",
            Some(2) => "destroyed",
            _ => "in use",
        };
        let mut disks: Vec<String> = Vec::new();
        for d in on.iter().flat_map(|n| self.disks(n)) {
            if !disks.contains(&d) {
                disks.push(d);
            }
        }
        let without = self.without(&disks);
        format!(
            "ZFS: {}{state}, but {}, so the dump can't tell whether it is imported and records none of its settings or datasets; bko-holt load refuses this dump: make zpool work, then dump again, which says what to do about the pool{}",
            labels_on(p),
            no_answer(self.sys, "zpool", "list"),
            without.map_or_else(|_| String::new(), |how| format!("; or {how}"))
        )
    }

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
        let refuses = self.refuses(p);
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
    /// (`idle_pool_warnings`).  TAKEN: load refuses it (`label_taken`).
    fn stale_pool(&self, p: &Value, live: &str, taken: bool) -> String {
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
        // (`Builder::raw_stack_problems`, which goes by the name.)
        let raw: Vec<String> = all.iter().filter_map(|n| Some(self.raw(n)?.0)).collect();
        let refuses = (!raw.is_empty()).then(|| {
            format!(
                "its labels are on {} too, taken as raw, which load would take for a part of the imported one: {REFUSES}",
                raw.join(", ")
            )
        });
        let refuses = refuses.or_else(|| taken.then(|| REFUSES.to_string()));
        if !used.is_empty() {
            let who = format!("{} (GUID {guid})", shown(name));
            let isnt = format!(
                "it has the imported {}'s name but isn't it (GUID {live}), and {}",
                shown(name),
                refuses.as_deref().unwrap_or("a restore makes nothing of it")
            );
            return self.reused(&who, &on, &used, &disks, &isnt);
        }
        let all = if all.is_empty() {
            "a disk".to_string()
        } else {
            all.join(", ")
        };
        let (ways, _) = self.to_keep(p, &on, &disks, Some("NEWNAME"));
        let then = refuses.unwrap_or_else(|| "load makes nothing on it, and refuses to restore in place onto a disk that holds it unless --accept-empty names its device".into());
        format!(
            "ZFS: an exported ZFS pool {name} (GUID {guid}, on {all}) has the imported {name}'s name but isn't it (GUID {live}): it isn't imported, so nothing reads it and it isn't in the backup; {then}; {}; if it is an old install's leftover, clear its labels (`zpool labelclear`)",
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
                None => format!("{after}{}", self.import(p, on, new)),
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
    /// Nor on an LV that stays a raw volume with a pool on it: not one that
    /// only wasn't active, or whose thin snapshots can go (`import`).
    fn makes(&self, n: &str) -> bool {
        let of = |k: &str| self.v.arr_at(&["storage", k]).iter();
        let is = |d: &Value| d.get_str("name") == Some(n);
        let mut stacks = of("md_arrays").chain(of("dm_devices"));
        if stacks.any(|d| d.arr_at(&["partitions"]).iter().any(is)) {
            return false;
        }
        let stays_raw = self.raw(n).is_some_and(|(full, why)| {
            !why.starts_with(crate::qubes::WAS_INACTIVE)
                && crate::load::rawvol::not_thin(&full, why).is_none()
        });
        if stays_raw {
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
        let of = |n: &&str| content(self.v, n)?.get_str("vdev_guid")?.parse().ok();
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
    /// Those of ON that are raw volumes as they have thin snapshots: load
    /// refuses the pool there (`rawvol::dump_warnings`).
    /// NEW: the name to import it under, where it can't have its own.
    fn import(&self, p: &Value, on: &[&str], new: Option<&str>) -> String {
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
        let raw: Vec<(String, &str)> = on.iter().filter_map(|n| self.raw(n)).collect();
        for (full, why) in &raw {
            // (A snapshot of another of them goes with that one's.)
            let origin = why.strip_prefix("a thin snapshot of ");
            if raw.iter().any(|(o, _)| Some(o.as_str()) == origin) {
                continue;
            }
            if let Some(how) = crate::load::rawvol::not_thin(full, why) {
                mend = format!("{mend}{how} (load refuses a pool on such a volume), ");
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

    /// That load refuses the dump, and its option that leaves the pools that
    /// aren't imported alone, with all of their disks (`Layout::only_pools`):
    /// where it has pools to keep, and those disks have nothing the system
    /// needs.  Or the one that leaves out the disks of the pool P
    /// (`leaves_out`).
    fn refuses(&self, p: &Value) -> String {
        let refuses = "bko-holt load refuses this dump as it stands".to_string();
        if let Some(out) = self.leaves_out(p) {
            let those = if out.len() == 1 { "that disk" } else { "those disks" };
            return format!(
                "{refuses} (--leave-out-disk {} leaves {those} out of the restore instead)",
                out.join(" --leave-out-disk ")
            );
        }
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

    /// The disks that load leaves out with the pool P of the labels, on a
    /// system whose backup is its own tree.
    fn leaves_out(&self, p: &Value) -> Option<Vec<String>> {
        crate::covered::tree_of(self.v)?;
        let l = crate::load::layout::Layout::from_json(self.v.clone()).ok()?;
        let on = members(p);
        let on = |d: &&str| on.iter().any(|m| l.on_disks(m, &[(*d).to_string()], 0));
        let first = l.disks.iter().map(|d| d.name.as_str()).find(on)?;
        let out = l.tied_disks(first);
        l.leave_out_disks(&out).problems.is_empty().then_some(out)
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
            // (FreeBSD's dump drops a pool that is on those disks alone, but
            // not one all inside GELI there: `freebsd::warn_split_pools`.)
            let in_geli = m.iter().all(|n| n.ends_with(".eli"));
            if self.fam.is_some() && !in_geli && !m.iter().any(|n| elsewhere(n)) {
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

    /// The dump's entry of device N (`entry`).
    fn dev(&self, n: &str) -> Option<&Value> {
        entry(self.v, n)
    }

    /// Device N as VG/LV and why it is a raw volume, if it is one.
    fn raw(&self, n: &str) -> Option<(String, &str)> {
        let d = self.dev(n)?;
        let raw = d.get("raw_volume").filter(|r| !r.is_null())?;
        let lv = match (d.str_at(&["dm", "vg"]), d.str_at(&["dm", "lv"])) {
            (Some(vg), Some(lv)) => format!("{vg}/{lv}"),
            _ => n.to_string(),
        };
        Some((lv, raw.get_str("why").unwrap_or_default()))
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
        links.find_map(|l| crate::load::commands::zvol_of(l))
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
        in_use(self.v, n, self.other_signature(n))
    }

    /// The first signature on device N other than ZFS's: one that a probe here
    /// knows, or udev's name for what none does (`BitLocker`, written over the
    /// first of the labels).
    fn other_signature(&self, n: &str) -> Option<&str> {
        content(self.v, n)?;
        other_signature(self.v, n).or_else(|| self.by_udev(n))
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

    /// What a pool's own snapshots hold is in no other figure: its `used` has ZFS's data.
    #[test]
    fn a_pools_own_snapshots_are_recorded() {
        let r = FakeRunner::default().with("zfs list -H -p -d 0 -t filesystem -o name,usedbysnapshots", "tank\t3221225472\ndata\t0\n");
        let t = crate::testutil::Tree::new("zfs-top-snapshots");
        let s = Sys::new(t.root(), Box::new(r), true);
        let mut sets: Vec<Value> = ["tank", "tank/a", "data"].iter().map(|n| Obj::new().set("name", *n).build()).collect();
        top_snapshots(&s, &mut sets);
        let held = |d: &Value| d.get("usedbysnapshots").and_then(Value::as_u64);
        assert_eq!(sets.iter().map(held).collect::<Vec<_>>(), [Some(3 << 30), None, None]);
    }

    fn src() -> Option<SourceChroot> {
        Some(SourceChroot {
            altroot: "/mnt/bko-src".into(),
            etc_upper: None,
            ..Default::default()
        })
    }

    /// BSD night Z's w65: a pool's user properties, whose values may have
    /// line breaks and tabs, and what is set on its devices.
    #[test]
    fn a_pools_user_properties_and_its_devices_settings() {
        let r = runner(None, false);
        let get = r.answers["zpool get -H -p -o property,value,source all rpool"].clone();
        let r = r
            .with("zpool get -H -p -o property,value,source all rpool", &format!("{get}org.x:own\tval\tlocal\norg.x:two\ta\nb\tc\nd\tlocal\norg.x:e\t\tlocal\ncomment\tlast\tlocal\n"))
            .with("zpool get -H -o name,property,value,source all rpool all-vdevs", "vda3\tcomment\tone\tlocal\nvda3\tsize\t7\t-\nvda4\torg.zfsonlinux:allocation_bias\tlog\tlocal\nvda3\torg.x:vd\tv\tlocal\nvdb3\tchecksum_n\t5\tlocal\n");
        let t = crate::testutil::Tree::new("zfs-pool-props");
        let s = Sys::new(t.root(), Box::new(r), true);
        let v = zfs_tools_json(&s, true, &[]);
        let own = v.at(&["imported_pools", "0", "local_properties"]).unwrap();
        for (k, want) in [("org.x:own", "val"), ("org.x:two", "a\nb\tc\nd"), ("org.x:e", ""), ("comment", "last")] {
            assert_eq!(own.get_str(k), Some(want), "{k}: {}", own.compact());
        }
        assert_eq!(own.get("b"), None);
        let w = s.warnings();
        // (Nothing of a pool with none set.)
        assert_eq!(w.iter().filter(|w| w.contains("on its devices")).count(), 1, "{w:?}");
        assert!(w.iter().any(|w| w.contains("ZFS pool rpool: a restore doesn't set again what was set on its devices: comment of vda3, org.x:vd of vda3, checksum_n of vdb3;")), "{w:?}");
    }

    /// The coordinator's second review of BSD night Z: a raidz whose device is
    /// gone, by GUID alone or by a path that nothing has, is said in Linux's
    /// and illumos' dumps too, and a whole one isn't.
    #[test]
    fn a_dead_raidz_member_is_said_in_any_dump() {
        let leaf = |n: &str, more: &str| format!(r#""{n}": {{"name": "{n}", "vdev_type": "disk", "path": "{n}"{more}}}"#);
        let warned = |last: String| {
            let v = format!(
                r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13"}}, "storage": {{"disks": [{{"name": "sda", "size_bytes": 1048576, "logical_sector_size": 512, "content": {{"type": "zfs_member", "label": "t"}}}}, {{"name": "sdb", "size_bytes": 1048576, "logical_sector_size": 512, "content": {{"type": "zfs_member", "label": "t"}}}}],
                "zfs": {{"tools": {{"imported_pools": [{{"name": "t", "vdevs": {{"vdevs": {{"t": {{"name": "t", "vdev_type": "root", "vdevs": {{"raidz1-0": {{"name": "raidz1-0", "vdev_type": "raidz", "vdevs": {{{}, {last}}}}}}}}}}}}}}}]}}}}}}}}"#,
                leaf("/dev/sda", "")
            );
            let v = crate::json::parse(&v).unwrap();
            let t = crate::testutil::Tree::new("zfs-dead-member");
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            dead_vdev_warnings(&s, &v, v.at(&["storage", "zfs", "tools", "imported_pools"]).and_then(Value::as_array).unwrap());
            s.warnings()
        };
        for last in [leaf("5990407340329938835", ""), leaf("/dev/sdz", r#", "state": "OFFLINE""#), leaf("/dev/sdz", r#", "state": "UNAVAIL""#)] {
            let w = warned(last.clone());
            assert!(w.iter().any(|w| w.starts_with("ZFS: bko-holt load refuses this layout, before it erases anything, for its pool t: ")), "{last}: {w:?}");
        }
        assert_eq!(warned(leaf("/dev/sdb", "")), Vec::<String>::new());
        // (One in use that the dump left out has a warning of its own.)
        assert_eq!(warned(leaf("/dev/sdz", r#", "state": "ONLINE""#)), Vec::<String>::new());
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
    /// 904f1d11's review).  Where nobody knows whether it is imported, not how
    /// to import it or to clear its labels.  Nothing is said of a cache device
    /// or spare, of a pool inside raw volumes, or on a machine with no pool; an
    /// imported pool's namesake has its own warning, which is no refusal.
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
        // (marked as refused, only warned of; LOADED: the kernel has ZFS)
        let said = |r: FakeRunner, members: &[(&str, Content)], mounted: bool, dm: &[Value], fam: Option<Family>, loaded: bool| {
            let t = crate::testutil::Tree::new("zfs-unimported");
            if loaded {
                t.file("/sys/module/zfs/version", "2.4.4\n");
            }
            let s = Sys::new(t.root(), Box::new(r), true);
            let m: Vec<(String, &Content)> = members.iter().map(|(n, c)| (n.to_string(), c)).collect();
            let zfs = zfs_section(&s, &m, &[], mounted, &[]);
            let storage = Obj::new().set("zfs", zfs).set("dm_devices", dm.to_vec());
            idle_pool_warnings(&s, fam, &Obj::new().set("storage", storage).build());
            let marked: Vec<String> =
                s.restore_refused().unwrap_or_default().iter().map(|x| x.get_str("text").unwrap().to_string()).collect();
            let plain: Vec<String> = s.warnings().into_iter().filter(|w| !marked.contains(w)).collect();
            (marked, plain)
        };
        let tank = |state| [("sdb1", label("tank", 7, state)), ("sdc1", label("tank", 7, state))];
        let fails = FakeRunner::default;
        let none = || fails().with("zpool list -H -o name", "");
        // Told by its label record (bko-backup), not by another's.
        let record = |guid: &str, on: &str| {
            crate::json::parse(&format!(r#"{{"name": "tank", "pool_guid": "{guid}", "member_devices": [{on}]}}"#)).unwrap()
        };
        let own = |w: &str| {
            let is = |guid, on| warns_of_unimported_pool(w, &record(guid, on));
            is("7", r#""sdb1", "sdc1""#) && !is("8", r#""sdd1""#) && !is("", r#""sdd1""#)
        };
        let mut wrong = Vec::new();
        for (what, state, is) in [
            ("no answer", Some(0), "in use"),
            ("no answer, no state", None, "in use"),
            ("no answer, exported", Some(1), "exported"),
            ("no answer, destroyed", Some(2), "destroyed"),
        ] {
            let (w, plain) = said(fails(), &tank(state), false, &[], None, true);
            let starts = format!("ZFS: the labels on sdb1, sdc1 have the pool tank {is}, but `zpool list` failed, so the dump can't tell whether it is imported and records none of its settings or datasets; bko-holt load refuses this dump: make zpool work, then dump again");
            if w.len() != 1 || !plain.is_empty() || !w[0].starts_with(&starts) || !own(&w[0]) || w[0].contains("labelclear") || w[0].contains("zpool import") {
                wrong.push(format!("{what}: {w:?}, {plain:?}"));
            }
        }
        for (what, r, state, starts, fix) in [
            ("no ZFS in the kernel", fails(), Some(0), "the ZFS pool tank (GUID 7) on sdb1, sdc1 isn't imported: nothing in it is in the backup, and", "`zpool import -N 7`"),
            ("in use", none(), Some(0), "the ZFS pool tank (GUID 7) on sdb1, sdc1 isn't imported: nothing in it is in the backup, and", "`zpool import -N 7`"),
            ("exported", none(), Some(1), "the exported ZFS pool tank (GUID 7) on sdb1, sdc1 isn't imported: nothing in it is in the backup, and", "`zpool import -N 7`"),
            ("destroyed", none(), Some(2), "the ZFS pool tank (GUID 7) on sdb1, sdc1 was destroyed, but its labels are still there: nothing that was in it is in the backup, and", "`zpool import -D -N 7`"),
        ] {
            let (w, plain) = said(r, &tank(state), false, &[], None, false);
            let starts = format!("ZFS: {starts} bko-holt load refuses this dump");
            let says = [fix, "zpool labelclear", "dump and back up again"];
            if w.len() != 1 || !plain.is_empty() || !w[0].starts_with(&starts) || !own(&w[0]) || !says.iter().all(|x| w[0].contains(x)) {
                wrong.push(format!("{what}: {w:?}, {plain:?}"));
            }
        }
        for now in ["an older ZFS pool, tank (GUID 7), that isn't imported: ", "the ZFS pool tank (GUID 7), which isn't imported and "] {
            assert!(own(&format!("ZFS: sdb1 is in use (mounted at /srv), but still has the labels of {now}")));
        }
        // (An imported pool that a namesake's warning names.)
        assert!(!own("ZFS: an exported ZFS pool tank (GUID 9, on sdd1) has the imported tank's name but isn't it (GUID 7): it"));
        // A dump without --exclude-disk (illumos's, NetBSD's, OpenBSD's).
        let (w, _) = said(none(), &tank(Some(1)), false, &[], Some(Family::Illumos), false);
        if w.len() != 1 || w[0].contains("--exclude-disk") {
            wrong.push(format!("no --exclude-disk: {w:?}"));
        }
        // With ZFS mounted, zpool's failure is one more refusal of load's.
        let (w, _) = said(fails(), &tank(Some(0)), true, &[], None, false);
        if !(w.len() == 2 && w[0].starts_with("ZFS file systems are mounted") && w[1].starts_with("ZFS: the labels on sdb1, sdc1")) {
            wrong.push(format!("ZFS mounted: {w:?}"));
        }
        // One device in a raw volume: refused still.  Two pools: two.
        let two = [("sdb1", label("tank", 7, Some(1))), ("sdc1", label("", 8, Some(0)))];
        for (what, dm, n) in [("one raw", raw(&["sdb1"]), 1), ("none raw", raw(&[]), 2)] {
            let members = if n == 1 { &tank(Some(0))[..] } else { &two[..] };
            let (w, _) = said(none(), members, false, &dm, None, false);
            if w.len() != n || (n == 2 && !w[1].contains("the ZFS pool without a name (GUID 8) on sdc1 isn't imported")) {
                wrong.push(format!("{what}: {w:?}"));
            }
        }
        let tree = "zpool status -j --json-int -P rpool";
        let rpool = || {
            let r = runner(None, false).with(tree, r#"{"pools": {"rpool": {"vdevs": {"rpool": {"vdevs": {}}}}}}"#);
            let get = r.answers["zpool get -H -p -o property,value,source all rpool"].clone();
            r.with("zpool get -H -p -o property,value,source all rpool", &format!("{get}guid\t7\t-\n"))
        };
        for (what, r, members, dm, warned) in [
            ("a cache device", fails(), &[("sdb1", label("", 0, Some(4)))][..], raw(&[]), 0),
            ("a spare", none(), &[("sdb1", label("", 0, Some(3)))][..], raw(&[]), 0),
            ("in raw volumes", fails(), &tank(Some(0))[..], raw(&["sdb1", "sdc1"]), 0),
            ("no ZFS at all", fails(), &[][..], raw(&[]), 0),
            ("imported", rpool(), &[("vda3", label("rpool", 7, Some(0)))][..], raw(&[]), 0),
            ("a namesake", rpool(), &[("sdb1", label("rpool", 8, Some(1)))][..], raw(&[]), 1),
        ] {
            let (w, plain) = said(r, members, false, &dm, None, true);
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
