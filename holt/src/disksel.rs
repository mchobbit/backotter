//! --only-disk and --exclude-disk, dump's and load's: whole disks attached
//! here, named by kernel name (sdb, nvme0n1; FreeBSD's da0, nda0, vtbd0), a
//! /dev path, a /dev/disk/by-id (by-path, ...) link to a whole disk, or the
//! disk's serial exactly as bko-holt reads it.  Every form comes back as the
//! kernel name before anything else looks at it.
//!
//! An eMMC's hardware boot partitions (mmcblk0boot0, mmcblk0boot1) and its
//! RPMB, where the kernel makes them whole disks of their own, go with the
//! eMMC: a name or serial of mmcblk0 takes them too.

use crate::sys::Sys;

/// A whole disk here, as the caller found it: its kernel name, every serial
/// bko-holt reads for it (Linux: `linux_serials`; FreeBSD: diskinfo's ident),
/// and its partitions' kernel names (none where the caller has no list of
/// them, as on FreeBSD).
pub struct Here<'a> {
    pub name: &'a str,
    pub serials: Vec<String>,
    pub parts: Vec<&'a str>,
}

/// The serials of Linux whole disk B, once each: as the dump reads it (the
/// device's `serial`, else udev's `ID_SERIAL_SHORT`, else the disk's own), the
/// disk's own /sys/block/NAME/serial (virtio's, which udev passes on only as
/// `ID_SERIAL`), and udev's `ID_SERIAL_SHORT` and `ID_SERIAL`.  The short one
/// also where the device gives another: a serial bko-backup recorded before
/// Linux 7.1 gave SCSI disks a device/serial still names the disk.  None for
/// a disk the kernel hides (`hidden_path`): its serial is the shown disk's.
pub fn linux_serials(sys: &Sys, b: &crate::blockdev::BlockDev) -> Vec<String> {
    // autorewritten
    let mut serials: Vec<String> = Vec::new();
    if hidden_path(sys, &b.name) {
        return serials;
    }
    let own = sys.read_trim(&format!("/sys/block/{}/serial", b.name));
    let sources = [
        b.serial.as_deref(),
        own.as_deref(),
        b.udev.get("ID_SERIAL_SHORT"),
        b.udev.get("ID_SERIAL"),
    ];
    for serial in sources.into_iter().flatten().map(str::trim) {
        if !serial.is_empty() && !serials.iter().any(|s| s == serial) {
            serials.push(serial.to_string());
        }
    }
    serials
}

/// Whether the kernel hides whole disk NAME: one path to an `NVMe` namespace
/// (nvme0c0n1), read and written through the disk it shows (nvme0n1), with
/// no /dev node of its own.
pub(crate) fn hidden_path(sys: &Sys, name: &str) -> bool {
    crate::blockdev::hidden(|file| sys.read_trim(file), name)
}

/// The eMMC (mmcblk0) that whole disk NAME is a hardware partition of
/// (mmcblk0boot0, mmcblk0boot1, mmcblk0rpmb), if it is one and that eMMC is
/// among DISKS.
fn companion_of<'a>(name: &str, disks: &[Here<'a>]) -> Option<&'a str> {
    let emmc = match name.rsplit_once("boot") {
        Some((emmc, number)) if is_number(number) => emmc,
        _ => name.strip_suffix("rpmb")?,
    };
    if !emmc.starts_with("mmcblk") {
        return None;
    }
    disks.iter().map(|d| d.name).find(|&disk| disk == emmc)
}

/// Whether every one of NAMES is an `NVMe` namespace (nvme0n1; FreeBSD's
/// nda0, nvd0), whose controller's serial they all share.
fn all_namespaces(names: &[&str]) -> bool {
    // autorewritten
    names.iter().all(|name| {
        let linux = name
            .strip_prefix("nvme")
            .and_then(|rest| rest.split_once('n'))
            .is_some_and(|(controller, id)| is_number(controller) && is_number(id));
        let freebsd = name
            .strip_prefix("nda")
            .or_else(|| name.strip_prefix("nvd"))
            .is_some_and(is_number);
        linux || freebsd
    })
}

/// Whether NAME looks like a partition of DISK by its kernel name alone:
/// sdb4, nvme0n1p2, mmcblk0p1, FreeBSD's da0p3 or ada0s1a.  For a caller
/// that has no list of the partitions.
fn looks_like_partition(disk: &str, name: &str) -> bool {
    // autorewritten
    let Some(rest) = name.strip_prefix(disk) else {
        return false;
    };
    let partition = match rest.strip_prefix(['p', 's']) {
        Some(partition) => partition,
        // da10 is a disk of its own, not a partition of da1.
        None if disk.ends_with(|c: char| c.is_ascii_digit()) => return false,
        None => rest,
    };
    // A BSD partition in the slice: ada0s1a.
    let number = partition
        .strip_suffix(|c: char| ('a'..='h').contains(&c))
        .unwrap_or(partition);
    is_number(number)
}

/// Whether S is one or more digits, and nothing else.
fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// The kernel name of the whole disk FLAG's SPEC names, among DISKS.  A
/// kernel name goes before a serial that reads the same; a path is never
/// taken for a serial.
///
/// # Errors
///
/// Why SPEC names no whole disk here: a partition, a name or path no disk
/// here has, a serial of none or of several disks.
pub fn resolve(sys: &Sys, flag: &str, spec: &str, disks: &[Here<'_>]) -> Result<String, String> {
    // autorewritten
    if spec.is_empty() {
        return Err(format!("{flag} needs a disk"));
    }
    let is_path = spec.starts_with('/');
    let name = if is_path {
        crate::load::target::resolve_name(sys, spec)
    } else {
        spec.to_string()
    };
    if disks.iter().any(|d| d.name == name) {
        return Ok(name);
    }
    let partition_of = disks
        .iter()
        .find(|d| d.parts.contains(&name.as_str()))
        .or_else(|| disks.iter().find(|d| looks_like_partition(d.name, &name)));
    if let Some(disk) = partition_of {
        return Err(format!(
            "{flag} {spec}: names partition {name}; give its disk, {}",
            disk.name
        ));
    }
    if !is_path && let Some(disk) = disk_with_serial(flag, spec, disks)? {
        return Ok(disk.to_string());
    }
    let why = if is_path {
        "that is no whole disk here"
    } else {
        "no whole disk here has that name or serial"
    };
    let here: Vec<&str> = disks.iter().map(|d| d.name).collect();
    Err(format!(
        "{flag} {spec}: {why} (disks here: {})",
        here.join(", ")
    ))
}

/// The one disk of DISKS that FLAG's SERIAL means; None if no disk has it.
///
/// # Errors
///
/// More than one disk has it, and how to name one of them.
fn disk_with_serial<'a>(
    flag: &str,
    serial: &str,
    disks: &[Here<'a>],
) -> Result<Option<&'a str>, String> {
    // autorewritten
    let having: Vec<&str> = disks
        .iter()
        .filter(|d| d.serials.iter().any(|s| s == serial))
        .map(|d| d.name)
        .collect();
    // An eMMC's hardware partitions have its serial: the eMMC is meant.
    let meant: Vec<&str> = having
        .iter()
        .copied()
        .filter(|name| companion_of(name, disks).is_none_or(|emmc| !having.contains(&emmc)))
        .collect();
    match meant.as_slice() {
        [] => Ok(None),
        [disk] => Ok(Some(*disk)),
        [first, ..] if all_namespaces(&meant) => Err(format!(
            "{flag} {serial}: that serial is the NVMe controller's, which its namespaces {} all have; give the namespace by its kernel name, such as {flag} {first}",
            meant.join(", ")
        )),
        _ => Err(format!(
            "{flag} {serial}: {} disks have that serial ({}); give one by its kernel name or a /dev/disk/by-path link",
            meant.len(),
            meant.join(", ")
        )),
    }
}

/// --only-disk's and --exclude-disk's lists, each as kernel names, in the
/// order given, once each; an eMMC's hardware partitions follow the eMMC
/// into its list, unless the other list names them.
///
/// # Errors
///
/// As `resolve`'s, of the first spec that names no whole disk here
/// (--only-disk's go first); or a disk named by both lists.
pub fn resolve_lists(
    sys: &Sys,
    only: &[String],
    exclude: &[String],
    disks: &[Here<'_>],
) -> Result<(Vec<String>, Vec<String>), String> {
    // autorewritten
    let only = resolve_list(sys, "--only-disk", only, disks)?;
    let exclude = resolve_list(sys, "--exclude-disk", exclude, disks)?;
    if let Some(name) = only.iter().find(|name| exclude.contains(name)) {
        return Err(format!(
            "{name} is named by both --only-disk and --exclude-disk; give it to one of them"
        ));
    }
    Ok((
        with_companions(&only, &exclude, disks),
        with_companions(&exclude, &only, disks),
    ))
}

/// The kernel names of the disks FLAG's SPECS name, once each.
fn resolve_list(
    sys: &Sys,
    flag: &str,
    specs: &[String],
    disks: &[Here<'_>],
) -> Result<Vec<String>, String> {
    // autorewritten
    let mut names = Vec::new();
    for spec in specs {
        let name = resolve(sys, flag, spec, disks)?;
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

/// NAMED, then the hardware partitions of the eMMCs in it that neither it nor
/// OTHER, the other flag's list, names.
fn with_companions(named: &[String], other: &[String], disks: &[Here<'_>]) -> Vec<String> {
    // autorewritten
    let has = |list: &[String], name: &str| list.iter().any(|n| n == name);
    let mut names = named.to_vec();
    for disk in disks {
        if companion_of(disk.name, disks).is_some_and(|emmc| has(named, emmc))
            && !has(other, disk.name)
            && !has(&names, disk.name)
        {
            names.push(disk.name.to_string());
        }
    }
    names
}

/// The disks a dump keeps, of DISKS (every whole disk here a dump keeps
/// without either flag, kernel names): ONLY's, or all of DISKS when ONLY is
/// empty, less EXCLUDE's.  With neither flag the list is empty: nothing was
/// chosen, the dump keeps them all.
///
/// Refused when NEEDED (the platform's `needed_by_system`: which of these
/// disks the system being dumped needs, and why) names a disk left out.  Its
/// second argument is whether active swap counts: it does for an excluded
/// disk, not for one --only-disk leaves out, since a backup with the rescue
/// stick's swap active relies on the stick being left out silently.
///
/// # Errors
///
/// Every disk left out that the system needs, and why, joined; or no disk
/// left at all.
pub fn choose(
    only: &[String],
    exclude: &[String],
    disks: &[String],
    needed: impl Fn(&[String], bool) -> Vec<(String, String)>,
) -> Result<Vec<String>, String> {
    // autorewritten
    if only.is_empty() && exclude.is_empty() {
        return Ok(Vec::new());
    }
    let candidates = if only.is_empty() { disks } else { only };
    let chosen: Vec<String> = candidates
        .iter()
        .filter(|disk| !exclude.contains(disk))
        .cloned()
        .collect();
    if chosen.is_empty() {
        return Err("--exclude-disk leaves no disk here to dump".into());
    }
    // What --only-disk leaves out: nothing, where it isn't given.
    let left_out_by_only: Vec<String> = if only.is_empty() {
        Vec::new()
    } else {
        disks
            .iter()
            .filter(|disk| !chosen.contains(disk) && !exclude.contains(disk))
            .cloned()
            .collect()
    };
    let mut refusals = Vec::new();
    for (disk, why) in needed(exclude, true) {
        refusals.push(format!(
            "--exclude-disk {disk}: the system being dumped needs this disk ({why}), so it can't be left out"
        ));
    }
    for (disk, why) in needed(&left_out_by_only, false) {
        refusals.push(format!(
            "--only-disk leaves out {disk}, which the system being dumped needs ({why}): name it too"
        ));
    }
    if refusals.is_empty() {
        Ok(chosen)
    } else {
        Err(refusals.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    fn here<'a>(name: &'a str, serial: Option<&'a str>, parts: &[&'a str]) -> Here<'a> {
        Here {
            name,
            serials: serial.into_iter().map(str::to_string).collect(),
            parts: parts.to_vec(),
        }
    }

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(ToString::to_string).collect()
    }

    /// Every form a disk is named by, and every refusal.
    #[test]
    fn each_form_and_each_error() {
        let t = Tree::new("disksel");
        t.file("/dev/sda", "")
            .file("/dev/sda1", "")
            .file("/dev/sdb", "")
            .file("/dev/sdb4", "")
            .file("/dev/nvme0n1", "")
            .file("/dev/nvme0n1p2", "");
        t.symlink("/dev/disk/by-id/usb-Stick_X-0:0", "../../sdb")
            .symlink("/dev/disk/by-id/usb-Stick_X-0:0-part4", "../../sdb4")
            .symlink("/dev/disk/by-path/pci-0000:00:1f.2-ata-1", "../../sda");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let disks = [
            here("sda", Some("WD-123"), &["sda1"]),
            here("sdb", Some("TWIN"), &["sdb4"]),
            here("nvme0n1", Some("TWIN"), &["nvme0n1p2"]),
            here("sdc", Some("S3"), &[]),
        ];
        let r = |spec: &str| resolve(&s, "--exclude-disk", spec, &disks);
        // A kernel name, a /dev path, by-id and by-path links, a serial.
        assert_eq!(r("sdb").as_deref(), Ok("sdb"));
        assert_eq!(r("/dev/sdb").as_deref(), Ok("sdb"));
        assert_eq!(r("/dev/disk/by-id/usb-Stick_X-0:0").as_deref(), Ok("sdb"));
        assert_eq!(
            r("/dev/disk/by-path/pci-0000:00:1f.2-ata-1").as_deref(),
            Ok("sda")
        );
        assert_eq!(r("WD-123").as_deref(), Ok("sda"));
        assert_eq!(r("S3").as_deref(), Ok("sdc"));
        // A partition, by name, path or link; by its name alone where the
        // caller has no list of partitions (sdc3).
        for p in ["sdb4", "/dev/sdb4", "/dev/disk/by-id/usb-Stick_X-0:0-part4"] {
            assert_eq!(
                r(p).unwrap_err(),
                format!("--exclude-disk {p}: names partition sdb4; give its disk, sdb")
            );
        }
        assert!(r("nvme0n1p2").unwrap_err().contains("give its disk, nvme0n1"));
        assert!(r("sdc3").unwrap_err().contains("names partition sdc3; give its disk, sdc"));
        // A serial two disks have, and one none has.
        assert_eq!(
            r("TWIN").unwrap_err(),
            "--exclude-disk TWIN: 2 disks have that serial (sdb, nvme0n1); give one by its kernel name or a /dev/disk/by-path link"
        );
        assert_eq!(
            r("NOPE").unwrap_err(),
            "--exclude-disk NOPE: no whole disk here has that name or serial (disks here: sda, sdb, nvme0n1, sdc)"
        );
        // A name that is no whole disk here (a device-mapper node, a path
        // to nothing).
        assert!(r("dm-0").unwrap_err().contains("no whole disk here"));
        assert!(
            r("/dev/disk/by-id/gone")
                .unwrap_err()
                .contains("--exclude-disk /dev/disk/by-id/gone: that is no whole disk here")
        );
        assert!(r("").is_err());
        // The two lists: kernel names, once each; the same disk in both is
        // refused, whatever names it.
        assert_eq!(
            resolve_lists(&s, &v(&["sda", "/dev/sda", "WD-123"]), &v(&["sdb"]), &disks),
            Ok((v(&["sda"]), v(&["sdb"])))
        );
        assert_eq!(
            resolve_lists(&s, &v(&["/dev/disk/by-id/usb-Stick_X-0:0"]), &v(&["sdb"]), &disks)
                .unwrap_err(),
            "sdb is named by both --only-disk and --exclude-disk; give it to one of them"
        );
        let e = resolve_lists(&s, &v(&["sda"]), &v(&["sdb4"]), &disks).unwrap_err();
        assert!(e.starts_with("--exclude-disk sdb4: names partition"), "{e}");
    }

    /// An eMMC with its boot partitions as disks of their own; `NVMe`
    /// namespaces of one controller; a virtio disk's serial, which only its
    /// own sysfs file and udev's `ID_SERIAL` give.
    #[test]
    fn emmc_namespaces_and_virtio_serials() {
        let t = Tree::new("disksel-emmc");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let disks = [
            here("mmcblk0", Some("0x1234"), &["mmcblk0p1"]),
            here("mmcblk0boot0", Some("0x1234"), &[]),
            here("mmcblk0boot1", Some("0x1234"), &[]),
            here("mmcblk0rpmb", Some("0x1234"), &[]),
            here("nvme0n1", Some("NV1"), &[]),
            here("nvme0n2", Some("NV1"), &[]),
            here("sda", None, &[]),
        ];
        let r = |spec: &str| resolve(&s, "--exclude-disk", spec, &disks);
        // The eMMC's serial is the eMMC's, not three disks'.
        assert_eq!(r("0x1234").as_deref(), Ok("mmcblk0"));
        assert_eq!(r("mmcblk0boot1").as_deref(), Ok("mmcblk0boot1"));
        // Its name takes its hardware partitions along, in either list,
        // unless the other list names one.
        assert_eq!(
            resolve_lists(&s, &[], &v(&["0x1234"]), &disks),
            Ok((vec![], v(&["mmcblk0", "mmcblk0boot0", "mmcblk0boot1", "mmcblk0rpmb"])))
        );
        assert_eq!(
            resolve_lists(&s, &v(&["mmcblk0"]), &v(&["mmcblk0boot0"]), &disks),
            Ok((v(&["mmcblk0", "mmcblk0boot1", "mmcblk0rpmb"]), v(&["mmcblk0boot0"])))
        );
        // Namespaces share the controller's serial: still refused, saying
        // to give the namespace.
        assert_eq!(
            r("NV1").unwrap_err(),
            "--exclude-disk NV1: that serial is the NVMe controller's, which its namespaces nvme0n1, nvme0n2 all have; give the namespace by its kernel name, such as --exclude-disk nvme0n1"
        );
        assert!(all_namespaces(&["nda0", "nda1"]) && !all_namespaces(&["nvme0n1", "sda"]));
        assert_eq!(companion_of("mmcblk0boot0", &disks), Some("mmcblk0"));
        assert_eq!(companion_of("sdaboot0", &disks), None);
        // virtio: the serial is in /sys/block/vdb/serial and udev's
        // ID_SERIAL, not device/serial or ID_SERIAL_SHORT.  BlockDev takes
        // the first (holt-json.md open question 43).
        t.disk("vdb", "254:16", &[0u8; 4096], 512)
            .file("/sys/block/vdb/serial", "BKO-STICK\n")
            .file("/run/udev/data/b254:16", "E:ID_SERIAL=BKO-STICK2\n");
        let b = crate::blockdev::scan(&s)
            .into_iter()
            .find(|b| b.name == "vdb")
            .unwrap();
        assert_eq!(b.serial.as_deref(), Some("BKO-STICK"));
        assert_eq!(linux_serials(&s, &b), ["BKO-STICK", "BKO-STICK2"]);
        // A SAS disk: udev's serials are its WWN, which was all there was
        // before Linux 7.1 gave it a device/serial, its own.
        t.disk("sda", "8:0", &[0u8; 4096], 512).file(
            "/run/udev/data/b8:0",
            "E:ID_SERIAL=35000c500a1b2c3d4\nE:ID_SERIAL_SHORT=5000c500a1b2c3d4\n",
        );
        let sda = || {
            let all = crate::blockdev::scan(&s);
            linux_serials(&s, all.iter().find(|b| b.name == "sda").unwrap())
        };
        assert_eq!(sda(), ["5000c500a1b2c3d4", "35000c500a1b2c3d4"]);
        t.file("/sys/block/sda/device/serial", "Z1Z0ABCD\n");
        assert_eq!(sda(), ["Z1Z0ABCD", "5000c500a1b2c3d4", "35000c500a1b2c3d4"]);
    }

    #[test]
    fn partition_names_by_shape() {
        assert!(looks_like_partition("sda", "sda1"));
        assert!(looks_like_partition("nvme0n1", "nvme0n1p12"));
        assert!(looks_like_partition("mmcblk0", "mmcblk0p1"));
        assert!(looks_like_partition("da0", "da0p3"));
        assert!(looks_like_partition("ada0", "ada0s1a"));
        assert!(looks_like_partition("ada0", "ada0s1"));
        // Another disk, not a partition: sda10 isn't sda1's, nvme0n10 isn't
        // nvme0n1's, sdaa isn't sda's.
        assert!(!looks_like_partition("nvme0n1", "nvme0n10"));
        assert!(!looks_like_partition("da1", "da10"));
        assert!(!looks_like_partition("sda", "sdaa"));
        assert!(!looks_like_partition("sda", "sda"));
        assert!(!looks_like_partition("sda", "sdb1"));
    }
}
