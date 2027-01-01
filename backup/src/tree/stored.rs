//! The layout a backup keeps in its system.json (docs/design/bko-backup.md,
//! "system.json"): the dump, with a list of what isn't in the backup, and
//! with what setup left out as if nothing had it mounted or open.
//!
//! Something may have, during a run: a file manager mounts the Windows
//! partition, somebody opens an old LUKS container.  The dump then has it
//! among its backup sources, though the backup doesn't (`drop_left_out`), and
//! load would take what it held for restored.  The rescue stick's load may be
//! older than this tool, so the layout itself must be right.

use super::coverage::{self, Dev, Out};
use super::sources::{LabelPool, labels_taken, pool_of};
use super::{Setup, blank, restorable};
use crate::config::LeftOutId;
use bko_holt::json::Value;
use bko_holt::load;
use bko_holt::report::warns_of_unimported_pool;
use std::collections::BTreeSet;

const SOURCES: &[&str] = &["storage", "backup_sources"];
const SWAPS: &[&str] = &["storage", "swaps"];
const GROUPS: &[&str] = &["storage", "lvm", "volume_groups"];
const LABELS: &[&str] = &["storage", "zfs", "pools_from_labels"];
const POOLS: &[&str] = &["storage", "zfs", "tools", "imported_pools"];
const DATASETS: &[&str] = &["storage", "zfs", "tools", "datasets"];
const BTRFS: &[&str] = &["storage", "btrfs"];
const HEADERS: &[&str] = &["storage", "luks_headers"];

/// The lists of `storage` whose entries are devices.
const DEVICES: [&str; 5] = [
    "disks",
    "md_arrays",
    "dm_devices",
    "loop_devices",
    "other_devices",
];

/// What has other things in it: load would make it again, or look for them.
const CONTAINERS: &[&str] = &[
    "crypto_LUKS",
    "linux_raid_member",
    "LVM2_member",
    "zfs_member",
];

/// Takes the entries that are OUT from V's list AT.
fn drop_from(v: &mut Value, at: &[&str], out: &dyn Fn(&Value) -> bool) {
    if let Some(list) = v.at_mut(at).and_then(Value::as_array_mut) {
        list.retain(|x| !out(x));
    }
}

/// The entries of V's list AT, none where it has no such list.
fn each<'a>(v: &'a mut Value, at: &[&str]) -> std::slice::IterMut<'a, Value> {
    let list = v.at_mut(at).and_then(Value::as_array_mut);
    list.map(|l| l.iter_mut()).unwrap_or_default()
}

/// LAYOUT, a dump, as a backup made under SETUP keeps it (without the list
/// `blank::marked` gave it).
///
/// `storage.left_out` lists what isn't in the backup (`not_in_backup`): where
/// there is something, load asks before it erases a disk (`load/left_out.rs`).
/// An empty list says that nothing is missing (`load/zfslost.rs`).
/// What is only there while something left out is open (a mapping, an array,
/// a volume, an imported pool) isn't in the layout, as it wasn't when setup
/// dumped.  What stays of it is marked `left_out`, and so is what
/// `coverage::unnamed` names: load has no other note or question about it.  A
/// file system stays in `content` too: load makes it anew, empty, for the line
/// fstab may have for it.  What load would refuse, or look for more in, is in
/// the mark alone.  `storage.topology`, a text for people, stays the dump's.
pub fn stored(layout: &Value, setup: &Setup<'_>) -> Value {
    // autorewritten
    let devs = coverage::devices(layout);
    let out = Out::of(layout, &devs, setup);
    let cut = Cut::of(&devs, &out);
    let mut l = layout.clone();
    if let Value::Obj(top) = &mut l {
        top.retain(|(k, _)| k != blank::MARK);
    }
    let list = not_in_backup(layout, &devs, &out, setup);
    if let Some(storage) = l.get_mut("storage") {
        storage.put("left_out", list);
    }
    // `/` stays in the tree whatever the config says (`drop_left_out`).
    let root_left = |s: &Value| s.get_str("path") == Some("/") && cut.left_mount(s);
    if layout.arr_at(SOURCES).iter().any(root_left) {
        return l;
    }
    cut.uses(&mut l);
    cut.devices(&mut l);
    cut.lvm(&mut l);
    cut.zfs(&mut l);
    cut.btrfs(&mut l);
    // (The dump names firmware RAID in one.)
    drop_from(&mut l, &["warnings"], &|w| {
        cut.is_gone(w.as_str().and_then(|w| w.split(' ').next()))
    });
    let mut l = without_refused(l, &out);
    cut.warnings(&mut l, layout);
    l
}

/// Takes what setup left out from a layout, a part of it at a time.
struct Cut<'a> {
    devs: &'a [Dev],
    out: &'a Out<'a>,
    /// Those of `out.devices` that are only there while something else left
    /// out is open.  The others stay, marked.
    gone: BTreeSet<&'a str>,
}

impl<'a> Cut<'a> {
    fn of(devs: &'a [Dev], out: &'a Out<'a>) -> Self {
        let gone = devs.iter().filter(|d| out.gone(d));
        let gone = gone.map(|d| d.name.as_str()).collect();
        Cut { devs, out, gone }
    }

    /// Whether device NAME is left out, gone or not.
    fn is_left(&self, name: Option<&str>) -> bool {
        name.is_some_and(|n| self.out.devices.contains(n))
    }

    /// Whether device NAME is only there while something left out is open.
    fn is_gone(&self, name: Option<&str>) -> bool {
        name.is_some_and(|n| self.gone.contains(n))
    }

    /// Whether M, a mount or a backup source, is of something left out.
    fn left_mount(&self, m: &Value) -> bool {
        let hinted = m.str_at(&["mount", "device"]);
        let dev = m.get_str("device").or(hinted);
        self.out
            .mount(m.get_str("fstype"), m.get_str("source"), dev)
    }

    /// Whether P, a pool by its labels, is left out: another may have its
    /// name, on other devices.
    fn left_pool(&self, p: &Value) -> bool {
        let on = p.arr_at(&["member_devices"]);
        let has = |dev: &String| on.iter().any(|d| d.as_str() == Some(dev));
        let same = |q: &LabelPool| p.get_str("name") == Some(&q.name) && q.on.iter().all(has);
        self.out.labels.iter().any(same)
    }

    /// What the system does with it, and its LUKS headers, which the snapshot
    /// hasn't then.
    fn uses(&self, l: &mut Value) {
        // autorewritten
        for at in [SOURCES, &["storage", "mounts"]] {
            drop_from(l, at, &|m| self.left_mount(m));
        }
        for at in [SWAPS, HEADERS] {
            drop_from(l, at, &|x| self.is_left(x.get_str("device")));
        }
        // (One that nothing mounts stays, as setup saw it.)
        drop_from(l, &["boot", "esps"], &|e| {
            self.is_left(e.get_str("device")) && e.get_str("mounted_at").is_some()
        });
        drop_from(l, &["storage", "xfs_external_logs"], &|x| {
            self.is_gone(x.get_str("filesystem_device"))
        });
        // (The line stays: it is in the file all the same.)
        for at in [
            &["storage", "fstab"][..],
            &["storage", "crypttab"],
            &["storage", "dmcrypt", "entries"],
        ] {
            for line in each(l, at) {
                if self.is_gone(line.get_str("resolves_to")) {
                    line.put("resolves_to", Value::Null);
                }
            }
        }
    }

    /// The devices, and the partitions of those that stay.
    fn devices(&self, l: &mut Value) {
        for at in DEVICES.map(|k| ["storage", k]) {
            drop_from(l, &at, &|d| self.is_gone(d.get_str("name")));
            for d in each(l, &at) {
                self.shut(d);
                each(d, &["partitions"]).for_each(|p| self.shut(p));
            }
        }
    }

    /// Device D as if nothing left out were open on it; if it isn't in the
    /// backup itself, marked and as if nothing had it mounted.
    fn shut(&self, d: &mut Value) {
        // autorewritten
        let is = |x: &&Dev| d.get_str("name") == Some(&x.name);
        let Some(dev) = self.devs.iter().find(is) else {
            return;
        };
        drop_from(d, &["holders"], &|h| self.is_gone(h.as_str()));
        let left = self.is_left(Some(&dev.name));
        if !left && !coverage::unnamed(dev, self.devs) {
            return;
        }
        d.put("left_out", true);
        // (Firmware RAID's, on each of its disks: load stops at a table
        // without partitions.)
        if d.arr_at(&["partitions"]).is_empty() && d.get("partition_table").is_some() {
            d.put("partition_table", Value::Null);
        }
        if !left {
            return;
        }
        drop_from(d, &["mounted_at"], &|_| true);
        let ty = dev.fstype.as_deref();
        if ty.is_some_and(|t| CONTAINERS.contains(&t))
            || coverage::raid_member(&dev.name, self.devs)
        {
            hide(d);
        }
    }

    /// A volume group goes with its physical volumes, once all of them that
    /// the dump found are left out.
    fn lvm(&self, l: &mut Value) {
        drop_from(l, GROUPS, &|g| {
            let pvs = g.arr_at(&["physical_volumes"]).iter();
            let mut on = pvs.filter_map(|p| p.get_str("device")).peekable();
            on.peek().is_some() && on.all(|d| self.is_left(Some(d)))
        });
    }

    /// A pool goes with its datasets; a left-out dataset of one that stays is
    /// as if nothing had it mounted.
    fn zfs(&self, l: &mut Value) {
        // autorewritten
        let pools = &self.out.pools;
        drop_from(l, LABELS, &|p| self.left_pool(p));
        for at in [POOLS, DATASETS] {
            drop_from(l, at, &|x| {
                x.get_str("name")
                    .is_some_and(|n| pools.contains(pool_of(n)))
            });
        }
        if let Some(Value::Obj(cache)) = l.at_mut(&["storage", "zfs", "zpool_cache"]) {
            cache.retain(|(name, _)| !pools.contains(name));
        }
        for d in each(l, DATASETS) {
            let left = d.get_str("name").is_some_and(|n| self.out.dataset(n));
            if left && d.get_str("mounted") == Some("yes") {
                d.put("mounted", "no");
            }
        }
    }

    /// A btrfs goes with any device of it that is gone, and is as if nothing
    /// had it mounted with any that is left out.
    fn btrfs(&self, l: &mut Value) {
        let on = |f: &Value, is: &dyn Fn(Option<&str>) -> bool| {
            f.arr_at(&["devices"]).iter().any(|d| is(d.as_str()))
        };
        drop_from(l, BTRFS, &|f| on(f, &|d| self.is_gone(d)));
        each(l, BTRFS)
            .filter(|f| on(f, &|d| self.is_left(d)))
            .for_each(unmounted);
    }

    /// What the dump, LAYOUT, warned of and said load refuses, and no longer
    /// holds of L, what is kept of it.
    fn warnings(&self, l: &mut Value, layout: &Value) {
        // autorewritten
        // Load doesn't refuse the layout any more for what isn't in it.
        let still = load::refusals_warned(l);
        let mut over = load::refusals_warned(layout);
        over.retain(|w| !still.iter().any(|s| same_fault(s, w)));
        // (By LAYOUT's labels: L has none of these pools any more.)
        let labels = layout.arr_at(LABELS).iter();
        let pools: Vec<&Value> = labels.filter(|p| self.left_pool(p)).collect();
        let taken = labels_taken(layout).into_iter().flatten();
        let taken = taken.filter(|t| self.is_left(Some(&t.dev)));
        let taken: Vec<String> = taken.map(|t| format!("ZFS: {}", t.why)).collect();
        let is_over = |w: &str| {
            over.iter().any(|o| o == w)
                || pools.iter().any(|p| warns_of_unimported_pool(w, p))
                || taken.iter().any(|t| w.starts_with(t))
        };
        drop_from(l, &["warnings"], &|w| w.as_str().is_some_and(is_over));
        drop_from(l, &["restore_refused"], &|r| {
            r.get_str("text").is_some_and(is_over)
        });
    }
}

/// Whether the dump's warnings A and B say the same of a layout that load
/// refuses.  What they give as ways out of it can be another once something is
/// left out: the volume group that held the system's /usr can be done without.
fn same_fault(a: &str, b: &str) -> bool {
    let what = |w: &str| {
        w.split(": bko-holt load refuses")
            .next()
            .map(str::to_string)
    };
    a == b || what(a) == what(b)
}

/// What isn't in the backup, in words: what setup left out, by its device
/// where the dump has it (not on a disk that isn't recorded), and what every
/// run only says, as setup has no question for it.
fn not_in_backup(layout: &Value, devs: &[Dev], out: &Out<'_>, setup: &Setup<'_>) -> Vec<String> {
    // autorewritten
    let mut list = Vec::new();
    for l in setup.left_out {
        let named = devs.iter().filter(|d| setup.naming(d).any(|x| x == l));
        let named: Vec<&Dev> = named.collect();
        if named.is_empty() || matches!(l.id, LeftOutId::Pool { .. }) {
            list.push(l.path.clone().unwrap_or_else(|| l.shown()));
        } else {
            // (Not what the system has since been given.)
            let left = named.iter().filter(|d| out.devices.contains(&d.name));
            list.extend(left.map(|d| coverage::shown(d)));
        }
    }
    let unnamed = |d: &&Dev| coverage::unnamed(d, devs) && !out.gone(d);
    list.extend(devs.iter().filter(unnamed).map(coverage::shown));
    let mut datasets = coverage::only_said(layout, devs);
    datasets.retain(|n| !out.dataset(n));
    list.extend(datasets.iter().map(|n| format!("ZFS dataset {n}")));
    list
}

/// L, without the content of each device of OUT that load refuses to make
/// (HFS+, an XFS with a realtime section): it is in the mark alone.
fn without_refused(mut l: Value, out: &Out<'_>) -> Value {
    // autorewritten
    // (Each count is a whole plan of load.)
    let mut refused = restorable::refusals(&l);
    for name in &out.devices {
        if refused == 0 {
            break;
        }
        let is = |d: &Value| d.get_str("name") == Some(name);
        let mut without = l.clone();
        for at in DEVICES.map(|k| ["storage", k]) {
            for d in each(&mut without, &at) {
                if is(d) {
                    hide(d);
                }
                each(d, &["partitions"]).filter(|p| is(p)).for_each(hide);
            }
        }
        let fewer = restorable::refusals(&without);
        if fewer < refused {
            (l, refused) = (without, fewer);
        }
    }
    l
}

/// Leaves what D, which is marked, holds to its mark: a bug report knows by it
/// which UUID to hide in the list.
fn hide(d: &mut Value) {
    if let Some(content) = d.get_mut("content").filter(|c| !c.is_null()) {
        let held = std::mem::replace(content, Value::Null);
        d.put("left_out", held);
    }
}

/// F, a btrfs of `storage.btrfs`, as the dump has one nothing mounts.
fn unmounted(f: &mut Value) {
    // autorewritten
    let Value::Obj(keys) = f else {
        return;
    };
    for (key, v) in keys {
        match key.as_str() {
            "uuid" | "label" | "devices" => {}
            "mounted" => *v = false.into(),
            "mounted_subvolumes" => *v = Value::Arr(Vec::new()),
            _ => *v = Value::Null,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{add, corpus, leave_all_out, part};
    use super::super::{plan, plan_restorable, uncovered};
    use super::*;
    use crate::config::{LeftOut, LeftOutId};
    use bko_holt::json::parse;
    use bko_holt::load::codes::ProblemCode;
    use bko_holt::load::layout::Layout;
    use bko_holt::load::plan::check;
    use bko_holt::load::{Parsed, parse_args};
    use bko_holt::sys::{FakeRunner, Sys};
    use bko_holt::testutil::Tree;

    const DATA: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
    const PARTS: &[&str] = &["storage", "disks", "0", "partitions"];
    const DISKS: &[&str] = &["storage", "disks"];
    const MD: &[&str] = &["storage", "md_arrays"];
    const DM: &[&str] = &["storage", "dm_devices"];
    const LOOPS: &[&str] = &["storage", "loop_devices"];
    const OTHERS: &[&str] = &["storage", "other_devices"];
    const MOUNTS: &[&str] = &["storage", "mounts"];
    const XFS_LOGS: &[&str] = &["storage", "xfs_external_logs"];
    const FSTAB: &[&str] = &["storage", "fstab"];
    const CRYPTTAB: &[&str] = &["storage", "crypttab"];
    const DMCRYPT: &[&str] = &["storage", "dmcrypt", "entries"];
    const LEFT_OUT: &[&str] = &["storage", "left_out"];
    const ESPS: &[&str] = &["boot", "esps"];
    const WARNINGS: &[&str] = &["warnings"];

    const NONE: Setup<'static> = Setup {
        left_out: &[],
        target_uuid: None,
    };

    /// What setup writes for IDS, none of them mounted then.
    fn left(ids: impl IntoIterator<Item = LeftOutId>) -> Vec<LeftOut> {
        ids.into_iter()
            .map(|id| LeftOut { id, path: None })
            .collect()
    }

    /// The setup that left out what `left_out` lists.
    fn of(left_out: &[LeftOut]) -> Setup<'_> {
        Setup { left_out, ..NONE }
    }

    fn uuid(u: &str) -> LeftOutId {
        LeftOutId::Uuid(u.into())
    }

    /// The strings of LIST.
    fn texts(list: &[Value]) -> Vec<String> {
        let texts = list.iter().filter_map(Value::as_str);
        texts.map(str::to_string).collect()
    }

    /// L's device or partition NAME.
    fn device<'a>(l: &'a Value, name: &str) -> &'a Value {
        let mut all = coverage::each(l).into_iter().map(|(d, _)| d);
        all.find(|d| d.get_str("name") == Some(name)).unwrap()
    }

    // The entries the dump writes, as text.

    /// One thing the dump writes: the list it is in, and its entry.
    type Item = (&'static [&'static str], String);

    /// Debian's layout with ITEMS too; its zpool.cache names POOLS.
    fn with(items: &[Item], pools: &[&str]) -> Value {
        // autorewritten
        let mut l = corpus("debian13-4kn");
        let zfs = l.at_mut(&["storage", "zfs"]).unwrap();
        let tools = r#"{"imported_pools": [], "datasets": []}"#;
        zfs.put("tools", parse(tools).unwrap());
        let cache = pools.iter().map(|p| (String::from(*p), Value::Obj(vec![])));
        zfs.put("zpool_cache", Value::Obj(cache.collect()));
        let storage = l.at_mut(&["storage"]).unwrap();
        storage.put("luks_headers", Value::Arr(Vec::new()));
        for (at, item) in items {
            add(&mut l, at, &format!("[{item}]"));
        }
        l
    }

    fn holds(ty: &str, usage: &str, uuid: &str) -> String {
        format!(r#"{{"type": "{ty}", "usage": "{usage}", "uuid": "{uuid}"}}"#)
    }

    fn fs(ty: &str, uuid: &str) -> String {
        holds(ty, "filesystem", uuid)
    }

    fn luks(uuid: &str) -> String {
        holds("crypto_LUKS", "crypto", uuid)
    }

    fn pv(uuid: &str) -> String {
        holds("LVM2_member", "raid", uuid)
    }

    fn md_member(uuid: &str) -> String {
        holds("linux_raid_member", "raid", uuid)
    }

    fn vdev(guid: &str) -> String {
        fs("zfs_member", guid)
    }

    /// The first disk's partition N, holding CONTENT, open as HOLDERS.
    fn data(n: u32, content: &str, holders: &str) -> Item {
        (PARTS, part(n, DATA, content, holders))
    }

    /// A whole disk, device-mapper device, md array or ZFS volume on SLAVES,
    /// holding CONTENT, open as HOLDERS.
    fn stacked(name: &str, link: &str, slaves: &str, holders: &str, content: &str) -> String {
        // autorewritten
        let kind = match &name[..2] {
            k @ ("dm" | "md") => k,
            _ => "disk",
        };
        format!(
            r#"{{"name": "{name}", "path": "/dev/{name}", "kind": "{kind}", "links": ["{link}"],
                "slaves": [{slaves}], "holders": [{holders}], "partition_table": null, "partitions": [],
                "content": {content}, "mounted_at": []}}"#
        )
    }

    /// DEV, an entry above with nothing mounted, mounted at AT.
    fn at(dev: &str, at: &str) -> String {
        dev.replace(r#""mounted_at": []"#, &format!(r#""mounted_at": ["{at}"]"#))
    }

    /// DEV, a `stacked` one, with partition PART.
    fn parted(dev: &str, part: &str) -> String {
        let parts = format!(r#""partitions": [{part}]"#);
        dev.replace(r#""partitions": []"#, &parts)
    }

    /// What the dump has of SOURCE mounted at AT, on device DEV (empty: a
    /// dataset, on none).
    fn mounted(dev: &str, source: &str, ty: &str, at: &str) -> Vec<Item> {
        // autorewritten
        let dev = match dev {
            "" => "null".to_string(),
            d => format!("{d:?}"),
        };
        let mount = format!(
            r#"{{"target": "{at}", "source": "{source}", "fstype": "{ty}", "device": {dev}, "root": "/", "options": "rw"}}"#
        );
        let backup_source = format!(
            r#"{{"path": "{at}", "from": "{at}", "device": {dev}, "fstype": "{ty}", "source": "{source}", "subvol": null}}"#
        );
        vec![(MOUNTS, mount), (SOURCES, backup_source)]
    }

    /// A pool with its label on DEVS.
    fn label(name: &str, guid: &str, devs: &[&str]) -> Item {
        let l = format!(
            r#"{{"name": "{name}", "pool_guid": "{guid}", "state": 0, "member_devices": {devs:?}}}"#
        );
        (LABELS, l)
    }

    fn imported(name: &str, guid: &str) -> Item {
        let p = format!(
            r#"{{"name": "{name}", "properties": {{"guid": "{guid}"}}, "features": {{}}}}"#
        );
        (POOLS, p)
    }

    fn dataset(name: &str, mountpoint: &str, mounted: &str) -> Item {
        let d = format!(
            r#"{{"name": "{name}", "type": "filesystem", "mountpoint": "{mountpoint}", "canmount": "on", "mounted": "{mounted}"}}"#
        );
        (DATASETS, d)
    }

    /// A ZFS volume, which has no mount point and is never `mounted`.
    fn volume(name: &str) -> Item {
        let d = format!(
            r#"{{"name": "{name}", "type": "volume", "mountpoint": "-", "canmount": "on", "mounted": "-"}}"#
        );
        (DATASETS, d)
    }

    fn fstab(spec: &str, file: &str, dev: &str) -> Item {
        let e = format!(
            r#"{{"spec": "{spec}", "file": "{file}", "type": "ext4", "options": "noauto", "resolves_to": {dev}}}"#
        );
        (FSTAB, e)
    }

    /// A volume group on PVS with LVS.
    fn group(name: &str, pvs: &[&str], lvs: &[String]) -> Item {
        // autorewritten
        let pv = |(n, dev): (usize, &&str)| {
            format!(r#"{{"name": "pv{n}", "id": "{name}-pv{n}", "device": "{dev}"}}"#)
        };
        let pvs: Vec<String> = pvs.iter().enumerate().map(pv).collect();
        let g = format!(
            r#"{{"name": "{name}", "id": "{name}", "extent_size_bytes": 4194304,
                "physical_volumes": [{}], "logical_volumes": [{}]}}"#,
            pvs.join(", "),
            lvs.join(", ")
        );
        (GROUPS, g)
    }

    /// An LV active as DEV (`null`: not).
    fn lv(name: &str, dev: &str) -> String {
        format!(
            r#"{{"name": "{name}", "id": "{name}", "segments": [{{"type": "striped", "stripes": ["pv0", 0]}}], "active_device": {dev}}}"#
        )
    }

    /// The LUKS2 header the dump kept of DEV.
    fn header(dev: &str) -> Item {
        let h = format!(r#"{{"device": "{dev}", "file": "luks-{dev}.img", "bytes": 1}}"#);
        (HEADERS, h)
    }

    // What setup left out, kind by kind.

    /// Something setup left out: its name here, what it is left out by, and
    /// what the dump has of it while nothing has it mounted or open, and while
    /// something has: its devices, and what is mounted, with the pools
    /// zpool.cache has then.
    struct Kind {
        what: &'static str,
        id: LeftOutId,
        shut: Vec<Item>,
        open: Vec<Item>,
        mounted: Vec<Item>,
        pools: &'static [&'static str],
    }

    #[allow(clippy::too_many_lines, reason = "the layouts, one by one")]
    fn kinds() -> Vec<Kind> {
        // autorewritten
        let windows = part(21, DATA, &fs("ntfs", "01D8"), "");
        let mac = part(20, DATA, "null", "");
        let esp = part(29, ESP, &fs("vfat", "ABCD-1234"), "");
        let photos = part(28, DATA, &fs("btrfs", "b-1"), "");
        let btrfs = |more: &str| {
            let f =
                format!(r#"{{"uuid": "b-1", "label": "photos", "devices": ["vda28"], {more}}}"#);
            (BTRFS, f)
        };
        let volume_of_system = stacked(
            "dm-20",
            "/dev/mapper/sys-data",
            r#""vda3""#,
            "",
            &fs("ext4", "e-9"),
        );
        let array = stacked("md7", "/dev/md/old", r#""vda24", "vda25""#, "", "null");
        let on_array = part(1, DATA, &fs("ext4", "e-3"), "").replace("vda1", "md7p1");
        vec![
            Kind {
                what: "a Windows partition",
                id: uuid("01d8"),
                shut: vec![(PARTS, windows.clone())],
                open: vec![(PARTS, at(&windows, "/run/media/m/Windows"))],
                mounted: mounted("vda21", "/dev/vda21", "fuseblk", "/run/media/m/Windows"),
                pools: &[],
            },
            Kind {
                what: "a partition with nothing recognised on it",
                id: LeftOutId::Partuuid("bc000000-0000-4000-8000-000000000020".into()),
                shut: vec![(PARTS, mac.clone())],
                open: vec![(PARTS, at(&mac, "/run/media/m/Mac"))],
                mounted: mounted("vda20", "/dev/vda20", "hfsplus", "/run/media/m/Mac"),
                pools: &[],
            },
            Kind {
                what: "a LUKS container with an LVM group in it",
                id: uuid("l-1"),
                shut: vec![
                    data(22, &luks("l-1"), ""),
                    header("vda22"),
                    fstab("/dev/old/root", "/mnt/old", "null"),
                ],
                open: vec![
                    data(22, &luks("l-1"), r#""dm-7""#),
                    header("vda22"),
                    (DM, stacked("dm-7", "/dev/mapper/old", r#""vda22""#, r#""dm-8", "dm-9""#, &pv("old-pv"))),
                    (DM, at(&stacked("dm-8", "/dev/mapper/old-root", r#""dm-7""#, "", &fs("ext4", "e-1")), "/mnt/old")),
                    (DM, stacked("dm-9", "/dev/mapper/old-swap", r#""dm-7""#, "", &holds("swap", "other", "s-1"))),
                    group("old", &["dm-7"], &[lv("root", r#""dm-8""#), lv("swap", r#""dm-9""#)]),
                    (SWAPS, r#"{"file": "/dev/dm-9", "type": "partition", "device": "dm-9"}"#.into()),
                    fstab("/dev/old/root", "/mnt/old", r#""dm-8""#),
                ],
                mounted: mounted("dm-8", "/dev/mapper/old-root", "ext4", "/mnt/old"),
                pools: &[],
            },
            Kind {
                what: "an LVM physical volume",
                id: uuid("data-pv"),
                shut: vec![
                    data(23, &pv("data-pv"), ""),
                    group("data", &["vda23"], &["srv", "log", "home"].map(|n| lv(n, "null"))),
                ],
                open: vec![
                    data(23, &pv("data-pv"), r#""dm-10", "dm-12", "dm-13""#),
                    (DM, at(&stacked("dm-10", "/dev/mapper/data-srv", r#""vda23""#, "", &fs("xfs", "x-1")), "/mnt/srv")),
                    (DM, stacked("dm-12", "/dev/mapper/data-log", r#""vda23""#, "", &holds("xfs_external_log", "other", ""))),
                    (
                        XFS_LOGS,
                        r#"{"filesystem_uuid": "x-1", "filesystem_device": "dm-10", "log_device": "dm-12"}"#.into(),
                    ),
                    (DM, stacked("dm-13", "/dev/mapper/data-home", r#""vda23""#, "", &luks("l-3"))),
                    header("dm-13"),
                    group(
                        "data",
                        &["vda23"],
                        &[lv("srv", r#""dm-10""#), lv("log", r#""dm-12""#), lv("home", r#""dm-13""#)],
                    ),
                ],
                mounted: mounted("dm-10", "/dev/mapper/data-srv", "xfs", "/mnt/srv"),
                pools: &[],
            },
            Kind {
                what: "an md array of partitions",
                id: uuid("md-1"),
                shut: vec![data(24, &md_member("md-1"), ""), data(25, &md_member("md-1"), "")],
                open: vec![
                    data(24, &md_member("md-1"), r#""md7""#),
                    data(25, &md_member("md-1"), r#""md7""#),
                    (MD, parted(&array, &at(&on_array, "/mnt/array"))),
                ],
                mounted: mounted("md7p1", "/dev/md7p1", "ext4", "/mnt/array"),
                pools: &[],
            },
            Kind {
                what: "a ZFS pool with a volume",
                id: LeftOutId::Dataset("my tank".into()),
                shut: vec![data(26, &vdev("77"), ""), label("my tank", "77", &["vda26"])],
                open: vec![
                    data(26, &vdev("77"), ""),
                    label("my tank", "77", &["vda26"]),
                    imported("my tank", "77"),
                    dataset("my tank", "/tank", "yes"),
                    volume("my tank/vm"),
                    (DISKS, at(&stacked("zd0", "/dev/zvol/my+tank/vm", "", "", &fs("ext4", "e-2")), "/mnt/vm")),
                ],
                mounted: [
                    mounted("", "my tank", "zfs", "/tank"),
                    mounted("zd0", "/dev/zd0", "ext4", "/mnt/vm"),
                ]
                .concat(),
                pools: &["my tank"],
            },
            Kind {
                what: "a LUKS container with a ZFS pool in it",
                id: uuid("l-2"),
                shut: vec![data(27, &luks("l-2"), "")],
                open: vec![
                    data(27, &luks("l-2"), r#""dm-11""#),
                    (DM, stacked("dm-11", "/dev/mapper/vault", r#""vda27""#, "", &vdev("88"))),
                    label("vault", "88", &["dm-11"]),
                    imported("vault", "88"),
                    dataset("vault", "/vault", "yes"),
                    // Not mounted (canmount=on): a kept one is read for the run.
                    dataset("vault/a", "/vault/a", "no"),
                ],
                mounted: mounted("", "vault", "zfs", "/vault"),
                pools: &["vault"],
            },
            Kind {
                what: "a btrfs",
                id: uuid("b-1"),
                shut: vec![
                    (PARTS, photos.clone()),
                    btrfs(
                        r#""mounted": false, "features": null, "allocation_profiles": null, "mounted_subvolumes": [],
                           "subvolumes": null, "default_subvolume": null, "top_level": null, "quota_enabled": null, "qgroups": null"#,
                    ),
                ],
                open: vec![
                    (PARTS, at(&photos, "/mnt/photos")),
                    btrfs(
                        r#""mounted": true, "features": ["skinny_metadata"], "allocation_profiles": {"data": "single"},
                           "mounted_subvolumes": [{"target": "/mnt/photos", "subvol": "/@"}],
                           "subvolumes": [{"path": "@", "id": 256, "properties": {}}], "default_subvolume": {"id": 5},
                           "top_level": {}, "quota_enabled": false, "qgroups": null"#,
                    ),
                ],
                mounted: mounted("vda28", "/dev/vda28", "btrfs", "/mnt/photos"),
                pools: &[],
            },
            Kind {
                what: "a file system on a volume of the system's group",
                id: uuid("e-9"),
                shut: vec![(DM, volume_of_system.clone())],
                open: vec![(DM, at(&volume_of_system, "/mnt/lv"))],
                mounted: mounted("dm-20", "/dev/mapper/sys-data", "ext4", "/mnt/lv"),
                pools: &[],
            },
            Kind {
                what: "a second EFI system partition",
                id: uuid("ABCD-1234"),
                shut: vec![(PARTS, esp.clone())],
                open: vec![
                    (PARTS, at(&esp, "/mnt/esp")),
                    (
                        ESPS,
                        r#"{"device": "vda29", "mounted_at": "/mnt/esp", "contents": {"files": []}}"#.into(),
                    ),
                ],
                mounted: mounted("vda29", "/dev/vda29", "vfat", "/mnt/esp"),
                pools: &[],
            },
        ]
    }

    /// The devices of L marked as left out, whose marks it takes away, with the
    /// list of what isn't in the backup; what a mark says they held is their
    /// content again.
    fn marked(l: &mut Value) -> Vec<String> {
        // autorewritten
        if let Some(Value::Obj(storage)) = l.at_mut(&["storage"]) {
            storage.retain(|(k, _)| k != "left_out");
        }
        let mut out = Vec::new();
        for at in [DISKS, MD, DM] {
            for d in each(l, at) {
                out.extend(each(d, &["partitions"]).filter_map(unmark));
                out.extend(unmark(d));
            }
        }
        out
    }

    /// The name of D, if it was marked.
    fn unmark(d: &mut Value) -> Option<String> {
        // autorewritten
        let name = d.get_str("name").map(str::to_string);
        let Value::Obj(kv) = d else {
            return None;
        };
        let i = kv.iter().position(|(k, _)| k == "left_out")?;
        let (_, mark) = kv.remove(i);
        if mark != Value::from(true) {
            assert_eq!(d.get("content"), Some(&Value::Null));
            d.put("content", mark);
        }
        name
    }

    /// QA 22: a run's layout has what setup left out as it was when setup
    /// saw it, whatever has it mounted or open now: no backup source, and
    /// for `bko-holt load` the same thing no backup has, marked.
    #[test]
    fn left_out_and_in_use_is_kept_as_if_it_were_not() {
        // autorewritten
        let plain = plan(&corpus("debian13-4kn"), &NONE).unwrap();
        for k in kinds() {
            let what = k.what;
            // A pool is none there (`a_left_out_pool_is_only_a_mark`).
            let pool = matches!(k.id, LeftOutId::Dataset(_));
            let left_out = left([k.id]);
            let setup = of(&left_out);
            let mut shut = with(&k.shut, &[]);
            let open = with(&[k.open, k.mounted].concat(), k.pools);
            assert_eq!(
                plan(&open, &setup).unwrap().entries,
                plain.entries,
                "{what}"
            );
            // What setup didn't leave out stays as the dump has it.
            let mut all = stored(&open, &NONE);
            marked(&mut all);
            assert_eq!(all, open, "{what}");

            let mut kept = stored(&shut, &setup);
            assert_eq!(stored(&open, &setup).pretty(), kept.pretty(), "{what}");
            let list = texts(kept.arr_at(LEFT_OUT));
            let said: Vec<&str> = list.iter().filter_map(|t| t.split(" (").next()).collect();
            let devices = k.shut.iter().filter(|(at, _)| [PARTS, DM].contains(at));
            let devices: Vec<String> = devices
                .map(|(_, d)| parse(d).unwrap().get_str("name").unwrap().to_string())
                .collect();
            assert_eq!(marked(&mut kept), devices, "{what}");
            if pool {
                assert_eq!(said, ["ZFS dataset my tank"]);
            } else {
                assert_eq!(said, devices, "{what}");
            }
            // (Nothing is made again of what it held: no group, no header.)
            drop_from(&mut shut, GROUPS, &|g| g.get_str("name") == Some("data"));
            drop_from(&mut shut, HEADERS, &|_| true);
            drop_from(&mut shut, LABELS, &|_| pool);
            assert_eq!(kept, shut, "{what}");
        }
    }

    /// `/` stays in the tree whatever the config says, and with it all that
    /// the dump has: what isn't in the backup is only listed.
    #[test]
    fn a_left_out_root_changes_nothing_else() {
        // autorewritten
        let windows = part(21, DATA, &fs("ntfs", "01D8"), "");
        for (path, is_root) in [("/", true), ("/srv", false)] {
            let mut items = vec![(PARTS, at(&windows, path))];
            items.extend(mounted("vda21", "/dev/vda21", "ntfs3", path));
            let l = with(&items, &[]);
            let left_out = [LeftOut {
                id: uuid("01D8"),
                path: Some("/home".into()),
            }];
            let mut kept = stored(&blank::marked(l.clone(), &mut |_| true), &of(&left_out));
            assert_eq!(texts(kept.arr_at(LEFT_OUT)), ["vda21 (ntfs, UUID 01D8)"]);
            assert_eq!(kept.get("blank"), None, "{path}");
            assert_eq!(marked(&mut kept).is_empty(), is_root, "{path}");
            assert_eq!(kept == l, is_root, "{path}");
        }
    }

    /// What names a device goes by whether that is gone, or stays and is
    /// marked.  Here setup left out LUKS container vda22, open as dm-7, which
    /// is gone, and the file system on dm-20, which stays, as its physical
    /// volume vda23 is in the backup.
    #[test]
    #[allow(clippy::too_many_lines, reason = "the lists, one by one")]
    fn each_list_by_the_devices_it_names() {
        // autorewritten
        let base = with(
            &[
                data(22, &luks("l-1"), r#""dm-7""#),
                data(23, &pv("p-1"), r#""dm-20""#),
                (
                    DM,
                    stacked(
                        "dm-7",
                        "/dev/mapper/old",
                        r#""vda22""#,
                        "",
                        &fs("ext4", "e-1"),
                    ),
                ),
                (
                    DM,
                    stacked(
                        "dm-20",
                        "/dev/mapper/sys-data",
                        r#""vda23""#,
                        "",
                        &fs("ext4", "e-9"),
                    ),
                ),
            ],
            &[],
        );
        let left_out = left([uuid("l-1"), uuid("e-9")]);
        let kept = stored(&base, &of(&left_out));
        let dms = kept.arr_at(DM).iter().filter_map(|d| d.get_str("name"));
        assert_eq!(dms.collect::<Vec<_>>(), ["dm-20"]);
        assert_eq!(device(&kept, "vda22").arr_at(&["holders"]), []);
        assert_eq!(
            texts(device(&kept, "vda23").arr_at(&["holders"])),
            ["dm-20"]
        );

        let resolved = r#"[{"resolves_to": "dm-7"}, {"resolves_to": "dm-20"}, {"resolves_to": "vda23"}, {"no": 1}]"#;
        let found = r#"[{"resolves_to": null}, {"resolves_to": "dm-20"}, {"resolves_to": "vda23"}, {"no": 1}]"#;
        let used =
            r#"[{"device": "dm-7"}, {"device": "dm-20"}, {"device": "vda23"}, {"device": null}]"#;
        let still_used = r#"[{"device": "vda23"}, {"device": null}]"#;
        for (at, list, want) in [
            (FSTAB, resolved, found),
            (CRYPTTAB, resolved, found),
            (DMCRYPT, resolved, found),
            (SWAPS, used, still_used),
            (HEADERS, used, still_used),
            (MOUNTS, used, still_used),
            (SOURCES, used, still_used),
            // A hint's, by its path; the entry's own device comes first.
            (
                SOURCES,
                r#"[{"mount": {"device": "/dev/dm-20"}}, {"mount": {"device": "/dev/vda23"}},
                    {"device": "vda23", "mount": {"device": "/dev/dm-20"}}]"#,
                r#"[{"mount": {"device": "/dev/vda23"}},
                    {"device": "vda23", "mount": {"device": "/dev/dm-20"}}]"#,
            ),
            // One that isn't mounted stays.
            (
                ESPS,
                r#"[{"device": "dm-20", "mounted_at": "/efi"}, {"device": "dm-20", "mounted_at": null},
                    {"device": "vda23", "mounted_at": "/efi"}]"#,
                r#"[{"device": "dm-20", "mounted_at": null}, {"device": "vda23", "mounted_at": "/efi"}]"#,
            ),
            // By the file system's device, not its log's.
            (
                XFS_LOGS,
                r#"[{"filesystem_device": "dm-7", "log_device": "vda23"},
                    {"filesystem_device": "dm-20", "log_device": "vda23"},
                    {"filesystem_device": "vda23", "log_device": "dm-7"}]"#,
                r#"[{"filesystem_device": "dm-20", "log_device": "vda23"},
                    {"filesystem_device": "vda23", "log_device": "dm-7"}]"#,
            ),
            // With all its physical volumes, as far as the dump found them.
            (
                GROUPS,
                r#"[{"name": "a", "physical_volumes": [{"device": "dm-20"}, {"device": "dm-7"}]},
                    {"name": "b", "physical_volumes": [{"device": "dm-20"}, {"device": null}]},
                    {"name": "c", "physical_volumes": [{"device": "dm-20"}, {"device": "vda23"}]},
                    {"name": "d", "physical_volumes": [{"device": null}]}]"#,
                r#"[{"name": "c", "physical_volumes": [{"device": "dm-20"}, {"device": "vda23"}]},
                    {"name": "d", "physical_volumes": [{"device": null}]}]"#,
            ),
            // With any of its devices; `more` is any other thing of it.
            (
                BTRFS,
                r#"[{"uuid": "a", "devices": ["vda23", "dm-7"], "mounted": true},
                    {"uuid": "b", "label": "l", "devices": ["vda23", "dm-20"], "mounted": true,
                     "mounted_subvolumes": [1], "seeds": [], "more": 1},
                    {"uuid": "c", "devices": ["vda23"], "mounted": true}]"#,
                r#"[{"uuid": "b", "label": "l", "devices": ["vda23", "dm-20"], "mounted": false,
                     "mounted_subvolumes": [], "seeds": null, "more": null},
                    {"uuid": "c", "devices": ["vda23"], "mounted": true}]"#,
            ),
            // By their first word.
            (
                WARNINGS,
                r#"["dm-7 is odd", "dm-7: odd", "dm-20 is odd", "vda22 is odd", "beside dm-7"]"#,
                r#"["dm-7: odd", "dm-20 is odd", "vda22 is odd", "beside dm-7"]"#,
            ),
        ] {
            let mut l = base.clone();
            let (key, above) = at.split_last().unwrap();
            if at == DMCRYPT {
                l.at_mut(&["storage"])
                    .unwrap()
                    .put("dmcrypt", Value::Obj(vec![]));
            }
            let above = l.at_mut(above).unwrap();
            above.put(key, parse(list).unwrap());
            let kept = stored(&l, &of(&left_out));
            let want = parse(want).unwrap();
            assert_eq!(kept.at(at).unwrap().pretty(), want.pretty(), "{at:?}");
        }
    }

    /// What load would open, or look for more in, is in the mark alone; a file
    /// system it can make is in the content too, and nothing is no mark.
    #[test]
    fn what_a_mark_says() {
        // autorewritten
        for (content, in_the_mark) in [
            (luks("u-1"), true),
            (md_member("u-1"), true),
            (pv("u-1"), true),
            (vdev("u-1"), true),
            (fs("ntfs", "u-1"), false),
            ("null".to_string(), false),
        ] {
            let by_partition = "bc000000-0000-4000-8000-000000000021";
            let left_out = left([uuid("u-1"), LeftOutId::Partuuid(by_partition.into())]);
            let l = with(&[data(21, &content, "")], &[]);
            let kept = stored(&l, &of(&left_out));
            let d = device(&kept, "vda21");
            let held = parse(&content).unwrap();
            let (mark, still) = if in_the_mark {
                (held, Value::Null)
            } else {
                (Value::from(true), held)
            };
            assert_eq!(d.get("left_out"), Some(&mark), "{content}");
            assert_eq!(d.get("content"), Some(&still), "{content}");
            assert_eq!(d.get("partition_table"), None, "{content}");
        }
    }

    /// A left-out device is marked in whichever list it is, and has no table
    /// without partitions there; one that is only there while it is open goes.
    #[test]
    fn every_list_of_devices() {
        // autorewritten
        let left_out = left([uuid("l-1")]);
        for list in [DISKS, MD, DM, LOOPS, OTHERS] {
            let outer = stacked("dm-5", "/dev/x", "", r#""dm-6""#, &luks("l-1"));
            let table = r#""partition_table": {"type": "dos"}"#;
            let outer = at(&outer, "/mnt/x").replace(r#""partition_table": null"#, table);
            let inner = stacked("dm-6", "/dev/y", "", "", &fs("ext4", "e-1"));
            let mut l = with(&[], &[]);
            let storage = l.at_mut(&["storage"]).unwrap();
            storage.put(list[1], parse(&format!("[{outer}, {inner}]")).unwrap());
            let kept = stored(&l, &of(&left_out));
            let [d] = kept.arr_at(list) else {
                panic!("{list:?}: {}", kept.at(list).unwrap().pretty())
            };
            assert_eq!(d.str_at(&["left_out", "uuid"]), Some("l-1"), "{list:?}");
            for (key, now) in [
                ("content", Value::Null),
                ("partition_table", Value::Null),
                ("mounted_at", Value::Arr(vec![])),
                ("holders", Value::Arr(vec![])),
            ] {
                assert_eq!(d.get(key), Some(&now), "{key} in {list:?}");
            }
        }
    }

    /// Of what is left out only what load refuses to make is in the mark
    /// alone, also while load refuses something that is in the backup.
    #[test]
    fn only_refused_content_is_left_to_the_mark() {
        // autorewritten
        let items = [
            data(20, &fs("hfsplus", "h-1"), ""),
            data(21, &fs("ntfs", "01D8"), ""),
            data(22, &fs("hfsplus", "h-2"), ""),
            (
                DISKS,
                stacked("vdb", "/dev/x", "", "", &fs("hfsplus", "h-3")),
            ),
        ];
        let l = with(&items, &[]);
        for also in [None, Some(uuid("h-2"))] {
            let refused = usize::from(also.is_none());
            let left_out = left(
                [uuid("h-1"), uuid("01D8"), uuid("h-3")]
                    .into_iter()
                    .chain(also),
            );
            let kept = stored(&l, &of(&left_out));
            assert_eq!(restorable::refusals(&kept), refused);
            let mark = |name| device(&kept, name).get("left_out");
            let content = |name| device(&l, name).get("content");
            assert_eq!(mark("vda20"), content("vda20"));
            assert_eq!(mark("vdb"), content("vdb"));
            assert_eq!(mark("vda21"), Some(&Value::from(true)));
            assert_eq!(device(&kept, "vda21").get("content"), content("vda21"));
            let of_other = if refused == 0 { content("vda22") } else { None };
            assert_eq!(mark("vda22"), of_other);
        }
    }

    /// The dump's warnings and refusals of what isn't in the layout go, by the
    /// texts load and the dump have for it; those of anything else stay.
    #[test]
    fn warnings_of_what_is_left_out_go() {
        // autorewritten
        // The labels of an earlier pool, and an xfs over them.
        let relabelled = r#"{"type": "zfs_member", "usage": "filesystem", "uuid": "77", "other_signatures": ["xfs"]}"#;
        // A group with a disk missing, which load refuses.
        let broken = |name: &str, dev: &str| {
            let (at, g) = group(name, &[dev, "gone"], &[lv("srv", "null")]);
            (at, g.replace(r#""gone""#, "null"))
        };
        let l = with(
            &[
                data(21, relabelled, ""),
                data(22, relabelled, ""),
                label("tank", "77", &["vda21"]),
                label("tank", "77", &["vda22"]),
                imported("tank", "11"),
                data(23, &pv("pv-1"), ""),
                data(24, &pv("pv-2"), ""),
                broken("out", "vda23"),
                broken("kept", "vda24"),
                data(26, &vdev("88"), ""),
                data(27, &vdev("99"), ""),
                label("vault", "88", &["vda26"]),
                label("pond", "99", &["vda27"]),
            ],
            &["tank"],
        );
        let left_out = left([
            LeftOutId::Held {
                partuuid: "bc000000-0000-4000-8000-000000000021".into(),
                holds: "zfs_member 77".into(),
            },
            uuid("pv-1"),
            LeftOutId::Pool {
                name: "vault".into(),
                guid: "88".into(),
            },
        ]);
        let refused = load::refusals_warned(&l);
        let [of_out, of_kept] = &refused[..] else {
            panic!("{refused:?}")
        };
        let old: Vec<String> = labels_taken(&l)
            .into_iter()
            .flatten()
            .map(|t| format!("ZFS: {}, and so on", t.why))
            .collect();
        let [of_vda21, of_vda22] = &old[..] else {
            panic!("{old:?}")
        };
        let idle = |pool: &str| format!("ZFS: ZFS pool {pool} isn't imported");
        let goes = [
            of_out.clone(),
            of_vda21.clone(),
            idle("vault (GUID 88) on vda26"),
        ];
        let stays = [
            of_kept.clone(),
            format!("{of_out}, and so on"),
            of_vda22.clone(),
            idle("pond (GUID 99) on vda27"),
            "something else".to_string(),
        ];
        let all = [&goes[..], &stays].concat();
        let mut l = l;
        l.put("warnings", all.clone());
        let refusals = all
            .iter()
            .map(|t| parse(&format!(r#"{{"text": {t:?}}}"#)).unwrap());
        l.put("restore_refused", Value::Arr(refusals.collect()));
        let kept = stored(&l, &of(&left_out));
        assert_eq!(texts(kept.arr_at(WARNINGS)), stays);
        let refused = kept.arr_at(&["restore_refused"]).iter();
        let refused = refused.filter_map(|r| r.get_str("text"));
        assert_eq!(refused.collect::<Vec<_>>(), stays);
    }

    /// The partitions of a left-out disk stay, so its table does (an ISO
    /// written to a disk has a file system over all of it, and a table).
    #[test]
    fn a_table_with_partitions_stays() {
        // autorewritten
        let table = r#""partition_table": {"type": "dos"}"#;
        let one = part(1, DATA, &fs("vfat", "ABCD-1234"), "").replace("vda1", "vdb1");
        let iso = parted(
            &stacked("vdb", "/dev/x", "", "", &fs("iso9660", "i-1")),
            &one,
        );
        let iso = iso.replace(r#""partition_table": null"#, table);
        let l = with(&[(DISKS, iso)], &[]);
        let left_out = left([uuid("i-1"), uuid("ABCD-1234")]);
        let mut kept = stored(&l, &of(&left_out));
        assert_eq!(marked(&mut kept), ["vdb1", "vdb"]);
        assert_eq!(kept, l);
    }

    /// `storage.left_out`, in the order of the config, then what has no name to
    /// be left out by: not what is gone, and nothing of what is left out twice.
    #[test]
    fn the_list_of_what_is_not_in_the_backup() {
        // autorewritten
        let open = |n: u32, dev: &str| {
            let on = format!("{:?}", format!("vda{n}"));
            (
                DM,
                stacked(dev, &format!("/dev/mapper/{dev}"), &on, "", "null"),
            )
        };
        let l = with(
            &[
                data(21, &luks("l-1"), r#""dm-7""#),
                data(22, &luks("l-2"), r#""dm-8""#),
                data(23, &fs("ntfs", "01D8"), ""),
                open(21, "dm-7"),
                open(22, "dm-8"),
                data(26, &vdev("77"), ""),
                label("tank", "77", &["vda26"]),
                data(27, &vdev("88"), ""),
                label("pond", "88", &["vda27"]),
                imported("pond", "88"),
                volume("pond/b"),
                volume("pond/a"),
                volume("pond/out/vm"),
            ],
            &["pond"],
        );
        let pool = LeftOutId::Pool {
            name: "tank".into(),
            guid: "77".into(),
        };
        let mut left_out = left([
            LeftOutId::Dataset("pond/out".into()),
            uuid("01D8"),
            pool.clone(),
            uuid("elsewhere"),
            uuid("l-1"),
            uuid("elsewhere"),
            pool,
        ]);
        for l in &mut left_out[5..] {
            l.path = Some("/data".into());
        }
        let mut kept = stored(&l, &of(&left_out));
        assert_eq!(
            texts(kept.arr_at(LEFT_OUT)),
            [
                "ZFS dataset pond/out",
                "vda23 (ntfs, UUID 01D8)",
                "ZFS pool tank",
                "the file system with UUID elsewhere",
                "vda21 (crypto_LUKS, UUID l-1)",
                "/data",
                "/data",
                "dm-8 (/dev/mapper/dm-8, 0 B)",
                "ZFS dataset pond/a",
                "ZFS dataset pond/b",
            ]
        );
        assert_eq!(marked(&mut kept), ["vda21", "vda23", "vda26", "dm-8"]);
    }

    /// A dataset left out of a pool that stays is kept as if nothing had it
    /// mounted, with those under it; the pool and its other datasets stay as
    /// the dump has them.
    #[test]
    fn a_dataset_of_a_kept_pool() {
        // autorewritten
        let left_out = left([LeftOutId::Dataset("tank/big".into())]);
        let setup = of(&left_out);
        let tank = |big: &str| {
            let mut items = vec![
                data(26, &vdev("77"), ""),
                label("tank", "77", &["vda26"]),
                imported("tank", "77"),
                dataset("tank", "/tank", "yes"),
                dataset("tank/big", "/tank/big", big),
                dataset("tank/big/a", "/tank/big/a", big),
                volume("tank/big/vm"),
            ];
            items.extend(mounted("", "tank", "zfs", "/tank"));
            items
        };
        let shut = with(&tank("no"), &["tank"]);
        let mut open = tank("yes");
        open.extend(mounted("", "tank/big", "zfs", "/tank/big"));
        open.extend(mounted("", "tank/big/a", "zfs", "/tank/big/a"));
        let open = with(&open, &["tank"]);
        for l in [&shut, &open] {
            let mut kept = stored(l, &setup);
            assert_eq!(texts(kept.arr_at(LEFT_OUT)), ["ZFS dataset tank/big"]);
            assert_eq!(marked(&mut kept), [""; 0]);
            assert_eq!(kept.pretty(), shut.pretty());
            let p = plan(l, &setup).unwrap();
            let paths = p.entries.iter().map(|e| &e.path[..]);
            let of_tank = paths.filter(|p| p.starts_with("/tank"));
            assert_eq!(of_tank.collect::<Vec<_>>(), ["/tank"]);
        }
    }

    /// QA 22: a pool left out, by its GUID or its name, is none in the layout
    /// a run keeps, whether something has it imported then or not: a load from
    /// before the mark refuses one that isn't imported, with no way through,
    /// and makes one that is anew, empty.  Its devices hold nothing there, and
    /// their marks say what they held.
    #[test]
    fn a_left_out_pool_is_only_a_mark() {
        // autorewritten
        let srv = at(&part(28, DATA, &fs("ext4", "e-1"), ""), "/srv");
        let mut shut = vec![
            data(26, &vdev("77"), ""),
            data(27, &vdev("77"), ""),
            (PARTS, srv),
            label("tank", "77", &["vda26", "vda27"]),
        ];
        shut.extend(mounted("vda28", "/dev/vda28", "ext4", "/srv"));
        let mut open = shut.clone();
        open.extend([
            imported("tank", "77"),
            dataset("tank", "/tank", "yes"),
            volume("tank/vm"),
            (
                DISKS,
                stacked("zd0", "/dev/zvol/tank/vm", "", "", &fs("ext4", "e-2")),
            ),
        ]);
        open.extend(mounted("", "tank", "zfs", "/tank"));
        let (shut, open) = (with(&shut, &[]), with(&open, &["tank"]));
        let mut without = shut.clone();
        drop_from(&mut without, LABELS, &|_| true);
        let by_guid = LeftOutId::Pool {
            name: "tank".into(),
            guid: "77".into(),
        };
        for id in [by_guid, LeftOutId::Dataset("tank".into())] {
            let left_out = left([id]);
            let setup = of(&left_out);
            for l in [&shut, &open] {
                let mut kept = stored(l, &setup);
                assert_eq!(texts(kept.arr_at(LEFT_OUT)), [left_out[0].shown()]);
                let parts = kept.arr_at(PARTS).iter();
                let empty = parts.filter(|p| p.get("content") == Some(&Value::Null));
                let names = empty.filter_map(|p| p.get_str("name"));
                assert_eq!(names.collect::<Vec<_>>(), ["vda26", "vda27"]);
                assert_eq!(marked(&mut kept), ["vda26", "vda27"]);
                assert_eq!(kept, without);
                let refused = restorable::refused(l, &coverage::devices(l), &setup).list;
                assert!(
                    !refused.iter().any(|(_, t)| t.contains("tank")),
                    "{refused:?}"
                );
                let p = plan(l, &setup).unwrap();
                assert!(p.entries.iter().any(|e| e.path == "/srv"));
            }
        }
    }

    /// QA 22: another pool than the one left out stays in the layout, also
    /// one of its name, or one that is on its device too.
    #[test]
    fn a_pool_beside_a_left_out_one_stays() {
        // autorewritten
        let shut = [
            data(26, &vdev("77"), ""),
            data(27, &vdev("88"), ""),
            data(28, &vdev("99"), ""),
            data(29, &vdev("77"), ""),
            label("tank", "77", &["vda26", "vda29"]),
            label("tank", "88", &["vda27", "vda29"]),
            label("big", "99", &["vda26", "vda28", "vda29"]),
        ];
        let open = [imported("tank", "77"), dataset("tank", "/tank", "yes")];
        let by_guid = LeftOutId::Pool {
            name: "tank".into(),
            guid: "77".into(),
        };
        for (id, l) in [
            (by_guid, with(&shut, &[])),
            (
                LeftOutId::Dataset("tank".into()),
                with(&[&shut[..], &open].concat(), &["tank"]),
            ),
        ] {
            let left_out = left([id]);
            let kept = stored(&l, &of(&left_out));
            let labels = kept.arr_at(LABELS).iter();
            let guids = labels.filter_map(|p| p.get_str("pool_guid"));
            assert_eq!(guids.collect::<Vec<_>>(), ["88", "99"]);
        }
    }

    /// A left-out pool's label record goes though it names a device more than
    /// the pool is on: an md member has the label of the pool on its array.
    #[test]
    fn a_left_out_pool_with_its_label_on_an_md_member() {
        // autorewritten
        let l = with(
            &[
                data(26, &vdev("77"), ""),
                data(27, &md_member("md-1"), ""),
                label("tank", "77", &["vda26", "vda27"]),
                imported("tank", "77"),
            ],
            &["tank"],
        );
        let left_out = left([LeftOutId::Pool {
            name: "tank".into(),
            guid: "77".into(),
        }]);
        let mut kept = stored(&l, &of(&left_out));
        assert_eq!(kept.arr_at(LABELS), []);
        assert_eq!(marked(&mut kept), ["vda26"]);
    }

    /// QA 22: an imported pool whose devices still have an old md superblock at
    /// their end, which is all that the dump says of them, stays in the backup
    /// and in the layout when setup leaves that member out, with what is on a
    /// volume of it.
    #[test]
    fn a_pool_in_use_stays_beside_an_old_md_member() {
        // autorewritten
        let vm = stacked("zd0", "/dev/zvol/tank/vm", "", "", &fs("ext4", "e-2"));
        for (members, names, open) in [
            (&[26][..], &["vda26"][..], true),
            (&[26], &["vda26"], false),
            (&[26, 27], &["vda26", "vda27"], true),
            (&[26, 27], &["vda26", "vda27"], false),
        ] {
            let on = members.iter().map(|&n| data(n, &md_member("md-1"), ""));
            let mut items: Vec<Item> = on.collect();
            items.extend([
                label("tank", "77", names),
                imported("tank", "77"),
                dataset("tank", "/tank", if open { "yes" } else { "no" }),
                volume("tank/vm"),
            ]);
            if open {
                items.push((DISKS, at(&vm, "/srv")));
                items.extend(mounted("", "tank", "zfs", "/tank"));
                items.extend(mounted("zd0", "/dev/zvol/tank/vm", "ext4", "/srv"));
            }
            let l = with(&items, &["tank"]);
            let left_out = leave_all_out(&l);
            let ids: Vec<&LeftOutId> = left_out.iter().map(|l| &l.id).collect();
            assert_eq!(ids, [&uuid("md-1")]);
            let setup = of(&left_out);
            let p = plan(&l, &setup).unwrap();
            // (A run mounts what isn't.)
            let has = |at: &str| p.entries.iter().any(|e| e.path == at);
            assert_eq!((has("/tank"), has("/srv")), (true, open), "{:?}", p.entries);
            let mut kept = stored(&l, &setup);
            // (A volume that isn't open is only said.)
            let vm = "ZFS dataset tank/vm".to_string();
            assert_eq!(texts(kept.arr_at(LEFT_OUT)).contains(&vm), !open);
            assert_eq!(marked(&mut kept), names);
            assert_eq!(kept.pretty(), l.pretty());
        }
    }

    /// QA 22: a disk of a multipath or dmraid mapping has a table and no
    /// partitions in the dump, where load would stop: with all that is on the
    /// mapping left out, setup has to leave out the disk.
    #[test]
    fn a_disk_of_a_mapping_that_is_left_out() {
        // autorewritten
        let with_table = |d: String| {
            let table = r#""partition_table": {"type": "dos", "disk_signature": "5eed0001"}"#;
            d.replace(r#""partition_table": null"#, table)
        };
        let disk = |name: &str| {
            let d = stacked(name, "/dev/x", "", r#""dm-90""#, "null");
            (DISKS, with_table(d))
        };
        let mapping = stacked(
            "dm-90",
            "/dev/mapper/m",
            r#""sdb", "sdc""#,
            r#""dm-91", "dm-92""#,
            "null",
        );
        let on_it =
            |name: &str, content: &str| stacked(name, "/dev/mapper/x", r#""dm-90""#, "", content);
        let left_out = left([uuid("01D8")]);
        let srv = at(&on_it("dm-92", &fs("ext4", "e-1")), "/srv");
        for (second, disks) in [(on_it("dm-92", "null"), &["sdb", "sdc"][..]), (srv, &[])] {
            let l = with(
                &[
                    disk("sdb"),
                    disk("sdc"),
                    (DM, with_table(mapping.clone())),
                    (DM, on_it("dm-91", &fs("ntfs", "01D8"))),
                    (DM, second),
                ],
                &[],
            );
            let mut said = restorable::refused(&l, &coverage::devices(&l), &of(&left_out)).list;
            said.retain(|(_, t)| t.ends_with("leave the disk out with setup"));
            assert_eq!(said.len(), disks.len(), "{said:?}");
            assert!(
                said.iter().zip(disks).all(|((_, t), d)| t.contains(d)),
                "{said:?}"
            );
        }
    }

    /// The btrfs device vda2N, the Nth of the N of the file system FSID.
    fn btrfs_on(n: u32, fsid: &str) -> Item {
        let content = format!(
            r#"{{"type": "btrfs", "usage": "filesystem", "uuid": "{fsid}", "num_devices": {n},
                "device": {{"uuid": "d-{n}", "devid": {n}}}}}"#
        );
        // (Load makes none on less than 109 MiB.)
        let d = part(20 + n, DATA, &content, "");
        let d = d.replace(r#""size_bytes": 32768"#, r#""size_bytes": 268435456"#);
        (PARTS, d)
    }

    /// What the dump says of that file system, on DEV and built on SEEDS: a
    /// file system and its device each.
    fn btrfs_entry(fsid: &str, dev: &str, seeds: &[(&str, &str)]) -> Item {
        // autorewritten
        let seeds: Vec<String> = seeds
            .iter()
            .map(|(uuid, dev)| format!(r#"{{"uuid": "{uuid}", "device": "{dev}"}}"#))
            .collect();
        let seeds = match seeds[..] {
            [] => String::new(),
            _ => format!(r#""seeds": [{}], "#, seeds.join(",")),
        };
        let entry = format!(
            r#"{{"uuid": "{fsid}", "label": null, "devices": ["{dev}"], {seeds}"mounted": false,
                "mounted_subvolumes": [], "subvolumes": null}}"#
        );
        (BTRFS, entry)
    }

    /// QA 66: a seed device (`btrfstune -S 1`) keeps the UUID of its own
    /// btrfs, and is a device of the one that was built on it: with that one
    /// in the backup setup doesn't ask about it, and a setup that did took
    /// nothing from the backup.  The restore asks, as the seed comes back
    /// empty, and is refused where fstab names it: setup says so.  One with
    /// nothing built on it that is in the backup is something of its own.
    #[test]
    fn the_seed_device_of_a_btrfs() {
        // autorewritten
        // Each is built on those before it.
        const ALL: [(&str, &str); 3] = [
            ("5eed0000-0000-4000-8000-000000000001", "vda21"),
            ("5eed0000-0000-4000-8000-000000000002", "vda22"),
            ("5eed0000-0000-4000-8000-000000000003", "vda23"),
        ];
        let chain = |count: u32| -> Vec<Item> {
            let one = |(n, (fsid, dev)): (u32, (&str, &str))| {
                let seeds = &ALL[..n as usize - 1];
                [btrfs_on(n, fsid), btrfs_entry(fsid, dev, seeds)]
            };
            let count = 1..=count;
            count.zip(ALL).flat_map(one).collect()
        };
        let mount = |items: &mut Vec<Item>, dev: &str, to: &str| {
            for (_, x) in items.iter_mut() {
                if x.contains(&format!(r#""name": "{dev}""#)) {
                    *x = at(x, to);
                }
                if x.contains(&format!(r#""devices": ["{dev}"]"#)) {
                    *x = x.replace(r#""mounted": false"#, r#""mounted": true"#);
                }
            }
            items.extend(mounted(dev, &format!("/dev/{dev}"), "btrfs", to));
        };
        let id = |n: u32| uuid(ALL[n as usize - 1].0);
        let asks = Some(restorable::ASKED);
        // How many, those mounted, whether fstab has the first, those setup
        // asks about, and what load says then.
        for (count, used, line, asked, says) in [
            (1, &[][..], false, &[1][..], None),
            (2, &[2], false, &[], asks),
            (2, &[], false, &[1, 2], None),
            (2, &[1], false, &[2], None),
            (2, &[2], true, &[], Some("load_refuses")),
            (3, &[3], false, &[], asks),
            (3, &[2], false, &[3], asks),
        ] {
            let case = format!("{count} devices, mounted {used:?}, in fstab: {line}");
            let mut items = chain(count);
            if line {
                items.push(fstab(
                    &format!("UUID={}", ALL[0].0),
                    "/golden",
                    r#""vda21""#,
                ));
            }
            for n in used {
                mount(&mut items, &format!("vda2{n}"), &format!("/srv{n}"));
            }
            let l = with(&items, &[]);
            let ids: Vec<LeftOutId> = leave_all_out(&l).into_iter().map(|l| l.id).collect();
            let want: Vec<LeftOutId> = asked.iter().map(|n| id(*n)).collect();
            assert_eq!(ids, want, "{case}");
            // All of them named, as by a setup that asked about each.
            let left_out = left((1..=count).filter(|n| !used.contains(n)).map(id));
            let setup = of(&left_out);
            let said = plan(&l, &setup).unwrap().said;
            let of_setup = said.iter().filter(|t| t.contains("left out by setup"));
            assert_eq!(of_setup.count(), asked.len(), "{case}");
            let refused = restorable::refused(&l, &coverage::devices(&l), &setup).list;
            let codes: BTreeSet<&str> = refused.iter().map(|(code, _)| *code).collect();
            assert_eq!(codes, says.into_iter().collect(), "{case}: {refused:?}");
            let want: Vec<String> = asked.iter().map(|n| format!("vda2{n}")).collect();
            assert_eq!(marked(&mut stored(&l, &setup)), want, "{case}");
        }
    }

    /// A LUKS container or an array left out closed that the system has since
    /// been given (an LV, a btrfs or a pool reaches over it): no restore could
    /// make that again without it, so the layout keeps it.
    #[test]
    #[allow(clippy::too_many_lines, reason = "the layouts, one by one")]
    fn what_the_system_was_given_since_stays() {
        // autorewritten
        let left_out = left([uuid("l-1"), uuid("md-1")]);
        let setup = of(&left_out);
        // The first partition is the system's; the second was left out.
        let first = |content: &str, holders: &str| data(21, content, holders);
        let opened = |content: &str, holders: &str| {
            let mapping = stacked("dm-7", "/dev/mapper/more", r#""vda22""#, holders, content);
            [data(22, &luks("l-1"), r#""dm-7""#), (DM, mapping)]
        };
        let lvs = [lv("srv", r#""dm-8""#)];
        let srv = |slaves: &str| {
            let lv = stacked(
                "dm-8",
                "/dev/mapper/data-srv",
                slaves,
                "",
                &fs("ext4", "e-1"),
            );
            let mut items = vec![(DM, at(&lv, "/srv"))];
            items.extend(mounted("dm-8", "/dev/mapper/data-srv", "ext4", "/srv"));
            items
        };
        let of_array = part(31, DATA, &pv("pv-2"), r#""dm-8""#).replace("vda31", "md7p1");
        let array = stacked("md7", "/dev/md/x", r#""vda22""#, "", "null");
        let btrfs = |n: u32| {
            format!(
                r#"{{"type": "btrfs", "usage": "filesystem", "uuid": "b-1", "num_devices": 2, "device": {{"uuid": "d-{n}"}}}}"#
            )
        };
        let in_use = |items: Vec<Item>| -> Vec<Item> {
            items
                .into_iter()
                .map(|(list, d)| (list, at(&d, "/srv")))
                .collect()
        };
        let [btrfs_container, btrfs_mapping] = opened(&btrfs(2), "");
        for (what, items) in [
            (
                "an LV over both",
                [
                    vec![first(&pv("pv-1"), r#""dm-8""#)],
                    opened(&pv("pv-2"), r#""dm-8""#).to_vec(),
                    vec![group("data", &["vda21", "dm-7"], &lvs)],
                    srv(r#""vda21", "dm-7""#),
                ]
                .concat(),
            ),
            (
                "an LV over it and a partition of the array",
                [
                    vec![
                        first(&pv("pv-1"), r#""dm-8""#),
                        data(22, &md_member("md-1"), r#""md7""#),
                        (MD, parted(&array, &of_array)),
                        group("data", &["vda21", "md7p1"], &lvs),
                    ],
                    srv(r#""vda21", "md7p1""#),
                ]
                .concat(),
            ),
            (
                "a group given it, with nothing on it yet",
                [
                    vec![first(&pv("pv-1"), r#""dm-8""#)],
                    opened(&pv("pv-2"), "").to_vec(),
                    vec![group("data", &["vda21", "dm-7"], &lvs)],
                    srv(r#""vda21""#),
                ]
                .concat(),
            ),
            (
                "a btrfs over both",
                [
                    in_use(vec![first(&btrfs(1), ""), btrfs_mapping]),
                    vec![btrfs_container],
                    mounted("vda21", "/dev/vda21", "btrfs", "/srv"),
                ]
                .concat(),
            ),
            (
                "a pool over both",
                [
                    vec![first(&vdev("77"), "")],
                    opened(&vdev("77"), "").to_vec(),
                    vec![
                        label("tank", "77", &["vda21", "dm-7"]),
                        imported("tank", "77"),
                        dataset("tank", "/srv", "yes"),
                    ],
                    mounted("", "tank", "zfs", "/srv"),
                ]
                .concat(),
            ),
        ] {
            let l = with(&items, &["tank"]);
            let mut kept = stored(&l, &setup);
            // (Each layout has one of the two that were left out.)
            assert_eq!(kept.arr_at(LEFT_OUT).len(), 1, "{what}");
            assert_eq!(marked(&mut kept), [""; 0], "{what}");
            assert_eq!(kept, l, "{what}");
            let p = plan(&l, &setup).unwrap();
            assert!(p.entries.iter().any(|e| e.path == "/srv"), "{what}");
        }
    }

    // Whole machines, dumped by bko-holt.

    const MIB: usize = 1 << 20;

    /// The entry of MBR partition N (from 0) in DISK.
    fn mbr_entry(disk: &mut [u8], n: usize) -> &mut [u8] {
        &mut disk[446 + 16 * n..][..16]
    }

    /// Makes partition N (from 0) of DISK one of type TY, SECTORS from START.
    fn partition(disk: &mut [u8], n: usize, ty: u8, start: u32, sectors: u32) {
        let entry = mbr_entry(disk, n);
        entry[4] = ty;
        entry[8..12].copy_from_slice(&start.to_le_bytes());
        entry[12..16].copy_from_slice(&sectors.to_le_bytes());
    }

    /// A disk of 8 MiB with one partition of type TY, at 1 MiB, that holds
    /// FS.
    fn disk(ty: u8, fs: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; 8 * MIB];
        partition(&mut d, 0, ty, 2048, 12288);
        d[440..444].copy_from_slice(&0x5eed_0001u32.to_le_bytes());
        d[510..512].copy_from_slice(&[0x55, 0xaa]);
        d[MIB..MIB + fs.len()].copy_from_slice(fs);
        d
    }

    /// The disk of Windows, with another signature than Linux's.
    fn windows() -> Vec<u8> {
        let mut d = disk(0x07, &ntfs());
        d[440] = 2;
        d
    }

    /// `ntfs`'s UUID.
    const NTFS: &str = "0123456789ABCDEF";

    /// An NTFS's boot sector.
    fn ntfs() -> Vec<u8> {
        let mut b = vec![0u8; 512];
        b[3..11].copy_from_slice(b"NTFS    ");
        b[11..13].copy_from_slice(&512u16.to_le_bytes());
        b[13] = 8;
        b[0x28..0x30].copy_from_slice(&12287u64.to_le_bytes());
        b[0x48..0x50].copy_from_slice(&0x0123_4567_89ab_cdef_u64.to_le_bytes());
        b[510..512].copy_from_slice(&[0x55, 0xaa]);
        b
    }

    /// An ext4's superblock.
    fn ext4() -> Vec<u8> {
        // autorewritten
        let mut b = vec![0u8; 2048];
        let s = &mut b[1024..];
        for (at, v) in [
            (0, 512u32),
            (4, 1536),
            (24, 2),
            (32, 32768),
            (40, 512),
            (76, 1),
            (96, 0x42),
        ] {
            s[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        s[56..58].copy_from_slice(&0xef53u16.to_le_bytes());
        s[88..90].copy_from_slice(&256u16.to_le_bytes());
        s[104..120].fill(0x11);
        b
    }

    const LINUX_ROOT: &str = "22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n";
    const NO_SWAPS: &str = "Filename\tType\tSize\tUsed\tPriority\n";

    /// The dump of the machine T.
    fn dump(t: &Tree) -> Value {
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let os = bko_holt::osrel::read(&sys);
        bko_holt::report::build(&sys, os.as_ref(), "2026-12-23T00:00:00Z")
    }

    /// The devices load asks about (`only_copy`) before it restores kept
    /// layout KEPT onto the disks HERE, given ARGS.
    fn only_copies(kept: &Value, here: &Tree, args: &str) -> Vec<String> {
        // autorewritten
        let args: Vec<String> = args.split(' ').map(str::to_string).collect();
        let Ok(Parsed::Run(o)) = parse_args(&args) else {
            panic!("{args:?}")
        };
        let sys = Sys::new(here.root(), Box::new(FakeRunner::default()), true);
        let plan = check(&Layout::from_json(kept.clone()).unwrap(), &o, &sys);
        plan.problems
            .iter()
            .filter(|p| p.code == ProblemCode::OnlyCopy)
            .filter_map(|p| p.str_field("dev").map(str::to_string))
            .collect()
    }

    /// QA 22: the way through to load: Windows left out by setup, mounted by a
    /// file manager when the run dumped.  Restored onto the machine's own disks
    /// the plan asks before it wipes them, as it does when nothing had it
    /// mounted, and load makes nothing of it.  So with what setup left out on a
    /// disk that it doesn't record, which no run's dump has: then the list
    /// doesn't name the Windows, and load asks about that too.
    #[test]
    fn what_was_left_out_is_not_wiped_unasked() {
        // autorewritten
        // Linux on disk A, Windows on disk B.
        let two = |name: &str, a: &str, b: &str, mountinfo: &str| {
            let t = Tree::new(name);
            t.debian13();
            for (d, n, img) in [(a, 0, disk(0x83, &ext4())), (b, 16, disk(0x07, &ntfs()))] {
                let (part, devno) = (format!("{d}1"), format!("8:{}", n + 1));
                t.disk(d, &format!("8:{n}"), &img, 512)
                    .partition(d, &part, &devno, 1, 2048, 12288, &img);
            }
            t.file("/proc/self/mountinfo", mountinfo)
                .file("/proc/swaps", NO_SWAPS);
            t
        };
        let mounted =
            "24 22 8:17 / /run/media/m/Windows rw,relatime shared:3 - ntfs3 /dev/sdb1 rw\n";
        for (uuid, path, file_manager, says) in [
            (NTFS, None, "", "sdb1 (ntfs, UUID 0123456789ABCDEF)"),
            (NTFS, None, mounted, "sdb1 (ntfs, UUID 0123456789ABCDEF)"),
            ("on sdc", Some("/data"), "", "/data"),
        ] {
            let left_out = [LeftOut {
                id: LeftOutId::Uuid(uuid.into()),
                path: path.map(str::to_string),
            }];
            let mountinfo = format!("{LINUX_ROOT}{file_manager}");
            let src = two("bkob-stored-src", "sda", "sdb", &mountinfo);
            let here = two("bkob-stored-here", "vdb", "vdc", "");
            let args = "l.json --map sda=vdb --map sdb=vdc --erase /dev/vdb --erase /dev/vdc";
            let kept = stored(&dump(&src), &of(&left_out));
            assert_eq!(texts(kept.arr_at(LEFT_OUT)), [says]);
            let mut asks = vec!["/dev/vdb", "/dev/vdc"];
            if path.is_some() {
                asks.insert(0, "sdb1");
            }
            assert_eq!(only_copies(&kept, &here, args), asks, "{says}");
        }
    }

    /// The dump of a machine with Linux on sda and Intel's RAID on sdb and
    /// sdc, a mirror whose volume md126 is VOLUME, with the partitions that
    /// its table has, if any; MOUNTS and FSTAB have more than `/`.
    fn intel_raid(volume: &[u8], mounts: &str, fstab: &str) -> Value {
        // autorewritten
        let linux = disk(0x83, &ext4());
        let t = Tree::new("bkob-stored-raid");
        t.debian13();
        t.disk("sda", "8:0", &linux, 512)
            .partition("sda", "sda1", "8:1", 1, 2048, 12288, &linux);
        for (d, devno) in [("sdb", "8:16"), ("sdc", "8:32")] {
            t.disk(d, devno, volume, 512);
            for md in ["md126", "md127"] {
                t.file(&format!("/sys/block/{d}/holders/{md}"), "")
                    .file(&format!("/sys/block/{md}/slaves/{d}"), "");
            }
        }
        // The container, and the volume in it.
        t.disk("md127", "9:127", &[], 512)
            .file("/sys/block/md127/md/metadata_version", "external:imsm\n")
            .file("/sys/block/md127/md/level", "\n")
            .file("/sys/block/md127/md/array_state", "inactive\n");
        t.disk("md126", "9:126", volume, 512)
            .file(
                "/sys/block/md126/md/metadata_version",
                "external:/md127/0\n",
            )
            .file("/sys/block/md126/md/level", "raid1\n")
            .file("/sys/block/md126/md/raid_disks", "2\n")
            .file("/sys/block/md126/md/array_state", "active\n")
            .file("/sys/block/md126/md/dev-sdb/slot", "0\n")
            .file("/sys/block/md126/md/dev-sdc/slot", "1\n");
        for n in 0..2 {
            let entry = mbr_entry(&mut volume.to_vec(), n).to_vec();
            let sectors = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap());
            if entry[4] != 0 {
                let number = u32::try_from(n).unwrap() + 1;
                let (name, devno) = (format!("md126p{number}"), format!("259:{n}"));
                let (start, len) = (sectors(8).into(), sectors(12).into());
                t.partition("md126", &name, &devno, number, start, len, volume);
            }
        }
        t.file("/proc/self/mountinfo", format!("{LINUX_ROOT}{mounts}"))
            .file(
                "/etc/fstab",
                format!("/dev/sda1 / ext4 defaults 0 1\n{fstab}"),
            )
            .file("/proc/swaps", NO_SWAPS);
        dump(&t)
    }

    /// QA 22: load can't make Intel's RAID, so it stopped setup, and no
    /// backup was possible.  It goes out with what is on it, once all of that
    /// was left out: the restore leaves its disks alone, and asks before it
    /// erases one for another.  A partition table of theirs would stop it:
    /// the dump has no partitions for it.
    #[test]
    fn firmware_raid_can_be_left_out() {
        // autorewritten
        let parted = windows();
        let mut whole = ntfs();
        whole.resize(8 * MIB, 0);
        let mounted = "24 22 259:0 / /mnt/w rw,relatime shared:3 - ntfs3 /dev/md126p1 rw\n";
        for (volume, mounts, fstab) in [
            (&parted, "", ""),
            (&parted, mounted, ""),
            (&parted, mounted, "/dev/md126p1 /mnt/w ntfs3 nofail 0 0\n"),
            (&whole, "", ""),
        ] {
            let l = intel_raid(volume, mounts, fstab);
            let left_out = leave_all_out(&l);
            let ids: Vec<&LeftOutId> = left_out.iter().map(|l| &l.id).collect();
            assert_eq!(ids, [&uuid(NTFS)]);
            let setup = of(&left_out);
            let mut p = plan(&l, &setup).unwrap();
            assert_eq!(p.entries.len(), 1, "{:?}", p.entries);
            // (Of the bare tree the dump is made of, with no boot loader.)
            p.said
                .retain(|t| !t.contains("initramfs") && !t.contains("boot loader unknown"));
            assert_eq!(p.said.len(), 3, "{:?}", p.said);
            let left_out = |t: &String| t.contains(": left out by setup");
            assert!(p.said.iter().all(left_out), "{:?}", p.said);
            let disks = p.said.iter().filter(|t| t.starts_with("sd"));
            assert_eq!(disks.count(), 2, "{:?}", p.said);

            let kept = stored(&l, &setup);
            assert_eq!(kept.arr_at(MD), []);
            for d in ["sdb", "sdc"].map(|d| device(&kept, d)) {
                assert_eq!(d.get("partition_table"), Some(&Value::Null));
                let held = device(&l, d.get_str("name").unwrap())
                    .get("content")
                    .unwrap();
                let mark = if held.is_null() {
                    &Value::from(true)
                } else {
                    held
                };
                assert_eq!(d.get("left_out"), Some(mark));
            }
            assert_eq!(marked(&mut kept.clone()), ["sdb", "sdc"]);
            let given = Layout::from_json(kept.clone()).unwrap();
            let used = given.disks.iter().filter(|d| d.used);
            assert_eq!(used.map(|d| &*d.name).collect::<Vec<_>>(), ["sda"]);
            let here = Tree::new("bkob-stored-raid-here");
            here.debian13();
            here.disk("vda", "8:0", &disk(0x83, &ext4()), 512)
                .disk("vdb", "8:16", volume, 512)
                .disk("vdc", "8:32", volume, 512);
            let args = "l.json --map sda=vdb --erase /dev/vdb";
            assert_eq!(only_copies(&kept, &here, args), ["/dev/vdb"]);
        }
        // What the system has on it stays, and setup stops on it.
        let l = intel_raid(
            &parted,
            &mounted.replace("/mnt/w", "/home"),
            "/dev/md126p1 /home ntfs3 defaults 0 0\n",
        );
        assert_eq!(uncovered(&l, &NONE).unwrap(), []);
        let t = plan_restorable(&l, &NONE).unwrap_err().text;
        assert!(
            t.contains("\na restore would be refused: md array md126: firmware RAID (metadata external:/md127/0")
                && !t.contains("leave it out"),
            "{t}"
        );
    }

    /// QA 22: firmware RAID goes out only with all that is on it: with one
    /// partition left out it stays, whatever the other holds, but zeros.
    #[test]
    fn firmware_raid_with_something_that_stays() {
        // autorewritten
        let left_out = left([uuid(NTFS)]);
        let setup = of(&left_out);
        let mounted = "24 22 259:1 / /srv rw,relatime shared:3 - ext4 /dev/md126p2 rw\n";
        for (what, second, mounts, stays) in [
            ("mounted", ext4(), mounted, true),
            ("a file system", ext4(), "", true),
            ("not recognised", vec![1; 512], "", true),
            ("zeros", vec![], "", false),
        ] {
            let mut volume = windows();
            // The first ends where the second begins.
            partition(&mut volume, 0, 0x07, 2048, 8192);
            partition(&mut volume, 1, 0x83, 10240, 4096);
            volume[5 * MIB..5 * MIB + second.len()].copy_from_slice(&second);
            let l = intel_raid(&volume, mounts, "");
            let l = blank::marked(l, &mut |_| second.is_empty());
            let out = coverage::left_out(&coverage::devices(&l), &setup);
            assert_eq!(out.contains("md126"), !stays, "{what}: {out:?}");
            let kept = stored(&l, &setup);
            assert_eq!(!kept.arr_at(MD).is_empty(), stays, "{what}");
        }
    }
}
