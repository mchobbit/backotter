//! The layout comparison (docs/design/bko-backup.md, Run steps 6 and 10):
//! two dumps compared on what load builds from: partition tables, md
//! arrays, the signatures of LUKS and the file systems, LVs, btrfs
//! subvolumes, ZFS datasets, the tree's sources on the recorded disks, the
//! EFI boot entries.  A difference at step 6 means the layout changed
//! between the dump and the snapshots; at step 10, for a file system read
//! live, during the read.
//!
//! Sizes in use, times, counters and generation numbers don't count.
//! Neither do the run's own things:
//! - its snapshots: btrfs `/.bko-backup-snap/...`, LVs and ZFS snapshots
//!   named `bko-backup-...`;
//! - what a classic LVM snapshot of it adds: the metadata's `snapshotN`
//!   (its `cow_store` one of the run's LVs), device-mapper's `-real` and
//!   `-cow`;
//! - a thin pool's `transaction_id`, which every thin snapshot made or
//!   removed moves;
//! - the throwaway `bko-holt-<pid>-<tag>` snapshot `bko-holt ro-mount`
//!   makes to replay a log into;
//! - its mounts under `/run/bko-backup`.

use super::listing;
use crate::sweep::{holt_pid, is_our_lv};
use crate::tree::sources;
use bko_holt::json::{Obj, Value};
use std::collections::{BTreeMap, BTreeSet};

/// One item of a layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Which file system or pool it belongs to: the third dump compares
    /// only the scopes read live.
    pub scope: String,
    /// What is compared of it: its fields as compact JSON, in some items
    /// with a word or two beside them.
    pub value: String,
}

/// What a dump comes to: its items by name (`subvolume UUID ID`,
/// `lv VG/LV`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shape(pub BTreeMap<String, Item>);

/// The scope of everything that isn't a file system's or pool's own (the
/// tables, the boot entries, the sources).
pub const GLOBAL: &str = "global";

/// The scope of a btrfs's items.
pub fn btrfs_scope(uuid: &str) -> String {
    format!("btrfs:{}", uuid.to_ascii_lowercase())
}

/// The scope of a ZFS pool's items.
pub fn zfs_scope(pool: &str) -> String {
    format!("zfs:{pool}")
}

/// The scope of an LVM volume group's items.
pub fn vg_scope(vg: &str) -> String {
    format!("vg:{vg}")
}

/// V's fields named KEYS (those it has), as compact JSON.
fn pick(v: &Value, keys: &[&str]) -> String {
    let mut o = Obj::new();
    for k in keys {
        if let Some(x) = v.get(k) {
            o = o.set(k, x.clone());
        }
    }
    o.build().compact()
}

fn add(s: &mut Shape, key: String, scope: &str, value: String) {
    s.0.insert(
        key,
        Item {
            scope: scope.to_string(),
            value,
        },
    );
}

/// Whether a device-mapper device is one a run's own LVM snapshot makes, or
/// `bko-holt ro-mount`'s throwaway one.
fn own_dm(dev: &Value) -> bool {
    // autorewritten
    let lv = dev.str_at(&["dm", "lv"]).unwrap_or("");
    let name = dev
        .str_at(&["dm", "dm_name"])
        .or_else(|| dev.get_str("name"))
        .unwrap_or("");
    is_our_lv(lv)
        || holt_pid(name).is_some()
        || name.ends_with("-real")
        || name.ends_with("-cow")
        // LVM doubles an LV name's dashes in its device's name.
        || name.contains("bko--backup--")
}

/// Whether an LV of the metadata is a classic snapshot's own `snapshotN`
/// whose copy-on-write store is one of the run's LVs.
fn own_snapshot_lv(lv: &Value) -> bool {
    lv.arr_at(&["segments"]).iter().any(|seg| {
        seg.get_str("type") == Some("snapshot") && seg.get_str("cow_store").is_some_and(is_our_lv)
    })
}

/// LV without its thin pool segments' `transaction_id` (a counter: every
/// thin snapshot made or removed moves it).
fn lv_without_counters(lv: &Value) -> Value {
    // autorewritten
    let mut lv = lv.clone();
    let segments = lv.get_mut("segments").and_then(Value::as_array_mut);
    for seg in segments.into_iter().flatten() {
        if seg.get_str("type") != Some("thin-pool") {
            continue;
        }
        if let Value::Obj(fields) = seg {
            fields.retain(|(key, _)| key != "transaction_id");
        }
    }
    lv
}

/// LAYOUT's shape.
#[allow(
    clippy::too_many_lines,
    reason = "each part of the layout load builds from, in turn"
)]
pub fn shape(layout: &Value) -> Shape {
    let mut s = Shape::default();
    let content = |key: &str, dev: &Value, s: &mut Shape| {
        let Some(c) = dev.get("content") else {
            return;
        };
        let Some(ty) = c.get_str("type") else {
            return;
        };
        let scope = match (ty, c.get_str("uuid")) {
            ("btrfs", Some(u)) => btrfs_scope(u),
            ("zfs_member", _) => c
                .get_str("pool_name")
                .map_or_else(|| GLOBAL.to_string(), zfs_scope),
            ("LVM2_member", _) => c
                .get_str("vg_name")
                .map_or_else(|| GLOBAL.to_string(), vg_scope),
            _ => GLOBAL.to_string(),
        };
        add(
            s,
            format!("content {key}"),
            &scope,
            pick(
                c,
                &[
                    "type",
                    "uuid",
                    "label",
                    "version",
                    "usage",
                    "mdadm_uuid",
                    "pool_guid",
                    "vg_uuid",
                    "device_uuid",
                ],
            ),
        );
    };
    for d in layout.arr_at(&["storage", "disks"]) {
        let Some(name) = d.get_str("name") else {
            continue;
        };
        if let Some(t) = d.get("partition_table") {
            add(
                &mut s,
                format!("table {name}"),
                GLOBAL,
                pick(t, &["type", "disk_guid", "disk_signature"]),
            );
        }
        content(name, d, &mut s);
        for p in d.arr_at(&["partitions"]) {
            let Some(pn) = p.get_str("name") else {
                continue;
            };
            add(
                &mut s,
                format!("partition {pn}"),
                GLOBAL,
                pick(
                    p,
                    &[
                        "number",
                        "start_lba",
                        "sectors",
                        "type",
                        "uuid",
                        "partlabel",
                        "bootable",
                    ],
                ),
            );
            content(pn, p, &mut s);
        }
    }
    for m in layout.arr_at(&["storage", "md_arrays"]) {
        let Some(name) = m.get_str("name") else {
            continue;
        };
        let mut members: Vec<&str> = m
            .arr_at(&["slaves"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        members.sort_unstable();
        let md = m
            .get("md")
            .map(|x| {
                pick(
                    x,
                    &[
                        "level",
                        "uuid",
                        "raid_disks",
                        "metadata",
                        "chunk_size",
                        "layout",
                    ],
                )
            })
            .unwrap_or_default();
        add(
            &mut s,
            format!("md {name}"),
            GLOBAL,
            format!("{md} {}", members.join(",")),
        );
        content(name, m, &mut s);
    }
    for d in layout.arr_at(&["storage", "dm_devices"]) {
        let Some(name) = d.get_str("name") else {
            continue;
        };
        if own_dm(d) {
            continue;
        }
        content(name, d, &mut s);
    }
    for vg in layout.arr_at(&["storage", "lvm", "volume_groups"]) {
        let Some(vn) = vg.get_str("name") else {
            continue;
        };
        let scope = vg_scope(vn);
        add(
            &mut s,
            format!("vg {vn}"),
            &scope,
            pick(vg, &["id", "extent_size_bytes"]),
        );
        for lv in vg.arr_at(&["logical_volumes"]) {
            let Some(ln) = lv.get_str("name") else {
                continue;
            };
            if is_our_lv(ln) || own_snapshot_lv(lv) {
                continue;
            }
            add(
                &mut s,
                format!("lv {vn}/{ln}"),
                &scope,
                pick(&lv_without_counters(lv), &["id", "size_bytes", "segments"]),
            );
        }
    }
    for f in layout.arr_at(&["storage", "btrfs"]) {
        let Some(uuid) = f.get_str("uuid") else {
            continue;
        };
        let scope = btrfs_scope(uuid);
        let mut devs: Vec<&str> = f
            .arr_at(&["devices"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        devs.sort_unstable();
        add(
            &mut s,
            format!("btrfs {}", uuid.to_ascii_lowercase()),
            &scope,
            format!(
                "{} default {}",
                devs.join(","),
                f.at(&["default_subvolume", "id"])
                    .and_then(Value::as_u64)
                    .unwrap_or(super::btrfs::TOP_ID)
            ),
        );
        for v in f.arr_at(&["subvolumes"]) {
            let p = super::btrfs::norm(v.get_str("path").unwrap_or(""));
            if super::btrfs::ours(&p) {
                continue;
            }
            let id = v.get("id").and_then(Value::as_u64).unwrap_or(0);
            add(
                &mut s,
                format!("subvolume {} {id}", uuid.to_ascii_lowercase()),
                &scope,
                format!(
                    "{p} {}",
                    pick(v, &["readonly", "uuid", "parent_uuid", "parent"])
                ),
            );
        }
    }
    for d in layout.arr_at(&["storage", "zfs", "tools", "datasets"]) {
        let Some(name) = d.get_str("name") else {
            continue;
        };
        // Snapshots aren't built by load; legacy datasets nothing mounts
        // (Docker's layers) aren't in the tree (coverage.rs).
        if name.contains('@') || d.get_str("type") == Some("snapshot") {
            continue;
        }
        let unmounted_legacy = matches!(d.get_str("mountpoint"), Some("legacy" | "none"))
            && d.get_str("mounted") != Some("yes");
        if unmounted_legacy {
            continue;
        }
        add(
            &mut s,
            format!("dataset {name}"),
            &zfs_scope(sources::pool_of(name)),
            pick(
                d,
                &[
                    "type",
                    "mountpoint",
                    "canmount",
                    "mounted",
                    "encryption",
                    "encryptionroot",
                    "origin",
                    "volsize",
                ],
            ),
        );
    }
    let pools = sources::layout_pools(layout);
    if let Ok(srcs) = sources::parse(layout) {
        for src in srcs {
            if src.path.starts_with(&format!("{}/", crate::ns::RUN_DIR))
                || !sources::on_recorded(&src, &pools)
            {
                continue;
            }
            add(
                &mut s,
                format!("source {}", src.path),
                GLOBAL,
                format!(
                    "{} {} {:?} {:?} {}",
                    src.fstype,
                    src.source,
                    src.subvol,
                    src.from,
                    src.hint.is_some()
                ),
            );
        }
    }
    if let Some(efi) = layout.at(&["boot", "efi"]) {
        for e in efi.arr_at(&["entries"]) {
            let Some(n) = e.get_str("number") else {
                continue;
            };
            let part = e
                .at(&["partition", "uuid"])
                .and_then(Value::as_str)
                .unwrap_or("");
            add(
                &mut s,
                format!("boot entry {n}"),
                GLOBAL,
                format!("{} {part}", pick(e, &["description", "file", "active"])),
            );
        }
        if let Some(o) = efi.get("boot_order") {
            add(&mut s, "boot order".into(), GLOBAL, o.compact());
        }
    }
    s
}

/// What differs from A to B, one line each (`SAID_MAX` at most, then how
/// many more), only in SCOPES when given.
pub fn differences(a: &Shape, b: &Shape, scopes: Option<&BTreeSet<String>>) -> Vec<String> {
    // autorewritten
    let inside = |item: &Item| scopes.is_none_or(|s| s.contains(&item.scope));
    let mut out = Vec::new();
    for (key, old) in a.0.iter().filter(|(_, old)| inside(old)) {
        match b.0.get(key) {
            None => out.push(format!("{key} went away")),
            Some(new) if new.value != old.value => out.push(format!("{key} changed")),
            Some(_) => {}
        }
    }
    for (key, new) in &b.0 {
        if inside(new) && !a.0.contains_key(key) {
            out.push(format!("{key} was made"));
        }
    }
    let more = out.len().saturating_sub(listing::SAID_MAX);
    if more > 0 {
        out.truncate(listing::SAID_MAX);
        out.push(format!("and {more} more"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::json::parse as json;

    fn corpus(name: &str) -> Value {
        let p = format!(
            "{}/../holt/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        json(&std::fs::read_to_string(&p).unwrap()).unwrap()
    }

    /// Edits the compact text of V and parses it again.
    fn edit(v: &Value, from: &str, to: &str) -> Value {
        let t = v.compact();
        assert!(t.contains(from), "{from}");
        json(&t.replacen(from, to, 1)).unwrap()
    }

    #[test]
    fn the_same_layout() {
        for n in [
            "leap16",
            "rocky10-lvm",
            "ubuntu26-zfs",
            "debian13-stack",
            "fedora44",
        ] {
            let l = corpus(n);
            let s = shape(&l);
            assert!(s.0.len() > 3, "{n}: {:?}", s.0.keys());
            assert!(differences(&s, &shape(&l), None).is_empty(), "{n}");
        }
    }

    /// What doesn't matter to load: sizes in use, generations, txgs,
    /// times, the LUKS headers kept.
    #[test]
    fn volatile_fields_ignored() {
        let l = corpus("leap16");
        let mut t = l.compact();
        for (a, b) in [
            (r#""gen":21"#, r#""gen":99"#),
            (r#""used_bytes":2379751424"#, r#""used_bytes":1"#),
            (r#""generated":"#, r#""generated_x":"#),
        ] {
            t = t.replace(a, b);
        }
        let m = json(&t).unwrap();
        assert!(differences(&shape(&l), &shape(&m), None).is_empty());
    }

    /// F5's kind: an LV, a subvolume, a dataset made in the window; the
    /// run's own snapshots left out.
    #[test]
    fn made_in_the_window() {
        let l = corpus("leap16");
        let snapper = edit(
            &l,
            r#"{"id":266,"#,
            r#"{"id":267,"gen":50,"parent":265,"top_level":265,"parent_uuid":null,"uuid":"x","path":"<FS_TREE>/@/.snapshots/2/snapshot","readonly":true,"properties":null},{"id":266,"#,
        );
        let d = differences(&shape(&l), &shape(&snapper), None);
        assert_eq!(
            d,
            ["subvolume bc000000-0000-4000-8000-000000000004 267 was made"],
            "{d:?}"
        );
        // Only in the scope of a btrfs read live.
        let other: BTreeSet<String> = [btrfs_scope("ffff")].into();
        assert!(differences(&shape(&l), &shape(&snapper), Some(&other)).is_empty());
        let this: BTreeSet<String> = [btrfs_scope("BC000000-0000-4000-8000-000000000004")].into();
        assert_eq!(
            differences(&shape(&l), &shape(&snapper), Some(&this)).len(),
            1
        );
        // The run's own snapshot: not a difference.
        let own = edit(
            &l,
            r#"{"id":266,"#,
            r#"{"id":267,"gen":50,"parent":5,"top_level":5,"parent_uuid":"y","uuid":"x","path":"<FS_TREE>/.bko-backup-snap/20261221-101500/266","readonly":true,"properties":null},{"id":266,"#,
        );
        assert!(differences(&shape(&l), &shape(&own), None).is_empty());

        let l = corpus("rocky10-lvm");
        let lv = edit(
            &l,
            r#""logical_volumes":[{"name":"swap""#,
            r#""logical_volumes":[{"name":"new","id":"n","size_bytes":4194304,"segments":[]},{"name":"swap""#,
        );
        let d = differences(&shape(&l), &shape(&lv), None);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(
            d[0].starts_with("lv ") && d[0].ends_with("/new was made"),
            "{d:?}"
        );
        let own = edit(
            &l,
            r#""logical_volumes":[{"name":"swap""#,
            r#""logical_volumes":[{"name":"bko-backup-20261221-101500","id":"n","size_bytes":4194304,"segments":[]},{"name":"swap""#,
        );
        assert!(differences(&shape(&l), &shape(&own), None).is_empty());
        // A classic snapshot of the run's: its COW store, its `snapshotN`
        // (VISIBLE in the metadata), the device-mapper devices it adds and
        // a throwaway replay snapshot of bko-holt ro-mount's.
        let own = edit(
            &l,
            r#""logical_volumes":[{"name":"swap""#,
            r#""logical_volumes":[{"name":"bko-backup-20261221-101500.0","id":"c","status":["READ"],"flags":["ACTIVATION_SKIP"],"tags":["bko-backup"],"size_bytes":4194304,"segments":[{"type":"striped"}]},{"name":"snapshot0","id":"s","status":["READ","WRITE","VISIBLE"],"segments":[{"type":"snapshot","origin":"root","cow_store":"bko-backup-20261221-101500.0"}]},{"name":"swap""#,
        );
        let own = edit(
            &own,
            r#""dm_devices":["#,
            r#""dm_devices":[{"name":"dm-7","dm":{"dm_name":"rl_host--1-root-real","lv":"root-real","target":"lvm"},"content":{"type":"xfs","uuid":"u"}},{"name":"dm-8","dm":{"dm_name":"rl_host--1-bko--backup--20261221--101500.0-cow","lv":"bko-backup-20261221-101500.0-cow","target":"lvm"}},{"name":"dm-9","dm":{"dm_name":"rl_host--1-bko--backup--20261221--101500.0","lv":"bko-backup-20261221-101500.0","target":"lvm"},"content":{"type":"xfs","uuid":"u"}},{"name":"dm-10","dm":{"dm_name":"bko-holt-4242-mount","target":"unknown"},"content":{"type":"xfs","uuid":"u"}},"#,
        );
        assert!(differences(&shape(&l), &shape(&own), None).is_empty());
        // Someone else's snapshot is a difference.
        let theirs = edit(
            &l,
            r#""logical_volumes":[{"name":"swap""#,
            r#""logical_volumes":[{"name":"snap","id":"c","size_bytes":4194304,"segments":[{"type":"striped"}]},{"name":"snapshot0","id":"s","segments":[{"type":"snapshot","origin":"root","cow_store":"snap"}]},{"name":"swap""#,
        );
        assert_eq!(differences(&shape(&l), &shape(&theirs), None).len(), 2);
        // A thin snapshot moves the pool's transaction_id: not a
        // difference; a thin LV's own fields are.
        let l = corpus("vanilla3");
        let t = l.compact();
        let moved = t.replacen(r#""transaction_id":2"#, r#""transaction_id":3"#, 1);
        assert_ne!(moved, t);
        assert!(differences(&shape(&l), &shape(&json(&moved).unwrap()), None).is_empty());
        let grown = t.replacen(r#""device_id":1"#, r#""device_id":9"#, 1);
        assert_ne!(grown, t);
        assert_eq!(
            differences(&shape(&l), &shape(&json(&grown).unwrap()), None).len(),
            1
        );

        let l = corpus("ubuntu26-zfs");
        let t = l.compact();
        let first = t.find(r#""datasets":[{"#).unwrap() + r#""datasets":["#.len();
        let mut t2 = t.clone();
        t2.insert_str(
            first,
            r#"{"name":"rpool/new","type":"filesystem","mountpoint":"/new","canmount":"on","mounted":"yes"},{"name":"rpool/ROOT@bko-backup-20261221-101500","type":"snapshot"},{"name":"rpool/docker/abc","type":"filesystem","mountpoint":"legacy","canmount":"on","mounted":"no"},"#,
        );
        let d = differences(&shape(&l), &shape(&json(&t2).unwrap()), None);
        assert_eq!(d, ["dataset rpool/new was made"], "{d:?}");
    }

    #[test]
    fn many_said_capped() {
        let a = Shape(
            (0..20)
                .map(|i| {
                    (
                        format!("k{i:02}"),
                        Item {
                            scope: GLOBAL.into(),
                            value: "v".into(),
                        },
                    )
                })
                .collect(),
        );
        let d = differences(&a, &Shape::default(), None);
        assert_eq!(d.len(), 11);
        assert_eq!(d[10], "and 10 more");
    }
}
