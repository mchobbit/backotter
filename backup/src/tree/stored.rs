//! The layout a backup keeps in its system.json (docs/design/bko-backup.md,
//! "system.json"): the dump, with what setup left out as if nothing had it
//! mounted or open.
//!
//! Something may have, during a run: a file manager mounts the Windows
//! partition, somebody opens an old LUKS container.  The dump then has it
//! among its backup sources, though the backup doesn't (`drop_left_out`), and
//! load would take what it held for restored: it would make it anew on its
//! own disk without the question it asks of one nothing had mounted.  The
//! rescue stick's load may be older than this tool, so the layout itself
//! must be right.

use super::coverage::{self, Out};
use super::sources::{LabelPool, label_pools, pool_of};
use super::{Setup, blank, judge, left_out_by, restorable};
use crate::config::Config;
use bko_holt::json::Value;
use bko_holt::load;
use std::collections::BTreeSet;

const SOURCES: &[&str] = &["storage", "backup_sources"];
const GROUPS: &[&str] = &["storage", "lvm", "volume_groups"];
const LABELS: &[&str] = &["storage", "zfs", "pools_from_labels"];
const DATASETS: &[&str] = &["storage", "zfs", "tools", "datasets"];
const BTRFS: &[&str] = &["storage", "btrfs"];
const HEADERS: &[&str] = &["storage", "luks_headers"];
const DEVICES: [&str; 5] = [
    "disks",
    "md_arrays",
    "dm_devices",
    "loop_devices",
    "other_devices",
];
/// What every load takes on a device that nothing has mounted or open
/// (`taken`).
const TAKEN: &[&str] = &[
    "ext2",
    "ext3",
    "ext4",
    "xfs",
    "xfs_external_log",
    "btrfs",
    "f2fs",
    "bcachefs",
    "nilfs2",
    "jfs",
    "vfat",
    "msdos",
    "ntfs",
    "exfat",
    "swap",
    "crypto_LUKS",
    "linux_raid_member",
    "LVM2_member",
];

/// Whether every load takes content C there.  One from before the mark
/// refuses the rest, though it would make none of it: GELI, another system's
/// file system, a pool that isn't imported.
fn taken(c: &Value) -> bool {
    let yes = |k: &str| c.get(k).and_then(Value::as_bool) == Some(true);
    // (Bcachefs's, and JFS's.)
    c.get_str("type").is_some_and(|t| TAKEN.contains(&t))
        && !yes("encrypted")
        && !yes("external_log")
}

/// `stored` for a run on a machine whose setup wrote CONFIG, of LAYOUT as the
/// run judges it (`blank::marked`), without those marks.  What the run of a
/// setup from before `Config::asked_all` only says (`plan_run`; any other is
/// refused for it) is marked `left_out` too.
pub fn of_run(layout: &Value, config: &Config) -> Value {
    let left_out = left_out_by(config);
    let setup = Setup::with(config, &left_out);
    let said = judge(layout, &setup).map(|(_, r)| r.unasked_on);
    let mut l = kept(layout, &setup, &said.unwrap_or_default());
    if let Value::Obj(top) = &mut l {
        top.retain(|(k, _)| !blank::MARKS.contains(&k.as_str()));
    }
    l
}

/// LAYOUT, a dump, as a backup made under SETUP keeps it.
///
/// What is only there while something left out is open (a mapping, an array,
/// a volume, an imported pool) isn't in it, as it wasn't when setup dumped.
/// What stays of it is marked `left_out`: by that load asks before it erases
/// what it was (`load/left_out.rs`), and says what comes back empty.  What a
/// load refuses to find (`taken`, `not_refused`) and what a disk of firmware
/// RAID shows of it aren't there: the device holds nothing but the mark,
/// which says what it held.  Nor is a closed volume group that load can't
/// make.  A volume that every run says, as setup has no name to leave it out
/// by, is marked too (`coverage::unnamed`); so are a dataset and an old pool
/// that setup doesn't ask about (`coverage::only_said`, `old_pool`).  A disk
/// with something left out on it, and nothing mounted, has no partition
/// table if the dump has no partitions for it, as of one that firmware RAID
/// or a multipath mapping has, or of a file system whose boot sector looks
/// like an MBR: load would stop at a table without partitions, the targets
/// wiped.  It is in `left_out_table`, by which load knows the disk.  So is an
/// MBR that what is open on the disk has, too (a multipath mapping, an array
/// with its metadata at its end), whatever is on it: load refuses one without
/// partitions, and it is that one's.  But a member of an array that stays
/// keeps the array's GPT: the dump says nothing else of it, by which load
/// would make it.  What the dump warned that load refuses, for what isn't in
/// the layout any more, isn't there either.
/// `storage.topology`, a text for people, stays the dump's.
pub fn stored(layout: &Value, setup: &Setup<'_>) -> Value {
    kept(layout, setup, &BTreeSet::new())
}

/// `stored`, with the devices SAID, which a run only says, marked too.
#[allow(clippy::too_many_lines, reason = "the layout, list by list")]
fn kept(layout: &Value, setup: &Setup<'_>, said: &BTreeSet<String>) -> Value {
    let devs = coverage::devices(layout);
    let out = Out::of(layout, &devs, setup);
    let gone: BTreeSet<&str> = devs
        .iter()
        .filter(|d| out.gone(d))
        .map(|d| d.name.as_str())
        .collect();
    let gone = |dev: Option<&str>| dev.is_some_and(|d| gone.contains(d));
    let left = |dev: Option<&str>| dev.is_some_and(|d| out.devices.contains(d));
    let mounted = |m: &Value| {
        let dev = m.get_str("device");
        let hint = m.str_at(&["mount", "device"]);
        out.mount(m.get_str("fstype"), m.get_str("source"), dev.or(hint))
    };
    let mut l = layout.clone();
    // `/` stays in the tree whatever the config says (`drop_left_out`).
    let mut sources = layout.arr_at(SOURCES).iter();
    if sources.any(|s| s.get_str("path") == Some("/") && mounted(s)) {
        return l;
    }
    drop_from(&mut l, SOURCES, &mounted);
    let bare: BTreeSet<&str> = coverage::each(layout)
        .into_iter()
        .filter_map(|(d, _)| Some((d.get_str("name")?, d.get("content"))))
        .filter(|(d, c)| !c.is_some_and(taken) || coverage::raid_member(d, &devs))
        .map(|(d, _)| d)
        .filter(|d| left(Some(d)) && !gone(Some(d)))
        .collect();
    // An older load asks about what it doesn't recognise by its mount.
    let asks = |m: &Value| m.get_str("device").is_some_and(|d| bare.contains(d));
    drop_from(&mut l, &["storage", "mounts"], &|m| mounted(m) && !asks(m));
    drop_from(&mut l, &["storage", "swaps"], &|s| {
        left(s.get_str("device"))
    });
    drop_from(&mut l, &["boot", "esps"], &|e| {
        left(e.get_str("device")) && e.get_str("mounted_at").is_some()
    });
    let unnamed: BTreeSet<&str> = devs
        .iter()
        .filter(|d| coverage::unnamed(d, &devs))
        .map(|d| d.name.as_str())
        .collect();
    let pools = label_pools(layout);
    let old: BTreeSet<&str> = devs
        .iter()
        .filter(|d| coverage::old_pool(d, &pools))
        .map(|d| d.name.as_str())
        .collect();
    let marked =
        |d: &str| unnamed.contains(d) || old.contains(d) || said.contains(d) || left(Some(d));
    let stays = devs.iter().filter(|d| d.mounted && !marked(&d.name));
    let stays = coverage::beneath(&devs, stays);
    let lost = coverage::beneath(&devs, devs.iter().filter(|d| marked(&d.name)));
    // (Of one that has the array's GPT the dump says nothing else.)
    let arrays = layout.arr_at(&["storage", "md_arrays"]).iter();
    let members: BTreeSet<&str> = arrays
        .filter(|a| !gone(a.get_str("name")))
        .flat_map(|a| a.arr_at(&["slaves"]))
        .filter_map(Value::as_str)
        .filter(|d| !coverage::raid_member(d, &devs))
        .collect();
    // (An MBR that what is open on the disk has, too.  Firmware RAID, which
    // load refuses, is known by its disks.)
    let all = coverage::each(layout);
    let shown = |d: &Value| {
        let over = |h: &Value| all.iter().find(|(o, _)| o.get_str("name") == h.as_str());
        let same = |h: &Value| over(h).is_some_and(|(o, _)| coverage::mbr(o) == coverage::mbr(d));
        coverage::mbr(d).is_some() && d.arr_at(&["holders"]).iter().any(same)
    };
    let shown: BTreeSet<&str> = all
        .iter()
        .filter(|(d, _)| shown(d))
        .filter_map(|(d, _)| d.get_str("name"))
        .filter(|d| !coverage::raid_member(d, &devs))
        .collect();
    let shut = |d: &mut Value| {
        let Some(name) = d.get_str("name").map(str::to_string) else {
            return;
        };
        if marked(&name) {
            // (What it is, which the dump doesn't say.)
            let volume = layout.at(&["bitlocker", &name]).cloned();
            d.put("left_out", volume.unwrap_or(Value::from(true)));
        }
        if left(Some(&name)) {
            if bare.contains(name.as_str()) {
                hide(d);
            }
            drop_from(d, &["mounted_at"], &|_| true);
        }
        drop_from(d, &["holders"], &|h| gone(h.as_str()));
        let table = d.get("partition_table").filter(|t| !t.is_null()).cloned();
        let unseen = d.arr_at(&["partitions"]).is_empty();
        let member = members.contains(name.as_str()) && d.get("content").is_none_or(Value::is_null);
        let out = lost.contains(name.as_str()) && !stays.contains(name.as_str()) && !member;
        let out = out || shown.contains(name.as_str());
        if let (Some(table), true) = (table, unseen && out) {
            d.put("partition_table", Value::Null);
            d.put("left_out_table", table);
        }
    };
    for at in DEVICES.map(|k| ["storage", k]) {
        drop_from(&mut l, &at, &|d| gone(d.get_str("name")));
        for d in each(&mut l, &at) {
            shut(d);
            each(d, &["partitions"]).for_each(shut);
        }
    }
    drop_from(&mut l, &["storage", "xfs_external_logs"], &|x| {
        gone(x.get_str("filesystem_device"))
    });
    // (The dump has no list of headers when it kept none.  A disk of firmware
    // RAID shows a volume on it, whose header has the same file name.)
    let unused = |h: &Value| {
        let dev = h.get_str("device");
        gone(dev) || dev.is_some_and(|d| bare.contains(d))
    };
    let headers = layout.arr_at(HEADERS);
    if !headers.is_empty() && headers.iter().all(unused) {
        if let Some(Value::Obj(storage)) = l.at_mut(&["storage"]) {
            storage.retain(|(k, _)| k != "luks_headers");
        }
    }
    drop_from(&mut l, HEADERS, &unused);
    let forget = |v: &mut Value, k: &str| {
        if gone(v.get_str(k)) {
            v.put(k, Value::Null);
        }
    };
    for at in [
        &["storage", "fstab"][..],
        &["storage", "crypttab"],
        &["storage", "dmcrypt", "entries"],
    ] {
        each(&mut l, at).for_each(|e| forget(e, "resolves_to"));
    }
    // A group is known by any of its physical volumes, a pool by its labels.
    // (Load's pvcreate fails for one that isn't there.)
    drop_from(&mut l, GROUPS, &|g| {
        let pvs = g.arr_at(&["physical_volumes"]).iter();
        let (on, missing): (Vec<_>, Vec<_>) = pvs
            .map(|p| p.get_str("device"))
            .partition(|d| d.is_some() && !gone(*d));
        !missing.is_empty()
            && on.iter().all(|d| left(*d))
            && on.iter().chain(&missing).any(|d| left(*d))
    });
    for g in each(&mut l, GROUPS) {
        each(g, &["physical_volumes"]).for_each(|p| forget(p, "device"));
        each(g, &["logical_volumes"]).for_each(|v| forget(v, "active_device"));
    }
    drop_from(&mut l, LABELS, &|p| {
        let on = p.arr_at(&["member_devices"]);
        let has = |dev: &String| on.iter().any(|d| d.as_str() == Some(dev));
        let it = |q: &LabelPool| p.get_str("name") == Some(&q.name) && q.on.iter().all(has);
        out.labels.iter().any(it) || !on.is_empty() && on.iter().all(|d| gone(d.as_str()))
    });
    for p in each(&mut l, LABELS) {
        drop_from(p, &["member_devices"], &|d| gone(d.as_str()));
    }
    let of_pool = |v: &Value| {
        v.get_str("name")
            .is_some_and(|n| out.pools.contains(pool_of(n)))
    };
    drop_from(
        &mut l,
        &["storage", "zfs", "tools", "imported_pools"],
        &of_pool,
    );
    drop_from(&mut l, DATASETS, &of_pool);
    let said = coverage::only_said(layout, &devs);
    for d in each(&mut l, DATASETS) {
        if d.get_str("name").is_some_and(|n| out.dataset(n)) {
            d.put("left_out", Value::from(true));
            if d.get_str("mounted") == Some("yes") {
                d.put("mounted", "no");
            }
        } else if d.get_str("name").is_some_and(|n| said.contains(n)) {
            d.put("left_out", Value::from(true));
        }
    }
    if let Some(Value::Obj(cache)) = l.at_mut(&["storage", "zfs", "zpool_cache"]) {
        cache.retain(|(n, _)| !out.pools.contains(n));
    }
    drop_from(&mut l, BTRFS, &|f| {
        f.arr_at(&["devices"]).iter().any(|d| gone(d.as_str()))
    });
    each(&mut l, BTRFS)
        .filter(|f| f.arr_at(&["devices"]).iter().any(|d| left(d.as_str())))
        .for_each(unmounted);
    // (The dump names firmware RAID in one.)
    drop_from(&mut l, &["warnings"], &|w| {
        gone(w.as_str().and_then(|w| w.split(' ').next()))
    });
    let kept = out.devices.iter().map(String::as_str);
    let mut l = not_refused(l, &kept.filter(|d| !gone(Some(d))).collect());
    // Load doesn't refuse the layout any more for what isn't in it.
    let refused = load::refusals_warned(&l);
    let mut over = load::refusals_warned(layout);
    over.retain(|w| !refused.contains(w));
    drop_from(&mut l, &["warnings"], &|w| {
        w.as_str().is_some_and(|w| over.iter().any(|o| o == w))
    });
    l
}

/// L, without what load refuses it for of DEVS: a closed volume group on them
/// alone (an LV that is RAID, a cache, a snapshot), whose physical volumes
/// stay, and the content of one (an XFS with a realtime section, a feature it
/// can't name).
fn not_refused(mut l: Value, devs: &BTreeSet<&str>) -> Value {
    if devs.is_empty() {
        return l;
    }
    let mut n = restorable::refusals(&l);
    let on_them = |g: &&Value| {
        let pvs = g.arr_at(&["physical_volumes"]).iter();
        let mut on = pvs.filter_map(|p| p.get_str("device")).peekable();
        on.peek().is_some() && on.all(|d| devs.contains(d))
    };
    let groups: Vec<Value> = l.arr_at(GROUPS).iter().filter(on_them).cloned().collect();
    for g in groups {
        l = if_fewer(l, &mut n, |l| drop_from(l, GROUPS, &|x| *x == g));
    }
    for dev in devs {
        l = if_fewer(l, &mut n, |l| {
            for at in DEVICES.map(|k| ["storage", k]) {
                for d in each(l, &at) {
                    let is = |d: &&mut Value| d.get_str("name") == Some(dev);
                    each(d, &["partitions"]).filter(is).for_each(hide);
                    Some(d).filter(is).into_iter().for_each(hide);
                }
            }
        });
    }
    l
}

/// L with CHANGE, when load then has fewer problems with it than N.
fn if_fewer(l: Value, n: &mut usize, change: impl FnOnce(&mut Value)) -> Value {
    if *n == 0 {
        return l;
    }
    let mut new = l.clone();
    change(&mut new);
    let m = restorable::refusals(&new);
    if m < *n {
        *n = m;
        return new;
    }
    l
}

/// Leaves what D, which is marked, holds to its mark.
fn hide(d: &mut Value) {
    if let Some(held) = d.get("content").filter(|c| !c.is_null()).cloned() {
        d.put("left_out", held);
        d.put("content", Value::Null);
    }
}

/// Takes the entries that are OUT from V's list AT.
fn drop_from(v: &mut Value, at: &[&str], out: &dyn Fn(&Value) -> bool) {
    if let Some(a) = v.at_mut(at).and_then(Value::as_array_mut) {
        a.retain(|x| !out(x));
    }
}

/// The entries of V's list AT.
fn each<'a>(v: &'a mut Value, at: &[&str]) -> std::slice::IterMut<'a, Value> {
    v.at_mut(at)
        .and_then(Value::as_array_mut)
        .map(|a| a.iter_mut())
        .unwrap_or_default()
}

/// F, a btrfs of `storage.btrfs`, as the dump has one nothing mounts.
fn unmounted(f: &mut Value) {
    let Value::Obj(kv) = f else {
        return;
    };
    for (k, v) in kv {
        match k.as_str() {
            "uuid" | "label" | "devices" => {}
            "mounted" => *v = Value::from(false),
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
    use bko_holt::load::codes::ProblemCode;
    use bko_holt::load::layout::Layout;
    use bko_holt::load::{Parsed, parse_args};
    use bko_holt::sys::{FakeRunner, Sys};
    use bko_holt::testutil::Tree;

    const DATA: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
    const PARTS: &[&str] = &["storage", "disks", "0", "partitions"];
    const DISKS: &[&str] = &["storage", "disks"];
    const MD: &[&str] = &["storage", "md_arrays"];
    const DM: &[&str] = &["storage", "dm_devices"];
    const POOLS: &[&str] = &["storage", "zfs", "tools", "imported_pools"];
    const MOUNTS: &[&str] = &["storage", "mounts"];
    const SWAPS: &[&str] = &["storage", "swaps"];
    const XFS_LOGS: &[&str] = &["storage", "xfs_external_logs"];
    const FSTAB: &[&str] = &["storage", "fstab"];
    const ESPS: &[&str] = &["boot", "esps"];

    /// One thing the dump writes: the list it is in, and its entry.
    type Item = (&'static [&'static str], String);

    /// Debian's layout with ITEMS too; its zpool.cache names POOLS.
    fn with(items: &[Item], pools: &[&str]) -> Value {
        let mut l = corpus("debian13-4kn");
        let json = |t: &str| bko_holt::json::parse(t).unwrap();
        let zfs = l.at_mut(&["storage", "zfs"]).unwrap();
        zfs.put("tools", json(r#"{"imported_pools": [], "datasets": []}"#));
        let cache: Vec<String> = pools.iter().map(|p| format!(r#""{p}": {{}}"#)).collect();
        zfs.put("zpool_cache", json(&format!("{{{}}}", cache.join(","))));
        for (at, item) in items {
            if *at == HEADERS && l.at(HEADERS).is_none() {
                l.at_mut(&["storage"])
                    .unwrap()
                    .put("luks_headers", Value::Arr(Vec::new()));
            }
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

    /// A device-mapper device, md array or ZFS volume on SLAVES, open as
    /// HOLDERS, with PARTITIONS.
    fn stacked(name: &str, link: &str, slaves: &str, holders: &str, content: &str) -> String {
        let kind = match &name[..2] {
            "zd" => "disk",
            k => k,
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

    /// What the dump has of SOURCE mounted at AT, on device DEV.
    fn mounted(dev: &str, source: &str, ty: &str, at: &str) -> [Item; 2] {
        let dev = match dev {
            "" => "null".to_string(),
            d => format!("{d:?}"),
        };
        [
            (
                MOUNTS,
                format!(
                    r#"{{"target": "{at}", "source": "{source}", "fstype": "{ty}", "device": {dev}, "root": "/", "options": "rw"}}"#
                ),
            ),
            (
                SOURCES,
                format!(
                    r#"{{"path": "{at}", "from": "{at}", "device": {dev}, "fstype": "{ty}", "source": "{source}", "subvol": null}}"#
                ),
            ),
        ]
    }

    /// A pool with its label on DEV.
    fn label(name: &str, guid: &str, dev: &str) -> Item {
        let l = format!(
            r#"{{"name": "{name}", "pool_guid": "{guid}", "state": 1, "member_devices": ["{dev}"]}}"#
        );
        (LABELS, l)
    }

    fn imported(name: &str, guid: &str) -> Item {
        let p = format!(
            r#"{{"name": "{name}", "properties": {{"guid": "{guid}"}}, "features": {{}}}}"#
        );
        (POOLS, p)
    }

    fn dataset(name: &str, ty: &str, mountpoint: &str, mounted: &str) -> Item {
        let d = format!(
            r#"{{"name": "{name}", "type": "{ty}", "mountpoint": "{mountpoint}", "canmount": "on", "mounted": "{mounted}"}}"#
        );
        (DATASETS, d)
    }

    fn fstab(spec: &str, file: &str, dev: &str) -> Item {
        let e = format!(
            r#"{{"spec": "{spec}", "file": "{file}", "type": "ext4", "options": "noauto", "resolves_to": {dev}}}"#
        );
        (FSTAB, e)
    }

    fn group(name: &str, pv: &str, lvs: &str) -> Item {
        let g = format!(
            r#"{{"name": "{name}", "id": "{name}", "extent_size_bytes": 4194304,
                "physical_volumes": [{{"name": "pv0", "id": "{name}-pv", "device": "{pv}"}}], "logical_volumes": [{lvs}]}}"#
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

    /// Something setup left out: its name here, what it is left out by, what
    /// the dump has of it while nothing has it mounted or open, and while
    /// something has, with the pools zpool.cache has then.
    struct Kind {
        what: &'static str,
        ids: Vec<LeftOutId>,
        shut: Vec<Item>,
        open: Vec<Item>,
        pools: &'static [&'static str],
    }

    #[allow(clippy::too_many_lines)]
    fn kinds() -> Vec<Kind> {
        let uuid = |u: &str| LeftOutId::Uuid(u.into());
        let luks = |u: &str| holds("crypto_LUKS", "crypto", u);
        let pv = |u: &str| holds("LVM2_member", "raid", u);
        let member = |n: u32, holders: &str| {
            part(
                n,
                DATA,
                &holds("linux_raid_member", "raid", "md-1"),
                holders,
            )
        };
        let vdev = |guid: &str| holds("zfs_member", "filesystem", guid);
        let windows = part(21, DATA, &fs("ntfs", "01D8"), "");
        let esp = part(29, ESP, &fs("vfat", "ABCD-1234"), "");
        let photos = part(28, DATA, &fs("btrfs", "b-1"), "");
        let btrfs = |now: &str| {
            (
                BTRFS,
                format!(r#"{{"uuid": "b-1", "label": "photos", "devices": ["vda28"], {now}}}"#),
            )
        };
        let array = stacked("md7", "/dev/md/old", r#""vda24", "vda25""#, "", "null");
        let volume = stacked(
            "dm-20",
            "/dev/mapper/sys-data",
            r#""vda3""#,
            "",
            &fs("ext4", "e-9"),
        );
        let md7p1 =
            at(&part(1, DATA, &fs("ext4", "e-3"), ""), "/mnt/array").replace("vda1", "md7p1");
        vec![
            Kind {
                what: "a Windows partition",
                ids: vec![uuid("01d8")],
                shut: vec![(PARTS, windows.clone())],
                open: [
                    vec![(PARTS, at(&windows, "/run/media/m/Windows"))],
                    mounted("vda21", "/dev/vda21", "fuseblk", "/run/media/m/Windows").to_vec(),
                ]
                .concat(),
                pools: &[],
            },
            Kind {
                what: "a LUKS container with an LVM group in it",
                ids: vec![uuid("l-1")],
                shut: vec![
                    (PARTS, part(22, DATA, &luks("l-1"), "")),
                    header("vda22"),
                    fstab("/dev/old/root", "/mnt/old", "null"),
                ],
                open: [
                    vec![
                        (PARTS, part(22, DATA, &luks("l-1"), r#""dm-7""#)),
                        header("vda22"),
                        (
                            DM,
                            stacked("dm-7", "/dev/mapper/old", r#""vda22""#, r#""dm-8", "dm-9""#, &pv("old-pv")),
                        ),
                        (
                            DM,
                            at(
                                &stacked("dm-8", "/dev/mapper/old-root", r#""dm-7""#, "", &fs("ext4", "e-1")),
                                "/mnt/old",
                            ),
                        ),
                        (
                            DM,
                            stacked("dm-9", "/dev/mapper/old-swap", r#""dm-7""#, "", &holds("swap", "other", "s-1")),
                        ),
                        group(
                            "old",
                            "dm-7",
                            &[lv("root", r#""dm-8""#), lv("swap", r#""dm-9""#)].join(","),
                        ),
                        (
                            SWAPS,
                            r#"{"file": "/dev/dm-9", "type": "partition", "device": "dm-9"}"#.into(),
                        ),
                        fstab("/dev/old/root", "/mnt/old", r#""dm-8""#),
                    ],
                    mounted("dm-8", "/dev/mapper/old-root", "ext4", "/mnt/old").to_vec(),
                ]
                .concat(),
                pools: &[],
            },
            Kind {
                what: "an LVM physical volume",
                ids: vec![uuid("data-pv")],
                shut: vec![
                    (PARTS, part(23, DATA, &pv("data-pv"), "")),
                    group(
                        "data",
                        "vda23",
                        &["srv", "log", "home"].map(|n| lv(n, "null")).join(","),
                    ),
                ],
                open: [
                    vec![
                        (
                            PARTS,
                            part(23, DATA, &pv("data-pv"), r#""dm-10", "dm-12", "dm-13""#),
                        ),
                        (
                            DM,
                            at(
                                &stacked("dm-10", "/dev/mapper/data-srv", r#""vda23""#, "", &fs("xfs", "x-1")),
                                "/mnt/srv",
                            ),
                        ),
                        (
                            DM,
                            stacked("dm-12", "/dev/mapper/data-log", r#""vda23""#, "", &holds("xfs_external_log", "other", "")),
                        ),
                        (
                            XFS_LOGS,
                            r#"{"filesystem_uuid": "x-1", "filesystem_device": "dm-10", "log_device": "dm-12"}"#.into(),
                        ),
                        (
                            DM,
                            stacked("dm-13", "/dev/mapper/data-home", r#""vda23""#, "", &luks("l-3")),
                        ),
                        header("dm-13"),
                        group(
                            "data",
                            "vda23",
                            &[("srv", "10"), ("log", "12"), ("home", "13")]
                                .map(|(n, d)| lv(n, &format!(r#""dm-{d}""#)))
                                .join(","),
                        ),
                    ],
                    mounted("dm-10", "/dev/mapper/data-srv", "xfs", "/mnt/srv").to_vec(),
                ]
                .concat(),
                pools: &[],
            },
            Kind {
                what: "an md array of partitions",
                ids: vec![uuid("md-1")],
                shut: vec![(PARTS, member(24, "")), (PARTS, member(25, ""))],
                open: [
                    vec![
                        (PARTS, member(24, r#""md7""#)),
                        (PARTS, member(25, r#""md7""#)),
                        (
                            MD,
                            array.replace(r#""partitions": []"#, &format!(r#""partitions": [{md7p1}]"#)),
                        ),
                    ],
                    mounted("md7p1", "/dev/md7p1", "ext4", "/mnt/array").to_vec(),
                ]
                .concat(),
                pools: &[],
            },
            Kind {
                what: "a ZFS pool with a volume",
                ids: vec![LeftOutId::Dataset("my tank".into())],
                shut: vec![
                    (PARTS, part(26, DATA, &vdev("77"), "")),
                    label("my tank", "77", "vda26"),
                ],
                open: [
                    vec![
                        (PARTS, part(26, DATA, &vdev("77"), "")),
                        label("my tank", "77", "vda26"),
                        imported("my tank", "77"),
                        dataset("my tank", "filesystem", "/tank", "yes"),
                        dataset("my tank/vm", "volume", "-", "-"),
                        (
                            DISKS,
                            at(
                                &stacked("zd0", "/dev/zvol/my+tank/vm", "", "", &fs("ext4", "e-2")),
                                "/mnt/vm",
                            ),
                        ),
                    ],
                    mounted("", "my tank", "zfs", "/tank").to_vec(),
                    mounted("zd0", "/dev/zd0", "ext4", "/mnt/vm").to_vec(),
                ]
                .concat(),
                pools: &["my tank"],
            },
            Kind {
                what: "a LUKS container with a ZFS pool in it",
                ids: vec![uuid("l-2")],
                shut: vec![(PARTS, part(27, DATA, &luks("l-2"), ""))],
                open: [
                    vec![
                        (PARTS, part(27, DATA, &luks("l-2"), r#""dm-11""#)),
                        (DM, stacked("dm-11", "/dev/mapper/vault", r#""vda27""#, "", &vdev("88"))),
                        label("vault", "88", "dm-11"),
                        imported("vault", "88"),
                        dataset("vault", "filesystem", "/vault", "yes"),
                        // Not mounted (canmount=on): a kept one is read for the run.
                        dataset("vault/a", "filesystem", "/vault/a", "no"),
                    ],
                    mounted("", "vault", "zfs", "/vault").to_vec(),
                ]
                .concat(),
                pools: &["vault"],
            },
            Kind {
                what: "a btrfs",
                ids: vec![uuid("b-1")],
                shut: vec![
                    (PARTS, photos.clone()),
                    btrfs(
                        r#""mounted": false, "features": null, "allocation_profiles": null, "mounted_subvolumes": [],
                           "subvolumes": null, "default_subvolume": null, "top_level": null, "quota_enabled": null, "qgroups": null"#,
                    ),
                ],
                open: [
                    vec![
                        (PARTS, at(&photos, "/mnt/photos")),
                        btrfs(
                            r#""mounted": true, "features": ["skinny_metadata"], "allocation_profiles": {"data": "single"},
                               "mounted_subvolumes": [{"target": "/mnt/photos", "subvol": "/@"}],
                               "subvolumes": [{"path": "@", "id": 256, "properties": {}}], "default_subvolume": {"id": 5},
                               "top_level": {}, "quota_enabled": false, "qgroups": null"#,
                        ),
                    ],
                    mounted("vda28", "/dev/vda28", "btrfs", "/mnt/photos").to_vec(),
                ]
                .concat(),
                pools: &[],
            },
            Kind {
                what: "a file system on a volume of the system's group",
                ids: vec![uuid("e-9")],
                shut: vec![(DM, volume.clone())],
                open: [
                    vec![(DM, at(&volume, "/mnt/lv"))],
                    mounted("dm-20", "/dev/mapper/sys-data", "ext4", "/mnt/lv").to_vec(),
                ]
                .concat(),
                pools: &[],
            },
            Kind {
                what: "a second EFI system partition",
                ids: vec![uuid("ABCD-1234")],
                shut: vec![(PARTS, esp.clone())],
                open: [
                    vec![
                        (PARTS, at(&esp, "/mnt/esp")),
                        (
                            ESPS,
                            r#"{"device": "vda29", "mounted_at": "/mnt/esp", "contents": {"files": []}}"#.into(),
                        ),
                    ],
                    mounted("vda29", "/dev/vda29", "vfat", "/mnt/esp").to_vec(),
                ]
                .concat(),
                pools: &[],
            },
        ]
    }

    /// The devices of L marked as left out, whose marks it takes away; what a
    /// mark says they held is their content again.
    fn marked(l: &mut Value) -> Vec<String> {
        let mut out = Vec::new();
        for at in [DISKS, MD, DM] {
            for d in each(l, at) {
                let parts = each(d, &["partitions"]);
                for p in parts {
                    out.extend(unmark(p));
                }
                out.extend(unmark(d));
            }
        }
        out
    }

    fn unmark(d: &mut Value) -> Option<String> {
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
        let plain = plan(&corpus("debian13-4kn"), &NONE).unwrap();
        for k in kinds() {
            // A pool is none there (`a_left_out_pool_is_only_a_mark`).
            let pool = matches!(k.ids[..], [LeftOutId::Dataset(_)]);
            let left_out: Vec<LeftOut> = k
                .ids
                .into_iter()
                .map(|id| LeftOut { id, path: None })
                .collect();
            let setup = Setup {
                left_out: &left_out,
                target_uuid: None,
            };
            let (mut shut, open) = (with(&k.shut, &[]), with(&k.open, k.pools));
            assert_eq!(
                plan(&open, &setup).unwrap().entries,
                plain.entries,
                "{}",
                k.what
            );
            let mut kept = stored(&shut, &setup);
            assert_eq!(stored(&open, &setup).pretty(), kept.pretty(), "{}", k.what);
            let left: Vec<String> = k
                .shut
                .iter()
                .filter(|(at, _)| [PARTS, DM].contains(at))
                .filter_map(|(_, p)| Some(bko_holt::json::parse(p).ok()?.get_str("name")?.into()))
                .collect();
            assert_eq!(marked(&mut kept), left, "{}", k.what);
            drop_from(&mut shut, LABELS, &|_| pool);
            assert_eq!(kept, shut, "{}", k.what);
            // What setup didn't leave out stays as the dump has it.
            assert_eq!(stored(&open, &NONE), open, "{}", k.what);
        }
    }

    /// What bko-holt doesn't recognise keeps its mount in the layout (not as a
    /// backup source): by that a load that doesn't know the mark asks.
    #[test]
    fn a_left_out_one_nothing_recognises_keeps_its_mount() {
        let mac = part(21, DATA, "null", "");
        let at_mac = "/run/media/m/Mac";
        let left_out = [LeftOut {
            id: LeftOutId::Partuuid("bc000000-0000-4000-8000-000000000021".into()),
            path: None,
        }];
        let setup = Setup {
            left_out: &left_out,
            target_uuid: None,
        };
        let shut = with(&[(PARTS, mac.clone())], &[]);
        let mut open = vec![(PARTS, at(&mac, at_mac))];
        let [mount, source] = mounted("vda21", "/dev/vda21", "hfsplus", at_mac);
        open.extend([mount.clone(), source]);
        let mut kept = stored(&with(&open, &[]), &setup);
        assert_eq!(marked(&mut kept), ["vda21"]);
        assert_eq!(kept, with(&[(PARTS, mac), mount], &[]));
        assert_eq!(marked(&mut stored(&shut, &setup)), ["vda21"]);
    }

    /// A dataset left out of a pool that stays is marked, with those under
    /// it; the pool and its other datasets stay as the dump has them.
    #[test]
    fn a_dataset_of_a_kept_pool() {
        let left_out = [LeftOut {
            id: LeftOutId::Dataset("tank/big".into()),
            path: None,
        }];
        let setup = Setup {
            left_out: &left_out,
            target_uuid: None,
        };
        let vdev = holds("zfs_member", "filesystem", "77");
        let tank = |big: &str| {
            let mut items = vec![
                (PARTS, part(26, DATA, &vdev, "")),
                label("tank", "77", "vda26"),
                imported("tank", "77"),
                dataset("tank", "filesystem", "/tank", "yes"),
                dataset("tank/big", "filesystem", "/tank/big", big),
                dataset("tank/big/a", "filesystem", "/tank/big/a", big),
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
            let sets = each(&mut kept, DATASETS);
            assert_eq!(
                sets.filter_map(unmark).collect::<Vec<_>>(),
                ["tank/big", "tank/big/a"]
            );
            assert_eq!(kept.pretty(), shut.pretty());
            let p = plan(l, &setup).unwrap();
            let of_tank = p.entries.iter().filter(|e| e.path.starts_with("/tank"));
            assert_eq!(of_tank.map(|e| &e.path[..]).collect::<Vec<_>>(), ["/tank"]);
        }
    }

    /// QA 22: a pool left out, by its GUID or its name, is none in the layout
    /// a run keeps, whether something has it imported then or not: a load from
    /// before the mark refuses one that isn't imported, with no way through,
    /// and makes one that is anew, empty.  Its devices hold nothing there, and
    /// their marks say what they held.
    #[test]
    fn a_left_out_pool_is_only_a_mark() {
        let vdev = holds("zfs_member", "filesystem", "77");
        let on = |n| (PARTS, part(n, DATA, &vdev, ""));
        // One of its devices holds something else since: its files are kept.
        let srv = (PARTS, at(&part(28, DATA, &fs("ext4", "e-1"), ""), "/srv"));
        let labels = r#"{"name": "tank", "pool_guid": "77", "state": 0, "member_devices": ["vda26", "vda27", "vda28"]}"#;
        let mut shut = vec![on(26), on(27), srv, (LABELS, labels.to_string())];
        shut.extend(mounted("vda28", "/dev/vda28", "ext4", "/srv"));
        let mut open = shut.clone();
        let vm = stacked("zd0", "/dev/zvol/tank/vm", "", "", &fs("ext4", "e-2"));
        open.extend([
            imported("tank", "77"),
            dataset("tank", "filesystem", "/tank", "yes"),
            dataset("tank/vm", "volume", "-", "-"),
            (DISKS, vm),
        ]);
        open.extend(mounted("", "tank", "zfs", "/tank"));
        let (shut, open) = (with(&shut, &[]), with(&open, &["tank"]));
        let tank = LeftOutId::Pool {
            name: "tank".into(),
            guid: "77".into(),
        };
        let refused = |l: &Value, s: &Setup<'_>| {
            let all = restorable::refused(l, &coverage::devices(l), s).list;
            all.into_iter()
                .map(|(_, t)| t)
                .filter(|t| t.contains("tank"))
                .count()
        };
        for id in [tank, LeftOutId::Dataset("tank".into())] {
            let left_out = [LeftOut { id, path: None }];
            let setup = Setup {
                left_out: &left_out,
                target_uuid: None,
            };
            for l in [&shut, &open] {
                let mut kept = stored(l, &setup);
                assert_eq!(kept.arr_at(LABELS), []);
                let empty = |p: &&Value| p.get("content") == Some(&Value::Null);
                let parts = kept.arr_at(PARTS).iter().filter(empty);
                let names = parts.filter_map(|p| p.get_str("name"));
                assert_eq!(names.collect::<Vec<_>>(), ["vda26", "vda27"]);
                assert_eq!(marked(&mut kept), ["vda26", "vda27"]);
                let mut without = shut.clone();
                drop_from(&mut without, LABELS, &|_| true);
                assert_eq!(kept, without);
                assert_eq!(refused(l, &setup), 0);
                assert!(
                    plan(l, &setup)
                        .unwrap()
                        .entries
                        .iter()
                        .any(|e| e.path == "/srv")
                );
            }
        }
    }

    /// QA 22: another pool than the one left out stays in the layout, also
    /// one of its name, or one that is on its device too.
    #[test]
    fn a_pool_beside_a_left_out_one_stays() {
        let on = |n: u32, guid: &str| {
            let vdev = holds("zfs_member", "filesystem", guid);
            (PARTS, part(n, DATA, &vdev, ""))
        };
        let both = |(at, label): Item| {
            let label = label.replace(r#""vda28""#, r#""vda26", "vda28""#);
            (at, label)
        };
        let shut = [
            on(26, "77"),
            on(27, "88"),
            on(28, "99"),
            label("tank", "77", "vda26"),
            label("tank", "88", "vda27"),
            both(label("big", "99", "vda28")),
        ];
        let open = [
            imported("tank", "77"),
            dataset("tank", "filesystem", "/tank", "yes"),
        ];
        let id = |name: &str| LeftOutId::Pool {
            name: name.into(),
            guid: "77".into(),
        };
        for (id, l) in [
            (id("tank"), with(&shut, &[])),
            (
                LeftOutId::Dataset("tank".into()),
                with(&[&shut[..], &open].concat(), &["tank"]),
            ),
        ] {
            let left_out = [LeftOut { id, path: None }];
            let setup = Setup {
                left_out: &left_out,
                target_uuid: None,
            };
            let kept = stored(&l, &setup);
            let labels = kept.arr_at(LABELS).iter();
            let guids = labels.filter_map(|p| p.get_str("pool_guid"));
            assert_eq!(guids.collect::<Vec<_>>(), ["88", "99"]);
        }
    }

    /// QA 22: an imported pool whose devices still have an old md superblock at
    /// their end, which is all that the dump says of them, stays in the backup
    /// and in the layout when setup leaves that member out, with what is on a
    /// volume of it.
    #[test]
    fn a_pool_in_use_stays_beside_an_old_md_member() {
        let old = holds("linux_raid_member", "raid", "md-1");
        let on = |n| (PARTS, part(n, DATA, &old, ""));
        let vm = stacked("zd0", "/dev/zvol/tank/vm", "", "", &fs("ext4", "e-2"));
        for (members, open) in [
            (&[26][..], true),
            (&[26], false),
            (&[26, 27], true),
            (&[26, 27], false),
        ] {
            let names: Vec<String> = members.iter().map(|n| format!("vda{n}")).collect();
            let label = format!(
                r#"{{"name": "tank", "pool_guid": "77", "state": 0, "member_devices": {names:?}}}"#
            );
            let mut items: Vec<Item> = members.iter().map(|&n| on(n)).collect();
            items.extend([
                (LABELS, label),
                imported("tank", "77"),
                dataset(
                    "tank",
                    "filesystem",
                    "/tank",
                    if open { "yes" } else { "no" },
                ),
                dataset("tank/vm", "volume", "-", "-"),
            ]);
            if open {
                items.push((DISKS, at(&vm, "/srv")));
                items.extend(mounted("", "tank", "zfs", "/tank"));
                items.extend(mounted("zd0", "/dev/zvol/tank/vm", "ext4", "/srv"));
            }
            let l = with(&items, &["tank"]);
            let left_out = leave_all_out(&l);
            assert_eq!(left_out.len(), 1, "{left_out:?}");
            assert_eq!(left_out[0].id, LeftOutId::Uuid("md-1".into()));
            let setup = Setup {
                left_out: &left_out,
                target_uuid: None,
            };
            let p = plan(&l, &setup).unwrap();
            // (A run mounts what isn't.)
            let has = |at: &str| p.entries.iter().any(|e| e.path == at);
            assert_eq!((has("/tank"), has("/srv")), (true, open), "{:?}", p.entries);
            let mut kept = stored(&l, &setup);
            assert_eq!(marked(&mut kept), names);
            // (A volume that isn't open is only said.)
            let said = each(&mut kept, DATASETS).filter_map(unmark);
            assert_eq!(said.collect::<Vec<_>>(), &["tank/vm"][usize::from(open)..]);
            assert_eq!(kept.pretty(), l.pretty());
        }
    }

    /// QA 22: a disk of a multipath mapping has a table, and no partitions in
    /// the dump.  With one left out it keeps that table only where another is
    /// mounted, and it is a GPT: load stops at an MBR without partitions, and
    /// this one is the mapping's.  A disk with partitions keeps its own, also
    /// with an old signature of what was left out.
    #[test]
    fn a_table_without_partitions() {
        for (ty, id) in [("dos", "disk_signature"), ("gpt", "disk_guid")] {
            a_table_of(ty, &format!(r#"{{"type": "{ty}", "{id}": "5eed0001"}}"#));
        }
    }

    fn a_table_of(ty: &str, table: &str) {
        let table = format!(r#""partition_table": {table}"#);
        let with_table = |d: String| d.replace(r#""partition_table": null"#, &table);
        let ntfs = fs("ntfs", "01D8");
        let sdc21 = part(21, "0x07", &ntfs, "").replace("vda", "sdc");
        let disk = |name: &str, on: &str, content: &str, parts: &str| {
            let d = with_table(stacked(name, "/dev/x", "", on, content));
            let parts = format!(r#""partitions": [{parts}]"#);
            let d = d.replace(r#""kind": "sd""#, r#""kind": "disk""#);
            (DISKS, d.replace(r#""partitions": []"#, &parts))
        };
        let of =
            |name: &str, content: &str| stacked(name, "/dev/mapper/x", r#""dm-90""#, "", content);
        let srv = of("dm-92", &fs("ext4", "e-1"));
        let left_out = [LeftOut {
            id: LeftOutId::Uuid("01D8".into()),
            path: None,
        }];
        let setup = Setup {
            left_out: &left_out,
            target_uuid: None,
        };
        for (srv, stays) in [(at(&srv, "/srv"), ty == "gpt"), (srv, false)] {
            let mut l = with(
                &[
                    disk("sdb", r#""dm-90""#, "null", ""),
                    disk("sdc", "", &ntfs, &sdc21),
                    (
                        DM,
                        with_table(stacked(
                            "dm-90",
                            "/dev/mapper/m",
                            r#""sdb""#,
                            r#""dm-91", "dm-92""#,
                            "null",
                        )),
                    ),
                    (DM, of("dm-91", &ntfs)),
                    (DM, srv),
                ],
                &[],
            );
            // The dump warns that load refuses it for sdb's.
            let refused = load::refusals_warned(&l);
            assert_eq!(refused.len(), usize::from(ty == "dos"), "{refused:?}");
            let other = "sdb: something else".to_string();
            let warnings = refused.into_iter().chain([other.clone()]);
            l.put("warnings", warnings.collect::<Vec<_>>());
            let kept = stored(&l, &setup);
            assert_eq!(restorable::warnings(&kept), [other]);
            let has = |k: &str| {
                let disks = kept.arr_at(DISKS)[1..].iter();
                let set = |d: &Value| d.get(k).is_some_and(|t| !t.is_null());
                disks.map(set).collect::<Vec<_>>()
            };
            assert_eq!(has("partition_table"), [stays, true], "{ty}");
            assert_eq!(has("left_out_table"), [!stays, false], "{ty}");
            // Load then makes nothing on it.
            let given = Layout::from_json(kept).unwrap();
            assert_eq!(given.disk("sdb").unwrap().used, stays, "{ty}");
        }
    }

    /// The btrfs device DEV, numbered N, of the COUNT of the file system FSID.
    fn btrfs_on(dev: u32, fsid: &str, n: u32, count: u32) -> Item {
        let content = format!(
            r#"{{"type": "btrfs", "usage": "filesystem", "uuid": "{fsid}", "num_devices": {count},
                "device": {{"uuid": "d-{n}", "devid": {n}}}}}"#
        );
        (PARTS, part(dev, DATA, &content, ""))
    }

    /// What the dump says of that file system, on DEV and on SEEDS: a number,
    /// a file system and its device.
    fn btrfs_entry(fsid: &str, dev: &str, seeds: &[(u32, &str, &str)]) -> Item {
        let seeds: Vec<String> = seeds
            .iter()
            .map(|(n, uuid, dev)| {
                format!(r#"{{"devid": {n}, "uuid": "{uuid}", "device": "{dev}"}}"#)
            })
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
    /// nothing from the backup.  One with nothing built on it that is in the
    /// backup is something of its own, and so is one that fstab mounts by
    /// itself: load makes that again, empty.
    #[test]
    fn the_seed_device_of_a_btrfs() {
        let chain = |up_to: u32| -> Vec<Item> {
            let all = [
                (1, "f-1", "vda21"),
                (2, "f-2", "vda22"),
                (3, "f-3", "vda23"),
            ];
            let of = |n: u32| {
                let (_, fsid, dev) = all[n as usize - 1];
                [
                    btrfs_on(20 + n, fsid, n, n),
                    btrfs_entry(fsid, dev, &all[..n as usize - 1]),
                ]
            };
            (1..=up_to).flat_map(of).collect()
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
        let uuid = |n: u32| LeftOutId::Uuid(format!("f-{n}"));
        // How many, those mounted, whether fstab has the first, those asked
        // about.
        for (count, used, line, asked) in [
            (1, &[][..], false, &[1][..]),
            (2, &[2], false, &[]),
            (2, &[], false, &[1, 2]),
            (2, &[1], false, &[2]),
            (2, &[2], true, &[1]),
            (3, &[3], false, &[]),
            (3, &[2], false, &[3]),
        ] {
            let mut items = chain(count);
            if line {
                items.push(fstab("UUID=f-1", "/golden", r#""vda21""#));
            }
            for n in used {
                mount(&mut items, &format!("vda2{n}"), &format!("/srv{n}"));
            }
            let l = with(&items, &[]);
            let case = format!("{count} devices, mounted {used:?}, in fstab: {line}");
            let ids: Vec<LeftOutId> = uncovered(&l, &NONE)
                .unwrap()
                .into_iter()
                .map(|i| i.id)
                .collect();
            let want: Vec<LeftOutId> = asked.iter().map(|n| uuid(*n)).collect();
            assert_eq!(ids, want, "{case}");
            // All of them named, as by a setup that asked about each.
            let left_out: Vec<LeftOut> = (1..=count)
                .filter(|n| !used.contains(n))
                .map(|n| LeftOut {
                    id: uuid(n),
                    path: None,
                })
                .collect();
            let setup = Setup {
                left_out: &left_out,
                target_uuid: None,
            };
            let p = plan(&l, &setup).unwrap();
            let left = |t: &&String| t.contains("left out by setup");
            assert_eq!(p.said.iter().filter(left).count(), asked.len(), "{case}");
            let mut kept = stored(&l, &setup);
            // Load makes the one in the backup on all its devices.
            let made = Layout::from_json(kept.clone()).unwrap();
            for n in used {
                let is = |f: &&Value| f.get_str("uuid") == Some(&format!("f-{n}"));
                let f = made.arr(BTRFS).iter().find(is).unwrap();
                let on = (1..=*n).filter(|n| !asked.contains(n));
                let on: Vec<Value> = on.map(|n| Value::from(format!("vda2{n}"))).collect();
                assert_eq!(f.arr_at(&["devices"]), on, "{case}");
            }
            let want: Vec<String> = asked.iter().map(|n| format!("vda2{n}")).collect();
            assert_eq!(marked(&mut kept), want, "{case}");
        }
    }

    /// A LUKS container or an array left out closed that the system has since
    /// been given (an LV, a btrfs or a pool reaches over it): no restore could
    /// make that again without it, so the layout keeps it.
    #[test]
    #[allow(clippy::too_many_lines, reason = "the layouts, one by one")]
    fn what_the_system_was_given_since_stays() {
        let left_out = ["l-1", "md-1"].map(|u| LeftOut {
            id: LeftOutId::Uuid(u.into()),
            path: None,
        });
        let setup = Setup {
            left_out: &left_out,
            target_uuid: None,
        };
        let luks = holds("crypto_LUKS", "crypto", "l-1");
        let over = |content: &dyn Fn(u32) -> String, holders: &str| {
            vec![
                (PARTS, part(21, DATA, &content(1), holders)),
                (PARTS, part(22, DATA, &luks, r#""dm-7""#)),
                (
                    DM,
                    stacked(
                        "dm-7",
                        "/dev/mapper/more",
                        r#""vda22""#,
                        holders,
                        &content(2),
                    ),
                ),
            ]
        };
        let pv = |n: u32| holds("LVM2_member", "raid", &format!("pv-{n}"));
        let two_pvs = |lv: &str| {
            let g = format!(
                r#"{{"name": "data", "id": "vg-1", "logical_volumes": [{lv}],
                    "physical_volumes": [{{"name": "pv0", "id": "pv-1", "device": "vda21"}},
                                         {{"name": "pv1", "id": "pv-2", "device": "dm-7"}}]}}"#
            );
            (GROUPS, g)
        };
        let srv = |slaves: &str| {
            let lv = stacked(
                "dm-8",
                "/dev/mapper/data-srv",
                slaves,
                "",
                &fs("ext4", "e-1"),
            );
            (DM, at(&lv, "/srv"))
        };
        let on_lv = mounted("dm-8", "/dev/mapper/data-srv", "ext4", "/srv").to_vec();
        let part_of = |n: u32| {
            format!(
                r#"{{"type": "btrfs", "usage": "filesystem", "uuid": "b-1", "num_devices": 2, "device": {{"uuid": "d-{n}"}}}}"#
            )
        };
        let mut btrfs = over(&part_of, "");
        btrfs[0].1 = at(&btrfs[0].1, "/srv");
        btrfs[2].1 = at(&btrfs[2].1, "/srv");
        let label = r#"{"name": "tank", "pool_guid": "77", "state": 0, "member_devices": ["vda21", "dm-7"]}"#;
        let of_array = part(31, DATA, &pv(2), r#""dm-8""#).replace("vda31", "md7p1");
        let array = stacked("md7", "/dev/md/x", r#""vda22""#, "", "null").replace(
            r#""partitions": []"#,
            &format!(r#""partitions": [{of_array}]"#),
        );
        let lvs = lv("srv", r#""dm-8""#);
        for (what, more) in [
            (
                "an LV over both",
                vec![
                    over(&pv, r#""dm-8""#),
                    vec![two_pvs(&lv("srv", r#""dm-8""#)), srv(r#""vda21", "dm-7""#)],
                    on_lv.clone(),
                ],
            ),
            (
                "an LV over it and a partition of the array",
                vec![
                    vec![
                        (PARTS, part(21, DATA, &pv(1), r#""dm-8""#)),
                        (
                            PARTS,
                            part(
                                22,
                                DATA,
                                &holds("linux_raid_member", "raid", "md-1"),
                                r#""md7""#,
                            ),
                        ),
                        (MD, array),
                        (GROUPS, two_pvs(&lvs).1.replace("dm-7", "md7p1")),
                        srv(r#""vda21", "md7p1""#),
                    ],
                    on_lv.clone(),
                ],
            ),
            (
                "a group given it, with nothing on it yet",
                vec![
                    vec![
                        (PARTS, part(21, DATA, &pv(1), r#""dm-8""#)),
                        (PARTS, part(22, DATA, &luks, r#""dm-7""#)),
                        (
                            DM,
                            stacked("dm-7", "/dev/mapper/more", r#""vda22""#, "", &pv(2)),
                        ),
                    ],
                    vec![two_pvs(&lv("srv", r#""dm-8""#)), srv(r#""vda21""#)],
                    on_lv,
                ],
            ),
            (
                "a btrfs over both",
                vec![
                    btrfs,
                    mounted("vda21", "/dev/vda21", "btrfs", "/srv").to_vec(),
                ],
            ),
            (
                "a pool over both",
                vec![
                    over(&|_| holds("zfs_member", "filesystem", "77"), ""),
                    vec![(LABELS, label.to_string()), imported("tank", "77")],
                    vec![dataset("tank", "filesystem", "/srv", "yes")],
                    mounted("", "tank", "zfs", "/srv").to_vec(),
                ],
            ),
        ] {
            let l = with(&more.concat(), &["tank"]);
            assert_eq!(stored(&l, &setup), l, "{what}");
            let p = plan(&l, &setup).unwrap();
            assert!(p.entries.iter().any(|e| e.path == "/srv"), "{what}");
        }
    }

    const NONE: Setup<'static> = Setup {
        left_out: &[],
        target_uuid: None,
    };

    const MIB: usize = 1 << 20;

    /// A disk of 8 MiB with one partition of type TY, at 1 MiB, that holds
    /// FS.
    fn disk(ty: u8, fs: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; 8 * MIB];
        d[446 + 4] = ty;
        d[446 + 8..446 + 12].copy_from_slice(&2048u32.to_le_bytes());
        d[446 + 12..446 + 16].copy_from_slice(&12288u32.to_le_bytes());
        d[440..444].copy_from_slice(&0x5eed_0001u32.to_le_bytes());
        d[510..512].copy_from_slice(&[0x55, 0xaa]);
        d[MIB..MIB + fs.len()].copy_from_slice(fs);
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

    /// QA 22: the way through to load: Windows, or its EFI system partition,
    /// left out by setup, mounted by a file manager when the run dumped.
    /// Restored onto its own disks the plan asks before it wipes it, as it
    /// does when nothing had it mounted.
    #[test]
    fn windows_mounted_during_a_run_is_not_wiped_unasked() {
        use bko_holt::fatfs::testimg::{dir, fat16, file};
        let esp = fat16(
            12288,
            0xabcd_1234,
            "SYSTEM",
            &[dir("EFI", vec![file("bootmgfw.efi", "MZ")])],
        );
        // Nothing bko-holt recognises: left out by its PARTUUID.
        let mut mac = vec![0u8; 2048];
        mac[1024..1026].copy_from_slice(b"H+");
        let uuid = |u: &str| LeftOutId::Uuid(u.into());
        for (windows, id, fstype) in [
            (disk(0x07, &ntfs()), uuid(NTFS), "ntfs3"),
            (disk(0xef, &esp), uuid("ABCD-1234"), "vfat"),
            (
                disk(0xaf, &mac),
                LeftOutId::Partuuid("5eed0002-01".into()),
                "hfsplus",
            ),
        ] {
            for file_manager in [
                String::new(),
                format!(
                    "24 22 8:17 / /run/media/m/Windows rw,relatime shared:3 - {fstype} /dev/sdb1 rw\n"
                ),
            ] {
                assert_eq!(
                    asked(&windows, &id, &file_manager),
                    ["sdb1"],
                    "{file_manager}"
                );
            }
        }
    }

    /// The dump of a machine with Linux on sda and Intel's RAID on sdb and
    /// sdc, a mirror whose volume md126 holds DATA, with the partitions that
    /// its table has, if any; MOUNTS and FSTAB have more than `/`.
    fn intel_raid(data: &[u8], mounts: &str, fstab: &str) -> Value {
        let linux = disk(0x83, &ext4());
        let t = Tree::new("bkob-stored-raid");
        t.debian13();
        t.disk("sda", "8:0", &linux, 512)
            .partition("sda", "sda1", "8:1", 1, 2048, 12288, &linux);
        for (d, devno) in [("sdb", "8:16"), ("sdc", "8:32")] {
            t.disk(d, devno, data, 512);
            for md in ["md126", "md127"] {
                t.file(&format!("/sys/block/{d}/holders/{md}"), "")
                    .file(&format!("/sys/block/{md}/slaves/{d}"), "");
            }
        }
        t.disk("md127", "9:127", &[], 512)
            .file("/sys/block/md127/md/metadata_version", "external:imsm\n")
            .file("/sys/block/md127/md/level", "\n")
            .file("/sys/block/md127/md/array_state", "inactive\n");
        t.disk("md126", "9:126", data, 512);
        for n in 0..2 {
            let entry = &data[446 + 16 * n..][..16];
            let sectors = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap());
            if entry[4] != 0 {
                let (name, devno) = (format!("md126p{}", n + 1), format!("259:{n}"));
                let (start, len) = (sectors(8).into(), sectors(12).into());
                let number = u32::try_from(n).unwrap() + 1;
                t.partition("md126", &name, &devno, number, start, len, data);
            }
        }
        t.file("/sys/block/md126/md/level", "raid1\n")
            .file("/sys/block/md126/md/raid_disks", "2\n")
            .file(
                "/sys/block/md126/md/metadata_version",
                "external:/md127/0\n",
            )
            .file("/sys/block/md126/md/array_state", "active\n")
            .file("/sys/block/md126/md/dev-sdb/slot", "0\n")
            .file("/sys/block/md126/md/dev-sdc/slot", "1\n")
            .file(
                "/proc/self/mountinfo",
                format!("22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n{mounts}"),
            )
            .file(
                "/etc/fstab",
                format!("/dev/sda1 / ext4 defaults 0 1\n{fstab}"),
            )
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let os = bko_holt::osrel::read(&sys);
        bko_holt::report::build(&sys, os.as_ref(), "2026-12-23T00:00:00Z")
    }

    /// QA 22: load can't make Intel's RAID, so it stopped setup, and no
    /// backup was possible.  It goes out with what is on it, once all of that
    /// was left out: the restore leaves its disks alone, and asks before it
    /// erases one for another.  A partition table of theirs would stop it:
    /// the dump has no partitions for it.
    #[test]
    fn firmware_raid_can_be_left_out() {
        let mut data = disk(0x07, &ntfs());
        data[440] = 2;
        let mut whole = ntfs();
        whole.resize(8 * MIB, 0);
        let mounted = "24 22 259:0 / /mnt/w rw,relatime shared:3 - ntfs3 /dev/md126p1 rw\n";
        for (data, mounts, fstab) in [
            (&data, "", ""),
            (&data, mounted, ""),
            (&data, mounted, "/dev/md126p1 /mnt/w ntfs3 nofail 0 0\n"),
            (&whole, "", ""),
        ] {
            let l = intel_raid(data, mounts, fstab);
            let lo = leave_all_out(&l);
            let ids: Vec<&LeftOutId> = lo.iter().map(|l| &l.id).collect();
            assert_eq!(ids, [&LeftOutId::Uuid(NTFS.into())]);
            let setup = Setup {
                left_out: &lo,
                target_uuid: None,
            };
            let mut p = plan(&l, &setup).unwrap();
            assert_eq!(p.entries.len(), 1, "{:?}", p.entries);
            p.said.retain(|t| !of_the_tree(t));
            assert_eq!(p.said.len(), 3, "{:?}", p.said);
            let out = |t: &&String| t.contains(": left out by setup");
            assert_eq!(p.said.iter().filter(out).count(), 3, "{:?}", p.said);
            let disks = p.said.iter().filter(|t| t.starts_with("sd"));
            assert_eq!(disks.count(), 2, "{:?}", p.said);
            let kept = stored(&l, &setup);
            assert_eq!(kept.arr_at(&["storage", "md_arrays"]), []);
            assert_eq!(marked(&mut kept.clone()), ["sdb", "sdc"]);
            let given = Layout::from_json(kept.clone()).unwrap();
            let used: Vec<&str> = given
                .disks
                .iter()
                .filter(|d| d.used)
                .map(|d| &*d.name)
                .collect();
            assert_eq!(used, ["sda"]);
            let here = Tree::new("bkob-stored-raid-here");
            here.debian13();
            here.disk("vda", "8:0", &disk(0x83, &ext4()), 512)
                .disk("vdb", "8:16", data, 512)
                .disk("vdc", "8:32", data, 512);
            let args = "l.json --map sda=vda --erase /dev/vda";
            assert_eq!(only_copies(&kept, &here, args), Vec::<String>::new());
            // Known by the table it had.
            if data[450] != 0 {
                let args = "l.json --map sda=vdb --erase /dev/vdb";
                assert_eq!(only_copies(&kept, &here, args), ["/dev/vdb1"]);
            }
        }
        // What the system has on it stays, and setup stops on it.
        let l = intel_raid(
            &data,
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
        let left_out = [LeftOut {
            id: LeftOutId::Uuid(NTFS.into()),
            path: None,
        }];
        let setup = Setup {
            left_out: &left_out,
            target_uuid: None,
        };
        let mounted = "24 22 259:1 / /srv rw,relatime shared:3 - ext4 /dev/md126p2 rw\n";
        for (what, second, mounts, stays) in [
            ("mounted", ext4(), mounted, true),
            ("a file system", ext4(), "", true),
            ("not recognised", vec![1; 512], "", true),
            ("zeros", vec![], "", false),
        ] {
            let mut data = disk(0x07, &ntfs());
            data[440] = 2;
            // The first ends where the second begins.
            data[446 + 12..446 + 16].copy_from_slice(&8192u32.to_le_bytes());
            data[462 + 4] = 0x83;
            data[462 + 8..462 + 12].copy_from_slice(&10240u32.to_le_bytes());
            data[462 + 12..462 + 16].copy_from_slice(&4096u32.to_le_bytes());
            data[5 * MIB..5 * MIB + second.len()].copy_from_slice(&second);
            let l = intel_raid(&data, mounts, "");
            let l = blank::marked(l, &mut |_| match second[..] {
                [] => blank::Look::Blank,
                _ => blank::Look::Unknown,
            });
            let out = coverage::left_out(&coverage::devices(&l), &setup);
            assert_eq!(out.contains("md126"), !stays, "{what}: {out:?}");
            let kept = stored(&l, &setup);
            assert_eq!(!kept.arr_at(MD).is_empty(), stays, "{what}");
        }
    }

    /// QA 9+22: a mirror's disks hold what is on it, so the dump keeps the
    /// header of a LUKS2 volume on firmware RAID once for each of them too,
    /// all by its UUID.  Left out, none is in the layout: a restore makes no
    /// such volume, and `bko-holt luks-headers` takes no file named twice.
    #[test]
    fn firmware_raid_left_out_has_no_luks_header() {
        let mut luks = vec![0u8; 8 * MIB];
        luks[..8].copy_from_slice(b"LUKS\xba\xbe\x00\x02");
        luks[8..16].copy_from_slice(&16384u64.to_be_bytes());
        luks[168..171].copy_from_slice(b"l-9");
        let mut l = intel_raid(&luks, "", "");
        let of = |dev: &str| {
            let sha = "0".repeat(64);
            format!(
                r#"{{"device": "{dev}", "file": "luks2-header-l-9.img", "bytes": 16384, "sha256": "{sha}"}}"#
            )
        };
        let list = |devs: &[&str]| {
            let all: Vec<String> = devs.iter().map(|d| of(d)).collect();
            bko_holt::json::parse(&format!("[{}]", all.join(","))).unwrap()
        };
        let storage = l.at_mut(&["storage"]).unwrap();
        storage.put("luks_headers", list(&["sdb", "sdc", "md126"]));
        assert!(bko_holt::luksfetch::entries(&l).is_err());
        let lo = leave_all_out(&l);
        let ids: Vec<&LeftOutId> = lo.iter().map(|l| &l.id).collect();
        assert_eq!(ids, [&LeftOutId::Uuid("l-9".into())]);
        let setup = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        plan(&l, &setup).unwrap();
        let mut kept = stored(&l, &setup);
        assert_eq!(bko_holt::luksfetch::entries(&kept), Ok(Vec::new()));
        assert!(kept.at(HEADERS).is_none());
        assert_eq!(marked(&mut kept), ["sdb", "sdc"]);
    }

    /// Whether T is of the bare tree the dump is made of, with no boot loader.
    fn of_the_tree(t: &str) -> bool {
        t.contains("initramfs") || t.contains("boot loader unknown")
    }

    /// The devices load asks about before it restores onto their own disks:
    /// Linux on sda, WINDOWS on sdb, which setup left out by ID, with
    /// `FILE_MANAGER`'s mount when the run dumped.
    fn asked(windows: &[u8], id: &LeftOutId, file_manager: &str) -> Vec<String> {
        let runner = || Box::new(FakeRunner::default());
        let mut windows = windows.to_vec();
        windows[440] = 2;
        let windows = &windows[..];
        let linux = disk(0x83, &ext4());
        let two = |name: &str, a: &str, b: &str, mountinfo: &str| {
            let t = Tree::new(name);
            t.debian13();
            t.disk(a, "8:0", &linux, 512)
                .partition(a, &format!("{a}1"), "8:1", 1, 2048, 12288, &linux)
                .disk(b, "8:16", windows, 512)
                .partition(b, &format!("{b}1"), "8:17", 1, 2048, 12288, windows)
                .file("/proc/self/mountinfo", mountinfo)
                .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
            t
        };
        let left_out = [LeftOut {
            id: id.clone(),
            path: None,
        }];
        let setup = Setup {
            left_out: &left_out,
            target_uuid: None,
        };
        let src = two(
            "bkob-stored-src",
            "sda",
            "sdb",
            &format!("22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n{file_manager}"),
        );
        let sys = Sys::new(src.root(), runner(), true);
        let os = bko_holt::osrel::read(&sys);
        let l = bko_holt::report::build(&sys, os.as_ref(), "2026-12-23T00:00:00Z");
        let here = two("bkob-stored-here", "vdb", "vdc", "");
        let args = "l.json --map sda=vdb --map sdb=vdc --erase /dev/vdb --erase /dev/vdc";
        only_copies(&stored(&l, &setup), &here, args)
    }

    /// The devices load asks about (`only_copy`) before it restores kept
    /// layout KEPT onto the disks HERE, given ARGS.
    fn only_copies(kept: &Value, here: &Tree, args: &str) -> Vec<String> {
        let args: Vec<String> = args.split(' ').map(str::to_string).collect();
        let Ok(Parsed::Run(o)) = parse_args(&args) else {
            panic!("{args:?}")
        };
        let plan = bko_holt::load::plan::check(
            &Layout::from_json(kept.clone()).unwrap(),
            &o,
            &Sys::new(here.root(), Box::new(FakeRunner::default()), true),
        );
        plan.problems
            .iter()
            .filter(|p| p.code == ProblemCode::OnlyCopy)
            .filter_map(|p| p.str_field("dev").map(str::to_string))
            .collect()
    }
}
