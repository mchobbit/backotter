//! What the backup tree must cover (docs/design/bko-backup.md, Run step 4),
//! worked out from a dump made with one `--only-disk` per recorded disk.
//! Whatever is on a recorded disk and in no backup would come back empty, so
//! a run is refused for it unless a rule here says otherwise.
//!
//! - A file system, through any stack of partitions, md, LUKS and LVM
//!   (`filesystems`), is covered when the system mounts it, and not only
//!   under another file system's mount at the same path; when it is a hint's
//!   device; or when it is another device of a covered one (a btrfs or
//!   bcachefs over several, a btrfs's seed device). A copy with the same UUID
//!   isn't. A mounted one that isn't in the tree was left out by the dump on
//!   purpose (Ubuntu's ZFS keystore). This is bs1-common's `check_coverage`,
//!   widened from its list of types to every device the dump probed as a
//!   file system.
//! - A container (`CONTAINERS`: LUKS, md, LVM, GELI, dm-verity, bcache) is
//!   open: a closed one's file systems were never probed. An LVM physical
//!   volume with nothing on it may stay closed (`empty_pvs`).
//! - A disk, partition or volume on which bko-holt recognises nothing, and
//!   which nothing uses, is refused unless setup left it out. One that is
//!   blank, or has no name to be left out by, is only said (`unrecognised`).
//! - A ZFS pool is imported: one that isn't gives the dump no dataset
//!   (`pools`).
//! - A btrfs subvolume is mounted, or under one that is (`subvolumes`).
//! - A ZFS filesystem dataset with a mountpoint and `canmount` not `off` is a
//!   source of the tree or of a hint (`zfs`). One that nothing mounts is
//!   read for the run if it has `canmount=on` (`Origin::Unmounted`: from its
//!   snapshot, snap/zfs.rs, else mounted read-only). It is refused if its key
//!   isn't loaded, or if it has `canmount=noauto`: bko-holt load mounts only
//!   the `noauto` datasets the dump saw mounted, so its files would come back
//!   in its parent's.
//! - A dataset that nothing mounts and that has no mount point of its own
//!   (`mountpoint=legacy`; with files in it, also none or `canmount=off`) is
//!   only said, and so is a ZFS volume with no device.
//! - Every mount point is a path the layout can name: UTF-8 (`named`).
//! - The target is on none of the recorded disks (`target`).
//!
//! What setup left out isn't refused, as long as it is what setup saw
//! (`unlike`). Setup names it by UUID, by its partition's PARTUUID, by a
//! dataset's name (which takes those under it too) or by a pool's GUID. A
//! refusal for something setup can leave out has the name that a left-out
//! entry gives it (`way_out`); what the system needs (`needed`) has none.

use super::sources::{LabelPool, label_pools, labels_taken, layout_pools, pool_of};
use super::{Entry, Hint, Origin, Refusals, Setup, blank, exact, path_ok};
use crate::config::{LeftOut, LeftOutId};
use bko_holt::json::Value;
use bko_holt::load::commands::Taken;
use bko_holt::load::zfslost::SMALL;
use bko_holt::parttable;
use bko_holt::report::{human, system_mount};
use std::collections::{BTreeMap, BTreeSet};

/// Options of the read-only mount of a dataset nothing mounts, as the
/// dump's hints for an inactive boot environment's (`crate::zfs_be`).
pub const DATASET_OPTIONS: &str = "ro,zfsutil,nodev,nosuid,noexec";

/// One device of the layout, as coverage needs it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "what the dump says of it, each by itself"
)]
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
    /// Those of them where another mount hid it, one over a directory above
    /// too, so that files of it are in no backup (the dump's `covered_by`).
    pub hidden: Vec<String>,
    /// What is open on it, by kernel name (a LUKS mapping, an md array,
    /// LVM volumes).
    pub holders: Vec<String>,
    /// For a btrfs or bcachefs, this device's own identity in its file
    /// system: btrfs's device UUID or ID, bcachefs's index.
    pub member: Option<String>,
    /// How many devices that file system has.
    pub members: Option<u64>,
    /// The btrfs that are built on it, a seed device, by UUID: it is a device
    /// of theirs too, with a UUID of its own.
    pub seed_of: Vec<String>,
    /// A partition's PARTUUID.
    pub partuuid: Option<String>,
    /// Why the system needs it though nothing may have it mounted
    /// (`needed`): setup doesn't offer to leave it out.
    pub needed: Option<String>,
    /// Where fstab has the system mount it by itself (no `noauto`).
    pub fstab: Option<String>,
    /// Nothing bko-holt recognises is on it, though something may be
    /// (`unknown`): what it is said as in place of a type.
    pub unknown: Option<String>,
    /// Its start is all zeros (`blank.rs`).
    pub blank: bool,
    /// A whole disk, no ZFS volume.
    pub disk: bool,
    /// An LVM physical volume with nothing on it to open (`empty_pvs`).
    pub empty_pv: bool,
    /// The ZFS volume it is, or is a partition of.
    pub volume: Option<String>,
    /// The GUID of that one's pool.
    pub pool: Option<String>,
    /// What it is open on, by kernel name, and is gone without: what it is a
    /// holder of; for a partition of an array or volume (`md0p1`), that one;
    /// for a ZFS volume, its pool's devices. Empty for a disk and its
    /// partitions.
    pub on: Vec<String>,
    /// The other devices of the imported ZFS pool or the open LVM group it
    /// is in.
    pub with: Vec<String>,
    /// An array of firmware RAID (Intel's, DDF), or their container, which
    /// load can't make.
    pub firmware: bool,
    /// It has the labels of a pool a device of which has something else on it
    /// now (`LabelPool::taken`): that pool's name is none for it.
    pub old_pool: bool,
}

impl Dev {
    /// What bko-holt recognises on it, by its type and UUID.
    pub fn holds(&self) -> Option<String> {
        let ty = self.fstype.as_ref()?;
        Some(match &self.uuid {
            Some(u) => format!("{ty} {u}"),
            None => ty.clone(),
        })
    }
}

/// Every device the layout describes: the disks, md arrays and
/// device-mapper devices, their partitions, loop devices, and the rest.
pub fn devices(layout: &Value) -> Vec<Dev> {
    let pools = label_pools(layout);
    let tables = DeviceTables::of(layout, &pools);
    tables
        .all
        .iter()
        .filter_map(|(d, whole)| tables.dev(d, whole))
        .collect()
}

/// Every device the layout describes, each with the one it is a partition
/// of (else itself).
pub(super) fn each(layout: &Value) -> Vec<(&Value, &Value)> {
    // autorewritten
    let list = |k: &str| layout.arr_at(&["storage", k]);
    let mut out = Vec::new();
    for d in ["disks", "md_arrays", "dm_devices"]
        .into_iter()
        .flat_map(list)
    {
        out.push((d, d));
        out.extend(d.arr_at(&["partitions"]).iter().map(|p| (p, d)));
    }
    let unparted = ["loop_devices", "other_devices"].into_iter().flat_map(list);
    out.extend(unparted.map(|d| (d, d)));
    out
}

/// A layout, with what its other parts say of its devices worked out once
/// for all of them. Devices go by kernel name.
struct DeviceTables<'a> {
    layout: &'a Value,
    /// `each` of the layout.
    all: Vec<(&'a Value, &'a Value)>,
    pools: &'a [LabelPool],
    /// The devices of each imported pool, and of each open LVM group.
    units: Vec<Vec<&'a str>>,
    empty_pvs: BTreeSet<&'a str>,
    /// The layers of thin pools: a device on one is a thin pool.
    thin_layers: Vec<&'a str>,
    /// `Dev::needed` of each device that has one.
    needed: BTreeMap<String, String>,
    /// `Dev::blank`.
    blank: BTreeSet<&'a str>,
    /// `Dev::old_pool`.
    old_pool: BTreeSet<String>,
}

impl<'a> DeviceTables<'a> {
    /// LAYOUT, whose vdev labels name POOLS.
    fn of(layout: &'a Value, pools: &'a [LabelPool]) -> Self {
        // autorewritten
        let thin_layer =
            |d: &&Value| matches!(d.str_at(&["dm", "lv_layer"]), Some("tdata" | "tmeta"));
        let dm_devices = layout.arr_at(&["storage", "dm_devices"]).iter();
        DeviceTables {
            layout,
            all: each(layout),
            pools,
            units: units(layout, pools),
            empty_pvs: empty_pvs(layout),
            thin_layers: dm_devices
                .filter(thin_layer)
                .filter_map(|d| d.get_str("name"))
                .collect(),
            needed: needed(layout),
            blank: texts(layout, "blank").collect(),
            old_pool: old_pool_devices(layout, pools),
        }
    }

    /// Device D, a partition of WHOLE or WHOLE itself. None when it has no
    /// name, or WHOLE has none (`open_on`; a ZFS volume goes by its link).
    fn dev(&self, d: &Value, whole: &Value) -> Option<Dev> {
        // autorewritten
        let name = d.get_str("name")?;
        let text = |path: &[&str]| d.str_at(path).map(str::to_string);
        let list = |key: &str| texts(d, key).map(str::to_string).collect::<Vec<_>>();
        let volume = zfs_volume(whole);
        let pool = volume.as_deref().and_then(|v| self.imported(pool_of(v)));
        let on = match volume {
            Some(_) => pool.map(|p| p.on.clone()).unwrap_or_default(),
            None => self.open_on(d, whole)?,
        };
        Some(Dev {
            name: name.to_string(),
            path: text(&["path"]),
            links: list("links"),
            fstype: text(&["content", "type"]),
            usage: text(&["content", "usage"]),
            uuid: text(&["content", "uuid"]),
            label: text(&["content", "label"]),
            mounted: !d.arr_at(&["mounted_at"]).is_empty(),
            mounted_at: list("mounted_at"),
            hidden: self.hidden(name),
            holders: list("holders"),
            member: member(d),
            members: number(d, [&["content", "num_devices"], &["content", "nr_devices"]]),
            seed_of: self.seed_of(name),
            partuuid: text(&["uuid"]),
            needed: self.needed.get(name).cloned(),
            fstab: self.fstab(name),
            unknown: unknown(d, &self.thin_layers),
            blank: self.blank.contains(name),
            disk: d.get_str("kind") == Some("disk") && zfs_volume(d).is_none(),
            empty_pv: self.empty_pvs.contains(name),
            pool: pool.map(|p| p.guid.clone()),
            volume,
            on,
            with: self.with(name),
            firmware: d
                .str_at(&["md", "metadata_version"])
                .is_some_and(|m| m.starts_with("external:")),
            old_pool: self.old_pool.contains(name),
        })
    }

    /// The pool imported as NAME.
    fn imported(&self, name: &str) -> Option<&LabelPool> {
        self.pools
            .iter()
            .find(|p| p.imported.as_deref() == Some(name))
    }

    /// `Dev::on` of D, in WHOLE, which is no ZFS volume. None when WHOLE has
    /// no name.
    fn open_on(&self, d: &Value, whole: &Value) -> Option<Vec<String>> {
        // autorewritten
        let name = whole.get_str("name")?;
        let mut disks = self.layout.arr_at(&["storage", "disks"]).iter();
        // (A disk's partitions are there as long as it is.)
        let of_a_disk = disks.any(|x| std::ptr::eq(x, whole));
        if !std::ptr::eq(d, whole) && !of_a_disk {
            return Some(vec![name.to_string()]);
        }
        let held = |x: &Value| texts(x, "holders").any(|h| h == name);
        let below = self.all.iter().filter(|(x, _)| held(x));
        Some(below.filter_map(|(x, _)| owned(x, "name")).collect())
    }

    /// `Dev::hidden` of device NAME.
    fn hidden(&self, name: &str) -> Vec<String> {
        // autorewritten
        let covered = |m: &Value| {
            m.at(&["covered_by", "target"]).is_some()
                && m.str_at(&["covered_by", "seen"]) != Some("all")
        };
        let mounts = self.layout.arr_at(&["storage", "mounts"]).iter();
        mounts
            .filter(|m| m.get_str("device") == Some(name) && covered(m))
            .filter_map(|m| owned(m, "target"))
            .collect()
    }

    /// `Dev::seed_of` of device NAME.
    fn seed_of(&self, name: &str) -> Vec<String> {
        let is_seed = |s: &Value| s.get_str("device") == Some(name);
        let btrfs = self.layout.arr_at(&["storage", "btrfs"]).iter();
        btrfs
            .filter(|f| f.arr_at(&["seeds"]).iter().any(is_seed))
            .filter_map(|f| owned(f, "uuid"))
            .collect()
    }

    /// `Dev::fstab` of device NAME.
    fn fstab(&self, name: &str) -> Option<String> {
        // autorewritten
        let noauto = |line: &Value| {
            let options = line.get_str("options");
            options.is_some_and(|o| o.split(',').any(|o| o == "noauto"))
        };
        let lines = self.layout.arr_at(&["storage", "fstab"]).iter();
        lines
            .filter(|l| l.get_str("resolves_to") == Some(name) && !noauto(l))
            .filter_map(|l| owned(l, "file"))
            .find(|file| file.starts_with('/'))
    }

    /// `Dev::with` of device NAME.
    fn with(&self, name: &str) -> Vec<String> {
        let its_units = self.units.iter().filter(|u| u.contains(&name));
        let others = its_units.flatten().filter(|o| **o != name);
        others.map(|o| (*o).to_string()).collect()
    }
}

/// The strings of V's list KEY.
fn texts<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a str> + use<'a> {
    v.arr_at(&[key]).iter().filter_map(Value::as_str)
}

/// V's string KEY.
fn owned(v: &Value, key: &str) -> Option<String> {
    v.get_str(key).map(str::to_string)
}

/// The number at the first of PATHS that D has anything at.
fn number(d: &Value, paths: [&[&str]; 2]) -> Option<u64> {
    paths.into_iter().find_map(|p| d.at(p))?.as_u64()
}

/// `Dev::member` of D.
fn member(d: &Value) -> Option<String> {
    let uuid = d.str_at(&["content", "device", "uuid"]);
    uuid.map(str::to_string).or_else(|| {
        let id = number(
            d,
            [&["content", "device", "devid"], &["content", "dev_idx"]],
        );
        id.map(|n| n.to_string())
    })
}

/// The ZFS volume D is, by its link (`/dev/zvol/POOL/...`, a `+` for a
/// space).
fn zfs_volume(d: &Value) -> Option<String> {
    texts(d, "links")
        .find_map(|l| l.strip_prefix("/dev/zvol/"))
        .map(|v| v.replace('+', " "))
}

/// The devices of `Dev::old_pool`, of POOLS and of a spare's or cache
/// device's labels. (An imported pool's other devices are its own all the
/// same.)
fn old_pool_devices(layout: &Value, pools: &[LabelPool]) -> BTreeSet<String> {
    let old = |p: &&LabelPool| p.taken.is_some() && p.imported.is_none();
    let of_old = pools.iter().filter(old).flat_map(|p| p.on.iter().cloned());
    let taken = labels_taken(layout).into_iter().flatten().map(|t| t.dev);
    of_old.chain(taken).collect()
}

/// The devices of each of POOLS that is imported, and of each open LVM group.
fn units<'a>(layout: &'a Value, pools: &'a [LabelPool]) -> Vec<Vec<&'a str>> {
    let imported = pools.iter().filter(|p| p.imported.is_some());
    let of_pools = imported.map(|p| p.on.iter().map(String::as_str).collect());
    let of_groups = open_groups(layout).map(|vg| {
        let pvs = vg.arr_at(&["physical_volumes"]).iter();
        pvs.filter_map(|pv| pv.get_str("device")).collect()
    });
    of_pools.chain(of_groups).collect()
}

/// The LVM volume groups with an active LV.
fn open_groups(layout: &Value) -> impl Iterator<Item = &Value> {
    let active = |lv: &Value| lv.get_str("active_device").is_some();
    let groups = layout.arr_at(&["storage", "lvm", "volume_groups"]).iter();
    groups.filter(move |vg| vg.arr_at(&["logical_volumes"]).iter().any(active))
}

/// The physical volumes, by kernel name, of the open LVM groups that nothing
/// is in (`vgextend` just added it), so that there is nothing to open. The
/// group's metadata tells: a PV of an LV that isn't active has no holder
/// either.
fn empty_pvs(layout: &Value) -> BTreeSet<&str> {
    let mut out = BTreeSet::new();
    for vg in open_groups(layout) {
        let used = used_pvs(vg);
        let empty = |pv: &&Value| pv.get_str("name").is_some_and(|n| !used.contains(n));
        let pvs = vg.arr_at(&["physical_volumes"]).iter();
        out.extend(pvs.filter(empty).filter_map(|pv| pv.get_str("device")));
    }
    out
}

/// The physical volumes, by LVM's name, that an LV of group VG has a segment
/// on. A thin pool's spare doesn't count: LVM never activates it.
fn used_pvs(vg: &Value) -> BTreeSet<&str> {
    // autorewritten
    let spare = |lv: &Value| lv.get_str("name").is_some_and(|n| n.ends_with("_pmspare"));
    let lvs = vg.arr_at(&["logical_volumes"]).iter();
    let segments = lvs
        .filter(|lv| !spare(lv))
        .flat_map(|lv| lv.arr_at(&["segments"]));
    // A segment names the PVs it is on in a list (`stripes`; a pvmove's in
    // `mirrors`).
    segments
        .filter_map(Value::as_object)
        .flatten()
        .filter_map(|(_, field)| field.as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// What D, on which the dump recognised nothing (its `content` is null), is
/// said as: a partition's type, and its size. None when that is as it should
/// be (`nothing_expected`), and for a device of another kind: a loop or
/// network one, one in memory, an optical or floppy drive.
fn unknown(d: &Value, pool_parts: &[&str]) -> Option<String> {
    // autorewritten
    let nothing = d.get("content").is_some_and(Value::is_null);
    let judged = matches!(d.get_str("kind"), None | Some("disk" | "md" | "dm"));
    if !nothing || !judged || nothing_expected(d, pool_parts) {
        return None;
    }
    let size = human(d.get_u64("size_bytes").unwrap_or(0));
    Some(match (d.get_str("type_name"), d.get_str("type")) {
        (Some(name), _) => format!("{name}, {size}"),
        (None, Some(ty)) => format!("type {ty}, {size}"),
        (None, None) => size,
    })
}

/// Whether D is of a kind that nothing is recognised on: a device of
/// partitions, one of LVM's own layers, a thin pool (over one of
/// `pool_parts`), one the backup has byte for byte, or a partition of a type
/// with nothing to back up.
fn nothing_expected(d: &Value, pool_parts: &[&str]) -> bool {
    let mut slaves = d.arr_at(&["slaves"]).iter().filter_map(Value::as_str);
    parted(d)
        || filled(d, &["dm", "lv_layer"])
        || filled(d, &["raw_partition"])
        || filled(d, &["esp_image"])
        || is_of_type(d, parttable::NOTHING_TO_BACK_UP)
        || slaves.any(|s| pool_parts.contains(&s))
}

/// Whether partition P is of one of TYPES (GUIDs, or an MBR's numbers).
fn is_of_type(p: &Value, types: &[&str]) -> bool {
    p.get_str("type")
        .is_some_and(|ty| types.iter().any(|t| t.eq_ignore_ascii_case(ty)))
}

/// Whether D has something at PATH that isn't null.
fn filled(d: &Value, path: &[&str]) -> bool {
    d.at(path).is_some_and(|v| !v.is_null())
}

/// Whether D is a device of partitions, or a disk whose GPT has none yet.
///
/// Not a disk with an MBR and no partition: the sector may be anything's that
/// ends as an MBR does (`BitLocker`'s boot sector), or a damaged one, and
/// load makes none. Nor a volume with a table and no partition: the kernel
/// makes none for what is open in a LUKS container, say, and there may be
/// some.
fn parted(d: &Value) -> bool {
    let disk = d.get_str("kind") == Some("disk") && zfs_volume(d).is_none();
    let empty_gpt = disk && filled(d, &["partition_table"]) && mbr(d).is_none();
    empty_gpt || !d.arr_at(&["partitions"]).is_empty()
}

/// The MBR that D has, by its signature (empty: the dump has none).
pub(super) fn mbr(d: &Value) -> Option<&str> {
    let table = d.get("partition_table")?;
    let is_mbr = matches!(table.get_str("type"), Some("dos" | "mbr"));
    is_mbr.then(|| table.get_str("disk_signature").unwrap_or_default())
}

/// The devices the system needs, by kernel name, each with why, found
/// without its being mounted: fstab or the mount table has it at one of the
/// system's own mount points (a `noauto` /boot; a mount another one hides),
/// or the machine starts by it (`boot_partitions`).
fn needed(layout: &Value) -> BTreeMap<String, String> {
    // autorewritten
    let mut out = BTreeMap::new();
    // The first reason found stands.
    let mut need = |dev: &str, why: String| {
        out.entry(dev.to_string()).or_insert(why);
    };
    for (list, dev, path) in [
        ("fstab", "resolves_to", "file"),
        ("mounts", "device", "target"),
    ] {
        for e in layout.arr_at(&["storage", list]) {
            if let (Some(dev), Some(path)) = (e.get_str(dev), e.get_str(path))
                && system_mount(path)
            {
                need(dev, format!("the system has it at {path}"));
            }
        }
    }
    for (dev, why) in boot_partitions(layout) {
        need(dev, why.to_string());
    }
    out
}

/// The disks' partitions that aren't in the tree and that the machine starts
/// by, by kernel name, each with why: it started from it this time, or the
/// backup has no other EFI system partition, or it has no /boot and this is
/// the extended boot partition that systemd-boot reads (one beside a GRUB is
/// another system's).
fn boot_partitions(layout: &Value) -> Vec<(&str, &'static str)> {
    // autorewritten
    let sources = layout.arr_at(&["storage", "backup_sources"]);
    let source_devices: BTreeSet<&str> =
        sources.iter().filter_map(|s| s.get_str("device")).collect();
    let disks = layout.arr_at(&["storage", "disks"]).iter();
    let (in_tree, others): (Vec<_>, Vec<_>) = disks
        .flat_map(|d| d.arr_at(&["partitions"]))
        .filter_map(|p| Some((p.get_str("name")?, p)))
        .partition(|(name, _)| source_devices.contains(name));

    let is_esp = |p: &Value| is_of_type(p, &[parttable::ESP, "0xef"]);
    let is_system_vfat = |s: &Value| {
        s.get_str("fstype") == Some("vfat") && s.get_str("path").is_some_and(system_mount)
    };
    let needs_esp = layout.str_at(&["firmware", "mode"]) != Some("bios")
        && !in_tree.iter().any(|(_, p)| is_esp(p))
        && !sources.iter().any(is_system_vfat);

    let loader = layout.str_at(&["boot", "efi", "loader_interface", "loader_info"]);
    let needs_xbootldr = loader.is_some_and(|l| l.starts_with("systemd-boot"))
        && !sources.iter().any(|s| s.get_str("path") == Some("/boot"));

    let why = |p: &Value| {
        if p.get_str("uuid").is_some_and(|u| started_from(layout, u)) {
            Some("the machine started from it")
        } else if needs_esp && is_esp(p) {
            Some("the backup has no other EFI system partition")
        } else if needs_xbootldr && is_of_type(p, &[parttable::XBOOTLDR]) {
            Some("the backup has no /boot")
        } else {
            None
        }
    };
    others
        .into_iter()
        .filter_map(|(name, p)| Some((name, why(p)?)))
        .collect()
}

/// Whether the machine started from the partition with this PARTUUID: its
/// boot loader says so (`LoaderDevicePartUUID`), or the firmware's boot entry
/// it started by names it.
fn started_from(layout: &Value, partuuid: &str) -> bool {
    // autorewritten
    let loader = ["boot", "efi", "loader_interface", "loader_device_partuuid"];
    let loaded_from = layout.str_at(&loader);
    if loaded_from.is_some_and(|u| same_uuid(u, partuuid)) {
        return true;
    }
    let Some(current) = layout.str_at(&["boot", "efi", "boot_current"]) else {
        return false;
    };
    let named = format!(",{},", partuuid.to_ascii_lowercase());
    layout
        .arr_at(&["boot", "efi", "entries"])
        .iter()
        .filter(|e| e.get_str("number") == Some(current))
        .flat_map(|e| e.arr_at(&["device_path"]))
        .filter_map(Value::as_str)
        .any(|node| node.to_ascii_lowercase().contains(&named))
}

/// Why entry L, which names device D, doesn't cover it: its partition holds
/// something else than setup saw (one that held nothing was formatted; an
/// MBR's PARTUUIDs are numbers, which move when a partition is deleted), or
/// the system has come to use it. None: it is what setup left out.
pub fn unlike(l: &LeftOut, d: &Dev) -> Option<String> {
    // autorewritten
    let partition = match &l.id {
        LeftOutId::Partuuid(p) => Some((p, None)),
        LeftOutId::Held { partuuid, holds } => Some((partuuid, Some(holds))),
        LeftOutId::Uuid(_) | LeftOutId::Dataset(_) | LeftOutId::Pool { .. } => None,
    };
    if let Some((p, held)) = partition
        && held != d.holds().as_ref()
    {
        let held = held.map_or("nothing bko-holt recognises", String::as_str);
        return Some(format!(
            "isn't what setup left out as PARTUUID {p}, which held {held}"
        ));
    }
    let seen_at = l.path.as_deref();
    let why = match (&d.needed, &d.fstab) {
        (Some(why), _) if !seen_at.is_some_and(system_mount) => why.clone(),
        (None, Some(at)) if partition.is_some() && seen_at != Some(at) => {
            format!("fstab has it at {at}")
        }
        _ => return None,
    };
    Some(format!("was left out by setup, but {why} now"))
}

/// Refuses, in R, each of DEVS that an entry of SETUP names but that isn't
/// what setup left out (`unlike`): it would be in no backup, with a line at
/// most to say so. Not a device that has a refusal already, which says what
/// to do.
pub fn changed(devs: &[Dev], setup: &Setup<'_>, r: &mut Refusals) {
    // autorewritten
    for d in devs.iter().filter(|d| !setup.left_out_device(d)) {
        let Some(why) = setup.naming(d).find_map(|l| unlike(l, d)) else {
            continue;
        };
        let what = shown(d);
        if !r.list.iter().any(|(_, text)| text.contains(&what)) {
            r.add(
                "uncovered",
                format!("{what} {why}: run setup again, to back it up or to leave it out"),
            );
        }
    }
}

/// What setup left out of DEVS, by kernel name: the devices it named, what
/// is open on them (a LUKS container left out closed, opened since), and the
/// firmware RAID they are in (`with_raid`). Not one that something else needs
/// (a container the system's own LVM group has since been given): no restore
/// could do without it.
pub fn left_out(devs: &[Dev], setup: &Setup<'_>) -> BTreeSet<String> {
    // autorewritten
    let named = devs.iter().filter(|d| setup.left_out_device(d));
    let mut out = with_open(devs, kernel_names(named));
    for raid in devs.iter().filter(|d| d.firmware) {
        out = with_raid(raid, devs, out);
    }
    // What one device stays for may need another in turn.
    loop {
        let staying: Vec<&Dev> = devs.iter().filter(|d| !out.contains(&d.name)).collect();
        let is_needed = |d: &&Dev| out.contains(&d.name) && staying.iter().any(|o| needs(o, d));
        let needed = kernel_names(devs.iter().filter(is_needed));
        if needed.is_empty() {
            return out;
        }
        out.retain(|name| !needed.contains(name));
    }
}

/// OUT, what is left out of DEVS, with all of the firmware RAID array RAID,
/// which load can't make: once something of it is left out, and nothing that
/// would go with the rest has to stay.
fn with_raid(raid: &Dev, devs: &[Dev], out: BTreeSet<String>) -> BTreeSet<String> {
    // autorewritten
    let of_raid = with_open(devs, raid.on.iter().cloned().collect());
    if out.is_disjoint(&of_raid) {
        return out;
    }
    let all = with_open(devs, &out | &of_raid);
    let goes_too =
        |d: &Dev| all.contains(&d.name) && !out.contains(&d.name) && !raid.on.contains(&d.name);
    let has_to_stay = |d: &Dev| {
        d.mounted
            || d.needed.is_some()
            // (What is open on it is judged by itself.)
            || d.fstype.is_some() && d.holders.is_empty()
            || d.unknown.is_some() && !d.blank && way_out(d, devs).is_ok()
    };
    if devs.iter().any(|d| goes_too(d) && has_to_stay(d)) {
        out
    } else {
        all
    }
}

/// Whether O can't do without D: it is open on it, in one pool or LVM group
/// with it, or has a file system that D is a device of.
fn needs(o: &Dev, d: &Dev) -> bool {
    o.on.contains(&d.name) || o.with.contains(&d.name) || device_of(d, o)
}

fn kernel_names<'a>(devs: impl Iterator<Item = &'a Dev>) -> BTreeSet<String> {
    devs.map(|d| d.name.clone()).collect()
}

/// OUT, and of DEVS what is only there while something of it is open.
pub(super) fn with_open(devs: &[Dev], mut out: BTreeSet<String>) -> BTreeSet<String> {
    loop {
        let gone = |d: &&Dev| !out.contains(&d.name) && gone_without(d, &out);
        let more = kernel_names(devs.iter().filter(gone));
        if more.is_empty() {
            return out;
        }
        out.extend(more);
    }
}

/// Whether D is only there while something of `LEFT_OUT` is open: all it is
/// on is of that.
fn gone_without(d: &Dev, left_out: &BTreeSet<String>) -> bool {
    !d.on.is_empty() && d.on.iter().all(|o| left_out.contains(o))
}

/// What setup left out of a layout.
pub struct Out<'a> {
    devs: &'a [Dev],
    setup: &'a Setup<'a>,
    /// Its devices, by kernel name (`left_out`), its ZFS pools' too.
    pub devices: BTreeSet<String>,
    /// The ZFS pools of it: those setup named, and those on nothing but its
    /// devices (in a LUKS container opened since).
    pub labels: Vec<LabelPool>,
    /// Those of them that are imported, by name.
    pub pools: BTreeSet<String>,
}

impl<'a> Out<'a> {
    /// What SETUP left out of LAYOUT, whose devices are DEVS.
    pub fn of(layout: &Value, devs: &'a [Dev], setup: &'a Setup<'a>) -> Self {
        // autorewritten
        let mut devices = left_out(devs, setup);
        let mut labels = label_pools(layout);
        labels.retain(|p| pool_left_out(p, &devices, setup));
        let vdevs = devs.iter().filter(|d| {
            d.fstype.as_deref() == Some("zfs_member")
                && labels.iter().any(|p| p.on.contains(&d.name))
        });
        devices.extend(kernel_names(vdevs));
        Out {
            devs,
            setup,
            devices,
            pools: labels.iter().filter_map(|p| p.imported.clone()).collect(),
            labels,
        }
    }

    /// Whether dataset DS is of it.
    pub fn dataset(&self, ds: &str) -> bool {
        self.setup.left_out_dataset(ds) || self.pools.contains(pool_of(ds))
    }

    /// Whether what is mounted from SOURCE is of it: a dataset where FSTYPE
    /// is zfs, else what DEVICE holds (a kernel name, or a hint's path).
    pub fn mount(&self, fstype: Option<&str>, source: Option<&str>, device: Option<&str>) -> bool {
        if fstype == Some("zfs") {
            return source.is_some_and(|s| self.dataset(s));
        }
        let dev = device.and_then(|h| self.devs.iter().find(|d| names(d, h)));
        dev.is_some_and(|d| self.devices.contains(&d.name))
    }

    /// Whether the system has come to use what is mounted at PATH, of it: at
    /// one of its own mount points, where setup saw nothing it left out.
    pub fn in_use(&self, path: &str) -> bool {
        let mut seen_at = self.setup.left_out.iter().map(|l| l.path.as_deref());
        system_mount(path) && !seen_at.any(|p| p == Some(path))
    }

    /// Whether D, of it, is only there while something else of it is open or
    /// imported.
    pub fn gone(&self, d: &Dev) -> bool {
        let pool = d.volume.as_deref().map(pool_of);
        self.devices.contains(&d.name)
            && (gone_without(d, &self.devices) || pool.is_some_and(|p| self.pools.contains(p)))
    }
}

/// Whether pool P is left out with DEVICES, being on nothing else, or by
/// SETUP, by its GUID or its name.
fn pool_left_out(p: &LabelPool, devices: &BTreeSet<String>, setup: &Setup<'_>) -> bool {
    // autorewritten
    if !p.on.is_empty() && p.on.iter().all(|d| devices.contains(d)) {
        return true;
    }
    if p.taken.is_some() && p.imported.is_none() {
        // What its device holds now would go with it: `pools` refuses that.
        return false;
    }
    // (The name of a `namesake` is another pool's now.)
    let name = match &p.imported {
        Some(now) => Some(now),
        None => (!p.namesake).then_some(&p.name),
    };
    setup.left_out_pool(&p.guid) || name.is_some_and(|n| setup.left_out_dataset(n))
}

/// The recorded disks the dump describes, by kernel name.
pub fn recorded_disks(layout: &Value) -> BTreeSet<String> {
    let disks = layout.arr_at(&["storage", "disks"]).iter();
    let named = disks.filter_map(|d| d.get_str("name"));
    named.map(str::to_string).collect()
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

/// How a device is said: `vdb1 (ext4, UUID ..., label "data")`, or one that
/// holds nothing recognised: `vda3 (Microsoft basic data, 300 GiB)`.
///
/// A device-mapper device or ZFS volume has its link too (`dm-2
/// (/dev/mapper/vg-data, ext4, ...)`), since its kernel name says nothing of
/// what it is and changes from boot to boot.
pub fn shown(d: &Dev) -> String {
    let telling = |l: &&String| l.starts_with("/dev/mapper/") || l.starts_with("/dev/zvol/");
    let what = d.fstype.as_deref().or(d.unknown.as_deref());
    let mut parts = Vec::new();
    parts.extend(d.links.iter().find(telling).cloned());
    parts.push(what.unwrap_or("?").to_string());
    parts.extend(d.uuid.as_ref().map(|u| format!("UUID {u}")));
    parts.extend(d.label.as_ref().map(|l| format!("label {l:?}")));
    format!("{} ({})", d.name, parts.join(", "))
}

/// Whether A and B are two devices of one btrfs or bcachefs: the same type
/// and file system UUID, more than one device in it, and each its own
/// device in it. A copy of a device (dd, an LVM snapshot, a mirrored ESP)
/// has the UUID and isn't another device of the file system.
fn same_fs_other_device(a: &Dev, b: &Dev) -> bool {
    let uuids = a.uuid.as_ref().zip(b.uuid.as_ref());
    let members = a.member.as_ref().zip(b.member.as_ref());
    a.name != b.name
        && matches!(a.fstype.as_deref(), Some("btrfs" | "bcachefs"))
        && a.fstype == b.fstype
        && uuids.is_some_and(|(a, b)| same_uuid(a, b))
        && a.members.is_some_and(|n| n > 1)
        && members.is_some_and(|(a, b)| a != b)
}

/// Whether D is another device of the file system on O: `same_fs_other_device`,
/// or a seed device that O's btrfs is built on. That one hasn't all its files
/// without D; D's own, from before, is there without O.
fn device_of(d: &Dev, o: &Dev) -> bool {
    let built_on_d = |u: &String| d.seed_of.iter().any(|s| same_uuid(s, u));
    same_fs_other_device(d, o)
        || o.fstype.as_deref() == Some("btrfs") && o.uuid.as_ref().is_some_and(built_on_d)
}

/// Whether D is a disk of firmware RAID.
pub(super) fn raid_member(d: &str, devs: &[Dev]) -> bool {
    let mut raids = devs.iter().filter(|r| r.firmware);
    raids.any(|r| r.on.iter().any(|o| o == d))
}

/// Why setup can't leave out what has no name (`way_out`).
const NO_NAME: &str = "it has no UUID or PARTUUID of its own";

/// The entry setup leaves out what D holds by: its UUID (`own_uuid`), else
/// its partition's PARTUUID (`own_partition`).
///
/// # Errors
///
/// Why setup can't leave it out: the system needs it, or it has no name of
/// its own that lasts.
pub(super) fn way_out(d: &Dev, devs: &[Dev]) -> Result<LeftOut, String> {
    // autorewritten
    let mut of_its_fs = devs.iter().filter(|o| is_or_shares_fs(d, o));
    if let Some(why) = of_its_fs.find_map(|o| o.needed.clone()) {
        return Err(why);
    }
    let id = own_uuid(d, devs)
        .map(LeftOutId::Uuid)
        .or_else(|| own_partition(d, devs))
        .ok_or(NO_NAME)?;
    let path = d.fstab.as_ref().or(d.mounted_at.first()).cloned();
    Ok(LeftOut { id, path })
}

/// D's UUID, unless a device that wouldn't be left out with it has the same
/// one (a copy).
fn own_uuid(d: &Dev, devs: &[Dev]) -> Option<String> {
    let uuid = d.uuid.as_ref()?;
    let has_it = |o: &Dev| o.uuid.as_ref().is_some_and(|u| same_uuid(u, uuid));
    let copied = devs.iter().any(|o| has_it(o) && !goes_with(d, o, devs));
    (!copied).then(|| uuid.clone())
}

/// D's partition with what it holds, by its PARTUUID, unless another device
/// has the same one.
fn own_partition(d: &Dev, devs: &[Dev]) -> Option<LeftOutId> {
    // autorewritten
    let partuuid = d.partuuid.clone()?;
    let has_it = |o: &Dev| o.partuuid.as_ref().is_some_and(|p| same_uuid(p, &partuuid));
    if devs.iter().any(|o| o.name != d.name && has_it(o)) {
        return None;
    }
    Some(match d.holds() {
        Some(holds) => LeftOutId::Held { partuuid, holds },
        None => LeftOutId::Partuuid(partuuid),
    })
}

/// Whether O goes with D when setup leaves out the UUID both have: it is of
/// the same file system; or both are md members, and O's array doesn't run
/// (a running mirror's hold what is on it); or both are of one firmware RAID,
/// whose mirrored disks have what is on it too.
fn goes_with(d: &Dev, o: &Dev, devs: &[Dev]) -> bool {
    let idle_md = d.fstype.as_deref() == Some("linux_raid_member")
        && o.fstype == d.fstype
        && o.holders.is_empty();
    let one_raid = |r: &Dev| {
        let of_it = |x: &Dev| x.name == r.name || r.on.contains(&x.name);
        r.firmware && of_it(o) && of_it(d)
    };
    is_or_shares_fs(d, o) || idle_md || devs.iter().any(one_raid)
}

/// Whether O is D, or D is another device of the file system on it.
fn is_or_shares_fs(d: &Dev, o: &Dev) -> bool {
    o.name == d.name || device_of(d, o)
}

/// The containers coverage judges when nothing is open on them, by type, and
/// what each is called: what is in one is in no backup unless it is opened,
/// and a restore makes it empty.
const CONTAINERS: &[(&str, &str)] = &[
    ("crypto_LUKS", "LUKS container"),
    ("linux_raid_member", "md RAID member"),
    ("LVM2_member", "LVM physical volume"),
    ("geli", "GELI container"),
    ("DM_verity_hash", "dm-verity hash tree"),
    ("bcache", "bcache device"),
];

/// What the devices are judged by, and where the outcome goes: lines to
/// SAID, refusals to R.
struct Judge<'a> {
    devs: &'a [Dev],
    entries: &'a [Entry],
    setup: &'a Setup<'a>,
    /// `left_out` of DEVS.
    left_out: BTreeSet<String>,
    said: &'a mut Vec<String>,
    r: &'a mut Refusals,
}

/// Every file system on the recorded disks is in the tree, and every
/// container (`CONTAINERS`) is open or has nothing on it; or setup left it
/// out, which is said in SAID. Refusals go to R.
pub fn filesystems(
    devs: &[Dev],
    entries: &[Entry],
    setup: &Setup<'_>,
    said: &mut Vec<String>,
    r: &mut Refusals,
) {
    // autorewritten
    let mut judge = Judge::new(devs, entries, setup, said, r);
    let fs: Vec<&Dev> = devs.iter().filter(|d| is_filesystem(d)).collect();
    let covered = fs.iter().filter(|d| d.mounted || judge.hinted(d));
    let covered: Vec<&Dev> = covered.copied().collect();
    // Each device is judged once: as a file system, else as a disk of
    // firmware RAID, else as a container.
    let mut judged = BTreeSet::new();
    for d in fs {
        if !judged.insert(&d.name) || judge.hinted(d) {
            continue;
        }
        if d.mounted {
            judge.mounted(d);
        } else if !covered.iter().any(|c| device_of(d, c)) {
            judge.unmounted(d);
        }
    }
    for d in devs {
        if judge.is_left_out(d) && raid_member(&d.name, devs) && judged.insert(&d.name) {
            judge.said.push(format!(
                "{}: left out by setup with the firmware RAID it is in, which bko-holt load can't make: a restore brings it back empty",
                d.name
            ));
        }
    }
    for d in devs {
        if let Some(what) = container(d)
            && d.holders.is_empty()
            && !judge.hinted(d)
            && judged.insert(&d.name)
        {
            judge.closed(d, what);
        }
    }
}

/// Every partition on the recorded disks with nothing bko-holt recognises
/// on it (Windows under `BitLocker`) is left out by setup. That is said in
/// SAID, and so is one that holds nothing, or that has no name to be left
/// out by; refusals go to R.
pub fn unrecognised(
    devs: &[Dev],
    entries: &[Entry],
    setup: &Setup<'_>,
    said: &mut Vec<String>,
    r: &mut Refusals,
) {
    // autorewritten
    let mut judge = Judge::new(devs, entries, setup, said, r);
    for d in devs {
        if d.unknown.is_some() && !d.mounted && d.holders.is_empty() && !judge.hinted(d) {
            judge.unrecognised(d);
        }
    }
}

impl<'a> Judge<'a> {
    fn new(
        devs: &'a [Dev],
        entries: &'a [Entry],
        setup: &'a Setup<'a>,
        said: &'a mut Vec<String>,
        r: &'a mut Refusals,
    ) -> Self {
        // autorewritten
        let left_out = left_out(devs, setup);
        Judge {
            devs,
            entries,
            setup,
            left_out,
            said,
            r,
        }
    }

    fn is_left_out(&self, d: &Dev) -> bool {
        self.left_out.contains(&d.name)
    }

    /// Whether an entry reads D through the dump's hint.
    fn hinted(&self, d: &Dev) -> bool {
        self.entries.iter().any(|e| match &e.origin {
            Origin::Hint(h) => names(d, &h.device) || e.device.as_ref() == Some(&d.name),
            _ => false,
        })
    }

    /// File system D is mounted: in the tree, unless every mount of it is
    /// hidden (`hidden_at`).
    fn mounted(&mut self, d: &Dev) {
        // autorewritten
        if !self.is_left_out(d)
            && let Some(p) = hidden_at(d, self.devs, self.entries)
        {
            let why = format!(
                "{} is mounted at {p}, under another file system mounted there, so its files aren't in the backup and a restore would make it empty",
                shown(d)
            );
            self.refuse(d, why, "unmount the one on top or mount it elsewhere");
        }
    }

    /// File system D is in no backup: nothing mounts it, or another device
    /// of it.
    fn unmounted(&mut self, d: &Dev) {
        // autorewritten
        if self.is_left_out(d) {
            self.say_left_out(d);
        } else {
            let why = format!(
                "{} is on a recorded disk and nothing mounts it, so it wouldn't be in the backup and a restore would make it empty",
                shown(d)
            );
            let todo = "mount it (in fstab, so the restored system mounts it too)";
            self.refuse(d, why, todo);
        }
    }

    /// Nothing is open on container D, a WHAT.
    fn closed(&mut self, d: &Dev, what: &str) {
        // autorewritten
        if self.is_left_out(d) {
            self.say_left_out(d);
        } else if !d.empty_pv {
            let why = format!(
                "{what} {} isn't open, so nothing in it is in the backup and a restore would make it empty",
                shown(d)
            );
            let todo = "open it (and mount what is in it) before the run";
            self.refuse(d, why, todo);
        }
    }

    /// Nothing is recognised on D, and nothing uses it.
    fn unrecognised(&mut self, d: &Dev) {
        // autorewritten
        let what = shown(d);
        if self.is_left_out(d) {
            self.say_left_out(d);
        } else if d.blank {
            self.said.push(format!(
                "{what}: its first {} are all zeros, so it holds nothing: not in the backup",
                human(blank::HEAD)
            ));
        } else if unnamed(d, self.devs) {
            // (load leaves a disk with nothing recognised on it alone.)
            let then = if d.disk {
                ""
            } else {
                ", and a restore makes it empty"
            };
            self.said.push(format!(
                "{what}: nothing bko-holt recognises is on it and nothing mounts it: not in the backup{then}"
            ));
        } else {
            let why = format!(
                "{what} holds nothing bko-holt recognises and nothing mounts it, so what may be on it wouldn't be in the backup and a restore would make it empty"
            );
            self.refuse(d, why, "");
        }
    }

    fn say_left_out(&mut self, d: &Dev) {
        // autorewritten
        let by = match (&d.uuid, &d.partuuid) {
            (Some(u), _) if self.setup.left_out_uuid(u) => format!("UUID {u}"),
            (_, Some(p)) if self.setup.left_out_device(d) => format!("PARTUUID {p}"),
            _ => "with what it is in".to_string(),
        };
        self.said.push(format!(
            "{}: left out by setup ({by}): a restore brings it back empty",
            shown(d)
        ));
    }

    /// Refuses D, which no backup would have: WHY, and what puts it in one
    /// (TODO).
    fn refuse(&mut self, d: &Dev, why: String, todo: &str) {
        self.r
            .uncovered("uncovered", why, todo, way_out(d, self.devs));
    }
}

/// Whether D has a file system, by the dump's probe (a ZFS vdev, which the
/// probe calls one too, is its pool's to judge).
fn is_filesystem(d: &Dev) -> bool {
    d.usage.as_deref() == Some("filesystem") && d.fstype.as_deref() != Some("zfs_member")
}

/// What D is called, if it is one of `CONTAINERS`.
fn container(d: &Dev) -> Option<&'static str> {
    let ty = d.fstype.as_deref()?;
    let (_, what) = CONTAINERS.iter().find(|(t, _)| *t == ty)?;
    Some(what)
}

/// The first path D is mounted at, if all its mounts are hidden: each is
/// under another file system's, and no tree entry is of D.
///
/// The tree, as the running system, shows only the top mount at a path.
fn hidden_at(d: &Dev, devs: &[Dev], entries: &[Entry]) -> Option<String> {
    // autorewritten
    let entry_dev = |e: &Entry| devs.iter().find(|x| e.device.as_ref() == Some(&x.name));
    let entry_at = |path: &String| {
        entries.iter().find(|e| match &e.origin {
            Origin::Live { from } => from == path,
            _ => e.path == *path,
        })
    };
    let hidden = |path: &String| match entry_at(path) {
        Some(e) => !entry_dev(e).is_some_and(|x| same_fs_other_device(d, x)),
        // The dump's sources lack a mount that one above its place hides, and
        // have one of two whose paths differ only in bytes that aren't UTF-8.
        // Any other that the tree has no entry at isn't hidden (an alias in
        // another mount, the keystore the dump leaves out).
        None => d.hidden.contains(path) || !exact(path),
    };
    let in_tree = entries.iter().any(|e| e.device.as_ref() == Some(&d.name));
    if in_tree || !d.mounted_at.iter().all(hidden) {
        return None;
    }
    d.mounted_at.first().cloned()
}

/// Whether D holds something, which bko-holt doesn't recognise and nothing
/// uses, and has no name to be left out by: a volume, or a copy. There is no
/// other way on for the user, so it is only said, and the kept layout marks
/// it as it does what setup left out (`stored`).
pub(super) fn unnamed(d: &Dev, devs: &[Dev]) -> bool {
    let unused = !d.mounted && d.holders.is_empty();
    d.unknown.is_some() && unused && !d.blank && d.needed.is_none() && way_out(d, devs).is_err()
}

/// Every ZFS pool on the recorded disks is imported, or left out by setup
/// (said in SAID); a destroyed one too, as load asks about it. Refusals go
/// to R.
///
/// One with something else on a device of it now can't be left out: that
/// would go with it. Nor can that device where the labels are a spare's or an
/// imported pool's. Not refused otherwise: one that isn't the imported pool
/// of its name (the dump warns of it).
pub fn pools(
    layout: &Value,
    devs: &[Dev],
    setup: &Setup<'_>,
    said: &mut Vec<String>,
    r: &mut Refusals,
) {
    // autorewritten
    let left_out = left_out(devs, setup);
    // (`filesystems` refuses an array that doesn't run, with its way out.)
    let stopped =
        |d: &Dev| d.fstype.as_deref() == Some("linux_raid_member") && d.holders.is_empty();
    let is_refused = |t: &Taken| {
        !left_out.contains(&t.dev) && !devs.iter().any(|d| d.name == t.dev && stopped(d))
    };
    let taken = labels_taken(layout).into_iter().flatten();
    for t in taken.filter(is_refused) {
        r.uncovered(
            "uncovered",
            format!("{}, so a restore would be refused", t.why),
            &t.todo,
            Err(format!("what {} holds now would go with it", t.dev)),
        );
    }
    for p in label_pools(layout) {
        let named = setup.left_out_pool(&p.guid);
        // (A namesake isn't imported, but another pool of its name is.)
        let pool_or_name_imported = p.imported.is_some() || p.namesake;
        if p.taken.as_ref().is_some_and(is_refused) || pool_or_name_imported && !named {
            continue;
        }
        let what = format!("ZFS pool {} (on {})", p.name, p.on.join(", "));
        let on_left_out = !p.on.is_empty() && p.on.iter().all(|d| left_out.contains(d));
        if on_left_out || named || setup.left_out_dataset(&p.name) {
            said.push(format!(
                "{what}: left out by setup: a restore doesn't bring it back"
            ));
            continue;
        }
        r.uncovered(
            "uncovered",
            format!(
                "{what} isn't imported, so nothing in it is in the backup and a restore wouldn't bring it back"
            ),
            "import it (and mount what is in it) before the run",
            pool_way_out(layout, p),
        );
    }
}

/// What setup leaves pool P out by: its GUID, or its name when its labels
/// have none.
///
/// # Errors
///
/// Why setup can't: fstab has a dataset of it at one of the system's own
/// mount points.
fn pool_way_out(layout: &Value, p: LabelPool) -> Result<LeftOut, String> {
    // autorewritten
    let of_pool = |line: &&Value| {
        line.get_str("type") == Some("zfs")
            && line.get_str("spec").map(pool_of) == Some(p.name.as_str())
    };
    let lines = layout.arr_at(&["storage", "fstab"]).iter().filter(of_pool);
    let mut mount_points = lines.filter_map(|line| line.get_str("file"));
    if let Some(at) = mount_points.find(|at| system_mount(at)) {
        return Err(format!("the system has it at {at}"));
    }
    let LabelPool { name, guid, .. } = p;
    let id = if guid.is_empty() {
        LeftOutId::Dataset(name)
    } else {
        LeftOutId::Pool { name, guid }
    };
    Ok(LeftOut { id, path: None })
}

/// Every one of ENTRIES is at a path the layout can name: one that isn't
/// UTF-8 has U+FFFD in the dump (`exact`), another path. Refusals go to R.
pub fn named(entries: &[Entry], devs: &[Dev], r: &mut Refusals) {
    // autorewritten
    let nameable = entries.iter().filter(|e| inexact_path(e).is_none());
    let nameable: Vec<Entry> = nameable.cloned().collect();
    for e in entries {
        let Some(path) = inexact_path(e) else {
            continue;
        };
        let way_out = if e.fstype == "zfs" {
            dataset_way_out(&e.source, &e.path, &nameable)
        } else {
            device_way_out(e, &nameable, devs)
        };
        r.uncovered(
            "uncovered",
            format!(
                "{} ({}): its mount point {path} isn't UTF-8, which the layout can't name, so a restore would put its files elsewhere",
                e.source, e.fstype
            ),
            "mount it at another path",
            way_out,
        );
    }
}

/// The path of E, or the one it is bound from, that isn't the one on disk.
fn inexact_path(e: &Entry) -> Option<&str> {
    let from = match &e.origin {
        Origin::Live { from } => Some(from.as_str()),
        _ => None,
    };
    let mut paths = std::iter::once(e.path.as_str()).chain(from);
    paths.find(|p| !exact(p))
}

/// What setup leaves out the file system of E by.
///
/// # Errors
///
/// Why setup can't: `way_out`'s reasons, or one of the entries REST is of it
/// too, and would go with it.
fn device_way_out(e: &Entry, rest: &[Entry], devs: &[Dev]) -> Result<LeftOut, String> {
    // autorewritten
    let dev_of = |e: &Entry| devs.iter().find(|d| e.device.as_ref() == Some(&d.name));
    let Some(d) = dev_of(e) else {
        return Err(NO_NAME.to_string());
    };
    let same_fs = |x: &Dev| x.name == d.name || same_fs_other_device(x, d);
    match rest.iter().find(|o| dev_of(o).is_some_and(same_fs)) {
        Some(o) => Err(format!("it is in the backup at {} too", o.path)),
        None => way_out(d, devs),
    }
}

/// Every btrfs subvolume on the recorded disks is in the tree: mounted, or
/// under a subvolume that is (`reached`). Refusals go to R. A mounted btrfs
/// whose subvolumes the dump couldn't list is said in SAID.
///
/// Not judged: a btrfs setup left out, and the subvolumes of `not_judged`.
pub fn subvolumes(layout: &Value, setup: &Setup<'_>, said: &mut Vec<String>, r: &mut Refusals) {
    // autorewritten
    let left_out = left_out(&devices(layout), setup);
    for fs in layout.arr_at(&["storage", "btrfs"]) {
        let uuid = fs.get_str("uuid").unwrap_or("?");
        let on = fs.arr_at(&["devices"]);
        let is_out = |d: &Value| d.as_str().is_some_and(|d| left_out.contains(d));
        if setup.left_out_uuid(uuid) || !on.is_empty() && on.iter().all(is_out) {
            continue;
        }
        let Some(subvols) = fs.get_arr("subvolumes") else {
            if fs.get_bool("mounted") == Some(true) {
                said.push(format!(
                    "btrfs {uuid}: its subvolumes couldn't be listed, so one that is mounted nowhere is in no backup and can't be named"
                ));
            }
            continue;
        };
        for v in subvols {
            let path = subvol_path(v);
            if reached(v) || not_judged(path, subvols) {
                continue;
            }
            let id = v
                .get_u64("id")
                .map_or_else(String::new, |n| format!(" (ID {n})"));
            r.add(
                "uncovered_subvol",
                format!(
                    "btrfs {uuid}: subvolume {path}{id} is mounted nowhere and under no subvolume that is, so it wouldn't be in the backup and a restore would make it empty: mount it (in fstab, so the restored system mounts it too), or delete it if it isn't needed"
                ),
            );
        }
    }
}

/// Whether a mount reaches subvolume V: the dump has its `properties`, null
/// for one that none does.
fn reached(v: &Value) -> bool {
    v.get("properties").is_some_and(|p| !p.is_null())
}

/// Subvolume V's path from the top of its file system, "" for the top itself.
fn subvol_path(v: &Value) -> &str {
    let path = v.get_str("path").unwrap_or("");
    let path = path.strip_prefix("<FS_TREE>/").unwrap_or(path);
    path.trim_matches('/')
}

/// Whether the subvolume at PATH, which no mount reaches, is none to refuse:
/// the top level, one that holds others of SUBVOLS that are reached
/// (openSUSE's `@`, its own files only their mount points), Timeshift's
/// snapshots (load doesn't make them), and the tool's own `/.bko-backup-snap`.
fn not_judged(path: &str, subvols: &[Value]) -> bool {
    // autorewritten
    let is_under = |path: &str, dir: &str| {
        let below = path.strip_prefix(dir);
        below.is_some_and(|p| p.starts_with('/'))
    };
    let own = crate::sweep::BTRFS_DIR;
    path.is_empty()
        || path == own
        || is_under(path, own)
        || timeshift_snapshot(path)
        || subvols
            .iter()
            .any(|v| reached(v) && is_under(subvol_path(v), path))
}

/// Load's rule (load/commands.rs `timeshift_snapshot`): a subvolume
/// `timeshift-btrfs/snapshots/NAME/@...` at the top level.
fn timeshift_snapshot(path: &str) -> bool {
    let snapshot = path.strip_prefix("timeshift-btrfs/snapshots/");
    snapshot
        .and_then(|s| s.split_once('/'))
        .is_some_and(|(name, sub)| !name.is_empty() && sub.starts_with('@') && !sub.contains('/'))
}

/// The target's file system isn't on a recorded disk.
pub fn target(devs: &[Dev], setup: &Setup<'_>, r: &mut Refusals) {
    // autorewritten
    let Some(target) = setup.target_uuid else {
        return;
    };
    let is_target = |d: &&Dev| d.uuid.as_ref().is_some_and(|u| same_uuid(u, target));
    if let Some(d) = devs.iter().find(is_target) {
        r.add(
            "target_recorded",
            format!(
                "the backup drive's file system (UUID {target}) is {}, on a recorded disk: it would be in its own backup",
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
    /// It holds more than `SMALL`. One with no files doesn't, nor one with
    /// next to none: load names such a one in a note, and doesn't ask about it.
    pub files: bool,
}

impl Dataset {
    /// Whether it has a mount point of its own, or fstab or a unit gives it
    /// one (`legacy`). With `canmount=off` nothing mounts it, whatever its
    /// `mountpoint`.
    fn placed(&self) -> bool {
        self.canmount != "off" && (self.mountpoint == "legacy" || self.mountpoint.starts_with('/'))
    }

    /// Why no run has it, though none is refused for it: nothing mounts it
    /// and it has no mount point of its own, to read it at or for a restore
    /// to mount it at.
    ///
    /// A `legacy` one is fstab's or a unit's to mount (Docker's zfs driver's
    /// layers, a `noauto` or `nofail` line). Another one with files is a
    /// backup received from elsewhere; without files, it is as a rule the
    /// parent of others, and not worth a line.
    fn unplaced(&self) -> Option<&'static str> {
        // autorewritten
        let legacy = self.placed() && self.mountpoint == "legacy";
        if self.mounted || self.placed() && !legacy {
            None
        } else if legacy {
            (!self.locked).then_some("mountpoint=legacy")
        } else if !self.files {
            None
        } else if self.canmount == "off" {
            Some("canmount=off")
        } else {
            Some("mountpoint=none")
        }
    }
}

/// The filesystem datasets of the recorded disks' pools.
pub fn datasets(layout: &Value) -> Vec<Dataset> {
    // autorewritten
    let pools = layout_pools(layout);
    let sets = layout.arr_at(&["storage", "zfs", "tools", "datasets"]);
    let read = |d: &Value| {
        let name = d.get_str("name")?;
        let ours = d.get_str("type") == Some("filesystem") && pools.contains(pool_of(name));
        ours.then(|| Dataset {
            name: name.to_string(),
            mountpoint: d.get_str("mountpoint").unwrap_or("none").to_string(),
            canmount: d.get_str("canmount").unwrap_or("on").to_string(),
            mounted: d.get_str("mounted") == Some("yes"),
            locked: d.get_str("keystatus") == Some("unavailable"),
            files: d.get_u64("referenced").is_some_and(|n| n > SMALL),
        })
    };
    sets.iter().filter_map(read).collect()
}

/// The volumes of the recorded disks' pools that have no device among DEVS
/// (`volmode=none`, a key not loaded), so that nothing sees what is on them.
/// None is known where udev doesn't say of a device which volume it is.
pub fn shut_volumes(layout: &Value, devs: &[Dev]) -> Vec<String> {
    // autorewritten
    let unknown = |d: &Dev| d.name.starts_with("zd") && d.volume.is_none();
    if devs.iter().any(unknown) {
        return Vec::new();
    }
    let pools = layout_pools(layout);
    let has_device = |v: &str| devs.iter().any(|d| d.volume.as_deref() == Some(v));
    let sets = layout.arr_at(&["storage", "zfs", "tools", "datasets"]);
    sets.iter()
        .filter(|d| d.get_str("type") == Some("volume"))
        .filter_map(|d| d.get_str("name"))
        .filter(|v| pools.contains(pool_of(v)) && !has_device(v))
        .map(str::to_string)
        .collect()
}

/// The datasets of LAYOUT, whose devices are DEVS, that no backup has and
/// setup doesn't ask about, only said by every run (`zfs`).
pub(super) fn only_said(layout: &Value, devs: &[Dev]) -> BTreeSet<String> {
    let sources = layout.arr_at(&["storage", "backup_sources"]);
    let read = |name: &str| sources.iter().any(|s| s.get_str("source") == Some(name));
    let unplaced = datasets(layout)
        .into_iter()
        .filter(|d| d.unplaced().is_some() && !read(&d.name));
    let names = unplaced.map(|d| d.name);
    names.chain(shut_volumes(layout, devs)).collect()
}

/// Every dataset that holds files at a mount point is in the tree: as a
/// source, a hint source, or, where nothing mounts it, read for the run (an
/// entry added to ENTRIES).
///
/// SAID has the last ones, those setup left out (but for DROPPED: mounted
/// ones that `plan` took out of the tree, and said), those that nothing
/// mounts and that have no mount point, and SHUT, the volumes with no
/// device. Refusals go to R.
pub fn zfs(
    sets: &[Dataset],
    shut: &[String],
    entries: &mut Vec<Entry>,
    setup: &Setup<'_>,
    dropped: &BTreeSet<String>,
    said: &mut Vec<String>,
    r: &mut Refusals,
) {
    // autorewritten
    let mut added = Vec::new();
    let mut unplaced: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    // Refused, but only once all the entries are there: what setup can leave
    // out depends on them.
    let mut refused = Vec::new();
    for d in sets {
        let Dataset {
            name, mountpoint, ..
        } = d;
        let why_unplaced = d.unplaced();
        if !d.placed() && why_unplaced.is_none() {
            // As a rule the parent of others, without files of its own.
            continue;
        }
        if d.placed() && mountpoint != "legacy" && !path_ok(mountpoint) {
            r.add(
                "tree",
                format!(
                    "ZFS dataset {name}: mountpoint {mountpoint:?} isn't a plain absolute path"
                ),
            );
            continue;
        }
        if entries.iter().any(|e| reads(e, name)) {
            continue;
        }
        if setup.left_out_dataset(name) {
            if !dropped.contains(name) {
                said.push(format!(
                    "ZFS dataset {name} ({mountpoint}): left out by setup: a restore makes it empty"
                ));
            }
        } else if let Some(why) = why_unplaced {
            unplaced.entry(why).or_default().push(name.clone());
        } else if let Some(refusal) = unreadable(d, entries.iter().chain(&added)) {
            refused.push((d, refusal));
        } else {
            said.push(format!(
                "ZFS dataset {name} isn't mounted (canmount=on): backed up at its mount point {mountpoint}"
            ));
            added.push(read_for_the_run(d));
        }
    }
    for (why, names) in unplaced {
        let isnt = format!("({why}) isn't mounted");
        let arent = format!("({why}) aren't mounted");
        said.push(not_in_backup("dataset", &names, &isnt, &arent));
    }
    if !shut.is_empty() {
        said.push(not_in_backup(
            "volume",
            shut,
            "has no device",
            "have no device",
        ));
    }
    if !added.is_empty() {
        entries.extend(added);
        super::sources::sort_parents_first(entries);
    }
    for (d, Unreadable { code, why, todo }) in refused {
        let way_out = dataset_way_out(&d.name, &d.mountpoint, entries);
        r.uncovered(code, why, todo, way_out);
    }
}

/// Whether entry E reads dataset NAME.
fn reads(e: &Entry, name: &str) -> bool {
    let hinted = matches!(&e.origin, Origin::Hint(h) if h.device == name);
    e.fstype == "zfs" && (e.source == name || hinted)
}

/// Why a dataset can't be read, for a refusal: its code, the reason, and what
/// to do about it.
struct Unreadable {
    code: &'static str,
    why: String,
    todo: &'static str,
}

/// What keeps the run from reading D, which has a mount point and is in none
/// of ENTRIES: its key isn't loaded, it is mounted where the dump didn't see
/// it, a restore wouldn't mount it, or one of ENTRIES is at its mount point.
fn unreadable<'a>(d: &Dataset, mut entries: impl Iterator<Item = &'a Entry>) -> Option<Unreadable> {
    // autorewritten
    let Dataset {
        name,
        mountpoint,
        canmount,
        ..
    } = d;
    if d.locked {
        return Some(Unreadable {
            code: "zfs_key",
            why: format!(
                "ZFS dataset {name} ({mountpoint}) is encrypted and its key isn't loaded, so it can't be read"
            ),
            todo: "load its key (zfs load-key) and mount it before the run",
        });
    }
    if d.mounted {
        return Some(Unreadable {
            code: "zfs_unplaced",
            why: format!(
                "ZFS dataset {name} is mounted, but not where the dump's backup sources have it"
            ),
            todo: "dump again",
        });
    }
    if canmount != "on" {
        return Some(Unreadable {
            code: "zfs_unmounted",
            why: format!(
                "ZFS dataset {name} (canmount={canmount}, mountpoint {mountpoint}) isn't mounted, and a restore wouldn't mount it to put its files back (bko-holt load mounts the noauto datasets the dump saw mounted, only)"
            ),
            todo: "mount it before the run",
        });
    }
    let there = entries.find(|e| e.path == *mountpoint)?;
    Some(Unreadable {
        code: "zfs_unmounted",
        why: format!(
            "ZFS dataset {name} isn't mounted, and its mount point {mountpoint} holds {} ({}) already",
            there.source, there.fstype
        ),
        todo: "set its mountpoint",
    })
}

/// The entry of D, which nothing mounts, read for the run at its mount point:
/// from its snapshot, else a read-only mount.
fn read_for_the_run(d: &Dataset) -> Entry {
    // autorewritten
    Entry {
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
    }
}

/// The line for NAMES, each a WHAT that no backup has: ISNT says why of one,
/// ARENT of more.
fn not_in_backup(what: &str, names: &[String], isnt: &str, arent: &str) -> String {
    let (s, why, them) = match names.len() {
        1 => ("", isnt, "it"),
        _ => ("s", arent, "them"),
    };
    format!(
        "ZFS {what}{s} {} {why}, so not in the backup: a restore makes {them} empty, and asks first if the disk isn't blank",
        some(names)
    )
}

/// How many datasets that are only said are named one by one.
const SAID_NAMED: usize = 5;

/// NAMES, the first of them, for a sentence.
fn some(names: &[String]) -> String {
    let (first, rest) = names.split_at(names.len().min(SAID_NAMED));
    let first = first.join(", ");
    match rest.len() {
        0 => first,
        n => format!("{first} and {n} more"),
    }
}

/// What setup leaves the dataset NAME out by: its name, which takes what is
/// under it too.
///
/// # Errors
///
/// Why setup can't leave it out: it is the system's (AT, its mount point, is
/// one of the system's own, where ENTRIES has nothing else), or one under it
/// is in the tree.
fn dataset_way_out(name: &str, at: &str, entries: &[Entry]) -> Result<LeftOut, String> {
    // autorewritten
    if system_mount(at) && !entries.iter().any(|e| e.path == at) {
        return Err(format!("the system has it at {at}"));
    }
    let is_under = |ds: &str| ds.strip_prefix(name).is_some_and(|x| x.starts_with('/'));
    let mut in_tree = entries.iter().filter(|e| e.fstype == "zfs");
    match in_tree.find(|e| is_under(&e.source)) {
        Some(e) => Err(format!("{}, under it, is in the backup", e.source)),
        None => Ok(LeftOut {
            id: LeftOutId::Dataset(name.to_string()),
            path: None,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            hidden: Vec::new(),
            holders: vec!["dm-9".into()],
            member: Some(format!("m-{name}")),
            members: (ty == "btrfs").then_some(2),
            partuuid: Some(format!("P-{name}")),
            needed: None,
            unknown: None,
            disk: false,
            empty_pv: false,
            ..Dev::default()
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
        luks.holders.clear();
        let mut md = dev("vdb1", "linux_raid_member", "r-1", false);
        md.holders.clear();
        let mut pv = dev("vdb2", "LVM2_member", "p-1", false);
        pv.holders.clear();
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
                {"uuid": "b-3", "mounted": true, "subvolumes": null},
                {"uuid": "b-4", "mounted": false, "subvolumes": null}]}}"#,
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
        let (mut said, mut r) = (Vec::new(), Refusals::default());
        subvolumes(&l, &setup, &mut said, &mut r);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("btrfs b-3: its subvolumes couldn't be listed"));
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
            files: false,
        }
    }

    fn files(d: Dataset) -> Dataset {
        Dataset { files: true, ..d }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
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
            ds("z/legacy-key", "legacy", "on", false, true),
            ds("z/be", "/", "noauto", false, false),
            files(ds("z/received", "none", "on", false, true)),
            files(ds("z/received/a", "/a", "off", false, false)),
            files(ds("z/received/b", "/b", "off", true, false)),
        ];
        let shut = ["z/vm".to_string()];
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
            &shut,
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
                ("zfs_key", "z/legacy-key"),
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
            said.ends_with(&[
                "ZFS dataset z/received/a (canmount=off) isn't mounted, so not in the backup: a restore makes it empty, and asks first if the disk isn't blank".to_string(),
                "ZFS datasets z/legacy, z/legacy2 (mountpoint=legacy) aren't mounted, so not in the backup: a restore makes them empty, and asks first if the disk isn't blank".to_string(),
                "ZFS dataset z/received (mountpoint=none) isn't mounted, so not in the backup: a restore makes it empty, and asks first if the disk isn't blank".to_string(),
                "ZFS volume z/vm has no device, so not in the backup: a restore makes it empty, and asks first if the disk isn't blank".to_string(),
            ]),
            "{said:?}"
        );
        assert_eq!(
            some(&vec!["z/a".to_string(); 7]),
            "z/a, z/a, z/a, z/a, z/a and 2 more"
        );
    }

    /// QA 22: a dataset is left out by its name, unless one under it is in
    /// the tree or it is the system's.
    #[test]
    fn datasets_that_can_be_left_out() {
        let sets = vec![
            ds("z/ROOT/void", "/", "noauto", true, false),
            ds("z/home", "/home", "noauto", false, false),
            ds("z/secret", "/secret", "on", false, true),
            ds("z/top", "/top", "noauto", false, false),
            ds("z/top/in", "/in", "on", false, false),
            ds("z/ROOT/old", "/", "noauto", false, false),
        ];
        let mut entries = vec![Entry {
            fstype: "zfs".into(),
            source: "z/ROOT/void".into(),
            ..entry("/", Origin::Live { from: "/".into() }, None)
        }];
        let setup = Setup {
            left_out: &[],
            target_uuid: None,
        };
        let (mut said, mut r) = (Vec::new(), Refusals::default());
        zfs(
            &sets,
            &[],
            &mut entries,
            &setup,
            &BTreeSet::new(),
            &mut said,
            &mut r,
        );
        let ids: Vec<&LeftOutId> = r.items.iter().map(|i| &i.id).collect();
        assert_eq!(
            ids,
            [
                &LeftOutId::Dataset("z/secret".into()),
                &LeftOutId::Dataset("z/ROOT/old".into())
            ]
        );
        let ends: Vec<&str> = r
            .list
            .iter()
            .map(|(_, t)| t.rsplit_once(": ").unwrap().1)
            .collect();
        assert_eq!(
            ends,
            [
                "the system has it at /home",
                "load its key (zfs load-key) and mount it before the run, or leave it out with setup",
                "z/top/in, under it, is in the backup",
                "mount it before the run, or leave it out with setup",
            ]
        );
    }

    /// A dataset mounted at a path that isn't UTF-8 goes by its name, with
    /// what is under it, unless that is in the backup.
    #[test]
    fn a_dataset_at_a_path_that_cant_be_named() {
        let zfs = |ds: &str, path: &str| Entry {
            fstype: "zfs".into(),
            source: ds.into(),
            ..entry(path, Origin::Live { from: path.into() }, None)
        };
        let ids = |entries: &[Entry]| {
            let mut r = Refusals::default();
            named(entries, &[], &mut r);
            let ids: Vec<LeftOutId> = r.items.into_iter().map(|i| i.id).collect();
            (r.list.len(), ids)
        };
        let all = [
            zfs("my tank/a", "/mnt/caf\u{fffd}"),
            zfs("my tank/a/b", "/mnt/caf\u{fffd}/b"),
        ];
        let of = |d: &str| LeftOutId::Dataset(d.into());
        assert_eq!(ids(&all), (2, vec![of("my tank/a"), of("my tank/a/b")]));
        let [a, _] = all;
        assert_eq!(ids(&[a, zfs("my tank/a/b", "/srv")]), (1, vec![]));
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
