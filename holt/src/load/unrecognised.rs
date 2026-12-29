//! A device nothing was recognised on (`content` null in the dump: GEFS,
//! `ReiserFS`, UDF, HFS+, ...) that the system mounts all the same.  `format`
//! makes nothing there (`leaves`), so fstab's mount would fail once the
//! disks were rewritten, and a filesystem mounted by hand would come back
//! empty, its files on the one above.  `dump` warns of each, and `load`
//! refuses the plan unless `--accept-empty` names it, and then mounts
//! nothing there.
//!
//! A refusal wrongly given stops a restore that works, so everything with
//! another reason to have no `content` is left alone (`blank`, `needs_fs`,
//! `own_tree`).

use super::codes::{Problem, ProblemCode};
use super::commands::Builder;
use super::layout::{Layout, MdUse, device_in};
use crate::json::Value;
use crate::parttable::NOTHING_TO_BACK_UP;

/// What names a device: the first of these found for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum By {
    Fstab,
    Mounted,
    Backup,
}

impl By {
    fn as_str(self) -> &'static str {
        match self {
            Self::Fstab => "fstab",
            Self::Mounted => "mounted",
            Self::Backup => "backup_sources",
        }
    }
}

/// A device with nothing recognised on it that the layout mounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Named {
    /// Its source name (sd0d, sda3, dm-1).
    pub dev: String,
    /// What messages call it, and `--accept-empty` takes: an LV's `VG/LV`,
    /// else `dev`.
    pub name: String,
    pub by: By,
    /// Every mount point it is named for, the first the one `by` gave.
    pub mounts: Vec<String>,
    /// The type at the first of them.
    pub fstype: String,
    /// A whole disk.  One with no partition table and nothing on it gets no
    /// target from load.
    pub whole: bool,
    /// A disk or md array with a GPT, mounted as a whole (`under_gpt`): the
    /// dump has the table alone, and load makes that.
    pub gpt: bool,
    /// The dump has partitions in that GPT.
    pub parts: bool,
    /// Only fstab names it: a line that means one of its `parts` or is left
    /// over, or one that isn't mounted.  (A disk mounted as a whole has an
    /// older one's table, whatever the kernel shows of it.)
    pub unmounted: bool,
    /// A GELI provider that wasn't attached at dump time: what is on it
    /// isn't known.
    pub detached: bool,
    /// A GELI provider whose contents the dump doesn't tell of: an older
    /// bko-holt's, of GELI on a whole disk.
    pub untold: bool,
    /// Another system's file system that `FreeBSD` had mounted (ext4): its
    /// type.  load can't make it there.
    pub foreign: Option<String>,
    /// An md array, not a disk (told apart only with `gpt`).
    pub array: bool,
}

impl Named {
    /// `/` can't be left out: the restore would have nowhere to go.
    fn root(&self) -> bool {
        self.mounts.iter().any(|m| m == "/")
    }

    /// A healthy partitioned disk or array, as far as the dump shows: the
    /// line in fstab is what is wrong.
    fn partitioned(&self) -> bool {
        self.parts && self.unmounted
    }

    /// What to do about a `partitioned` one.
    fn partitioned_fix(&self) -> &'static str {
        if self.array {
            // Naming one of its partitions is no way out: load makes none in
            // an array (`Builder::md_partitions`).
            "take the line out if it is left over, or, if there is a filesystem on the array itself, move its files to one on a disk's partition"
        } else {
            "name the partition in that line if one is meant, take the line out if it is left over, or, if there is a filesystem on the disk itself, move its files to one on a partition"
        }
    }

    /// What messages call it, with a `gpt`.
    fn thing(&self) -> &'static str {
        if self.array { "array" } else { "disk" }
    }

    /// "fstab mounts /data (ffs) from it".
    fn how(&self) -> String {
        let at = format!("{} ({})", self.mounts.join(", "), self.fstype);
        match self.by {
            By::Fstab => format!("fstab mounts {at} from it"),
            By::Mounted => format!("{at} was mounted from it"),
            By::Backup => format!("the backup reads {at} from it"),
        }
    }

    /// What the dump lacks.
    fn lacks(&self) -> &'static str {
        // autorewritten
        match (self.partitioned(), self.gpt, self.array) {
            (true, _, false) => {
                "it has a GPT with partitions, and a dump looks for no filesystem on such a disk itself"
            }
            (true, _, true) => {
                "it has a GPT with partitions, and a dump looks for no filesystem on such an array itself"
            }
            (false, true, false) => {
                "it has a GPT, an older one's remains most likely, so the dump has that table and nothing of what is on the disk itself"
            }
            (false, true, true) => {
                "it has a GPT, an older one's remains most likely, so the dump has that table and nothing of what is on the array itself"
            }
            (false, false, _) => "nothing bko-holt recognises is on it",
        }
    }
}

/// The text at key K of V.
fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get_str(k)
}

/// The list at PATH in V; empty where there is none.
fn arr<'a>(v: &'a Value, path: &[&str]) -> &'a [Value] {
    v.arr_at(path)
}

/// The systems whose restore tree is their own partitions, made by their own
/// builders, not what fstab or the mounts say.
fn own_tree(v: &Value) -> bool {
    super::steamos::of(v).is_some()
        || super::kdelinux::of(v).is_some()
        || super::snapcore::of(v).is_some()
        || super::tinyhat::of(v).is_some()
        || super::puppy::of(v).is_some()
        || super::zimaos::of(v).is_some()
        || super::easyos::of(v).is_some()
}

/// Mount types that need no filesystem on a device, besides `PSEUDO`'s.
const NO_FS_NEEDED: &[&str] = &[
    // Swap, ZFS (its pool's), and fstab's words for no type.
    "swap",
    "zfs",
    "none",
    "ignore",
    // Memory: OpenBSD's /tmp, whose line names the swap partition.
    "mfs",
    // Kernel views.
    "devfs",
    "fdesc",
    "fdescfs",
    "procfs",
    "linprocfs",
    "linsysfs",
    "kernfs",
    "ptyfs",
    // Another directory's files.
    "nullfs",
    "null",
    "lofs",
    "unionfs",
    "union",
    // The network's, or the host's of a virtual machine.
    "nfs",
    "nfs4",
    "cifs",
    "smbfs",
    "smb3",
    "sshfs",
    "fuse.sshfs",
    "9p",
    "virtiofs",
    "ceph",
    "glusterfs",
    "fuse.glusterfs",
];

/// Whether a mount of type T needs a filesystem on its device.
fn needs_fs(t: &str) -> bool {
    // (squashfs is among the pseudo ones for its loop mounts; a partition
    // fstab mounts as one needs it all the same.)
    let pseudo = t != "squashfs" && crate::mounts::PSEUDO.contains(&t);
    !pseudo && !NO_FS_NEEDED.contains(&t)
}

/// Whether the dump says that it recognised nothing on device D itself: only
/// an explicit `"content": null` does, as a partitioned disk may have no such
/// key.
fn null_content(d: &Value) -> bool {
    d.get("content").is_some_and(Value::is_null)
}

/// The type of the partition table on D.
fn table_type(d: &Value) -> Option<&str> {
    d.str_at(&["partition_table", "type"])
}

/// Whether the dump has partitions on D, a BSD disklabel's included.
fn has_partitions(d: &Value) -> bool {
    !arr(d, &["partitions"]).is_empty() || !arr(d, &["label_partitions"]).is_empty()
}

/// Whether device D has nothing recognised on it and nothing else says what
/// load does with it.  WHOLE: D is a whole disk.  (One with a GPT:
/// `under_gpt`.)
fn blank(d: &Value, whole: bool) -> bool {
    // autorewritten
    let set = |k: &str| d.get(k).is_some_and(|x| !x.is_null());
    // Removable media and memory, none of a restore's: Debian's fstab line
    // for a floppy or CD drive, which have no `content` when the dump finds
    // no filesystem in them.
    let removable = matches!(
        s(d, "kind"),
        Some("rom" | "floppy" | "loop" | "zram" | "nbd" | "ram")
    );
    // Written byte for byte: a raw partition or volume, an unmounted ESP, a
    // boot partition's code.  (Of a whole disk the dump always reads sector 0
    // as `boot_code`, `kind: none` when it is all zero.)
    let copied = set("raw_partition")
        || set("raw_volume")
        || set("esp_image")
        || (!whole && set("boot_code"));
    // A whole disk whose sector 0 ends in 55AA is read as one with an MBR,
    // also where that is a loader put on a filesystem on the disk itself:
    // only its partitions make it a container (`probe-3`).
    let mbr = matches!(table_type(d), Some("dos" | "mbr"));
    let table = set("partition_table") && !(whole && mbr);
    let container = table || has_partitions(d);
    // A softraid chunk or key disk.
    let softraid = set("softraid_volume");
    // Plain dm-crypt: crypttab's at each boot (a random key), or a problem of
    // its own.
    let plain_crypt = d.str_at(&["dm", "crypt_type"]) == Some("PLAIN");
    null_content(d) && !(removable || copied || container || softraid || plain_crypt)
}

/// Whether the whole disk or md array D has a GPT and nothing recognised on
/// itself, which is what a dump has of a filesystem made over an older GPT
/// whose backup copy is still there (`report::examine` looks for none on a
/// GPT disk).  With partitions in the table (shown by the kernel still: a
/// btrfs leaves the primary copy alone) on Linux only, where a mount's device
/// is the one it names.
fn under_gpt(d: &Value, linux: bool) -> bool {
    null_content(d)
        && s(d, "kind").is_none_or(|k| matches!(k, "disk" | "md"))
        && !crate::rawpart::unmapped_kind(d)
        && table_type(d) == Some("gpt")
        && (linux || !has_partitions(d))
}

/// Whether load mounts fstab's line E all the same when it is `noauto`
/// (`Builder::unmounted_kind`).
fn mounted_anyway(e: &Value) -> bool {
    let at = s(e, "file").unwrap_or_default();
    has_option(e, &["x-systemd.automount"])
        || matches!(at, "/boot" | "/efi")
        || at.starts_with("/boot/")
}

/// Whether entry E names a /dev/X.eli: it is about what is inside the GELI.
fn inside_geli(e: &Value) -> bool {
    e.get_bool("eli") == Some(true)
}

/// The source device a mount, fstab or backup source entry E names as SRC:
/// the GELI provider for a /dev/X.eli one (`other::geli::fstab_src`).
fn provider<'a>(v: &'a Value, e: &Value, src: &'a str) -> &'a str {
    if !inside_geli(e) {
        return src;
    }
    device_in(v, src)
        .and_then(|d| d.str_at(&["geli", "provider"]))
        .unwrap_or(src)
}

/// Whether D is GELI whose contents the dump doesn't tell of, and entry E is
/// what is in it (`Named::untold`).
fn untold_geli(d: &Value, e: &Value) -> bool {
    inside_geli(e) && d.str_at(&["content", "type"]) == Some("geli") && d.get("geli").is_none()
}

/// Whether entry E's options have one of ANY.
fn has_option(e: &Value, any: &[&str]) -> bool {
    s(e, "options").is_some_and(|all| all.split(',').any(|o| any.contains(&o)))
}

/// What messages call device D, of source name DEV: an LV's `VG/LV`.
pub(crate) fn called(d: &Value, dev: &str) -> String {
    match (d.str_at(&["dm", "vg"]), d.str_at(&["dm", "lv"])) {
        (Some(vg), Some(lv)) => format!("{vg}/{lv}"),
        _ => dev.to_string(),
    }
}

/// Every device of dump or layout V with nothing recognised on it that
/// fstab, the mounts or the backup sources name.
pub(crate) fn named(v: &Value) -> Vec<Named> {
    // autorewritten
    let mut out: Vec<Named> = Vec::new();
    if own_tree(v) {
        return out;
    }
    for new in entries(v).filter_map(|e| named_by(v, &e)) {
        let Some(known) = out.iter_mut().find(|n| n.dev == new.dev) else {
            out.push(new);
            continue;
        };
        known.unmounted &= new.unmounted;
        for at in new.mounts {
            if !known.mounts.contains(&at) {
                known.mounts.push(at);
            }
        }
    }
    out
}

/// An entry of fstab, the mounts or the backup sources that needs a
/// filesystem on its device.
struct Entry<'a> {
    json: &'a Value,
    by: By,
    dev: &'a str,
    at: &'a str,
    fstype: &'a str,
}

/// Those of V, in the order of `By`.
fn entries(v: &Value) -> impl Iterator<Item = Entry<'_>> {
    // autorewritten
    let list = |name| arr(v, &["storage", name]).iter();
    let fstab = list("fstab")
        .filter(|e| !has_option(e, &["bind", "rbind", "move"]))
        .filter_map(|e| entry(v, e, By::Fstab, ["resolves_to", "file", "type"]));
    // An alias's files are in the mount it is a directory of.
    let mounts = list("mounts")
        .filter(|m| m.get("alias_of").is_none())
        .filter_map(|m| entry(v, m, By::Mounted, ["device", "target", "fstype"]));
    let backup = list("backup_sources")
        .filter(|b| s(b, "fstype") != Some("raw"))
        .filter_map(|b| entry(v, b, By::Backup, ["device", "path", "fstype"]));
    fstab.chain(mounts).chain(backup)
}

/// JSON, whose keys for the device, the mount point and the type are KEYS,
/// as an `Entry`.
fn entry<'a>(v: &'a Value, json: &'a Value, by: By, keys: [&str; 3]) -> Option<Entry<'a>> {
    // autorewritten
    let [src, at, fstype] = keys.map(|k| s(json, k));
    let (src, at, fstype) = (src?, at?, fstype?);
    (at.starts_with('/') && needs_fs(fstype)).then(|| Entry {
        json,
        by,
        dev: provider(v, json, src),
        at,
        fstype,
    })
}

/// The device of entry E, if load can't make what E needs on it.
fn named_by(v: &Value, e: &Entry<'_>) -> Option<Named> {
    // autorewritten
    let d = device_in(v, e.dev)?;
    let listed = |list, key| {
        let mut all = arr(v, &["storage", list]).iter();
        all.any(|x| s(x, key) == Some(e.dev))
    };
    let whole = listed("disks", "name");
    let array = listed("md_arrays", "name");
    let linux = crate::other::Family::of_layout(v).is_none();
    // (GNOME OS's fstab lines aren't mounted for the restore.)
    let gnome = super::gnomeos::of(v).is_some();
    // DECISION(gpt-over-array-in-use): an md array that is used as a whole under a GPT is
    // refused before the erase, until --accept-empty. Alternative: go on, and stop at the
    // mount. User, 2026-12-24.
    let gpt = (whole || array) && !gnome && under_gpt(d, linux);
    let untold = untold_geli(d, e.json);
    // (One that wasn't mounted is left empty: `beside_freebsd`.)
    let foreign = crate::other::geom::foreign_on(v, d).filter(|_| listed("mounts", "device"));
    if !gpt && !untold && foreign.is_none() && !blank(d, whole) {
        return None;
    }
    if e.by == By::Fstab && (whole || gpt) && boot_skips(e.json, gpt) {
        return None;
    }
    Some(Named {
        dev: e.dev.to_string(),
        name: called(d, e.dev),
        by: e.by,
        mounts: vec![e.at.to_string()],
        fstype: e.fstype.to_string(),
        whole,
        gpt,
        parts: gpt && has_partitions(d),
        unmounted: e.by == By::Fstab,
        detached: d.get_bool("attached") == Some(false),
        untold,
        foreign: foreign.map(str::to_string),
        array: gpt && array,
    })
}

/// Whether the boot does without fstab's LINE for a whole disk, or for an md
/// array with a GPT, so that it asks nothing of the restore.  (Mounted or
/// backed up all the same, the device is named for that.)
fn boot_skips(line: &Value, gpt: bool) -> bool {
    if gpt {
        // It gets a target, and its nofail line a mount.
        has_option(line, &["noauto"]) && !mounted_anyway(line)
    } else {
        // A card reader, a removable drive: noauto, it isn't mounted at boot,
        // and nofail, boot goes on without it.  No target is made for it.
        has_option(line, &["noauto", "nofail"])
    }
}

/// GPT and MBR types of partitions that are there to hold a filesystem, on
/// a system other than Linux.  Others with nothing recognised (BIOS boot,
/// reserved, firmware's) are as they should be.
const DATA_TYPES: [&str; 9] = [
    "0fc63daf-8483-4772-8e79-3d69d8477de4", // Linux filesystem
    "933ac7e1-2eb4-4f13-b844-0e14e2aef915", // Linux /home
    "3b8f8425-20e0-4f3b-907f-1a25a76f98e8", // Linux /srv
    "bc13c2ff-59e6-4262-a352-b275fd6f7172", // Linux extended boot
    "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7", // Microsoft basic data
    "516e7cb6-6ecf-11d6-8ff8-00022d09712b", // FreeBSD UFS
    "0394ef8b-237e-11e1-b4b3-e89a8f7fc3a7", // MidnightBSD UFS
    "0x83",                                 // Linux
    "0x07",                                 // NTFS, exFAT
];

/// And a BSD disklabel's.
const DATA_LABEL_TYPES: [&str; 3] = ["4.2BSD", "HAMMER2", "ext2fs"];

/// A partition, LV or md array with nothing recognised on it that nothing
/// names at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unused {
    pub dev: String,
    pub name: String,
    /// "partition", "volume".
    pub what: &'static str,
}

/// Those of dump or layout V: they come back empty, which is only said.
pub(crate) fn unused(v: &Value) -> Vec<Unused> {
    // autorewritten
    if own_tree(v) {
        return Vec::new();
    }
    let used = devices_in_use(v);
    let partitions = data_partitions(v).into_iter().map(|d| (d, "partition"));
    let volumes = data_volumes(v).into_iter().map(|d| (d, "volume"));
    partitions
        .chain(volumes)
        .filter(|(d, _)| blank(d, false))
        .filter_map(|(d, what)| {
            let dev = s(d, "name").filter(|n| !used.contains(n))?;
            Some(Unused {
                dev: dev.to_string(),
                name: called(d, dev),
                what,
            })
        })
        .collect()
}

/// The devices of V that something is mounted from, opened from or built on.
fn devices_in_use(v: &Value) -> Vec<&str> {
    // autorewritten
    let named_in: [(&[&str], &str); 7] = [
        (&["storage", "fstab"], "resolves_to"),
        (&["storage", "crypttab"], "resolves_to"),
        (&["storage", "dmcrypt", "entries"], "resolves_to"),
        (&["storage", "mounts"], "device"),
        (&["storage", "swaps"], "device"),
        (&["storage", "backup_sources"], "device"),
        (&["storage", "xfs_external_logs"], "log_device"),
    ];
    let mut used: Vec<&str> = Vec::new();
    for (list, key) in named_in {
        used.extend(arr(v, list).iter().filter_map(|e| s(e, key)));
    }
    for list in ["dm_devices", "md_arrays"] {
        for d in arr(v, &["storage", list]) {
            used.extend(slaves(d));
        }
    }
    for a in arr(v, &["storage", "md_arrays"]) {
        let members = arr(a, &["md", "members"]).iter();
        used.extend(members.filter_map(|m| s(m, "device")));
    }
    used
}

/// The devices that the volume or array D is on.
fn slaves(d: &Value) -> impl Iterator<Item = &str> {
    arr(d, &["slaves"]).iter().filter_map(Value::as_str)
}

/// V's partitions, a disklabel's too, of a type that may hold data.
fn data_partitions(v: &Value) -> Vec<&Value> {
    // autorewritten
    let is_in = |types: &[&str], t: &str| types.iter().any(|x| x.eq_ignore_ascii_case(t));
    let linux = crate::other::Family::of_layout(v).is_none();
    let by_type = |t: &str| {
        if linux {
            // One of any other type is another system's (Apple APFS), which
            // bko-backup leaves out by name.
            !is_in(NOTHING_TO_BACK_UP, t)
        } else {
            // A BSD's own slice, with nothing on it, holds its disklabel.
            is_in(&DATA_TYPES, t)
        }
    };
    let mut out = Vec::new();
    for list in ["disks", "softraid_volumes"] {
        for d in arr(v, &["storage", list]) {
            let parts = arr(d, &["partitions"]).iter();
            out.extend(parts.filter(|p| s(p, "type").is_some_and(by_type)));
            let labelled = arr(d, &["label_partitions"]).iter();
            out.extend(
                labelled.filter(|p| s(p, "fstype").is_some_and(|t| is_in(&DATA_LABEL_TYPES, t))),
            );
        }
    }
    out
}

/// V's md arrays and LVs.  Not LVM's hidden layers (a thin pool's, a
/// snapshot's), nor a thin pool with no thin LVs yet (Proxmox's fresh
/// pve/data), which is over them.
fn data_volumes(v: &Value) -> Vec<&Value> {
    // autorewritten
    let dms = arr(v, &["storage", "dm_devices"]);
    let pool_layers: Vec<&str> = dms
        .iter()
        .filter(|d| matches!(d.str_at(&["dm", "lv_layer"]), Some("tdata" | "tmeta")))
        .filter_map(|d| s(d, "name"))
        .collect();
    let set = |d: &Value, k: &str| d.at(&["dm", k]).is_some_and(|x| !x.is_null());
    let lvs = dms.iter().filter(|d| {
        let pool = slaves(d).any(|x| pool_layers.contains(&x));
        set(d, "lv") && !set(d, "lv_layer") && !pool
    });
    arr(v, &["storage", "md_arrays"])
        .iter()
        .chain(lvs)
        .collect()
}

/// Whether DEV is a partition of an md array, which load never makes: its
/// `md_partitions` decides about it, and `--accept-empty` answers nothing.
fn on_md(v: &Value, dev: &str) -> bool {
    arr(v, &["storage", "md_arrays"])
        .iter()
        .flat_map(|a| arr(a, &["partitions"]))
        .any(|p| s(p, "name") == Some(dev))
}

/// V as load reads it, when it has an md array with partitions.
fn md_layout(v: &Value) -> Option<Layout> {
    arr(v, &["storage", "md_arrays"])
        .iter()
        .any(|a| !arr(a, &["partitions"]).is_empty())
        .then(|| Layout::from_json(v.clone()).ok())?
}

/// `dump`'s warnings of the devices in `named` that load doesn't refuse: an
/// md array's partitions the boot does without.  (Not in a dump that load
/// doesn't read at all, one not made as root.)
pub(crate) fn dump_notes(v: &Value) -> Vec<String> {
    let l = md_layout(v);
    let used = |dev: &str| l.as_ref().is_none_or(|l| l.md_partition_use(dev).is_some());
    named(v)
        .iter()
        .filter(|n| on_md(v, &n.dev) && !used(&n.dev))
        .map(|n| {
            format!(
                "{}: nothing bko-holt recognises is on it, though {}: a restore doesn't make it (bko-holt load makes no partitions inside an md array), and restores what the backup has of it into the filesystem above",
                n.name,
                n.how()
            )
        })
        .collect()
}

/// `dump`'s warning of each md array with partitions the restored system
/// needs, whatever is on them: load refuses it (`md_partitions`).  Not
/// firmware RAID, which load makes in no shape (report.rs says so).
fn md_warnings(v: &Value) -> Vec<String> {
    let Some(l) = md_layout(v) else {
        return Vec::new();
    };
    arr(v, &["storage", "md_arrays"])
        .iter()
        .filter(|a| {
            !a.str_at(&["md", "metadata_version"])
                .is_some_and(|m| m.starts_with("external:"))
        })
        .filter_map(|a| {
            let used: Vec<(&str, MdUse)> = arr(a, &["partitions"])
                .iter()
                .filter_map(|p| s(p, "name"))
                .filter_map(|p| Some((p, l.md_partition_use(p)?)))
                .collect();
            let names: Vec<&str> = used.iter().map(|(p, _)| *p).collect();
            // No way out while a stack keeps one of them in use.
            let nofail = if used.iter().all(|(_, u)| *u == MdUse::Fstab) {
                ", or give their fstab lines nofail if the system can do without them"
            } else {
                ""
            };
            (!used.is_empty()).then(|| {
                format!(
                    "md array {} has a partition table, and its partitions {} are in use: bko-holt load makes no partitions inside an md array, and refuses this layout; put what they hold on the array itself (or on partitions under it){nofail}, then dump and back up again",
                    s(a, "name").unwrap_or("?"),
                    names.join(", ")
                )
            })
        })
        .collect()
}

/// `dump`'s warnings for the report V, all of what load refuses, each with
/// the option that answers it (`Sys::warn_refused`).
pub(crate) fn dump_warnings(v: &Value) -> Vec<(String, Option<&'static str>)> {
    let root = if v.get("privileged").and_then(Value::as_bool) == Some(false) {
        " (this dump ran without root and had only udev's records: dump again as root first)"
    } else {
        ""
    };
    named(v)
        .iter()
        .filter(|n| !on_md(v, &n.dev))
        .map(|n| {
            let accept = (!n.root()).then_some("--accept-empty");
            let flag = accept.map_or_else(String::new, |a| format!(" unless given {a} {}", n.name));
            if let Some(ty) = &n.foreign {
                let text = format!(
                    "{}: its {ty} is another system's, and FreeBSD can't make one, though {}: bko-holt load refuses this layout{flag}; move those files to a UFS or a FAT, then dump and back up again{root}",
                    n.name,
                    n.how()
                );
                return (text, accept);
            }
            if n.detached {
                let text = format!(
                    "{}: its GELI provider isn't attached, so what is on it isn't known, though {}: bko-holt load refuses this layout{flag}; attach it (geli attach), then dump and back up again{root}",
                    n.name,
                    n.how()
                );
                return (text, accept);
            }
            let fix = if n.partitioned() {
                n.partitioned_fix().to_string()
            } else if n.gpt {
                // (Not to clear a table whose partitions may be in use.)
                let clear = if n.parts {
                    String::new()
                } else {
                    format!("{}, or ", super::unmakeable::clear_table(&n.dev, n.thing()))
                };
                let to = if n.array { "a disk's" } else { "a" };
                format!("{clear}move those files to a filesystem on {to} partition")
            } else {
                "move those files to a filesystem it can make".to_string()
            };
            let text = format!(
                "{}: {}, though {}: bko-holt load can't make that filesystem again, and refuses this layout{flag}; {fix}, then dump and back up again{root}",
                n.name,
                n.lacks(),
                n.how()
            );
            (text, accept)
        })
        .chain(super::unmakeable::dump_warnings(v))
        .chain(md_warnings(v).into_iter().map(|t| (t, None)))
        .collect()
}

/// Whether fstab's SPEC could name a whole disk: `UUID=`, `LABEL=` or a
/// path under /dev (by-id, by-uuid), not a swap file or a partition: by
/// `PARTUUID=` or `PARTLABEL=`, or by udev's link of one (by-partuuid/,
/// by-partlabel/, and a by-id/, by-path/ or by-diskseq/ name's `-partN`).
/// A kernel name is taken as it is: sdb1 and nvme0n1 both end in a number.
fn could_be_a_disk(spec: &str) -> bool {
    let link = |dir: &str| {
        spec.strip_prefix("/dev/disk/")
            .and_then(|x| x.strip_prefix(dir))
    };
    let numbered = |name: &str| {
        name.rsplit_once("-part")
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let partition = ["by-partuuid/", "by-partlabel/"]
        .into_iter()
        .any(|d| link(d).is_some())
        || ["by-id/", "by-path/", "by-diskseq/"]
            .into_iter()
            .filter_map(link)
            .any(numbered);
    !partition
        && ["UUID=", "LABEL=", "/dev/"]
            .iter()
            .any(|p| spec.starts_with(p))
}

/// mkswap's options that give the swap made again the name fstab's SPEC
/// has for it, a space after them: `-U` for `UUID=` or udev's by-uuid/
/// link, `-L` for `LABEL=` or its by-label/ link; none for the disk's own
/// name (/dev/sdb, by-id/), which needs none.
fn mkswap_names(spec: &str) -> String {
    let tag = |v: &str| {
        let (libmount, systemd) = crate::report::tag_value(v);
        libmount.unwrap_or(systemd).to_string()
    };
    let link = |dir: &str| {
        spec.strip_prefix("/dev/disk/")
            .and_then(|x| x.strip_prefix(dir))
            .map(crate::report::udev_decode)
    };
    let (flag, name) = if let Some(v) = spec.strip_prefix("UUID=") {
        ("-U", tag(v))
    } else if let Some(v) = spec.strip_prefix("LABEL=") {
        ("-L", tag(v))
    } else if let Some(v) = link("by-uuid/") {
        ("-U", v)
    } else if let Some(v) = link("by-label/") {
        ("-L", v)
    } else {
        return String::new();
    };
    if name.is_empty() {
        return String::new();
    }
    format!("{flag} {} ", super::shell_quote(&name))
}

impl Builder<'_> {
    /// A note for each whole disk and md array being restored that was swap
    /// and has a GPT with no partition: the dump has that table alone
    /// (`under_gpt`), so it comes back as no swap.
    fn swap_under_gpt(&mut self) {
        let v = &self.layout.v;
        let mut notes = Vec::new();
        let disks = arr(v, &["storage", "disks"]).iter().map(|d| (d, "disk"));
        let arrays = arr(v, &["storage", "md_arrays"]).iter();
        for (d, thing) in disks.chain(arrays.map(|d| (d, "array"))) {
            let Some(n) = s(d, "name").filter(|n| self.names.dev(n).is_some()) else {
                continue;
            };
            if !under_gpt(d, false) {
                continue;
            }
            let lines: Vec<&Value> = arr(v, &["storage", "fstab"])
                .iter()
                .filter(|e| s(e, "type") == Some("swap"))
                .collect();
            let its = lines.iter().find(|e| s(e, "resolves_to") == Some(n));
            let on = (arr(v, &["storage", "swaps"]).iter()).any(|e| s(e, "device") == Some(n));
            if its.is_none() && !on {
                continue;
            }
            // (udev names no UUID for a disk with a table and a swap: a line
            // by one is tied to nothing.)  Only a spec that could be the
            // disk's: by UUID=, LABEL= or a /dev path, never a swap file's
            // or a partition's (`could_be_a_disk`).
            let line = its.or_else(|| {
                let mut l = lines.iter().filter(|e| {
                    s(e, "resolves_to").is_none() && s(e, "spec").is_some_and(could_be_a_disk)
                });
                l.next().filter(|_| l.next().is_none())
            });
            let spec = line.and_then(|e| s(e, "spec"));
            let names = spec.map_or(String::new(), |x| {
                format!("; the restored fstab still names it ({x})")
            });
            // wipefs first: mkswap keeps a partition table it finds (even
            // with -f, the backup GPT at the disk's end), so the line would
            // name nothing still.
            let id = spec.map_or(String::new(), mkswap_names);
            let dev = thing.to_uppercase();
            notes.push(format!(
                "{n}: it was swap on the {thing} itself, over a GPT with no partition, so the dump has that table and not the swap: it comes back as no swap{names}: make it again before booting the restored system (`wipefs -a {dev}`, which clears the table that mkswap alone leaves, then `mkswap {id}{dev}`), or take its line out if it has one"
            ));
        }
        self.notes.extend(notes);
    }

    /// The plan's problem for each of `named` on a disk being restored (or a
    /// disk with nothing at all on it, which gets no target), or
    /// with --accept-empty the note of what comes back instead, and its
    /// mount left out (`unmade`).  After `assemble`, which names what it
    /// makes.
    pub(crate) fn unrecognised_problems(&mut self) {
        let all = named(&self.layout.v);
        for n in &all {
            // A disk with no table and nothing recognised gets no target
            // (layout.rs `used`): named all the same, it is judged here.
            let untargeted = n.whole && self.layout.disk(&n.dev).is_some_and(|d| !d.used);
            // A disk with no target, or something nothing here makes: said
            // elsewhere.  Raw volumes get their bytes in the restore stage.
            if (self.names.dev(&n.dev).is_none() && !untargeted) || self.is_raw_volume(&n.dev) {
                continue;
            }
            // A line the dump couldn't resolve (by UUID= with no udev to
            // say whose) counts as the one for what was mounted there.
            let in_fstab = n.by == By::Fstab
                || self.layout.arr(&["storage", "fstab"]).iter().any(|e| {
                    e.get("resolves_to").is_none_or(Value::is_null)
                        && s(e, "file").is_some_and(|f| n.mounts.iter().any(|m| m == f))
                });
            let asked: Vec<String> = self
                .opts
                .accept_empty
                .iter()
                .filter(|a| **a == n.name || **a == n.dev)
                .cloned()
                .collect();
            if !n.root() && !asked.is_empty() {
                self.accepted.extend(asked);
                self.unmade.insert(n.dev.clone());
                let at = n.mounts.join(", ");
                let line = if n.array && n.partitioned() {
                    "; the restored fstab still names it, so take the line out before booting the restored system".to_string()
                } else if n.partitioned() {
                    "; the restored fstab still names it, so name the partition in that line (or take the line out) before booting the restored system".to_string()
                } else if in_fstab {
                    format!(
                        "; the restored fstab still names it, so make its {} (or take the line out) before booting the restored system",
                        n.fstype
                    )
                } else {
                    String::new()
                };
                self.notes.push(format!(
                    "--accept-empty: {} gets no filesystem and isn't mounted: what the backup has under {at} is restored into the filesystem above{line}",
                    n.name
                ));
                continue;
            }
            // DECISION(unrecognised-mounted-device): a device in use whose content bko-holt doesn't
            // know is refused until --accept-empty, and for / always. Alternative: leave it empty,
            // with a note. Default, not asked.
            let would = if untargeted {
                "as a disk with no partition table it would get no target either, its files restored into the filesystem above"
            } else if in_fstab {
                "that mount would fail after the disks were rewritten"
            } else {
                "it would come back empty, its files on the filesystem above"
            };
            let fix = if n.root() {
                "; / can't be left out, so no flag allows this: move the system to a filesystem bko-holt load can make, then dump and back up again".to_string()
            } else if n.partitioned() {
                format!(
                    "; {}, then dump and back up again, or give --accept-empty {} to restore without that mount",
                    n.partitioned_fix(),
                    n.name
                )
            } else {
                format!(
                    "; move those files to a filesystem bko-holt load can make (or stop mounting it), then dump and back up again, or give --accept-empty {} to restore with it left empty and unmounted",
                    n.name
                )
            };
            let or = if n.root() {
                String::new()
            } else {
                format!(
                    ", or give --accept-empty {} to restore with it left empty and unmounted",
                    n.name
                )
            };
            let text = if n.untold {
                format!(
                    "{}: the dump is by an older bko-holt, which didn't tell what is in GELI on a whole disk, but {}: load would make no filesystem there, and that mount would fail after the disks were rewritten; dump again with a newer bko-holt (the backup itself may stay){or}",
                    n.name,
                    n.how()
                )
            } else if let Some(ty) = &n.foreign {
                format!(
                    "{}: its {ty} is another system's, and FreeBSD can't make one, but {}: load would make no filesystem there, and {would}; move those files to a UFS or a FAT, then dump and back up again{or}",
                    n.name,
                    n.how()
                )
            } else if n.detached {
                format!(
                    "{}: its GELI provider wasn't attached when the dump was made, so what is on it isn't known, but {}: load would make no filesystem there; attach it (geli attach), then dump and back up again{or}",
                    n.name,
                    n.how()
                )
            } else {
                format!(
                    "{}: {} (its content in the dump is null), but {}: load would make no filesystem there, and {would}{fix}{}",
                    n.name,
                    n.lacks(),
                    n.how(),
                    if n.gpt && !n.parts {
                        super::unmakeable::newer(&self.layout.v)
                    } else {
                        ""
                    }
                )
            };
            self.coded(
                Problem::new(ProblemCode::FsUnrecognised, text)
                    .with("dev", n.name.as_str())
                    .with("mount", n.mounts.first().cloned().unwrap_or_default())
                    .with("type", n.fstype.as_str())
                    .with("by", n.by.as_str()),
            );
        }
        self.swap_under_gpt();
        let said = self.unknown_beside_freebsd();
        for u in unused(&self.layout.v) {
            // (left_out.rs has a note of its own, apart.rs of what has a name,
            // and geom.rs of what a `FreeBSD` dump saw.)
            let left_out = super::left_out::is(self.layout, &u.dev)
                || super::apart::named(self.layout, &u.dev).is_some()
                || said.contains(&u.dev);
            if !left_out && self.names.dev(&u.dev).is_some() {
                self.notes.push(format!(
                    "{}: nothing bko-holt recognises is on it and nothing the dump ties to it mounts it: it comes back as an empty {}",
                    u.name, u.what
                ));
            }
        }
        let unplaced = self.unplaced_problems();
        // (Names no disk being restored here has aren't called wrong.)
        let known: Vec<&str> = all
            .iter()
            .map(|n| n.name.as_str())
            .chain(unplaced.iter().map(String::as_str))
            .collect();
        let devs: Vec<&str> = all.iter().map(|n| n.dev.as_str()).collect();
        self.accept_empty_unknown(&known, &devs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::load::codes::Code;
    use crate::load::commands::{self, Built, Cmd};
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use crate::load::{Parsed, Stage, parse_args};

    fn corpus(name: &str) -> Value {
        let p = format!(
            "{}/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        parse(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    fn dumps() -> Vec<(String, Value)> {
        let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        let mut files: Vec<_> = std::fs::read_dir(tests.join("corpus"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path().join("src.json"))
            .filter(|p| p.is_file())
            .collect();
        files.push(tests.join("fixtures/microos-fresh.json"));
        files.push(tests.join("fixtures/aeon-synthetic.json"));
        files
            .iter()
            .map(|p| {
                let v = parse(&std::fs::read_to_string(p).unwrap()).unwrap();
                (p.display().to_string(), v)
            })
            .collect()
    }

    /// The entry of device NAME in V, for changing.
    fn dev<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
        fn find<'a>(v: &'a mut Value, name: &str) -> Option<&'a mut Value> {
            if v.get("name").and_then(Value::as_str) == Some(name) {
                return Some(v);
            }
            match v {
                Value::Obj(o) => o.iter_mut().find_map(|(_, x)| find(x, name)),
                Value::Arr(a) => a.iter_mut().find_map(|x| find(x, name)),
                _ => None,
            }
        }
        find(v.at_mut(&["storage"]).unwrap(), name).unwrap()
    }

    fn list<'a>(v: &'a mut Value, path: &[&str]) -> &'a mut Vec<Value> {
        v.at_mut(path).and_then(Value::as_array_mut).unwrap()
    }

    fn j(t: &str) -> Value {
        parse(t).unwrap()
    }

    /// The plan of V with every disk it uses mapped, and ARGS.
    fn plan(v: &Value, args: &[&str]) -> Built {
        let layout = Layout::from_json(v.clone()).unwrap();
        let pairs = layout
            .disks
            .iter()
            .filter(|d| d.used)
            .enumerate()
            .map(|(i, d)| {
                (
                    d.name.clone(),
                    format!("sd{}", char::from(b"qrstuvwxyz"[i])),
                )
            })
            .collect();
        let m = Mapping {
            pairs,
            ..Mapping::default()
        };
        let mut a = vec!["l.json".to_string()];
        a.extend(args.iter().map(ToString::to_string));
        let Ok(Parsed::Run(o)) = parse_args(&a) else {
            panic!("{args:?}");
        };
        commands::build(&layout, &o, &m)
    }

    fn refused(b: &Built) -> Vec<Problem> {
        b.coded_problems()
            .0
            .into_iter()
            .filter(|p| p.code == ProblemCode::FsUnrecognised)
            .collect()
    }

    fn field<'a>(p: &'a Problem, k: &str) -> Option<&'a str> {
        p.fields
            .iter()
            .find(|(n, _)| n == k)
            .and_then(|(_, v)| v.as_str())
    }

    fn mounts(b: &Built) -> Vec<String> {
        b.stage(Stage::Mount).iter().map(Cmd::shell).collect()
    }

    /// openbsd8 with a GEFS-like sd0d at /data: nothing recognised on it.
    fn openbsd_gefs() -> Value {
        let mut v = corpus("openbsd8");
        let d = dev(&mut v, "sd0");
        d.at_mut(&["label_partitions"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .push(j(r#"{"name": "sd0d", "letter": "d", "start_lba": 33554432, "sectors": 2048, "start_bytes": 17179869184, "size_bytes": 1048576, "fstype": "4.2BSD", "content": null, "mounted_at": ["/data"]}"#));
        list(&mut v, &["storage", "fstab"]).push(j(
            r#"{"spec": "bc00000000000001.d", "file": "/data", "type": "gefs", "options": "rw", "freq": 1, "passno": 2, "resolves_to": "sd0d"}"#,
        ));
        list(&mut v, &["storage", "mounts"]).push(j(
            r#"{"target": "/data", "source": "/dev/sd0d", "fstype": "gefs", "device": "sd0d"}"#,
        ));
        v
    }

    /// No dump that restores today is touched: nothing named, nothing said.
    #[test]
    fn the_corpus_has_none() {
        let all = dumps();
        assert!(all.len() > 90, "{}", all.len());
        for (p, v) in all {
            assert_eq!(named(&v), [], "{p}");
            assert_eq!(unused(&v), [], "{p}");
        }
    }

    #[test]
    fn openbsd_fstab_is_refused_and_accept_empty_leaves_it_unmounted() {
        let v = openbsd_gefs();
        let b = plan(&v, &[]);
        let p = refused(&b);
        assert_eq!(p.len(), 1, "{:?}", b.problems);
        assert_eq!(field(&p[0], "dev"), Some("sd0d"));
        assert_eq!(field(&p[0], "mount"), Some("/data"));
        assert_eq!(field(&p[0], "type"), Some("gefs"));
        assert_eq!(field(&p[0], "by"), Some("fstab"));
        assert!(
            p[0].text
                .starts_with("sd0d: nothing bko-holt recognises is on it"),
            "{}",
            p[0].text
        );
        assert!(p[0].text.contains("--accept-empty sd0d"), "{}", p[0].text);
        assert!(b.problems.contains(&p[0].text));
        assert!(mounts(&b).iter().any(|c| c.contains("/data")));
        assert_eq!(
            ProblemCode::parse("fs_unrecognised"),
            Some(ProblemCode::FsUnrecognised)
        );

        let before = b.problems.len();
        let b = plan(&v, &["--accept-empty", "sd0d"]);
        assert!(refused(&b).is_empty());
        assert_eq!(b.problems.len(), before - 1, "{:?}", b.problems);
        let m = mounts(&b);
        assert!(!m.iter().any(|c| c.contains("/data")), "{m:?}");
        assert!(m.iter().any(|c| c.starts_with("mount ")), "{m:?}");
        assert!(
            b.notes
                .iter()
                .any(|n| n.starts_with("--accept-empty: sd0d gets no filesystem")
                    && n.contains("/data")
                    && n.contains("restored fstab")),
            "{:?}",
            b.notes
        );
    }

    #[test]
    fn mounted_but_not_in_fstab_is_refused() {
        let mut v = openbsd_gefs();
        list(&mut v, &["storage", "fstab"]).pop();
        let p = refused(&plan(&v, &[]));
        assert_eq!(p.len(), 1);
        assert_eq!(field(&p[0], "by"), Some("mounted"));
        assert!(p[0].text.contains("would come back empty"), "{}", p[0].text);
        let b = plan(&v, &["--accept-empty", "sd0d"]);
        assert!(refused(&b).is_empty());
        assert!(
            !b.problems.iter().any(|p| p.contains("sd0d")),
            "{:?}",
            b.problems
        );
    }

    #[test]
    fn linux_fstab_mounted_and_backup_sources() {
        let mut v = corpus("rocky10-lvm");
        let base = plan(&v, &[]).problems;
        dev(&mut v, "vda2").put("content", Value::Null);
        let b = plan(&v, &[]);
        let p = refused(&b);
        assert_eq!(p.len(), 1, "{:?}", b.problems);
        assert_eq!(
            (
                field(&p[0], "dev"),
                field(&p[0], "mount"),
                field(&p[0], "by")
            ),
            (Some("vda2"), Some("/boot"), Some("fstab"))
        );
        let b = plan(&v, &["--accept-empty", "vda2"]);
        assert_eq!(b.problems, base);
        assert!(!mounts(&b).iter().any(|c| c.ends_with("/boot")));

        list(&mut v, &["storage", "fstab"])
            .retain(|e| e.get("file").and_then(Value::as_str) != Some("/boot"));
        let p = refused(&plan(&v, &[]));
        assert_eq!(field(&p[0], "by"), Some("mounted"));

        list(&mut v, &["storage", "mounts"])
            .retain(|e| e.get("target").and_then(Value::as_str) != Some("/boot"));
        v.at_mut(&["storage"]).unwrap().put(
            "backup_sources",
            j(r#"[{"path": "/boot", "from": "/boot", "device": "vda2", "fstype": "reiserfs", "source": "/dev/vda2", "subvol": null}]"#),
        );
        let p = refused(&plan(&v, &[]));
        assert_eq!(
            (field(&p[0], "by"), field(&p[0], "type")),
            (Some("backup_sources"), Some("reiserfs"))
        );
        assert!(refused(&plan(&v, &["--accept-empty", "vda2"])).is_empty());
    }

    #[test]
    fn an_lv_goes_by_vg_and_lv() {
        let mut v = corpus("rocky10-lvm");
        dev(&mut v, "dm-1").put("content", Value::Null);
        list(&mut v, &["storage", "fstab"]).push(j(
            r#"{"spec": "/dev/mapper/x", "file": "/data", "type": "reiserfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "dm-1"}"#,
        ));
        let p = refused(&plan(&v, &[]));
        assert_eq!(p.len(), 1);
        assert_eq!(field(&p[0], "dev"), Some("rl_host-1/swap"));
        for flag in ["rl_host-1/swap", "dm-1"] {
            let b = plan(&v, &["--accept-empty", flag]);
            assert!(refused(&b).is_empty(), "{flag}");
            assert!(
                !b.problems.iter().any(|p| p.contains("--accept-empty")),
                "{flag}: {:?}",
                b.problems
            );
        }
    }

    #[test]
    fn root_cannot_be_accepted_and_other_names_are_wrong() {
        let mut v = corpus("openbsd8");
        dev(&mut v, "sd0a").put("content", Value::Null);
        let b = plan(&v, &["--accept-empty", "sd0a"]);
        let p = refused(&b);
        assert_eq!(p.len(), 1);
        assert!(p[0].text.contains("/ can't be left out"), "{}", p[0].text);
        assert!(
            !b.problems.iter().any(|p| p.starts_with("--accept-empty")),
            "{:?}",
            b.problems
        );
        assert!(mounts(&b).iter().any(|c| c.starts_with("mount ")));

        let b = plan(&openbsd_gefs(), &["--accept-empty", "sd0a"]);
        assert!(
            b.problems
                .iter()
                .any(|p| p.starts_with("--accept-empty sd0a: not an LV") && p.ends_with("(sd0d)")),
            "{:?}",
            b.problems
        );
    }

    /// A partition nothing names: said, not refused.
    #[test]
    fn an_unused_partition_is_a_note() {
        let mut v = corpus("rocky10-lvm");
        let base = plan(&v, &[]).problems;
        dev(&mut v, "vda2").put("content", Value::Null);
        for sect in ["fstab", "mounts"] {
            list(&mut v, &["storage", sect]).retain(|e| {
                e.get("resolves_to").and_then(Value::as_str) != Some("vda2")
                    && e.get("device").and_then(Value::as_str) != Some("vda2")
            });
        }
        assert_eq!(named(&v), []);
        assert_eq!(
            unused(&v)
                .iter()
                .map(|u| u.dev.as_str())
                .collect::<Vec<_>>(),
            ["vda2"]
        );
        assert_eq!(dump_warnings(&v), vec![]);
        let b = plan(&v, &[]);
        assert_eq!(b.problems, base);
        assert!(
            b.notes
                .iter()
                .any(|n| n.starts_with("vda2: nothing bko-holt recognises")
                    && n.ends_with("comes back as an empty partition")),
            "{:?}",
            b.notes
        );
    }

    /// QA 10: beside Linux so is one of any type (Apple APFS, another
    /// system's slice), but those with nothing to back up (Microsoft
    /// reserved, swap).
    #[test]
    fn an_unused_partition_of_any_type_is_a_note() {
        let of = |ty: &str| {
            unused(&j(&format!(
                r#"{{"storage": {{"disks": [{{"name": "sda", "partitions": [{{"name": "sda3", "type": "{ty}", "content": null}}]}}]}}}}"#
            )))
            .len()
        };
        for ty in [
            "7c3457ef-0000-11aa-aa11-00306543ecac",
            "48465300-0000-11AA-AA11-00306543ECAC",
            crate::parttable::MS_BASIC_DATA,
            "0xa6",
            "0x83",
        ] {
            assert_eq!(of(ty), 1, "{ty}");
        }
        for ty in NOTHING_TO_BACK_UP {
            assert_eq!(of(ty), 0, "{ty}");
        }
    }

    /// On a FreeBSD or `MidnightBSD`, a UFS partition with nothing on it is
    /// said, and an empty swap, boot or ZFS one of either's types isn't.
    #[test]
    fn a_bsds_own_types() {
        let of = |ty: &str| {
            unused(&j(&format!(
                r#"{{"os": {{"family": "freebsd"}}, "storage": {{"disks": [{{"name": "vtbd0", "partitions": [{{"name": "vtbd0p3", "type": "{ty}", "content": null}}]}}]}}}}"#
            )))
            .len()
        };
        for (ufs, others) in [
            (
                "516e7cb6-6ecf-11d6-8ff8-00022d09712b",
                [
                    crate::other::freebsd::FREEBSD_BOOT,
                    "516e7cb5-6ecf-11d6-8ff8-00022d09712b",
                    "516e7cba-6ecf-11d6-8ff8-00022d09712b",
                ],
            ),
            (
                "0394ef8b-237e-11e1-b4b3-e89a8f7fc3a7",
                [
                    crate::other::freebsd::MIDNIGHTBSD_BOOT,
                    "85d5e45b-237c-11e1-b4b3-e89a8f7fc3a7",
                    "85d5e45d-237c-11e1-b4b3-e89a8f7fc3a7",
                ],
            ),
        ] {
            assert_eq!(of(ufs), 1, "{ufs}");
            for ty in others {
                assert_eq!(of(ty), 0, "{ty}");
            }
        }
    }

    #[test]
    fn dump_warns() {
        let mut v = openbsd_gefs();
        let w = dump_warnings(&v);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].0.starts_with("sd0d: nothing bko-holt recognises is on it, though fstab mounts /data (gefs) from it")
                && w[0].0.contains("--accept-empty sd0d")
                && !w[0].0.contains("without root")
                && w[0].1 == Some("--accept-empty"),
            "{w:?}"
        );
        v.put("privileged", false);
        assert!(dump_warnings(&v)[0].0.contains("without root"));
    }

    /// Each reason a device may have no `content` and still be fine.
    #[test]
    fn handled_kinds_are_not_named() {
        // (a device's own fields, the entry's type, its options)
        let one = |part: &str, ty: &str, opts: &str| {
            let v = j(&format!(
                r#"{{"storage": {{"disks": [{{"name": "sda", "partitions": [{{"name": "sda1", {part}}}]}}],
                    "fstab": [{{"file": "/x", "type": "{ty}", "options": "{opts}", "resolves_to": "sda1"}}]}}}}"#
            ));
            named(&v).len()
        };
        let none = r#""content": null"#;
        assert_eq!(one(none, "ext4", "defaults"), 1);
        assert_eq!(one(none, "squashfs", "ro"), 1);
        for ty in [
            "swap", "mfs", "nfs", "tmpfs", "zfs", "none", "nullfs", "cifs",
        ] {
            assert_eq!(one(none, ty, "rw"), 0, "{ty}");
        }
        assert_eq!(one(none, "ext4", "bind"), 0);
        assert_eq!(one(r#""content": {"type": "ext4"}"#, "ext4", ""), 0);
        // No `content` key at all (a partitioned disk in some dumps).
        assert_eq!(one(r#""number": 1"#, "ext4", ""), 0);
        for set in [
            r#""raw_partition": {"image": "i"}"#,
            r#""raw_volume": {"image": "i"}"#,
            r#""esp_image": []"#,
            r#""boot_code": {"kind": "gptboot"}"#,
            r#""softraid_volume": "sd1""#,
            r#""partition_table": {"type": "gpt"}"#,
            r#""label_partitions": [{"name": "a"}]"#,
            r#""dm": {"target": "crypt", "crypt_type": "PLAIN"}"#,
        ] {
            assert_eq!(one(&format!("{none}, {set}"), "ext4", ""), 0, "{set}");
        }
        // An alias mount, a raw backup source, a system with its own tree.
        let disk = r#""disks": [{"name": "sda", "content": null}]"#;
        let alias = j(&format!(
            r#"{{"storage": {{{disk}, "mounts": [{{"target": "/b", "fstype": "ext4", "device": "sda", "alias_of": "/a"}}],
                "backup_sources": [{{"path": "/i", "fstype": "raw", "device": "sda"}}]}}}}"#
        ));
        assert_eq!(named(&alias), []);
        let mounted = format!(
            r#""storage": {{{disk}, "mounts": [{{"target": "/b", "fstype": "ext4", "device": "sda"}}]}}"#
        );
        assert_eq!(named(&j(&format!("{{{mounted}}}"))).len(), 1);
        for boot in [
            r#"{"steamos": {}}"#,
            r#"{"snapcore": {}}"#,
            r#"{"tinyhat": {}}"#,
            r#"{"puppy": {}}"#,
            r#"{"zimaos": {}}"#,
            r#"{"sysupdate": {"kdelinux": {}}}"#,
        ] {
            assert_eq!(named(&j(&format!(r#"{{{mounted}, "boot": {boot}}}"#))), []);
        }
    }

    /// A provider not attached at dump time: attach it, not "move the
    /// files off it".
    #[test]
    fn a_detached_geli_provider_says_to_attach_it() {
        let mut v = corpus("freebsd15-geli-ufs");
        let base = plan(&v, &[]).problems;
        list(&mut v, &["storage", "disks", "0", "partitions"]).push(j(
            r#"{"name": "vtbd0p9", "number": 9, "type": "516e7cb6-6ecf-11d6-8ff8-00022d09712b", "uuid": "bc000000-0000-4000-8000-000000000009", "start_lba": 40, "sectors": 8, "content": {"type": "geli"},
                "geli": {"provider": "vtbd0p9.eli", "attached": false, "content": null}}"#,
        ));
        list(&mut v, &["storage", "fstab"]).push(j(
            r#"{"spec": "/dev/vtbd0p9.eli", "file": "/vault", "type": "ufs", "options": "rw,noauto", "resolves_to": "vtbd0p9", "eli": true}"#,
        ));
        let w = dump_warnings(&v);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].0.contains("geli attach") && !w[0].0.contains("move those files"),
            "{w:?}"
        );
        let b = plan(&v, &[]);
        let p = refused(&b);
        assert_eq!(p.len(), 1, "{:?} {base:?}", b.problems);
        assert!(
            p[0].text
                .starts_with("vtbd0p9.eli: its GELI provider wasn't attached")
                && p[0].text.contains("geli attach")
                && p[0].text.contains("--accept-empty vtbd0p9.eli")
                && !p[0].text.contains("move those files"),
            "{}",
            p[0].text
        );
    }

    /// FreeBSD's /dev/X.eli entries are about what's inside the provider.
    #[test]
    fn geli_goes_by_its_provider() {
        let v = |inside: &str| {
            j(&format!(
                r#"{{"storage": {{"disks": [{{"name": "ada0", "partitions": [{{"name": "ada0p4", "content": {{"type": "geli"}},
                    "geli": {{"provider": "ada0p4.eli", "content": {inside}}}}}]}}],
                    "fstab": [{{"file": "/s", "type": "ufs", "resolves_to": "ada0p4", "eli": true}}]}}}}"#
            ))
        };
        assert_eq!(named(&v(r#"{"type": "ufs"}"#)), []);
        let n = named(&v("null"));
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].dev, "ada0p4.eli");
        assert!(!n[0].detached);
    }

    /// rocky10-lvm with a second disk, vdz: no partition table and nothing
    /// recognised on it, and OPTIONS on fstab's line for it.
    fn whole_disk(options: &str, mounted: bool) -> Value {
        let mut v = corpus("rocky10-lvm");
        list(&mut v, &["storage", "disks"]).push(j(
            r#"{"name": "vdz", "kind": "disk", "size_bytes": 1048576, "logical_sector_size": 512, "partition_table": null, "partitions": [], "content": null}"#,
        ));
        list(&mut v, &["storage", "fstab"]).push(j(&format!(
            r#"{{"spec": "/dev/vdz", "file": "/data", "type": "reiserfs", "options": "{options}", "freq": 0, "passno": 0, "resolves_to": "vdz"}}"#
        )));
        if mounted {
            list(&mut v, &["storage", "mounts"]).push(j(
                r#"{"target": "/data", "source": "/dev/vdz", "fstype": "reiserfs", "device": "vdz"}"#,
            ));
        }
        v
    }

    /// A disk with no table and nothing recognised gets no target; mounted,
    /// it is refused all the same.
    #[test]
    fn a_whole_disk_is_refused_without_a_target() {
        let base = plan(&corpus("rocky10-lvm"), &[]).problems;
        for (options, mounted) in [("defaults", true), ("defaults", false), ("noauto", true)] {
            let v = whole_disk(options, mounted);
            assert!(
                !Layout::from_json(v.clone())
                    .unwrap()
                    .disk("vdz")
                    .unwrap()
                    .used
            );
            assert!(dump_warnings(&v)[0].0.starts_with("vdz: "));
            let b = plan(&v, &[]);
            let p = refused(&b);
            assert_eq!(p.len(), 1, "{options} {mounted}: {:?}", b.problems);
            assert_eq!(field(&p[0], "dev"), Some("vdz"));
            assert!(p[0].text.contains("get no target"), "{}", p[0].text);
            let b = plan(&v, &["--accept-empty", "vdz"]);
            assert_eq!(b.problems, base);
            assert!(!b.notes.iter().any(|n| n.contains("which isn't restored")));
            assert!(!mounts(&b).iter().any(|c| c.contains("/data")));
        }
        // A noauto line alone (a card reader): not mounted at boot.
        let v = whole_disk("noauto", false);
        assert_eq!(named(&v), []);
        assert_eq!(plan(&v, &[]).problems, base);
    }

    /// Debian's fstab names floppy and CD drives, which may be listed with
    /// no `content`; loop and zram are no restore's either.
    #[test]
    fn removable_media_are_not_named() {
        for kind in ["rom", "floppy", "loop", "zram", "nbd", "ram"] {
            let mut v = whole_disk("defaults", true);
            dev(&mut v, "vdz").put("kind", kind);
            assert_eq!(named(&v), [], "{kind}");
            assert!(refused(&plan(&v, &[])).is_empty(), "{kind}");
        }
    }

    /// fstab's line the dump couldn't resolve, for what was mounted there:
    /// the accepted note still says the line is there.
    #[test]
    fn an_unresolved_fstab_line_is_still_said() {
        let mut v = openbsd_gefs();
        list(&mut v, &["storage", "fstab"])
            .last_mut()
            .unwrap()
            .put("resolves_to", Value::Null);
        let p = refused(&plan(&v, &[]));
        assert_eq!(field(&p[0], "by"), Some("mounted"));
        assert!(p[0].text.contains("that mount would fail"), "{}", p[0].text);
        let b = plan(&v, &["--accept-empty", "sd0d"]);
        assert!(
            b.notes
                .iter()
                .any(|n| n.starts_with("--accept-empty: sd0d") && n.contains("restored fstab")),
            "{:?}",
            b.notes
        );
    }

    /// An LV or md array nothing names gets the note too; a thin pool's
    /// layers don't.
    #[test]
    fn an_unused_volume_is_a_note() {
        let mut v = corpus("rocky10-lvm");
        let base = plan(&v, &[]).problems;
        dev(&mut v, "dm-1").put("content", Value::Null);
        for (sect, key) in [("fstab", "resolves_to"), ("swaps", "device")] {
            list(&mut v, &["storage", sect])
                .retain(|e| e.get(key).and_then(Value::as_str) != Some("dm-1"));
        }
        let u = unused(&v);
        assert_eq!(u.len(), 1, "{u:?}");
        assert_eq!(
            (u[0].name.as_str(), u[0].what),
            ("rl_host-1/swap", "volume")
        );
        let b = plan(&v, &[]);
        assert_eq!(b.problems, base);
        assert!(
            b.notes.iter().any(|n| n.starts_with("rl_host-1/swap: ")
                && n.ends_with("comes back as an empty volume")),
            "{:?}",
            b.notes
        );
        dev(&mut v, "dm-1")
            .at_mut(&["dm"])
            .unwrap()
            .put("lv_layer", "tpool");
        assert_eq!(unused(&v), []);
        // A thin pool with no thin LVs, over its data and metadata.
        let pool = j(r#"{"storage": {"dm_devices": [
                {"name": "dm-2", "content": null, "slaves": ["dm-0", "dm-1"], "dm": {"vg": "pve", "lv": "data"}},
                {"name": "dm-0", "content": null, "dm": {"vg": "pve", "lv": "data_tmeta", "lv_layer": "tmeta"}},
                {"name": "dm-1", "content": null, "dm": {"vg": "pve", "lv": "data_tdata", "lv_layer": "tdata"}}]}}"#);
        assert_eq!(unused(&pool), []);
        let md = j(
            r#"{"storage": {"md_arrays": [{"name": "md0", "content": null}], "xfs_external_logs": []}}"#,
        );
        assert_eq!(unused(&md)[0].what, "volume");
        // An XFS log partition is in use, though it holds no filesystem.
        let log = j(
            r#"{"storage": {"disks": [{"name": "sda", "partitions": [{"name": "sda2", "type": "0x83", "content": null}]}],
                "xfs_external_logs": [{"log_device": "sda2"}]}}"#,
        );
        assert_eq!(unused(&log), []);
    }
}
