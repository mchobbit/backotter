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
//!   `device/serial`.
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

/// The longest value read for any of them (bko-holt's stick reader
/// refuses a field over its `FIELD_MAX`; a label is at most 255 bytes).
const VALUE_MAX: usize = 1024;

fn read(root: &Path, rel: &str) -> Option<String> {
    let p = root.join(rel.trim_start_matches('/'));
    let t = std::fs::read_to_string(p).ok()?;
    let t = t.trim().to_string();
    (!t.is_empty() && t.len() <= VALUE_MAX).then_some(t)
}

/// KEY in udev's record of the block device DEVNO (`MAJ:MIN`), under ROOT.
fn udev(root: &Path, devno: &str, key: &str) -> Option<String> {
    let t = std::fs::read_to_string(root.join(format!("run/udev/data/b{devno}"))).ok()?;
    let want = format!("E:{key}=");
    t.lines()
        .find_map(|l| l.strip_prefix(&want))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && v.len() <= VALUE_MAX && !v.chars().any(char::is_control))
}

/// udev's `\xNN` escapes undone (`ID_FS_LABEL_ENC`); None when what that
/// gives isn't UTF-8 or holds a control character.
fn unescape(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1] == b'x' {
            if let Ok(v) = u8::from_str_radix(&s[i + 2..i + 4], 16) {
                out.push(v);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out)
        .ok()
        .filter(|v| !v.trim().is_empty() && !v.chars().any(char::is_control))
}

/// The disk serial udev's record of DEVNO gives, in lsblk's order.
fn serial(root: &Path, devno: &str) -> Option<String> {
    ["ID_SCSI_SERIAL", "ID_SERIAL_SHORT", "ID_SERIAL"]
        .iter()
        .find_map(|k| udev(root, devno, k))
}

/// A file system type by lsblk's name for it: a mount's `ntfs3` is
/// `ntfs`, its `msdos` `vfat` (the type from mountinfo, when udev has
/// none).
pub fn lsblk_type(t: &str) -> String {
    match t {
        "ntfs3" => "ntfs".into(),
        "msdos" => "vfat".into(),
        _ => t.to_string(),
    }
}

/// The device the file system of UUID is on, under ROOT: its kernel name
/// (`sdb1`), through `/dev/disk/by-uuid`.
fn device_name(root: &Path, uuid: &str) -> Option<String> {
    if uuid.is_empty() || uuid.contains('/') || uuid.starts_with('.') {
        return None;
    }
    let link = root.join("dev/disk/by-uuid").join(uuid);
    let dev = std::fs::canonicalize(link).ok()?;
    dev.file_name()?.to_str().map(str::to_string)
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
