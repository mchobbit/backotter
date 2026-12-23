//! What the tree must cover (docs/design/bko-backup.md, Run step 4), from
//! the dump made with one `--only-disk` per recorded disk:
//!
//! - every file system on the recorded disks, through any stack of
//!   partitions, md, LUKS and LVM, is mounted by the system (so in the
//!   tree, or left out on purpose by the dump: Ubuntu's ZFS keystore) and
//!   not only under another file system's mount at the same path, is a
//!   hint's device, is another device of a file system that is (a btrfs
//!   or bcachefs over several; a copy with the same UUID isn't), or is
//!   left out by setup (by UUID); bs1-common's `check_coverage`, widened
//!   from its list of types to every device the dump probed as a file
//!   system;
//! - every LUKS container, md member and LVM physical volume is open (a
//!   closed one's file systems were never probed), or left out by setup;
//! - every btrfs subvolume is mounted or under one that is (`subvolumes`);
//! - every ZFS filesystem dataset of the recorded disks' pools with
//!   `canmount` not `off` and a mountpoint is a tree source, a hint source,
//!   left out by setup (it or a parent), or, when nothing mounts it and
//!   `canmount=on`, read for the run (`Origin::Unmounted`: from its
//!   snapshot, snap/zfs.rs, else mounted read-only, said there);
//!   one whose key isn't loaded is refused, and one with `canmount=noauto`
//!   that nothing mounts too (bko-holt load mounts only the `noauto`
//!   datasets the dump saw mounted, so its files would come back in its
//!   parent's); a `mountpoint=legacy` one nothing mounts is said, not in
//!   the backup;
//! - each is mounted at a path the layout can name (UTF-8);
//! - the target is on none of the recorded disks.

use super::sources::{layout_pools, pool_of};
use super::{Entry, Hint, Origin, Refusals, Setup, exact, path_ok};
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
    /// Where the system mounts it (the dump's `mounted_at`).
    pub mounted_at: Vec<String>,
    /// Something is open on it (the dump's `holders`: a LUKS mapping, an
    /// md array, an LVM volume).
    pub held: bool,
    /// For a btrfs or bcachefs, this device's own identity in its file
    /// system (btrfs's device UUID or ID, bcachefs's index), and how many
    /// devices the file system has.
    pub member: Option<String>,
    pub members: Option<u64>,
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
            mounted_at: d
                .arr_at(&["mounted_at"])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            held: !d.arr_at(&["holders"]).is_empty(),
            member: d
                .str_at(&["content", "device", "uuid"])
                .map(str::to_string)
                .or_else(|| {
                    d.at(&["content", "device", "devid"])
                        .or_else(|| d.at(&["content", "dev_idx"]))
                        .and_then(Value::as_u64)
                        .map(|n| n.to_string())
                }),
            members: d
                .at(&["content", "num_devices"])
                .or_else(|| d.at(&["content", "nr_devices"]))
                .and_then(Value::as_u64),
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

/// How a file system is said: `vdb1 (ext4, UUID ..., label "data")`; a
/// device-mapper device with its `/dev/mapper` name too (`dm-2
/// (/dev/mapper/vg-data, ext4, ...)`), since its kernel name says nothing
/// of what it is and changes from boot to boot.
pub fn shown(d: &Dev) -> String {
    use std::fmt::Write;
    let mut s = format!("{} (", d.name);
    if let Some(m) = d.links.iter().find(|l| l.starts_with("/dev/mapper/")) {
        let _ = write!(s, "{m}, ");
    }
    s.push_str(d.fstype.as_deref().unwrap_or("?"));
    if let Some(u) = &d.uuid {
        let _ = write!(s, ", UUID {u}");
    }
    if let Some(l) = &d.label {
        let _ = write!(s, ", label {l:?}");
    }
    s + ")"
}

/// The containers coverage judges when nothing is open on them: what is
/// in one is in no backup unless it is opened (a LUKS volume, an md
/// member, an LVM physical volume), and a restore makes it empty.
const CONTAINERS: &[(&str, &str)] = &[
    ("crypto_LUKS", "LUKS container"),
    ("linux_raid_member", "md RAID member"),
    ("LVM2_member", "LVM physical volume"),
];

/// Whether A and B are two devices of one btrfs or bcachefs: the same type
/// and file system UUID, more than one device in it, and each its own
/// device in it.  A copy of a device (dd, an LVM snapshot, a mirrored ESP)
/// has the UUID and isn't another device of the file system.
fn same_fs_other_device(a: &Dev, b: &Dev) -> bool {
    let multi = matches!(a.fstype.as_deref(), Some("btrfs" | "bcachefs"));
    multi
        && a.fstype == b.fstype
        && a.name != b.name
        && matches!((&a.uuid, &b.uuid), (Some(x), Some(y)) if same_uuid(x, y))
        && a.members.is_some_and(|n| n > 1)
        && matches!((&a.member, &b.member), (Some(x), Some(y)) if x != y)
}

/// Every file system on the recorded disks is in the tree (or left out by
/// setup, said in SAID), and every LUKS container, md member and LVM
/// physical volume is open; refusals go to R.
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
    let covered: Vec<&Dev> = fs
        .iter()
        .copied()
        .filter(|d| d.mounted || hinted(d))
        .collect();
    let left_out = |d: &Dev| d.uuid.as_deref().is_some_and(|u| setup.left_out_uuid(u));
    let left_said = |d: &Dev, said: &mut Vec<String>| {
        said.push(format!(
            "{}: left out by setup (UUID {}): a restore doesn't bring it back",
            shown(d),
            d.uuid.as_deref().unwrap_or("?")
        ));
    };
    let mut done = BTreeSet::new();
    for d in fs {
        if !done.insert(d.name.clone()) || hinted(d) {
            continue;
        }
        if d.mounted {
            // Mounted: in the tree, unless every mount of it is hidden under
            // another file system's at the same path (the tree, as the
            // running system, shows only the top one).
            if let Some(p) = hidden_at(d, devs, entries).filter(|_| !left_out(d)) {
                r.add(
                    "uncovered",
                    format!(
                        "{} is mounted at {p}, under another file system mounted there, so its files aren't in the backup and a restore would make it empty: unmount the one on top, mount it elsewhere, or leave it out with setup",
                        shown(d)
                    ),
                );
            }
            continue;
        }
        if covered.iter().any(|c| same_fs_other_device(d, c)) {
            continue;
        }
        if left_out(d) {
            left_said(d, said);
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
    for d in devs {
        let Some((_, what)) = CONTAINERS
            .iter()
            .find(|(t, _)| d.fstype.as_deref() == Some(*t))
        else {
            continue;
        };
        if d.held || hinted(d) || !done.insert(d.name.clone()) {
            continue;
        }
        if left_out(d) {
            left_said(d, said);
            continue;
        }
        r.add(
            "uncovered",
            format!(
                "{what} {} isn't open, so nothing in it is in the backup and a restore would make it empty: open it (and mount what is in it) before the run, or leave it out with setup",
                shown(d)
            ),
        );
    }
}

/// The path where mounted D is hidden: every mount of it is at a path
/// where the tree has another file system (the running system's top
/// mount there), and no tree entry is of D.  None when one is.
fn hidden_at(d: &Dev, devs: &[Dev], entries: &[Entry]) -> Option<String> {
    if entries
        .iter()
        .any(|e| e.device.as_deref() == Some(d.name.as_str()))
    {
        return None;
    }
    let other_fs = |e: &Entry| match e.device.as_deref() {
        None => true,
        Some(n) => {
            n != d.name
                && !devs
                    .iter()
                    .find(|x| x.name == n)
                    .is_some_and(|x| same_fs_other_device(d, x))
        }
    };
    let mut first = None;
    for p in &d.mounted_at {
        let top = entries.iter().find(|e| match &e.origin {
            Origin::Live { from } => from == p,
            _ => e.path == *p,
        });
        match top {
            Some(e) if other_fs(e) => {
                first.get_or_insert_with(|| p.clone());
            }
            // The dump's sources have one of two mounts whose paths differ
            // only in bytes that aren't UTF-8.
            None if !exact(p) => {
                first.get_or_insert_with(|| p.clone());
            }
            // A mount the tree has no entry at (an alias in another
            // mount, the keystore the dump leaves out) or one of D's own.
            _ => return None,
        }
    }
    first
}

/// Every one of ENTRIES is at a path the layout can name: one that isn't
/// UTF-8 has U+FFFD in the dump (`exact`), another path.  Refusals go to R.
pub fn named(entries: &[Entry], r: &mut Refusals) {
    for e in entries {
        let from = match &e.origin {
            Origin::Live { from } => from.as_str(),
            _ => "",
        };
        if let Some(p) = [e.path.as_str(), from].into_iter().find(|p| !exact(p)) {
            r.add(
                "uncovered",
                format!(
                    "{} ({}): its mount point {p} isn't UTF-8, which the layout can't name, so a restore would put its files elsewhere: mount it at another path, or leave it out with setup",
                    e.source, e.fstype
                ),
            );
        }
    }
}

/// Every btrfs subvolume on the recorded disks is in the tree: mounted, or
/// under a subvolume that is (the dump's `properties`, null for one no
/// mount reaches).  Not judged: one that holds others that are (openSUSE's
/// `@`, its own files only their mount points), Timeshift's snapshots
/// (load doesn't make them), the tool's own `/.bko-backup-snap`, and a
/// btrfs setup left out.  Refusals go to R.
pub fn subvolumes(layout: &Value, setup: &Setup<'_>, r: &mut Refusals) {
    for fs in layout.arr_at(&["storage", "btrfs"]) {
        let uuid = fs.get_str("uuid").unwrap_or("?");
        if setup.left_out_uuid(uuid) {
            continue;
        }
        let Some(subs) = fs.get("subvolumes").and_then(Value::as_array) else {
            continue;
        };
        let path = |v: &Value| {
            let p = v.get_str("path").unwrap_or("");
            p.strip_prefix("<FS_TREE>/")
                .unwrap_or(p)
                .trim_matches('/')
                .to_string()
        };
        let reached = |v: &Value| !matches!(v.get("properties"), None | Some(Value::Null));
        for v in subs.iter().filter(|v| !reached(v)) {
            let p = path(v);
            let holds_reached = subs
                .iter()
                .any(|w| reached(w) && path(w).starts_with(&format!("{p}/")));
            if p.is_empty()
                || holds_reached
                || timeshift_snapshot(&p)
                || p == crate::sweep::BTRFS_DIR
                || p.starts_with(&format!("{}/", crate::sweep::BTRFS_DIR))
            {
                continue;
            }
            let id = v
                .get("id")
                .and_then(Value::as_u64)
                .map_or_else(String::new, |n| format!(" (ID {n})"));
            r.add(
                "uncovered_subvol",
                format!(
                    "btrfs {uuid}: subvolume {p}{id} is mounted nowhere and under no subvolume that is, so it wouldn't be in the backup and a restore would make it empty: mount it (in fstab, so the restored system mounts it too), or delete it if it isn't needed"
                ),
            );
        }
    }
}

/// Load's rule (load/commands.rs `timeshift_snapshot`): a subvolume
/// `timeshift-btrfs/snapshots/NAME/@...` at the top level.
fn timeshift_snapshot(p: &str) -> bool {
    p.strip_prefix("timeshift-btrfs/snapshots/")
        .and_then(|r| r.split_once('/'))
        .is_some_and(|(name, sub)| !name.is_empty() && sub.starts_with('@') && !sub.contains('/'))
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

/// How many legacy datasets nothing mounts are named one by one.
const LEGACY_NAMED: usize = 5;

/// Every dataset that holds files at a mount point is in the tree: as a
/// source, a hint source, left out by setup (said, unless it is in DROPPED:
/// a mounted one `plan` took out of the tree, said there), or read
/// through a read-only mount made for the run (an entry added to ENTRIES);
/// a `mountpoint=legacy` one nothing mounts is said; refusals go to R.
#[allow(clippy::too_many_lines)]
pub fn zfs(
    sets: &[Dataset],
    entries: &mut Vec<Entry>,
    setup: &Setup<'_>,
    dropped: &BTreeSet<String>,
    said: &mut Vec<String>,
    r: &mut Refusals,
) {
    let mut added = Vec::new();
    let mut legacy = Vec::new();
    for d in sets {
        let is_legacy = d.mountpoint == "legacy";
        if d.canmount == "off" || !(d.mountpoint.starts_with('/') || is_legacy) {
            continue;
        }
        if !is_legacy && !path_ok(&d.mountpoint) {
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
            if !dropped.contains(&d.name) {
                said.push(format!(
                    "ZFS dataset {} ({}): left out by setup: a restore makes it empty",
                    d.name, d.mountpoint
                ));
            }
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
        if is_legacy {
            // fstab's or a unit's to mount (Docker's zfs driver's layers,
            // a noauto or nofail line): no mount point to read it at, nor
            // one a restore would mount it at.
            legacy.push(d.name.clone());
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
            "ZFS dataset {} isn't mounted (canmount=on): backed up at its mount point {}",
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
    if !legacy.is_empty() {
        let mut named = legacy
            .iter()
            .take(LEGACY_NAMED)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if legacy.len() > LEGACY_NAMED {
            use std::fmt::Write;
            let _ = write!(named, " and {} more", legacy.len() - LEGACY_NAMED);
        }
        said.push(format!(
            "ZFS dataset{} {named} (mountpoint=legacy) {} mounted, so not in the backup: a restore makes {} empty",
            if legacy.len() == 1 { "" } else { "s" },
            if legacy.len() == 1 { "isn't" } else { "aren't" },
            if legacy.len() == 1 { "it" } else { "them" },
        ));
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
                match ty {
                    "crypto_LUKS" => "crypto",
                    "linux_raid_member" | "LVM2_member" => "raid",
                    _ => "filesystem",
                }
                .into(),
            ),
            uuid: Some(uuid.into()),
            label: None,
            mounted,
            mounted_at: if mounted {
                vec![format!("/{name}")]
            } else {
                Vec::new()
            },
            held: true,
            member: Some(format!("m-{name}")),
            members: (ty == "btrfs").then_some(2),
        }
    }

    /// A device-mapper device is said with its /dev/mapper name (an LV
    /// nothing mounts was said only as "dm-2" in BB5's QEMU proof, F7).
    #[test]
    fn a_dm_device_is_said_with_its_mapper_name() {
        let mut d = dev("dm-2", "ext4", "U", false);
        d.links.extend([
            "/dev/mapper/ubuntu--vg-bb5f7".to_string(),
            "/dev/ubuntu-vg/bb5f7".to_string(),
        ]);
        assert_eq!(
            shown(&d),
            "dm-2 (/dev/mapper/ubuntu--vg-bb5f7, ext4, UUID U)"
        );
        assert_eq!(
            shown(&dev("vdb1", "ext4", "U", false)),
            "vdb1 (ext4, UUID U)"
        );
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

    /// A copy with a mounted file system's UUID (a mirrored ESP, a cloned
    /// ext4, a btrfs device copied whole) isn't covered by it.
    #[test]
    fn copies_not_covered() {
        let mut copy = dev("vdb3", "btrfs", "b-1", false);
        copy.member = Some("m-vda3".into());
        let mut single = dev("vdc3", "btrfs", "s-1", false);
        single.members = Some(1);
        let devs = vec![
            dev("vda1", "vfat", "AB12-CD34", true),
            dev("vdb1", "vfat", "AB12-CD34", false),
            dev("vda2", "ext4", "e-1", true),
            dev("vdb2", "ext4", "e-1", false),
            dev("vda3", "btrfs", "b-1", true),
            copy,
            dev("vdc1", "btrfs", "b-1", false),
            dev("vdc2", "btrfs", "s-1", true),
            single,
        ];
        let (mut said, mut r) = (Vec::new(), Refusals::default());
        let setup = Setup {
            left_out: &[],
            target_uuid: None,
        };
        filesystems(&devs, &[], &setup, &mut said, &mut r);
        let names: Vec<&str> = r
            .list
            .iter()
            .map(|(_, t)| t.split(' ').next().unwrap())
            .collect();
        // vdc1: the btrfs's other device.
        assert_eq!(names, ["vdb1", "vdb2", "vdb3", "vdc3"], "{:?}", r.list);
    }

    #[test]
    fn closed_containers() {
        let mut luks = dev("vda3", "crypto_LUKS", "l-1", false);
        luks.held = false;
        let mut md = dev("vdb1", "linux_raid_member", "r-1", false);
        md.held = false;
        let mut pv = dev("vdb2", "LVM2_member", "p-1", false);
        pv.held = false;
        let devs = vec![dev("vda2", "crypto_LUKS", "l-0", false), luks, md, pv];
        let lo = [LeftOut {
            id: LeftOutId::Uuid("P-1".into()),
            path: None,
        }];
        let setup = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let (mut said, mut r) = (Vec::new(), Refusals::default());
        filesystems(&devs, &[], &setup, &mut said, &mut r);
        let texts: Vec<&str> = r.list.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert!(texts[0].starts_with("LUKS container vda3 (crypto_LUKS, UUID l-1) isn't open"));
        assert!(texts[1].starts_with("md RAID member vdb1"));
        assert!(
            said.len() == 1 && said[0].starts_with("vdb2 (LVM2_member"),
            "{said:?}"
        );
    }

    /// A file system mounted only under another one's mount at the same
    /// path isn't in the tree.
    #[test]
    fn hidden_mounts() {
        let mut lower = dev("vdb1", "ext4", "e-1", true);
        lower.mounted_at = vec!["/data".into()];
        let mut upper = dev("vdb2", "xfs", "x-2", true);
        upper.mounted_at = vec!["/data".into()];
        let mut twice = dev("vdb3", "ext4", "e-3", true);
        twice.mounted_at = vec!["/data".into(), "/run/keys".into()];
        let mut other = dev("vdc1", "btrfs", "b-1", true);
        other.mounted_at = vec!["/pool".into()];
        let devs = vec![
            lower,
            upper,
            twice,
            dev("vdc0", "btrfs", "b-1", true),
            other,
        ];
        let entries = vec![
            entry(
                "/data",
                Origin::Live {
                    from: "/data".into(),
                },
                Some("vdb2"),
            ),
            entry(
                "/pool",
                Origin::Live {
                    from: "/pool".into(),
                },
                Some("vdc0"),
            ),
        ];
        let (mut said, mut r) = (Vec::new(), Refusals::default());
        let setup = Setup {
            left_out: &[],
            target_uuid: None,
        };
        filesystems(&devs, &entries, &setup, &mut said, &mut r);
        // vdb3: its mount at /run/keys has no entry (the keystore's); vdc1:
        // the other device of /pool's btrfs.
        let texts: Vec<&str> = r.list.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(texts.len(), 1, "{texts:?}");
        assert!(texts[0].starts_with("vdb1 (ext4, UUID e-1) is mounted at /data, under another"));
    }

    #[test]
    fn btrfs_subvolumes() {
        let l = json(
            r#"{"storage": {"btrfs": [
                {"uuid": "b-1", "subvolumes": [
                    {"path": "<FS_TREE>/@", "id": 256, "properties": {"ro": "false"}},
                    {"path": "<FS_TREE>/@data", "id": 257, "properties": null},
                    {"path": "<FS_TREE>/box", "id": 258, "properties": null},
                    {"path": "<FS_TREE>/box/home", "id": 259, "properties": {}},
                    {"path": "<FS_TREE>/timeshift-btrfs/snapshots/2026-12-01_10-00-01/@", "id": 260, "properties": null},
                    {"path": "<FS_TREE>/.bko-backup-snap/20261216-101500/256", "id": 261, "properties": null},
                    {"path": "<FS_TREE>/@old/@nested", "id": 262, "properties": null}]},
                {"uuid": "b-2", "subvolumes": [{"path": "<FS_TREE>/@x", "id": 256, "properties": null}]},
                {"uuid": "b-3", "subvolumes": null}]}}"#,
        )
        .unwrap();
        let lo = [LeftOut {
            id: LeftOutId::Uuid("B-2".into()),
            path: None,
        }];
        let setup = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let mut r = Refusals::default();
        subvolumes(&l, &setup, &mut r);
        let got: Vec<(&str, &str)> = r
            .list
            .iter()
            .map(|(c, t)| (*c, t.split(' ').nth(3).unwrap_or("")))
            .collect();
        assert_eq!(
            got,
            [
                ("uncovered_subvol", "@data"),
                ("uncovered_subvol", "@old/@nested")
            ]
        );
        assert!(
            r.list[0]
                .1
                .starts_with("btrfs b-1: subvolume @data (ID 257) is mounted nowhere")
        );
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
            ds("z/legacy2", "legacy", "on", false, false),
            ds("z/legacy-off", "legacy", "off", false, false),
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
        zfs(
            &sets,
            &mut entries,
            &setup,
            &BTreeSet::new(),
            &mut said,
            &mut r,
        );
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
                .filter(|s| s.contains("isn't mounted (canmount=on): backed up at its mount point"))
                .count(),
            2
        );
        assert!(
            said.contains(&"ZFS datasets z/legacy, z/legacy2 (mountpoint=legacy) aren't mounted, so not in the backup: a restore makes them empty".to_string()),
            "{said:?}"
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
