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
pub(crate) fn needs_fs(t: &str) -> bool {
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

/// The partitions of V's md arrays.
fn array_partitions(v: &Value) -> impl Iterator<Item = &Value> {
    let arrays = arr(v, &["storage", "md_arrays"]).iter();
    arrays.flat_map(|a| arr(a, &["partitions"]))
}

/// Whether DEV is a partition of an md array, which load never makes: its
/// `md_partitions` decides about it, and `--accept-empty` answers nothing.
fn on_md(v: &Value, dev: &str) -> bool {
    array_partitions(v).any(|p| s(p, "name") == Some(dev))
}

/// V as load reads it, when it has an md array with partitions.
fn md_layout(v: &Value) -> Option<Layout> {
    array_partitions(v).next()?;
    Layout::from_json(v.clone()).ok()
}

/// `dump`'s warnings of the devices in `named` that load doesn't refuse: an
/// md array's partitions the boot does without.  (Not in a dump that load
/// doesn't read at all, one not made as root.)
pub(crate) fn dump_notes(v: &Value) -> Vec<String> {
    // autorewritten
    let Some(l) = md_layout(v) else {
        return Vec::new();
    };
    named(v)
        .iter()
        .filter(|n| on_md(v, &n.dev) && l.md_partition_use(&n.dev).is_none())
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
    // autorewritten
    let Some(l) = md_layout(v) else {
        return Vec::new();
    };
    let firmware = |a: &Value| {
        a.str_at(&["md", "metadata_version"])
            .is_some_and(|m| m.starts_with("external:"))
    };
    arr(v, &["storage", "md_arrays"])
        .iter()
        .filter(|a| !firmware(a))
        .filter_map(|a| md_warning(&l, a))
        .collect()
}

/// The warning of array A of layout L, if any of its partitions is in use.
fn md_warning(l: &Layout, a: &Value) -> Option<String> {
    // autorewritten
    let (names, uses): (Vec<&str>, Vec<MdUse>) = arr(a, &["partitions"])
        .iter()
        .filter_map(|p| s(p, "name"))
        .filter_map(|p| Some((p, l.md_partition_use(p)?)))
        .unzip();
    if names.is_empty() {
        return None;
    }
    // No way out while a stack keeps one of them in use.
    let nofail = if uses.iter().all(|u| *u == MdUse::Fstab) {
        ", or give their fstab lines nofail if the system can do without them"
    } else {
        ""
    };
    Some(format!(
        "md array {} has a partition table, and its partitions {} are in use: bko-holt load makes no partitions inside an md array, and refuses this layout; put what they hold on the array itself (or on partitions under it){nofail}, then dump and back up again",
        s(a, "name").unwrap_or("?"),
        names.join(", ")
    ))
}

/// `dump`'s warnings for the report V, all of what load refuses, each with
/// the option that answers it (`Sys::warn_refused`).
pub(crate) fn dump_warnings(v: &Value) -> Vec<(String, Option<&'static str>)> {
    // autorewritten
    let rootless = if v.get_bool("privileged") == Some(false) {
        " (this dump ran without root and had only udev's records: dump again as root first)"
    } else {
        ""
    };
    named(v)
        .iter()
        .filter(|n| !on_md(v, &n.dev))
        .map(|n| {
            let accept = (!n.root()).then_some("--accept-empty");
            (format!("{}{rootless}", refusal_ahead(n, accept)), accept)
        })
        .chain(super::unmakeable::dump_warnings(v))
        .chain(md_warnings(v).into_iter().map(|t| (t, None)))
        .chain(
            crate::other::dfly::dump_warnings(v)
                .into_iter()
                .map(|t| (t, None)),
        )
        .collect()
}

/// `dump`'s warning that load will refuse N, unless given ACCEPT.
fn refusal_ahead(n: &Named, accept: Option<&str>) -> String {
    // autorewritten
    let unless = accept.map_or_else(String::new, |a| format!(" unless given {a} {}", n.name));
    let (why, refuses, fix) = if let Some(ty) = &n.foreign {
        (
            format!("its {ty} is another system's, and FreeBSD can't make one"),
            "refuses",
            "move those files to a UFS or a FAT".to_string(),
        )
    } else if n.detached {
        (
            "its GELI provider isn't attached, so what is on it isn't known".to_string(),
            "refuses",
            "attach it (geli attach)".to_string(),
        )
    } else {
        (
            n.lacks().to_string(),
            "can't make that filesystem again, and refuses",
            source_fix(n),
        )
    };
    format!(
        "{}: {why}, though {}: bko-holt load {refuses} this layout{unless}; {fix}, then dump and back up again",
        n.name,
        n.how()
    )
}

/// What to do on the source about N, on which nothing is recognised.
fn source_fix(n: &Named) -> String {
    // autorewritten
    if n.partitioned() {
        return n.partitioned_fix().to_string();
    }
    if !n.gpt {
        return "move those files to a filesystem it can make".to_string();
    }
    let whose = if n.array { "a disk's" } else { "a" };
    let move_them = format!("move those files to a filesystem on {whose} partition");
    if n.parts {
        // (Not to clear a table whose partitions may be in use.)
        return move_them;
    }
    let clear = super::unmakeable::clear_table(&n.dev, n.thing());
    format!("{clear}, or {move_them}")
}

/// What fstab's SPEC names in udev's directory DIR of /dev/disk/, if it is
/// a link there.
fn udev_link<'a>(spec: &'a str, dir: &str) -> Option<&'a str> {
    spec.strip_prefix("/dev/disk/")?.strip_prefix(dir)
}

/// Whether fstab's SPEC could name a whole disk: `UUID=`, `LABEL=` or a
/// path under /dev (by-id, by-uuid), not a swap file or a partition.
/// A kernel name is taken as it is: sdb1 and nvme0n1 both end in a number.
fn could_be_a_disk(spec: &str) -> bool {
    // autorewritten
    // by-id/, by-path/ and by-diskseq/ have a disk's partitions as `-partN`.
    let numbered = |name: &str| {
        name.rsplit_once("-part")
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let partition = ["by-partuuid/", "by-partlabel/"]
        .iter()
        .any(|dir| udev_link(spec, dir).is_some())
        || ["by-id/", "by-path/", "by-diskseq/"]
            .iter()
            .filter_map(|dir| udev_link(spec, dir))
            .any(numbered);
    // (So not PARTUUID= or PARTLABEL= either.)
    let maybe_disk = ["UUID=", "LABEL=", "/dev/"]
        .iter()
        .any(|p| spec.starts_with(p));
    maybe_disk && !partition
}

/// mkswap's options that give the swap made again the name fstab's SPEC
/// has for it, a space after them: `-U` for `UUID=` or udev's by-uuid/
/// link, `-L` for `LABEL=` or its by-label/ link; none for the disk's own
/// name (/dev/sdb, by-id/), which needs none.
fn mkswap_names(spec: &str) -> String {
    // autorewritten
    let name = |tag: &str, dir: &str| {
        if let Some(value) = spec.strip_prefix(tag) {
            let (libmount, systemd) = crate::report::tag_value(value);
            return Some(libmount.unwrap_or(systemd).to_string());
        }
        udev_link(spec, dir).map(crate::report::udev_decode)
    };
    let uuid = name("UUID=", "by-uuid/").map(|n| ("-U", n));
    let label = || name("LABEL=", "by-label/").map(|n| ("-L", n));
    match uuid.or_else(label) {
        Some((flag, name)) if !name.is_empty() => {
            format!("{flag} {} ", super::shell_quote(&name))
        }
        _ => String::new(),
    }
}

/// fstab's swap lines in V.
fn swap_lines(v: &Value) -> impl Iterator<Item = &Value> {
    let fstab = arr(v, &["storage", "fstab"]).iter();
    fstab.filter(|e| s(e, "type") == Some("swap"))
}

/// Whether device DEV of V itself was swap, by fstab or in use.
fn was_swap(v: &Value, dev: &str) -> bool {
    let mut in_use = arr(v, &["storage", "swaps"]).iter();
    swap_lines(v).any(|e| s(e, "resolves_to") == Some(dev))
        || in_use.any(|e| s(e, "device") == Some(dev))
}

/// What fstab names the swap on DEV by, a disk or array under a GPT: the
/// spec of its line.
fn swap_spec<'a>(v: &'a Value, dev: &str) -> Option<&'a str> {
    // autorewritten
    let its_line = swap_lines(v).find(|e| s(e, "resolves_to") == Some(dev));
    // udev names no UUID for a disk with a table and a swap, so a line by one
    // is tied to nothing: it is this disk's if it is the only one that could
    // be a disk's.
    let the_only_untied = || {
        let mut untied = swap_lines(v)
            .filter(|e| s(e, "resolves_to").is_none() && s(e, "spec").is_some_and(could_be_a_disk));
        untied.next().filter(|_| untied.next().is_none())
    };
    s(its_line.or_else(the_only_untied)?, "spec")
}

/// The note that DEV, a THING ("disk" or "array") that was swap, comes back
/// as none.  SPEC: what fstab names it by, if it does.
fn lost_swap_note(dev: &str, thing: &str, spec: Option<&str>) -> String {
    // autorewritten
    let still_named = spec.map_or_else(String::new, |x| {
        format!("; the restored fstab still names it ({x})")
    });
    // wipefs first: mkswap keeps a partition table it finds (even with -f, the
    // backup GPT at the disk's end), so the line would name nothing still.
    let names = spec.map_or_else(String::new, mkswap_names);
    let target = thing.to_uppercase();
    format!(
        "{dev}: it was swap on the {thing} itself, over a GPT with no partition, so the dump has that table and not the swap: it comes back as no swap{still_named}: make it again before booting the restored system (`wipefs -a {target}`, which clears the table that mkswap alone leaves, then `mkswap {names}{target}`), or take its line out if it has one"
    )
}

/// The note of what comes back of N with --accept-empty.  `IN_FSTAB`: the
/// restored fstab has a line for it.
fn accepted_note(n: &Named, in_fstab: bool) -> String {
    // autorewritten
    let todo = if n.partitioned() && n.array {
        Some("take the line out".to_string())
    } else if n.partitioned() {
        Some("name the partition in that line (or take the line out)".to_string())
    } else if in_fstab {
        Some(format!("make its {} (or take the line out)", n.fstype))
    } else {
        None
    };
    let line = todo.map_or_else(String::new, |todo| {
        format!("; the restored fstab still names it, so {todo} before booting the restored system")
    });
    format!(
        "--accept-empty: {} gets no filesystem and isn't mounted: what the backup has under {} is restored into the filesystem above{line}",
        n.name,
        n.mounts.join(", ")
    )
}

/// What comes of fstab's line for a device that load makes nothing on.
const MOUNT_FAILS: &str = "that mount would fail after the disks were rewritten";

/// Why the plan is refused for N, and the ways out.  WOULD: what would come
/// of its mount; NEWER: what to say of an older bko-holt's dump.
fn refusal(n: &Named, would: &str, newer: &str) -> String {
    // autorewritten
    let left_empty = or_accept_empty(n, "with it left empty and unmounted");
    let (lack, would, way_out) = if n.untold {
        (
            "the dump is by an older bko-holt, which didn't tell what is in GELI on a whole disk"
                .to_string(),
            Some(MOUNT_FAILS),
            format!("dump again with a newer bko-holt (the backup itself may stay){left_empty}"),
        )
    } else if let Some(ty) = &n.foreign {
        (
            format!("its {ty} is another system's, and FreeBSD can't make one"),
            Some(would),
            format!("move those files to a UFS or a FAT, then dump and back up again{left_empty}"),
        )
    } else if n.detached {
        (
            "its GELI provider wasn't attached when the dump was made, so what is on it isn't known"
                .to_string(),
            None,
            format!("attach it (geli attach), then dump and back up again{left_empty}"),
        )
    } else {
        // (With no partition in its table, a newer dump may be all it takes.)
        let newer = if n.gpt && !n.parts { newer } else { "" };
        (
            format!("{} (its content in the dump is null)", n.lacks()),
            Some(would),
            format!("{}{newer}", usual_way_out(n)),
        )
    };
    let and_would = would.map_or_else(String::new, |w| format!(", and {w}"));
    format!(
        "{}: {lack}, but {}: load would make no filesystem there{and_would}; {way_out}",
        n.name,
        n.how()
    )
}

/// What to do about N, on which nothing is recognised.
fn usual_way_out(n: &Named) -> String {
    // autorewritten
    if n.root() {
        return "/ can't be left out, so no flag allows this: move the system to a filesystem bko-holt load can make, then dump and back up again".to_string();
    }
    let (fix, how) = if n.partitioned() {
        (n.partitioned_fix(), "without that mount")
    } else {
        (
            "move those files to a filesystem bko-holt load can make (or stop mounting it)",
            "with it left empty and unmounted",
        )
    };
    format!(
        "{fix}, then dump and back up again{}",
        or_accept_empty(n, how)
    )
}

/// The flag that restores without N, the last of the ways out, and HOW it
/// does; nothing for `/`.
fn or_accept_empty(n: &Named, how: &str) -> String {
    if n.root() {
        return String::new();
    }
    format!(", or give --accept-empty {} to restore {how}", n.name)
}

impl Builder<'_> {
    /// The plan's problem for each of `named` on a disk being restored (or a
    /// disk with nothing at all on it, which gets no target), or
    /// with --accept-empty the note of what comes back instead, and its
    /// mount left out (`unmade`).  After `assemble`, which names what it
    /// makes.
    pub(crate) fn unrecognised_problems(&mut self) {
        // autorewritten
        let all = named(&self.layout.v);
        for n in &all {
            self.judge_unrecognised(n);
        }
        self.swap_under_gpt();
        self.unused_notes();
        let unplaced = self.unplaced_problems();
        // (Names no disk being restored here has aren't called wrong.)
        let names = all.iter().map(|n| &n.name).chain(&unplaced);
        let names: Vec<&str> = names.map(String::as_str).collect();
        let devs: Vec<&str> = all.iter().map(|n| n.dev.as_str()).collect();
        self.accept_empty_unknown(&names, &devs);
    }

    /// N's problem or note, if this plan is to say one.
    fn judge_unrecognised(&mut self, n: &Named) {
        // autorewritten
        // A disk with no table and nothing recognised gets no target
        // (layout.rs `used`): named all the same, it is judged here.
        let untargeted = n.whole && self.layout.disk(&n.dev).is_some_and(|d| !d.used);
        // Any other with no target, or something nothing here makes: said
        // elsewhere.  Raw volumes get their bytes in the restore stage.
        if (self.names.dev(&n.dev).is_none() && !untargeted) || self.is_raw_volume(&n.dev) {
            return;
        }
        let in_fstab = self.fstab_names(n);
        let asked = self.opts.accept_empty.iter();
        let asked: Vec<&String> = asked.filter(|a| **a == n.name || **a == n.dev).collect();
        if !n.root() && !asked.is_empty() {
            self.accepted.extend(asked.into_iter().cloned());
            self.unmade.insert(n.dev.clone());
            self.notes.push(accepted_note(n, in_fstab));
            return;
        }
        // DECISION(unrecognised-mounted-device): a device in use whose content bko-holt doesn't
        // know is refused until --accept-empty, and for / always. Alternative: leave it empty,
        // with a note. Default, not asked.
        let would = if untargeted {
            "as a disk with no partition table it would get no target either, its files restored into the filesystem above"
        } else if in_fstab {
            MOUNT_FAILS
        } else {
            "it would come back empty, its files on the filesystem above"
        };
        let text = refusal(n, would, super::unmakeable::newer(&self.layout.v));
        self.coded(
            Problem::new(ProblemCode::FsUnrecognised, text)
                .with("dev", n.name.as_str())
                .with("mount", n.mounts.first().cloned().unwrap_or_default())
                .with("type", n.fstype.as_str())
                .with("by", n.by.as_str()),
        );
    }

    /// Whether fstab has a line for N.  One the dump couldn't resolve (by
    /// UUID= with no udev to say whose) counts as the one for what was
    /// mounted there.
    fn fstab_names(&self, n: &Named) -> bool {
        let mut lines = arr(&self.layout.v, &["storage", "fstab"]).iter();
        n.by == By::Fstab
            || lines.any(|e| {
                e.get("resolves_to").is_none_or(Value::is_null)
                    && s(e, "file").is_some_and(|f| n.mounts.iter().any(|m| m == f))
            })
    }

    /// A note for each whole disk and md array being restored that was swap
    /// and has a GPT with no partition: the dump has that table alone
    /// (`under_gpt`), so it comes back as no swap.
    fn swap_under_gpt(&mut self) {
        // autorewritten
        let v = &self.layout.v;
        let disks = arr(v, &["storage", "disks"]).iter().map(|d| (d, "disk"));
        let arrays = arr(v, &["storage", "md_arrays"])
            .iter()
            .map(|d| (d, "array"));
        let notes: Vec<String> = disks
            .chain(arrays)
            .filter(|(d, _)| under_gpt(d, false))
            .filter_map(|(d, thing)| {
                let dev = s(d, "name").filter(|n| self.names.dev(n).is_some())?;
                was_swap(v, dev).then(|| lost_swap_note(dev, thing, swap_spec(v, dev)))
            })
            .collect();
        self.notes.extend(notes);
    }

    /// A note for each of `unused` on a disk being restored, unless another
    /// says it: `left_out`, `apart` of what has a name, `geom` of what a
    /// `FreeBSD` dump saw.
    fn unused_notes(&mut self) {
        // autorewritten
        let said = self.unknown_beside_freebsd();
        for u in unused(&self.layout.v) {
            let said_elsewhere = super::left_out::is(self.layout, &u.dev)
                || super::apart::named(self.layout, &u.dev).is_some()
                || said.contains(&u.dev);
            if !said_elsewhere && self.names.dev(&u.dev).is_some() {
                self.notes.push(format!(
                    "{}: nothing bko-holt recognises is on it and nothing the dump ties to it mounts it: it comes back as an empty {}",
                    u.name, u.what
                ));
            }
        }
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
    use crate::load::unmakeable::{clear_table, newer};
    use crate::load::{Parsed, Stage, parse_args};
    use std::slice::from_ref;

    // ---- dumps ----

    fn j(t: &str) -> Value {
        parse(t).unwrap_or_else(|_| panic!("{t}"))
    }

    fn read(path: &std::path::Path) -> Value {
        j(&std::fs::read_to_string(path).unwrap())
    }

    fn tests_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
    }

    fn corpus(name: &str) -> Value {
        read(&tests_dir().join("corpus").join(name).join("src.json"))
    }

    /// V with FIELDS put in it, each instead of what it has of that key.
    fn with(mut v: Value, fields: &str) -> Value {
        let Value::Obj(fields) = j(&format!("{{{fields}}}")) else {
            panic!("{fields}");
        };
        for (k, x) in fields {
            v.put(&k, x);
        }
        v
    }

    /// A dump of the disks DISKS and of LISTS (the rest of its storage).
    fn dump(disks: &str, lists: &str) -> Value {
        j(&format!(
            r#"{{"storage": {{"disks": [{disks}], {lists}}}}}"#
        ))
    }

    /// `dump`, of FreeBSD.
    fn freebsd(disks: &str, lists: &str) -> Value {
        let mut v = dump(disks, lists);
        v.put("os", j(r#"{"family": "freebsd"}"#));
        v
    }

    /// Disk sda, whose one partition is sda1, with the fields PART.
    fn sda1(part: &str) -> String {
        format!(r#"{{"name": "sda", "partitions": [{{"name": "sda1", {part}}}]}}"#)
    }

    /// Nothing recognised.
    const NONE: &str = r#""content": null"#;

    /// The entry of device NAME in V, for changing.
    fn dev<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
        // autorewritten
        fn find<'a>(v: &'a mut Value, name: &str) -> Option<&'a mut Value> {
            if v.get_str("name") == Some(name) {
                return Some(v);
            }
            match v {
                Value::Obj(o) => o.iter_mut().find_map(|(_, x)| find(x, name)),
                Value::Arr(a) => a.iter_mut().find_map(|x| find(x, name)),
                _ => None,
            }
        }
        find(v.get_mut("storage").unwrap(), name).unwrap()
    }

    /// Storage's list NAME in V, made if it isn't there.
    fn list<'a>(v: &'a mut Value, name: &str) -> &'a mut Vec<Value> {
        let storage = v.get_mut("storage").unwrap();
        if storage.get_arr(name).is_none() {
            storage.put(name, Value::Arr(Vec::new()));
        }
        storage.get_mut(name).and_then(Value::as_array_mut).unwrap()
    }

    fn add(v: &mut Value, name: &str, entry: &str) {
        list(v, name).push(j(entry));
    }

    /// The entry that was added last to storage's list NAME in V.
    fn last<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
        list(v, name).last_mut().unwrap()
    }

    /// Adds PART to disk NAME's list KEY of partitions.
    fn add_part(v: &mut Value, name: &str, key: &str, part: &str) {
        let parts = dev(v, name).get_mut(key).and_then(Value::as_array_mut);
        parts.unwrap().push(j(part));
    }

    /// Adds fstab's line for DEV ("null": the dump couldn't resolve it).
    fn line(v: &mut Value, dev: &str, file: &str, ty: &str, options: &str) {
        // autorewritten
        let on = if dev == "null" {
            dev.to_string()
        } else {
            format!(r#""{dev}""#)
        };
        add(
            v,
            "fstab",
            &format!(
                r#"{{"spec": "/dev/{dev}", "file": "{file}", "type": "{ty}", "options": "{options}", "freq": 0, "passno": 0, "resolves_to": {on}}}"#
            ),
        );
    }

    fn mounted(v: &mut Value, dev: &str, at: &str, ty: &str) {
        let entry = format!(
            r#"{{"target": "{at}", "source": "/dev/{dev}", "fstype": "{ty}", "device": "{dev}"}}"#
        );
        add(v, "mounts", &entry);
    }

    fn backed_up(v: &mut Value, dev: &str, at: &str, ty: &str) {
        let entry = format!(
            r#"{{"path": "{at}", "from": "{at}", "device": "{dev}", "fstype": "{ty}", "source": "/dev/{dev}", "subvol": null}}"#
        );
        add(v, "backup_sources", &entry);
    }

    /// Takes every entry of V for DEV out of LISTS.
    fn unlist(v: &mut Value, dev: &str, lists: &[&str]) {
        for name in lists {
            list(v, name).retain(|e| {
                e.get_str("resolves_to") != Some(dev) && e.get_str("device") != Some(dev)
            });
        }
    }

    const NO_TABLE: &str = r#""partition_table": null"#;
    const GPT_ALONE: &str = r#""partition_table": {"type": "gpt"}"#;

    /// A dump whose one device is x0, a KIND ("disk", "array") with FIELDS and
    /// nothing recognised on it, which fstab mounts at /x with OPTIONS.
    fn x0(kind: &str, fields: &str, options: &str) -> Value {
        // autorewritten
        let mut v = dump("", r#""md_arrays": []"#);
        let list = if kind == "disk" { "disks" } else { "md_arrays" };
        add(
            &mut v,
            list,
            &format!(r#"{{"name": "x0", {NONE}, {fields}}}"#),
        );
        line(&mut v, "x0", "/x", "btrfs", options);
        v
    }

    /// rocky10-lvm with a second disk, vdz, with nothing recognised on it, and
    /// its TABLE and PARTS.
    fn with_vdz(table: &str, parts: &str) -> Value {
        let mut v = corpus("rocky10-lvm");
        let vdz = format!(
            r#"{{"name": "vdz", "kind": "disk", "size_bytes": 1048576000, "logical_sector_size": 512, "partition_table": {table}, "partitions": [{parts}], "content": null}}"#
        );
        add(&mut v, "disks", &vdz);
        v
    }

    const GPT: &str = r#"{"type": "gpt", "sector_size": 512, "uuid": "bc000000-0000-4000-8000-0000000000aa", "first_usable_lba": 34, "last_usable_lba": 2047966}"#;
    const VDZ1: &str = r#"{"name": "vdz1", "number": 1, "start_lba": 2048, "sectors": 2048, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "uuid": "bc000000-0000-4000-8000-0000000000ab", "content": {"type": "ext4", "uuid": "bc000000-0000-4000-8000-0000000000ac"}}"#;

    /// fedora44-raid, whose md127 (/boot) has a GPT with PARTS and nothing
    /// recognised on itself.
    fn array_under_gpt(parts: &str) -> Value {
        let mut v = corpus("fedora44-raid");
        let md = dev(&mut v, "md127");
        md.put("content", Value::Null);
        md.put("partition_table", j(GPT));
        md.put("partitions", j(&format!("[{parts}]")));
        v
    }

    /// openbsd8 with a GEFS-like sd0d at /data: nothing recognised on it.
    fn openbsd_gefs() -> Value {
        // autorewritten
        let mut v = corpus("openbsd8");
        add_part(
            &mut v,
            "sd0",
            "label_partitions",
            r#"{"name": "sd0d", "letter": "d", "start_lba": 33554432, "sectors": 2048, "start_bytes": 17179869184, "size_bytes": 1048576, "fstype": "4.2BSD", "content": null, "mounted_at": ["/data"]}"#,
        );
        line(&mut v, "sd0d", "/data", "gefs", "rw");
        mounted(&mut v, "sd0d", "/data", "gefs");
        v
    }

    /// freebsd15-geli-ufs with a ninth partition, of the fields PART.
    fn vtbd0p9(part: &str) -> Value {
        let mut v = corpus("freebsd15-geli-ufs");
        let part = format!(
            r#"{{"name": "vtbd0p9", "number": 9, "type": "516e7cb6-6ecf-11d6-8ff8-00022d09712b", "uuid": "bc000000-0000-4000-8000-000000000009", "start_lba": 40, "sectors": 8, {part}}}"#
        );
        add_part(&mut v, "vtbd0", "partitions", &part);
        v
    }

    // ---- plans ----

    /// The plan of V with ARGS, every disk it uses but WITHOUT mapped.
    fn plan_without(v: &Value, args: &[&str], without: &str) -> Built {
        // autorewritten
        let layout = Layout::from_json(v.clone()).unwrap();
        let used = layout.disks.iter().filter(|d| d.used && d.name != without);
        let targets = ('q'..='z').map(|c| format!("sd{c}"));
        let m = Mapping {
            pairs: used.map(|d| d.name.clone()).zip(targets).collect(),
            ..Mapping::default()
        };
        let mut all = vec!["l.json".to_string()];
        all.extend(args.iter().map(ToString::to_string));
        let Ok(Parsed::Run(o)) = parse_args(&all) else {
            panic!("{args:?}");
        };
        commands::build(&layout, &o, &m)
    }

    fn plan(v: &Value, args: &[&str]) -> Built {
        plan_without(v, args, "")
    }

    fn refused(b: &Built) -> Vec<Problem> {
        let all = b.coded_problems().0.into_iter();
        all.filter(|p| p.code == ProblemCode::FsUnrecognised)
            .collect()
    }

    fn texts(b: &Built) -> Vec<String> {
        refused(b).into_iter().map(|p| p.text).collect()
    }

    /// The one refusal in the plan of V.
    fn refusal_of(v: &Value) -> String {
        let all = texts(&plan(v, &[]));
        assert_eq!(all.len(), 1, "{all:#?}");
        all.into_iter().next().unwrap()
    }

    /// B's notes that start with START.
    fn notes<'a>(b: &'a Built, start: &str) -> Vec<&'a str> {
        let all = b.notes.iter().map(String::as_str);
        all.filter(|n| n.starts_with(start)).collect()
    }

    /// B's problems with the flag itself: a name that is wrong.
    fn flag_problems(b: &Built) -> Vec<&str> {
        let all = b.problems.iter().map(String::as_str);
        all.filter(|p| p.starts_with("--accept-empty")).collect()
    }

    /// The one note on the device accepted as empty by NAMES (split at spaces)
    /// in the plan of V, which then refuses nothing of the kind.
    fn accepted_note_of(v: &Value, names: &str) -> String {
        let args = names.split(' ').flat_map(|n| ["--accept-empty", n]);
        let b = plan(v, &args.collect::<Vec<_>>());
        assert_eq!(texts(&b), [""; 0]);
        assert_eq!(flag_problems(&b), [""; 0]);
        let n = notes(&b, "--accept-empty: ");
        assert_eq!(n.len(), 1, "{n:#?}");
        n[0].to_string()
    }

    fn mounts(b: &Built) -> Vec<String> {
        b.stage(Stage::Mount).iter().map(Cmd::shell).collect()
    }

    const FAILS: &str = "that mount would fail after the disks were rewritten";
    const EMPTY: &str = "it would come back empty, its files on the filesystem above";

    /// load's refusal of DEV, whose content is null: what the dump LACKS, HOW
    /// it is mounted, what WOULD come of that, and the way out.
    fn refusal_text(dev: &str, lacks: &str, how: &str, would: &str, way_out: &str) -> String {
        format!(
            "{dev}: {lacks} (its content in the dump is null), but {how} from it: load would make no filesystem there, and {would}; {way_out}"
        )
    }

    /// The usual way out for DEV.
    fn move_files(dev: &str) -> String {
        format!(
            "move those files to a filesystem bko-holt load can make (or stop mounting it), then dump and back up again, or give --accept-empty {dev} to restore with it left empty and unmounted"
        )
    }

    /// The note on DEV accepted as empty, mounted AT; TODO: what to do about
    /// fstab's line, if it has one.
    fn accepted_text(dev: &str, at: &str, todo: Option<&str>) -> String {
        let line = todo.map_or(String::new(), |todo| {
            format!(
                "; the restored fstab still names it, so {todo} before booting the restored system"
            )
        });
        format!(
            "--accept-empty: {dev} gets no filesystem and isn't mounted: what the backup has under {at} is restored into the filesystem above{line}"
        )
    }

    // ---- what a Named says of itself ----

    /// DEV as `named` has it for one entry by BY at MOUNTS, a partition.
    fn of(dev: &str, by: By, mounts: &[&str], fstype: &str) -> Named {
        // autorewritten
        Named {
            dev: dev.to_string(),
            name: dev.to_string(),
            by,
            mounts: mounts.iter().map(ToString::to_string).collect(),
            fstype: fstype.to_string(),
            whole: false,
            gpt: false,
            parts: false,
            unmounted: by == By::Fstab,
            detached: false,
            untold: false,
            foreign: None,
            array: false,
        }
    }

    #[test]
    fn by_and_how() {
        // autorewritten
        for (by, word, how) in [
            (By::Fstab, "fstab", "fstab mounts /a, /b (ffs) from it"),
            (By::Mounted, "mounted", "/a, /b (ffs) was mounted from it"),
            (
                By::Backup,
                "backup_sources",
                "the backup reads /a, /b (ffs) from it",
            ),
        ] {
            assert_eq!(by.as_str(), word);
            assert_eq!(of("x", by, &["/a", "/b"], "ffs").how(), how);
        }
    }

    #[test]
    fn root_is_root_at_any_place() {
        for (mounts, root) in [
            (&["/"][..], true),
            (&["/a", "/"], true),
            (&["/a", "/root"], false),
        ] {
            assert_eq!(of("x", By::Fstab, mounts, "ffs").root(), root, "{mounts:?}");
        }
    }

    const NOTHING: &str = "nothing bko-holt recognises is on it";
    const DISK_WITH_PARTS: &str =
        "it has a GPT with partitions, and a dump looks for no filesystem on such a disk itself";
    const ARRAY_WITH_PARTS: &str =
        "it has a GPT with partitions, and a dump looks for no filesystem on such an array itself";
    const OLD_GPT_DISK: &str = "it has a GPT, an older one's remains most likely, so the dump has that table and nothing of what is on the disk itself";
    const OLD_GPT_ARRAY: &str = "it has a GPT, an older one's remains most likely, so the dump has that table and nothing of what is on the array itself";
    const FIX_DISK_LINE: &str = "name the partition in that line if one is meant, take the line out if it is left over, or, if there is a filesystem on the disk itself, move its files to one on a partition";
    const FIX_ARRAY_LINE: &str = "take the line out if it is left over, or, if there is a filesystem on the array itself, move its files to one on a disk's partition";

    #[test]
    fn what_the_dump_lacks() {
        // autorewritten
        // (gpt, parts, unmounted, array)
        for (gpt, parts, unmounted, array, lacks) in [
            (false, false, true, false, NOTHING),
            (false, false, false, true, NOTHING),
            (true, true, true, false, DISK_WITH_PARTS),
            (true, true, true, true, ARRAY_WITH_PARTS),
            (true, true, false, false, OLD_GPT_DISK),
            (true, true, false, true, OLD_GPT_ARRAY),
            (true, false, true, false, OLD_GPT_DISK),
            (true, false, true, true, OLD_GPT_ARRAY),
        ] {
            let n = Named {
                gpt,
                parts,
                unmounted,
                array,
                ..of("x", By::Fstab, &["/a"], "ffs")
            };
            let what = format!("{n:?}");
            assert_eq!(n.lacks(), lacks, "{what}");
            assert_eq!(n.partitioned(), parts && unmounted, "{what}");
            let (thing, fix) = if array {
                ("array", FIX_ARRAY_LINE)
            } else {
                ("disk", FIX_DISK_LINE)
            };
            assert_eq!((n.thing(), n.partitioned_fix()), (thing, fix), "{what}");
        }
    }

    // ---- what counts as one ----

    #[test]
    fn s_and_arr() {
        let v = j(r#"{"a": "x", "n": 1, "l": {"m": [1, 2]}}"#);
        assert_eq!(
            (s(&v, "a"), s(&v, "n"), s(&v, "z")),
            (Some("x"), None, None)
        );
        assert_eq!(arr(&v, &["l", "m"]).len(), 2);
        assert_eq!(arr(&v, &["l", "z"]).len() + arr(&v, &["a"]).len(), 0);
    }

    #[test]
    fn types_that_need_a_filesystem() {
        // autorewritten
        let need = "ext4 ufs ffs gefs reiserfs squashfs fuse fuseblk erofs raw";
        let need_none = "swap zfs none ignore mfs devfs fdesc fdescfs procfs linprocfs \
            linsysfs kernfs ptyfs nullfs null lofs unionfs union nfs nfs4 cifs smbfs smb3 \
            sshfs fuse.sshfs 9p virtiofs ceph glusterfs fuse.glusterfs tmpfs proc overlay";
        for (types, needs) in [(need, true), (need_none, false)] {
            for t in types.split(' ') {
                assert_eq!(needs_fs(t), needs, "{t}");
            }
        }
    }

    /// Systems whose tree is their own: nothing is named, nothing unused.
    #[test]
    fn own_trees() {
        // autorewritten
        let v = |boot: &str| {
            let mut v = dump(
                &sda1(r#""type": "0x83", "content": null"#),
                r#""mounts": [{"target": "/b", "fstype": "ext4", "device": "sda1"}]"#,
            );
            v.put("boot", j(boot));
            v
        };
        assert!(!own_tree(&v("{}")));
        assert_eq!(named(&v("{}")).len(), 1);
        for boot in [
            r#"{"steamos": {}}"#,
            r#"{"snapcore": {}}"#,
            r#"{"tinyhat": {}}"#,
            r#"{"puppy": {}}"#,
            r#"{"zimaos": {}}"#,
            r#"{"easyos": {}}"#,
            r#"{"sysupdate": {"kdelinux": {}}}"#,
        ] {
            let mut v = v(boot);
            assert!(own_tree(&v), "{boot}");
            assert_eq!(named(&v), [], "{boot}");
            v.get_mut("storage").unwrap().put("mounts", j("[]"));
            assert_eq!(unused(&v), [], "{boot}");
        }
    }

    /// Each reason a device may have no `content` and still be fine: whether
    /// one with these fields is blank as a partition, and as a whole disk.
    #[test]
    fn blank_devices() {
        // autorewritten
        let both = [
            r#""kind": "disk""#,
            r#""raw_partition": null"#,
            r#""partition_table": null"#,
            r#""partitions": []"#,
            r#""dm": {"target": "crypt", "crypt_type": "LUKS2"}"#,
        ];
        let only_whole = [
            // Its sector 0 is always read, and a loader's looks like an MBR.
            r#""boot_code": {"kind": "none"}"#,
            r#""partition_table": {"type": "dos"}"#,
            r#""partition_table": {"type": "mbr"}"#,
        ];
        let neither = [
            r#""content": {"type": "ext4"}"#,
            r#""kind": "rom""#,
            r#""kind": "floppy""#,
            r#""kind": "loop""#,
            r#""kind": "zram""#,
            r#""kind": "nbd""#,
            r#""kind": "ram""#,
            r#""raw_partition": {"image": "i"}"#,
            r#""raw_volume": {"image": "i"}"#,
            r#""esp_image": []"#,
            r#""softraid_volume": "sd1""#,
            r#""partition_table": {"type": "gpt"}"#,
            r#""partition_table": {"type": "sun"}"#,
            r#""partition_table": {"type": "dos"}, "partitions": [{}]"#,
            r#""label_partitions": [{"name": "a"}]"#,
            r#""dm": {"target": "crypt", "crypt_type": "PLAIN"}"#,
        ];
        for (all, part, whole) in [
            (&both[..], true, true),
            (&only_whole, false, true),
            (&neither, false, false),
        ] {
            for fields in all {
                let d = with(j(r#"{"content": null}"#), fields);
                let is = (blank(&d, false), blank(&d, true));
                assert_eq!(is, (part, whole), "{fields}");
            }
        }
        // No `content` key at all (a partitioned disk in some dumps).
        let d = j(r#"{"number": 1}"#);
        assert!(!blank(&d, false) && !blank(&d, true));
    }

    /// (A device's fields beside a GPT and a null content, whether it counts on
    /// Linux, and on another.)
    #[test]
    fn under_a_gpt() {
        // autorewritten
        let bare = j(&format!("{{{GPT_ALONE}, {NONE}}}"));
        for (fields, linux, other) in [
            ("", true, true),
            (r#""kind": "disk""#, true, true),
            (r#""kind": "md""#, true, true),
            (r#""kind": "loop""#, false, false),
            (r#""links": ["/dev/zvol/a/b"]"#, false, false),
            (r#""content": {"type": "ext4"}"#, false, false),
            (r#""partitions": [{}]"#, true, false),
            (r#""label_partitions": [{}]"#, true, false),
            (NO_TABLE, false, false),
            (r#""partition_table": {"type": "dos"}"#, false, false),
        ] {
            let d = with(bare.clone(), fields);
            let is = (under_gpt(&d, true), under_gpt(&d, false));
            assert_eq!(is, (linux, other), "{fields}");
        }
        // No `content` key at all.
        assert!(!under_gpt(&j(&format!("{{{GPT_ALONE}}}")), true));
    }

    #[test]
    fn options_and_noauto_lines_mounted_anyway() {
        // autorewritten
        let e = |file: &str, options: &str| {
            j(&format!(r#"{{"file": "{file}", "options": "{options}"}}"#))
        };
        assert!(has_option(&e("/a", "rw,noauto"), &["bind", "noauto"]));
        assert!(!has_option(&e("/a", "rw,noautox"), &["bind", "noauto"]));
        assert!(!has_option(&j("{}"), &["rw"]));
        for (file, options, anyway) in [
            ("/a", "noauto", false),
            ("/a", "noauto,x-systemd.automount", true),
            ("/boot", "noauto", true),
            ("/boot/efi", "noauto", true),
            ("/efi", "noauto", true),
            ("/efi/x", "noauto", false),
            ("/bootx", "noauto", false),
        ] {
            assert_eq!(
                mounted_anyway(&e(file, options)),
                anyway,
                "{file} {options}"
            );
        }
        assert!(!mounted_anyway(&j("{}")));
    }

    /// `FreeBSD`'s /dev/X.eli entries are about what is inside the provider.
    #[test]
    fn geli_goes_by_its_provider() {
        // autorewritten
        let (eli, plain) = (j(r#"{"eli": true}"#), j(r#"{"eli": false}"#));
        let v = |geli: &str| {
            dump(
                &sda1(&format!(r#""content": {{"type": "geli"}}{geli}"#)),
                r#""mounts": []"#,
            )
        };
        let told = v(r#", "geli": {"provider": "sda1.eli", "content": null}"#);
        let untold = v("");
        assert_eq!(provider(&told, &eli, "sda1"), "sda1.eli");
        assert_eq!(provider(&told, &plain, "sda1"), "sda1");
        assert_eq!(provider(&told, &j("{}"), "sda1"), "sda1");
        assert_eq!(provider(&told, &eli, "sdx"), "sdx");
        assert_eq!(provider(&untold, &eli, "sda1"), "sda1");

        let part = |v| device_in(v, "sda1").unwrap().clone();
        assert!(untold_geli(&part(&untold), &eli));
        assert!(!untold_geli(&part(&untold), &plain));
        assert!(!untold_geli(&part(&told), &eli));
        assert!(!untold_geli(&j(r#"{"content": {"type": "ufs"}}"#), &eli));
    }

    // ---- those that something names ----

    /// No dump that restores today is touched: nothing named, nothing said.
    #[test]
    fn the_corpus_has_none() {
        // autorewritten
        let dirs = std::fs::read_dir(tests_dir().join("corpus")).unwrap();
        let mut files: Vec<_> = dirs
            .map(|e| e.unwrap().path().join("src.json"))
            .filter(|p| p.is_file())
            .collect();
        files.push(tests_dir().join("fixtures/microos-fresh.json"));
        files.push(tests_dir().join("fixtures/aeon-synthetic.json"));
        assert!(files.len() > 90, "{}", files.len());
        for p in files {
            let v = read(&p);
            assert_eq!(named(&v), [], "{}", p.display());
            assert_eq!(unused(&v), [], "{}", p.display());
            assert_eq!(dump_notes(&v), [""; 0], "{}", p.display());
        }
    }

    #[test]
    fn an_lv_is_called_by_vg_and_lv() {
        for (d, name) in [
            (r#"{"dm": {"vg": "pve", "lv": "data"}}"#, "pve/data"),
            (r#"{"dm": {"vg": "pve"}}"#, "dm-1"),
            (r#"{"dm": {"lv": "data"}}"#, "dm-1"),
            ("{}", "dm-1"),
        ] {
            assert_eq!(called(&j(d), "dm-1"), name, "{d}");
        }
    }

    /// What one entry makes of a partition, and more of them add: their
    /// places, each once, and that it was mounted.
    #[test]
    fn entries_of_one_device_are_one() {
        // autorewritten
        let mut v = dump(&sda1(NONE), r#""fstab": []"#);
        backed_up(&mut v, "sda1", "/a", "x3");
        backed_up(&mut v, "sda1", "/a/c", "x3");
        assert_eq!(named(&v), [of("sda1", By::Backup, &["/a", "/a/c"], "x3")]);
        mounted(&mut v, "sda1", "/b", "x2");
        assert_eq!(
            named(&v),
            [of("sda1", By::Mounted, &["/b", "/a", "/a/c"], "x2")]
        );
        line(&mut v, "sda1", "/a", "x1", "rw");
        let all = of("sda1", By::Fstab, &["/a", "/b", "/a/c"], "x1");
        assert_eq!(
            named(&v),
            [Named {
                unmounted: false,
                ..all
            }]
        );
        for name in ["mounts", "backup_sources"] {
            list(&mut v, name).clear();
        }
        line(&mut v, "sda1", "/d", "x4", "rw");
        assert_eq!(named(&v), [of("sda1", By::Fstab, &["/a", "/d"], "x1")]);
    }

    /// fstab's come first, then the mounts', then the backup's.
    #[test]
    fn the_order_of_named() {
        // autorewritten
        let parts =
            ["sda1", "sda2", "sda3", "sda4"].map(|n| format!(r#"{{"name": "{n}", {NONE}}}"#));
        let mut v = dump(
            &format!(r#"{{"name": "sda", "partitions": [{}]}}"#, parts.join(", ")),
            r#""fstab": []"#,
        );
        backed_up(&mut v, "sda1", "/1", "a");
        mounted(&mut v, "sda2", "/2", "b");
        line(&mut v, "sda4", "/4", "d", "rw");
        line(&mut v, "sda3", "/3", "c", "rw");
        assert_eq!(
            named(&v),
            [
                of("sda4", By::Fstab, &["/4"], "d"),
                of("sda3", By::Fstab, &["/3"], "c"),
                of("sda2", By::Mounted, &["/2"], "b"),
                of("sda1", By::Backup, &["/1"], "a"),
            ]
        );
    }

    /// Entries that say nothing of a filesystem on a device of the dump: each
    /// list's plain entry is named, and not with any of these in it.
    #[test]
    fn entries_passed_over() {
        // autorewritten
        let fstab = r#""file": "/x", "type": "ext4", "resolves_to": "sda1""#;
        let mounts = r#""target": "/x", "fstype": "ext4", "device": "sda1""#;
        let backup = r#""path": "/x", "fstype": "ext4", "device": "sda1""#;
        let count = |name: &str, field: &str| {
            let plain = match name {
                "fstab" => fstab,
                "mounts" => mounts,
                _ => backup,
            };
            let mut v = dump(&sda1(NONE), r#""fstab": []"#);
            list(&mut v, name).push(with(j(&format!("{{{plain}}}")), field));
            named(&v).len()
        };
        for (name, taken) in [
            ("fstab", r#""options": "noauto,nofail""#),
            ("fstab", r#""type": "squashfs""#),
            ("mounts", r#""options": "bind""#),
            ("backup_sources", r#""from": "/x""#),
        ] {
            assert_eq!(count(name, taken), 1, "{name} {taken}");
        }
        for (name, passed) in [
            ("fstab", r#""options": "bind""#),
            ("fstab", r#""options": "ro,rbind""#),
            ("fstab", r#""options": "move""#),
            ("fstab", r#""file": "none""#),
            ("fstab", r#""file": null"#),
            ("fstab", r#""type": "swap""#),
            ("fstab", r#""type": null"#),
            ("fstab", r#""resolves_to": null"#),
            ("fstab", r#""resolves_to": "sdb1""#),
            ("mounts", r#""alias_of": "/a""#),
            ("mounts", r#""fstype": "zfs""#),
            ("mounts", r#""device": null"#),
            ("backup_sources", r#""fstype": "raw""#),
            ("backup_sources", r#""path": "x""#),
        ] {
            assert_eq!(count(name, passed), 0, "{name} {passed}");
        }
        let mut known = dump(&sda1(r#""content": {"type": "ext4"}"#), r#""fstab": []"#);
        line(&mut known, "sda1", "/x", "ext4", "rw");
        assert_eq!(named(&known), []);
    }

    /// A line on a whole disk that the boot does without is no reason, unless
    /// something else names the disk: (its options, at /x; how many it names
    /// with no table, and with a GPT).
    #[test]
    fn whole_disks_that_the_boot_does_without() {
        // autorewritten
        for (options, blank, gpt) in [
            ("defaults", 1, 1),
            ("noauto", 0, 0),
            ("ro,nofail", 0, 1),
            ("noauto,x-systemd.automount", 0, 1),
        ] {
            for (table, n) in [(NO_TABLE, blank), (GPT_ALONE, gpt)] {
                let mut v = x0("disk", table, options);
                assert_eq!(named(&v).len(), n, "{options} {table}");
                mounted(&mut v, "x0", "/y", "btrfs");
                let places: &[&str] = if n == 1 { &["/x", "/y"] } else { &["/y"] };
                assert_eq!(named(&v)[0].mounts, places, "{options} {table}");
            }
        }
        // A mount's options are no line's.
        let mut v = x0("disk", NO_TABLE, "noauto");
        mounted(&mut v, "x0", "/x", "btrfs");
        last(&mut v, "mounts").put("options", "noauto,nofail");
        assert_eq!(named(&v).len(), 1);
        // An array with a GPT likewise; one without is no removable drive.
        assert_eq!(named(&x0("array", NO_TABLE, "noauto")).len(), 1);
        assert_eq!(named(&x0("array", GPT_ALONE, "noauto")), []);
    }

    #[test]
    fn whole_disks_and_arrays() {
        // autorewritten
        let parts = format!(r#"{GPT_ALONE}, "partitions": [{{"name": "x0p1"}}]"#);
        let label = format!(r#"{GPT_ALONE}, "label_partitions": [{{"name": "x0a"}}]"#);
        for (fields, gpt, has_parts) in [
            (NO_TABLE, false, false),
            (GPT_ALONE, true, false),
            (&parts, true, true),
            (&label, true, true),
        ] {
            for kind in ["disk", "array"] {
                let n = Named {
                    whole: kind == "disk",
                    gpt,
                    parts: has_parts,
                    array: gpt && kind == "array",
                    ..of("x0", By::Fstab, &["/x"], "btrfs")
                };
                assert_eq!(named(&x0(kind, fields, "rw")), [n], "{kind} {fields}");
            }
        }

        // In a partition's own fields a GPT is no reason.
        let mut v = dump(&sda1(&format!("{GPT_ALONE}, {NONE}")), r#""fstab": []"#);
        line(&mut v, "sda1", "/x", "btrfs", "rw");
        assert_eq!(named(&v), []);

        // Off Linux, not with partitions in the table; on GNOME OS, neither.
        let count =
            |system: &str, fields: &str| named(&with(x0("disk", fields, "rw"), system)).len();
        let freebsd = r#""os": {"family": "freebsd"}"#;
        assert_eq!(count(freebsd, GPT_ALONE), 1);
        assert_eq!(count(freebsd, &parts), 0);
        let gnome = r#""boot": {"sysupdate": {"gnomeos": {}}}"#;
        assert_eq!(count(gnome, GPT_ALONE), 0);
        assert_eq!(count(gnome, NO_TABLE), 1);
    }

    /// Debian's fstab names floppy and CD drives, which may be listed with
    /// no `content`; loop and zram are no restore's either.
    #[test]
    fn removable_media_are_not_named() {
        // autorewritten
        for kind in ["rom", "floppy", "loop", "zram", "nbd", "ram"] {
            let mut v = with_vdz("null", "");
            line(&mut v, "vdz", "/data", "ext4", "defaults");
            mounted(&mut v, "vdz", "/data", "ext4");
            assert_eq!(named(&v).len(), 1);
            dev(&mut v, "vdz").put("kind", kind);
            assert_eq!(named(&v), [], "{kind}");
            assert_eq!(texts(&plan(&v, &[])), Vec::<String>::new(), "{kind}");
        }
    }

    /// `FreeBSD`'s own: another system's filesystem, if it was mounted, and
    /// GELI, by what is inside.
    #[test]
    fn foreign_untold_and_detached() {
        // autorewritten
        let ext4 = sda1(r#""content": {"type": "ext4"}"#);
        let mut v = freebsd(&ext4, r#""fstab": []"#);
        line(&mut v, "sda1", "/l", "ext2fs", "rw");
        assert_eq!(named(&v), []);
        mounted(&mut v, "sda1", "/l", "ext2fs");
        let n = Named {
            foreign: Some("ext4".to_string()),
            unmounted: false,
            ..of("sda1", By::Fstab, &["/l"], "ext2fs")
        };
        assert_eq!(named(&v), [n]);

        let geli = |geli: &str, eli: bool| {
            let part = sda1(&format!(r#""content": {{"type": "geli"}}{geli}"#));
            named(&freebsd(
                &part,
                &format!(
                    r#""fstab": [{{"file": "/s", "type": "ufs", "resolves_to": "sda1", "eli": {eli}}}]"#
                ),
            ))
        };
        let untold = Named {
            untold: true,
            ..of("sda1", By::Fstab, &["/s"], "ufs")
        };
        assert_eq!(geli("", true), [untold]);
        assert_eq!(geli("", false), []);
        let inside = of("sda1.eli", By::Fstab, &["/s"], "ufs");
        let shut = r#", "geli": {"provider": "sda1.eli", "attached": false, "content": null}"#;
        let open = shut.replace("false", "true");
        assert_eq!(geli(&open, true), from_ref(&inside));
        assert_eq!(geli(&open.replace("null", r#"{"type": "ufs"}"#), true), []);
        assert_eq!(
            geli(shut, true),
            [Named {
                detached: true,
                ..inside
            }]
        );
    }

    // ---- those that nothing names ----

    /// How many are unused of one partition of type TY on V's kind of system.
    fn unused_of(system: fn(&str, &str) -> Value, ty: &str) -> usize {
        let part = sda1(&format!(r#""type": "{ty}", "content": null"#));
        unused(&system(&part, r#""mounts": []"#)).len()
    }

    /// On Linux one of any type is unused, another system's too (Apple APFS,
    /// a BSD's slice), but not one with nothing to back up by its type
    /// (Microsoft reserved, swap).
    #[test]
    fn unused_partition_types_on_linux() {
        // autorewritten
        for ty in [
            "7c3457ef-0000-11aa-aa11-00306543ecac",
            "48465300-0000-11AA-AA11-00306543ECAC",
            crate::parttable::MS_BASIC_DATA,
            "0xa6",
            "0x83",
        ] {
            assert_eq!(unused_of(dump, ty), 1, "{ty}");
        }
        for ty in NOTHING_TO_BACK_UP {
            assert_eq!(unused_of(dump, ty), 0, "{ty}");
            assert_eq!(unused_of(dump, &ty.to_uppercase()), 0, "{ty}");
        }
        assert_eq!(unused(&dump(&sda1(NONE), r#""mounts": []"#)), []);
    }

    /// On a BSD only those that are there to hold files: not an empty swap,
    /// boot or ZFS one of either's types.
    #[test]
    fn unused_partition_types_on_a_bsd() {
        // autorewritten
        for ty in [
            "0fc63daf-8483-4772-8e79-3d69d8477de4",
            "933ac7e1-2eb4-4f13-b844-0e14e2aef915",
            "3b8f8425-20e0-4f3b-907f-1a25a76f98e8",
            "bc13c2ff-59e6-4262-a352-b275fd6f7172",
            "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7",
            "516e7cb6-6ecf-11d6-8ff8-00022d09712b",
            "516E7CB6-6ECF-11D6-8FF8-00022D09712B",
            "0394ef8b-237e-11e1-b4b3-e89a8f7fc3a7",
            "0x83",
            "0x07",
        ] {
            assert_eq!(unused_of(freebsd, ty), 1, "{ty}");
        }
        for ty in [
            crate::other::freebsd::FREEBSD_BOOT,
            "516e7cb5-6ecf-11d6-8ff8-00022d09712b",
            "516e7cba-6ecf-11d6-8ff8-00022d09712b",
            crate::other::freebsd::MIDNIGHTBSD_BOOT,
            "85d5e45b-237c-11e1-b4b3-e89a8f7fc3a7",
            "85d5e45d-237c-11e1-b4b3-e89a8f7fc3a7",
            "7c3457ef-0000-11aa-aa11-00306543ecac",
            "0xa5",
        ] {
            assert_eq!(unused_of(freebsd, ty), 0, "{ty}");
        }
    }

    /// Their order: each disk's partitions, then its disklabel's, the
    /// softraid volumes', the arrays, the LVs.
    #[test]
    fn unused_ones_in_order() {
        // autorewritten
        let part = |n: &str| format!(r#"{{"name": "{n}", "type": "0x83", {NONE}}}"#);
        let label = |n: &str, ty: &str| format!(r#"{{"name": "{n}", "fstype": "{ty}", {NONE}}}"#);
        let v = dump(
            &format!(
                r#"{{"name": "sd0", "label_partitions": [{}, {}, {}, {}, {}], "partitions": [{}]}}, {{"name": "sd1", "partitions": [{}]}}"#,
                label("sd0a", "4.2BSD"),
                label("sd0b", "swap"),
                label("sd0d", "hammer2"),
                label("sd0e", "ext2fs"),
                label("sd0f", "MSDOS"),
                part("sd0i"),
                part("sd1i"),
            ),
            &format!(
                r#""dm_devices": [{{"name": "dm-0", {NONE}, "dm": {{"vg": "v", "lv": "l"}}}}, {{"name": "dm-1", {NONE}, "dm": {{"target": "crypt"}}}}],
                "md_arrays": [{{"name": "md0", {NONE}}}],
                "softraid_volumes": [{{"name": "sd2", "label_partitions": [{}]}}]"#,
                label("sd2a", "4.2BSD")
            ),
        );
        let got = unused(&v);
        let got: Vec<_> = got
            .iter()
            .map(|u| (u.dev.as_str(), u.name.as_str(), u.what))
            .collect();
        assert_eq!(
            got,
            [
                ("sd0i", "sd0i", "partition"),
                ("sd0a", "sd0a", "partition"),
                ("sd0d", "sd0d", "partition"),
                ("sd0e", "sd0e", "partition"),
                ("sd1i", "sd1i", "partition"),
                ("sd2a", "sd2a", "partition"),
                ("md0", "md0", "volume"),
                ("dm-0", "v/l", "volume"),
            ]
        );
    }

    /// Every way for a partition to be in use, though it holds no filesystem
    /// (an XFS log).
    #[test]
    fn devices_in_use_are_not_unused() {
        // autorewritten
        let part = sda1(r#""type": "0x83", "content": null"#);
        let is_unused = |lists: &str| unused(&dump(&part, lists)).iter().any(|u| u.dev == "sda1");
        assert!(is_unused(r#""fstab": [{"resolves_to": "sda2"}]"#));
        for lists in [
            r#""fstab": [{"resolves_to": "sda1"}]"#,
            r#""crypttab": [{"resolves_to": "sda1"}]"#,
            r#""dmcrypt": {"entries": [{"resolves_to": "sda1"}]}"#,
            r#""mounts": [{"device": "sda1"}]"#,
            r#""swaps": [{"device": "sda1"}]"#,
            r#""backup_sources": [{"device": "sda1"}]"#,
            r#""xfs_external_logs": [{"log_device": "sda1"}]"#,
            r#""dm_devices": [{"name": "dm-0", "slaves": ["sda1"]}]"#,
            r#""md_arrays": [{"name": "md0", "slaves": ["sda1"]}]"#,
            r#""md_arrays": [{"name": "md0", "md": {"members": [{"device": "sda1"}]}}]"#,
        ] {
            assert!(!is_unused(lists), "{lists}");
        }
    }

    /// Not LVM's hidden layers, nor a thin pool with no thin LVs, over its
    /// data and metadata.
    #[test]
    fn unused_volumes() {
        // autorewritten
        let lv = |name: &str, more: &str, slaves: &str| {
            format!(
                r#"{{"name": "{name}", {NONE}, "slaves": [{slaves}], "dm": {{"vg": "pve", "lv": "{name}"{more}}}}}"#
            )
        };
        let of = |all: &[String]| -> Vec<String> {
            let v = dump("", &format!(r#""dm_devices": [{}]"#, all.join(", ")));
            unused(&v).into_iter().map(|u| u.dev).collect()
        };
        assert_eq!(
            of(&[
                lv("a", "", ""),
                lv("b", r#", "lv_layer": null"#, r#""sda1""#)
            ]),
            ["a", "b"]
        );
        assert_eq!(of(&[lv("a", r#", "lv_layer": "tpool""#, "")]), [""; 0]);
        for layer in ["tdata", "tmeta"] {
            let hidden = lv("x", &format!(r#", "lv_layer": "{layer}""#), "");
            assert_eq!(of(&[lv("pool", "", r#""x""#), hidden]), [""; 0], "{layer}");
        }
        let cow = lv("x", r#", "lv_layer": "cow""#, "");
        assert_eq!(of(&[lv("snap", "", r#""x""#), cow]), ["snap"]);
    }

    // ---- dump's warnings ----

    const ACCEPT: Option<&str> = Some("--accept-empty");

    #[test]
    fn dump_warns() {
        // autorewritten
        let mut v = openbsd_gefs();
        let text = "sd0d: nothing bko-holt recognises is on it, though fstab mounts /data (gefs) from it: bko-holt load can't make that filesystem again, and refuses this layout unless given --accept-empty sd0d; move those files to a filesystem it can make, then dump and back up again";
        assert_eq!(dump_warnings(&v), [(text.to_string(), ACCEPT)]);
        v.put("privileged", false);
        let rootless =
            " (this dump ran without root and had only udev's records: dump again as root first)";
        assert_eq!(dump_warnings(&v), [(format!("{text}{rootless}"), ACCEPT)]);

        // No option answers it for /.
        let mut v = corpus("openbsd8");
        dev(&mut v, "sd0a").put("content", Value::Null);
        let text = "sd0a: nothing bko-holt recognises is on it, though fstab mounts / (ffs) from it: bko-holt load can't make that filesystem again, and refuses this layout; move those files to a filesystem it can make, then dump and back up again";
        assert_eq!(dump_warnings(&v), [(text.to_string(), None)]);
    }

    #[test]
    fn dump_warns_of_what_is_under_a_gpt() {
        // autorewritten
        let part = r#"{"name": "x0p1", "content": {"type": "ext4"}}"#;
        let check = |kind: &str, parts: &str, was_mounted: bool, lacks: &str, fix: &str| {
            let fields = format!(r#"{GPT_ALONE}, "partitions": [{parts}]"#);
            let mut v = x0(kind, &fields, "rw");
            if was_mounted {
                mounted(&mut v, "x0", "/x", "btrfs");
            }
            let text = format!(
                "x0: {lacks}, though fstab mounts /x (btrfs) from it: bko-holt load can't make that filesystem again, and refuses this layout unless given --accept-empty x0; {fix}, then dump and back up again"
            );
            assert_eq!(dump_warnings(&v), [(text, ACCEPT)], "{kind}");
        };
        check("disk", part, false, DISK_WITH_PARTS, FIX_DISK_LINE);
        check("array", part, false, ARRAY_WITH_PARTS, FIX_ARRAY_LINE);
        let to_disk = "move those files to a filesystem on a partition";
        let to_array = "move those files to a filesystem on a disk's partition";
        check("disk", part, true, OLD_GPT_DISK, to_disk);
        check("array", part, true, OLD_GPT_ARRAY, to_array);
        let clear = |thing: &str, to: &str| format!("{}, or {to}", clear_table("x0", thing));
        check("disk", "", true, OLD_GPT_DISK, &clear("disk", to_disk));
        check("array", "", false, OLD_GPT_ARRAY, &clear("array", to_array));
    }

    #[test]
    fn dump_warns_beside_freebsd() {
        // autorewritten
        let ext4 = sda1(r#""content": {"type": "ext4"}"#);
        let v = freebsd(
            &ext4,
            r#""mounts": [{"target": "/l", "fstype": "ext2fs", "device": "sda1"}]"#,
        );
        let text = "sda1: its ext4 is another system's, and FreeBSD can't make one, though /l (ext2fs) was mounted from it: bko-holt load refuses this layout unless given --accept-empty sda1; move those files to a UFS or a FAT, then dump and back up again";
        assert_eq!(dump_warnings(&v), [(text.to_string(), ACCEPT)]);

        let shut = sda1(
            r#""content": {"type": "geli"}, "geli": {"provider": "sda1.eli", "attached": false, "content": null}"#,
        );
        let mut v = freebsd(
            &shut,
            r#""fstab": [{"file": "/s", "type": "ufs", "resolves_to": "sda1", "eli": true}]"#,
        );
        let text = "sda1.eli: its GELI provider isn't attached, so what is on it isn't known, though fstab mounts /s (ufs) from it: bko-holt load refuses this layout unless given --accept-empty sda1.eli; attach it (geli attach), then dump and back up again";
        assert_eq!(dump_warnings(&v), [(text.to_string(), ACCEPT)]);
        list(&mut v, "fstab")[0].put("file", "/");
        let text = "sda1.eli: its GELI provider isn't attached, so what is on it isn't known, though fstab mounts / (ufs) from it: bko-holt load refuses this layout; attach it (geli attach), then dump and back up again";
        assert_eq!(dump_warnings(&v), [(text.to_string(), None)]);
    }

    /// rocky10-lvm with an md array md9, whose partitions md9p1 and md9p2 have
    /// nothing recognised on them.
    fn partitioned_array() -> Value {
        let mut v = corpus("rocky10-lvm");
        let md9 = format!(
            r#"{{"name": "md9", "kind": "md", "size_bytes": 1048576000, "logical_sector_size": 512, "partition_table": {{"type": "dos"}}, "md": {{"level": "raid1", "metadata_version": "1.2", "members": []}},
                "partitions": [{{"name": "md9p1", "number": 1, "start_lba": 2048, "sectors": 2048, {NONE}}}, {{"name": "md9p2", "number": 2, "start_lba": 4096, "sectors": 2048, {NONE}}}]}}"#
        );
        add(&mut v, "md_arrays", &md9);
        v
    }

    #[test]
    fn partitions_of_an_array() {
        // autorewritten
        let mut v = partitioned_array();
        assert!(on_md(&v, "md9p2") && !on_md(&v, "md9") && !on_md(&v, "vda1"));
        assert!(md_layout(&v).is_some());
        assert!(md_layout(&corpus("fedora44-raid")).is_none());
        assert_eq!(md_warnings(&v), [""; 0]);
        assert_eq!(dump_notes(&v), [""; 0]);

        // The boot does without them: a note, no warning.
        line(&mut v, "md9p1", "/x", "gefs", "nofail");
        mounted(&mut v, "md9p2", "/y", "gefs");
        let note = |n: &str, how: &str| {
            format!(
                "{n}: nothing bko-holt recognises is on it, though {how}: a restore doesn't make it (bko-holt load makes no partitions inside an md array), and restores what the backup has of it into the filesystem above"
            )
        };
        let note1 = note("md9p1", "fstab mounts /x (gefs) from it");
        let note2 = note("md9p2", "/y (gefs) was mounted from it");
        assert_eq!(dump_notes(&v), [note1.clone(), note2]);
        assert_eq!(dump_warnings(&v), []);

        // It waits for one: that one is warned of, and the other noted.
        line(&mut v, "md9p2", "/y", "gefs", "defaults");
        assert_eq!(dump_notes(&v), [note1]);
        let text = |array: &str, parts: &str, nofail: &str| {
            format!(
                "md array {array} has a partition table, and its partitions {parts} are in use: bko-holt load makes no partitions inside an md array, and refuses this layout; put what they hold on the array itself (or on partitions under it){nofail}, then dump and back up again"
            )
        };
        let nofail = ", or give their fstab lines nofail if the system can do without them";
        assert_eq!(md_warnings(&v), [text("md9", "md9p2", nofail)]);
        assert_eq!(dump_warnings(&v), [(text("md9", "md9p2", nofail), None)]);

        // nofail is no way out with a stack on one.
        add(
            &mut v,
            "dm_devices",
            r#"{"name": "dm-9", "slaves": ["md9p1"], "dm": {"target": "linear"}, "content": {"type": "xfs"}}"#,
        );
        assert_eq!(md_warnings(&v), [text("md9", "md9p1, md9p2", "")]);
        assert_eq!(dump_notes(&v), [""; 0]);

        // Not firmware RAID; an array that the dump tells less of all the same.
        let warned = |fields: &str| {
            let mut v = v.clone();
            let md9 = dev(&mut v, "md9");
            *md9 = with(md9.clone(), fields);
            assert!(md_layout(&v).is_some(), "{fields}");
            md_warnings(&v)
        };
        let firmware = r#""md": {"level": "raid1", "metadata_version": "external:/md127/0"}"#;
        assert_eq!(warned(firmware), [""; 0]);
        let bare = r#""md": {"level": "raid1"}, "name": null"#;
        assert_eq!(warned(bare), [text("?", "md9p1, md9p2", "")]);

        // Nor in a dump that load doesn't read.
        v.put("privileged", false);
        assert!(md_layout(&v).is_none());
        assert_eq!(md_warnings(&v), [""; 0]);
        assert_eq!(dump_notes(&v), [""; 0]);
    }

    /// What crypttab opens on one is in use, but not the swap or /tmp that it
    /// makes afresh at each boot, however the dump has its options.
    #[test]
    fn a_partition_of_an_array_that_crypttab_opens() {
        for (options, is_used) in [
            (r#"["luks"]"#, true),
            (r#""luks,discard""#, true),
            (r#"["plain", "swap"]"#, false),
            (r#""plain,swap""#, false),
            (r#""plain, tmp""#, false),
        ] {
            let mut v = partitioned_array();
            let entry = format!(r#"{{"name": "x", "resolves_to": "md9p1", "options": {options}}}"#);
            v.at_mut(&["storage"]).unwrap().put("crypttab", vec![j(&entry)]);
            assert_eq!(md_warnings(&v).len(), usize::from(is_used), "{options}");
        }
    }

    /// `named`'s, then `unmakeable`'s, then the arrays'.
    #[test]
    fn the_order_of_dumps_warnings() {
        // autorewritten
        let mut v = partitioned_array();
        line(&mut v, "md9p1", "/x", "gefs", "defaults");
        dev(&mut v, "vda2").put("content", Value::Null);
        add(
            &mut v,
            "disks",
            r#"{"name": "vdy", "kind": "disk", "size_bytes": 1048576000, "logical_sector_size": 512, "partition_table": {"type": "dos"}, "partitions": [], "content": null}"#,
        );
        let theirs = crate::load::unmakeable::dump_warnings(&v);
        assert_eq!(theirs.len(), 1, "{theirs:?}");
        let all = dump_warnings(&v);
        assert_eq!(all.len(), 3, "{all:#?}");
        assert!(all[0].0.starts_with("vda2: nothing"), "{all:#?}");
        assert_eq!(all[1], theirs[0]);
        assert!(all[2].0.starts_with("md array md9"), "{all:#?}");
    }

    // ---- load's plan ----

    /// The refusal and the note in full, which the tests after this one build
    /// (`refusal_text`, `accepted_text`).
    #[test]
    fn a_partition_in_fstab_is_refused_until_accepted() {
        // autorewritten
        let v = openbsd_gefs();
        let b = plan(&v, &[]);
        let p = refused(&b);
        assert_eq!(p.len(), 1, "{:?}", b.problems);
        assert_eq!(p[0].code, ProblemCode::parse("fs_unrecognised").unwrap());
        assert_eq!(
            p[0].text,
            "sd0d: nothing bko-holt recognises is on it (its content in the dump is null), but fstab mounts /data (gefs) from it: load would make no filesystem there, and that mount would fail after the disks were rewritten; move those files to a filesystem bko-holt load can make (or stop mounting it), then dump and back up again, or give --accept-empty sd0d to restore with it left empty and unmounted"
        );
        let fields = p[0].fields.iter().map(|(k, x)| (k.as_str(), x.as_str()));
        assert_eq!(
            fields.collect::<Vec<_>>(),
            [
                ("dev", Some("sd0d")),
                ("mount", Some("/data")),
                ("type", Some("gefs")),
                ("by", Some("fstab")),
            ]
        );
        assert!(mounts(&b).iter().any(|c| c.contains("/data")));

        let accepted = plan(&v, &["--accept-empty", "sd0d"]);
        let mut left = b.problems.clone();
        left.retain(|t| *t != p[0].text);
        assert_eq!(accepted.problems, left);
        let m = mounts(&accepted);
        assert!(!m.iter().any(|c| c.contains("/data")), "{m:?}");
        assert!(m.iter().any(|c| c.starts_with("mount ")), "{m:?}");
        assert_eq!(
            accepted_note_of(&v, "sd0d"),
            "--accept-empty: sd0d gets no filesystem and isn't mounted: what the backup has under /data is restored into the filesystem above; the restored fstab still names it, so make its gefs (or take the line out) before booting the restored system"
        );
    }

    /// Named by its mounts or the backup alone, it would come back empty.
    #[test]
    fn one_that_fstab_lacks() {
        // autorewritten
        let text = |how: &str| refusal_text("vda2", NOTHING, how, EMPTY, &move_files("vda2"));
        let mut v = corpus("rocky10-lvm");
        let base = plan(&v, &[]).problems;
        dev(&mut v, "vda2").put("content", Value::Null);
        // While its line is there, the plan mounts it unless it is accepted.
        let mounts_boot = |v: &Value, args: &[&str]| {
            let all = mounts(&plan(v, args));
            all.iter().any(|c| c.contains("/boot"))
        };
        assert!(mounts_boot(&v, &[]));
        assert!(!mounts_boot(&v, &["--accept-empty", "vda2"]));
        unlist(&mut v, "vda2", &["fstab"]);
        backed_up(&mut v, "vda2", "/boot/x", "reiserfs");
        assert_eq!(refusal_of(&v), text("/boot, /boot/x (xfs) was mounted"));
        let p = refused(&plan(&v, &[]));
        assert_eq!(p[0].str_field("mount"), Some("/boot"));
        assert_eq!(
            accepted_note_of(&v, "vda2"),
            accepted_text("vda2", "/boot, /boot/x", None)
        );
        assert_eq!(plan(&v, &["--accept-empty", "vda2"]).problems, base);

        unlist(&mut v, "vda2", &["mounts"]);
        assert_eq!(refusal_of(&v), text("the backup reads /boot/x (reiserfs)"));
        let p = refused(&plan(&v, &[]));
        assert_eq!(p[0].str_field("by"), Some("backup_sources"));
        assert_eq!(texts(&plan(&v, &["--accept-empty", "vda2"])), [""; 0]);
    }

    /// fstab's line the dump couldn't resolve, for what was mounted there,
    /// counts as its own; one at another place, or of another device, doesn't.
    #[test]
    fn an_unresolved_fstab_line_is_still_said() {
        // autorewritten
        for (on, file, would, todo) in [
            (
                "null",
                "/data",
                FAILS,
                Some("make its gefs (or take the line out)"),
            ),
            ("null", "/other", EMPTY, None),
            ("sd0a", "/data", EMPTY, None),
        ] {
            let mut v = openbsd_gefs();
            unlist(&mut v, "sd0d", &["fstab"]);
            line(&mut v, on, file, "gefs", "rw");
            let how = "/data (gefs) was mounted";
            let text = refusal_text("sd0d", NOTHING, how, would, &move_files("sd0d"));
            assert_eq!(refusal_of(&v), text, "{on} {file}");
            assert_eq!(refused(&plan(&v, &[]))[0].str_field("by"), Some("mounted"));
            let note = accepted_text("sd0d", "/data", todo);
            assert_eq!(accepted_note_of(&v, "sd0d"), note, "{on} {file}");
        }
    }

    /// By both at once too, with one note.
    #[test]
    fn an_lv_is_accepted_by_either_name() {
        // autorewritten
        let mut v = corpus("rocky10-lvm");
        dev(&mut v, "dm-1").put("content", Value::Null);
        line(&mut v, "dm-1", "/data", "reiserfs", "defaults");
        let lv = "rl_host-1/swap";
        let how = "fstab mounts /data (reiserfs)";
        assert_eq!(
            refusal_of(&v),
            refusal_text(lv, NOTHING, how, FAILS, &move_files(lv))
        );
        assert_eq!(refused(&plan(&v, &[]))[0].str_field("dev"), Some(lv));
        let note = accepted_text(
            lv,
            "/data",
            Some("make its reiserfs (or take the line out)"),
        );
        for names in ["rl_host-1/swap", "dm-1", "dm-1 rl_host-1/swap"] {
            assert_eq!(accepted_note_of(&v, names), note, "{names}");
        }
    }

    #[test]
    fn root_cannot_be_accepted() {
        // autorewritten
        let mut v = corpus("openbsd8");
        dev(&mut v, "sd0a").put("content", Value::Null);
        let b = plan(&v, &["--accept-empty", "sd0a"]);
        let no_way = "/ can't be left out, so no flag allows this: move the system to a filesystem bko-holt load can make, then dump and back up again";
        assert_eq!(
            texts(&b),
            [refusal_text(
                "sd0a",
                NOTHING,
                "fstab mounts / (ffs)",
                FAILS,
                no_way
            )]
        );
        // It isn't called a wrong name, nor accepted.
        assert_eq!(flag_problems(&b), [""; 0]);
        assert_eq!(notes(&b, "--accept-empty"), [""; 0]);
        // Its mount stays.
        let m = mounts(&b);
        assert!(
            m.iter()
                .any(|c| c.ends_with(" /mnt/bko-target\n") && c.starts_with("mount ")),
            "{m:?}"
        );
    }

    #[test]
    fn problems_come_in_the_order_of_named() {
        // autorewritten
        let mut v = with_vdz(GPT, "");
        mounted(&mut v, "vdz", "/data", "gefs");
        for d in ["vda2", "dm-1"] {
            dev(&mut v, d).put("content", Value::Null);
        }
        line(&mut v, "dm-1", "/x", "gefs", "defaults");
        let devs = |args: &[&str]| {
            let all = refused(&plan(&v, args));
            all.iter()
                .map(|p| p.str_field("dev").unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(devs(&[]), ["vda2", "rl_host-1/swap", "vdz"]);
        assert_eq!(devs(&["--accept-empty", "dm-1"]), ["vda2", "vdz"]);
    }

    /// A name that is none of them is wrong, and says which there are.
    #[test]
    fn other_names_are_wrong() {
        // autorewritten
        let mut v = openbsd_gefs();
        mounted(&mut v, "sd0i", "/z", "gefs");
        add_part(
            &mut v,
            "sd0",
            "label_partitions",
            r#"{"name": "sd0i", "letter": "i", "start_lba": 33556480, "sectors": 2048, "size_bytes": 1048576, "fstype": "4.2BSD", "content": null}"#,
        );
        let b = plan(&v, &["--accept-empty", "sd0a"]);
        assert_eq!(
            flag_problems(&b),
            [
                "--accept-empty sd0a: not an LV whose content the dump couldn't read; this layout has none; nor a mounted device with nothing recognised on it (sd0d, sd0i)"
            ]
        );
        assert_eq!(texts(&b).len(), 2);
    }

    /// It says those of `unplaced_problems` too, which are on no disk.
    #[test]
    fn names_on_no_disk_are_among_them() {
        // autorewritten
        let mut v = corpus("freebsd15-geli-ufs");
        add(
            &mut v,
            "mounts",
            r#"{"target": "/m", "source": "/dev/mirror/x", "fstype": "ufs", "not_on_disks": "a mirror"}"#,
        );
        let b = plan(&v, &["--accept-empty", "sdx"]);
        let list = "nor a mounted device with nothing recognised on it (mirror/x)";
        let wrong = flag_problems(&b);
        assert_eq!(wrong.len(), 1, "{wrong:?}");
        assert!(wrong[0].starts_with("--accept-empty sdx") && wrong[0].ends_with(list));
    }

    /// A disk with no table and nothing recognised gets no target; named,
    /// it is refused all the same.
    #[test]
    fn a_whole_disk_is_refused_without_a_target() {
        // autorewritten
        let base = plan(&corpus("rocky10-lvm"), &[]).problems;
        let would = "as a disk with no partition table it would get no target either, its files restored into the filesystem above";
        let by_line = "fstab mounts /data (reiserfs)";
        let by_mount = "/data (reiserfs) was mounted";
        for (options, was_mounted, how) in [
            ("defaults", true, by_line),
            ("defaults", false, by_line),
            ("noauto", true, by_mount),
        ] {
            let mut v = with_vdz("null", "");
            line(&mut v, "vdz", "/data", "reiserfs", options);
            if was_mounted {
                mounted(&mut v, "vdz", "/data", "reiserfs");
            }
            let layout = Layout::from_json(v.clone()).unwrap();
            assert!(!layout.disk("vdz").unwrap().used);
            assert_eq!(
                refusal_of(&v),
                refusal_text("vdz", NOTHING, how, would, &move_files("vdz"))
            );
            // Accepted, its line isn't said to be on a disk left out.
            let left_out = "fstab's /data is on vdz, which isn't restored";
            assert_eq!(notes(&plan(&v, &[]), left_out), [left_out]);
            let b = plan(&v, &["--accept-empty", "vdz"]);
            assert_eq!(b.problems, base);
            assert_eq!(notes(&b, left_out), [""; 0]);
        }
        // A noauto line alone (a card reader): not mounted at boot.
        let mut v = with_vdz("null", "");
        line(&mut v, "vdz", "/data", "reiserfs", "noauto");
        assert_eq!(plan(&v, &[]).problems, base);
    }

    /// One with a GPT: its line may mean a partition, or the disk itself.
    #[test]
    fn a_disk_under_a_gpt() {
        // autorewritten
        let text = |lacks: &str, way_out: &str| {
            refusal_text("vdz", lacks, "fstab mounts /data (btrfs)", FAILS, way_out)
        };
        let accepted = |todo: &str| accepted_text("vdz", "/data", Some(todo));
        let make_it = "make its btrfs (or take the line out)";

        let mut v = with_vdz(GPT, VDZ1);
        line(&mut v, "vdz", "/data", "btrfs", "defaults");
        let fix_line = format!(
            "{FIX_DISK_LINE}, then dump and back up again, or give --accept-empty vdz to restore without that mount"
        );
        assert_eq!(refusal_of(&v), text(DISK_WITH_PARTS, &fix_line));
        assert_eq!(
            accepted_note_of(&v, "vdz"),
            accepted("name the partition in that line (or take the line out)")
        );
        mounted(&mut v, "vdz", "/data", "btrfs");
        assert_eq!(refusal_of(&v), text(OLD_GPT_DISK, &move_files("vdz")));
        assert_eq!(accepted_note_of(&v, "vdz"), accepted(make_it));

        // With no partition, a newer bko-holt's dump may be all it takes.
        let mut v = with_vdz(GPT, "");
        line(&mut v, "vdz", "/data", "btrfs", "defaults");
        assert_ne!(newer(&v), "");
        let or_dump = move_files("vdz") + newer(&v);
        assert_eq!(refusal_of(&v), text(OLD_GPT_DISK, &or_dump));
        assert_eq!(accepted_note_of(&v, "vdz"), accepted(make_it));
    }

    #[test]
    fn an_array_under_a_gpt() {
        // autorewritten
        let text = |lacks: &str, way_out: &str| {
            refusal_text("md127", lacks, "fstab mounts /boot (xfs)", FAILS, way_out)
        };
        let accepted = |todo: &str| accepted_text("md127", "/boot", Some(todo));
        let v = array_under_gpt("");
        let or_dump = move_files("md127") + newer(&v);
        assert_eq!(refusal_of(&v), text(OLD_GPT_ARRAY, &or_dump));
        assert_eq!(
            accepted_note_of(&v, "md127"),
            accepted("make its xfs (or take the line out)")
        );

        let mut v = array_under_gpt(
            r#"{"name": "md127p1", "number": 1, "start_lba": 2048, "sectors": 2048, "content": {"type": "ext4"}}"#,
        );
        unlist(&mut v, "md127", &["mounts"]);
        let fix_line = format!(
            "{FIX_ARRAY_LINE}, then dump and back up again, or give --accept-empty md127 to restore without that mount"
        );
        assert_eq!(refusal_of(&v), text(ARRAY_WITH_PARTS, &fix_line));
        assert_eq!(accepted_note_of(&v, "md127"), accepted("take the line out"));
    }

    /// It says to attach it, not to move the files off it.
    #[test]
    fn load_refuses_a_detached_geli() {
        // autorewritten
        let mut v = vtbd0p9(
            r#""content": {"type": "geli"}, "geli": {"provider": "vtbd0p9.eli", "attached": false, "content": null}"#,
        );
        line(&mut v, "vtbd0p9", "/vault", "ufs", "rw,noauto");
        last(&mut v, "fstab").put("eli", true);
        let text = |at: &str| {
            format!(
                "vtbd0p9.eli: its GELI provider wasn't attached when the dump was made, so what is on it isn't known, but fstab mounts {at} (ufs) from it: load would make no filesystem there; attach it (geli attach), then dump and back up again"
            )
        };
        let or_empty =
            ", or give --accept-empty vtbd0p9.eli to restore with it left empty and unmounted";
        assert_eq!(refusal_of(&v), text("/vault") + or_empty);
        // No flag for /.
        last(&mut v, "fstab").put("file", "/");
        assert_eq!(refusal_of(&v), text("/"));
    }

    /// An older bko-holt's dump of GELI on a whole disk, vtbd1.
    #[test]
    fn load_refuses_an_untold_geli() {
        // autorewritten
        let mut v = corpus("freebsd15-geli-ufs");
        add(
            &mut v,
            "disks",
            r#"{"name": "vtbd1", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512, "partition_table": null, "partitions": [], "content": {"type": "geli"}}"#,
        );
        let text = |how: &str| {
            format!(
                "vtbd1: the dump is by an older bko-holt, which didn't tell what is in GELI on a whole disk, but {how} from it: load would make no filesystem there, and that mount would fail after the disks were rewritten; dump again with a newer bko-holt (the backup itself may stay), or give --accept-empty vtbd1 to restore with it left empty and unmounted"
            )
        };
        // (That it was mounted by hand changes nothing there.)
        mounted(&mut v, "vtbd1", "/vault", "ufs");
        last(&mut v, "mounts").put("eli", true);
        assert_eq!(refusal_of(&v), text("/vault (ufs) was mounted"));
        line(&mut v, "vtbd1", "/vault", "ufs", "rw");
        last(&mut v, "fstab").put("eli", true);
        assert_eq!(refusal_of(&v), text("fstab mounts /vault (ufs)"));
    }

    #[test]
    fn load_refuses_another_systems_filesystem() {
        // autorewritten
        let mut v = vtbd0p9(r#""content": {"type": "ext4"}"#);
        let text = |how: &str, would: &str| {
            format!(
                "vtbd0p9: its ext4 is another system's, and FreeBSD can't make one, but {how} from it: load would make no filesystem there, and {would}; move those files to a UFS or a FAT, then dump and back up again, or give --accept-empty vtbd0p9 to restore with it left empty and unmounted"
            )
        };
        mounted(&mut v, "vtbd0p9", "/l", "ext2fs");
        assert_eq!(refusal_of(&v), text("/l (ext2fs) was mounted", EMPTY));
        line(&mut v, "vtbd0p9", "/l", "ext2fs", "rw");
        assert_eq!(refusal_of(&v), text("fstab mounts /l (ext2fs)", FAILS));
    }

    /// Nothing is said of it, nor is its name wrong.
    #[test]
    fn a_disk_that_is_not_restored_is_passed_by() {
        let mut v = with_vdz(GPT, "");
        line(&mut v, "vdz", "/data", "btrfs", "defaults");
        for args in [&[][..], &["--accept-empty", "vdz"]] {
            let b = plan_without(&v, args, "vdz");
            assert_eq!(texts(&b), [""; 0]);
            assert_eq!(notes(&b, "--accept-empty"), [""; 0]);
            assert_eq!(flag_problems(&b), [""; 0]);
        }
    }

    #[test]
    fn unused_ones_are_notes() {
        // autorewritten
        let note = |n: &str, what: &str| {
            format!(
                "{n}: nothing bko-holt recognises is on it and nothing the dump ties to it mounts it: it comes back as an empty {what}"
            )
        };
        let mut v = corpus("rocky10-lvm");
        let base = plan(&v, &[]).problems;
        for d in ["vda2", "dm-1"] {
            dev(&mut v, d).put("content", Value::Null);
            unlist(&mut v, d, &["fstab", "mounts", "swaps"]);
        }
        assert_eq!(named(&v), []);
        assert_eq!(dump_warnings(&v), []);
        let said = |v: &Value, without: &str| {
            let b = plan_without(v, &[], without);
            let all = b
                .notes
                .iter()
                .filter(|n| n.contains("nothing the dump ties to it"));
            all.cloned().collect::<Vec<_>>()
        };
        let volume = note("rl_host-1/swap", "volume");
        assert_eq!(said(&v, ""), [note("vda2", "partition"), volume.clone()]);
        assert_eq!(plan(&v, &[]).problems, base);
        assert_eq!(said(&v, "vda"), [""; 0]);

        // left_out.rs and apart.rs have notes of their own.
        for (key, x) in [
            ("left_out", r#""x""#),
            ("unrecognised", r#"{"type": "apfs"}"#),
        ] {
            let mut v = v.clone();
            let d = dev(&mut v, "vda2");
            d.put("mounted_at", j("[]"));
            d.put(key, j(x));
            assert_eq!(said(&v, ""), from_ref(&volume), "{key}");
        }
    }

    /// geom.rs has its own too, of what a `FreeBSD` dump saw something on.
    #[test]
    fn unused_ones_that_freebsd_saw_something_on() {
        let said = |more: &str| {
            let b = plan(&vtbd0p9(&format!("{NONE}{more}")), &[]);
            let of_it = notes(&b, "vtbd0p9: ");
            let count = |t: &str| of_it.iter().filter(|n| n.contains(t)).count();
            (count("comes back as an empty partition"), count("WARNING"))
        };
        assert_eq!(said(""), (1, 0));
        assert_eq!(said(r#", "unrecognised": {"type": "apfs"}"#), (0, 1));
    }

    // ---- swap under a GPT ----

    #[test]
    fn specs_that_could_be_a_disk() {
        // autorewritten
        for (spec, disk) in [
            ("UUID=ab", true),
            ("LABEL=ab", true),
            ("/dev/sdb", true),
            ("/dev/sdb1", true),
            ("/dev/disk/by-uuid/ab", true),
            ("/dev/disk/by-label/x-part1", true),
            ("/dev/disk/by-id/ata-x", true),
            ("/dev/disk/by-id/ata-x-part", true),
            ("/dev/disk/by-id/ata-x-partb", true),
            ("/dev/disk/by-id/ata-x-part1b", true),
            ("/dev/disk/by-id/ata-x-part1", false),
            ("/dev/disk/by-id/ata-x-partial-part1", false),
            ("/dev/disk/by-path/pci-part12", false),
            ("/dev/disk/by-diskseq/3", true),
            ("/dev/disk/by-diskseq/3-part2", false),
            ("/dev/disk/by-partuuid/ab", false),
            ("/dev/disk/by-partlabel/ab", false),
            ("PARTUUID=ab", false),
            ("PARTLABEL=ab", false),
            ("/swapfile", false),
            ("", false),
        ] {
            assert_eq!(could_be_a_disk(spec), disk, "{spec}");
        }
    }

    #[test]
    fn names_for_mkswap() {
        // autorewritten
        for (spec, options) in [
            ("UUID=ab-1", "-U ab-1 "),
            (r#"UUID="ab-1""#, "-U ab-1 "),
            ("UUID=", ""),
            ("LABEL=sw", "-L sw "),
            (r#"LABEL="my swap""#, "-L 'my swap' "),
            // libmount's reading, and systemd's where that has none.
            (r#"LABEL="a"b"#, "-L a "),
            (r#"LABEL="ab"#, r#"-L '"ab' "#),
            (r#"LABEL="""#, ""),
            ("/dev/disk/by-uuid/ab-1", "-U ab-1 "),
            ("/dev/disk/by-uuid/", ""),
            (r"/dev/disk/by-label/my\x20swap", "-L 'my swap' "),
            ("/dev/disk/by-id/ata-x", ""),
            ("/dev/sdb", ""),
            ("PARTUUID=ab", ""),
        ] {
            assert_eq!(mkswap_names(spec), options, "{spec}");
        }
    }

    /// The note on vdz or md127 (THING), which was swap; NAMED: fstab's spec
    /// for it, and mkswap's options.
    fn swap_note(dev: &str, thing: &str, named: Option<(&str, &str)>) -> String {
        let still = named.map_or(String::new(), |(spec, _)| {
            format!("; the restored fstab still names it ({spec})")
        });
        let options = named.map_or("", |(_, o)| o);
        let node = thing.to_uppercase();
        format!(
            "{dev}: it was swap on the {thing} itself, over a GPT with no partition, so the dump has that table and not the swap: it comes back as no swap{still}: make it again before booting the restored system (`wipefs -a {node}`, which clears the table that mkswap alone leaves, then `mkswap {options}{node}`), or take its line out if it has one"
        )
    }

    fn swap_notes(v: &Value, without: &str) -> Vec<String> {
        let b = plan_without(v, &[], without);
        let all = b
            .notes
            .iter()
            .filter(|n| n.contains(": it was swap on the "));
        all.cloned().collect()
    }

    /// Adds fstab's swap line by SPEC, tied to DEV or to nothing.
    fn swap_line(v: &mut Value, spec: &str, dev: &str) {
        line(v, dev, "none", "swap", "defaults");
        last(v, "fstab").put("spec", spec);
    }

    #[test]
    fn swap_on_a_disk_under_a_gpt() {
        // autorewritten
        let on_vdz = |parts: &str, on: bool, lines: &[(&str, &str)]| {
            let mut v = with_vdz(GPT, parts);
            if on {
                let swap = r#"{"file": "/dev/vdz", "type": "partition", "device": "vdz"}"#;
                add(&mut v, "swaps", swap);
            }
            for (spec, dev) in lines {
                swap_line(&mut v, spec, dev);
            }
            v
        };
        let by_uuid = ("UUID=ab", "-U ab ");
        for (on, lines, named) in [
            (true, &[][..], None),
            (true, &[("/dev/vdz", "vdz")], Some(("/dev/vdz", ""))),
            (false, &[("/dev/vdz", "vdz")], Some(("/dev/vdz", ""))),
            // Its own line goes before one tied to nothing.
            (
                true,
                &[("UUID=cd", "null"), ("UUID=ab", "vdz")],
                Some(by_uuid),
            ),
            // The only one tied to nothing that could be a disk's.
            (true, &[("UUID=ab", "null")], Some(by_uuid)),
            (
                true,
                &[
                    ("/swapfile", "null"),
                    ("UUID=ab", "null"),
                    ("PARTUUID=cd", "null"),
                ],
                Some(by_uuid),
            ),
            (true, &[("UUID=ab", "null"), ("UUID=cd", "null")], None),
        ] {
            let v = on_vdz("", on, lines);
            assert_eq!(
                swap_notes(&v, ""),
                [swap_note("vdz", "disk", named)],
                "{on} {lines:?}"
            );
            assert_eq!(swap_notes(&v, "vdz"), [""; 0], "not restored");
        }
        // Nothing ties it to swap; or a partition is in the table.
        assert_eq!(
            swap_notes(&on_vdz("", false, &[("UUID=ab", "null")]), ""),
            [""; 0]
        );
        assert_eq!(swap_notes(&on_vdz(VDZ1, true, &[]), ""), [""; 0]);
    }

    /// The disks' first, then the arrays'.
    #[test]
    fn swap_on_an_array_under_a_gpt() {
        // autorewritten
        let mut v = array_under_gpt("");
        unlist(&mut v, "md127", &["fstab", "mounts"]);
        swap_line(&mut v, "LABEL=sw", "md127");
        let array = swap_note("md127", "array", Some(("LABEL=sw", "-L sw ")));
        assert_eq!(swap_notes(&v, ""), from_ref(&array));
        let vdz = with_vdz(GPT, "").at(&["storage", "disks", "1"]).cloned();
        list(&mut v, "disks").push(vdz.unwrap());
        swap_line(&mut v, "/dev/vdz", "vdz");
        let disk = swap_note("vdz", "disk", Some(("/dev/vdz", "")));
        assert_eq!(swap_notes(&v, ""), [disk, array]);
    }
}
