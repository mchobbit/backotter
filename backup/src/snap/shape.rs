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
    // autoreviewed: original kept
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

    /// V with the first FROM in its compact text replaced by TO.
    fn edit(v: &Value, from: &str, to: &str) -> Value {
        let t = v.compact();
        assert!(t.contains(from), "{from}");
        json(&t.replacen(from, to, 1)).unwrap()
    }

    /// What differs between two dumps, in every scope.
    fn differ(a: &Value, b: &Value) -> Vec<String> {
        differences(&shape(a), &shape(b), None)
    }

    /// The shape of a dump whose storage is STORAGE, an item a line:
    /// `name | scope | value`.
    fn storage_items(storage: &str) -> Vec<String> {
        items(&format!(r#"{{"storage":{storage}}}"#))
    }

    fn items(layout: &str) -> Vec<String> {
        let s = shape(&json(layout).unwrap());
        s.0.iter()
            .map(|(name, i)| format!("{name} | {} | {}", i.scope, i.value))
            .collect()
    }

    /// A shape of items named NAMES, their scope and value the same.
    fn made_of(names: impl IntoIterator<Item = String>, scope: &str, value: &str) -> Shape {
        let item = Item {
            scope: scope.into(),
            value: value.into(),
        };
        Shape(names.into_iter().map(|n| (n, item.clone())).collect())
    }

    #[test]
    fn the_same_layout() {
        // autorewritten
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
            assert_eq!(s, shape(&l), "{n}");
            assert!(differ(&l, &l).is_empty(), "{n}");
        }
    }

    /// What doesn't matter to load: sizes in use, generations, times.
    #[test]
    fn volatile_fields_ignored() {
        // autorewritten
        let l = corpus("leap16");
        let mut t = l.compact();
        for (a, b) in [
            (r#""gen":21"#, r#""gen":99"#),
            (r#""used_bytes":2379751424"#, r#""used_bytes":1"#),
            (r#""generated":"#, r#""generated_x":"#),
        ] {
            assert!(t.contains(a), "{a}");
            t = t.replace(a, b);
        }
        assert!(differ(&l, &json(&t).unwrap()).is_empty());
    }

    /// Fields in the order of the shape's own list, not the dump's; a null
    /// one kept, a missing one and one load doesn't need left out.
    #[test]
    fn disks_and_partitions() {
        // autorewritten
        let got = storage_items(
            r#"{"disks":[
                {"name":"sda","size_bytes":9,
                 "partition_table":{"disk_signature":"0x1","disk_guid":"G","type":"gpt","spare":1},
                 "partitions":[
                    {"name":"sda1","bootable":true,"partlabel":"ESP","uuid":"P1","type":"T",
                     "sectors":20,"start_lba":10,"number":1,"size_bytes":9,
                     "content":{"device_uuid":"D","vg_uuid":"V","pool_guid":"Z","mdadm_uuid":"M",
                        "usage":"filesystem","version":"FAT32","label":null,"uuid":"U",
                        "type":"vfat","vg_name":"not an LVM member's","used_bytes":9}},
                    {"number":2,"content":{"type":"ext4"}}]},
                {"name":"sdb","partition_table":null,"content":{"uuid":"no type"}},
                {"name":"sdc","content":{"type":"ext4"},"partitions":[{"name":"sdc1"}]},
                {"partition_table":{},"content":{"type":"ext4"},"partitions":[{"name":"x1"}]}]}"#,
        );
        let content = r#"{"type":"vfat","uuid":"U","label":null,"version":"FAT32","usage":"filesystem","mdadm_uuid":"M","pool_guid":"Z","vg_uuid":"V","device_uuid":"D"}"#;
        assert_eq!(
            got,
            [
                &format!("content sda1 | global | {content}"),
                r#"content sdc | global | {"type":"ext4"}"#,
                r#"partition sda1 | global | {"number":1,"start_lba":10,"sectors":20,"type":"T","uuid":"P1","partlabel":"ESP","bootable":true}"#,
                "partition sdc1 | global | {}",
                r#"table sda | global | {"type":"gpt","disk_guid":"G","disk_signature":"0x1"}"#,
                "table sdb | global | {}",
            ]
        );
    }

    /// The scope of what is on a device: its btrfs's, pool's or volume
    /// group's where the dump names it.
    #[test]
    fn scopes_of_contents() {
        // autorewritten
        for (content, scope) in [
            (r#""type":"btrfs","uuid":"AB""#, "btrfs:ab"),
            (r#""type":"btrfs""#, GLOBAL),
            (r#""type":"zfs_member","pool_name":"Tank""#, "zfs:Tank"),
            (r#""type":"zfs_member","uuid":"AB""#, GLOBAL),
            (r#""type":"LVM2_member","vg_name":"Vg""#, "vg:Vg"),
            (r#""type":"LVM2_member","uuid":"AB""#, GLOBAL),
            (r#""type":"xfs","uuid":"AB","vg_name":"Vg""#, GLOBAL),
        ] {
            let l =
                format!(r#"{{"storage":{{"disks":[{{"name":"sda","content":{{{content}}}}}]}}}}"#);
            let s = shape(&json(&l).unwrap());
            assert_eq!(s.0["content sda"].scope, scope, "{content}");
        }
        // As the planner of the snapshots names them.
        assert_eq!(btrfs_scope("AB"), "btrfs:ab");
        assert_eq!(zfs_scope("Tank"), "zfs:Tank");
        assert_eq!(vg_scope("Vg"), "vg:Vg");
    }

    #[test]
    fn md_arrays() {
        // autorewritten
        let got = storage_items(
            r#"{"md_arrays":[
                {"name":"md0","slaves":["sdb1","sda1"],"content":{"type":"xfs"},
                 "md":{"layout":"l","chunk_size":512,"metadata":"1.2","raid_disks":2,"uuid":"U",
                    "level":"raid1","state":"clean"}},
                {"name":"md1","slaves":["b","a"]}]}"#,
        );
        assert_eq!(
            got,
            [
                r#"content md0 | global | {"type":"xfs"}"#,
                r#"md md0 | global | {"level":"raid1","uuid":"U","raid_disks":2,"metadata":"1.2","chunk_size":512,"layout":"l"} sda1,sdb1"#,
                "md md1 | global |  a,b",
            ]
        );
    }

    /// The devices a run's own snapshots add, each known by one sign alone.
    #[test]
    fn own_device_mapper_devices() {
        // autorewritten
        let shown = |dev: &str| {
            let dev = format!(r#"{{{dev},"content":{{"type":"xfs"}}}}"#);
            !storage_items(&format!(r#"{{"dm_devices":[{dev}]}}"#)).is_empty()
        };
        for own in [
            r#""name":"dm-1","dm":{"dm_name":"a","lv":"bko-backup-20261221-101500.0"}"#,
            r#""name":"dm-1","dm":{"dm_name":"bko-holt-4242-mount"}"#,
            r#""name":"dm-1","dm":{"dm_name":"vg-root-real"}"#,
            r#""name":"dm-1","dm":{"dm_name":"vg-snap-cow"}"#,
            r#""name":"dm-1","dm":{"dm_name":"vg-bko--backup--20261221--101500.0"}"#,
            // Without a device-mapper name, the device's counts.
            r#""name":"vg-root-real""#,
        ] {
            assert!(!shown(own), "{own}");
        }
        for other in [
            r#""name":"dm-1","dm":{"dm_name":"vg-root","lv":"root"}"#,
            r#""name":"vg-root-real","dm":{"dm_name":"vg-root"}"#,
            r#""name":"dm-1","dm":{"dm_name":"bko-holt-x-mount"}"#,
        ] {
            assert!(shown(other), "{other}");
        }
    }

    #[test]
    fn volume_groups() {
        // autorewritten
        let got = storage_items(
            r#"{"lvm":{"volume_groups":[
                {"name":"Vg","extent_size_bytes":4194304,"id":"I","seqno":7,"logical_volumes":[
                    {"name":"root","segments":[{"type":"thin","transaction_id":1}],
                     "size_bytes":8,"id":"R","tags":[]},
                    {"name":"pool","segments":[{"type":"thin-pool","transaction_id":2,"chunk":64}]},
                    {"name":"bare"},
                    {"name":"bko-backup-20261221-101500.0"},
                    {"name":"snapshot0","segments":[
                        {"type":"snapshot","cow_store":"bko-backup-20261221-101500.0"}]},
                    {"name":"snapshot1","segments":[{"type":"snapshot","cow_store":"theirs"}]},
                    {"name":"striped","segments":[
                        {"type":"striped","cow_store":"bko-backup-20261221-101500.0"}]},
                    {"id":"no name"}]},
                {"logical_volumes":[{"name":"of a nameless group"}]}]}}"#,
        );
        assert_eq!(
            got,
            [
                "lv Vg/bare | vg:Vg | {}",
                r#"lv Vg/pool | vg:Vg | {"segments":[{"type":"thin-pool","chunk":64}]}"#,
                r#"lv Vg/root | vg:Vg | {"id":"R","size_bytes":8,"segments":[{"type":"thin","transaction_id":1}]}"#,
                r#"lv Vg/snapshot1 | vg:Vg | {"segments":[{"type":"snapshot","cow_store":"theirs"}]}"#,
                r#"lv Vg/striped | vg:Vg | {"segments":[{"type":"striped","cow_store":"bko-backup-20261221-101500.0"}]}"#,
                r#"vg Vg | vg:Vg | {"id":"I","extent_size_bytes":4194304}"#,
            ]
        );
    }

    #[test]
    fn btrfs_and_subvolumes() {
        // autorewritten
        let got = storage_items(
            r#"{"btrfs":[
                {"uuid":"AB","devices":["sdb","sda"],"default_subvolume":{"id":256},"subvolumes":[
                    {"id":256,"path":"<FS_TREE>/@/","parent":5,"parent_uuid":null,"uuid":"S",
                     "readonly":false,"gen":9},
                    {"id":257,"path":"<FS_TREE>/.bko-backup-snap"},
                    {"id":258,"path":"/.bko-backup-snap/20261221-101500/256"},
                    {"id":259,"path":".bko-backup-snapX"},
                    {"id":"not a number"}]},
                {"uuid":"cd"},
                {"devices":["sdc"],"subvolumes":[{"id":256,"path":"of a nameless one"}]}]}"#,
        );
        assert_eq!(
            got,
            [
                "btrfs ab | btrfs:ab | sda,sdb default 256",
                "btrfs cd | btrfs:cd |  default 5",
                "subvolume ab 0 | btrfs:ab |  {}",
                r#"subvolume ab 256 | btrfs:ab | @ {"readonly":false,"uuid":"S","parent_uuid":null,"parent":5}"#,
                "subvolume ab 259 | btrfs:ab | .bko-backup-snapX {}",
            ]
        );
    }

    #[test]
    fn datasets() {
        // autorewritten
        let got = storage_items(
            r#"{"zfs":{"tools":{"datasets":[
                {"name":"Tank/v","volsize":8,"origin":"o","encryptionroot":"r","encryption":"e",
                 "mounted":"no","canmount":"on","mountpoint":"/v","type":"volume","used":9},
                {"name":"Tank","mountpoint":"none","mounted":"yes"},
                {"name":"Tank/m","mountpoint":"legacy","mounted":"yes"},
                {"name":"Tank/n","mountpoint":"none","mounted":"no"},
                {"name":"Tank/l","mountpoint":"legacy"},
                {"name":"Tank@s","type":"filesystem"},
                {"name":"Tank/s","type":"snapshot"}]}}}"#,
        );
        assert_eq!(
            got,
            [
                r#"dataset Tank | zfs:Tank | {"mountpoint":"none","mounted":"yes"}"#,
                r#"dataset Tank/m | zfs:Tank | {"mountpoint":"legacy","mounted":"yes"}"#,
                r#"dataset Tank/v | zfs:Tank | {"type":"volume","mountpoint":"/v","canmount":"on","mounted":"no","encryption":"e","encryptionroot":"r","origin":"o","volsize":8}"#,
            ]
        );
    }

    /// The sources on the recorded disks, without the run's own mounts.
    #[test]
    fn sources_on_the_recorded_disks() {
        // autorewritten
        let on = |more: &str| {
            storage_items(&format!(
                r#"{{"zfs":{{"pools_from_labels":[{{"name":"tank"}}]}},"backup_sources":[
                {{"path":"/","from":"/","device":"sda1","fstype":"btrfs","source":"/dev/sda1","subvol":"@"}},
                {{"path":"/efi","from":null,"device":"sda2","fstype":"vfat","source":"/dev/sda2",
                  "mount":{{"device":"/dev/sda2","fstype":"vfat","options":"ro"}}}},
                {{"path":"/t","from":"/t","fstype":"zfs","source":"tank/t"}},
                {{"path":"/other","from":"/other","fstype":"zfs","source":"other/t"}},
                {{"path":"/net","from":"/net","fstype":"nfs4","source":"nas:/x"}},
                {{"path":"/run/bko-backup/tree","from":"/","device":"sda1","fstype":"btrfs","source":"/dev/sda1"}},
                {{"path":"/run/bko-backupX","from":"/x","device":"sda3","fstype":"ext4","source":"/dev/sda3"}}{more}]}}"#
            ))
        };
        assert_eq!(
            on(""),
            [
                r#"source / | global | btrfs /dev/sda1 Some("@") Some("/") false"#,
                "source /efi | global | vfat /dev/sda2 None None true",
                r#"source /run/bko-backupX | global | ext4 /dev/sda3 None Some("/x") false"#,
                r#"source /t | global | zfs tank/t None Some("/t") false"#,
            ]
        );
        // One bad entry: none of them.
        assert!(on(r#",{"path":"/bad"}"#).is_empty());
    }

    #[test]
    fn boot_entries_and_order() {
        // autorewritten
        let got = items(
            r#"{"boot":{"efi":{"boot_order":["0001","0000"],"entries":[
                {"number":"0000","active":true,"file":"\\a.efi","description":"A","optional":"x",
                 "partition":{"uuid":"P","number":1}},
                {"number":"0001"},
                {"number":2}]}}}"#,
        );
        assert_eq!(
            got,
            [
                r#"boot entry 0000 | global | {"description":"A","file":"\\a.efi","active":true} P"#,
                "boot entry 0001 | global | {} ",
                r#"boot order | global | ["0001","0000"]"#,
            ]
        );
        let null = items(r#"{"boot":{"efi":{"boot_order":null}}}"#);
        assert_eq!(null, ["boot order | global | null"]);
        assert!(items(r#"{"boot":{"efi":null}}"#).is_empty());
    }

    /// Of two items with one name the later stands: a disk's, a partition's,
    /// an array's, a device-mapper device's.
    #[test]
    fn the_later_of_one_name() {
        // autorewritten
        let x = |kind: &str| format!(r#""name":"x","content":{{"type":"{kind}"}}"#);
        let (disk, partition) = (x("disk"), x("partition"));
        let disks = format!(r#""disks":[{{"partitions":[{{{partition}}}],{disk}}}]"#);
        let arrays = format!(r#""md_arrays":[{{{}}}]"#, x("array"));
        let dms = format!(r#""dm_devices":[{{{}}}]"#, x("dm"));
        for (storage, stands) in [
            (format!("{{{disks}}}"), "partition"),
            (format!("{{{arrays},{disks}}}"), "array"),
            (format!("{{{dms},{arrays},{disks}}}"), "dm"),
        ] {
            let want = format!(r#"content x | global | {{"type":"{stands}"}}"#);
            assert!(storage_items(&storage).contains(&want), "{storage}");
        }
    }

    /// F5's kind: a subvolume made in the window; the run's own snapshot
    /// left out.
    #[test]
    fn subvolume_made_in_the_window() {
        // autorewritten
        let l = corpus("leap16");
        let first = r#"{"id":266,"#;
        let snapper = edit(
            &l,
            first,
            r#"{"id":267,"gen":50,"parent":265,"top_level":265,"parent_uuid":null,"uuid":"x","path":"<FS_TREE>/@/.snapshots/2/snapshot","readonly":true,"properties":null},{"id":266,"#,
        );
        let made = ["subvolume bc000000-0000-4000-8000-000000000004 267 was made"];
        assert_eq!(differ(&l, &snapper), made);
        // Only in the scope of a btrfs read live.
        let within = |uuid| {
            let scopes: BTreeSet<String> = [btrfs_scope(uuid)].into();
            differences(&shape(&l), &shape(&snapper), Some(&scopes))
        };
        assert_eq!(within("BC000000-0000-4000-8000-000000000004"), made);
        assert!(within("ffff").is_empty());

        let own = edit(
            &l,
            first,
            r#"{"id":267,"gen":50,"parent":5,"top_level":5,"parent_uuid":"y","uuid":"x","path":"<FS_TREE>/.bko-backup-snap/20261221-101500/266","readonly":true,"properties":null},{"id":266,"#,
        );
        assert!(differ(&l, &own).is_empty());
    }

    /// An LV made in the window; the run's own snapshots left out, a classic
    /// one with all it brings along.
    #[test]
    fn lv_made_in_the_window() {
        // autorewritten
        let l = corpus("rocky10-lvm");
        let with_lvs = |lvs: &str| {
            let first = r#""logical_volumes":[{"name":"swap""#;
            let more = format!(r#""logical_volumes":[{lvs},{{"name":"swap""#);
            edit(&l, first, &more)
        };
        let new = with_lvs(r#"{"name":"new","id":"n","size_bytes":4194304,"segments":[]}"#);
        let d = differ(&l, &new);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(
            d[0].starts_with("lv ") && d[0].ends_with("/new was made"),
            "{d:?}"
        );
        let own = with_lvs(
            r#"{"name":"bko-backup-20261221-101500","id":"n","size_bytes":4194304,"segments":[]}"#,
        );
        assert!(differ(&l, &own).is_empty());

        // A classic snapshot of the run's: its COW store, its `snapshotN`
        // (VISIBLE in the metadata), the device-mapper devices it adds and
        // a throwaway replay snapshot of bko-holt ro-mount's.
        let own = with_lvs(
            r#"{"name":"bko-backup-20261221-101500.0","id":"c","status":["READ"],"flags":["ACTIVATION_SKIP"],"tags":["bko-backup"],"size_bytes":4194304,"segments":[{"type":"striped"}]},{"name":"snapshot0","id":"s","status":["READ","WRITE","VISIBLE"],"segments":[{"type":"snapshot","origin":"root","cow_store":"bko-backup-20261221-101500.0"}]}"#,
        );
        let own = edit(
            &own,
            r#""dm_devices":["#,
            r#""dm_devices":[{"name":"dm-7","dm":{"dm_name":"rl_host--1-root-real","lv":"root-real","target":"lvm"},"content":{"type":"xfs","uuid":"u"}},{"name":"dm-8","dm":{"dm_name":"rl_host--1-bko--backup--20261221--101500.0-cow","lv":"bko-backup-20261221-101500.0-cow","target":"lvm"}},{"name":"dm-9","dm":{"dm_name":"rl_host--1-bko--backup--20261221--101500.0","lv":"bko-backup-20261221-101500.0","target":"lvm"},"content":{"type":"xfs","uuid":"u"}},{"name":"dm-10","dm":{"dm_name":"bko-holt-4242-mount","target":"unknown"},"content":{"type":"xfs","uuid":"u"}},"#,
        );
        assert!(differ(&l, &own).is_empty());

        // Someone else's snapshot is a difference.
        let theirs = with_lvs(
            r#"{"name":"snap","id":"c","size_bytes":4194304,"segments":[{"type":"striped"}]},{"name":"snapshot0","id":"s","segments":[{"type":"snapshot","origin":"root","cow_store":"snap"}]}"#,
        );
        assert_eq!(differ(&l, &theirs).len(), 2);
    }

    /// A thin snapshot moves the pool's `transaction_id`: not a difference;
    /// a thin LV's own fields are.
    #[test]
    fn thin_pool_counter_ignored() {
        // autorewritten
        let l = corpus("vanilla3");
        let moved = edit(&l, r#""transaction_id":2"#, r#""transaction_id":3"#);
        assert!(differ(&l, &moved).is_empty());
        let grown = edit(&l, r#""device_id":1"#, r#""device_id":9"#);
        let d = differ(&l, &grown);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(
            d[0].starts_with("lv ") && d[0].ends_with(" changed"),
            "{d:?}"
        );
    }

    /// A dataset made in the window; the run's own snapshot and a Docker
    /// layer left out.
    #[test]
    fn dataset_made_in_the_window() {
        let l = corpus("ubuntu26-zfs");
        let more = edit(
            &l,
            r#""datasets":[{"#,
            r#""datasets":[{"name":"rpool/new","type":"filesystem","mountpoint":"/new","canmount":"on","mounted":"yes"},{"name":"rpool/ROOT@bko-backup-20261221-101500","type":"snapshot"},{"name":"rpool/docker/abc","type":"filesystem","mountpoint":"legacy","canmount":"on","mounted":"no"},{"#,
        );
        assert_eq!(differ(&l, &more), ["dataset rpool/new was made"]);
    }

    /// A's items first, in the order of their names, then what B has more;
    /// each asked by its own scope.
    #[test]
    fn differences_said_in_order() {
        // autorewritten
        let names = |names: &str| names.split(' ').map(str::to_string).collect::<Vec<_>>();
        let mut a = made_of(names("b c e"), "one", "v");
        a.0.extend(made_of(names("d"), "two", "v").0);
        let mut b = made_of(names("a c"), "two", "v");
        b.0.extend(made_of(names("d e"), "two", "w").0);
        // (c moved to another scope: that alone is no difference.)
        let all = ["b went away", "d changed", "e changed", "a was made"];
        assert_eq!(differences(&a, &b, None), all);

        let within = |scopes: &[&str]| {
            let scopes = scopes.iter().map(ToString::to_string).collect();
            differences(&a, &b, Some(&scopes))
        };
        assert_eq!(within(&["one", "two"]), all);
        assert_eq!(within(&["one"]), ["b went away", "e changed"]);
        assert_eq!(within(&["two"]), ["d changed", "a was made"]);
        assert!(within(&[]).is_empty());
    }

    #[test]
    fn many_said_capped() {
        // autorewritten
        let gone = |n: usize| {
            let a = made_of((0..n).map(|i| format!("k{i:02}")), GLOBAL, "v");
            differences(&a, &Shape::default(), None)
        };
        let d = gone(20);
        assert_eq!(d.len(), 11);
        assert_eq!(d[9], "k09 went away");
        assert_eq!(d[10], "and 10 more");
        assert_eq!(gone(11)[10], "and 1 more");
        assert_eq!(gone(10), d[..10]);
    }
}
