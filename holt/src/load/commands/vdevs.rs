//! A ZFS pool's vdevs as `zpool create` words, the devices that were gone
//! when the dump was made, and the ZFS labels left on devices.

use super::Builder;
use super::names::{Names, s};
use crate::json::Value;
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// The devices a pool's vdev tree names, and its vdev words: the first
/// run for `zpool create`, each later one for a `zpool add` after it.  A
/// single disk that follows a mirror or raidz (`zpool add -f` onto such a
/// pool) starts a new run: zpool reads a bare path after `mirror a b` as a
/// third member of that mirror (audit cmds-2), so the source's vdevs, in
/// its order, need the add.
pub(super) fn vdev_words(
    names: &Names<'_>,
    tree: &Value,
    class: &str,
    runs: &mut Vec<Vec<String>>,
    leaves: &mut Vec<String>,
    problems: &mut Vec<String>,
    aside: &mut Vec<Aside>,
) {
    let Some(kids) = tree.as_object() else { return };
    if runs.is_empty() {
        runs.push(Vec::new());
    }
    let mut first = true;
    let mut after_group = false;
    for (name, v) in kids {
        let ty = v.get("vdev_type").and_then(Value::as_str).unwrap_or("disk");
        if first && !class.is_empty() {
            runs.last_mut().unwrap().push(class.to_string());
        }
        first = false;
        if after_group && matches!(ty, "disk" | "file" | "replacing" | "spare") {
            runs.push(if class.is_empty() {
                Vec::new()
            } else {
                vec![class.to_string()]
            });
            after_group = false;
        }
        let words = runs.last_mut().unwrap();
        match ty {
            "disk" | "file" => leaf(names, v, name, words, leaves, problems),
            "replacing" | "spare" => one_of(names, v, name, ty, words, leaves, problems, aside),
            "mirror" | "raidz" => {
                after_group = true;
                let word = name.split('-').next().unwrap_or(ty);
                words.push(if word == "raidz" {
                    "raidz1".to_string()
                } else {
                    word.to_string()
                });
                for (cn, c) in v
                    .get("vdevs")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                {
                    match c.get("vdev_type").and_then(Value::as_str) {
                        Some(cty @ ("replacing" | "spare")) => {
                            one_of(names, c, cn, cty, words, leaves, problems, aside);
                        }
                        _ => leaf(names, c, cn, words, leaves, problems),
                    }
                }
            }
            other => problems.push(format!(
                "ZFS vdev {name} is {other}; version 1 makes disk, mirror and raidz vdevs only"
            )),
        }
    }
}

/// A replacing-N or spare-N vdev, of a pool dumped during `zpool replace`
/// or with a hot spare in use (audit lead-2): `zpool create` takes neither
/// word, so it is made as the one device the pool has once that is over.
pub(crate) struct Aside {
    /// The vdev's name (replacing-0) and kind (replacing, spare).
    pub vdev: String,
    pub kind: String,
    /// The source device made in its place, and the others (source names).
    pub kept: Option<String>,
    pub left: Vec<String>,
    /// Of a spare in use whose original device was gone when the dump was
    /// made (audit lead-2's usual case): that device's path.  The spare is
    /// made in its place, and taken out of the pool's spares.
    pub gone: Option<String>,
}

/// Whether vdev V (`zpool status -j`) was gone when the dump was made: its
/// `not_present`, or a path the layout doesn't know on a vdev that wasn't
/// open.  Its path is the one it had; another device may have that name now.
fn vdev_gone(names: &Names<'_>, v: &Value, name: &str) -> bool {
    let flag = v.get("not_present").is_some_and(|x| {
        x.as_u64().is_some_and(|n| n != 0)
            || x.as_bool() == Some(true)
            || x.as_str().is_some_and(|t| t != "0" && !t.is_empty())
    });
    let path = v.get("path").and_then(Value::as_str).unwrap_or(name);
    // `zpool status`'s text names a missing device by its GUID
    // (`parse_zpool_status_text`), with no state.
    let guid_only = path.len() >= 10 && path.bytes().all(|b| b.is_ascii_digit());
    flag || (names.src_of_path(path).is_none()
        && (guid_only
            || matches!(
                v.get("state").and_then(Value::as_str),
                Some("CANT_OPEN" | "UNAVAIL" | "REMOVED" | "FAULTED")
            )))
}

/// The device of replacing or spare vdev V (named NAME, of kind TY) that
/// is made (`Aside`): of a replace, the new device (the last that the
/// layout knows), as the pool is once its resilver is done; of a spare in
/// use, the device it stands in for (the first), the spare staying the
/// pool's spare (its `spares` list has it).  When the device a spare
/// stands in for was gone (`vdev_gone`), the spare is made in its place,
/// as `zpool detach` of the gone device leaves the pool.  A gone device is
/// never made, nor set aside: its old name may be another device's now.
#[allow(clippy::too_many_arguments)]
fn one_of(
    names: &Names<'_>,
    v: &Value,
    name: &str,
    ty: &str,
    words: &mut Vec<String>,
    leaves: &mut Vec<String>,
    problems: &mut Vec<String>,
    aside: &mut Vec<Aside>,
) {
    let kids: Vec<(&String, &Value)> = v
        .get("vdevs")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(n, c)| (n, c))
        .collect();
    let src = |(n, c): &(&String, &Value)| {
        names.src_of_path(c.get("path").and_then(Value::as_str).unwrap_or(n))
    };
    let gone = |(n, c): &(&String, &Value)| vdev_gone(names, c, n);
    let usable = |k: &(&String, &Value)| !gone(k) && src(k).is_some();
    let mut instead = None;
    let pick = if ty == "replacing" {
        kids.iter()
            .rposition(usable)
            .unwrap_or(kids.len().saturating_sub(1))
    } else {
        match kids.first() {
            Some(k0) if gone(k0) => match kids.iter().skip(1).position(usable) {
                Some(i) => {
                    instead = Some(
                        k0.1.get("path")
                            .and_then(Value::as_str)
                            .unwrap_or(k0.0)
                            .to_string(),
                    );
                    i + 1
                }
                None => 0,
            },
            _ => 0,
        }
    };
    let Some((kn, k)) = kids.get(pick) else {
        problems.push(format!("ZFS vdev {name} has no devices in the dump"));
        return;
    };
    leaf(names, k, kn, words, leaves, problems);
    let kept = src(&kids[pick]);
    let mut left: Vec<String> = Vec::new();
    for (i, k) in kids.iter().enumerate() {
        if i == pick || gone(k) {
            continue;
        }
        if let Some(d) = src(k).filter(|d| Some(d) != kept.as_ref() && !left.contains(d)) {
            left.push(d);
        }
    }
    aside.push(Aside {
        vdev: name.to_string(),
        kind: ty.to_string(),
        kept,
        left,
        gone: instead,
    });
}

fn leaf(
    names: &Names<'_>,
    v: &Value,
    name: &str,
    words: &mut Vec<String>,
    leaves: &mut Vec<String>,
    problems: &mut Vec<String>,
) {
    let path = v.get("path").and_then(Value::as_str).unwrap_or(name);
    match names.src_of_path(path) {
        // (The device of that name now is another, or empty: never made.)
        Some(_) if vdev_gone(names, v, name) => problems.push(format!(
            "{VDEV}{path} {GONE}, and the pool can't be made without it"
        )),
        Some(src) => {
            leaves.push(src.clone());
            words.push(names.node(&src));
        }
        None => problems.push(format!("{VDEV}{path}{UNKNOWN}")),
    }
}

/// The imported pool P without the devices that were gone when the dump was
/// made (`vdev_gone`), or that hold nothing now (wiped since: their disk needs
/// no target), where the pool is whole without them, and what to say of each:
/// a cache device or hot spare, which holds nothing another device doesn't,
/// and all but one of a mirror's.  A disk that died is the usual reason for a
/// restore, and none to refuse it.  Not a raidz's, which `zpool create` makes
/// only with all of its devices.
pub(super) fn without_gone(names: &Names<'_>, p: &Value) -> (Value, Vec<String>) {
    let pool = s(p, "name").unwrap_or_default();
    let mut p = p.clone();
    let mut said = Vec::new();
    let path = |n: &str, v: &Value| s(v, "path").unwrap_or_else(|| n.to_string());
    let guid = imported_guid(&p);
    let gone = |n: &str, v: &Value| {
        if v.get("vdevs").is_some() {
            return false;
        }
        let src = names.src_of_path(&path(n, v));
        let empty = |src: &String| names.layout.disk(src).is_some_and(|d| !d.used);
        if vdev_gone(names, v, n) || src.as_ref().is_some_and(empty) {
            return true;
        }
        // One that wasn't in use: its name may be another device's since, so
        // it is the pool's only where the pool's label is on it.
        let open = matches!(
            v.get_str("state"),
            None | Some("ONLINE" | "DEGRADED" | "AVAIL" | "INUSE")
        );
        !open && !src.is_some_and(|src| has_label(names.layout, &src, &pool, guid.as_deref()))
    };
    // (`leaf` refuses one that is left, and `one_of` makes the other of a pair.)
    fn mark(v: &mut Value, gone: &dyn Fn(&str, &Value) -> bool) {
        if let Some(Value::Obj(kids)) = v.get_mut("vdevs") {
            for (n, k) in kids {
                if gone(n, k) {
                    k.put("not_present", 1u64);
                }
                mark(k, gone);
            }
        }
    }
    if let Some(v) = p.get_mut("vdevs") {
        mark(v, &gone);
        if let Some(Value::Obj(logs)) = v.get_mut("logs") {
            for (n, k) in logs {
                if gone(n, k) {
                    k.put("not_present", 1u64);
                }
                mark(k, &gone);
            }
        }
    }
    for (k, word, class) in [
        ("l2cache", "cache device", "cache"),
        ("spares", "hot spare", "spare"),
    ] {
        if let Some(Value::Obj(kids)) = p.at_mut(&["vdevs", k]) {
            // (A label of such a device may have no pool's name.)
            let unproven = |n: &str, v: &Value| {
                let src = names
                    .src_of_path(&path(n, v))
                    .filter(|_| !vdev_gone(names, v, n));
                src.and_then(|d| names.layout.content(&d))
                    .is_some_and(|c| c.get_str("type") == Some("zfs_member"))
            };
            let mut left = [Vec::new(), Vec::new()];
            kids.retain(|(n, v)| {
                let g = gone(n, v);
                if g {
                    left[usize::from(unproven(n, v))].push(path(n, v));
                }
                !g
            });
            for (left, was) in left.iter().zip([
                GONE,
                "was not in use when the dump was made and is not proven to be this pool's",
            ]) {
                if !left.is_empty() {
                    said.push(format!("ZFS pool {pool}: its {word} {} {was}, and held none of the pool's files: a restore makes the pool without it.  To give the pool another: zpool add {pool} {class} DEVICE", left.join(", ")));
                }
            }
        }
    }
    let mut mirrors = |tops: &mut Vec<(String, Value)>| {
        for (n, v) in tops {
            if v.get_str("vdev_type") != Some("mirror") {
                continue;
            }
            let Some(Value::Obj(kids)) = v.get_mut("vdevs") else {
                continue;
            };
            let left: Vec<String> = kids
                .iter()
                .filter(|(n, v)| gone(n, v))
                .map(|(n, v)| path(n, v))
                .collect();
            if left.is_empty() || left.len() == kids.len() {
                continue;
            }
            kids.retain(|(n, v)| !gone(n, v));
            let (first, one) = kids[0].clone();
            let now = if kids.len() == 1 {
                "one disk, not a mirror"
            } else {
                "a mirror of those left"
            };
            let loud = if kids.len() == 1 { "WARNING: " } else { "" };
            said.push(format!("{loud}ZFS pool {pool}: {} of its {n} was gone or empty when the dump was made: a restore makes {n} without it, {now}.  To add a disk to it after a restore: zpool attach {pool} {} DEVICE", left.join(", "), path(&first, &one)));
            if kids.len() == 1 {
                (*n, *v) = (first, one);
            }
        }
    };
    if let Some(Value::Obj(root)) = p.at_mut(&["vdevs", "vdevs"]) {
        if let Some(Value::Obj(tops)) = root.first_mut().and_then(|(_, r)| r.get_mut("vdevs")) {
            mirrors(tops);
        }
    }
    if let Some(Value::Obj(tops)) = p.at_mut(&["vdevs", "logs"]) {
        mirrors(tops);
    }
    (p, said)
}

/// Whether PROBLEM is `leaf`'s with a device of pool P that has vanished: that
/// the layout doesn't know, and that the pool didn't use (by its state, or it
/// is named by its GUID alone).  One in use that the dump left out has other
/// words (`unbacked`, `rawvol`).
pub(crate) fn vanished(p: &Value, problem: &str) -> bool {
    fn any(v: &Value, name: &str, of: &dyn Fn(&str) -> bool) -> bool {
        let path = v.get_str("path").unwrap_or(name);
        let guid_only = path.len() >= 10 && path.bytes().all(|b| b.is_ascii_digit());
        let closed = matches!(
            v.get_str("state"),
            Some("CANT_OPEN" | "UNAVAIL" | "REMOVED" | "FAULTED" | "OFFLINE")
        );
        let here = (guid_only || closed || v.get("not_present").is_some()) && of(path);
        let kids = v.get("vdevs").and_then(Value::as_object);
        here || kids.into_iter().flatten().any(|(n, k)| any(k, n, of))
    }
    let of = |path: &str| problem.contains(&format!("{VDEV}{path}{UNKNOWN}"));
    let trees = ["vdevs", "logs", "l2cache", "spares"]
        .map(|k| p.at(&["vdevs", k]).and_then(Value::as_object));
    trees
        .into_iter()
        .flatten()
        .flatten()
        .any(|(n, v)| any(v, n, &of))
}

/// Whether device SRC of layout L, or what GELI on it holds, has a label of
/// the pool POOL (GUID, where the dump has it).
fn has_label(l: &Layout, src: &str, pool: &str, guid: Option<&str>) -> bool {
    let base = l.device(src.strip_suffix(".eli").unwrap_or(src));
    let inner = base.and_then(|d| d.at(&["geli", "content"]));
    l.content(src).into_iter().chain(inner).any(|c| {
        let its = guid_text(c.get("pool_guid"));
        c.get_str("type") == Some("zfs_member")
            && match (guid, its) {
                (Some(g), Some(its)) => g == its,
                _ => c.get_str("label") == Some(pool),
            }
    })
}

/// `leaf`'s problem with a vdev, around its path.
const VDEV: &str = "ZFS vdev ";

const UNKNOWN: &str = " isn't a device the layout knows";

pub(crate) const GONE: &str = "was gone or empty when the dump was made";

/// `Builder::pool`'s problems with the classes of vdev of pool NAME (P) that
/// version 1 doesn't make.
pub(super) fn unmade_classes(name: &str, p: &Value) -> Vec<String> {
    ["special", "dedup"]
        .iter()
        .filter(|k| p.at(&["vdevs", k]).is_some_and(|v| !v.is_null()))
        .map(|k| format!("ZFS pool {name} has {k} vdevs; version 1 doesn't make them"))
        .collect()
}

/// What `Builder::pool` refuses the plan for of the imported pool P's vdevs,
/// whatever the targets: asked of what it asks.
pub(crate) fn vdev_refusals(layout: &Layout, p: &Value) -> Vec<String> {
    let mapping = Mapping::default();
    let names = Names {
        layout,
        mapping: &mapping,
        made: BTreeMap::new(),
        nowhere: RefCell::default(),
    };
    let mut probs = vec![];
    let (p, _) = &without_gone(&names, p);
    let root = p.at(&["vdevs", "vdevs"]).and_then(Value::as_object);
    let root = root
        .and_then(|o| o.first())
        .and_then(|(_, r)| r.get("vdevs"));
    let more = ["logs", "l2cache", "spares", "special", "dedup"].map(|k| p.at(&["vdevs", k]));
    for t in root.into_iter().chain(more.into_iter().flatten()) {
        vdev_words(
            &names,
            t,
            "",
            &mut vec![],
            &mut vec![],
            &mut probs,
            &mut vec![],
        );
    }
    probs.extend(unmade_classes(&s(p, "name").unwrap_or_default(), p));
    probs
}

/// What a restore of LAYOUT makes the imported pool P without (`without_gone`).
pub(crate) fn made_without(layout: &Layout, p: &Value) -> Vec<String> {
    let mapping = Mapping::default();
    let names = Names {
        layout,
        mapping: &mapping,
        made: BTreeMap::new(),
        nowhere: RefCell::default(),
    };
    let said = without_gone(&names, p).1;
    said.into_iter()
        .map(|t| t.trim_start_matches("WARNING: ").to_string())
        .collect()
}

/// The paths of those that LAYOUT has no device for.  The dump says so, of
/// those on a disk it left out too (`crate::other::freebsd`).
pub(crate) fn unknown_vdevs(layout: &Layout, p: &Value) -> Vec<String> {
    vdev_refusals(layout, p)
        .iter()
        .filter_map(|t| t.strip_prefix(VDEV)?.strip_suffix(UNKNOWN))
        .map(str::to_string)
        .collect()
}

/// A pool GUID as the dump has it (a string, or a number in older dumps),
/// as decimal text; None when it is missing, or no number (`-`): it goes
/// into zpool's argv.
pub(crate) fn guid_text(g: Option<&Value>) -> Option<String> {
    let g = g?;
    g.as_str()
        .map(str::to_string)
        .or_else(|| g.as_u64().map(|n| n.to_string()))
        .filter(|t| crate::sys::is_pool_id(t))
}

/// An imported pool's own GUID (`zpool get`'s guid), where the dump has it.
pub(crate) fn imported_guid(p: &Value) -> Option<String> {
    guid_text(p.at(&["properties", "guid"]))
}

/// Whether label record L (`pools_from_labels`) is a hot spare's or a cache
/// device's: OpenZFS's `vdev_aux_label_generate` gives them no pool name
/// or GUID, only their own, and the state spare (3) or l2cache (4).  They
/// are a pool's `spares` and `l2cache` vdevs, not a pool (audit zfs-6).
pub(crate) fn aux_label(l: &Value) -> bool {
    s(l, "name").is_none_or(|n| n.is_empty())
        && guid_text(l.get("pool_guid")).is_none()
        && matches!(l.get("state").and_then(Value::as_u64), Some(3 | 4))
}

/// What label record L (`storage.zfs.pools_from_labels`) is beside POOLS,
/// the imported ones (`label_pool`).
pub(crate) enum LabelPool<'a> {
    /// No pool of its own: a hot spare's or a cache device's (`aux_label`).
    Aux,
    /// One of POOLS.
    Imported,
    /// Another pool than this one of POOLS, which has its name; or than one
    /// that --leave-out-disk took (`left_out_namesake`, `Layout::drop_pools`).
    Namesake(&'a Value),
    /// None of POOLS: the dump has none of its settings or datasets, so
    /// load refuses it.
    NotImported,
}

/// By GUID where both have one: a stale exported pool of the same name (an
/// earlier install's rpool) isn't the imported one (audit zfs-3).
pub(crate) fn label_pool<'a>(l: &'a Value, pools: &'a [Value]) -> LabelPool<'a> {
    if aux_label(l) {
        return LabelPool::Aux;
    }
    let n = s(l, "name").unwrap_or_default();
    let named = |q: &Value| s(q, "name").as_deref() == Some(n.as_str());
    let g = guid_text(l.get("pool_guid"));
    let is = |q: &Value| match (&g, imported_guid(q)) {
        (Some(g), Some(qg)) => *g == qg,
        _ => named(q),
    };
    if pools.iter().any(is) {
        return LabelPool::Imported;
    }
    let namesake = pools
        .iter()
        .find(|q| named(q))
        .or_else(|| l.get("left_out_namesake"));
    namesake.map_or(LabelPool::NotImported, LabelPool::Namesake)
}

/// The label records of the dump's ZFS section ZFS that `Builder::items`
/// refuses the dump for, as pools that weren't imported; DM, its dm devices.
/// The dump asks too, to say so (`report::idle_pool_warnings`).
pub(crate) fn unimported_pools<'a>(zfs: &'a Value, dm: &[Value]) -> Vec<&'a Value> {
    let pools = zfs.arr_at(&["tools", "imported_pools"]);
    zfs.arr_at(&["pools_from_labels"])
        .iter()
        .filter(|l| !crate::load::rawvol::pool_in_raw_volumes(dm, l))
        .filter(|l| matches!(label_pool(l, pools), LabelPool::NotImported))
        .collect()
}

/// The devices of the imported pool P (`tools.imported_pools`): all its
/// vdevs', logs, caches and spares too, as LAYOUT names them, and the paths of
/// those it has none for.  Not one that was gone when the dump was made
/// (`vdev_gone`).
pub(crate) fn pool_devices(layout: &Layout, p: &Value) -> (Vec<String>, Vec<String>) {
    fn kids(v: &Value) -> impl Iterator<Item = (&str, &Value)> {
        let o = v.as_object().into_iter().flatten();
        o.map(|(n, x)| (n.as_str(), x))
    }
    let mapping = Mapping::default();
    let names = Names {
        layout,
        mapping: &mapping,
        made: BTreeMap::new(),
        nowhere: RefCell::default(),
    };
    let (mut known, mut unknown) = (Vec::new(), Vec::new());
    let classes = p.get("vdevs").into_iter().flat_map(kids);
    let mut todo: Vec<(&str, &Value)> = classes.flat_map(|(_, c)| kids(c)).collect();
    while let Some((name, v)) = todo.pop() {
        if let Some(below) = v.get("vdevs") {
            todo.extend(kids(below));
            continue;
        }
        let ty = v.get("vdev_type").and_then(Value::as_str).unwrap_or("disk");
        if !matches!(ty, "disk" | "file") || vdev_gone(&names, v, name) {
            continue;
        }
        let path = v.get("path").and_then(Value::as_str).unwrap_or(name);
        match names.src_of_path(path) {
            Some(d) => known.push(d),
            None => unknown.push(path.to_string()),
        }
    }
    // (In the tree's order.)
    known.reverse();
    unknown.reverse();
    (known, unknown)
}

/// Why load refuses a dump with the labels of pool NAME, which wasn't imported
/// when it was made.
pub(super) fn not_imported(name: &str) -> String {
    format!(
        "ZFS pool {name} has labels on disk but wasn't imported when the dump was made, so its properties and datasets weren't recorded"
    )
}

/// A device with a pool's labels that has something else on it now
/// (`label_taken`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    pub dev: String,
    /// Which labels, and what is on it.
    pub why: String,
    pub todo: String,
}

impl Taken {
    /// Load's problem, which no option answers.
    pub fn refusal(&self) -> String {
        format!("{}: {}, then dump and back up again", self.why, self.todo)
    }
}

/// The first device of label record L (`pools_from_labels`) that has something
/// else on it now, where load would make nothing there, or `--accept-empty`
/// would give that up with the pool: load and bko-backup refuse it, and take
/// nobody's yes.  Not the devices that the imported pools have now, nor, of
/// labels other than an unimported pool's, one that load makes as what it is
/// (a container, a disk with partitions).  (A spare's or an imported pool's
/// label on a device that the dump hasn't is nothing to refuse: no yes is
/// asked for there.)
pub fn label_taken(layout: &Layout, l: &Value) -> Option<Taken> {
    use crate::report::{Now, pool_device_taken};
    let pools = layout
        .v
        .arr_at(&["storage", "zfs", "tools", "imported_pools"]);
    if crate::load::rawvol::pool_in_raw_volumes(layout.v.arr_at(&["storage", "dm_devices"]), l) {
        return None;
    }
    let kind = label_pool(l, pools);
    let on = l.arr_at(&["member_devices"]).iter();
    let on: Vec<String> = on.filter_map(Value::as_str).map(str::to_string).collect();
    let mut skip = Vec::new();
    if !matches!(kind, LabelPool::NotImported) {
        for q in pools {
            let (known, unknown) = pool_devices(layout, q);
            if !unknown.is_empty() && !matches!(kind, LabelPool::Namesake(_)) {
                return None;
            }
            skip.extend(known);
        }
        let parts = |d: &str| {
            layout
                .device(d)
                .map_or(&[][..], |d| d.arr_at(&["partitions"]))
        };
        let whole = skip.iter().flat_map(|d| parts(d));
        let whole: Vec<String> = whole.filter_map(|p| s(p, "name")).collect();
        skip.extend(whole);
        let made = |d: &&String| {
            let zfs = layout
                .content(d)
                .is_some_and(|c| c.get_str("type") == Some("zfs_member"));
            let there = layout.device(d).is_some() || !matches!(kind, LabelPool::Namesake(_));
            there && (!zfs || !parts(d).is_empty())
        };
        skip.extend(on.iter().filter(made).cloned());
    }
    let (dev, now) = pool_device_taken(&layout.v, &on, &skip)?;
    let holds = match &now {
        Now::InUse(used) => format!("is in use ({used})"),
        Now::Has(other) => format!("has the signature of {other} too"),
        Now::Gone => "isn't among the dump's devices".to_string(),
    };
    let n = s(l, "name").unwrap_or_default();
    let why = match &kind {
        LabelPool::NotImported => {
            format!("{}; {dev}, which has its labels, {holds}", not_imported(&n))
        }
        LabelPool::Namesake(_) => format!(
            "{dev} has the labels of a ZFS pool {n} that wasn't imported when the dump was made (the imported {n} is another), and {holds}"
        ),
        LabelPool::Imported => format!(
            "{dev} has the labels of ZFS pool {n}, which was imported without it when the dump was made, and {holds}"
        ),
        LabelPool::Aux => format!(
            "{dev} has the label of a ZFS pool's spare or cache device, but is none of an imported pool, and {holds}"
        ),
    };
    let anew = format!(
        "save what {dev} holds, clear those labels (`zpool labelclear -f /dev/{dev}`) and make {dev} anew"
    );
    let pool = matches!(kind, LabelPool::NotImported | LabelPool::Namesake(_));
    let todo = match now {
        Now::Gone => format!("find out what {dev} is"),
        Now::Has(t) if t == "linux_raid_member" => {
            format!("start the array that {dev} is a member of")
        }
        Now::InUse(_) if pool => {
            format!("don't import that pool, which would destroy what {dev} holds now: {anew}")
        }
        Now::Has(_) if pool => format!(
            "make sure which of the two {dev} holds; if it is that pool, import it; if not, don't, which would destroy what {dev} holds: {anew}"
        ),
        _ => anew,
    };
    Some(Taken { dev, why, todo })
}

impl Builder<'_> {
    /// The `pools_from_labels` record of imported pool P: the one of P's own
    /// GUID (`properties.guid`), as a stale exported pool (an earlier
    /// install's rpool on another disk) may have the same name and sort
    /// first (audit zfs-3, `fit::one_pool`); by name where the dump has no
    /// GUID for P.
    pub(super) fn pool_labels(&self, p: &Value) -> Option<Value> {
        let labels = self.layout.arr(&["storage", "zfs", "pools_from_labels"]);
        let found = match imported_guid(p) {
            Some(g) => labels
                .iter()
                .find(|l| guid_text(l.get("pool_guid")).as_deref() == Some(g.as_str())),
            None => {
                let name = s(p, "name");
                labels
                    .iter()
                    .find(|l| s(l, "name").is_some() && s(l, "name") == name)
            }
        };
        found.cloned()
    }

    /// A hot spare's or cache device's labels (`aux_label`, label record L)
    /// are made with the pool that has the device as its spare or cache; on
    /// a device no imported pool of POOLS has so, they are said, and nothing
    /// is made there.
    pub(super) fn aux_note(&mut self, l: &Value, pools: &[Value]) {
        let mut theirs: Vec<String> = Vec::new();
        for p in pools {
            for k in ["spares", "l2cache"] {
                for (n, v) in p
                    .at(&["vdevs", k])
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                {
                    let path = v.get("path").and_then(Value::as_str).unwrap_or(n);
                    theirs.extend(self.names.src_of_path(path));
                }
            }
        }
        let left: Vec<String> = l
            .get("member_devices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|d| !theirs.iter().any(|t| t == d))
            .map(str::to_string)
            .collect();
        if !left.is_empty() {
            self.notes.push(format!(
                "{}: a ZFS hot spare's or cache device's label, of no pool the dump has imported: nothing is made there",
                left.join(", ")
            ));
        }
    }

    /// What `one_of` made of pool NAME's replacing and spare vdevs, said;
    /// the devices it leaves out, or makes a spare not in use, kept for
    /// status, whose close check doesn't look for the pool's label there
    /// (`Built::zfs_set_aside`).
    pub(super) fn aside_notes(&mut self, name: &str, aside: Vec<Aside>) {
        for a in aside {
            let kept = a.kept.clone().unwrap_or_else(|| "?".into());
            let left = a.left.join(", ");
            self.notes.push(if a.kind == "replacing" {
                format!(
                    "ZFS pool {name}: {} was a replace in progress when the dump was made; the pool is made with {kept} in its place, as it is once the replace is done{}",
                    a.vdev,
                    if left.is_empty() {
                        String::new()
                    } else {
                        format!(", and nothing is made on {left}")
                    }
                )
            } else if let Some(g) = &a.gone {
                format!(
                    "ZFS pool {name}: hot spare {kept} stood in for {g} ({}), which was gone when the dump was made; the pool is made with {kept} in its place, as `zpool detach` of the gone device leaves it, and {kept} is no longer a spare{}",
                    a.vdev,
                    if left.is_empty() {
                        String::new()
                    } else {
                        format!("; nothing is made on {left}")
                    }
                )
            } else {
                format!(
                    "ZFS pool {name}: hot spare {} stood in for {kept} ({}) when the dump was made; the pool is made with {kept}, and the spare is its spare again, not in use",
                    if left.is_empty() { "?" } else { left.as_str() },
                    a.vdev
                )
            });
            for d in a.left {
                if !self.zfs_set_aside.contains(&d) {
                    self.zfs_set_aside.push(d);
                }
            }
        }
    }

    /// The devices with a label of pool NAME (P) that aren't among its LEAVES:
    /// `zpool replace` and `zpool detach` leave the old disk its label.  Said,
    /// and close's check doesn't look for the pool there.
    pub(super) fn left_labels(&mut self, name: &str, p: &Value, leaves: &[String]) {
        let Some(l) = self.pool_labels(p) else { return };
        let Some(guid) = guid_text(l.get("pool_guid")) else {
            return;
        };
        // (With something else on it now, it is refused.)
        if label_taken(self.layout, &l).is_some() {
            return;
        }
        let mut left: Vec<String> = Vec::new();
        for d in &self.layout.disks {
            for n in std::iter::once(&d.name).chain(d.parts.iter().map(|p| &p.name)) {
                let c = self
                    .layout
                    .content(n)
                    .filter(|c| c.get_str("type") == Some("zfs_member"));
                let its = c.and_then(|c| guid_text(c.get("pool_guid"))).as_ref() == Some(&guid);
                // (A whole disk of Linux's ZFS has it on its partition.)
                let member = leaves.contains(n) || leaves.contains(&d.name);
                if its && !member && !self.zfs_set_aside.contains(n) {
                    left.push(n.clone());
                }
            }
        }
        if !left.is_empty() {
            self.notes.push(format!(
                "ZFS pool {name}: {} still had its label, but was no longer in it when the dump was made (after `zpool replace` or `zpool detach`, say): nothing is made there",
                left.join(", ")
            ));
            self.zfs_set_aside.extend(left);
        }
    }
}
