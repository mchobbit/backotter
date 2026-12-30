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
    use crate::blockdev::{BlockDev, Udev};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;
    use std::cell::RefCell;

    fn system(tree: &Tree) -> Sys {
        Sys::new(tree.root(), Box::new(FakeRunner::default()), true)
    }

    fn here<'a>(name: &'a str, serials: &[&str], parts: &[&'a str]) -> Here<'a> {
        Here {
            name,
            serials: serials.iter().map(ToString::to_string).collect(),
            parts: parts.to_vec(),
        }
    }

    /// The words of LIST: kernel names, or what a flag is given.
    fn words(list: &str) -> Vec<String> {
        list.split_whitespace().map(str::to_string).collect()
    }

    /// What --only-disk SPEC comes to among DISKS, where no file is there to
    /// look at.
    fn resolved(spec: &str, disks: &[Here<'_>]) -> Result<String, String> {
        resolve(&system(&Tree::new("disksel")), "--only-disk", spec, disks)
    }

    fn refusal(spec: &str, disks: &[Here<'_>]) -> String {
        resolved(spec, disks).unwrap_err()
    }

    /// `resolve_lists` where no file is there to look at.
    fn lists(
        only: &str,
        exclude: &str,
        disks: &[Here<'_>],
    ) -> Result<(Vec<String>, Vec<String>), String> {
        let sys = system(&Tree::new("disksel"));
        resolve_lists(&sys, &words(only), &words(exclude), disks)
    }

    /// An eMMC with every hardware partition as a disk of its own, listed
    /// before it, and a second eMMC.
    fn emmcs() -> [Here<'static>; 6] {
        [
            here("mmcblk0boot0", &["0x1234"], &[]),
            here("mmcblk0boot1", &["0x1234"], &[]),
            here("mmcblk0rpmb", &["0x1234"], &[]),
            here("mmcblk0", &["0x1234"], &["mmcblk0p1"]),
            here("mmcblk1", &["0x5678"], &[]),
            here("mmcblk1boot0", &["0x5678"], &[]),
        ]
    }

    // ----- linux_serials, hidden_path

    /// The serials of a disk sdx whose device/serial, own `serial` file and
    /// udev record (`ID_SERIAL_SHORT`, `ID_SERIAL`) say this.
    fn serials_of(device: Option<&str>, own: &str, short: &str, long: &str) -> Vec<String> {
        // autorewritten
        let tree = Tree::new("disksel-serials");
        tree.file("/sys/block/sdx/serial", own);
        let prop = |key: &str, value: &str| (key.to_string(), value.to_string());
        let disk = BlockDev {
            name: "sdx".into(),
            serial: device.map(str::to_string),
            udev: Udev {
                props: vec![prop("ID_SERIAL", long), prop("ID_SERIAL_SHORT", short)],
                ..Udev::default()
            },
            ..BlockDev::default()
        };
        linux_serials(&system(&tree), &disk)
    }

    #[test]
    fn serials_come_in_order_trimmed_and_once_each() {
        // autorewritten
        assert_eq!(
            serials_of(Some("DEV"), "OWN\n", "SHORT", "LONG"),
            ["DEV", "OWN", "SHORT", "LONG"]
        );
        assert_eq!(
            serials_of(Some(" DEV "), " OWN \n", "\tSHORT", "LONG "),
            ["DEV", "OWN", "SHORT", "LONG"]
        );
        assert_eq!(serials_of(Some("A"), "B", " A", "B "), ["A", "B"]);
        assert_eq!(serials_of(Some("A B"), "", "a b", "A"), ["A B", "a b", "A"]);
    }

    #[test]
    fn blank_serials_are_none() {
        assert_eq!(serials_of(None, "\n", "", "LONG"), ["LONG"]);
        assert_eq!(serials_of(Some(" "), " \n", "\t", "  "), [""; 0]);
    }

    /// The serials of the disk NAME, as `blockdev::scan` finds it in TREE.
    fn scanned_serials(tree: &Tree, name: &str) -> Vec<String> {
        let sys = system(tree);
        let all = crate::blockdev::scan(&sys);
        linux_serials(&sys, all.iter().find(|b| b.name == name).unwrap())
    }

    /// virtio: the serial is in /sys/block/vdb/serial and udev's `ID_SERIAL`,
    /// not device/serial or `ID_SERIAL_SHORT`.
    #[test]
    fn a_virtio_disks_serials() {
        let tree = Tree::new("disksel-virtio");
        tree.disk("vdb", "254:16", &[0; 4096], 512)
            .file("/sys/block/vdb/serial", "BKO-STICK\n")
            .file("/run/udev/data/b254:16", "E:ID_SERIAL=BKO-STICK2\n");
        assert_eq!(scanned_serials(&tree, "vdb"), ["BKO-STICK", "BKO-STICK2"]);
    }

    /// A SAS disk: udev's serials are its WWN, which was all there was before
    /// Linux 7.1 gave it a device/serial, its own.  The old ones still name it.
    #[test]
    fn a_sas_disks_serials_before_and_since_linux_7_1() {
        // autorewritten
        let tree = Tree::new("disksel-sas");
        tree.disk("sda", "8:0", &[0; 4096], 512).file(
            "/run/udev/data/b8:0",
            "E:ID_SERIAL=35000c500a1b2c3d4\nE:ID_SERIAL_SHORT=5000c500a1b2c3d4\n",
        );
        let wwn = ["5000c500a1b2c3d4", "35000c500a1b2c3d4"];
        assert_eq!(scanned_serials(&tree, "sda"), wwn);
        tree.file("/sys/block/sda/device/serial", "Z1Z0ABCD\n");
        assert_eq!(scanned_serials(&tree, "sda"), ["Z1Z0ABCD", wwn[0], wwn[1]]);
    }

    /// One path to a namespace has no serial of its own to be named by.
    #[test]
    fn a_hidden_disk_has_no_serials() {
        // autorewritten
        let tree = Tree::new("disksel-hidden");
        let sys = system(&tree);
        let disk = BlockDev {
            name: "nvme0c0n1".into(),
            serial: Some("NV1".into()),
            udev: Udev {
                props: vec![("ID_SERIAL".into(), "Model_NV1".into())],
                ..Udev::default()
            },
            ..BlockDev::default()
        };
        for (file, hidden) in [
            (None, false),
            (Some("0\n"), false),
            (Some("11\n"), false),
            (Some("1\n"), true),
        ] {
            if let Some(text) = file {
                tree.file("/sys/block/nvme0c0n1/hidden", text);
            }
            assert_eq!(hidden_path(&sys, "nvme0c0n1"), hidden, "{file:?}");
            assert_eq!(linux_serials(&sys, &disk).is_empty(), hidden, "{file:?}");
        }
        assert!(!hidden_path(&sys, "nvme0n1"));
    }

    // ----- names by their shape

    #[test]
    fn hardware_partitions_belong_to_their_emmc() {
        // autorewritten
        let disks = [
            here("mmcblk0", &[], &[]),
            here("mmcblk1", &[], &[]),
            here("mmcblk10", &[], &[]),
            here("sda", &[], &[]),
        ];
        for (name, emmc) in [
            ("mmcblk0boot0", Some("mmcblk0")),
            ("mmcblk0boot1", Some("mmcblk0")),
            ("mmcblk0boot12", Some("mmcblk0")),
            ("mmcblk0rpmb", Some("mmcblk0")),
            ("mmcblk10boot0", Some("mmcblk10")),
            // An eMMC that isn't here.
            ("mmcblk2boot0", None),
            ("mmcblk2rpmb", None),
            // The eMMC itself, its partition, and no hardware partition.
            ("mmcblk0", None),
            ("mmcblk0p1", None),
            ("mmcblk0boot", None),
            ("mmcblk0boot0p1", None),
            ("mmcblk0bootx", None),
            ("mmcblk0rpmb0", None),
            // Another kind of disk has none.
            ("sdaboot0", None),
            ("sdarpmb", None),
        ] {
            assert_eq!(companion_of(name, &disks), emmc, "{name}");
        }
    }

    #[test]
    fn namespaces_by_name() {
        // autorewritten
        for name in ["nvme0n1", "nvme12n34", "nda0", "nda12", "nvd3"] {
            assert!(all_namespaces(&[name]), "{name}");
        }
        let others = "sda nvme0 nvme0n nvmen1 nvme0n1p1 nvme0c0n1 nda nvd nda0p1 da0";
        for name in others.split(' ') {
            assert!(!all_namespaces(&[name]), "{name}");
            assert!(!all_namespaces(&["nvme0n1", name]), "nvme0n1 and {name}");
        }
        assert!(!all_namespaces(&["sda", "nvme0n1"]));
        assert!(all_namespaces(&["nvme0n1", "nda0", "nvd0"]));
    }

    #[test]
    fn partitions_by_name() {
        // autorewritten
        for (disk, partitions) in [
            ("sda", "sda1 sda15"),
            ("nvme0n1", "nvme0n1p12"),
            ("mmcblk0", "mmcblk0p1"),
            ("da0", "da0p3"),
            ("ada0", "ada0s1 ada0s1a ada0s1h"),
        ] {
            for name in partitions.split(' ') {
                assert!(looks_like_partition(disk, name), "{name} of {disk}");
            }
        }
        for (disk, others) in [
            // Itself, and other disks.
            ("sda", "sda sdaa sdaa1 sdb1"),
            ("da1", "da1 da10"),
            ("nvme0n1", "nvme0n10"),
            ("mmcblk0", "mmcblk0boot0"),
            // No number, or something else about it.
            ("da0", "da0p da0s da0pa da0ps1"),
            ("ada0", "ada0s1i ada0s1ab"),
        ] {
            for name in others.split(' ') {
                assert!(!looks_like_partition(disk, name), "{name} of {disk}");
            }
        }
    }

    // ----- resolve

    /// A tree with sda, sdb and a partition in /dev, and links to them.
    fn dev_tree() -> Tree {
        // autorewritten
        let tree = Tree::new("disksel-dev");
        tree.file("/dev/sda", "")
            .file("/dev/sdb", "")
            .file("/dev/sdb4", "")
            .symlink("/dev/disk/by-id/usb-Stick_X-0:0", "../../sdb")
            .symlink("/dev/disk/by-id/usb-Stick_X-0:0-part4", "../../sdb4")
            .symlink("/dev/disk/by-path/pci-0000:00:1f.2-ata-1", "../../sda")
            .symlink("/run/stick", "../dev/sdb");
        tree
    }

    #[test]
    fn every_form_names_the_disk() {
        // autorewritten
        let tree = dev_tree();
        let sys = system(&tree);
        let disks = [
            here("sda", &["WD-123", "5000c500a1b2c3d4"], &["sda1"]),
            here("sdb", &["STICK"], &["sdb4"]),
        ];
        for (spec, name) in [
            ("sdb", "sdb"),
            ("/dev/sdb", "sdb"),
            ("/dev/disk/by-id/usb-Stick_X-0:0", "sdb"),
            ("/dev/disk/by-path/pci-0000:00:1f.2-ata-1", "sda"),
            ("/run/stick", "sdb"),
            ("WD-123", "sda"),
            ("5000c500a1b2c3d4", "sda"),
            ("STICK", "sdb"),
        ] {
            let got = resolve(&sys, "--only-disk", spec, &disks);
            assert_eq!(got.as_deref(), Ok(name), "{spec}");
        }
    }

    #[test]
    fn a_partition_is_refused_with_its_disk() {
        // autorewritten
        let tree = dev_tree();
        let sys = system(&tree);
        // sdc's partitions, and da0's, are told by their names alone.
        let disks = [
            here("sdb", &[], &["sdb4", "odd9"]),
            here("sdc", &[], &[]),
            here("da0", &[], &[]),
        ];
        for (spec, partition, disk) in [
            ("sdb4", "sdb4", "sdb"),
            ("/dev/sdb4", "sdb4", "sdb"),
            ("/dev/disk/by-id/usb-Stick_X-0:0-part4", "sdb4", "sdb"),
            ("/dev/odd9", "odd9", "sdb"),
            ("sdc3", "sdc3", "sdc"),
            ("/dev/sdc3", "sdc3", "sdc"),
            ("da0s1a", "da0s1a", "da0"),
        ] {
            assert_eq!(
                resolve(&sys, "--exclude-disk", spec, &disks),
                Err(format!(
                    "--exclude-disk {spec}: names partition {partition}; give its disk, {disk}"
                ))
            );
        }
    }

    #[test]
    fn a_spec_that_names_nothing_here() {
        // autorewritten
        let sys = system(&Tree::new("disksel"));
        let disks = [here("sda", &["", "WD-123"], &[]), here("sdb", &[], &[])];
        let no_name = "no whole disk here has that name or serial (disks here: sda, sdb)";
        let no_path = "that is no whole disk here (disks here: sda, sdb)";
        for (spec, why) in [
            ("dm-0", no_name),
            // A name counts only as it is, blanks and case too.
            ("sda ", no_name),
            (" sda", no_name),
            ("SDA", no_name),
            // A serial counts only whole, in its own case.
            ("WD-12", no_name),
            ("wd-123", no_name),
            (" ", no_name),
            ("/dev/disk/by-id/gone", no_path),
            ("/", no_path),
        ] {
            assert_eq!(
                resolve(&sys, "--only-disk", spec, &disks),
                Err(format!("--only-disk {spec}: {why}"))
            );
        }
        // An empty spec isn't the empty serial.
        assert_eq!(refusal("", &disks), "--only-disk needs a disk");
        assert_eq!(
            refusal("sda", &[]),
            "--only-disk sda: no whole disk here has that name or serial (disks here: )"
        );
    }

    /// A name goes before a partition, a listed partition before one told by
    /// its name, any partition before a serial; and a path is no serial.
    #[test]
    fn what_a_spec_is_taken_for_first() {
        // autorewritten
        let name_and_serial = [here("sda", &["sdb"], &[]), here("sdb", &["sda"], &[])];
        assert_eq!(resolved("sda", &name_and_serial).as_deref(), Ok("sda"));
        assert_eq!(resolved("sdb", &name_and_serial).as_deref(), Ok("sdb"));

        let disk_and_partition = [here("sda", &[], &["sda1"]), here("sda1", &[], &[])];
        assert_eq!(resolved("sda1", &disk_and_partition).as_deref(), Ok("sda1"));

        let listed_and_by_name = [here("sda", &[], &[]), here("md0", &[], &["sda1"])];
        assert_eq!(
            refusal("sda1", &listed_and_by_name),
            "--only-disk sda1: names partition sda1; give its disk, md0"
        );

        let partition_and_serial = [here("sda", &[], &[]), here("sdb", &["sda1"], &[])];
        assert_eq!(
            refusal("sda1", &partition_and_serial),
            "--only-disk sda1: names partition sda1; give its disk, sda"
        );

        let path_as_serial = [here("sda", &["/dev/x", "x"], &[])];
        assert_eq!(
            refusal("/dev/x", &path_as_serial),
            "--only-disk /dev/x: that is no whole disk here (disks here: sda)"
        );
    }

    #[test]
    fn a_serial_several_disks_have() {
        // autorewritten
        let twins = [
            here("nvme0n1", &["X", "TWIN"], &[]),
            here("sda", &["OTHER"], &[]),
            here("sdc", &["TWIN"], &[]),
            here("sdb", &["TWIN"], &[]),
        ];
        assert_eq!(
            refusal("TWIN", &twins),
            "--only-disk TWIN: 3 disks have that serial (nvme0n1, sdc, sdb); give one by its kernel name or a /dev/disk/by-path link"
        );
        assert_eq!(resolved("X", &twins).as_deref(), Ok("nvme0n1"));
    }

    #[test]
    fn a_controllers_serial_names_no_one_namespace() {
        // autorewritten
        let sys = system(&Tree::new("disksel"));
        for [a, b, c] in [
            ["nvme0n2", "nvme0n1", "nvme0n3"],
            ["nda0", "nda1", "nda2"],
            ["nvd0", "nvd1", "nvd2"],
        ] {
            let disks = [a, b, c].map(|name| here(name, &["NV1"], &[]));
            for flag in ["--only-disk", "--exclude-disk"] {
                assert_eq!(
                    resolve(&sys, flag, "NV1", &disks),
                    Err(format!(
                        "{flag} NV1: that serial is the NVMe controller's, which its namespaces {a}, {b}, {c} all have; give the namespace by its kernel name, such as {flag} {a}"
                    ))
                );
            }
        }
        let one = [here("nvme0n1", &["NV1"], &[])];
        assert_eq!(resolved("NV1", &one).as_deref(), Ok("nvme0n1"));
    }

    #[test]
    fn an_emmcs_serial_is_the_emmcs() {
        // autorewritten
        assert_eq!(resolved("0x1234", &emmcs()).as_deref(), Ok("mmcblk0"));
        for name in ["mmcblk0boot1", "mmcblk0rpmb"] {
            assert_eq!(resolved(name, &emmcs()).as_deref(), Ok(name));
        }

        // With another disk of that serial: the eMMC still counts once.
        let twin = [
            here("mmcblk0", &["S"], &[]),
            here("mmcblk0boot0", &["S"], &[]),
            here("sda", &["S"], &[]),
        ];
        assert_eq!(
            refusal("S", &twin),
            "--only-disk S: 2 disks have that serial (mmcblk0, sda); give one by its kernel name or a /dev/disk/by-path link"
        );

        // An eMMC without that serial doesn't stand for its partitions.
        let other_serial = [
            here("mmcblk0", &["S"], &[]),
            here("mmcblk0boot0", &["B"], &[]),
        ];
        assert_eq!(resolved("B", &other_serial).as_deref(), Ok("mmcblk0boot0"));
    }

    // ----- resolve_lists

    #[test]
    fn lists_are_kernel_names_in_order_once_each() {
        // autorewritten
        let tree = dev_tree();
        let disks = [
            here("sda", &["WD-123"], &[]),
            here("sdb", &[], &[]),
            here("sdc", &["S3"], &[]),
        ];
        let only = words("S3 /dev/sda sdc WD-123 sda");
        let exclude = words("/dev/disk/by-id/usb-Stick_X-0:0 sdb");
        assert_eq!(
            resolve_lists(&system(&tree), &only, &exclude, &disks),
            Ok((words("sdc sda"), words("sdb")))
        );
        for (only, exclude) in [("", ""), ("", "sdb sda"), ("sdb", "sdc sda")] {
            assert_eq!(
                lists(only, exclude, &disks),
                Ok((words(only), words(exclude)))
            );
        }
    }

    #[test]
    fn the_first_bad_spec_is_the_error() {
        // autorewritten
        let disks = [here("sda", &[], &["sda1"]), here("sdb", &[], &[])];
        for (only, exclude, flag) in [
            ("sda sda1 dm-0", "dm-1", "--only-disk"),
            ("sda sda", "sdb sda1 dm-0", "--exclude-disk"),
            // Also before a disk that both lists name.
            ("sda sdb", "sda sdb sda1", "--exclude-disk"),
        ] {
            assert_eq!(
                lists(only, exclude, &disks).unwrap_err(),
                format!("{flag} sda1: names partition sda1; give its disk, sda")
            );
        }
    }

    /// Whatever names it in each; the first of --only-disk's, if several.
    #[test]
    fn a_disk_in_both_lists_is_refused() {
        // autorewritten
        let disks = [
            here("sda", &["S1"], &[]),
            here("sdb", &["S2"], &[]),
            here("sdc", &[], &[]),
        ];
        assert_eq!(
            lists("sdc S2 sda", "S1 sdb", &disks).unwrap_err(),
            "sdb is named by both --only-disk and --exclude-disk; give it to one of them"
        );
    }

    #[test]
    fn an_emmc_takes_its_hardware_partitions_along() {
        // autorewritten
        let whole = "mmcblk0 mmcblk0boot0 mmcblk0boot1 mmcblk0rpmb";
        for (only, exclude, want_only, want_exclude) in [
            ("0x1234", "", whole, ""),
            ("", "mmcblk0", "", whole),
            ("mmcblk0", "mmcblk1", whole, "mmcblk1 mmcblk1boot0"),
            // After all that the list names, and once each.
            (
                "mmcblk0 mmcblk0rpmb mmcblk1",
                "",
                "mmcblk0 mmcblk0rpmb mmcblk1 mmcblk0boot0 mmcblk0boot1 mmcblk1boot0",
                "",
            ),
            // Not one that the other list names.
            (
                "mmcblk0",
                "mmcblk0boot0",
                "mmcblk0 mmcblk0boot1 mmcblk0rpmb",
                "mmcblk0boot0",
            ),
            (
                "mmcblk0boot0",
                "mmcblk0",
                "mmcblk0boot0",
                "mmcblk0 mmcblk0boot1 mmcblk0rpmb",
            ),
            // They don't take the eMMC along, nor each other.
            ("mmcblk0rpmb", "", "mmcblk0rpmb", ""),
        ] {
            assert_eq!(
                lists(only, exclude, &emmcs()),
                Ok((words(want_only), words(want_exclude))),
                "--only-disk {only} --exclude-disk {exclude}"
            );
        }
    }

    // ----- choose

    /// The calls of `choose`'s closure, in order, each with its arguments.
    type Asked = Vec<(Vec<String>, bool)>;

    /// What `choose` gives when the system needs the disks NEEDED, each for
    /// the reason next to it ("swap" only where `choose` asks with swap), and
    /// what it asks.
    fn chosen(
        only: &str,
        exclude: &str,
        disks: &str,
        needed: &[(&str, &str)],
    ) -> (Result<Vec<String>, String>, Asked) {
        // autorewritten
        let calls = RefCell::new(Vec::new());
        let kept = choose(
            &words(only),
            &words(exclude),
            &words(disks),
            |left_out, swap| {
                calls.borrow_mut().push((left_out.to_vec(), swap));
                needed
                    .iter()
                    .filter(|(disk, why)| {
                        left_out.iter().any(|d| d == disk) && (swap || *why != "swap")
                    })
                    .map(|(disk, why)| (disk.to_string(), why.to_string()))
                    .collect()
            },
        );
        (kept, calls.into_inner())
    }

    #[test]
    fn neither_flag_chooses_nothing_and_asks_nothing() {
        assert_eq!(
            chosen("", "", "sda sdb", &[("sda", "/")]),
            (Ok(vec![]), vec![])
        );
    }

    /// The disks kept, and what the system is asked about: the excluded ones
    /// with swap, then those --only-disk leaves out without, even if none.
    #[test]
    fn the_disks_kept_and_those_asked_about() {
        // autorewritten
        for (only, exclude, kept, left_out) in [
            // --only-disk's, in its order; the rest in the disks' order.
            ("sdc sda", "", "sdc sda", "sdb sdd"),
            ("sda sdb sdc sdd", "", "sda sdb sdc sdd", ""),
            // All but --exclude-disk's, in the disks' order.
            ("", "sdc sda", "sdb sdd", ""),
            // Both.
            ("sdd sda", "sdb", "sdd sda", "sdc"),
            ("sdd sda", "sda", "sdd", "sdb sdc"),
            // Disks that aren't among those a dump keeps: ZFS volumes.
            ("zd0", "zd16", "zd0", "sda sdb sdc sdd"),
        ] {
            assert_eq!(
                chosen(only, exclude, "sda sdb sdc sdd", &[]),
                (
                    Ok(words(kept)),
                    vec![(words(exclude), true), (words(left_out), false)]
                ),
                "--only-disk {only} --exclude-disk {exclude}"
            );
        }
    }

    /// Refused before the system is asked what it needs.
    #[test]
    fn no_disk_left_is_refused() {
        // autorewritten
        for (only, disks) in [("", "sda"), ("sda", "sda sdb")] {
            assert_eq!(
                chosen(only, "sda", disks, &[("sda", "/")]),
                (
                    Err("--exclude-disk leaves no disk here to dump".into()),
                    vec![]
                ),
                "--only-disk {only}, of {disks}"
            );
        }
    }

    #[test]
    fn a_disk_the_system_needs_cant_be_left_out() {
        // autorewritten
        let needed = [
            ("sda", "/ is on it"),
            ("sdb", "swap"),
            ("sdc", "/home is on it"),
        ];
        let kept = |only: &str, exclude: &str| chosen(only, exclude, "sda sdb sdc sdd", &needed).0;
        assert_eq!(
            kept("", "sda").unwrap_err(),
            "--exclude-disk sda: the system being dumped needs this disk (/ is on it), so it can't be left out"
        );
        assert_eq!(
            kept("sdb", "").unwrap_err(),
            "--only-disk leaves out sda, which the system being dumped needs (/ is on it): name it too; \
             --only-disk leaves out sdc, which the system being dumped needs (/home is on it): name it too"
        );
        // Every reason, the excluded disks' first.
        assert_eq!(
            kept("sdd", "sdb sdc").unwrap_err(),
            "--exclude-disk sdb: the system being dumped needs this disk (swap), so it can't be left out; \
             --exclude-disk sdc: the system being dumped needs this disk (/home is on it), so it can't be left out; \
             --only-disk leaves out sda, which the system being dumped needs (/ is on it): name it too"
        );
        // The rescue stick's swap: --only-disk leaves it out silently.
        assert_eq!(kept("sda sdc", ""), Ok(words("sda sdc")));
    }
}
