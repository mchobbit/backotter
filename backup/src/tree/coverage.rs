//! What the tree must cover (docs/design/bko-backup.md, Run step 4), from
//! the dump made with one `--only-disk` per recorded disk:
//!
//! - every file system on the recorded disks, through any stack of
//!   partitions, md, LUKS and LVM, is mounted by the system (so in the
//!   tree, or left out on purpose by the dump: Ubuntu's ZFS keystore), is
//!   a hint's device, is another device of a file system that is (a btrfs
//!   or bcachefs over several), or is left out by setup (by UUID);
//!   bs1-common's `check_coverage`, widened from its list of types to every
//!   device the dump probed as a file system;
//! - every ZFS filesystem dataset of the recorded disks' pools with
//!   `canmount` not `off` and a mountpoint is a tree source, a hint source,
//!   left out by setup (it or a parent), or, when nothing mounts it and
//!   `canmount=on`, mounted read-only for the run (`Origin::Unmounted`);
//!   one whose key isn't loaded is refused, and one with `canmount=noauto`
//!   that nothing mounts too (bko-holt load mounts only the `noauto`
//!   datasets the dump saw mounted, so its files would come back in its
//!   parent's);
//! - the target is on none of the recorded disks.

use super::sources::{layout_pools, pool_of};
use super::{Entry, Hint, Origin, Refusals, Setup, path_ok};
use bko_holt::json::Value;
use std::collections::BTreeSet;

/// Options of the read-only mount of a dataset nothing mounts, as the
/// dump's hints for an inactive boot environment's (`crate::zfs_be`).
pub const DATASET_OPTIONS: &str = "ro,zfsutil,nodev,nosuid,noexec";

/// One device of the layout, as coverage needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dev {
    pub name: String,
    pub path: Option<String>,
    pub links: Vec<String>,
    pub fstype: Option<String>,
    pub usage: Option<String>,
    pub uuid: Option<String>,
    pub label: Option<String>,
    pub mounted: bool,
}

/// Every device the layout describes: the disks, their partitions, md
/// arrays, device-mapper and loop devices, and the rest.
pub fn devices(layout: &Value) -> Vec<Dev> {
    let one = |d: &Value| -> Option<Dev> {
        let s = |k: &[&str]| d.str_at(k).map(str::to_string);
        Some(Dev {
            name: d.get_str("name")?.to_string(),
            path: s(&["path"]),
            links: d
                .arr_at(&["links"])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            fstype: s(&["content", "type"]),
            usage: s(&["content", "usage"]),
            uuid: s(&["content", "uuid"]),
            label: s(&["content", "label"]),
            mounted: !d.arr_at(&["mounted_at"]).is_empty(),
        })
    };
    let mut out = Vec::new();
    for disk in layout.arr_at(&["storage", "disks"]) {
        out.extend(one(disk));
        out.extend(disk.arr_at(&["partitions"]).iter().filter_map(one));
    }
    for k in ["md_arrays", "dm_devices", "loop_devices", "other_devices"] {
        out.extend(layout.arr_at(&["storage", k]).iter().filter_map(one));
    }
    out
}

/// The recorded disks the dump describes, by kernel name.
pub fn recorded_disks(layout: &Value) -> BTreeSet<String> {
    layout
        .arr_at(&["storage", "disks"])
        .iter()
        .filter_map(|d| d.get_str("name"))
        .map(str::to_string)
        .collect()
}

/// Whether hint device H (`/dev/X`, a link to it, or a kernel name) is D.
fn names(d: &Dev, h: &str) -> bool {
    h == d.name
        || h.strip_prefix("/dev/") == Some(d.name.as_str())
        || d.path.as_deref() == Some(h)
        || d.links.iter().any(|l| l == h)
}

fn same_uuid(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// How a file system is said: `vdb1 (ext4, UUID ..., label "data")`.
pub fn shown(d: &Dev) -> String {
    use std::fmt::Write;
    let mut s = format!("{} ({}", d.name, d.fstype.as_deref().unwrap_or("?"));
    if let Some(u) = &d.uuid {
        let _ = write!(s, ", UUID {u}");
    }
    if let Some(l) = &d.label {
        let _ = write!(s, ", label {l:?}");
    }
    s + ")"
}

/// Every file system on the recorded disks is in the tree (or left out by
/// setup, said in SAID); refusals go to R.
pub fn filesystems(
    devs: &[Dev],
    entries: &[Entry],
    setup: &Setup<'_>,
    said: &mut Vec<String>,
    r: &mut Refusals,
) {
    let hinted = |d: &Dev| {
        entries.iter().any(|e| match &e.origin {
            Origin::Hint(h) => names(d, &h.device) || e.device.as_deref() == Some(d.name.as_str()),
            _ => false,
        })
    };
    let fs: Vec<&Dev> = devs
        .iter()
        .filter(|d| {
            d.usage.as_deref() == Some("filesystem") && d.fstype.as_deref() != Some("zfs_member")
        })
        .collect();
    let covered_uuids: Vec<&str> = fs
        .iter()
        .filter(|d| d.mounted || hinted(d))
        .filter_map(|d| d.uuid.as_deref())
        .collect();
    let mut done = BTreeSet::new();
    for d in fs {
        if !done.insert(d.name.clone()) || d.mounted || hinted(d) {
            continue;
        }
        let uuid = d.uuid.as_deref();
        if uuid.is_some_and(|u| covered_uuids.iter().any(|c| same_uuid(c, u))) {
            continue;
        }
        if let Some(u) = uuid.filter(|u| setup.left_out_uuid(u)) {
            said.push(format!(
                "{}: left out by setup (UUID {u}): a restore doesn't bring it back",
                shown(d)
            ));
            continue;
        }
        r.add(
            "uncovered",
            format!(
                "{} is on a recorded disk and nothing mounts it, so it wouldn't be in the backup and a restore would make it empty: mount it (in fstab, so the restored system mounts it too), or leave it out with setup",
                shown(d)
            ),
        );
    }
}

/// The target's file system isn't on a recorded disk.
pub fn target(devs: &[Dev], setup: &Setup<'_>, r: &mut Refusals) {
    let Some(t) = setup.target_uuid else {
        return;
    };
    if let Some(d) = devs
        .iter()
        .find(|d| d.uuid.as_deref().is_some_and(|u| same_uuid(u, t)))
    {
        r.add(
            "target_recorded",
            format!(
                "the backup drive's file system (UUID {t}) is {}, on a recorded disk: it would be in its own backup",
                d.name
            ),
        );
    }
}

/// One dataset of the layout, as coverage needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dataset {
    pub name: String,
    pub mountpoint: String,
    pub canmount: String,
    pub mounted: bool,
    /// Its key isn't loaded (`keystatus` `unavailable`).
    pub locked: bool,
}

/// The filesystem datasets of the recorded disks' pools.
pub fn datasets(layout: &Value) -> Vec<Dataset> {
    let pools = layout_pools(layout);
    layout
        .arr_at(&["storage", "zfs", "tools", "datasets"])
        .iter()
        .filter(|d| d.get_str("type") == Some("filesystem"))
        .filter_map(|d| {
            let name = d.get_str("name")?.to_string();
            if !pools.contains(pool_of(&name)) {
                return None;
            }
            Some(Dataset {
                mountpoint: d.get_str("mountpoint").unwrap_or("none").to_string(),
                canmount: d.get_str("canmount").unwrap_or("on").to_string(),
                mounted: d.get_str("mounted") == Some("yes"),
                locked: d.get_str("keystatus") == Some("unavailable"),
                name,
            })
        })
        .collect()
}

/// Every dataset that holds files at a mount point is in the tree: as a
/// source, a hint source, left out by setup (said), or read through a
/// read-only mount made for the run (an entry added to ENTRIES); refusals
/// go to R.
pub fn zfs(
    sets: &[Dataset],
    entries: &mut Vec<Entry>,
    setup: &Setup<'_>,
    said: &mut Vec<String>,
    r: &mut Refusals,
) {
    let mut added = Vec::new();
    for d in sets {
        if d.canmount == "off" || !d.mountpoint.starts_with('/') {
            continue;
        }
        if !path_ok(&d.mountpoint) {
            r.add(
                "tree",
                format!(
                    "ZFS dataset {}: mountpoint {:?} isn't a plain absolute path",
                    d.name, d.mountpoint
                ),
            );
            continue;
        }
        let in_tree = entries.iter().any(|e| {
            e.fstype == "zfs"
                && (e.source == d.name
                    || matches!(&e.origin, Origin::Hint(h) if h.device == d.name))
        });
        if in_tree {
            continue;
        }
        if setup.left_out_dataset(&d.name) {
            said.push(format!(
                "ZFS dataset {} ({}): left out by setup: a restore makes it empty",
                d.name, d.mountpoint
            ));
            continue;
        }
        if d.locked {
            r.add(
                "zfs_key",
                format!(
                    "ZFS dataset {} ({}) is encrypted and its key isn't loaded, so it can't be read: load its key (zfs load-key) and mount it before the run, or leave it out with setup",
                    d.name, d.mountpoint
                ),
            );
            continue;
        }
        if d.mounted {
            r.add(
                "zfs_unplaced",
                format!(
                    "ZFS dataset {} is mounted, but not where the dump's backup sources have it: dump again, or leave it out with setup",
                    d.name
                ),
            );
            continue;
        }
        if d.canmount != "on" {
            r.add(
                "zfs_unmounted",
                format!(
                    "ZFS dataset {} (canmount={}, mountpoint {}) isn't mounted, and a restore wouldn't mount it to put its files back (bko-holt load mounts the noauto datasets the dump saw mounted, only): mount it before the run, or leave it out with setup",
                    d.name, d.canmount, d.mountpoint
                ),
            );
            continue;
        }
        if let Some(e) = entries
            .iter()
            .chain(added.iter())
            .find(|e: &&Entry| e.path == d.mountpoint)
        {
            r.add(
                "zfs_unmounted",
                format!(
                    "ZFS dataset {} isn't mounted, and its mount point {} holds {} ({}) already: leave it out with setup, or set its mountpoint",
                    d.name, d.mountpoint, e.source, e.fstype
                ),
            );
            continue;
        }
        said.push(format!(
            "ZFS dataset {} isn't mounted (canmount=on): mounted read-only at {} for the backup",
            d.name, d.mountpoint
        ));
        added.push(Entry {
            path: d.mountpoint.clone(),
            fstype: "zfs".into(),
            source: d.name.clone(),
            device: None,
            subvol: None,
            origin: Origin::Unmounted(Hint {
                device: d.name.clone(),
                fstype: "zfs".into(),
                options: DATASET_OPTIONS.into(),
                command: None,
            }),
        });
    }
    if !added.is_empty() {
        entries.extend(added);
        super::sources::sort_parents_first(entries);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{LeftOut, LeftOutId};
    use bko_holt::json::parse as json;

    fn dev(name: &str, ty: &str, uuid: &str, mounted: bool) -> Dev {
        Dev {
            name: name.into(),
            path: Some(format!("/dev/{name}")),
            links: vec![format!("/dev/disk/by-uuid/{uuid}")],
            fstype: Some(ty.into()),
            usage: Some(
                if ty == "crypto_LUKS" {
                    "crypto"
                } else {
                    "filesystem"
                }
                .into(),
            ),
            uuid: Some(uuid.into()),
            label: None,
            mounted,
        }
    }

    fn entry(path: &str, origin: Origin, device: Option<&str>) -> Entry {
        Entry {
            path: path.into(),
            fstype: "ext4".into(),
            source: format!("/dev/{}", device.unwrap_or("x")),
            device: device.map(str::to_string),
            subvol: None,
            origin,
        }
    }

    #[test]
    fn file_systems_covered() {
        let devs = vec![
            dev("vda1", "vfat", "AB12-CD34", true),
            dev("vda2", "crypto_LUKS", "l", false),
            dev("vda3", "btrfs", "b-1", true),
            dev("vdb1", "btrfs", "B-1", false),
            dev("vdb2", "ext4", "e-2", false),
            dev("vdb3", "ext4", "e-3", false),
            dev("vdb4", "xfs", "x-4", false),
            dev("vdb5", "ntfs", "n-5", false),
        ];
        let hint = Hint {
            device: "/dev/disk/by-uuid/e-2".into(),
            fstype: "ext4".into(),
            options: "ro".into(),
            command: None,
        };
        let entries = vec![
            entry("/", Origin::Live { from: "/".into() }, Some("vda3")),
            entry("/boot/init", Origin::Hint(hint), None),
        ];
        let lo = [LeftOut {
            id: LeftOutId::Uuid("X-4".into()),
            path: Some("/data".into()),
        }];
        let setup = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let (mut said, mut r) = (Vec::new(), Refusals::default());
        filesystems(&devs, &entries, &setup, &mut said, &mut r);
        // vdb1: another device of the mounted btrfs (UUIDs in any case);
        // vdb2: the hint's device by a link; vdb4: left out.
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("vdb4 (xfs, UUID x-4)"), "{said:?}");
        let texts: Vec<&str> = r.list.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert!(texts[0].starts_with("vdb3 (ext4, UUID e-3) is on a recorded disk"));
        assert!(texts[1].starts_with("vdb5 (ntfs"));
        assert!(r.list.iter().all(|(c, _)| *c == "uncovered"));
    }

    #[test]
    fn target_not_recorded() {
        let devs = vec![dev("vdb1", "ext4", "aaaa-1", true)];
        let mut r = Refusals::default();
        let setup = Setup {
            left_out: &[],
            target_uuid: Some("AAAA-1"),
        };
        target(&devs, &setup, &mut r);
        assert_eq!(r.list[0].0, "target_recorded");
        let mut r = Refusals::default();
        target(
            &devs,
            &Setup {
                left_out: &[],
                target_uuid: Some("b"),
            },
            &mut r,
        );
        assert!(r.list.is_empty());
    }

    fn ds(name: &str, mp: &str, canmount: &str, mounted: bool, locked: bool) -> Dataset {
        Dataset {
            name: name.into(),
            mountpoint: mp.into(),
            canmount: canmount.into(),
            mounted,
            locked,
        }
    }

    #[test]
    fn datasets_covered() {
        let sets = vec![
            ds("z", "/", "off", false, false),
            ds("z/ROOT", "none", "on", false, false),
            ds("z/ROOT/void", "/", "noauto", true, false),
            ds("z/ROOT/old", "/", "noauto", false, false),
            ds("z/home", "/home", "on", true, false),
            ds("z/secret", "/secret", "on", false, true),
            ds("z/kept/inner", "/kept/inner", "on", false, true),
            ds("z/data", "/data", "on", false, false),
            ds("z/data/x", "/data/x", "on", false, false),
            ds("z/shadow", "/home", "on", false, false),
            ds("z/elsewhere", "/e", "on", true, false),
            ds("z/legacy", "legacy", "on", false, false),
            ds("z/be", "/", "noauto", false, false),
        ];
        let zfs_entry = |path: &str, src: &str| Entry {
            path: path.into(),
            fstype: "zfs".into(),
            source: src.into(),
            device: None,
            subvol: None,
            origin: Origin::Live { from: path.into() },
        };
        let mut entries = vec![
            zfs_entry("/", "z/ROOT/void"),
            zfs_entry("/home", "z/home"),
            Entry {
                origin: Origin::Hint(Hint {
                    device: "z/be".into(),
                    fstype: "zfs".into(),
                    options: "ro,zfsutil".into(),
                    command: None,
                }),
                ..zfs_entry("/run/bko-be/be", "z/be")
            },
        ];
        let lo = [LeftOut {
            id: LeftOutId::Dataset("z/kept".into()),
            path: None,
        }];
        let setup = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let (mut said, mut r) = (Vec::new(), Refusals::default());
        zfs(&sets, &mut entries, &setup, &mut said, &mut r);
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["/", "/data", "/data/x", "/home", "/run/bko-be/be"]);
        assert!(
            matches!(&entries[1].origin, Origin::Unmounted(h) if h.device == "z/data" && h.options == DATASET_OPTIONS)
        );
        let got: Vec<(&str, &str)> = r
            .list
            .iter()
            .map(|(c, t)| (*c, t.split(' ').nth(2).unwrap_or("")))
            .collect();
        assert_eq!(
            got,
            [
                ("zfs_unmounted", "z/ROOT/old"),
                ("zfs_key", "z/secret"),
                ("zfs_unmounted", "z/shadow"),
                ("zfs_unplaced", "z/elsewhere"),
            ]
        );
        assert!(
            said.iter()
                .any(|s| s.contains("z/kept/inner") && s.contains("left out")),
            "{said:?}"
        );
        assert_eq!(
            said.iter()
                .filter(|s| s.contains("mounted read-only"))
                .count(),
            2
        );
    }

    #[test]
    fn layout_read() {
        let l = json(
            r#"{"storage": {
                "disks": [{"name": "vda", "path": "/dev/vda", "content": null, "mounted_at": [],
                           "partitions": [{"name": "vda1", "links": ["/dev/disk/by-uuid/U"], "content": {"type": "ext4", "usage": "filesystem", "uuid": "U", "label": "l"}, "mounted_at": ["/"]}]}],
                "dm_devices": [{"name": "dm-0", "path": "/dev/dm-0", "content": {"type": "xfs", "usage": "filesystem", "uuid": "V"}, "mounted_at": []}],
                "zfs": {"pools_from_labels": [{"name": "z"}],
                        "tools": {"datasets": [{"name": "z/a", "type": "filesystem", "mountpoint": "/a", "canmount": "on", "mounted": "no", "keystatus": "unavailable"},
                                               {"name": "z/v", "type": "volume"},
                                               {"name": "other/b", "type": "filesystem", "mountpoint": "/b"}]}}}}"#,
        )
        .unwrap();
        let d = devices(&l);
        assert_eq!(d.len(), 3);
        assert_eq!(d[1].label.as_deref(), Some("l"));
        assert!(d[1].mounted && !d[2].mounted);
        assert_eq!(recorded_disks(&l).into_iter().collect::<Vec<_>>(), ["vda"]);
        assert_eq!(datasets(&l), [ds("z/a", "/a", "on", false, true)]);
    }
}
