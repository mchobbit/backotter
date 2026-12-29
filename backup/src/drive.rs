//! The backup drive's facts for system.json's `repository.drive`
//! (docs/design/bko-backup.md, "Targets and repository layout"): what
//! bko-rescue looks the drive up by when its file system's UUID can't be,
//! read as lsblk reads them, so they match what `bko-store scan` lists on
//! the rescue stick:
//!
//! - the file system's label: udev's `ID_FS_LABEL_ENC` (its `\x20`
//!   escapes undone: the label as it is, lsblk's `LABEL`), else
//!   `ID_FS_LABEL`;
//! - its type: udev's `ID_FS_TYPE`;
//! - the serial of the disk it is on, as lsblk's `SERIAL` picks it: the
//!   whole disk's udev `ID_SCSI_SERIAL`, else `ID_SERIAL_SHORT`, else
//!   `ID_SERIAL` (on a USB or SCSI bridge the first two often differ),
//!   else the partition's the same way, else the disk's sysfs
//!   `device/serial`;
//! - the UUID of the LUKS container it is in, when it is encrypted and
//!   unlocked now: in the device-mapper UUID of a mapping under it.  Of a
//!   locked drive that is all the rescue stick sees.
//!
//! bko-rescue compares them as bko-store cleans them (white space
//! squeezed, at most 64 characters) and a type by lsblk's name for it
//! (`lsblk_type`), so the values here are kept as they are.
//!
//! Each is null when it can't be told: a file system on a device mapper
//! or md device names no disk's serial, and a machine without udev's
//! records has none of them.  Everything is read under a root, `/` on the
//! machine, a folder in the tests.

use crate::system::DriveFacts;
use std::path::{Path, PathBuf};

/// The longest value, in bytes, that `read` and `udev` give (bko-holt's
/// stick reader refuses a field over its `FIELD_MAX`; a label is at most
/// 255 bytes, four times that with every byte escaped).
const VALUE_MAX: usize = 1024;

/// The most layers looked under for a LUKS container (damaged links could
/// go round for ever).
const LAYERS_MAX: usize = 16;

/// The text of the file REL under ROOT, trimmed; None when it is empty or
/// too long.
fn read(root: &Path, rel: &str) -> Option<String> {
    // Joined with its leading slash, REL would leave ROOT.
    let text = std::fs::read_to_string(root.join(rel.trim_start_matches('/'))).ok()?;
    let value = text.trim();
    (!value.is_empty() && value.len() <= VALUE_MAX).then(|| value.to_string())
}

/// Whether VALUE says something and holds no control character.
fn is_plain(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}

/// KEY in udev's record of the block device DEVNO (`MAJ:MIN`), under ROOT.
/// Only the first line with KEY counts, even when its value is no good.
fn udev(root: &Path, devno: &str, key: &str) -> Option<String> {
    let record = std::fs::read_to_string(root.join(format!("run/udev/data/b{devno}"))).ok()?;
    let value = record
        .lines()
        .find_map(|l| l.strip_prefix("E:")?.strip_prefix(key)?.strip_prefix('='))?
        .trim();
    (value.len() <= VALUE_MAX && is_plain(value)).then(|| value.to_string())
}

/// udev's `\xNN` escapes undone (`ID_FS_LABEL_ENC`); None when what that
/// gives isn't UTF-8, is blank or holds a control character.  A `\x`
/// without two hex digits stays as it is (but `\x+5`, which
/// `from_str_radix` takes for a number, gives None).
///
/// It panics when the two bytes after a `\x` end inside a character
/// (`\xa€`), which udev never writes: it escapes every `\` of a label.
fn unescape(s: &str) -> Option<String> {
    // autorewritten
    let mut pieces = s.split("\\x");
    let mut out = pieces.next()?.as_bytes().to_vec();
    for piece in pieces {
        if piece.len() >= 2
            && let Ok(byte) = u8::from_str_radix(&piece[..2], 16)
        {
            out.push(byte);
            out.extend_from_slice(&piece.as_bytes()[2..]);
        } else {
            out.extend_from_slice(b"\\x");
            out.extend_from_slice(piece.as_bytes());
        }
    }
    String::from_utf8(out).ok().filter(|v| is_plain(v))
}

/// The disk serial udev's record of DEVNO gives, in lsblk's order.
fn serial(root: &Path, devno: &str) -> Option<String> {
    ["ID_SCSI_SERIAL", "ID_SERIAL_SHORT", "ID_SERIAL"]
        .into_iter()
        .find_map(|key| udev(root, devno, key))
}

/// A file system type by lsblk's name for it: a mount's `ntfs3` is
/// `ntfs`, its `msdos` `vfat` (the type from mountinfo, when udev has
/// none).
pub fn lsblk_type(t: &str) -> String {
    match t {
        "ntfs3" => "ntfs",
        "msdos" => "vfat",
        _ => t,
    }
    .to_string()
}

/// The device the file system of UUID is on, under ROOT: its kernel name
/// (`sdb1`), through `/dev/disk/by-uuid`.
fn device_name(root: &Path, uuid: &str) -> Option<String> {
    // Not a UUID; some of these would lead out of that folder.
    if uuid.is_empty() || uuid.contains('/') || uuid.starts_with('.') {
        return None;
    }
    let device = std::fs::canonicalize(root.join("dev/disk/by-uuid").join(uuid)).ok()?;
    Some(device.file_name()?.to_str()?.to_string())
}

/// The sysfs folder of the disk that NAME (a kernel name) is a partition
/// of, under ROOT: the parent of the partition's own.  None when NAME is
/// no partition.
fn disk_folder(root: &Path, name: &str) -> Option<PathBuf> {
    let class = root.join("sys/class/block").join(name);
    if !class.join("partition").is_file() {
        return None;
    }
    let folder = std::fs::canonicalize(class).ok()?;
    Some(folder.parent()?.to_path_buf())
}

/// The kernel names of what NAME is directly on, under ROOT: what a
/// mapping or md array is made of, in the order of their names, then a
/// partition's disk.
fn directly_under(root: &Path, name: &str) -> Vec<String> {
    // autorewritten
    let slaves = root.join("sys/class/block").join(name).join("slaves");
    let mut names: Vec<String> = std::fs::read_dir(slaves)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    let disk = disk_folder(root, name);
    names.extend(disk.and_then(|d| Some(d.file_name()?.to_str()?.to_string())));
    names
}

/// The UUID of the LUKS container that NAME itself is the unlocked mapping
/// of, under ROOT, from its device-mapper UUID: `CRYPT-LUKS1-HEX-...`,
/// `CRYPT-LUKS2-HEX-...`, or `CRYPT-LUKS2-OPAL-HEX-...` when the disk
/// encrypts itself.
fn luks_of_mapping(root: &Path, name: &str) -> Option<String> {
    let dm = read(root, &format!("sys/class/block/{name}/dm/uuid"))?;
    let hex = dm
        .strip_prefix("CRYPT-LUKS")?
        .split('-')
        .find(|x| x.len() == 32 && x.bytes().all(|b| b.is_ascii_hexdigit()))?;
    bko_holt::report::luks_uuid_from_dm(hex)
}

/// The UUID of the LUKS container NAME (a kernel name) is in, under ROOT:
/// NAME itself and every layer down to the disk looked at, DEPTH layers so
/// far.  Of one container in another, the one next to the disk: it is
/// unlocked first.
fn luks_under(root: &Path, name: &str, depth: usize) -> Option<String> {
    if depth > LAYERS_MAX {
        return None;
    }
    directly_under(root, name)
        .iter()
        .find_map(|below| luks_under(root, below, depth + 1))
        .or_else(|| luks_of_mapping(root, name))
}

/// The facts of the drive with the file system of UUID, under ROOT (`/`
/// on the machine).
pub fn facts(root: &Path, uuid: &str) -> DriveFacts {
    let Some(name) = device_name(root, uuid) else {
        return DriveFacts::default();
    };
    let class = format!("sys/class/block/{name}");
    let Some(devno) = read(root, &format!("{class}/dev")) else {
        return DriveFacts::default();
    };
    let label = udev(root, &devno, "ID_FS_LABEL_ENC")
        .and_then(|l| unescape(&l))
        .or_else(|| udev(root, &devno, "ID_FS_LABEL"));
    let fstype = udev(root, &devno, "ID_FS_TYPE");
    // A partition's disk is its sysfs folder's parent.
    let disk: Option<PathBuf> = root
        .join(&class)
        .join("partition")
        .is_file()
        .then(|| std::fs::canonicalize(root.join(&class)).ok())
        .flatten()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let serial = match &disk {
        Some(d) => {
            let ddev = std::fs::read_to_string(d.join("dev"))
                .ok()
                .map(|s| s.trim().to_string());
            ddev.and_then(|n| serial(root, &n))
                .or_else(|| serial(root, &devno))
                .or_else(|| {
                    std::fs::read_to_string(d.join("device/serial"))
                        .ok()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
                })
        }
        None => serial(root, &devno).or_else(|| read(root, &format!("{class}/device/serial"))),
    };
    DriveFacts {
        label,
        serial,
        fstype,
        luks_uuid: luks_under(root, &name, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Root(PathBuf);

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn root(n: &str) -> Root {
        let d = std::env::temp_dir().join(format!("bko-backup-drive-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Root(d)
    }

    fn put(r: &Path, rel: &str, text: &str) {
        let p = r.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// A USB disk sdb (serial WX12 by udev) with a partition sdb1 holding
    /// the file system U, as sysfs and udev show them.
    fn usb_disk(r: &Path, part_udev: &str, disk_udev: &str) {
        let blk = "sys/devices/pci0000:00/usb2/2-1/host6/target6:0:0/6:0:0:0/block/sdb";
        put(r, &format!("{blk}/dev"), "8:16\n");
        put(r, &format!("{blk}/device/serial"), "SYSFS-SERIAL\n");
        put(r, &format!("{blk}/sdb1/dev"), "8:17\n");
        put(r, &format!("{blk}/sdb1/partition"), "1\n");
        std::fs::create_dir_all(r.join("sys/class/block")).unwrap();
        symlink(r.join(blk), r.join("sys/class/block/sdb")).unwrap();
        symlink(
            r.join(format!("{blk}/sdb1")),
            r.join("sys/class/block/sdb1"),
        )
        .unwrap();
        put(r, "dev/sdb1", "");
        std::fs::create_dir_all(r.join("dev/disk/by-uuid")).unwrap();
        symlink("../../sdb1", r.join("dev/disk/by-uuid/U")).unwrap();
        put(r, "run/udev/data/b8:17", part_udev);
        put(r, "run/udev/data/b8:16", disk_udev);
    }

    #[test]
    fn a_partition_on_a_usb_disk() {
        let r = root("usb");
        usb_disk(
            &r.0,
            "S:disk/by-uuid/U\nE:ID_FS_LABEL=BKO_BACKUP\nE:ID_FS_LABEL_ENC=BKO\\x20BACKUP\nE:ID_FS_TYPE=ext4\nE:ID_SERIAL_SHORT=PART\n",
            "E:ID_SERIAL_SHORT=WX12\nE:ID_BUS=usb\n",
        );
        assert_eq!(
            facts(&r.0, "U"),
            DriveFacts {
                label: Some("BKO BACKUP".into()),
                serial: Some("WX12".into()),
                fstype: Some("ext4".into()),
                luks_uuid: None,
            }
        );
        // Not plugged in, or not a UUID: nothing.
        assert_eq!(facts(&r.0, "V"), DriveFacts::default());
        assert_eq!(facts(&r.0, "../sdb1"), DriveFacts::default());
        assert_eq!(facts(&r.0, ""), DriveFacts::default());
    }

    #[test]
    fn what_udev_doesnt_say_falls_back() {
        // No ID_FS_LABEL_ENC: ID_FS_LABEL; no serial of the disk's in
        // udev: the partition's, then sysfs's.
        let r = root("fallback");
        usb_disk(&r.0, "E:ID_FS_LABEL=backup\nE:ID_SERIAL_SHORT=PART\n", "");
        let f = facts(&r.0, "U");
        assert_eq!(
            (f.label.as_deref(), f.serial.as_deref(), f.fstype),
            (Some("backup"), Some("PART"), None)
        );
        let r = root("sysfs");
        usb_disk(&r.0, "E:ID_FS_LABEL_ENC=caf\\xc3\\xa9\n", "");
        let f = facts(&r.0, "U");
        assert_eq!(
            (f.label.as_deref(), f.serial.as_deref()),
            (Some("caf\u{e9}"), Some("SYSFS-SERIAL"))
        );
        // No udev records at all, and no serial in sysfs: label and type
        // null, the serial null.
        let r = root("bare");
        usb_disk(&r.0, "", "");
        std::fs::remove_file(r.0.join("run/udev/data/b8:17")).unwrap();
        let blk = "sys/devices/pci0000:00/usb2/2-1/host6/target6:0:0/6:0:0:0/block/sdb";
        std::fs::remove_file(r.0.join(format!("{blk}/device/serial"))).unwrap();
        assert_eq!(facts(&r.0, "U"), DriveFacts::default());
    }

    #[test]
    fn a_whole_disk_or_a_mapped_device() {
        // A file system on the whole disk: its own serial.  On dm-0 (no
        // partition, no serial anywhere): none.
        let r = root("whole");
        put(&r.0, "sys/devices/virtual/block/dm-0/dev", "253:0\n");
        put(&r.0, "sys/devices/pci/block/sdc/dev", "8:32\n");
        std::fs::create_dir_all(r.0.join("sys/class/block")).unwrap();
        symlink(
            r.0.join("sys/devices/virtual/block/dm-0"),
            r.0.join("sys/class/block/dm-0"),
        )
        .unwrap();
        symlink(
            r.0.join("sys/devices/pci/block/sdc"),
            r.0.join("sys/class/block/sdc"),
        )
        .unwrap();
        put(&r.0, "dev/dm-0", "");
        put(&r.0, "dev/sdc", "");
        std::fs::create_dir_all(r.0.join("dev/disk/by-uuid")).unwrap();
        symlink("../../dm-0", r.0.join("dev/disk/by-uuid/D")).unwrap();
        symlink("../../sdc", r.0.join("dev/disk/by-uuid/W")).unwrap();
        put(
            &r.0,
            "run/udev/data/b253:0",
            "E:ID_FS_TYPE=xfs\nE:ID_FS_LABEL=crypt\n",
        );
        put(
            &r.0,
            "run/udev/data/b8:32",
            "E:ID_FS_TYPE=exfat\nE:ID_SERIAL_SHORT=SC\n",
        );
        let f = facts(&r.0, "D");
        assert_eq!(
            (f.label.as_deref(), f.serial, f.fstype.as_deref()),
            (Some("crypt"), None, Some("xfs"))
        );
        let f = facts(&r.0, "W");
        assert_eq!(
            (f.serial.as_deref(), f.fstype.as_deref()),
            (Some("SC"), Some("exfat"))
        );
    }

    /// The mapped device or md array NAME on the devices BELOW, as sysfs
    /// and udev's link `on-NAME` show it; DM is its `dm/uuid` ("": none).
    fn stacked(r: &Path, name: &str, dm: &str, below: &[&str]) {
        let dev = r.join("sys/devices/virtual/block").join(name);
        put(&dev, "dev", "253:9\n");
        if !dm.is_empty() {
            put(&dev, "dm/uuid", &format!("{dm}\n"));
        }
        std::fs::create_dir_all(dev.join("slaves")).unwrap();
        for b in below {
            symlink(
                r.join("sys/class/block").join(b),
                dev.join("slaves").join(b),
            )
            .unwrap();
        }
        symlink(&dev, r.join("sys/class/block").join(name)).unwrap();
        put(r, &format!("dev/{name}"), "");
        symlink(
            format!("../../{name}"),
            r.join(format!("dev/disk/by-uuid/on-{name}")),
        )
        .unwrap();
    }

    #[test]
    fn the_luks_container_it_is_in() {
        // QA 7: an encrypted drive, unlocked now, names the container a
        // locked one shows, whatever is between it and the file system.
        const HEX: &str = "5a5a5a5a000040008000000000000005";
        const LUKS: &str = "5a5a5a5a-0000-4000-8000-000000000005";
        let r = root("luks");
        usb_disk(&r.0, "", "");
        let of = |name: &str| facts(&r.0, &format!("on-{name}")).luks_uuid;
        // LUKS2 on the partition, an LV inside it, a thin LV's stack.
        stacked(
            &r.0,
            "dm-0",
            &format!("CRYPT-LUKS2-{HEX}-luks-backup"),
            &["sdb1"],
        );
        stacked(&r.0, "dm-1", "LVM-abcdef", &["dm-0"]);
        stacked(&r.0, "dm-2", "LVM-abcdef-tpool", &["dm-1"]);
        for name in ["dm-0", "dm-1", "dm-2"] {
            assert_eq!(of(name).as_deref(), Some(LUKS), "{name}");
        }
        // LUKS1 on the whole disk; LUKS2 the disk encrypts itself (OPAL).
        stacked(&r.0, "dm-3", &format!("CRYPT-LUKS1-{HEX}-usb"), &["sdb"]);
        assert_eq!(of("dm-3").as_deref(), Some(LUKS));
        let opal = format!("CRYPT-LUKS2-OPAL-{HEX}-usb");
        stacked(&r.0, "dm-7", &opal, &["sdb1"]);
        assert_eq!(of("dm-7").as_deref(), Some(LUKS));
        // A partition of an md array on one.
        stacked(&r.0, "md0", "", &["dm-0"]);
        put(&r.0, "sys/devices/virtual/block/md0/md0p1/partition", "1\n");
        put(&r.0, "sys/devices/virtual/block/md0/md0p1/dev", "259:0\n");
        symlink(
            r.0.join("sys/devices/virtual/block/md0/md0p1"),
            r.0.join("sys/class/block/md0p1"),
        )
        .unwrap();
        put(&r.0, "dev/md0p1", "");
        symlink("../../md0p1", r.0.join("dev/disk/by-uuid/on-md0p1")).unwrap();
        assert_eq!(of("md0p1").as_deref(), Some(LUKS));
        // One container in another: the one next to the disk, which is
        // there before any is unlocked.
        stacked(
            &r.0,
            "dm-4",
            "CRYPT-LUKS2-00000000000040008000000000000006-inner",
            &["dm-1"],
        );
        assert_eq!(of("dm-4").as_deref(), Some(LUKS));
        // None: a plain partition, LVM alone, dm-crypt with no header.
        assert_eq!(facts(&r.0, "U").luks_uuid, None);
        stacked(&r.0, "dm-5", "LVM-abcdef", &["sdb1"]);
        stacked(&r.0, "dm-6", "CRYPT-PLAIN-x", &["sdb1"]);
        for name in ["dm-5", "dm-6"] {
            assert_eq!(of(name), None, "{name}");
        }
    }

    #[test]
    fn the_serial_lsblk_shows() {
        // A USB bridge: SCSI's serial first, as lsblk's SERIAL; else the
        // short one, else the long.
        let r = root("scsi");
        usb_disk(
            &r.0,
            "E:ID_FS_TYPE=ext4\n",
            "E:ID_SERIAL=WD_Elements_25A3_575831\nE:ID_SERIAL_SHORT=575831\nE:ID_SCSI_SERIAL=WX12\n",
        );
        assert_eq!(facts(&r.0, "U").serial.as_deref(), Some("WX12"));
        let r = root("long");
        usb_disk(&r.0, "", "E:ID_SERIAL=WD_Elements_25A3_575831\n");
        assert_eq!(
            facts(&r.0, "U").serial.as_deref(),
            Some("WD_Elements_25A3_575831")
        );
        assert_eq!(lsblk_type("ntfs3"), "ntfs");
        assert_eq!(lsblk_type("msdos"), "vfat");
        assert_eq!(lsblk_type("ext4"), "ext4");
    }

    #[test]
    fn escapes() {
        assert_eq!(unescape("a\\x20b").as_deref(), Some("a b"));
        assert_eq!(unescape("a\\x0ab"), None, "a control character");
        assert_eq!(unescape("\\xff"), None, "not UTF-8");
        assert_eq!(unescape("a\\xzz").as_deref(), Some("a\\xzz"));
    }
}
