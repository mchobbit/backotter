//! A ZFS pool's vdevs as `zpool create` words, the devices that were gone
//! when the dump was made, and the ZFS labels left on devices.

use super::Builder;
use super::names::{Names, s};
use crate::json::Value;
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::report::{Now, pool_device_taken};
use std::cell::RefCell;
use std::collections::BTreeMap;

/// The path of vdev V, named NAME, or the name where it has none.
fn path_of<'a>(name: &'a str, v: &'a Value) -> &'a str {
    v.get_str("path").unwrap_or(name)
}

/// Whether PATH is a GUID alone: so `zpool status`'s text names a missing
/// device (`parse_zpool_status_text`), with no state.
fn is_guid(path: &str) -> bool {
    path.len() >= 10 && path.bytes().all(|b| b.is_ascii_digit())
}

/// The vdevs of V, an object of them by name.
fn kids(v: &Value) -> impl Iterator<Item = (&str, &Value)> {
    let kids = v.as_object().into_iter().flatten();
    kids.map(|(n, v)| (n.as_str(), v))
}

/// The names of LAYOUT's devices where nothing is mapped yet: MAPPING is
/// empty.
fn source_names<'a>(layout: &'a Layout, mapping: &'a Mapping) -> Names<'a> {
    Names {
        layout,
        mapping,
        made: BTreeMap::new(),
        nowhere: RefCell::default(),
    }
}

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
    // autorewritten
    let Some(tops) = tree.as_object() else { return };
    let class: Vec<String> = [class]
        .into_iter()
        .filter(|c| !c.is_empty())
        .map(str::to_string)
        .collect();
    let mut words = runs.pop().unwrap_or_default();
    if !tops.is_empty() {
        words.extend(class.clone());
    }
    let mut found = Found {
        names,
        leaves,
        problems,
        aside,
    };
    let mut after_group = false;
    for (name, v) in tops {
        match v.get_str("vdev_type").unwrap_or("disk") {
            "disk" | "file" | "replacing" | "spare" => {
                if after_group {
                    runs.push(std::mem::replace(&mut words, class.clone()));
                    after_group = false;
                }
                found.device(name, v, &mut words);
            }
            ty @ ("mirror" | "raidz") => {
                after_group = true;
                words.push(match name.split('-').next().unwrap_or(ty) {
                    "raidz" => "raidz1".to_string(),
                    word => word.to_string(),
                });
                let members = v.get("vdevs").into_iter().flat_map(kids);
                members.for_each(|(name, v)| found.device(name, v, &mut words));
            }
            other => found.problems.push(format!(
                "ZFS vdev {name} is {other}; version 1 makes disk, mirror and raidz vdevs only"
            )),
        }
    }
    runs.push(words);
}

/// Where `vdev_words` puts what it finds of a pool's vdevs.
struct Found<'f, 'n> {
    names: &'f Names<'n>,
    leaves: &'f mut Vec<String>,
    problems: &'f mut Vec<String>,
    aside: &'f mut Vec<Aside>,
}

impl Found<'_, '_> {
    /// The word of vdev V, one device's: a disk or a file, or one of a pair's.
    fn device(&mut self, name: &str, v: &Value, words: &mut Vec<String>) {
        match v.get_str("vdev_type") {
            Some(kind @ ("replacing" | "spare")) => self.one_of(name, kind, v, words),
            _ => self.leaf(name, v, words),
        }
    }

    fn leaf(&mut self, name: &str, v: &Value, words: &mut Vec<String>) {
        // autorewritten
        let path = path_of(name, v);
        match self.names.src_of_path(path) {
            // (The device of that name now is another, or empty: never made.)
            Some(_) if vdev_gone(self.names, v, name) => self.problems.push(format!(
                "{VDEV}{path} {GONE}, and the pool can't be made without it"
            )),
            Some(src) => {
                words.push(self.names.node(&src));
                self.leaves.push(src);
            }
            None => self.problems.push(format!("{VDEV}{path}{UNKNOWN}")),
        }
    }

    /// The device of the replacing or spare vdev V that is made (`pick`), and
    /// what is set aside.  A gone device is never made, nor set aside: its old
    /// name may be another device's now.
    fn one_of(&mut self, name: &str, kind: &str, v: &Value, words: &mut Vec<String>) {
        // autorewritten
        let names = self.names;
        let pair: Vec<(&str, &Value)> = v.get("vdevs").into_iter().flat_map(kids).collect();
        let (picked, gone) = pick(names, kind, &pair);
        let Some((made, made_v)) = pair.get(picked) else {
            self.problems
                .push(format!("ZFS vdev {name} has no devices in the dump"));
            return;
        };
        self.leaf(made, made_v, words);
        let kept = names.src_of_path(path_of(made, made_v));
        let mut left: Vec<String> = Vec::new();
        for (i, (n, v)) in pair.iter().enumerate() {
            if i == picked || vdev_gone(names, v, n) {
                continue;
            }
            if let Some(d) = names.src_of_path(path_of(n, v)) {
                if Some(&d) != kept.as_ref() && !left.contains(&d) {
                    left.push(d);
                }
            }
        }
        self.aside.push(Aside {
            vdev: name.to_string(),
            kind: kind.to_string(),
            kept,
            left,
            gone,
        });
    }
}

/// Which of PAIR, the devices of a vdev of KIND, is made; and the path of the
/// one that a spare is made in place of (`Aside::gone`).  Of a replace, the
/// new device (the last that the layout knows), as the pool is once its
/// resilver is done.  Of a spare in use, the device it stands in for (the
/// first), the spare staying the pool's spare (its `spares` list has it);
/// where that one was gone, the spare, as `zpool detach` of the gone device
/// leaves the pool.
fn pick(names: &Names<'_>, kind: &str, pair: &[(&str, &Value)]) -> (usize, Option<String>) {
    // autorewritten
    let usable = |(n, v): &(&str, &Value)| {
        !vdev_gone(names, v, n) && names.src_of_path(path_of(n, v)).is_some()
    };
    if kind == "replacing" {
        let last = pair.len().saturating_sub(1);
        return (pair.iter().rposition(usable).unwrap_or(last), None);
    }
    match pair {
        [(n, v), spares @ ..] if vdev_gone(names, v, n) => match spares.iter().position(usable) {
            Some(i) => (i + 1, Some(path_of(n, v).to_string())),
            None => (0, None),
        },
        _ => (0, None),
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

impl Aside {
    /// What the plan says of it, a vdev of pool POOL.
    fn note(&self, pool: &str) -> String {
        // autorewritten
        let vdev = &self.vdev;
        let kept = self.kept.as_deref().unwrap_or("?");
        let left = self.left.join(", ");
        let nothing_on_left = |lead: &str| {
            if left.is_empty() {
                String::new()
            } else {
                format!("{lead}nothing is made on {left}")
            }
        };
        if self.kind == "replacing" {
            return format!(
                "ZFS pool {pool}: {vdev} was a replace in progress when the dump was made; the pool is made with {kept} in its place, as it is once the replace is done{}",
                nothing_on_left(", and ")
            );
        }
        if let Some(gone) = &self.gone {
            return format!(
                "ZFS pool {pool}: hot spare {kept} stood in for {gone} ({vdev}), which was gone when the dump was made; the pool is made with {kept} in its place, as `zpool detach` of the gone device leaves it, and {kept} is no longer a spare{}",
                nothing_on_left("; ")
            );
        }
        let spare = if left.is_empty() { "?" } else { &left };
        format!(
            "ZFS pool {pool}: hot spare {spare} stood in for {kept} ({vdev}) when the dump was made; the pool is made with {kept}, and the spare is its spare again, not in use"
        )
    }
}

/// Whether vdev V (`zpool status -j`) was gone when the dump was made: its
/// `not_present`, or a path the layout doesn't know on a vdev that wasn't
/// open.  Its path is the one it had; another device may have that name now.
fn vdev_gone(names: &Names<'_>, v: &Value, name: &str) -> bool {
    // autorewritten
    let flagged = match v.get("not_present") {
        Some(Value::Str(t)) => t != "0" && !t.is_empty(),
        Some(Value::Bool(flag)) => *flag,
        Some(n) => n.as_u64().is_some_and(|n| n != 0),
        None => false,
    };
    let path = path_of(name, v);
    let closed = || {
        let state = v.get_str("state");
        is_guid(path) || matches!(state, Some("CANT_OPEN" | "UNAVAIL" | "REMOVED" | "FAULTED"))
    };
    flagged || (names.src_of_path(path).is_none() && closed())
}

/// The imported pool P without the devices that were gone when the dump was
/// made (`vdev_gone`), or that hold nothing now (wiped since: their disk needs
/// no target), where the pool is whole without them, and what to say of each:
/// a cache device or hot spare, which holds nothing another device doesn't,
/// and all but one of a mirror's.  A disk that died is the usual reason for a
/// restore, and none to refuse it.  Not a raidz's, which `zpool create` makes
/// only with all of its devices.
pub(super) fn without_gone(names: &Names<'_>, p: &Value) -> (Value, Vec<String>) {
    // autorewritten
    let mut made = p.clone();
    let mut said = Vec::new();
    let of = PoolOf {
        names,
        name: s(p, "name").unwrap_or_default(),
        guid: imported_guid(p),
    };
    // (`leaf` refuses one that is left, and `one_of` makes the other of a pair.)
    of.mark_gone(&mut made, &["vdevs", "vdevs"]);
    of.mark_gone(&mut made, &["vdevs", "logs"]);
    for (key, word, class) in [
        ("l2cache", "cache device", "cache"),
        ("spares", "hot spare", "spare"),
    ] {
        if let Some(Value::Obj(kids)) = made.at_mut(&["vdevs", key]) {
            said.extend(of.without_gone_helpers(kids, word, class));
        }
    }
    if let Some(Value::Obj(root)) = made.at_mut(&["vdevs", "vdevs"]) {
        if let Some(Value::Obj(tops)) = root.first_mut().and_then(|(_, r)| r.get_mut("vdevs")) {
            said.extend(of.without_gone_mirrored(tops));
        }
    }
    if let Some(Value::Obj(tops)) = made.at_mut(&["vdevs", "logs"]) {
        said.extend(of.without_gone_mirrored(tops));
    }
    (made, said)
}

/// An imported pool, as `without_gone` asks of its devices.
struct PoolOf<'p, 'n> {
    names: &'p Names<'n>,
    name: String,
    guid: Option<String>,
}

impl PoolOf<'_, '_> {
    /// Whether vdev V, one device, was gone or holds nothing of the pool now.
    fn is_gone(&self, name: &str, v: &Value) -> bool {
        // autorewritten
        if v.get("vdevs").is_some() {
            return false;
        }
        let layout = self.names.layout;
        let src = self.names.src_of_path(path_of(name, v));
        let empty = |src: &String| layout.disk(src).is_some_and(|d| !d.used);
        if vdev_gone(self.names, v, name) || src.as_ref().is_some_and(empty) {
            return true;
        }
        // One that wasn't in use: its name may be another device's since, so
        // it is the pool's only where the pool's label is on it.
        let in_use = matches!(
            v.get_str("state"),
            None | Some("ONLINE" | "DEGRADED" | "AVAIL" | "INUSE")
        );
        let guid = self.guid.as_deref();
        !in_use && !src.is_some_and(|src| has_label(layout, &src, &self.name, guid))
    }

    /// Marks those that are gone among V's vdevs at PATH and under them.
    fn mark_gone(&self, v: &mut Value, path: &[&str]) {
        // autorewritten
        let Some(Value::Obj(kids)) = v.at_mut(path) else {
            return;
        };
        for (name, v) in kids {
            if self.is_gone(name, v) {
                v.put("not_present", 1u64);
            }
            self.mark_gone(v, &["vdevs"]);
        }
    }

    /// Takes those that are gone out of KIDS, the pool's cache devices or hot
    /// spares (WORD; CLASS to `zpool add`), and says so.
    fn without_gone_helpers(
        &self,
        kids: &mut Vec<(String, Value)>,
        word: &str,
        class: &str,
    ) -> Vec<String> {
        // autorewritten
        let (mut gone, mut unproven) = (Vec::new(), Vec::new());
        kids.retain(|(name, v)| {
            if !self.is_gone(name, v) {
                return true;
            }
            let list = if self.has_a_label(name, v) {
                &mut unproven
            } else {
                &mut gone
            };
            list.push(path_of(name, v).to_string());
            false
        });
        let pool = &self.name;
        let not_proven =
            "was not in use when the dump was made and is not proven to be this pool's";
        [(gone, GONE), (unproven, not_proven)]
            .into_iter()
            .filter(|(paths, _)| !paths.is_empty())
            .map(|(paths, was)| format!("ZFS pool {pool}: its {word} {} {was}, and held none of the pool's files: a restore makes the pool without it.  To give the pool another: zpool add {pool} {class} DEVICE", paths.join(", ")))
            .collect()
    }

    /// Whether some pool's label is on the device of vdev V: a cache device's
    /// or spare's may have no pool's name.
    fn has_a_label(&self, name: &str, v: &Value) -> bool {
        !vdev_gone(self.names, v, name)
            && self
                .names
                .src_of_path(path_of(name, v))
                .and_then(|d| self.names.layout.content(&d))
                .is_some_and(|c| c.get_str("type") == Some("zfs_member"))
    }

    /// Takes the devices that are gone out of the mirrors among TOPS that have
    /// another, and says so.
    fn without_gone_mirrored(&self, tops: &mut Vec<(String, Value)>) -> Vec<String> {
        // autorewritten
        let mut said = Vec::new();
        for (name, v) in tops {
            if v.get_str("vdev_type") != Some("mirror") {
                continue;
            }
            let Some(Value::Obj(kids)) = v.get_mut("vdevs") else {
                continue;
            };
            let gone: Vec<String> = kids
                .iter()
                .filter(|(n, v)| self.is_gone(n, v))
                .map(|(n, v)| path_of(n, v).to_string())
                .collect();
            if gone.is_empty() || gone.len() == kids.len() {
                continue;
            }
            kids.retain(|(n, v)| !self.is_gone(n, v));
            let (first, one) = kids[0].clone();
            let alone = kids.len() == 1;
            let (loud, now) = if alone {
                ("WARNING: ", "one disk, not a mirror")
            } else {
                ("", "a mirror of those left")
            };
            let pool = &self.name;
            said.push(format!("{loud}ZFS pool {pool}: {} of its {name} was gone or empty when the dump was made: a restore makes {name} without it, {now}.  To add a disk to it after a restore: zpool attach {pool} {} DEVICE", gone.join(", "), path_of(&first, &one)));
            if alone {
                (*name, *v) = (first, one);
            }
        }
        said
    }
}

/// Whether PROBLEM is `leaf`'s with a device of pool P that has vanished: that
/// the layout doesn't know, and that the pool didn't use (by its state, or it
/// is named by its GUID alone).  One in use that the dump left out has other
/// words (`unbacked`, `rawvol`).
pub(crate) fn vanished(p: &Value, problem: &str) -> bool {
    // autorewritten
    fn any(v: &Value, name: &str, of: &dyn Fn(&str) -> bool) -> bool {
        let path = path_of(name, v);
        let closed = matches!(
            v.get_str("state"),
            Some("CANT_OPEN" | "UNAVAIL" | "REMOVED" | "FAULTED" | "OFFLINE")
        );
        let unused = is_guid(path) || closed || v.get("not_present").is_some();
        let mut below = v.get("vdevs").into_iter().flat_map(kids);
        (unused && of(path)) || below.any(|(n, k)| any(k, n, of))
    }
    let of = |path: &str| problem.contains(&format!("{VDEV}{path}{UNKNOWN}"));
    ["vdevs", "logs", "l2cache", "spares"]
        .iter()
        .filter_map(|k| p.at(&["vdevs", k]))
        .flat_map(kids)
        .any(|(n, v)| any(v, n, &of))
}

/// Whether device SRC of layout L, or what GELI on it holds, has a label of
/// the pool POOL (GUID, where the dump has it).
fn has_label(l: &Layout, src: &str, pool: &str, guid: Option<&str>) -> bool {
    // autoreviewed: original kept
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
    // autorewritten
    let mapping = Mapping::default();
    let names = source_names(layout, &mapping);
    let (p, _) = &without_gone(&names, p);
    let root = p.at(&["vdevs", "vdevs"]).and_then(Value::as_object);
    let tops = root
        .and_then(|o| o.first())
        .and_then(|(_, r)| r.get("vdevs"));
    let more = ["logs", "l2cache", "spares", "special", "dedup"].map(|k| p.at(&["vdevs", k]));
    let mut problems = vec![];
    for tree in tops.into_iter().chain(more.into_iter().flatten()) {
        let (runs, leaves, aside) = (&mut vec![], &mut vec![], &mut vec![]);
        vdev_words(&names, tree, "", runs, leaves, &mut problems, aside);
    }
    problems.extend(unmade_classes(p.get_str("name").unwrap_or_default(), p));
    problems
}

/// What a restore of LAYOUT makes the imported pool P without (`without_gone`).
pub(crate) fn made_without(layout: &Layout, p: &Value) -> Vec<String> {
    let mapping = Mapping::default();
    let (_, said) = without_gone(&source_names(layout, &mapping), p);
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
    let text = match g? {
        Value::Str(t) => t.clone(),
        n => n.as_u64()?.to_string(),
    };
    Some(text).filter(|t| crate::sys::is_pool_id(t))
}

/// An imported pool's own GUID (`zpool get`'s guid), where the dump has it.
pub(crate) fn imported_guid(p: &Value) -> Option<String> {
    guid_text(p.at(&["properties", "guid"]))
}

/// Whether label record L (`pools_from_labels`) is a hot spare's or a cache
/// device's: `OpenZFS`'s `vdev_aux_label_generate` gives them no pool name
/// or GUID, only their own, and the state spare (3) or l2cache (4).  They
/// are a pool's `spares` and `l2cache` vdevs, not a pool (audit zfs-6).
pub(crate) fn aux_label(l: &Value) -> bool {
    l.get_str("name").is_none_or(str::is_empty)
        && guid_text(l.get("pool_guid")).is_none()
        && matches!(l.get_u64("state"), Some(3 | 4))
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
    // autorewritten
    if aux_label(l) {
        return LabelPool::Aux;
    }
    let name = l.get_str("name").unwrap_or_default();
    let named = |q: &Value| q.get_str("name") == Some(name);
    let guid = guid_text(l.get("pool_guid"));
    let is = |q: &Value| match (&guid, imported_guid(q)) {
        (Some(g), Some(its)) => *g == its,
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
    // autorewritten
    let mapping = Mapping::default();
    let names = source_names(layout, &mapping);
    let (mut known, mut unknown) = (Vec::new(), Vec::new());
    let classes = p.get("vdevs").into_iter().flat_map(kids);
    let mut todo: Vec<(&str, &Value)> = classes.flat_map(|(_, c)| kids(c)).collect();
    while let Some((name, v)) = todo.pop() {
        if let Some(below) = v.get("vdevs") {
            todo.extend(kids(below));
            continue;
        }
        let device = matches!(v.get_str("vdev_type"), None | Some("disk" | "file"));
        if !device || vdev_gone(&names, v, name) {
            continue;
        }
        let path = path_of(name, v);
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
    // autorewritten
    let pools = layout.arr(&["storage", "zfs", "tools", "imported_pools"]);
    if crate::load::rawvol::pool_in_raw_volumes(layout.arr(&["storage", "dm_devices"]), l) {
        return None;
    }
    let kind = label_pool(l, pools);
    let on: Vec<String> = l
        .arr_at(&["member_devices"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let skip = match kind {
        LabelPool::NotImported => Vec::new(),
        _ => accounted_for(layout, pools, &kind, &on)?,
    };
    let (dev, now) = pool_device_taken(&layout.v, &on, &skip)?;
    let name = l.get_str("name").unwrap_or_default();
    Some(Taken {
        why: taken_why(&kind, name, &dev, &now),
        todo: taken_todo(&kind, &dev, &now),
        dev,
    })
}

/// The devices that `label_taken` has nothing to say of, for a label record
/// of KIND on the devices ON: those that the imported POOLS have now, and,
/// among ON, those that load makes as what they are.  None where a pool has a
/// device that the layout doesn't know, which may be any of them.
fn accounted_for(
    layout: &Layout,
    pools: &[Value],
    kind: &LabelPool<'_>,
    on: &[String],
) -> Option<Vec<String>> {
    // autorewritten
    let namesake = matches!(kind, LabelPool::Namesake(_));
    let parts = |d: &str| {
        layout
            .device(d)
            .map_or(&[][..], |d| d.arr_at(&["partitions"]))
    };
    let mut skip = Vec::new();
    for q in pools {
        let (known, unknown) = pool_devices(layout, q);
        if !unknown.is_empty() && !namesake {
            return None;
        }
        skip.extend(known);
    }
    let of_whole: Vec<String> = skip
        .iter()
        .flat_map(|d| parts(d))
        .filter_map(|p| s(p, "name"))
        .collect();
    skip.extend(of_whole);
    let made = |d: &&String| {
        let content = layout.content(d);
        let zfs = content.is_some_and(|c| c.get_str("type") == Some("zfs_member"));
        let there = layout.device(d).is_some() || !namesake;
        there && (!zfs || !parts(d).is_empty())
    };
    skip.extend(on.iter().filter(made).cloned());
    Some(skip)
}

/// `Taken::why`: DEV has labels of KIND, of a pool NAME, and is NOW something
/// else's.
fn taken_why(kind: &LabelPool<'_>, name: &str, dev: &str, now: &Now) -> String {
    // autorewritten
    let holds = match now {
        Now::InUse(used) => format!("is in use ({used})"),
        Now::Has(other) => format!("has the signature of {other} too"),
        Now::Gone => "isn't among the dump's devices".to_string(),
    };
    match kind {
        LabelPool::NotImported => format!(
            "{}; {dev}, which has its labels, {holds}",
            not_imported(name)
        ),
        LabelPool::Namesake(_) => format!(
            "{dev} has the labels of a ZFS pool {name} that wasn't imported when the dump was made (the imported {name} is another), and {holds}"
        ),
        LabelPool::Imported => format!(
            "{dev} has the labels of ZFS pool {name}, which was imported without it when the dump was made, and {holds}"
        ),
        LabelPool::Aux => format!(
            "{dev} has the label of a ZFS pool's spare or cache device, but is none of an imported pool, and {holds}"
        ),
    }
}

/// `Taken::todo`, as `taken_why`.
fn taken_todo(kind: &LabelPool<'_>, dev: &str, now: &Now) -> String {
    // autorewritten
    let anew = format!(
        "save what {dev} holds, clear those labels (`zpool labelclear -f /dev/{dev}`) and make {dev} anew"
    );
    let importable = matches!(kind, LabelPool::NotImported | LabelPool::Namesake(_));
    match now {
        Now::Gone => format!("find out what {dev} is"),
        Now::Has(t) if t == "linux_raid_member" => {
            format!("start the array that {dev} is a member of")
        }
        Now::InUse(_) if importable => {
            format!("don't import that pool, which would destroy what {dev} holds now: {anew}")
        }
        Now::Has(_) if importable => format!(
            "make sure which of the two {dev} holds; if it is that pool, import it; if not, don't, which would destroy what {dev} holds: {anew}"
        ),
        _ => anew,
    }
}

impl Builder<'_> {
    /// The `pools_from_labels` record of imported pool P: the one of P's own
    /// GUID (`properties.guid`), as a stale exported pool (an earlier
    /// install's rpool on another disk) may have the same name and sort
    /// first (audit zfs-3, `fit::one_pool`); by name where the dump has no
    /// GUID for P.
    pub(super) fn pool_labels(&self, p: &Value) -> Option<Value> {
        // autorewritten
        let labels = self.layout.arr(&["storage", "zfs", "pools_from_labels"]);
        let found = match imported_guid(p) {
            Some(g) => labels
                .iter()
                .find(|l| guid_text(l.get("pool_guid")).as_ref() == Some(&g)),
            None => {
                let name = p.get_str("name")?;
                labels.iter().find(|l| l.get_str("name") == Some(name))
            }
        };
        found.cloned()
    }

    /// A hot spare's or cache device's labels (`aux_label`, label record L)
    /// are made with the pool that has the device as its spare or cache; on
    /// a device no imported pool of POOLS has so, they are said, and nothing
    /// is made there.
    pub(super) fn aux_note(&mut self, l: &Value, pools: &[Value]) {
        // autorewritten
        let theirs: Vec<String> = pools
            .iter()
            .flat_map(|p| ["spares", "l2cache"].map(|k| p.at(&["vdevs", k])))
            .flatten()
            .flat_map(kids)
            .filter_map(|(n, v)| self.names.src_of_path(path_of(n, v)))
            .collect();
        let left: Vec<&str> = l
            .arr_at(&["member_devices"])
            .iter()
            .filter_map(Value::as_str)
            .filter(|d| !theirs.iter().any(|t| t == d))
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
            self.notes.push(a.note(name));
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
        // autorewritten
        let Some(l) = self.pool_labels(p) else { return };
        let Some(guid) = guid_text(l.get("pool_guid")) else {
            return;
        };
        // (With something else on it now, it is refused.)
        if label_taken(self.layout, &l).is_some() {
            return;
        }
        let has_its_label = |dev: &str| {
            self.layout.content(dev).is_some_and(|c| {
                c.get_str("type") == Some("zfs_member")
                    && guid_text(c.get("pool_guid")).as_ref() == Some(&guid)
            })
        };
        let mut left: Vec<String> = Vec::new();
        for d in &self.layout.disks {
            // (A whole disk of Linux's ZFS has it on its partition.)
            if leaves.contains(&d.name) {
                continue;
            }
            let devices = std::iter::once(&d.name).chain(d.parts.iter().map(|p| &p.name));
            let old = devices
                .filter(|n| !leaves.contains(n) && !self.zfs_set_aside.contains(n))
                .filter(|n| has_its_label(n));
            left.extend(old.cloned());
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
