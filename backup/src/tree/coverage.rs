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
//! - One that is mounted has to be a source, too, if it has files or a mount
//!   point of its own. One that another mount hides isn't one.
//! - Every mount point is a path the layout can name: UTF-8 (`named`).
//! - The target is on none of the recorded disks (`target`).
//!
//! What setup left out isn't refused, as long as it is what setup saw
//! (`unlike`). Setup names it by UUID, by its partition's PARTUUID, by a
//! dataset's name (which takes those under it too) or by a pool's GUID. A
//! refusal for something setup can leave out has the name that a left-out
//! entry gives it (`way_out`); what the system needs (`needed`) has none.

use super::sources::{LabelPool, label_pools, labels_taken, layout_pools, pool_of};
use super::{Entry, Hint, Origin, Refusals, Setup, blank, exact, path_ok, printable};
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
                need(dev, format!("the system has it at {}", printable(path)));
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
            format!("fstab has it at {}", printable(at))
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

/// How a device is said, `printable`: `vdb1 (ext4, UUID ..., label "data")`, or one that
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
    printable(&format!("{} ({})", d.name, parts.join(", "))).into_owned()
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
                "{} is mounted at {}, under another file system mounted there, so its files aren't in the backup and a restore would make it empty",
                shown(d),
                printable(&p)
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
        let what = format!("ZFS pool {} (on {})", printable(&p.name), p.on.join(", "));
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
        return Err(format!("the system has it at {}", printable(at)));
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
            dataset_way_out(&e.source, Some(&e.path), &nameable)
        } else {
            device_way_out(e, &nameable, devs)
        };
        r.uncovered(
            "uncovered",
            format!(
                "{} ({}): its mount point {} isn't UTF-8, which the layout can't name, so a restore would put its files elsewhere",
                printable(&e.source),
                e.fstype,
                printable(path)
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
        Some(o) => Err(format!("it is in the backup at {} too", printable(&o.path))),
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
            let path = printable(path);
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
        } else {
            self.files.then(|| self.no_place())
        }
    }

    /// Which of its settings leaves it without a mount point (not `placed`).
    fn no_place(&self) -> &'static str {
        if self.canmount == "off" {
            "canmount=off"
        } else {
            "mountpoint=none"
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

/// Every dataset that holds files at a mount point, its own or one it is
/// mounted at all the same, is in the tree: as a source, a hint source, or,
/// where nothing mounts it, read for the run (an entry added to ENTRIES).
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
        if !d.placed() && !d.files {
            // As a rule the parent of others.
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
        // (ZFS lets no dataset's name have a control character.)
        let place = printable(mountpoint);
        if setup.left_out_dataset(name) {
            if !dropped.contains(name) {
                // (`none` or `legacy` by itself would say nothing.)
                let setting = if mountpoint.starts_with('/') {
                    ""
                } else {
                    "mountpoint="
                };
                said.push(format!(
                    "ZFS dataset {name} ({setting}{place}): left out by setup: a restore makes it empty"
                ));
            }
        } else if let Some(why) = d.unplaced() {
            unplaced.entry(why).or_default().push(name.clone());
        } else if let Some(refusal) = unreadable(d, entries.iter().chain(&added)) {
            refused.push((d, refusal));
        } else {
            said.push(format!(
                "ZFS dataset {name} isn't mounted (canmount=on): backed up at its mount point {place}"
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
        // (The mountpoint of one that isn't `placed` isn't where it is.)
        let at = d.placed().then_some(d.mountpoint.as_str());
        let way_out = dataset_way_out(&d.name, at, entries);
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

/// What keeps the run from reading D, which has a mount point or is mounted
/// without one, and is in none of ENTRIES: its key isn't loaded, it is mounted
/// where the dump didn't see it, a restore wouldn't mount it, or one of ENTRIES
/// is at its mount point.
fn unreadable<'a>(d: &Dataset, mut entries: impl Iterator<Item = &'a Entry>) -> Option<Unreadable> {
    // autorewritten
    let Dataset {
        name,
        mountpoint,
        canmount,
        ..
    } = d;
    let place = printable(mountpoint);
    if !d.placed() {
        // It is mounted: `zfs` only says the others (`unplaced`).
        return Some(Unreadable {
            code: "zfs_unplaced",
            why: format!(
                "ZFS dataset {name} ({}) is mounted, but not where the dump's backup sources have it (another mount may hide it), so it wouldn't be in the backup and a restore would make it empty",
                d.no_place()
            ),
            todo: "unmount what hides it, and the run reads it, or unmount it if it isn't to be in the backup",
        });
    }
    if d.locked {
        return Some(Unreadable {
            code: "zfs_key",
            why: format!(
                "ZFS dataset {name} ({place}) is encrypted and its key isn't loaded, so it can't be read"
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
                "ZFS dataset {name} (canmount={canmount}, mountpoint {place}) isn't mounted, and a restore wouldn't mount it to put its files back (bko-holt load mounts the noauto datasets the dump saw mounted, only)"
            ),
            todo: "mount it before the run",
        });
    }
    let there = entries.find(|e| e.path == *mountpoint)?;
    Some(Unreadable {
        code: "zfs_unmounted",
        why: format!(
            "ZFS dataset {name} isn't mounted, and its mount point {place} holds {} ({}) already",
            printable(&there.source),
            there.fstype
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
/// Why setup can't leave it out: it is the system's (AT, its mount point if it
/// has one, is one of the system's own, where ENTRIES has nothing else), or
/// one under it is in the tree.
fn dataset_way_out(name: &str, at: Option<&str>, entries: &[Entry]) -> Result<LeftOut, String> {
    // autorewritten
    if let Some(at) = at.filter(|at| system_mount(at))
        && !entries.iter().any(|e| e.path == at)
    {
        return Err(format!("the system has it at {}", printable(at)));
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
    use super::super::tests::corpus;
    use super::*;
    use bko_holt::json::parse;

    // ---- Builders ----

    fn list(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| (*s).to_string()).collect()
    }

    fn set(l: &[&str]) -> BTreeSet<String> {
        list(l).into_iter().collect()
    }

    /// IT with CHANGE made to it.
    fn with<T>(mut it: T, change: impl FnOnce(&mut T)) -> T {
        change(&mut it);
        it
    }

    /// The cases of a table, `INPUT => RESULT` on a line each. A line that
    /// starts with `//` is a comment.
    fn cases(table: &str) -> impl Iterator<Item = (&str, &str)> {
        let lines = table.lines().map(str::trim);
        let filled = lines.filter(|l| !l.is_empty() && !l.starts_with("//"));
        filled.map(|l| l.split_once(" => ").expect(l))
    }

    /// S as a table has it, `-` for none.
    fn or_dash(s: Option<String>) -> String {
        s.unwrap_or_else(|| "-".into())
    }

    /// A device NAME with nothing on it, its PARTUUID `P-NAME`.
    fn bare(name: &str) -> Dev {
        Dev {
            name: name.into(),
            path: Some(format!("/dev/{name}")),
            partuuid: Some(format!("P-{name}")),
            ..Dev::default()
        }
    }

    /// NAME with a file system of type TY, its UUID `U-NAME`, not mounted.
    fn fs(name: &str, ty: &str) -> Dev {
        Dev {
            fstype: Some(ty.into()),
            usage: Some("filesystem".into()),
            uuid: Some(format!("U-{name}")),
            ..bare(name)
        }
    }

    /// D, mounted at each of AT.
    fn mounted(d: Dev, at: &[&str]) -> Dev {
        Dev {
            mounted: true,
            mounted_at: list(at),
            ..d
        }
    }

    /// NAME, a container of type TY with nothing open on it.
    fn closed(name: &str, ty: &str) -> Dev {
        with(fs(name, ty), |d| d.usage = Some("raid".into()))
    }

    /// NAME, device MEMBER of a btrfs of two with UUID `b-1`.
    fn btrfs(name: &str, member: &str) -> Dev {
        Dev {
            uuid: Some("b-1".into()),
            member: Some(member.into()),
            members: Some(2),
            ..fs(name, "btrfs")
        }
    }

    /// NAME with something on it that isn't recognised.
    fn foreign(name: &str) -> Dev {
        with(bare(name), |d| d.unknown = Some("NTFS?, 1 GiB".into()))
    }

    /// `foreign`, with no name to be left out by.
    fn nameless(name: &str) -> Dev {
        with(foreign(name), |d| d.partuuid = None)
    }

    /// D, open on each of ON: it is there while any of them is.
    fn on(d: Dev, on: &[&str]) -> Dev {
        with(d, |d| d.on = list(on))
    }

    /// D, with BY open on it.
    fn held(d: Dev, by: &str) -> Dev {
        with(d, |d| d.holders = list(&[by]))
    }

    fn needed_for(d: Dev, why: &str) -> Dev {
        with(d, |d| d.needed = Some(why.into()))
    }

    /// What is mounted at PATH, from DEVICE where the dump has that.
    fn entry(path: &str, device: Option<&str>) -> Entry {
        Entry {
            path: path.into(),
            fstype: "ext4".into(),
            source: format!("/dev/{}", device.unwrap_or("x")),
            device: device.map(str::to_string),
            subvol: None,
            origin: Origin::Live { from: path.into() },
        }
    }

    /// E, which the system has mounted at PATH.
    fn from(path: &str, e: Entry) -> Entry {
        with(e, |e| e.origin = Origin::Live { from: path.into() })
    }

    fn zfs_entry(path: &str, dataset: &str) -> Entry {
        Entry {
            fstype: "zfs".into(),
            source: dataset.into(),
            ..entry(path, None)
        }
    }

    fn hint(device: &str) -> Hint {
        Hint {
            device: device.into(),
            fstype: "ext4".into(),
            options: "ro".into(),
            command: None,
        }
    }

    /// What is read at /x through a hint for DEVICE.
    fn hinted(device: &str) -> Entry {
        with(entry("/x", None), |e| e.origin = Origin::Hint(hint(device)))
    }

    fn by(id: LeftOutId) -> LeftOut {
        LeftOut { id, path: None }
    }

    fn uuid(u: &str) -> LeftOut {
        by(LeftOutId::Uuid(u.into()))
    }

    fn part(p: &str) -> LeftOut {
        by(LeftOutId::Partuuid(p.into()))
    }

    fn part_with(p: &str, holds: &str) -> LeftOut {
        by(LeftOutId::Held {
            partuuid: p.into(),
            holds: holds.into(),
        })
    }

    fn dataset(name: &str) -> LeftOut {
        by(LeftOutId::Dataset(name.into()))
    }

    fn pool(name: &str, guid: &str) -> LeftOut {
        by(LeftOutId::Pool {
            name: name.into(),
            guid: guid.into(),
        })
    }

    /// L, which setup saw at PATH.
    fn at(path: &str, l: LeftOut) -> LeftOut {
        with(l, |l| l.path = Some(path.into()))
    }

    fn setup(left_out: &[LeftOut]) -> Setup<'_> {
        Setup {
            left_out,
            target_uuid: None,
        }
    }

    fn json(text: &str) -> Value {
        parse(text).unwrap_or_else(|e| panic!("{e:?}: {text}"))
    }

    /// A layout with STORAGE, the fields of its `storage`.
    fn layout(storage: &str) -> Value {
        json(&format!(r#"{{"storage": {{{storage}}}}}"#))
    }

    /// The device NAME of LAYOUT.
    fn device(layout: &Value, name: &str) -> Dev {
        let mut all = devices(layout).into_iter();
        all.find(|d| d.name == name).expect(name)
    }

    /// The names of the devices of LAYOUT that are IS.
    fn those(layout: &Value, is: impl Fn(&Dev) -> bool) -> Vec<String> {
        let devs = devices(layout).into_iter().filter(is);
        devs.map(|d| d.name).collect()
    }

    /// What CHECK says and what it refuses.
    fn judged(check: impl FnOnce(&mut Vec<String>, &mut Refusals)) -> (Vec<String>, Refusals) {
        let (mut said, mut r) = (Vec::new(), Refusals::default());
        check(&mut said, &mut r);
        (said, r)
    }

    /// `judged` where all is well.
    fn nothing() -> (Vec<String>, Refusals) {
        (Vec::new(), Refusals::default())
    }

    fn files_judged(devs: &[Dev], entries: &[Entry], lo: &[LeftOut]) -> (Vec<String>, Refusals) {
        judged(|said, r| filesystems(devs, entries, &setup(lo), said, r))
    }

    /// The texts of R, all with code CODE.
    fn texts<'a>(r: &'a Refusals, code: &str) -> Vec<&'a str> {
        assert!(r.list.iter().all(|(c, _)| *c == code), "{:?}", r.list);
        r.list.iter().map(|(_, t)| t.as_str()).collect()
    }

    /// The devices that R refuses: the first word of each text.
    fn refused(r: &Refusals) -> Vec<&str> {
        let texts = texts(r, "uncovered").into_iter();
        texts.map(|t| t.split(' ').next().unwrap()).collect()
    }

    /// What R offers setup to leave out.
    fn offered(r: &Refusals) -> Vec<LeftOut> {
        let items = r.items.iter().cloned();
        items
            .map(|i| LeftOut {
                id: i.id,
                path: i.path,
            })
            .collect()
    }

    /// A path that isn't UTF-8, as the dump has it.
    const BAD: &str = "/caf\u{fffd}";

    /// How a refusal ends for what setup can leave out.
    const OR_LEAVE_OUT: &str = ", or leave it out with setup";

    // ---- Group 1: the devices ----

    /// Each field by name, so that a new one has to be added here.
    #[test]
    fn a_device_has_all_that_the_layout_says_of_it() {
        // autorewritten
        let l = json(
            r#"{"blank": ["vda1"], "storage": {
                "disks": [{"name": "vda", "kind": "disk", "partitions": [
                    {"name": "vda1", "path": "/dev/vda1", "links": ["/dev/l1", 7, "/dev/l2"], "uuid": "P-1",
                     "mounted_at": ["/boot", "/b"], "holders": ["dm-0", "dm-1"],
                     "content": {"type": "btrfs", "usage": "filesystem", "uuid": "U-1", "label": "data",
                                 "device": {"uuid": "D-1", "devid": 3}, "num_devices": 2}}]}],
                "mounts": [{"device": "vda1", "target": "/b", "covered_by": {"target": "/b"}}],
                "btrfs": [{"uuid": "U-9", "seeds": [{"device": "vda1"}]}],
                "fstab": [{"resolves_to": "vda1", "file": "/boot"}],
                "lvm": {"volume_groups": [{"logical_volumes": [{"active_device": "dm-0"}],
                    "physical_volumes": [{"name": "pv0", "device": "vda1"}, {"name": "pv1", "device": "vdb1"}]}]}}}"#,
        );
        let vda1 = Dev {
            name: "vda1".into(),
            path: Some("/dev/vda1".into()),
            links: list(&["/dev/l1", "/dev/l2"]),
            fstype: Some("btrfs".into()),
            usage: Some("filesystem".into()),
            uuid: Some("U-1".into()),
            label: Some("data".into()),
            mounted: true,
            mounted_at: list(&["/boot", "/b"]),
            hidden: list(&["/b"]),
            holders: list(&["dm-0", "dm-1"]),
            member: Some("D-1".into()),
            members: Some(2),
            seed_of: list(&["U-9"]),
            partuuid: Some("P-1".into()),
            needed: Some("the system has it at /boot".into()),
            fstab: Some("/boot".into()),
            unknown: None,
            blank: true,
            disk: false,
            empty_pv: true,
            volume: None,
            pool: None,
            on: vec![],
            with: list(&["vdb1"]),
            firmware: false,
            old_pool: false,
        };
        let vda = Dev {
            name: "vda".into(),
            disk: true,
            ..Dev::default()
        };
        assert_eq!(devices(&l), [vda, vda1]);
    }

    #[test]
    fn what_the_layout_lacks_is_not_taken_from_beside_it() {
        // autorewritten
        let l = layout(
            r#""disks": [{"name": "a", "uuid": "P", "slaves": ["x"], "content": {"type": "ext4", "label": ""}},
                         {"name": "b", "content": {"type": "ext4", "uuid": "U"}}]"#,
        );
        let (a, b) = (device(&l, "a"), device(&l, "b"));
        assert_eq!((a.uuid, a.partuuid), (None, Some("P".into())));
        assert_eq!((b.uuid, b.partuuid), (Some("U".into()), None));
        assert!(a.holders.is_empty());
        // An empty label is one.
        assert_eq!((a.label, b.label), (Some(String::new()), None));
    }

    #[test]
    fn a_layout_with_nothing_in_it_has_no_devices() {
        for l in ["{}", "[]", "null", r#"{"storage": 1}"#] {
            assert_eq!(devices(&json(l)), [], "{l}");
            assert_eq!(datasets(&json(l)), [], "{l}");
            assert!(recorded_disks(&json(l)).is_empty(), "{l}");
        }
    }

    /// Only those with a name are devices, and a partition needs its disk's,
    /// but for a ZFS volume's.
    #[test]
    fn devices_come_in_order_and_with_a_name() {
        // autorewritten
        let l = layout(
            r#""other_devices": [{"name": "nbd0", "partitions": [{"name": "nbd0p1"}]}],
               "loop_devices": [{"name": "loop0", "partitions": [{"name": "loop0p1"}]}],
               "dm_devices": [{"name": "dm-0", "partitions": [{"name": "dm-1"}]}],
               "md_arrays": [{"name": "md0", "partitions": [{"name": "md0p1"}]}],
               "disks": [{"name": "vda", "partitions": [{"name": "vda1"}, {"path": "/dev/x"}]},
                         {"partitions": [{"name": "lost1"}]}, {"name": "vdb"},
                         {"links": ["/dev/zvol/z/v"], "partitions": [{"name": "zd0p1"}]}]"#,
        );
        assert_eq!(
            those(&l, |_| true),
            [
                "vda", "vda1", "vdb", "zd0p1", "md0", "md0p1", "dm-0", "dm-1", "loop0", "nbd0"
            ]
        );
        let name = |v: &Value| v.get_str("name").unwrap_or("-").to_string();
        let pairs: Vec<String> = each(&l)
            .into_iter()
            .map(|(d, whole)| format!("{} {}", name(d), name(whole)))
            .collect();
        assert_eq!(
            pairs.join(", "),
            "vda vda, vda1 vda, - vda, - -, lost1 -, vdb vdb, - -, zd0p1 -, md0 md0, md0p1 md0, \
             dm-0 dm-0, dm-1 dm-0, loop0 loop0, nbd0 nbd0"
        );
        assert_eq!(recorded_disks(&l), set(&["vda", "vdb"]));
    }

    #[test]
    fn a_device_holds_its_type_and_uuid() {
        let ext4 = || fs("a", "ext4");
        assert_eq!(ext4().holds(), Some("ext4 U-a".into()));
        let no_uuid = with(ext4(), |d| d.uuid = None);
        assert_eq!(no_uuid.holds(), Some("ext4".into()));
        assert_eq!(with(ext4(), |d| d.fstype = None).holds(), None);
    }

    /// Which device of it, and of how many: the first key there counts.
    #[test]
    fn a_device_knows_its_place_in_its_file_system() {
        // autorewritten
        for (content, place) in cases(
            r#"
            {"device": {"uuid": "D", "devid": 1}} => D of -
            {"device": {"devid": 1}, "dev_idx": 2} => 1 of -
            {"device": {"devid": null}, "dev_idx": 2} => - of -
            {"dev_idx": 0, "nr_devices": 3} => 0 of 3
            {"num_devices": 2, "nr_devices": 3} => - of 2
            {"num_devices": null, "nr_devices": 3} => - of -
            null => - of -
            "#,
        ) {
            let disk = format!(r#""disks": [{{"name": "a", "content": {content}}}]"#);
            let d = device(&layout(&disk), "a");
            let members = d.members.map(|n| n.to_string());
            let got = format!("{} of {}", or_dash(d.member), or_dash(members));
            assert_eq!(got, place, "{content}");
        }
    }

    #[test]
    fn a_mount_is_hidden_where_another_covers_files_of_it() {
        // autorewritten
        let l = layout(
            r#""disks": [{"name": "a", "mounted_at": [null]}, {"name": "b", "mounted_at": []}],
               "mounts": [
                {"device": "a", "target": "/1", "covered_by": {"target": "/1"}},
                {"device": "a", "target": "/2", "covered_by": {"target": "/", "seen": "all"}},
                {"device": "a", "target": "/3", "covered_by": {"target": "/", "seen": "some"}},
                {"device": "a", "target": "/4", "covered_by": null},
                {"device": "a", "target": "/5", "covered_by": {"seen": "some"}},
                {"device": "b", "target": "/6", "covered_by": {"target": "/6"}},
                {"device": "a", "covered_by": {"target": "/7"}}]"#,
        );
        let (a, b) = (device(&l, "a"), device(&l, "b"));
        assert_eq!(a.hidden, ["/1", "/3"]);
        assert_eq!(b.hidden, ["/6"]);
        // Mounted, though at no path that is a string.
        assert!(a.mounted && a.mounted_at.is_empty() && !b.mounted);
    }

    #[test]
    fn a_seed_is_of_every_btrfs_built_on_it() {
        let l = layout(
            r#""disks": [{"name": "a"}, {"name": "b"}],
               "btrfs": [{"uuid": "1", "seeds": [{"device": "b"}, {"device": "a"}]}, {"uuid": "2", "seeds": []},
                         {"seeds": [{"device": "a"}]}, {"uuid": "3", "seeds": [{"device": "a"}]}]"#,
        );
        assert_eq!(device(&l, "a").seed_of, ["1", "3"]);
        assert_eq!(device(&l, "b").seed_of, ["1"]);
    }

    #[test]
    fn fstab_mounts_a_device_at_its_first_path_without_noauto() {
        // autorewritten
        let l = layout(
            r#""disks": [{"name": "a"}, {"name": "b"}, {"name": "c"}, {"name": "d"}, {"name": "e"}, {"name": "f"}],
               "fstab": [
                {"file": "/x"}, {"resolves_to": "a"}, {"resolves_to": "a", "file": "none"},
                {"resolves_to": "b", "file": "/b"},
                {"resolves_to": "c", "file": "/c", "options": "ro,noauto"},
                {"resolves_to": "d", "file": "/d", "options": "noautox"},
                {"resolves_to": "e", "file": "/e", "options": "noauto"}, {"resolves_to": "e", "file": "swap"},
                {"resolves_to": "e", "file": "/e1"}, {"resolves_to": "e", "file": "/e2"},
                {"resolves_to": "f", "file": "/f", "options": "NOAUTO"}]"#,
        );
        let at: Vec<String> = devices(&l).into_iter().map(|d| or_dash(d.fstab)).collect();
        assert_eq!(at, ["-", "/b", "-", "/d", "/e1", "/f"]);
    }

    #[test]
    fn a_device_is_on_what_it_is_gone_without() {
        // autorewritten
        let l = layout(
            r#""disks": [{"name": "a", "holders": ["md0"], "partitions": [{"name": "a1", "holders": ["x", "dm-0"]}]},
                         {"name": "b", "holders": ["md0"]}],
               "md_arrays": [{"name": "md0", "partitions": [{"name": "md0p1", "holders": ["dm-0"]}]}],
               "dm_devices": [{"name": "dm-0", "partitions": [{"name": "dm-1"}]}],
               "loop_devices": [{"name": "loop0"}]"#,
        );
        for (name, on) in [
            ("a", &[][..]),
            ("a1", &[]),
            ("md0", &["a", "b"]),
            ("md0p1", &["md0"]),
            ("dm-0", &["a1", "md0p1"]),
            ("dm-1", &["dm-0"]),
            ("loop0", &[]),
        ] {
            assert_eq!(device(&l, name).on, on, "{name}");
        }
    }

    /// The imported pool `now` (once `tank`) on a and b, with a ZFS volume
    /// zd0 in it that has a partition; and `idle` on c, which isn't imported.
    const POOLS: &str = r#"
        "disks": [{"name": "a"}, {"name": "b"}, {"name": "c", "holders": ["zd16"]},
                  {"name": "zd0", "kind": "disk", "links": ["/dev/x", "/dev/zvol/now/my+vm"], "partitions": [{"name": "zd0p1"}]},
                  {"name": "zd16", "kind": "disk", "links": ["/dev/zvol/idle/vm"]}],
        "zfs": {"pools_from_labels": [
                    {"name": "idle", "pool_guid": "2", "member_devices": ["c"]},
                    {"name": "tank", "pool_guid": "1", "member_devices": ["a", "b"]}],
                "tools": {"imported_pools": [{"name": "now", "properties": {"guid": "1"}}]}}"#;

    /// The devices a1, a2 and `both` with the vdev labels LABELS, and the
    /// imported pool `rpool`. `both` has something else on it too: bko-holt
    /// load says so, for which it wants more of a layout than others here have.
    fn labels(labels: &str) -> Value {
        json(&format!(
            r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13"}}, "storage": {{
               "dm_devices": [{{"name": "a1", "content": {{"type": "zfs_member", "uuid": "7"}}}},
                              {{"name": "a2", "content": {{"type": "zfs_member", "uuid": "7"}}}},
                              {{"name": "both", "content": {{"type": "zfs_member", "other_signatures": ["xfs"]}}}}],
               "zfs": {{"pools_from_labels": [{labels}],
                        "tools": {{"imported_pools": [{{"name": "rpool", "properties": {{"guid": "1"}}}}]}}}}}}}}"#
        ))
    }

    /// A label of `tank`, which isn't imported.
    const IDLE: &str =
        r#"{"name": "tank", "pool_guid": "7", "state": 0, "member_devices": ["a1", "a2"]}"#;

    /// The same, where one of its devices has something else on it now.
    const TAKEN: &str =
        r#"{"name": "tank", "pool_guid": "7", "state": 0, "member_devices": ["a1", "both"]}"#;

    /// A label of the imported pool, where it is so too.
    const TAKEN_IMPORTED: &str =
        r#"{"name": "rpool", "pool_guid": "1", "state": 0, "member_devices": ["a1", "both"]}"#;

    /// A spare's label, which names no pool, on such a device.
    const TAKEN_SPARE: &str = r#"{"name": null, "state": 3, "member_devices": ["both"]}"#;

    #[test]
    fn a_zfs_volume_is_on_the_devices_of_its_imported_pool() {
        // autorewritten
        let l = layout(POOLS);
        for name in ["zd0", "zd0p1"] {
            let d = device(&l, name);
            assert_eq!(d.volume, Some("now/my vm".into()), "{name}");
            assert_eq!(d.pool, Some("1".into()), "{name}");
            assert_eq!(d.on, ["a", "b"], "{name}");
        }
        let of_idle = device(&l, "zd16");
        assert_eq!(of_idle.volume, Some("idle/vm".into()));
        // (Not on c, whatever says that it is open there.)
        assert_eq!((of_idle.pool, of_idle.on), (None, vec![]));
        let a = device(&l, "a");
        assert_eq!((a.volume, a.pool), (None, None));
        // Of two records of one pool, the first.
        let l = layout(
            r#""disks": [{"name": "zd0", "links": ["/dev/zvol/z/v"]}],
               "zfs": {"pools_from_labels": [{"name": "z", "member_devices": ["a"]}, {"name": "z", "member_devices": ["b"]}],
                       "tools": {"imported_pools": [{"name": "z"}]}}"#,
        );
        assert_eq!(device(&l, "zd0").on, ["a"]);
    }

    #[test]
    fn a_zfs_volume_goes_by_its_link() {
        // autorewritten
        for (links, volume) in cases(
            r#"
            ["/dev/zvol/z/a+b+c", "/dev/zvol/z/d"] => z/a b c
            [1, "/dev/disk/x", "/dev/zvol/z/d"] => z/d
            ["/x/dev/zvol/z/d"] => -
            [] => -
            "#,
        ) {
            let d = json(&format!(r#"{{"links": {links}}}"#));
            assert_eq!(or_dash(zfs_volume(&d)), volume, "{links}");
        }
    }

    #[test]
    fn only_a_whole_disk_that_is_no_zfs_volume_is_a_disk() {
        let l = layout(
            r#""disks": [{"name": "a", "kind": "disk", "links": ["/dev/disk/by-id/a"], "partitions": [{"name": "a1"}]},
                         {"name": "zd0", "kind": "disk", "links": ["/dev/zvol/z/v"]}, {"name": "r", "kind": "rom"}]"#,
        );
        assert_eq!(those(&l, |d| d.disk), ["a"]);
    }

    #[test]
    fn the_devices_of_a_pool_or_an_open_group_are_with_each_other() {
        // autorewritten
        let l = layout(POOLS);
        assert_eq!(device(&l, "a").with, ["b"]);
        assert_eq!(device(&l, "b").with, ["a"]);
        assert!(device(&l, "c").with.is_empty());
        // Not those of a pool that isn't imported, or only a namesake is.
        for label in [IDLE, &IDLE.replace("tank", "rpool")] {
            assert!(device(&labels(label), "a1").with.is_empty(), "{label}");
        }
        let group = |active: &str| {
            let l = layout(&format!(
                r#""disks": [{{"name": "a"}}, {{"name": "b"}}, {{"name": "c"}}, {{"name": "d"}}],
                   "lvm": {{"volume_groups": [{{"physical_volumes": [{{"device": "c"}}, {{"device": "a"}}, {{}}, {{"device": "b"}}],
                       "logical_volumes": [{{}}, {{"active_device": {active}}}]}}]}}"#
            ));
            (device(&l, "a").with, device(&l, "d").with)
        };
        assert_eq!(group(r#""dm-0""#), (list(&["c", "b"]), vec![]));
        assert_eq!(group("null"), (vec![], vec![]));
        // Of one in both, the pool's come first.
        let l = layout(
            r#""disks": [{"name": "a"}],
               "lvm": {"volume_groups": [{"physical_volumes": [{"device": "a"}, {"device": "c"}], "logical_volumes": [{"active_device": "dm-0"}]}]},
               "zfs": {"pools_from_labels": [{"name": "z", "member_devices": ["a", "b"]}], "tools": {"imported_pools": [{"name": "z"}]}}"#,
        );
        assert_eq!(device(&l, "a").with, ["b", "c"]);
    }

    #[test]
    fn a_physical_volume_no_volume_is_on_is_empty() {
        // autorewritten
        let empty = |volumes: &str| {
            let l = layout(&format!(
                r#""disks": [{{"name": "a"}}, {{"name": "b"}}, {{"name": "c"}}],
                   "lvm": {{"volume_groups": [{{"logical_volumes": [{volumes}], "physical_volumes": [
                       {{"name": "pv0", "device": "a"}}, {{"name": "pv1", "device": "b"}}, {{"device": "c"}}]}}]}}"#
            ));
            those(&l, |d| d.empty_pv)
        };
        let on_a = r#"{"name": "root", "active_device": "dm-0", "segments": [{"type": "striped", "stripes": ["pv0", 0]}]}"#;
        assert_eq!(empty(on_a), ["b"]);
        // An LV that isn't active has files too; a pvmove is on its mirrors.
        let idle = r#"{"name": "idle", "segments": [{"mirrors": ["pv1"]}]}"#;
        assert_eq!(empty(&format!("{on_a}, {idle}")), [""; 0]);
        let spare = r#"{"name": "lvol0_pmspare", "segments": [{"stripes": ["pv1"]}]}"#;
        assert_eq!(empty(&format!("{on_a}, {spare}")), ["b"]);
        // Only the end of its name makes one a spare.
        let named_so = spare.replace("_pmspare", "_pmspare2");
        assert_eq!(empty(&format!("{on_a}, {named_so}")), [""; 0]);
        // Nothing is known of a closed group.
        assert_eq!(empty(spare), [""; 0]);
    }

    #[test]
    fn firmware_raid_goes_by_its_metadata() {
        let l = layout(
            r#""md_arrays": [{"name": "md0", "md": {"metadata_version": "external:imsm"}},
                             {"name": "md1", "md": {"metadata_version": "external:ddf"}},
                             {"name": "md2", "md": {"metadata_version": "external"}},
                             {"name": "md3", "md": {"metadata_version": "1.2"}}, {"name": "md4", "md": null}]"#,
        );
        assert_eq!(those(&l, |d| d.firmware), ["md0", "md1"]);
    }

    #[test]
    fn blank_devices_are_those_marked() {
        let l = json(
            r#"{"blank": [null, "b"], "storage": {"disks": [{"name": "a"}, {"name": "b"}, {"path": "/dev/c"}]}}"#,
        );
        assert_eq!(those(&l, |d| d.blank), ["b"]);
    }

    #[test]
    fn the_devices_of_a_pool_with_a_taken_device_have_an_old_pool() {
        let old = |label: &str| those(&labels(label), |d| d.old_pool);
        assert_eq!(old(TAKEN), ["a1", "both"]);
        assert_eq!(old(TAKEN_SPARE), ["both"]);
        assert_eq!(old(IDLE), [""; 0]);
        // An imported pool's other devices are its own.
        assert_eq!(old(TAKEN_IMPORTED), ["both"]);
    }

    // ---- Group 2: what is unknown, and what is needed ----

    #[test]
    fn unknown_devices_are_said_by_type_and_size() {
        // autorewritten
        for (fields, said) in cases(
            r#"
            "type_name": "Microsoft basic data", "type": "x", "size_bytes": 1073741824 => Microsoft basic data, 1 GiB
            "type": "0x07", "size_bytes": 512 => type 0x07, 512 B
            "size_bytes": 512 => 512 B
            "size_bytes": null => 0 B
            "kind": "disk" => 0 B
            "kind": "md" => 0 B
            "kind": "dm" => 0 B
            // Of another kind.
            "kind": "loop" => -
            "kind": "rom" => -
            // Partitions, or a GPT that has none yet.
            "partitions": [{}] => -
            "kind": "disk", "partition_table": {"type": "gpt"} => -
            "kind": "disk", "partition_table": {"type": "dos"} => 0 B
            "kind": "disk", "partition_table": null => 0 B
            "kind": "dm", "partition_table": {"type": "gpt"} => 0 B
            "kind": "disk", "links": ["/dev/zvol/z/v"], "partition_table": {"type": "gpt"} => 0 B
            // What the backup has otherwise.
            "dm": {"lv_layer": "tdata"} => -
            "dm": {"lv_layer": null} => 0 B
            "raw_partition": {} => -
            "raw_partition": null => 0 B
            "esp_image": "x" => -
            "esp_image": null => 0 B
            // Swap, in any case.
            "type": "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F" => -
            "type": "0x82" => -
            // A thin pool, over one of its layers.
            "slaves": ["dm-1", "dm-7"] => -
            "slaves": ["dm-1", 7] => 0 B
            "#,
        ) {
            let d = json(&format!(r#"{{"content": null, {fields}}}"#));
            let got = or_dash(unknown(&d, &["dm-7", "dm-8"]));
            assert_eq!(got, said, "{fields}");
        }
        // Recognised, or never looked at.
        assert_eq!(unknown(&json(r#"{"content": {}}"#), &[]), None);
        assert_eq!(unknown(&json("{}"), &[]), None);
    }

    #[test]
    fn a_thin_pool_is_known_by_its_layers() {
        let l = layout(
            r#""dm_devices": [
                {"name": "dm-0", "dm": {"lv_layer": "tmeta"}}, {"name": "dm-1", "dm": {"lv_layer": "tdata"}},
                {"name": "dm-2", "dm": {"lv_layer": "cdata"}},
                {"name": "dm-3", "content": null, "slaves": ["dm-0"]}, {"name": "dm-4", "content": null, "slaves": ["dm-1"]},
                {"name": "dm-5", "content": null, "slaves": ["dm-2"]}]"#,
        );
        assert_eq!(those(&l, |d| d.unknown.is_some()), ["dm-5"]);
    }

    #[test]
    fn an_mbr_goes_by_its_signature() {
        // autorewritten
        for (table, signature) in [
            (r#"{"type": "dos", "disk_signature": "0x1"}"#, Some("0x1")),
            (r#"{"type": "mbr"}"#, Some("")),
            (r#"{"type": "gpt", "disk_signature": "0x1"}"#, None),
            ("null", None),
        ] {
            let d = json(&format!(r#"{{"partition_table": {table}}}"#));
            assert_eq!(mbr(&d), signature, "{table}");
        }
        assert_eq!(mbr(&json("{}")), None);
    }

    /// The devices `needed` in LAYOUT, each with why, as a table has them.
    fn who_is_needed(layout: &Value) -> String {
        let needed = needed(layout).into_iter();
        let all: Vec<String> = needed.map(|(dev, why)| format!("{dev}: {why}")).collect();
        or_dash((!all.is_empty()).then(|| all.join("; ")))
    }

    #[test]
    fn the_system_needs_what_it_has_at_its_own_mount_points() {
        // autorewritten
        for (storage, needed) in cases(
            r#"
            "fstab": [{"resolves_to": "a", "file": "/boot", "options": "noauto"}] => a: the system has it at /boot
            "mounts": [{"device": "a", "target": "/boot/efi"}] => a: the system has it at /boot/efi
            "fstab": [{"resolves_to": "a", "file": "/srv"}], "mounts": [{"device": "a", "target": "/srv"}] => -
            "fstab": [{"device": "a", "target": "/"}], "mounts": [{"target": "/"}, {"device": "a"}] => -
            "#,
        ) {
            assert_eq!(who_is_needed(&layout(storage)), needed, "{storage}");
        }
    }

    /// A machine with an ESP a1, an XBOOTLDR partition a2, and a3 (and one
    /// with no name); EFI, the fields of its `boot.efi`, its backup sources
    /// and its firmware.
    fn machine(efi: &str, sources: &str, mode: &str) -> Value {
        // autorewritten
        json(&format!(
            r#"{{"firmware": {{"mode": "{mode}"}}, "boot": {{"efi": {{{efi}}}}}, "storage": {{
                "backup_sources": [{sources}],
                "disks": [{{"name": "a", "partitions": [
                    {{"name": "a1", "uuid": "aa-1", "type": "{}"}},
                    {{"name": "a2", "uuid": "aa-2", "type": "{}"}},
                    {{"name": "a3", "uuid": "Aa-3", "type": "0x83"}},
                    {{"uuid": "aa-3", "type": "0xEF"}}]}}]}}}}"#,
            parttable::ESP.to_uppercase(),
            parttable::XBOOTLDR.to_uppercase(),
        ))
    }

    #[test]
    fn the_system_needs_the_only_esp() {
        // autorewritten
        let only = "a1: the backup has no other EFI system partition";
        for (source, needed) in [
            ("", only),
            (r#"{"device": "a1", "path": "/x"}"#, "-"),
            (r#"{"device": "a3", "path": "/"}"#, only),
            (r#"{"fstype": "vfat", "path": "/boot/efi"}"#, "-"),
            (r#"{"fstype": "vfat", "path": "/srv"}"#, only),
            (r#"{"fstype": "ext4", "path": "/boot"}"#, only),
            (r#"{"fstype": "ext4", "path": "/boot/efi"}"#, only),
        ] {
            let l = machine("", source, "uefi");
            assert_eq!(who_is_needed(&l), needed, "{source}");
        }
        assert_eq!(who_is_needed(&machine("", "", "bios")), "-");
        // An MBR's, where the firmware isn't known.
        let two = |sources: &str| {
            who_is_needed(&layout(&format!(
                r#""backup_sources": [{sources}],
                   "disks": [{{"partitions": [{{"name": "a1", "type": "0xEF"}}, {{"name": "b1", "type": "0x7"}}]}},
                             {{"partitions": [{{"name": "c1", "type": "0xef"}}]}}]"#
            )))
        };
        assert_eq!(two(""), format!("{only}; {}", only.replace("a1", "c1")));
        assert_eq!(two(r#"{"device": "c1"}"#), "-");
    }

    #[test]
    fn systemd_boot_needs_its_boot_partition_where_there_is_no_boot() {
        // autorewritten
        let needed = |loader: &str, sources: &str| {
            let efi = format!(r#""loader_interface": {{"loader_info": {loader}}}"#);
            who_is_needed(&machine(&efi, sources, "bios"))
        };
        let systemd = r#""systemd-boot 256""#;
        assert_eq!(needed(systemd, ""), "a2: the backup has no /boot");
        assert_eq!(needed(systemd, r#"{"path": "/boot"}"#), "-");
        assert_eq!(needed(systemd, r#"{"device": "a2", "path": "/x"}"#), "-");
        assert_eq!(needed(r#""GRUB 2""#, ""), "-");
        assert_eq!(needed(r#""not systemd-boot""#, ""), "-");
        assert_eq!(needed("null", ""), "-");
    }

    /// Its boot loader says from which, or the firmware's entry does.
    #[test]
    fn the_system_needs_the_partition_it_started_from() {
        // autorewritten
        let entries = r#""entries": [
            {"number": "0001", "device_path": ["Pci(0x1)", "HD(1,GPT,AA-3,0x800,0x1000)", "File(x)"]},
            {"number": "0002", "device_path": ["HD(1,GPT,aa-33,0x800,0x1000)"]}, {"device_path": [",aa-2,"]}]"#;
        let needed = |efi: &str, sources| {
            who_is_needed(&machine(&format!("{efi}, {entries}"), sources, "bios"))
        };
        for (efi, started) in cases(
            r#"
            "loader_interface": {"loader_device_partuuid": "AA-3"} => a3
            "loader_interface": {"loader_device_partuuid": "aa-9"} => -
            "loader_interface": {"loader_device_partuuid": "aa-9"}, "boot_current": "0001" => a3
            "boot_current": "0001" => a3
            "boot_current": "0002" => -
            "boot_current": null => -
            "#,
        ) {
            let started = started.replace("a3", "a3: the machine started from it");
            assert_eq!(needed(efi, ""), started, "{efi}");
        }
        assert_eq!(
            needed(r#""boot_current": "0001""#, r#"{"device": "a3"}"#),
            "-"
        );
    }

    #[test]
    fn the_first_reason_a_device_is_needed_for_stands() {
        // autorewritten
        let efi = r#""loader_interface": {"loader_device_partuuid": "aa-1"}"#;
        let mut l = machine(efi, "", "uefi");
        assert_eq!(who_is_needed(&l), "a1: the machine started from it");
        let mut put = |key: &str, lines: &str| {
            l.at_mut(&["storage"]).unwrap().put(key, json(lines));
            who_is_needed(&l)
        };
        let mounts = r#"[{"device": "a1", "target": "/var"}, {"device": "a1", "target": "/"}]"#;
        assert_eq!(put("mounts", mounts), "a1: the system has it at /var");
        let fstab = r#"[{"resolves_to": "a1", "file": "/srv"}, {"resolves_to": "a1", "file": "/efi"},
                        {"resolves_to": "a1", "file": "/usr"}]"#;
        assert_eq!(put("fstab", fstab), "a1: the system has it at /efi");
    }

    // ---- Group 3: what setup left out, and what it can ----

    #[test]
    fn an_entry_covers_only_what_setup_saw() {
        // autorewritten
        const SAW_NOTHING: Option<&str> = Some(
            "isn't what setup left out as PARTUUID P-a, which held nothing bko-holt recognises",
        );
        const SAW_XFS: Option<&str> =
            Some("isn't what setup left out as PARTUUID P-a, which held xfs U-a");
        const NEEDED: Option<&str> =
            Some("was left out by setup, but the system has it at /home now");
        const IN_FSTAB: Option<&str> = Some("was left out by setup, but fstab has it at /srv now");
        let ext4 = || fs("a", "ext4");
        let needed = || needed_for(ext4(), "the system has it at /home");
        let in_fstab = |d: Dev| with(d, |d| d.fstab = Some("/srv".into()));
        let held = || part_with("P-a", "ext4 U-a");
        for (l, d, why) in [
            (held(), ext4(), None),
            (part("P-a"), bare("a"), None),
            (part("P-a"), ext4(), SAW_NOTHING),
            (part_with("P-a", "xfs U-a"), needed(), SAW_XFS),
            // The system has come to use it, or did when setup saw it.
            (uuid("U-a"), needed(), NEEDED),
            (held(), needed(), NEEDED),
            (at("/srv", uuid("U-a")), needed(), NEEDED),
            (at("/boot", uuid("U-a")), needed(), None),
            // fstab has, which matters for a partition only.
            (held(), in_fstab(ext4()), IN_FSTAB),
            (at("/data", held()), in_fstab(ext4()), IN_FSTAB),
            (at("/srv", held()), in_fstab(ext4()), None),
            (uuid("U-a"), in_fstab(ext4()), None),
            (dataset("z"), in_fstab(ext4()), None),
            (pool("z", "1"), in_fstab(ext4()), None),
            (at("/boot", held()), in_fstab(needed()), None),
        ] {
            assert_eq!(unlike(&l, &d).as_deref(), why, "{l:?} {d:?}");
        }
    }

    #[test]
    fn a_device_that_changed_since_setup_is_refused_once() {
        // autorewritten
        let devs = [fs("a", "ext4"), fs("b", "ext4"), fs("c", "ext4")];
        let lo = [
            // Of two entries that don't cover a, the first says why.
            part("P-a"),
            part_with("P-a", "xfs"),
            part("P-b"),
            // One of c's covers it, which is enough.
            part("P-c"),
            uuid("U-c"),
        ];
        let mut r = Refusals::default();
        r.add("x", "File system b (ext4, UUID U-b) is refused".into());
        changed(&devs, &setup(&lo), &mut r);
        let added = (
            "uncovered",
            "a (ext4, UUID U-a) isn't what setup left out as PARTUUID P-a, which held nothing bko-holt recognises: run setup again, to back it up or to leave it out".to_string(),
        );
        assert_eq!(r.list[1..], [added]);
        assert_eq!(r.items, []);
    }

    #[test]
    fn a_device_goes_with_all_that_it_is_on() {
        // autorewritten
        let devs = [
            on(bare("d"), &["c"]),
            on(bare("c"), &["a", "b"]),
            on(bare("b"), &["a"]),
            on(bare("e"), &["a", "x"]),
            bare("a"),
        ];
        for (out, all) in [
            (&["a"][..], &["a", "b", "c", "d"][..]),
            (&["b"], &["b"]),
            (&["a", "x"], &["a", "b", "c", "d", "e", "x"]),
            (&[], &[]),
        ] {
            assert_eq!(with_open(&devs, set(out)), set(all));
        }
        assert!(gone_without(&devs[1], &set(&["a", "b"])));
        assert!(!gone_without(&devs[1], &set(&["a"])));
        assert!(!gone_without(&devs[4], &set(&["a"])));
    }

    #[test]
    fn what_something_else_needs_is_not_left_out() {
        // autorewritten
        let luks = || held(closed("a", "crypto_LUKS"), "dm-0");
        let open = || on(fs("dm-0", "ext4"), &["a"]);
        let beside = |name: &str| with(bare("c"), |d| d.with = list(&[name]));
        let out = |devs: &[Dev]| left_out(devs, &setup(&[uuid("U-a")]));
        assert_eq!(out(&[luks(), open()]), set(&["a", "dm-0"]));
        // By what is on another device too, or by its group.
        let two = on(open(), &["a", "c"]);
        assert_eq!(out(&[luks(), two, bare("c")]), set(&[]));
        assert_eq!(out(&[beside("a"), luks(), open()]), set(&["dm-0"]));
        // By what is needed itself.
        let open = on(bare("m"), &["a"]);
        assert_eq!(out(&[luks(), open, beside("m")]), set(&[]));
        // A seed device, by a btrfs that stays.
        let seed = || with(fs("a", "btrfs"), |d| d.seed_of = list(&["u-F"]));
        assert_eq!(out(&[seed(), fs("f", "btrfs")]), set(&[]));
        assert_eq!(out(&[seed(), fs("g", "btrfs")]), set(&["a"]));
    }

    /// Firmware RAID `md126` on the disks a and b, with two partitions.
    fn raid(first: Dev, second: Dev) -> Vec<Dev> {
        let array = held(on(bare("md126"), &["a", "b"]), "x");
        vec![
            bare("a"),
            bare("b"),
            with(array, |d| d.firmware = true),
            on(first, &["md126"]),
            on(second, &["md126"]),
        ]
    }

    #[test]
    fn firmware_raid_goes_once_all_there_is_on_it_does() {
        // autorewritten
        let out = |devs: &[Dev]| left_out(devs, &setup(&[uuid("U-p1")]));
        let p1 = || fs("p1", "ext4");
        let all = set(&["a", "b", "md126", "p1", "p2"]);
        let one = set(&["p1"]);
        for (second, goes) in [
            (bare("p2"), &all),
            (nameless("p2"), &all),
            (with(foreign("p2"), |d| d.blank = true), &all),
            // What is open on it is judged by itself.
            (held(closed("p2", "LVM2_member"), "dm-0"), &all),
            (foreign("p2"), &one),
            (fs("p2", "ext4"), &one),
            (needed_for(bare("p2"), "x"), &one),
            (mounted(bare("p2"), &[]), &one),
        ] {
            assert_eq!(out(&raid(p1(), second.clone())), *goes, "{second:?}");
        }
        // Nothing of it is left out.
        assert_eq!(out(&raid(fs("p3", "ext4"), bare("p2"))), set(&[]));
        // Only firmware RAID.
        let mut plain = raid(p1(), bare("p2"));
        plain[2].firmware = false;
        assert_eq!(out(&plain), one);
        // One of its disks may hold something: it goes with the array.
        let mut signed = raid(p1(), bare("p2"));
        signed[0] = closed("a", "isw_raid_member");
        assert_eq!(out(&signed), all);
        // Each array is judged by itself, one that nothing is left out of too.
        let other = with(on(bare("md1"), &["c"]), |d| d.firmware = true);
        let two = [vec![bare("c"), other], raid(p1(), bare("p2"))].concat();
        assert_eq!(out(&two), all);
    }

    #[test]
    fn a_disk_of_firmware_raid_is_a_raid_member() {
        let mut devs = raid(bare("p1"), bare("p2"));
        assert!(raid_member("a", &devs) && raid_member("b", &devs));
        assert!(!raid_member("md126", &devs) && !raid_member("p1", &devs));
        devs[2].firmware = false;
        assert!(!raid_member("a", &devs));
    }

    #[test]
    fn the_pools_setup_left_out_go_with_their_devices() {
        // autorewritten
        let l = layout(POOLS);
        let mut devs = devices(&l);
        for d in &mut devs[..2] {
            d.fstype = Some("zfs_member".into());
        }
        devs[2] = closed("c", "crypto_LUKS");
        let tank = (&["a", "b", "zd0", "zd0p1"][..], &["tank"][..], &["now"][..]);
        for (lo, (devices, labels, pools)) in [
            (vec![], (&[][..], &[][..], &[][..])),
            (vec![pool("tank", "1")], tank),
            // By the name it is imported under, only.
            (vec![dataset("now")], tank),
            (vec![dataset("tank")], (&[], &[], &[])),
            // By its device, or its name (that device holds no vdev).
            (vec![uuid("U-c")], (&["c"], &["idle"], &[])),
            (vec![dataset("idle")], (&["zd16"], &["idle"], &[])),
        ] {
            let view = setup(&lo);
            let out = Out::of(&l, &devs, &view);
            let names: Vec<&str> = out.labels.iter().map(|p| p.name.as_str()).collect();
            assert_eq!(out.devices, set(devices), "{lo:?}");
            assert_eq!(names, labels, "{lo:?}");
            assert_eq!(out.pools, set(pools), "{lo:?}");
        }
    }

    /// Pool `tank` on the disks a and b, and `bare` on nothing the dump knows.
    const ON_DISKS: &str = r#"
        "disks": [{"name": "a", "uuid": "P-a"}, {"name": "b", "uuid": "P-b"}],
        "zfs": {"pools_from_labels": [{"name": "tank", "member_devices": ["a", "b"]}, {"name": "bare"}]}"#;

    #[test]
    fn a_pool_goes_with_all_its_devices_or_by_a_name_that_is_its_own() {
        // autorewritten
        let labels_out = |l: &Value, lo: &[LeftOut]| {
            let labels = Out::of(l, &devices(l), &setup(lo)).labels.into_iter();
            labels.map(|p| p.name).collect::<Vec<_>>()
        };
        let on_disks = layout(ON_DISKS);
        assert_eq!(labels_out(&on_disks, &[part("P-a")]), [""; 0]);
        let both = [part("P-a"), part("P-b")];
        assert_eq!(labels_out(&on_disks, &both), ["tank"]);
        // Not one with a taken device, unless it is imported, nor a namesake
        // but by its GUID.
        let namesake = IDLE.replace("tank", "rpool");
        for (label, l, goes) in [
            (IDLE, dataset("tank"), true),
            (IDLE, dataset("other"), false),
            (&namesake, dataset("rpool"), false),
            (&namesake, pool("rpool", "7"), true),
            (TAKEN, dataset("tank"), false),
            (TAKEN, pool("tank", "7"), false),
            (TAKEN_IMPORTED, dataset("rpool"), true),
        ] {
            let out = labels_out(&labels(label), std::slice::from_ref(&l));
            assert_eq!(!out.is_empty(), goes, "{label} {l:?}");
        }
    }

    #[test]
    fn what_is_mounted_is_out_with_its_dataset_or_device() {
        // autorewritten
        let l = layout(POOLS);
        let mut devs = devices(&l);
        devs.push(fs("e", "ext4"));
        let lo = [
            pool("tank", "1"),
            dataset("other/x"),
            at("/opt", uuid("U-e")),
        ];
        let view = setup(&lo);
        let out = Out::of(&l, &devs, &view);
        // On ZFS the dataset counts, else the device.
        for (ds, is) in [
            ("now", true),
            ("now/a", true),
            ("nowhere", false),
            ("other/x/y", true),
            ("other", false),
        ] {
            assert_eq!(out.dataset(ds), is, "{ds}");
            assert_eq!(out.mount(Some("zfs"), Some(ds), Some("e")), is, "{ds}");
        }
        assert!(!out.mount(Some("zfs"), None, Some("e")));
        let on = |device: Option<&str>| {
            let is = out.mount(None, None, device);
            for fstype in ["ext4", "ZFS"] {
                assert_eq!(out.mount(Some(fstype), Some("now"), device), is, "{fstype}");
            }
            is
        };
        assert!(on(Some("e")) && on(Some("/dev/e")));
        assert!(!on(Some("a")) && !on(Some("none")) && !on(None));
        // The system's own mount points, but for one that setup saw.
        assert!(out.in_use("/home") && !out.in_use("/opt") && !out.in_use("/srv"));
    }

    #[test]
    fn a_mount_is_of_the_first_device_its_path_names() {
        let copy = |name: &str| with(fs(name, "ext4"), |d| d.links = list(&["/dev/l"]));
        let devs = [copy("a"), copy("b")];
        for (left, is) in [("U-a", true), ("U-b", false)] {
            let lo = [uuid(left)];
            let view = setup(&lo);
            let out = Out::of(&json("{}"), &devs, &view);
            assert_eq!(out.mount(None, None, Some("/dev/l")), is, "{left}");
        }
    }

    /// With the container it is open on, or the pool it is a volume of.
    #[test]
    fn what_is_open_on_a_left_out_device_is_gone_without_it() {
        // autorewritten
        let gone = |l: &Value, devs: &[Dev], lo: &[LeftOut]| {
            let view = setup(lo);
            let out = Out::of(l, devs, &view);
            let gone = devs.iter().filter(|d| out.gone(d));
            gone.map(|d| d.name.clone()).collect::<Vec<_>>()
        };
        let devs = [
            held(closed("a", "crypto_LUKS"), "dm-0"),
            on(fs("dm-0", "ext4"), &["a"]),
            on(fs("dm-1", "ext4"), &["b"]),
        ];
        assert_eq!(gone(&json("{}"), &devs, &[uuid("U-a")]), ["dm-0"]);
        let l = layout(POOLS);
        let mut devs = devices(&l);
        let tank = [pool("tank", "1")];
        assert_eq!(gone(&l, &devs, &tank), ["zd0", "zd0p1"]);
        // zd0 stays when c, in one group with it, does.
        devs[2].with = list(&["zd0"]);
        assert_eq!(gone(&l, &devs, &tank), ["zd0p1"]);
    }

    #[test]
    fn a_device_goes_by_its_name_its_path_and_its_links() {
        // autorewritten
        let d = Dev {
            path: Some("/dev/mapper/p".into()),
            links: list(&["/dev/l1", "/dev/l2"]),
            ..bare("dm-0")
        };
        for h in ["dm-0", "/dev/dm-0", "/dev/mapper/p", "/dev/l1", "/dev/l2"] {
            assert!(names(&d, h), "{h}");
        }
        for h in ["", "dm", "/dev/dm-01", "l1", "/dev/p", "/dev/dev/dm-0"] {
            assert!(!names(&d, h), "{h}");
        }
        assert!(same_uuid("aB-1", "Ab-1") && !same_uuid("a", "b") && !same_uuid("a", "a1"));
    }

    /// A device-mapper device with its /dev/mapper name: an LV that nothing
    /// mounts was said only as "dm-2" in BB5's QEMU proof (F7).
    #[test]
    fn a_device_is_shown_with_what_tells_it_apart() {
        // autorewritten
        let ext4 = || fs("a", "ext4");
        assert_eq!(shown(&ext4()), "a (ext4, UUID U-a)");
        let labelled = with(ext4(), |d| d.label = Some("my \"data\"".into()));
        assert_eq!(
            shown(&labelled),
            r#"a (ext4, UUID U-a, label "my \"data\"")"#
        );
        assert_eq!(shown(&bare("a")), "a (?)");
        assert_eq!(shown(&foreign("a")), "a (NTFS?, 1 GiB)");
        let both = with(ext4(), |d| d.unknown = Some("x".into()));
        assert_eq!(shown(&both), "a (ext4, UUID U-a)");
        let linked = |links: &[&str]| shown(&with(ext4(), |d| d.links = list(links)));
        let (dm, zvol) = ("/dev/mapper/vg-x", "/dev/zvol/z/v");
        let with_dm = "a (/dev/mapper/vg-x, ext4, UUID U-a)";
        assert_eq!(linked(&["/dev/vg/x", dm, zvol]), with_dm);
        assert_eq!(linked(&[zvol]), "a (/dev/zvol/z/v, ext4, UUID U-a)");
        assert_eq!(linked(&["/dev/disk/x"]), "a (ext4, UUID U-a)");
    }

    #[test]
    fn a_copy_is_no_other_device_of_a_file_system() {
        // autorewritten
        let is = |a: fn(&mut Dev), b: fn(&mut Dev)| {
            same_fs_other_device(&with(btrfs("a", "1"), a), &with(btrfs("b", "2"), b))
        };
        let as_it_is = |_: &mut Dev| ();
        assert!(is(as_it_is, as_it_is));
        assert!(is(as_it_is, |b| b.uuid = Some("B-1".into())));
        // Case is no matter in a UUID, but is in what tells two devices apart.
        assert!(is(
            |a| a.member = Some("x".into()),
            |b| b.member = Some("X".into())
        ));
        for (what, change) in [
            ("a copy", (|b| b.member = Some("1".into())) as fn(&mut Dev)),
            ("no identity", |b| b.member = None),
            ("itself", |b| b.name = "a".into()),
            ("another", |b| b.uuid = Some("b-2".into())),
            ("no UUID", |b| b.uuid = None),
            ("another type", |b| b.fstype = Some("bcachefs".into())),
        ] {
            assert!(!is(as_it_is, change), "{what}");
        }
        // The first's number of devices counts.
        assert!(!is(|a| a.members = Some(1), as_it_is));
        assert!(!is(|a| a.members = None, as_it_is));
        assert!(is(as_it_is, |b| b.members = None));
        // Only two types have several.
        let bcachefs = |d: &mut Dev| d.fstype = Some("bcachefs".into());
        let ext4 = |d: &mut Dev| d.fstype = Some("ext4".into());
        assert!(is(bcachefs, bcachefs) && !is(ext4, ext4));
    }

    #[test]
    fn a_seed_is_a_device_of_what_is_built_on_it() {
        let seed = with(fs("a", "btrfs"), |d| d.seed_of = list(&["x", "u-B"]));
        assert!(device_of(&seed, &fs("b", "btrfs")));
        assert!(!device_of(&fs("b", "btrfs"), &seed));
        assert!(!device_of(&seed, &fs("b", "ext4")));
        assert!(!device_of(&seed, &fs("c", "btrfs")));
        assert!(device_of(&btrfs("a", "1"), &btrfs("b", "2")));
    }

    #[test]
    fn a_device_is_left_out_by_its_own_uuid_or_partition() {
        // autorewritten
        let ext4 = |name: &str, uuid: Option<&str>, partuuid: Option<&str>| Dev {
            uuid: uuid.map(str::to_string),
            partuuid: partuuid.map(str::to_string),
            ..fs(name, "ext4")
        };
        let way =
            |d: Dev, others: &[Dev]| way_out(&d, &[std::slice::from_ref(&d), others].concat());
        let no_name = || Err("it has no UUID or PARTUUID of its own".to_string());
        let a = || ext4("a", Some("U-a"), Some("P-a"));
        assert_eq!(way(a(), &[]), Ok(uuid("U-a")));
        // Another device has its UUID (a copy), its PARTUUID, or both.
        let copy = ext4("b", Some("u-A"), None);
        assert_eq!(way(a(), &[copy]), Ok(part_with("P-a", "ext4 U-a")));
        let partition = ext4("b", None, Some("p-A"));
        assert_eq!(way(a(), &[partition]), Ok(uuid("U-a")));
        let both = ext4("b", Some("U-a"), Some("p-A"));
        assert_eq!(way(a(), &[both]), no_name());
        // It has no UUID, nothing on it, or no name.
        let no_uuid = ext4("a", None, Some("P-a"));
        assert_eq!(way(no_uuid, &[]), Ok(part_with("P-a", "ext4")));
        assert_eq!(way(bare("a"), &[]), Ok(part("P-a")));
        assert_eq!(way(ext4("a", None, None), &[]), no_name());
        // Its PARTUUID on another device of its file system doesn't do either.
        let copy = btrfs("b", "1");
        let other = with(btrfs("c", "2"), |d| d.partuuid = Some("P-a".into()));
        assert_eq!(way(btrfs("a", "1"), &[copy, other]), no_name());
    }

    #[test]
    fn a_left_out_device_is_recorded_with_its_path() {
        let path = |fstab: Option<&str>, mounts: &[&str]| {
            let d = mounted(fs("a", "ext4"), mounts);
            let d = with(d, |d| d.fstab = fstab.map(str::to_string));
            way_out(&d, std::slice::from_ref(&d)).unwrap().path
        };
        assert_eq!(path(Some("/f"), &["/m"]), Some("/f".into()));
        assert_eq!(path(None, &["/m", "/n"]), Some("/m".into()));
        assert_eq!(path(None, &[]), None);
    }

    #[test]
    fn a_needed_device_can_not_be_left_out() {
        // autorewritten
        let first = |devs: &[Dev]| way_out(&devs[0], devs);
        let needed = needed_for(fs("a", "ext4"), "why");
        assert_eq!(first(&[needed]), Err("why".into()));
        // Nor another device of a file system that is needed; a copy can.
        let other = needed_for(btrfs("b", "2"), "why b");
        let devs = [btrfs("a", "1"), other.clone()];
        assert_eq!(first(&devs), Err("why b".into()));
        let copy = [btrfs("a", "2"), other];
        assert_eq!(first(&copy), Ok(part_with("P-a", "btrfs b-1")));
        // Nor the seed of a btrfs that is needed, but that without its seed.
        let seed = with(fs("a", "btrfs"), |d| d.seed_of = list(&["U-b"]));
        let built = fs("b", "btrfs");
        let devs = [seed.clone(), needed_for(built.clone(), "why b")];
        assert_eq!(first(&devs), Err("why b".into()));
        let devs = [built, needed_for(seed, "why a")];
        assert_eq!(first(&devs), Ok(uuid("U-b")));
    }

    #[test]
    fn one_uuid_names_all_that_goes_with_a_device() {
        // autorewritten
        let same = |d: Dev| with(d, |d| d.uuid = Some("r-1".into()));
        let member = |name: &str| same(closed(name, "linux_raid_member"));
        let by_uuid = |i: usize, devs: &[Dev]| {
            let id = devs[i].uuid.as_ref().unwrap();
            way_out(&devs[i], devs) == Ok(uuid(id))
        };
        assert!(by_uuid(0, &[btrfs("a", "1"), btrfs("b", "2")]));
        // The members of an array, but for those of one that runs.
        assert!(by_uuid(0, &[member("a"), member("b")]));
        assert!(!by_uuid(0, &[member("a"), held(member("b"), "md0")]));
        let copies = [same(fs("a", "ext4")), member("b")];
        assert!(!by_uuid(0, &copies) && !by_uuid(1, &copies));
        // What firmware RAID and its disks have in common.
        let mut devs = raid(bare("p1"), bare("p2"));
        for d in &mut devs[..3] {
            d.uuid = Some("r-1".into());
        }
        assert!(by_uuid(0, &devs) && by_uuid(2, &devs));
        let with_p1 = with(devs.clone(), |l| l[3].uuid = Some("r-1".into()));
        assert!(!by_uuid(0, &with_p1) && !by_uuid(3, &with_p1));
        devs[2].firmware = false;
        assert!(!by_uuid(0, &devs));
        // RAID on one disk is RAID too.
        let array = with(on(bare("md1"), &["a"]), |d| d.firmware = true);
        assert!(by_uuid(0, &[same(bare("a")), same(array)]));
    }

    // ---- Group 4: the file systems and containers ----

    #[test]
    fn an_unmounted_file_system_is_refused() {
        // autorewritten
        let no_name = with(nameless("b"), |d| {
            d.fstype = Some("xfs".into());
            d.usage = Some("filesystem".into());
        });
        let (said, r) = files_judged(&[fs("a", "ext4"), no_name], &[], &[]);
        assert_eq!(said, [""; 0]);
        assert_eq!(
            texts(&r, "uncovered"),
            [
                "a (ext4, UUID U-a) is on a recorded disk and nothing mounts it, so it wouldn't be in the backup and a restore would make it empty: mount it (in fstab, so the restored system mounts it too), or leave it out with setup",
                "b (xfs) is on a recorded disk and nothing mounts it, so it wouldn't be in the backup and a restore would make it empty: mount it (in fstab, so the restored system mounts it too); setup can't leave it out: it has no UUID or PARTUUID of its own",
            ]
        );
        assert_eq!(offered(&r), [uuid("U-a")]);
    }

    #[test]
    fn a_file_system_in_use_is_covered() {
        // autorewritten
        let covers =
            |devs: &[Dev], entries: &[Entry]| files_judged(devs, entries, &[]) == nothing();
        let a = [fs("a", "ext4")];
        assert!(covers(&[mounted(fs("a", "ext4"), &["/"])], &[]));
        // By an entry read through a hint, of its path or its name; no other.
        assert!(covers(&a, &[hinted("/dev/a")]));
        assert!(!covers(&a, &[hinted("/dev/b")]));
        let by_name = with(hinted("/dev/other"), |e| e.device = Some("a".into()));
        assert!(covers(&a, &[by_name]));
        assert!(!covers(&a, &[entry("/x", Some("a"))]));
        let no_hint = with(entry("/x", None), |e| {
            e.origin = Origin::Unmounted(hint("/dev/a"));
        });
        assert!(!covers(&a, &[no_hint]));
        // By another device of it, or as the seed of one; not by a copy.
        let live = |member: &str| mounted(btrfs("b", member), &["/"]);
        let seed = with(fs("s", "btrfs"), |d| d.seed_of = list(&["b-1"]));
        assert!(covers(&[btrfs("a", "1"), seed, live("2")], &[]));
        assert!(!covers(&[btrfs("a", "1"), live("1")], &[]));
        let two = [btrfs("a", "1"), btrfs("b", "2")];
        assert!(covers(&two, &[hinted("/dev/b")]));
        assert!(!covers(&two, &[]));
        // A ZFS vdev and swap aren't judged as file systems.
        assert!(covers(&[fs("a", "zfs_member"), closed("b", "swap")], &[]));
    }

    #[test]
    fn a_left_out_file_system_is_said_with_what_names_it() {
        // autorewritten
        let devs = [
            fs("a", "ext4"),
            fs("b", "ext4"),
            held(closed("c", "crypto_LUKS"), "dm-0"),
            on(fs("dm-0", "xfs"), &["c"]),
            with(on(fs("dm-1", "xfs"), &["c"]), |d| d.partuuid = None),
        ];
        let lo = [uuid("u-A"), part_with("P-b", "ext4 U-b"), uuid("U-c")];
        let (said, r) = files_judged(&devs, &[], &lo);
        assert_eq!(
            said,
            [
                "a (ext4, UUID U-a): left out by setup (UUID U-a): a restore brings it back empty",
                "b (ext4, UUID U-b): left out by setup (PARTUUID P-b): a restore brings it back empty",
                "dm-0 (xfs, UUID U-dm-0): left out by setup (with what it is in): a restore brings it back empty",
                "dm-1 (xfs, UUID U-dm-1): left out by setup (with what it is in): a restore brings it back empty",
            ]
        );
        assert_eq!(r, Refusals::default());
        // Another device of a mounted one has no line: `plan` says that one.
        let two = [btrfs("a", "1"), mounted(btrfs("b", "2"), &["/"])];
        assert_eq!(files_judged(&two, &[], &[uuid("b-1")]), nothing());
    }

    /// By its name, and as a file system before it is a container.
    #[test]
    fn a_device_is_judged_once() {
        // autorewritten
        let luks = || closed("b", "crypto_LUKS");
        let devs = [
            fs("a", "ext4"),
            fs("a", "xfs"),
            luks(),
            luks(),
            fs("c", "bcache"),
        ];
        let (said, r) = files_judged(&devs, &[], &[]);
        assert_eq!(said, [""; 0]);
        assert_eq!(refused(&r), ["a", "c", "LUKS"]);
        assert!(r.list[0].1.starts_with("a (ext4"));
    }

    #[test]
    fn a_mount_under_another_file_systems_is_refused() {
        // autorewritten
        let a = [mounted(fs("a", "ext4"), &["/data"])];
        let top = [entry("/data", Some("b"))];
        let (said, r) = files_judged(&a, &top, &[]);
        assert_eq!(said, [""; 0]);
        assert_eq!(
            texts(&r, "uncovered"),
            [
                "a (ext4, UUID U-a) is mounted at /data, under another file system mounted there, so its files aren't in the backup and a restore would make it empty: unmount the one on top or mount it elsewhere, or leave it out with setup"
            ]
        );
        assert_eq!(offered(&r), [at("/data", uuid("U-a"))]);
        // One that is left out is no matter: `plan` says it.
        assert_eq!(files_judged(&a, &top, &[uuid("U-a")]), nothing());
    }

    /// Device a, of a btrfs, is mounted; a mount above hides what it has at
    /// /h. The btrfs's other device a2, and b, have entries.
    #[test]
    fn a_mounted_file_system_is_hidden_where_every_mount_of_it_is() {
        // autorewritten
        let hidden = |mounts: &[&str], entries: &[Entry]| {
            let a = mounted(btrfs("a", "1"), mounts);
            let a = with(a, |d| d.hidden = list(&["/h"]));
            // Of two devices with one name, the first counts.
            let live = |d: Dev| mounted(d, &["/run/alias"]);
            let (b, a2) = (live(fs("b", "ext4")), live(btrfs("a2", "2")));
            let devs = [a, b, a2, live(fs("a2", "ext4"))];
            let (_, r) = files_judged(&devs, entries, &[]);
            let path = texts(&r, "uncovered").into_iter().find_map(|t| {
                let at = t.strip_prefix("a (btrfs, UUID b-1) is mounted at ")?;
                Some(at.split_once(", under another")?.0.to_string())
            });
            or_dash(path)
        };
        let of = |path: &str, device: &str| entry(path, Some(device));
        // Another file system is there, or one with no device.
        assert_eq!(hidden(&["/d"], &[of("/d", "b")]), "/d");
        assert_eq!(hidden(&["/d"], &[entry("/d", None)]), "/d");
        // It is itself, there or elsewhere, or its other device.
        assert_eq!(hidden(&["/d"], &[of("/d", "a")]), "-");
        assert_eq!(hidden(&["/d"], &[of("/d", "b"), of("/e", "a")]), "-");
        assert_eq!(hidden(&["/d"], &[of("/d", "b"), of("/", "a")]), "-");
        assert_eq!(hidden(&["/d"], &[of("/d", "a2")]), "-");
        assert_eq!(hidden(&["/d"], &[of("/d", "a2"), of("/d", "b")]), "-");
        // Nothing is, at one mount or all; the first of several is said.
        assert_eq!(hidden(&["/d"], &[]), "-");
        assert_eq!(hidden(&["/d", "/e"], &[of("/d", "b")]), "-");
        let both = [of("/e", "b"), of("/d", "b")];
        assert_eq!(hidden(&["/d", "/e"], &both), "/d");
        assert_eq!(hidden(&[], &both), "-");
        // The dump has no source for it: a mount above, or not UTF-8.
        assert_eq!(hidden(&["/h", "/d"], &both), "/h");
        assert_eq!(hidden(&[BAD], &[]), BAD);
        assert_eq!(hidden(&["/d", BAD], &both), "/d");
        // A live entry is where the system has it, not where the tree has.
        assert_eq!(hidden(&["/d"], &[from("/d", of("/t", "b"))]), "/d");
        assert_eq!(hidden(&["/d"], &[from("/t", of("/d", "b"))]), "-");
        let unmounted = with(of("/d", "b"), |e| e.origin = Origin::Unmounted(hint("z")));
        assert_eq!(hidden(&["/d"], &[unmounted]), "/d");
    }

    #[test]
    fn a_copy_of_the_file_system_on_top_is_hidden() {
        // autorewritten
        let judged = |member: &str| {
            let both = [btrfs("a", "1"), btrfs("b", member)];
            let both = both.map(|d| mounted(d, &["/d"]));
            files_judged(&both, &[entry("/d", Some("b"))], &[]).1
        };
        assert_eq!(judged("2"), Refusals::default());
        assert_eq!(refused(&judged("1")), ["a"]);
        // The other device on top counts though the dump has it not mounted.
        let other = [mounted(btrfs("a", "1"), &["/d"]), btrfs("b", "2")];
        let top = [entry("/d", Some("b"))];
        assert_eq!(files_judged(&other, &top, &[]), nothing());
    }

    #[test]
    fn closed_containers_are_refused() {
        // autorewritten
        for (ty, what) in [
            ("crypto_LUKS", "LUKS container"),
            ("linux_raid_member", "md RAID member"),
            ("LVM2_member", "LVM physical volume"),
            ("geli", "GELI container"),
            ("DM_verity_hash", "dm-verity hash tree"),
            ("bcache", "bcache device"),
        ] {
            let judged = |d: Dev, entries: &[Entry]| files_judged(&[d], entries, &[]);
            let closed = || closed("a", ty);
            let (said, r) = judged(closed(), &[]);
            assert_eq!(said, [""; 0]);
            assert_eq!(
                texts(&r, "uncovered"),
                [format!(
                    "{what} a ({ty}, UUID U-a) isn't open, so nothing in it is in the backup and a restore would make it empty: open it (and mount what is in it) before the run, or leave it out with setup"
                )]
            );
            assert_eq!(judged(held(closed(), "dm-0"), &[]), nothing());
            let empty = with(closed(), |d| d.empty_pv = true);
            assert_eq!(judged(empty, &[]), nothing());
            assert_eq!(judged(closed(), &[hinted("a")]), nothing());
        }
    }

    #[test]
    fn a_left_out_container_is_said_even_when_empty() {
        let empty = with(closed("a", "LVM2_member"), |d| d.empty_pv = true);
        let line = "a (LVM2_member, UUID U-a): left out by setup (UUID U-a): a restore brings it back empty";
        let (said, r) = files_judged(&[empty], &[], &[uuid("U-a")]);
        assert_eq!(said, [line]);
        assert_eq!(r, Refusals::default());
    }

    #[test]
    fn the_disks_of_left_out_firmware_raid_are_said_after_the_file_systems() {
        // autorewritten
        let mut devs = raid(fs("p1", "ext4"), bare("p2"));
        devs[0] = closed("a", "linux_raid_member");
        devs.insert(0, closed("c", "crypto_LUKS"));
        let (said, r) = files_judged(&devs, &[], &[uuid("U-p1"), uuid("U-c")]);
        assert_eq!(r, Refusals::default());
        assert_eq!(
            said,
            [
                "p1 (ext4, UUID U-p1): left out by setup (UUID U-p1): a restore brings it back empty",
                "a: left out by setup with the firmware RAID it is in, which bko-holt load can't make: a restore brings it back empty",
                "b: left out by setup with the firmware RAID it is in, which bko-holt load can't make: a restore brings it back empty",
                "c (crypto_LUKS, UUID U-c): left out by setup (UUID U-c): a restore brings it back empty",
            ]
        );
        // Nothing is said of them when it isn't left out.
        let raid = raid(bare("p1"), bare("p2"));
        assert_eq!(files_judged(&raid, &[], &[]), nothing());
    }

    #[test]
    fn what_is_not_recognised_is_refused_or_said() {
        // autorewritten
        let blank = |name: &str| with(foreign(name), |d| d.blank = true);
        let devs = [
            foreign("a"),
            blank("b"),
            nameless("c"),
            with(nameless("d"), |d| d.disk = true),
            blank("e"),
            needed_for(nameless("f"), "why"),
            // Recognised, or in use.
            fs("g", "ext4"),
            mounted(foreign("h"), &["/h"]),
            held(foreign("i"), "dm-0"),
            foreign("j"),
        ];
        let (entries, lo) = ([hinted("/dev/j")], [part("P-e")]);
        let (said, r) = judged(|said, r| unrecognised(&devs, &entries, &setup(&lo), said, r));
        assert_eq!(
            said,
            [
                "b (NTFS?, 1 GiB): its first 4 MiB are all zeros, so it holds nothing: not in the backup",
                "c (NTFS?, 1 GiB): nothing bko-holt recognises is on it and nothing mounts it: not in the backup, and a restore makes it empty",
                "d (NTFS?, 1 GiB): nothing bko-holt recognises is on it and nothing mounts it: not in the backup",
                "e (NTFS?, 1 GiB): left out by setup (PARTUUID P-e): a restore brings it back empty",
            ]
        );
        assert_eq!(
            texts(&r, "uncovered"),
            [
                "a (NTFS?, 1 GiB) holds nothing bko-holt recognises and nothing mounts it, so what may be on it wouldn't be in the backup and a restore would make it empty: leave it out with setup (PARTUUID P-a)",
                "f (NTFS?, 1 GiB) holds nothing bko-holt recognises and nothing mounts it, so what may be on it wouldn't be in the backup and a restore would make it empty: setup can't leave it out: why",
            ]
        );
        assert_eq!(offered(&r), [part("P-a")]);
        // Two with one PARTUUID have no name of their own either.
        let copy = |name: &str| with(foreign(name), |d| d.partuuid = Some("P".into()));
        let copies = [copy("a"), copy("b")];
        let (said, r) = judged(|said, r| unrecognised(&copies, &[], &setup(&[]), said, r));
        assert_eq!((said.len(), r), (2, Refusals::default()));
    }

    #[test]
    fn unnamed_is_what_can_only_be_said() {
        // autorewritten
        let is = |change: fn(&mut Dev)| {
            let d = with(nameless("a"), change);
            unnamed(&d, std::slice::from_ref(&d))
        };
        assert!(is(|_| ()));
        for change in [
            (|d| d.partuuid = Some("P".into())) as fn(&mut Dev),
            |d| d.holders = list(&["dm-0"]),
            |d| d.needed = Some("x".into()),
            |d| d.mounted = true,
            |d| d.blank = true,
            |d| d.unknown = None,
        ] {
            assert!(!is(change), "{:?}", with(nameless("a"), change));
        }
    }

    // ---- Group 5: the pools, the mount points, the subvolumes, the target ----

    /// What `pools` makes of layout L.
    fn pools_judged(l: &Value, lo: &[LeftOut]) -> (Vec<String>, Refusals) {
        judged(|said, r| pools(l, &devices(l), &setup(lo), said, r))
    }

    fn pool_left_out(what: &str) -> String {
        format!("ZFS pool {what}: left out by setup: a restore doesn't bring it back")
    }

    #[test]
    fn a_pool_that_is_not_imported_is_refused_or_left_out() {
        // autorewritten
        // By its GUID; by its name when its label has none.
        let no_guid = IDLE.replace(r#""7""#, r#""""#);
        for (label, l) in [(IDLE, pool("tank", "7")), (&no_guid, dataset("tank"))] {
            let (said, r) = pools_judged(&labels(label), &[]);
            assert_eq!(said, [""; 0]);
            assert_eq!(
                texts(&r, "uncovered"),
                [
                    "ZFS pool tank (on a1, a2) isn't imported, so nothing in it is in the backup and a restore wouldn't bring it back: import it (and mount what is in it) before the run, or leave it out with setup"
                ]
            );
            assert_eq!(offered(&r), [l]);
        }
        for l in [pool("x", "7"), dataset("tank")] {
            let (said, r) = pools_judged(&labels(IDLE), &[l]);
            assert_eq!(said, [pool_left_out("tank (on a1, a2)")]);
            assert_eq!(r, Refusals::default());
        }
    }

    #[test]
    fn a_pool_on_left_out_devices_goes_with_them() {
        let l = layout(ON_DISKS);
        let (said, r) = pools_judged(&l, &[part("P-a"), part("P-b")]);
        assert_eq!(said, [pool_left_out("tank (on a, b)")]);
        assert_eq!(offered(&r), [dataset("bare")]);
        assert!(r.list[0].1.starts_with("ZFS pool bare (on ) isn't"));
        let (said, r) = pools_judged(&l, &[part("P-a")]);
        assert_eq!((said.len(), r.list.len()), (0, 2));
    }

    #[test]
    fn an_imported_pool_or_a_namesake_is_fine_unless_named() {
        // autorewritten
        for (guid, on) in [("1", "a1"), ("9", "a2")] {
            let l = labels(&format!(
                r#"{{"name": "rpool", "pool_guid": "{guid}", "member_devices": ["{on}"]}}"#
            ));
            assert_eq!(pools_judged(&l, &[]), nothing());
            assert_eq!(pools_judged(&l, &[dataset("rpool")]), nothing());
            let (said, r) = pools_judged(&l, &[pool("rpool", guid)]);
            assert_eq!(said, [pool_left_out(&format!("rpool (on {on})"))]);
            assert_eq!(r, Refusals::default());
        }
    }

    #[test]
    fn a_pool_that_fstab_has_at_a_system_path_can_not_be_left_out() {
        // autorewritten
        for (lines, path) in cases(
            r#"
            {"type": "zfs", "spec": "tank/usr", "file": "/usr"} => /usr
            {"type": "zfs", "spec": "tank", "file": "/srv"}, {"type": "zfs", "spec": "tank", "file": "/boot"} => /boot
            {"type": "zfs", "spec": "tank", "file": "/var"}, {"type": "zfs", "spec": "tank", "file": "/usr"} => /var
            {"type": "zfs", "spec": "tank2/usr", "file": "/usr"} => -
            {"type": "ext4", "spec": "tank/usr", "file": "/usr"} => -
            {"type": "zfs", "spec": "tank/usr"}, {"type": "zfs", "file": "/usr"} => -
            "#,
        ) {
            let mut l = labels(IDLE);
            let fstab = json(&format!("[{lines}]"));
            l.at_mut(&["storage"]).unwrap().put("fstab", fstab);
            let (_, r) = pools_judged(&l, &[]);
            let end = match path {
                "-" => OR_LEAVE_OUT.to_string(),
                path => format!("; setup can't leave it out: the system has it at {path}"),
            };
            let end = format!(" before the run{end}");
            assert!(r.list[0].1.ends_with(&end), "{lines}: {:?}", r.list);
            assert_eq!(r.items.is_empty(), path != "-", "{lines}");
        }
    }

    #[test]
    fn a_pool_with_a_taken_device_can_not_be_left_out() {
        // autorewritten
        let l = labels(&format!("{TAKEN}, {TAKEN_SPARE}"));
        let lines = labels_taken(&l).into_iter().map(|t| {
            let t = t.unwrap();
            assert_eq!(t.dev, "both");
            format!(
                "{}, so a restore would be refused: {}; setup can't leave it out: what both holds now would go with it",
                t.why, t.todo
            )
        });
        let lines: Vec<String> = lines.collect();
        for lo in [vec![], vec![pool("tank", "7")]] {
            let (said, r) = pools_judged(&l, &lo);
            assert_eq!(said, [""; 0]);
            assert_eq!(texts(&r, "uncovered"), lines);
            assert_eq!(r.items, []);
        }
    }

    /// (`filesystems` refuses an array that doesn't run.)
    #[test]
    fn a_taken_device_that_is_left_out_or_of_a_stopped_array_does_not_count() {
        // autorewritten
        let l = labels(TAKEN);
        let is_taken = |both: Dev, lo: &[LeftOut]| {
            let devs = [bare("a1"), both];
            let (_, r) = judged(|said, r| pools(&l, &devs, &setup(lo), said, r));
            r.list[0].1.contains("so a restore would be refused")
        };
        let member = || closed("both", "linux_raid_member");
        assert!(is_taken(fs("both", "ext4"), &[]));
        assert!(is_taken(held(member(), "md0"), &[]));
        assert!(!is_taken(member(), &[]));
        assert!(!is_taken(fs("both", "ext4"), &[uuid("U-both")]));
    }

    #[test]
    fn a_mount_point_that_is_not_utf8_is_refused() {
        // autorewritten
        let entries = [
            entry("/", Some("c")),
            // Both are: the tree's is said.
            from("/x\u{fffd}", entry(BAD, Some("a"))),
            from(BAD, entry("/ok", Some("b"))),
            with(hinted("x"), |e| e.path = BAD.into()),
        ];
        // Of two devices with one name, the first counts.
        let twin = with(fs("a", "ext4"), |d| d.uuid = Some("U-2".into()));
        let devs = [fs("a", "ext4"), fs("b", "ext4"), fs("c", "ext4"), twin];
        let (_, r) = judged(|_, r| named(&entries, &devs, r));
        let line = |source: &str, end: &str| {
            format!(
                "{source} (ext4): its mount point {BAD} isn't UTF-8, which the layout can't name, so a restore would put its files elsewhere: mount it at another path{end}"
            )
        };
        let no_device = "; setup can't leave it out: it has no UUID or PARTUUID of its own";
        assert_eq!(
            texts(&r, "uncovered"),
            [
                line("/dev/a", OR_LEAVE_OUT),
                line("/dev/b", OR_LEAVE_OUT),
                line("/dev/x", no_device),
            ]
        );
        assert_eq!(offered(&r), [uuid("U-a"), uuid("U-b")]);
    }

    #[test]
    fn what_is_in_the_backup_elsewhere_can_not_be_left_out() {
        // autorewritten
        let end = |devs: &[Dev], also: &[Entry]| {
            let entries = [&[entry(BAD, Some("a"))], also].concat();
            let (_, r) = judged(|_, r| named(&entries, devs, r));
            let (_, end) = r.list[0].1.split_once("another path").unwrap();
            end.to_string()
        };
        let no = "; setup can't leave it out: it is in the backup at /srv too";
        let of = |path: &str, device: &str| entry(path, Some(device));
        let two = [btrfs("a", "1"), btrfs("b", "2")];
        assert_eq!(end(&two, &[of("/srv", "a")]), no);
        // The first of several is said.
        assert_eq!(end(&two, &[of("/srv", "b"), of("/opt", "a")]), no);
        assert_eq!(end(&two, &[of("/srv", "c")]), OR_LEAVE_OUT);
        let apart = [fs("a", "ext4"), fs("b", "ext4")];
        assert_eq!(end(&apart, &[of("/srv", "b")]), OR_LEAVE_OUT);
        // Another path that can't be named doesn't save it.
        assert_eq!(end(&two, &[of("/x\u{fffd}", "a")]), OR_LEAVE_OUT);
    }

    /// With what is under it, unless that is in the backup.
    #[test]
    fn a_dataset_at_a_path_that_is_not_utf8_goes_by_name() {
        // autorewritten
        let ways = |below: Entry| {
            let entries = [zfs_entry(BAD, "z/a"), below];
            offered(&judged(|_, r| named(&entries, &[], r)).1)
        };
        let both = [dataset("z/a"), dataset("z/a/b")];
        assert_eq!(ways(zfs_entry("/caf\u{fffd}/b", "z/a/b")), both);
        assert_eq!(ways(zfs_entry("/srv", "z/a/b")), []);
        assert_eq!(ways(zfs_entry("/srv", "z/ab")), [dataset("z/a")]);
        // Where the tree has it says whether it is the system's.
        let home = [from(BAD, zfs_entry("/home", "z/a"))];
        assert_eq!(offered(&judged(|_, r| named(&home, &[], r)).1), []);
    }

    fn subvolumes_judged(l: &Value, lo: &[LeftOut]) -> (Vec<String>, Refusals) {
        judged(|said, r| subvolumes(l, &setup(lo), said, r))
    }

    /// The refusals for a btrfs `b` with subvolumes LIST.
    fn subvolumes_refused(list: &str) -> Vec<String> {
        let btrfs = format!(r#""btrfs": [{{"uuid": "b", "subvolumes": [{list}]}}]"#);
        let (said, r) = subvolumes_judged(&layout(&btrfs), &[]);
        assert_eq!((said, &r.items[..]), (vec![], &[][..]));
        let texts = texts(&r, "uncovered_subvol").into_iter();
        texts.map(str::to_string).collect()
    }

    #[test]
    fn a_subvolume_that_no_mount_reaches_is_refused() {
        // autorewritten
        let line = |which: &str| {
            format!(
                "btrfs b: subvolume {which} is mounted nowhere and under no subvolume that is, so it wouldn't be in the backup and a restore would make it empty: mount it (in fstab, so the restored system mounts it too), or delete it if it isn't needed"
            )
        };
        let refused = subvolumes_refused(
            r#"{"path": "<FS_TREE>/@", "id": 256, "properties": {}},
               {"path": "<FS_TREE>/@data", "id": 257, "properties": null},
               {"path": "/x/y/"}"#,
        );
        assert_eq!(refused, [line("@data (ID 257)"), line("x/y")]);
    }

    #[test]
    fn some_subvolumes_are_not_judged() {
        // autorewritten
        for (path, judged) in [
            ("<FS_TREE>/x", true),
            ("<FS_TREE>", true),
            ("<FS_TREE>/", false),
            ("", false),
            // One that holds one that is mounted, not one beside it.
            ("box", false),
            ("bo", true),
            ("box/home/in", true),
            ("timeshift-btrfs/snapshots/2026/@", false),
            ("timeshift-btrfs/snapshots/2026/@home", false),
            ("timeshift-btrfs/snapshots/2026/home", true),
            ("timeshift-btrfs/snapshots//@", true),
            ("timeshift-btrfs/snapshots/2026/@/x", true),
            ("timeshift-btrfs/snapshots/@", true),
            ("a/timeshift-btrfs/snapshots/2026/@", true),
            (".bko-backup-snap", false),
            (".bko-backup-snap/2026/256", false),
            (".bko-backup-snapshot", true),
            ("a/.bko-backup-snap", true),
        ] {
            let refused = subvolumes_refused(&format!(
                r#"{{"path": "{path}"}}, {{"path": "<FS_TREE>/box/home", "properties": {{}}}}"#
            ));
            assert_eq!(!refused.is_empty(), judged, "{path}");
        }
        assert_eq!(subvolumes_refused("{}"), [""; 0]);
        // One that holds one that isn't mounted either.
        let both = subvolumes_refused(r#"{"path": "a"}, {"path": "a/b"}"#);
        assert_eq!(both.len(), 2);
    }

    #[test]
    fn a_left_out_btrfs_has_no_subvolumes_to_judge() {
        // autorewritten
        let l = layout(
            r#""disks": [{"name": "a", "uuid": "P-a"}, {"name": "b", "uuid": "P-b"}],
               "btrfs": [{"uuid": "b-1", "subvolumes": [{"path": "one"}]},
                         {"uuid": "b-2", "devices": ["a"], "subvolumes": [{"path": "two"}]},
                         {"uuid": "b-3", "devices": ["a", "b"], "subvolumes": [{"path": "three"}]},
                         {"devices": [], "subvolumes": [{"path": "four"}]}]"#,
        );
        let refused = |lo: &[LeftOut]| {
            let (_, r) = subvolumes_judged(&l, lo);
            let texts = texts(&r, "uncovered_subvol").into_iter();
            let starts = texts.map(|t| t.split_once(" is mounted nowhere").unwrap().0.to_string());
            starts.collect::<Vec<_>>()
        };
        let all = [
            "btrfs b-1: subvolume one",
            "btrfs b-2: subvolume two",
            "btrfs b-3: subvolume three",
            "btrfs ?: subvolume four",
        ];
        assert_eq!(refused(&[]), all);
        assert_eq!(refused(&[uuid("B-1")]), all[1..]);
        assert_eq!(refused(&[part("P-a")]), [all[0], all[2], all[3]]);
        assert_eq!(refused(&[part("P-a"), part("P-b")]), [all[0], all[3]]);
    }

    #[test]
    fn a_mounted_btrfs_with_no_list_of_subvolumes_is_said() {
        // autorewritten
        let l = layout(
            r#""btrfs": [{"uuid": "b-1", "mounted": true, "subvolumes": null}, {"uuid": "b-2", "mounted": false},
                         {"uuid": "b-3"}, {"uuid": "b-4", "mounted": true, "subvolumes": []}]"#,
        );
        let (said, r) = subvolumes_judged(&l, &[]);
        assert_eq!(
            said,
            [
                "btrfs b-1: its subvolumes couldn't be listed, so one that is mounted nowhere is in no backup and can't be named"
            ]
        );
        assert_eq!(r, Refusals::default());
    }

    #[test]
    fn the_target_is_on_no_recorded_disk() {
        // autorewritten
        let copy = with(fs("b", "ext4"), |d| d.uuid = Some("U-a".into()));
        let devs = [bare("x"), fs("a", "ext4"), copy];
        let refused = |target_uuid: Option<&str>| {
            let setup = Setup {
                left_out: &[],
                target_uuid,
            };
            judged(|_, r| target(&devs, &setup, r)).1
        };
        assert_eq!(
            texts(&refused(Some("u-A")), "target_recorded"),
            [
                "the backup drive's file system (UUID u-A) is a, on a recorded disk: it would be in its own backup"
            ]
        );
        assert_eq!(refused(Some("U-b")), Refusals::default());
        assert_eq!(refused(None), Refusals::default());
    }

    // ---- Group 6: the ZFS datasets ----

    /// A dataset with its key loaded, not mounted, and no files.
    fn ds(name: &str, mountpoint: &str, canmount: &str) -> Dataset {
        Dataset {
            name: name.into(),
            mountpoint: mountpoint.into(),
            canmount: canmount.into(),
            mounted: false,
            locked: false,
            files: false,
        }
    }

    fn live(d: Dataset) -> Dataset {
        Dataset { mounted: true, ..d }
    }

    fn locked(d: Dataset) -> Dataset {
        Dataset { locked: true, ..d }
    }

    fn files(d: Dataset) -> Dataset {
        Dataset { files: true, ..d }
    }

    /// A layout of pool `z` with DATASETS, and backup sources SOURCES.
    fn with_datasets(datasets: &str, sources: &str) -> Value {
        layout(&format!(
            r#""backup_sources": [{sources}],
               "zfs": {{"pools_from_labels": [{{"name": "z"}}], "tools": {{"imported_pools": [{{"name": "z"}}], "datasets": [{datasets}]}}}}"#
        ))
    }

    #[test]
    fn datasets_are_read_with_their_defaults() {
        // autorewritten
        let l = with_datasets(
            r#"{"name": "z/a", "type": "filesystem", "mountpoint": "/a", "canmount": "noauto", "mounted": "yes", "keystatus": "unavailable", "referenced": 262145},
               {"name": "z/b", "type": "filesystem", "mounted": "no", "keystatus": "available", "referenced": 262144},
               {"name": "z", "type": "filesystem", "keystatus": "none"},
               {"name": "z/v", "type": "volume"}, {"name": "z/c"}, {"type": "filesystem"},
               {"name": "zz/a", "type": "filesystem"}"#,
            "",
        );
        assert_eq!(
            datasets(&l),
            [
                files(locked(live(ds("z/a", "/a", "noauto")))),
                ds("z/b", "none", "on"),
                ds("z", "none", "on"),
            ]
        );
    }

    #[test]
    fn volumes_with_no_device_are_shut() {
        // autorewritten
        let l = with_datasets(
            r#"{"name": "z/v", "type": "volume"}, {"name": "z/w", "type": "volume"}, {"name": "y/v", "type": "volume"},
               {"name": "z/a", "type": "filesystem"}, {"name": "z/a@s", "type": "snapshot"}, {"type": "volume"}"#,
            "",
        );
        let zd0 = |volume: &str| with(bare("zd0"), |d| d.volume = Some(volume.into()));
        assert_eq!(shut_volumes(&l, &[bare("a")]), ["z/v", "z/w"]);
        assert_eq!(shut_volumes(&l, &[zd0("z/v")]), ["z/w"]);
        assert_eq!(shut_volumes(&l, &[zd0("z/v2")]), ["z/v", "z/w"]);
        assert_eq!(only_said(&l, &[zd0("z/v")]), set(&["z/w"]));
        // Which volume zd16 is isn't known.
        assert_eq!(shut_volumes(&l, &[zd0("z/v"), bare("zd16")]), [""; 0]);
    }

    #[test]
    fn datasets_with_no_place_are_only_said() {
        // autorewritten
        for (d, only) in [
            (ds("z/a", "legacy", "on"), true),
            (ds("z/a", "legacy", "noauto"), true),
            (live(ds("z/a", "legacy", "on")), false),
            (files(locked(ds("z/a", "legacy", "on"))), false),
            (ds("z/a", "legacy", "off"), false),
            (files(ds("z/a", "legacy", "off")), true),
            (ds("z/a", "none", "on"), false),
            (files(ds("z/a", "none", "on")), true),
            (files(locked(ds("z/a", "none", "on"))), true),
            (files(live(ds("z/a", "none", "on"))), false),
            (files(ds("z/a", "/a", "off")), true),
            (files(ds("z/a", "/a", "on")), false),
        ] {
            let sets = format!(
                r#"{{"type": "filesystem", "name": "z/a", "mountpoint": "{}", "canmount": "{}", "mounted": "{}",
                     "keystatus": "{}", "referenced": {}}}, {{"type": "volume", "name": "z/v"}}"#,
                d.mountpoint,
                d.canmount,
                if d.mounted { "yes" } else { "no" },
                if d.locked { "unavailable" } else { "available" },
                if d.files { SMALL + 1 } else { SMALL },
            );
            let said = |sources: &str| only_said(&with_datasets(&sets, sources), &[]);
            let all: &[&str] = if only { &["z/a", "z/v"] } else { &["z/v"] };
            assert_eq!(said(""), set(all), "{d:?}");
            assert_eq!(said(r#"{"source": "z/a"}"#), set(&["z/v"]), "{d:?}");
        }
    }

    #[test]
    fn only_five_are_named() {
        // autorewritten
        let names = list(&["a", "b", "c", "d", "e", "f", "g"]);
        for (n, said) in [
            (0, ""),
            (1, "a"),
            (5, "a, b, c, d, e"),
            (6, "a, b, c, d, e and 1 more"),
            (7, "a, b, c, d, e and 2 more"),
        ] {
            assert_eq!(some(&names[..n]), said);
        }
    }

    /// What `zfs` makes of SETS, and of ENTRIES.
    fn zfs_judged(
        sets: &[Dataset],
        entries: &[Entry],
        lo: &[LeftOut],
    ) -> (Vec<Entry>, Vec<String>, Refusals) {
        // autorewritten
        let mut entries = entries.to_vec();
        let (said, r) = judged(|said, r| {
            let dropped = BTreeSet::new();
            zfs(sets, &[], &mut entries, &setup(lo), &dropped, said, r);
        });
        (entries, said, r)
    }

    #[test]
    fn a_dataset_nothing_mounts_is_read_for_the_run() {
        // autorewritten
        let sets = [ds("z/a/b", "/a/b", "on"), ds("z/a", "/a", "on")];
        let tree = [entry("/", Some("x")), entry("/a-b", Some("y"))];
        let (entries, said, r) = zfs_judged(&sets, &tree, &[]);
        assert_eq!(r, Refusals::default());
        assert_eq!(
            said,
            [
                "ZFS dataset z/a/b isn't mounted (canmount=on): backed up at its mount point /a/b",
                "ZFS dataset z/a isn't mounted (canmount=on): backed up at its mount point /a",
            ]
        );
        let added = |path: &str, name: &str| Entry {
            origin: Origin::Unmounted(Hint {
                device: name.into(),
                fstype: "zfs".into(),
                options: "ro,zfsutil,nodev,nosuid,noexec".into(),
                command: None,
            }),
            ..zfs_entry(path, name)
        };
        let [root, beside] = tree;
        // Parents first.
        let all = [root, added("/a", "z/a"), added("/a/b", "z/a/b"), beside];
        assert_eq!(entries, all);
    }

    #[test]
    fn the_tree_keeps_its_order_when_nothing_is_added() {
        let tree = [entry("/b", None), entry("/a", None)];
        assert_eq!(zfs_judged(&[], &tree, &[]).0, tree);
    }

    /// Each path, `/N` and an escape sequence or a new line, is said with it
    /// written out.
    #[test]
    fn said_without_control_characters() {
        let sets = [
            ds("z/a", "/1\n", "on"),
            locked(ds("z/b", "/2\x1b", "on")),
            ds("z/c", "/3\n", "noauto"),
            ds("z/e", "/t", "on"),
            ds("z/f", "/4\n", "on"),
        ];
        let under = with(entry("/t", None), |e| e.source = "/5\n".into());
        let (_, mut said, r) = zfs_judged(&sets, &[under], &[dataset("z/f")]);
        said.extend(r.list.into_iter().map(|(_, text)| text));

        let hidden = mounted(fs("a", "ext4"), &["/6\n\u{fffd}"]);
        let linked = with(fs("dm-0", "ext4"), |d| {
            d.links = list(&["/dev/mapper//7\n"]);
        });
        let odd = with(entry("/8\n\u{fffd}", None), |e| e.source = "/9\n".into());
        let l = layout(
            r#""btrfs": [{"uuid": "b-1", "subvolumes": [{"path": "/10\n", "properties": null}]}]"#,
        );
        let (_, r) = judged(|said, r| {
            filesystems(&[hidden, linked], &[], &setup(&[]), said, r);
            named(&[odd], &[], r);
            subvolumes(&l, &setup(&[]), said, r);
        });
        said.extend(r.list.into_iter().map(|(_, text)| text));

        let all = said.join("|");
        assert!(!all.contains(char::is_control), "{all:?}");
        for shown in [
            r"/1\n",
            r"/2\u{1b}",
            r"/3\n",
            r"/4\n",
            r"/5\n",
            r"/6\n",
            r"/7\n",
            r"/8\n",
            r"/9\n",
            r"10\n",
        ] {
            assert!(all.contains(shown), "{shown}: {all}");
        }
    }

    #[test]
    fn a_dataset_in_the_tree_or_with_nothing_to_have_is_fine() {
        // autorewritten
        let by_hint = with(hinted("z/be"), |e| e.fstype = "zfs".into());
        let tree = [zfs_entry("/home", "z/home"), by_hint];
        for d in [
            live(ds("z/home", "/home", "on")),
            files(ds("z/home", "none", "on")),
            ds("z/be", "/", "noauto"),
            ds("z", "none", "on"),
            ds("z", "/z", "off"),
            ds("z", "legacy", "off"),
            live(ds("z", "/z", "off")),
            live(ds("z", "none", "on")),
            files(live(ds("z/home", "none", "on"))),
            files(live(ds("z/home", "/home", "off"))),
        ] {
            let judged = zfs_judged(std::slice::from_ref(&d), &tree, &[]);
            let fine = (tree.to_vec(), vec![], Refusals::default());
            assert_eq!(judged, fine, "{d:?}");
        }
        // An entry that only has its name isn't it.
        let ext4 = with(zfs_entry("/x", "z/a"), |e| e.fstype = "ext4".into());
        let other = with(zfs_entry("/y", "other"), |e| {
            e.origin = Origin::Unmounted(hint("z/a"));
        });
        let (_, said, _) = zfs_judged(&[ds("z/a", "/a", "on")], &[ext4, other], &[]);
        assert_eq!(said.len(), 1);
    }

    #[test]
    fn a_dataset_that_can_not_be_read_is_refused() {
        // autorewritten
        let tree = [
            zfs_entry("/", "z/root"),
            entry("/data", Some("b")),
            entry("/data", Some("c")),
        ];
        let a = |mountpoint: &str, canmount: &str| ds("z/a", mountpoint, canmount);
        let no_key = |at: &str| {
            format!(
                "ZFS dataset z/a ({at}) is encrypted and its key isn't loaded, so it can't be read: load its key (zfs load-key) and mount it before the run, or leave it out with setup"
            )
        };
        let unseen = || {
            "ZFS dataset z/a is mounted, but not where the dump's backup sources have it: dump again, or leave it out with setup".to_string()
        };
        let noauto = |at: &str, end: &str| {
            format!(
                "ZFS dataset z/a (canmount=noauto, mountpoint {at}) isn't mounted, and a restore wouldn't mount it to put its files back (bko-holt load mounts the noauto datasets the dump saw mounted, only): mount it before the run{end}"
            )
        };
        // A value that no ZFS of today has is as `noauto`.
        let odd = noauto("/a", OR_LEAVE_OUT).replace("canmount=noauto", "canmount=odd");
        let covered = "ZFS dataset z/a isn't mounted, and its mount point /data holds /dev/b (ext4) already: set its mountpoint, or leave it out with setup".to_string();
        let system = "; setup can't leave it out: the system has it at /home";
        for (d, code, text) in [
            (locked(a("/a", "on")), "zfs_key", no_key("/a")),
            (locked(a("legacy", "noauto")), "zfs_key", no_key("legacy")),
            (live(locked(a("/a", "on"))), "zfs_key", no_key("/a")),
            (live(a("/a", "noauto")), "zfs_unplaced", unseen()),
            (live(a("legacy", "on")), "zfs_unplaced", unseen()),
            (
                a("/a", "noauto"),
                "zfs_unmounted",
                noauto("/a", OR_LEAVE_OUT),
            ),
            (
                a("/home", "noauto"),
                "zfs_unmounted",
                noauto("/home", system),
            ),
            (a("/a", "odd"), "zfs_unmounted", odd),
            (a("/data", "on"), "zfs_unmounted", covered),
        ] {
            let (entries, said, r) = zfs_judged(std::slice::from_ref(&d), &tree, &[]);
            assert_eq!((entries, said), (tree.to_vec(), vec![]), "{d:?}");
            let can = text.ends_with(OR_LEAVE_OUT);
            assert_eq!(r.list, [(code, text)]);
            let ways = if can { vec![dataset("z/a")] } else { vec![] };
            assert_eq!(offered(&r), ways, "{d:?}");
        }
    }

    /// One mounted with files in it, though it has no mount point to be read
    /// at, is refused when no entry reads it, and setup can leave it out.
    #[test]
    fn a_mounted_dataset_with_no_place_is_refused_for_its_files() {
        let tree = [zfs_entry("/", "z/root")];
        for (mountpoint, canmount, is, said) in [
            ("none", "on", "mountpoint=none", "mountpoint=none"),
            ("none", "noauto", "mountpoint=none", "mountpoint=none"),
            ("none", "off", "canmount=off", "mountpoint=none"),
            ("legacy", "off", "canmount=off", "mountpoint=legacy"),
            ("/a", "off", "canmount=off", "/a"),
            // (Nothing mounts it there: /home is the root's own folder.)
            ("/home", "off", "canmount=off", "/home"),
        ] {
            let d = files(live(ds("z/a", mountpoint, canmount)));
            let sets = std::slice::from_ref(&d);
            let (entries, lines, r) = zfs_judged(sets, &tree, &[]);
            assert_eq!((entries, lines), (tree.to_vec(), vec![]), "{d:?}");
            let text = format!(
                "ZFS dataset z/a ({is}) is mounted, but not where the dump's backup sources have it (another mount may hide it), so it wouldn't be in the backup and a restore would make it empty: unmount what hides it, and the run reads it, or unmount it if it isn't to be in the backup, or leave it out with setup"
            );
            assert_eq!(r.list, [("zfs_unplaced", text)], "{d:?}");
            // Left out as offered, the next run takes it, and says so.
            let lo = offered(&r);
            assert_eq!(lo, [dataset("z/a")]);
            let (_, lines, r) = zfs_judged(sets, &tree, &lo);
            assert_eq!(r, Refusals::default(), "{d:?}");
            let line =
                format!("ZFS dataset z/a ({said}): left out by setup: a restore makes it empty");
            assert_eq!(lines, [line]);
        }
        // One over a dataset that is in the backup would take that with it,
        // which is why it can't be left out, not a mountpoint of the system's.
        let below = [zfs_entry("/var/log", "z/var/log")];
        for d in [ds("z/var", "none", "on"), ds("z/var", "/var", "off")] {
            let (_, _, r) = zfs_judged(&[files(live(d))], &below, &[]);
            assert_eq!(r.items, []);
            let text = &r.list[0].1;
            assert!(
                text.ends_with(
                    "to be in the backup; setup can't leave it out: z/var/log, under it, is in the backup"
                ),
                "{text}"
            );
        }
    }

    /// The same from the dump on, as setup and then a run have it.
    #[test]
    fn a_mounted_dataset_with_no_place_goes_through_setup() {
        use super::super::{plan, uncovered};
        let sets = r#"{"type": "filesystem", "name": "z/root", "mountpoint": "/", "canmount": "noauto", "mounted": "yes", "referenced": 9000000},
            {"type": "filesystem", "name": "z/a", "mountpoint": "none", "canmount": "on", "mounted": "yes", "referenced": 9000000}"#;
        let source = |path: &str, name: &str| {
            format!(
                r#"{{"path": "{path}", "from": "{path}", "fstype": "zfs", "source": "{name}"}}"#
            )
        };
        let root = source("/", "z/root");
        let hidden = with_datasets(sets, &root);
        let seen = with_datasets(sets, &format!("{root}, {}", source("/srv/a", "z/a")));
        let paths = |l: &Value, lo: &[LeftOut]| {
            let entries = plan(l, &setup(lo)).unwrap().entries;
            entries.into_iter().map(|e| e.path).collect::<Vec<_>>()
        };
        assert_eq!(paths(&seen, &[]), ["/", "/srv/a"]);
        assert_eq!(uncovered(&seen, &setup(&[])).unwrap(), []);
        assert_eq!(plan(&hidden, &setup(&[])).unwrap_err().code, "zfs_unplaced");
        let asked = uncovered(&hidden, &setup(&[])).unwrap();
        let ids: Vec<_> = asked.into_iter().map(|i| i.id).collect();
        assert_eq!(ids, [dataset("z/a").id]);
        let lo = [dataset("z/a")];
        assert_eq!(uncovered(&hidden, &setup(&lo)).unwrap(), []);
        // Left out, it is said once, where it is seen again too.
        for l in [&hidden, &seen] {
            assert_eq!(paths(l, &lo), ["/"]);
            let said = plan(l, &setup(&lo)).unwrap().said;
            let of_it = said.iter().filter(|t| t.contains("left out by setup"));
            assert_eq!(of_it.count(), 1, "{said:?}");
        }
        assert_eq!(only_said(&hidden, &[]), set(&[]));
    }

    #[test]
    fn a_mount_point_that_is_no_plain_path_is_refused() {
        // autorewritten
        let sets = [
            ds("z/a", "/a/../b", "on"),
            ds("z/c", "/c/", "on"),
            files(ds("z/b", "/b/", "off")),
        ];
        // Even of one that is left out, or in the tree.
        let (entries, said, r) = zfs_judged(&sets, &[zfs_entry("/x", "z/a")], &[dataset("z/c")]);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            texts(&r, "tree"),
            [
                r#"ZFS dataset z/a: mountpoint "/a/../b" isn't a plain absolute path"#,
                r#"ZFS dataset z/c: mountpoint "/c/" isn't a plain absolute path"#,
            ]
        );
        assert_eq!(said.len(), 1);
        assert!(said[0].starts_with("ZFS dataset z/b (canmount=off) isn't mounted"));
    }

    #[test]
    fn two_datasets_at_one_mount_point_are_not_both_read() {
        // autorewritten
        let sets = [ds("z/a", "/a", "on"), ds("z/b", "/a", "on")];
        let (entries, _, r) = zfs_judged(&sets, &[], &[]);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            texts(&r, "zfs_unmounted"),
            [
                "ZFS dataset z/b isn't mounted, and its mount point /a holds z/a (zfs) already: set its mountpoint, or leave it out with setup"
            ]
        );
    }

    #[test]
    fn a_left_out_dataset_is_said_unless_the_plan_did() {
        // autorewritten
        let sets = [
            locked(ds("z/a/in", "/in", "on")),
            files(ds("z/b", "none", "on")),
            live(ds("z/c", "/c", "on")),
        ];
        let lo = [dataset("z/a"), dataset("z/b"), dataset("z/c")];
        let (said, r) = judged(|said, r| {
            let dropped = set(&["z/c"]);
            zfs(&sets, &[], &mut vec![], &setup(&lo), &dropped, said, r);
        });
        assert_eq!(
            said,
            [
                "ZFS dataset z/a/in (/in): left out by setup: a restore makes it empty",
                "ZFS dataset z/b (mountpoint=none): left out by setup: a restore makes it empty",
            ]
        );
        assert_eq!(r, Refusals::default());
    }

    /// How a line ends for one that no backup has, and for several.
    const ONE: &str =
        "so not in the backup: a restore makes it empty, and asks first if the disk isn't blank";
    const MANY: &str =
        "so not in the backup: a restore makes them empty, and asks first if the disk isn't blank";

    #[test]
    fn what_has_no_place_is_said_last_by_reason() {
        // autorewritten
        let sets = [
            // (With no mount point, its key doesn't matter.)
            files(locked(ds("z/n", "none", "on"))),
            ds("z/l1", "legacy", "on"),
            files(ds("z/o1", "/o", "off")),
            files(ds("z/o2", "none", "off")),
            ds("z/l2", "legacy", "noauto"),
            ds("z/a", "/a", "on"),
        ];
        let said = |shut: &[&str]| {
            let (shut, dropped) = (list(shut), BTreeSet::new());
            let judged = judged(|said, r| {
                zfs(&sets, &shut, &mut vec![], &setup(&[]), &dropped, said, r);
            });
            judged.0
        };
        let datasets = [
            "ZFS dataset z/a isn't mounted (canmount=on): backed up at its mount point /a".into(),
            format!("ZFS datasets z/o1, z/o2 (canmount=off) aren't mounted, {MANY}"),
            format!("ZFS datasets z/l1, z/l2 (mountpoint=legacy) aren't mounted, {MANY}"),
            format!("ZFS dataset z/n (mountpoint=none) isn't mounted, {ONE}"),
        ];
        assert_eq!(said(&[]), datasets);
        let one = said(&["z/v"]);
        assert_eq!(one[..4], datasets);
        assert_eq!(one[4..], [format!("ZFS volume z/v has no device, {ONE}")]);
        let two = format!("ZFS volumes z/v, z/w have no device, {MANY}");
        assert_eq!(said(&["z/v", "z/w"])[4..], [two]);
    }

    /// What is read for the run counts for what setup can leave out, also
    /// where it comes later.
    #[test]
    fn a_dataset_over_one_that_is_read_can_not_be_left_out() {
        let sets = [ds("z/top", "/top", "noauto"), ds("z/top/in", "/in", "on")];
        let (_, _, r) = zfs_judged(&sets, &[], &[]);
        assert_eq!(r.items, []);
        assert!(r.list[0].1.ends_with(
            ": mount it before the run; setup can't leave it out: z/top/in, under it, is in the backup"
        ));
    }

    /// QA 22: a dataset is left out by its name, unless one under it is in
    /// the tree or it is the system's.
    #[test]
    fn a_dataset_goes_by_name_unless_the_system_or_the_backup_has_it() {
        // autorewritten
        let ok = || Ok(dataset("z/a"));
        let system = Err("the system has it at /home".to_string());
        let below = Err("z/a/b, under it, is in the backup".to_string());
        let (b, c) = (zfs_entry("/x", "z/a/b"), zfs_entry("/y", "z/a/c"));
        let not_zfs = with(b.clone(), |e| e.fstype = "ext4".into());
        for (at, entries, way) in [
            (Some("/srv"), vec![], ok()),
            (Some("/home"), vec![], system),
            // Something else is there.
            (Some("/home"), vec![zfs_entry("/home", "z/h")], ok()),
            (Some("/srv"), vec![b.clone(), c], below.clone()),
            (Some("/srv"), vec![not_zfs], ok()),
            (Some("/srv"), vec![zfs_entry("/x", "z/ab")], ok()),
            (Some("/srv"), vec![zfs_entry("/x", "z/a")], ok()),
            (None, vec![], ok()),
            (None, vec![b], below),
        ] {
            let got = dataset_way_out("z/a", at, &entries);
            assert_eq!(got, way, "{at:?} {entries:?}");
        }
    }

    // ---- All of it ----

    /// A machine's own dump has nothing that isn't covered.
    #[test]
    fn dumps_of_real_machines() {
        // autorewritten
        for name in [
            "debian13-4kn",
            "fedora44-raid",
            "rocky10-lvm",
            "tumbleweed",
            "ubuntu26-zfs",
        ] {
            let l = corpus(name);
            let devs = devices(&l);
            let sources = l.arr_at(&["storage", "backup_sources"]).iter();
            let entries: Vec<Entry> = sources
                .filter_map(|s| Some(entry(s.get_str("path")?, Some(s.get_str("device")?))))
                .collect();
            let judged = judged(|said, r| {
                let none = setup(&[]);
                filesystems(&devs, &entries, &none, said, r);
                unrecognised(&devs, &entries, &none, said, r);
                subvolumes(&l, &none, said, r);
                pools(&l, &devs, &none, said, r);
            });
            assert_eq!(judged, nothing(), "{name}");
        }
    }
}
