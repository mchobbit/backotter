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
//!   unlocked now: in the device-mapper UUID of the mapping it is on, or
//!   of one further down.  Of a locked drive that is all the rescue stick
//!   sees.
//!
//! bko-rescue compares them as bko-store cleans them (white space
//! squeezed, at most 64 characters) and a type by lsblk's name for it
//! (`lsblk_type`), so the values here are kept as they are.
//!
//! Each is null when it can't be told: a file system on a device mapper
//! or md device names no disk's serial, and without udev's records there
//! is only what sysfs tells, the serial and the container.  Everything is
//! read under a root, `/` on the machine, a folder in the tests.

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

/// The serial of the disk that the device NAME, number DEVNO, is or is a
/// partition of, under ROOT.
fn disk_serial(root: &Path, name: &str, devno: &str) -> Option<String> {
    // autorewritten
    let Some(disk) = disk_folder(root, name) else {
        // `read`, unlike `udev`, doesn't refuse a control character.
        return serial(root, devno)
            .or_else(|| read(root, &format!("sys/class/block/{name}/device/serial")));
    };
    // Not by `read`: here the serial may be of any length.
    let disk_file = |rel: &str| {
        let text = std::fs::read_to_string(disk.join(rel)).ok()?;
        Some(text.trim().to_string())
    };
    disk_file("dev")
        .and_then(|disk_devno| serial(root, &disk_devno))
        .or_else(|| serial(root, devno))
        .or_else(|| disk_file("device/serial").filter(|s| is_plain(s)))
}

/// The facts of the drive with the file system of UUID, under ROOT (`/`
/// on the machine).
pub fn facts(root: &Path, uuid: &str) -> DriveFacts {
    // autorewritten
    let Some(name) = device_name(root, uuid) else {
        return DriveFacts::default();
    };
    let Some(devno) = read(root, &format!("sys/class/block/{name}/dev")) else {
        return DriveFacts::default();
    };
    DriveFacts {
        label: udev(root, &devno, "ID_FS_LABEL_ENC")
            .and_then(|escaped| unescape(&escaped))
            .or_else(|| udev(root, &devno, "ID_FS_LABEL")),
        serial: disk_serial(root, &name, &devno),
        fstype: udev(root, &devno, "ID_FS_TYPE"),
        luks_uuid: luks_under(root, &name, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// The sysfs folders of the USB disk sdb and its partition sdb1.
    const SDB: &str = "sys/devices/pci0000:00/usb2/2-1/host6/target6:0:0/6:0:0:0/block/sdb";
    const SDB1: &str = "sys/devices/pci0000:00/usb2/2-1/host6/target6:0:0/6:0:0:0/block/sdb/sdb1";

    /// A LUKS container's UUID, as a device-mapper UUID has it and dashed.
    const HEX: &str = "5a5a5a5a000040008000000000000005";
    const LUKS: &str = "5a5a5a5a-0000-4000-8000-000000000005";

    /// A machine's `/`: a folder with ordinary files and links in it,
    /// removed at the end.
    struct Machine(PathBuf);

    impl Drop for Machine {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Machine {
        /// An empty one; TEST is a name no other test uses.
        fn new(test: &str) -> Self {
            let name = format!("bko-backup-drive-{}-{test}", std::process::id());
            let root = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Machine(root)
        }

        /// One with sdb (8:16), whose serial in sysfs is SYSFS, and its
        /// partition sdb1 (8:17); udev has no record of them yet.
        fn with_usb_disk(test: &str) -> Self {
            let m = Machine::new(test);
            m.device("sdb", SDB, "8:16");
            m.put(&format!("{SDB}/device/serial"), "SYSFS\n");
            m.device("sdb1", SDB1, "8:17");
            m.put(&format!("{SDB1}/partition"), "1\n");
            m
        }

        fn put(&self, rel: &str, text: impl AsRef<[u8]>) {
            let file = self.0.join(rel);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }

        fn remove(&self, rel: &str) {
            std::fs::remove_file(self.0.join(rel)).unwrap();
        }

        /// A link at REL to TO, also a path under the root.
        fn link(&self, rel: &str, to: &str) {
            let link = self.0.join(rel);
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(self.0.join(to), link).unwrap();
        }

        /// The block device NAME, number DEVNO, its sysfs folder at FOLDER,
        /// with a file system on it whose UUID is `on-NAME`.
        fn device(&self, name: &str, folder: &str, devno: &str) {
            self.put(&format!("{folder}/dev"), format!("{devno}\n"));
            self.link(&format!("sys/class/block/{name}"), folder);
            self.put(&format!("dev/{name}"), "");
            self.link(
                &format!("dev/disk/by-uuid/on-{name}"),
                &format!("dev/{name}"),
            );
        }

        /// The mapped device or md array NAME on the devices BELOW;
        /// `DM_UUID` is its `dm/uuid` ("": none).
        fn stacked(&self, name: &str, dm_uuid: &str, below: &[&str]) {
            // autorewritten
            let folder = format!("sys/devices/virtual/block/{name}");
            self.device(name, &folder, "253:9");
            if !dm_uuid.is_empty() {
                self.put(&format!("{folder}/dm/uuid"), format!("{dm_uuid}\n"));
            }
            for b in below {
                self.link(
                    &format!("{folder}/slaves/{b}"),
                    &format!("sys/class/block/{b}"),
                );
            }
        }

        /// udev's record of the device DEVNO.
        fn udev(&self, devno: &str, record: impl AsRef<[u8]>) {
            self.put(&format!("run/udev/data/b{devno}"), record);
        }

        /// The facts of the file system on the device NAME.
        fn facts(&self, name: &str) -> DriveFacts {
            facts(&self.0, &format!("on-{name}"))
        }

        fn luks(&self, name: &str) -> Option<String> {
            self.facts(name).luks_uuid
        }
    }

    #[test]
    fn a_partition_on_a_usb_disk() {
        // autorewritten
        let m = Machine::with_usb_disk("usb");
        m.udev(
            "8:17",
            "S:disk/by-uuid/U\nE:ID_FS_LABEL=BKO_BACKUP\nE:ID_FS_LABEL_ENC=BKO\\x20BACKUP\nE:ID_FS_TYPE=ext4\nE:ID_SERIAL_SHORT=PART\n",
        );
        m.udev("8:16", "E:ID_SERIAL_SHORT=WX12\nE:ID_BUS=usb\n");
        assert_eq!(
            m.facts("sdb1"),
            DriveFacts {
                label: Some("BKO BACKUP".into()),
                serial: Some("WX12".into()),
                fstype: Some("ext4".into()),
                luks_uuid: None,
            }
        );
    }

    #[test]
    fn a_uuid_that_gives_no_facts() {
        // autorewritten
        let m = Machine::with_usb_disk("no-facts");
        m.udev("8:17", "E:ID_FS_TYPE=ext4\n");
        // Not plugged in; a link left behind, though sysfs still has its
        // device; a device sysfs doesn't have.
        m.device("sdc", "sys/devices/sdc", "8:17");
        m.remove("dev/sdc");
        m.put("dev/sdz", "");
        m.link("dev/disk/by-uuid/unknown", "dev/sdz");
        // No UUIDs, though each leads to a device: "" to the folder by-uuid
        // itself, so there is one of that name.
        m.link("dev/disk/by-uuid/.hidden", "dev/sdb1");
        m.link("dev/disk/by-uuid/sub/U", "dev/sdb1");
        m.device("by-uuid", "sys/devices/by-uuid", "8:17");
        let absolute = m.0.join("dev/sdb1");
        for uuid in [
            "V",
            "on-sdc",
            "unknown",
            "",
            ".hidden",
            "sub/U",
            "../../sdb1",
            absolute.to_str().unwrap(),
        ] {
            assert_eq!(facts(&m.0, uuid), DriveFacts::default(), "{uuid:?}");
        }
        // Devices without a number, though sysfs has the serial of one and
        // the container of the other.
        m.stacked("dm-0", &format!("CRYPT-LUKS2-{HEX}-usb"), &[]);
        for (name, folder) in [("sdb1", SDB1), ("dm-0", "sys/class/block/dm-0")] {
            m.remove(&format!("{folder}/dev"));
            assert_eq!(m.facts(name), DriveFacts::default(), "{name}");
        }
    }

    #[test]
    fn the_label_is_the_unescaped_one_if_it_can_be() {
        // autorewritten
        let m = Machine::with_usb_disk("label");
        for (record, label) in [
            (
                "E:ID_FS_LABEL=a_b\nE:ID_FS_LABEL_ENC=a\\x20b\n",
                Some("a b"),
            ),
            ("E:ID_FS_LABEL_ENC=caf\\xc3\\xa9\n", Some("caf\u{e9}")),
            // Kept as it is, the spaces at its ends too.
            ("E:ID_FS_LABEL_ENC=\\x20a\\x20\\x20b\\x20\n", Some(" a  b ")),
            ("E:ID_FS_LABEL=backup\n", Some("backup")),
            ("E:ID_FS_LABEL=a\\x20b\n", Some("a\\x20b")),
            // One that can't be a label.
            ("E:ID_FS_LABEL=a_\nE:ID_FS_LABEL_ENC=a\\xff\n", Some("a_")),
            ("E:ID_FS_LABEL=a_\nE:ID_FS_LABEL_ENC=a\\x0a\n", Some("a_")),
            ("E:ID_FS_LABEL=_\nE:ID_FS_LABEL_ENC=\\x20\n", Some("_")),
            ("E:ID_FS_LABEL=_\nE:ID_FS_LABEL_ENC=\n", Some("_")),
            ("E:ID_FS_TYPE=ext4\n", None),
        ] {
            m.udev("8:17", record);
            assert_eq!(m.facts("sdb1").label.as_deref(), label, "{record:?}");
        }
    }

    #[test]
    fn a_value_in_a_udev_record() {
        // autorewritten
        let m = Machine::with_usb_disk("record");
        let fstype = || m.facts("sdb1").fstype;
        assert_eq!(fstype(), None, "no record");
        for (record, value) in [
            ("E:ID_FS_TYPE=ext4", Some("ext4")),
            ("E:ID_FS_TYPE=\t ext4 \r\nE:X=1\r\n", Some("ext4")),
            ("E:ID_FS_TYPE=a=b c\n", Some("a=b c")),
            // Of two, the first, whatever it holds.
            ("E:ID_FS_TYPE=xfs\nE:ID_FS_TYPE=ext4\n", Some("xfs")),
            ("E:ID_FS_TYPE= \nE:ID_FS_TYPE=ext4\n", None),
            ("E:ID_FS_TYPE=a\tb\n", None),
            ("E:ID_FS_TYPE=a\u{85}b\n", None),
            ("", None),
        ] {
            m.udev("8:17", record);
            assert_eq!(fstype().as_deref(), value, "{record:?}");
        }
        // Only a line of type E with the whole key counts.
        for other in [
            "S:ID_FS_TYPE=ext4\n",
            "ID_FS_TYPE=ext4\n",
            " E:ID_FS_TYPE=ext4\n",
            "E:ID_FS_TYPE_X=ext4\n",
            "E:MY_ID_FS_TYPE=ext4\n",
            "E:ID_FS_TYPE\n",
        ] {
            m.udev("8:17", other);
            assert_eq!(fstype(), None, "{other:?}");
            m.udev("8:17", format!("{other}E:ID_FS_TYPE=xfs\n"));
            assert_eq!(fstype().as_deref(), Some("xfs"), "after {other:?}");
        }
        m.udev("8:17", b"E:ID_FS_TYPE=ext4\nE:X=\xff\n");
        assert_eq!(fstype(), None, "not UTF-8");
        // At most 1024 bytes, whatever is trimmed off.
        let longest = "\u{e9}".repeat(512);
        m.udev("8:17", format!("E:ID_FS_TYPE= {longest} \n"));
        assert_eq!(fstype(), Some(longest.clone()));
        m.udev("8:17", format!("E:ID_FS_TYPE={longest}x\n"));
        assert_eq!(fstype(), None, "too long");
    }

    #[test]
    fn the_serial_lsblk_shows() {
        // autorewritten
        const ALL: &str = "E:ID_SERIAL=long\nE:ID_SERIAL_SHORT=short\nE:ID_SCSI_SERIAL=scsi\n";
        const PART: &str =
            "E:ID_SERIAL=part-long\nE:ID_SERIAL_SHORT=part-short\nE:ID_SCSI_SERIAL=part-scsi\n";
        let m = Machine::with_usb_disk("serial");
        // Never looked at: a serial in the partition's own folder.
        m.put(&format!("{SDB1}/device/serial"), "WRONG\n");
        for (disk, part, serial) in [
            // A USB bridge: SCSI's serial first, else the short one, else
            // the long.
            (ALL, PART, "scsi"),
            ("E:ID_SERIAL=long\nE:ID_SERIAL_SHORT=short\n", PART, "short"),
            ("E:ID_SERIAL=long\n", PART, "long"),
            ("E:ID_SCSI_SERIAL=\nE:ID_SERIAL=long\n", PART, "long"),
            ("E:ID_SCSI_SERIAL=a\tb\nE:ID_SERIAL=long\n", PART, "long"),
            // None of the disk's in udev: the partition's, then sysfs's.
            ("E:ID_BUS=usb\n", PART, "part-scsi"),
            ("", "E:ID_SERIAL=part-long\n", "part-long"),
            ("", "", "SYSFS"),
        ] {
            m.udev("8:16", disk);
            m.udev("8:17", part);
            let found = m.facts("sdb1").serial;
            assert_eq!(found.as_deref(), Some(serial), "{disk:?} {part:?}");
        }
        // The file system on the whole disk: its own.
        m.udev("8:16", ALL);
        m.udev("8:17", PART);
        assert_eq!(m.facts("sdb").serial.as_deref(), Some("scsi"));
        // A disk with no number: the partition's record is still there.
        m.remove(&format!("{SDB}/dev"));
        assert_eq!(m.facts("sdb1").serial.as_deref(), Some("part-scsi"));
    }

    #[test]
    fn a_serial_only_sysfs_has() {
        // autorewritten
        let m = Machine::with_usb_disk("sysfs");
        let file = format!("{SDB}/device/serial");
        for (text, serial) in [("  WD 12 \n", Some("WD 12")), (" \n", None), ("", None)] {
            m.put(&file, text);
            for name in ["sdb1", "sdb"] {
                let found = m.facts(name).serial;
                assert_eq!(found.as_deref(), serial, "{name} {text:?}");
            }
        }
        m.put(&file, "WD\u{1}12\n");
        assert_eq!(m.facts("sdb1").serial, None, "a control character");
        // For a file system on the whole disk that isn't checked.
        assert_eq!(m.facts("sdb").serial.as_deref(), Some("WD\u{1}12"));
        // Of a whole disk, at most 1024 bytes; for a partition, any number.
        let longest = "9".repeat(1024);
        m.put(&file, format!("{longest}\n"));
        assert_eq!(m.facts("sdb").serial, Some(longest.clone()));
        m.put(&file, format!("{longest}9\n"));
        assert_eq!(m.facts("sdb").serial, None, "too long");
        assert_eq!(m.facts("sdb1").serial, Some(format!("{longest}9")));
        // An eMMC's boot area is in the disk's folder, but no partition.
        m.device("mmcblk0", "sys/devices/mmcblk0", "179:0");
        m.put("sys/devices/mmcblk0/device/serial", "0x1234\n");
        m.device("mmcblk0boot0", "sys/devices/mmcblk0/mmcblk0boot0", "179:8");
        assert_eq!(m.facts("mmcblk0").serial.as_deref(), Some("0x1234"));
        assert_eq!(m.facts("mmcblk0boot0").serial, None);
        // No udev record and no serial in sysfs: nothing at all.
        m.remove(&file);
        assert_eq!(m.facts("sdb1"), DriveFacts::default());
        assert_eq!(m.facts("sdb"), DriveFacts::default());
    }

    #[test]
    fn a_mapped_device_names_no_disks_serial() {
        // autorewritten
        let m = Machine::with_usb_disk("mapped");
        m.udev("8:16", "E:ID_SERIAL_SHORT=WX12\n");
        m.udev("253:9", "E:ID_FS_TYPE=xfs\nE:ID_FS_LABEL=crypt\n");
        m.stacked("dm-0", "LVM-abcdef", &["sdb1"]);
        assert_eq!(
            m.facts("dm-0"),
            DriveFacts {
                label: Some("crypt".into()),
                fstype: Some("xfs".into()),
                ..DriveFacts::default()
            }
        );
    }

    #[test]
    fn the_luks_container_it_is_in() {
        // autorewritten
        // QA 7: an encrypted drive, unlocked now, names the container a
        // locked one shows, whatever is between it and the file system.
        let m = Machine::with_usb_disk("luks");
        // LUKS2 on the partition, an LV inside it, a thin LV's stack.
        m.stacked("dm-0", &format!("CRYPT-LUKS2-{HEX}-luks-backup"), &["sdb1"]);
        m.stacked("dm-1", "LVM-abcdef", &["dm-0"]);
        m.stacked("dm-2", "LVM-abcdef-tpool", &["dm-1"]);
        // LUKS1 on the whole disk.
        m.stacked("dm-3", &format!("CRYPT-LUKS1-{HEX}-usb"), &["sdb"]);
        // One container in another: the one next to the disk, which is
        // there before any is unlocked.
        let inner = "CRYPT-LUKS2-00000000000040008000000000000006-inner";
        m.stacked("dm-4", inner, &["dm-1"]);
        // A partition of an md array on one.
        let md0p1 = "sys/devices/virtual/block/md0/md0p1";
        m.stacked("md0", "", &["dm-0"]);
        m.device("md0p1", md0p1, "259:0");
        m.put(&format!("{md0p1}/partition"), "1\n");
        // An array of which only the second disk is encrypted.
        m.stacked("md1", "", &["sdb", "zz"]);
        m.stacked("zz", &format!("CRYPT-LUKS2-{HEX}-zz"), &[]);
        for name in ["dm-0", "dm-1", "dm-2", "dm-3", "dm-4", "md0p1", "md1"] {
            assert_eq!(m.luks(name).as_deref(), Some(LUKS), "{name}");
        }
        // None: a plain partition, its disk, LVM alone, a device that is
        // in the array's folder but no partition of it.
        m.stacked("dm-5", "LVM-abcdef", &["sdb1"]);
        m.device(
            "md0boot0",
            "sys/devices/virtual/block/md0/md0boot0",
            "259:1",
        );
        for name in ["sdb1", "sdb", "dm-5", "md0boot0"] {
            assert_eq!(m.luks(name), None, "{name}");
        }
    }

    #[test]
    fn the_uuid_in_a_mappings_dm_uuid() {
        // autorewritten
        let m = Machine::new("dm-uuid");
        m.stacked("dm-0", "", &[]);
        let other = "0".repeat(32);
        for (dm_uuid, luks) in [
            (format!("CRYPT-LUKS2-{HEX}-usb"), Some(LUKS)),
            (format!("CRYPT-LUKS2-{HEX}"), Some(LUKS)),
            // A disk that encrypts itself.
            (format!("CRYPT-LUKS2-OPAL-{HEX}-usb"), Some(LUKS)),
            // A mapping whose own name looks like one.
            (format!("CRYPT-LUKS2-{HEX}-{other}"), Some(LUKS)),
            // As it is written.
            (
                format!("CRYPT-LUKS2-{}-usb", HEX.to_uppercase()),
                Some("5A5A5A5A-0000-4000-8000-000000000005"),
            ),
            // dm-crypt with no header, and what isn't dm-crypt.
            ("CRYPT-PLAIN-usb".into(), None),
            (format!("CRYPT-PLAIN-{HEX}"), None),
            (format!("LVM-{HEX}"), None),
            (format!("part1-CRYPT-LUKS2-{HEX}-usb"), None),
            // No UUID: a digit short, one too many, not hex.
            (format!("CRYPT-LUKS2-{}-usb", &HEX[1..]), None),
            (format!("CRYPT-LUKS2-{HEX}0-usb"), None),
            (format!("CRYPT-LUKS2-{}g-usb", &HEX[1..]), None),
        ] {
            m.put("sys/class/block/dm-0/dm/uuid", format!("{dm_uuid}\n"));
            assert_eq!(m.luks("dm-0").as_deref(), luks, "{dm_uuid}");
        }
    }

    #[test]
    fn of_two_containers_side_by_side_the_first_by_name() {
        // autorewritten
        // The folder may list them in any order; as text, dm-10 is before
        // dm-2.
        let m = Machine::new("side-by-side");
        let names = ["dm-4", "dm-2", "dm-10", "dm-3", "dm-5"];
        for (n, name) in names.iter().enumerate() {
            m.stacked(name, &format!("CRYPT-LUKS2-{n:032}-{name}"), &[]);
        }
        m.stacked("md0", "", &names);
        m.stacked("md1", "", &["dm-4", "dm-2", "dm-3", "dm-5"]);
        let uuid = |n: usize| Some(format!("00000000-0000-0000-0000-{n:012}"));
        assert_eq!(m.luks("md0"), uuid(2));
        assert_eq!(m.luks("md1"), uuid(1));
    }

    #[test]
    fn layers_without_end() {
        // autorewritten
        let m = Machine::new("layers");
        // l0 on l1 on l2 ... on the container l17: 16 layers under a
        // device are looked at.
        for n in 0..17 {
            m.stacked(&format!("l{n}"), "", &[&format!("l{}", n + 1)]);
        }
        m.stacked("l17", &format!("CRYPT-LUKS2-{HEX}-deep"), &[]);
        assert_eq!(m.luks("l1").as_deref(), Some(LUKS));
        assert_eq!(m.luks("l0"), None);
        // Two on each other.
        m.stacked("a", "", &["b"]);
        m.stacked("b", "LVM-abcdef", &["a"]);
        assert_eq!(m.luks("a"), None);
        m.stacked("c", "", &["d"]);
        m.stacked("d", &format!("CRYPT-LUKS2-{HEX}-loop"), &["c"]);
        assert_eq!(m.luks("c").as_deref(), Some(LUKS));
    }

    #[test]
    fn types_by_lsblks_names() {
        // autorewritten
        for (t, name) in [
            ("ntfs3", "ntfs"),
            ("msdos", "vfat"),
            ("ntfs", "ntfs"),
            ("vfat", "vfat"),
            ("ext4", "ext4"),
            // Odd ones stay as they are.
            ("NTFS3", "NTFS3"),
            ("ntfs-3g", "ntfs-3g"),
            ("", ""),
        ] {
            assert_eq!(lsblk_type(t), name);
        }
        // `facts` gives udev's type as it is, not by that name.
        let m = Machine::with_usb_disk("type");
        m.udev("8:17", "E:ID_FS_TYPE=ntfs3\n");
        assert_eq!(m.facts("sdb1").fstype.as_deref(), Some("ntfs3"));
    }

    #[test]
    fn escapes() {
        // autorewritten
        for (s, label) in [
            ("backup", "backup"),
            ("a\\x20b", "a b"),
            ("\\x41", "A"),
            ("\\x2f\\x2F", "//"),
            ("caf\\xc3\\xa9 \u{e9}", "caf\u{e9} \u{e9}"),
            // An escaped `\` starts no other escape.
            ("\\x5cx20", "\\x20"),
            ("\\\\x41", "\\A"),
            // No escapes.
            ("a\\xzz", "a\\xzz"),
            ("a\\x2", "a\\x2"),
            ("a\\x", "a\\x"),
            ("a\\", "a\\"),
            ("a\\n\\X41", "a\\n\\X41"),
            ("\\x\u{e9}", "\\x\u{e9}"),
            ("\\x\\x41", "\\xA"),
        ] {
            assert_eq!(unescape(s).as_deref(), Some(label), "{s:?}");
        }
        for (s, why) in [
            ("", "empty"),
            ("\\x20 ", "blank"),
            ("a\\x0ab", "a control character"),
            ("a\\x7f", "a control character"),
            ("a\\xc2\\x85", "a control character of two bytes"),
            ("a\tb", "a control character, not escaped"),
            ("\\x+5", "taken for the control character 5"),
            ("\\xff", "not UTF-8"),
            ("a\\xc3", "half a character"),
        ] {
            assert_eq!(unescape(s), None, "{why}");
        }
    }
}
