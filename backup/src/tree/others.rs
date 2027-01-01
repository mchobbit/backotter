//! File systems on the machine's other disks (docs/design/bko-backup.md,
//! Run step 4, third rule; Setup step 3).  Every file system the system
//! mounts, or fstab mounts without `nofail` (and not `noauto`), on an
//! internal disk that isn't recorded must be left out by setup (said in
//! the result), else the run is refused: a disk added after setup needs
//! setup again (planted fault F15).
//!
//! - One on several disks (a btrfs or bcachefs, a ZFS pool, an md array)
//!   has all its internal ones recorded, or none: load can't make it from
//!   some of them, left out or not.
//! - A disk is internal when it is neither removable nor on USB (nor an SD
//!   card), or when fstab names a file system of it without `nofail` (the
//!   restored system would wait for it at boot).
//! - One on a removable disk isn't judged, but said: not in the backup, or,
//!   when its other disks are recorded, that a restore can't make it without
//!   that one.  So is one on no disk of the machine (a network block device,
//!   nbd).
//! - Never judged nor said: the target's own file system, the tool's own
//!   mounts, and file systems with no block device (network ones).
//!
//! Pure: the machine's facts are gathered by `facts.rs`.

use super::sources::pool_of;
use super::{Setup, fs_shown, printable};
use bko_holt::mounts::{FstabEntry, Mount};
use std::collections::{BTreeMap, BTreeSet};

/// A whole disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Disk {
    pub removable: bool,
    pub usb: bool,
    /// An SD card (`mmcblkN` whose device type is `SD`).
    pub sd: bool,
    pub model: Option<String>,
    /// The serial shown.
    pub serial: Option<String>,
    /// The others bko-holt reads for it, which `--only-disk` takes too
    /// (udev's; `disksel::linux_serials`).
    pub other_serials: Vec<String>,
    /// 0 when it isn't known.
    pub size_bytes: u64,
}

impl Disk {
    /// Every serial `--only-disk` takes it by, the one shown first.
    pub fn serials(&self) -> Vec<String> {
        let shown = self.serial.iter();
        shown.chain(&self.other_serials).cloned().collect()
    }
}

/// What the machine shows, gathered once (`facts::gather`).  Devices and
/// disks go by their kernel names (`vda2`, `dm-0`; `vda`).
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// The mount table (the tool's own namespace).
    pub mounts: Vec<Mount>,
    pub fstab: Vec<FstabEntry>,
    /// The block device a mount's source, an fstab spec or a `MAJ:MIN`
    /// stands for.
    pub resolve: BTreeMap<String, String>,
    /// Each block device's whole disks, through partitions and stacks.
    pub disks_of: BTreeMap<String, Vec<String>>,
    /// The block devices on none of the machine's disks, though not on a
    /// file or in memory: a network block device (nbd).
    pub elsewhere: BTreeSet<String>,
    /// Every whole disk, in use or not.
    pub disks: BTreeMap<String, Disk>,
    /// A block device's file system UUID.
    pub uuid_of: BTreeMap<String, String>,
    /// Each imported pool's vdevs.
    pub pools: BTreeMap<String, Vec<String>>,
    /// Each imported pool's GUID.
    pub pool_guids: BTreeMap<String, String>,
    /// The pools of the ZFS volumes a block device is on.
    pub volume_pools: BTreeMap<String, BTreeSet<String>>,
    /// The devices of each mounted btrfs or bcachefs on several, under the
    /// name of each of them (a mount names one).
    pub members: BTreeMap<String, Vec<String>>,
}

impl Facts {
    /// The block devices a mount of FSTYPE from SOURCE (device number
    /// DEVNO) rests on: a pool's vdevs for ZFS, else its device, with the
    /// others of a btrfs or bcachefs on several.  Empty if there is none.
    pub fn devices(&self, fstype: &str, source: &str, devno: Option<&str>) -> Vec<String> {
        // autorewritten
        if fstype == "zfs" {
            return self.pools.get(pool_of(source)).cloned().unwrap_or_default();
        }
        // Major 0 is no block device's: the kernel numbers btrfs, network and
        // pseudo file systems so.
        let devno = devno.filter(|n| !n.starts_with("0:"));
        let named = self.resolve.get(source);
        let Some(dev) = named.or_else(|| self.resolve.get(devno?)) else {
            return Vec::new();
        };
        let members = self.members.get(dev).cloned();
        members.unwrap_or_else(|| vec![dev.clone()])
    }

    /// The whole disks under DEVS.
    pub fn disks_under(&self, devs: &[String]) -> BTreeSet<String> {
        devs.iter()
            .filter_map(|d| self.disks_of.get(d))
            .flatten()
            .cloned()
            .collect()
    }

    /// Disk D with what is known of it: `sda (MODEL, 1 TiB, serial S)`,
    /// `printable`.
    fn disk_shown(&self, d: &str) -> String {
        // autorewritten
        let Some(disk) = self.disks.get(d) else {
            return d.to_string();
        };
        let size = (disk.size_bytes > 0).then(|| bko_holt::report::human(disk.size_bytes));
        let serial = disk.serial.as_ref().map(|s| format!("serial {s}"));
        let known: Vec<String> = [disk.model.clone(), size, serial]
            .into_iter()
            .flatten()
            .collect();
        if known.is_empty() {
            d.to_string()
        } else {
            printable(&format!("{d} ({})", known.join(", "))).into_owned()
        }
    }
}

/// Mounts the tool makes for itself: never judged.
pub const OWN_MOUNTS: &str = "/run/bko-backup";

/// An fstab entry the restored system mounts at boot and waits for: a
/// file system at an absolute path, not swap, `noauto`, `nofail`, a bind,
/// a network or a pseudo file system.
pub fn waited_for(e: &FstabEntry) -> bool {
    const NEVER_TYPES: [&str; 10] = [
        "swap", "proc", "sysfs", "devpts", "tmpfs", "devtmpfs", "none", "nfs", "nfs4", "cifs",
    ];
    const NEVER_OPTIONS: [&str; 5] = ["noauto", "nofail", "bind", "rbind", "_netdev"];
    e.file.starts_with('/')
        && !NEVER_TYPES.contains(&e.vfstype.as_str())
        && !e.options.split(',').any(|o| NEVER_OPTIONS.contains(&o))
}

/// One check's state: what was judged, said and refused.
struct Judge<'a> {
    recorded: &'a BTreeSet<String>,
    setup: &'a Setup<'a>,
    facts: &'a Facts,
    /// Disks fstab names without `nofail`: internal, whatever sysfs says.
    fstab_disks: BTreeSet<String>,
    /// The file systems seen, each to be named once: a pool or dataset by its
    /// name, any other by its devices.
    judged: BTreeSet<String>,
    said: Vec<String>,
    refused: Vec<String>,
}

impl Judge<'_> {
    /// WHAT (`printable`), a file system of FSTYPE from SOURCE on block devices DEVS.
    fn judge(&mut self, what: &str, fstype: &str, source: &str, devs: &[String]) {
        // autorewritten
        if devs.is_empty() || self.is_target(devs) {
            return;
        }
        let disks = self.facts.disks_under(devs);
        let elsewhere = disks.is_empty() && devs.iter().any(|d| self.facts.elsewhere.contains(d));
        let unrecorded: Vec<&String> = disks.difference(self.recorded).collect();
        if unrecorded.is_empty() && !elsewhere {
            return;
        }
        let in_part = unrecorded.len() < disks.len();

        // Of a pool some of whose disks are recorded, the pool is judged, not
        // each of its datasets.
        let pool = format!("ZFS pool {}", printable(pool_of(source)));
        let (what, key) = match fstype {
            "zfs" if in_part => (pool.as_str(), pool.clone()),
            "zfs" => (what, source.to_string()),
            _ => (what, devs.join(",")),
        };
        if !self.judged.insert(key) {
            return;
        }

        if elsewhere {
            self.said.push(format!(
                "{what} is on no disk of this machine: not in the backup"
            ));
            return;
        }
        let internal: Vec<&String> = unrecorded
            .iter()
            .copied()
            .filter(|d| self.is_internal(d))
            .collect();
        // DECISION(removable-disks-not-in-backup): file systems on USB, SD and removable disks
        // aren't in the backup, which is said. Alternative: offer them at setup. User, 2026-12-14.
        if internal.is_empty() {
            // A removable, USB or SD disk's: not judged, but said, so every
            // file system left out of the backup is named.
            let on = self.disks_shown(&unrecorded);
            self.said.push(if in_part {
                format!("{what} is on {on} too (removable), which isn't recorded: a restore can't make it without that disk")
            } else {
                format!("{what} on {on} (removable): not in the backup")
            });
            return;
        }
        let on = self.disks_shown(&internal);
        if in_part {
            // Left out or not: load can't make what it has half of.
            self.refused.push(format!(
                "{what} is on {on} too, an internal disk setup didn't record: a restore can't make it without that disk: run setup again, to record it"
            ));
        } else if self.is_left_out(fstype, source, devs) {
            self.said.push(format!(
                "{what} on {on}: left out by setup: a restore doesn't bring it back"
            ));
        } else {
            self.refused.push(format!(
                "{what} is on {on}, an internal disk setup didn't record: run setup again, to record the disk or leave this file system out"
            ));
        }
    }

    fn is_target(&self, devs: &[String]) -> bool {
        self.setup
            .target_uuid
            .is_some_and(|t| self.uuids(devs).any(|u| u.eq_ignore_ascii_case(t)))
    }

    /// Whether disk D is internal.  One of which nothing is known isn't.
    fn is_internal(&self, d: &str) -> bool {
        let built_in = |disk: &Disk| !(disk.removable || disk.usb || disk.sd);
        self.fstab_disks.contains(d) || self.facts.disks.get(d).is_some_and(built_in)
    }

    /// Whether setup left it out: a dataset by its name or with its pool, any
    /// other by a UUID, or with the pools whose volumes it is on.
    fn is_left_out(&self, fstype: &str, source: &str, devs: &[String]) -> bool {
        if fstype == "zfs" {
            return self.setup.left_out_dataset(source) || self.is_pool_left_out(pool_of(source));
        }
        let on_left_out_pools = |d: &String| {
            let pools = self.facts.volume_pools.get(d);
            pools.is_some_and(|pools| pools.iter().all(|p| self.is_pool_left_out(p)))
        };
        self.uuids(devs).any(|u| self.setup.left_out_uuid(u)) || devs.iter().all(on_left_out_pools)
    }

    /// Whether setup left out pool P: as a dataset, or by its GUID (another
    /// pool may have a left-out one's name since).
    fn is_pool_left_out(&self, p: &str) -> bool {
        let guid = self.facts.pool_guids.get(p);
        self.setup.left_out_dataset(p) || guid.is_some_and(|g| self.setup.left_out_pool(g))
    }

    /// The file system UUIDs on DEVS.
    fn uuids(&self, devs: &[String]) -> impl Iterator<Item = &String> {
        devs.iter().filter_map(|d| self.facts.uuid_of.get(d))
    }

    fn disks_shown(&self, disks: &[&String]) -> String {
        let shown: Vec<String> = disks.iter().map(|d| self.facts.disk_shown(d)).collect();
        shown.join(", ")
    }
}

/// The third rule of Run step 4 against FACTS: RECORDED the recorded
/// disks (the dump's `storage.disks`).  Returns what is said (each left-out
/// file system seen) and the refusals.
pub fn check(
    recorded: &BTreeSet<String>,
    setup: &Setup<'_>,
    facts: &Facts,
) -> (Vec<String>, Vec<String>) {
    // autorewritten
    let waited: Vec<(&FstabEntry, Vec<String>)> = facts
        .fstab
        .iter()
        .filter(|e| waited_for(e))
        .map(|e| (e, facts.devices(&e.vfstype, &e.spec, None)))
        .collect();
    let mut j = Judge {
        recorded,
        setup,
        facts,
        fstab_disks: waited
            .iter()
            .flat_map(|(_, devs)| facts.disks_under(devs))
            .collect(),
        judged: BTreeSet::new(),
        said: Vec::new(),
        refused: Vec::new(),
    };
    // The mounts first: what is both mounted and in fstab is named by its
    // mount.
    for m in &facts.mounts {
        if bko_holt::mounts::is_layout_mount(m) && !is_own_mount(m) {
            let devs = mount_devices(facts, m);
            let what = fs_shown(&m.target, &m.fstype, &m.source);
            j.judge(&what, &m.fstype, &m.source, &devs);
        }
    }
    for (e, devs) in &waited {
        let what = format!("fstab's {}", fs_shown(&e.file, &e.vfstype, &e.spec));
        j.judge(&what, &e.vfstype, &e.spec, devs);
    }
    (j.said, j.refused)
}

/// Whether a mounted file system is on a disk of RECORDED and on another
/// that isn't: load refuses half a pool or array, and `check` says or
/// refuses it.
pub fn in_part(recorded: &BTreeSet<String>, facts: &Facts) -> bool {
    facts.mounts.iter().any(|m| {
        let disks = facts.disks_under(&mount_devices(facts, m));
        !disks.is_disjoint(recorded) && !disks.is_subset(recorded)
    })
}

/// Whether M is `OWN_MOUNTS` or under it.
fn is_own_mount(m: &Mount) -> bool {
    m.target
        .strip_prefix(OWN_MOUNTS)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn mount_devices(facts: &Facts, m: &Mount) -> Vec<String> {
    facts.devices(&m.fstype, &m.source, Some(&m.devno))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{LeftOut, LeftOutId};

    // How the lines end, after the disks.
    const NEW: &str = "an internal disk setup didn't record: run setup again, to record the disk or leave this file system out";
    const NEW_IN_PART: &str = "an internal disk setup didn't record: a restore can't make it without that disk: run setup again, to record it";
    const REMOVABLE: &str = "(removable): not in the backup";
    const REMOVABLE_IN_PART: &str =
        "too (removable), which isn't recorded: a restore can't make it without that disk";
    const LEFT_OUT: &str = "left out by setup: a restore doesn't bring it back";
    const NO_DISK: &str = "is on no disk of this machine: not in the backup";

    fn mount(target: &str, fstype: &str, source: &str) -> Mount {
        // autorewritten
        Mount {
            id: 1,
            parent: 0,
            devno: "0:99".into(),
            root: "/".into(),
            target: target.into(),
            options: "rw".into(),
            fstype: fstype.into(),
            source: source.into(),
            super_options: String::new(),
        }
    }

    fn fstab(spec: &str, file: &str, vfstype: &str, options: &str) -> FstabEntry {
        FstabEntry {
            spec: spec.into(),
            file: file.into(),
            vfstype: vfstype.into(),
            options: options.into(),
            freq: 0,
            passno: 0,
        }
    }

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_string()).collect()
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        list(names).into_iter().collect()
    }

    /// Block device DEV on DISKS, found as `/dev/DEV` and `UUID=u-DEV`.
    fn add_device(f: &mut Facts, dev: &str, disks: &[&str]) {
        f.disks_of.insert(dev.into(), list(disks));
        f.uuid_of.insert(dev.into(), format!("u-{dev}"));
        for name in [format!("/dev/{dev}"), format!("UUID=u-{dev}")] {
            f.resolve.insert(name, dev.into());
        }
    }

    /// Internal disks vda, vdb and vdc, the USB disk sdu, the removable sdr
    /// and the SD card mmcblk0, each with partitions, and nothing mounted.
    fn machine() -> Facts {
        // autorewritten
        let mut f = Facts::default();
        for d in ["vda", "vdb", "vdc", "sdu", "sdr", "mmcblk0"] {
            let disk = Disk {
                usb: d == "sdu",
                removable: d == "sdr",
                sd: d == "mmcblk0",
                ..Disk::default()
            };
            f.disks.insert(d.into(), disk);
        }
        for (dev, disk) in [
            ("vda1", "vda"),
            ("vdb1", "vdb"),
            ("vdb2", "vdb"),
            ("vdc1", "vdc"),
            ("vdc2", "vdc"),
            ("sdu1", "sdu"),
            ("sdr1", "sdr"),
            ("mmcblk0p1", "mmcblk0"),
        ] {
            add_device(&mut f, dev, &[disk]);
        }
        f
    }

    /// A btrfs on DEVS, which any of them names.
    fn add_btrfs(f: &mut Facts, devs: &[&str]) {
        for d in devs {
            f.members.insert((*d).into(), list(devs));
        }
    }

    fn uuid(u: &str) -> LeftOutId {
        LeftOutId::Uuid(u.into())
    }

    fn dataset(name: &str) -> LeftOutId {
        LeftOutId::Dataset(name.into())
    }

    fn pool(name: &str, guid: &str) -> LeftOutId {
        LeftOutId::Pool {
            name: name.into(),
            guid: guid.into(),
        }
    }

    /// `check` with the disks RECORDED, the entries IDS left out and the
    /// target's UUID.
    fn check_with(
        recorded: &[&str],
        ids: &[LeftOutId],
        target_uuid: Option<&str>,
        f: &Facts,
    ) -> (Vec<String>, Vec<String>) {
        // autorewritten
        let entry = |id: &LeftOutId| LeftOut {
            id: id.clone(),
            path: None,
        };
        let left_out: Vec<LeftOut> = ids.iter().map(entry).collect();
        let setup = Setup {
            left_out: &left_out,
            target_uuid,
        };
        check(&set(recorded), &setup, f)
    }

    /// Asserts what `check_with` says and refuses, whole lines in order.
    #[track_caller]
    fn assert_lines(got: &(Vec<String>, Vec<String>), said: &[String], refused: &[String]) {
        assert_eq!((&got.0[..], &got.1[..]), (said, refused));
    }

    #[test]
    fn the_shown_serial_comes_first() {
        let mut disk = Disk {
            serial: Some("shown".into()),
            other_serials: list(&["b", "a", "shown"]),
            ..Disk::default()
        };
        assert_eq!(disk.serials(), ["shown", "b", "a", "shown"]);
        disk.serial = None;
        assert_eq!(disk.serials(), ["b", "a", "shown"]);
    }

    #[test]
    fn devices_of_a_mount() {
        // autorewritten
        let mut f = machine();
        f.pools.insert("tank".into(), list(&["vdc1", "vdb1"]));
        add_btrfs(&mut f, &["vdc2", "vdb2"]);
        for (number, dev) in [("254:1", "vda1"), ("254:2", "vdb2"), ("0:50", "vda1")] {
            f.resolve.insert(number.into(), dev.into());
        }
        for (fstype, source, devno, devs) in [
            ("ext4", "/dev/vdb1", None, &["vdb1"][..]),
            // The source before the number, the number when that is unknown.
            ("ext4", "/dev/vdb1", Some("254:1"), &["vdb1"]),
            ("ext4", "/dev/root", Some("254:1"), &["vda1"]),
            ("ext4", "/dev/root", Some("254:9"), &[]),
            ("ext4", "/dev/root", None, &[]),
            // No block device's number.
            ("nfs4", "host:/x", Some("0:50"), &[]),
            // All members, in their order, whichever is named.
            ("btrfs", "/dev/vdb2", None, &["vdc2", "vdb2"]),
            ("btrfs", "/dev/root", Some("254:2"), &["vdc2", "vdb2"]),
            // A pool's vdevs, and nothing else for an unknown pool.
            ("zfs", "tank", None, &["vdc1", "vdb1"]),
            ("zfs", "tank/a@s", None, &["vdc1", "vdb1"]),
            ("zfs", "tank2", Some("254:1"), &[]),
            ("zfs", "/dev/vdb1", Some("254:1"), &[]),
        ] {
            let got = f.devices(fstype, source, devno);
            assert_eq!(got, devs, "{fstype} {source} {devno:?}");
        }
    }

    #[test]
    fn disks_are_sorted_and_named_once() {
        let mut f = machine();
        add_device(&mut f, "md0", &["vdc", "vdb"]);
        let disks = f.disks_under(&list(&["md0", "vdc1", "unknown", "vda1"]));
        assert_eq!(disks, set(&["vda", "vdb", "vdc"]));
        f.mounts = vec![mount("/md", "ext4", "/dev/md0")];
        let line = format!("/md (ext4 /dev/md0) is on vdb, vdc, {NEW}");
        assert_lines(&check_with(&["vda"], &[], None, &f), &[], &[line]);
    }

    #[test]
    fn a_disk_is_shown_with_what_is_known() {
        // autorewritten
        let mut f = machine();
        f.mounts = vec![mount("/srv", "xfs", "/dev/vdb1")];
        for (model, size_bytes, serial, shown) in [
            (Some("M"), 1 << 30, Some("S"), "vdb (M, 1 GiB, serial S)"),
            (Some("M"), 0, Some("S"), "vdb (M, serial S)"),
            (None, 1 << 30, None, "vdb (1 GiB)"),
            (None, 0, None, "vdb"),
        ] {
            let disk = Disk {
                model: model.map(Into::into),
                serial: serial.map(Into::into),
                other_serials: list(&["never shown"]),
                size_bytes,
                ..Disk::default()
            };
            f.disks.insert("vdb".into(), disk);
            let line = format!("/srv (xfs /dev/vdb1) is on {shown}, {NEW}");
            assert_lines(&check_with(&["vda"], &[], None, &f), &[], &[line]);
        }
    }

    #[test]
    fn said_without_control_characters() {
        let mut f = machine();
        let disk = f.disks.get_mut("sdu").unwrap();
        (disk.model, disk.serial) = (Some("M\x1b".into()), Some("S\n".into()));
        for dev in ["/dev/\x1b", "/dev/\n"] {
            f.resolve.insert(dev.into(), "sdu1".into());
        }
        f.mounts = vec![mount("/mnt/\x1b[2J\nx", "ext4", "/dev/\x1b")];
        let on = r"on sdu (M\u{1b}, serial S\n)";
        let line = format!(r"/mnt/\u{{1b}}[2J\nx (ext4 /dev/\u{{1b}}) {on} {REMOVABLE}");
        assert_lines(&check_with(&["vda"], &[], None, &f), &[line], &[]);
        f.mounts.clear();
        // (fstab makes it internal.)
        f.fstab = vec![fstab("/dev/\n", "/a\n", "ext4", "defaults")];
        let line = format!(r"fstab's /a\n (ext4 /dev/\n) is {on}, {NEW}");
        assert_lines(&check_with(&["vda"], &[], None, &f), &[], &[line]);
    }

    #[test]
    fn fstab_entries_waited_for() {
        // autorewritten
        let waits =
            |file: &str, ty: &str, options: &str| waited_for(&fstab("/dev/x", file, ty, options));
        for file in ["/", "/a"] {
            assert!(waits(file, "xfs", "defaults"), "{file}");
        }
        for file in ["none", "a", "", " /a"] {
            assert!(!waits(file, "xfs", "defaults"), "{file:?}");
        }
        for ty in [
            "swap", "proc", "sysfs", "devpts", "tmpfs", "devtmpfs", "none", "nfs", "nfs4", "cifs",
        ] {
            assert!(!waits("/a", ty, "defaults"), "{ty}");
        }
        for ty in ["ext4", "zfs", "NFS", "nfs3", "fuse.sshfs", "overlay"] {
            assert!(waits("/a", ty, "defaults"), "{ty}");
        }
        for option in ["noauto", "nofail", "bind", "rbind", "_netdev"] {
            for options in [
                option.to_string(),
                format!("rw,{option}"),
                format!("{option},rw"),
            ] {
                assert!(!waits("/a", "ext4", &options), "{options}");
            }
            // Whole words only, as they are written.
            for options in [
                format!("x-{option}"),
                format!("{option}=1"),
                format!("rw, {option}"),
                option.to_uppercase(),
            ] {
                assert!(waits("/a", "ext4", &options), "{options}");
            }
        }
    }

    /// Planted fault F15: a disk added after setup.
    #[test]
    fn unrecorded_internal_disks_are_refused() {
        // autorewritten
        let mut f = machine();
        f.pools.insert("tank".into(), list(&["vdc1"]));
        add_device(&mut f, "dm-0", &["vdb"]);
        f.resolve.insert("253:0".into(), "dm-0".into());
        f.mounts = vec![
            mount("/", "ext4", "/dev/vda1"),
            mount("/srv", "xfs", "/dev/vdb1"),
            mount("/nfs", "nfs4", "host:/x"),
            mount("/tank/a", "zfs", "tank/a"),
            Mount {
                devno: "253:0".into(),
                ..mount("/lv", "ext4", "/dev/mapper/vg-lv")
            },
        ];
        f.fstab = vec![
            fstab("UUID=u-vdb2", "/data", "ext4", "defaults"),
            fstab("UUID=u-vdc2", "/backup", "ext4", "defaults,nofail"),
            // Mounted: named by its mount.
            fstab("UUID=u-vdb1", "/srv", "xfs", "defaults"),
        ];
        let refused = [
            format!("/srv (xfs /dev/vdb1) is on vdb, {NEW}"),
            format!("/tank/a (zfs tank/a) is on vdc, {NEW}"),
            format!("/lv (ext4 /dev/mapper/vg-lv) is on vdb, {NEW}"),
            format!("fstab's /data (ext4 UUID=u-vdb2) is on vdb, {NEW}"),
        ];
        assert_lines(&check_with(&["vda"], &[], None, &f), &[], &refused);
        // Only what is on vdc, once vdb is recorded; then nothing.
        let got = check_with(&["vda", "vdb"], &[], None, &f);
        assert_lines(&got, &[], &refused[1..2]);
        assert_lines(&check_with(&["vda", "vdb", "vdc"], &[], None, &f), &[], &[]);
    }

    #[test]
    fn own_and_pseudo_mounts_are_not_judged() {
        // autorewritten
        let mut f = machine();
        for (target, fstype, judged) in [
            ("/run/bko-backup", "ext4", false),
            ("/run/bko-backup/target", "ext4", false),
            ("/run/bko-backup2", "ext4", true),
            ("/run", "ext4", true),
            ("/a", "tmpfs", false),
            ("/a", "overlay", false),
        ] {
            f.mounts = vec![mount(target, fstype, "/dev/vdb1")];
            let (said, refused) = check_with(&["vda"], &[], None, &f);
            assert!(said.is_empty(), "{said:?}");
            assert_eq!(refused.len(), usize::from(judged), "{target} {fstype}");
        }
        // Fstab's are: the tool writes none.
        f.mounts.clear();
        f.fstab = vec![fstab("/dev/vdb1", "/run/bko-backup/a", "squashfs", "ro")];
        let line = format!("fstab's /run/bko-backup/a (squashfs /dev/vdb1) is on vdb, {NEW}");
        assert_lines(&check_with(&["vda"], &[], None, &f), &[], &[line]);
    }

    #[test]
    fn removable_disks_are_said() {
        // autorewritten
        let mut f = machine();
        // A disk of which nothing is known isn't internal either.
        add_device(&mut f, "vdx1", &["vdx"]);
        f.mounts = vec![
            mount("/usb", "ext4", "/dev/sdu1"),
            mount("/removable", "ext4", "/dev/sdr1"),
            mount("/sd", "ext4", "/dev/mmcblk0p1"),
            mount("/unknown", "ext4", "/dev/vdx1"),
        ];
        let said = [
            format!("/usb (ext4 /dev/sdu1) on sdu {REMOVABLE}"),
            format!("/removable (ext4 /dev/sdr1) on sdr {REMOVABLE}"),
            format!("/sd (ext4 /dev/mmcblk0p1) on mmcblk0 {REMOVABLE}"),
            format!("/unknown (ext4 /dev/vdx1) on vdx {REMOVABLE}"),
        ];
        assert_lines(&check_with(&["vda"], &[], None, &f), &said, &[]);
        // Left out makes no difference.
        let got = check_with(&["vda"], &[uuid("u-sdu1")], None, &f);
        assert_lines(&got, &said, &[]);
    }

    /// The restored system would wait for it at boot: all of the disk is
    /// internal, the mounts before fstab's line too.
    #[test]
    fn a_disk_fstab_waits_for_is_internal() {
        // autorewritten
        let mut f = machine();
        add_device(&mut f, "sdr2", &["sdr"]);
        f.mounts = vec![mount("/a", "ext4", "/dev/sdr1")];
        f.fstab = vec![fstab("UUID=u-sdr2", "/b", "ext4", "nofail")];
        let said = format!("/a (ext4 /dev/sdr1) on sdr {REMOVABLE}");
        assert_lines(&check_with(&["vda"], &[], None, &f), &[said], &[]);
        f.fstab[0].options = "defaults".into();
        let refused = [
            format!("/a (ext4 /dev/sdr1) is on sdr, {NEW}"),
            format!("fstab's /b (ext4 UUID=u-sdr2) is on sdr, {NEW}"),
        ];
        assert_lines(&check_with(&["vda"], &[], None, &f), &[], &refused);
    }

    #[test]
    fn the_target_is_not_judged() {
        // autorewritten
        let mut f = machine();
        add_btrfs(&mut f, &["vdb1", "vdc1"]);
        f.pools.insert("tank".into(), list(&["vdc2"]));
        f.mounts = vec![
            mount("/raid", "btrfs", "/dev/vdb1"),
            mount("/tank", "zfs", "tank"),
        ];
        let raid = format!("/raid (btrfs /dev/vdb1) is on vdb, vdc, {NEW}");
        let tank = format!("/tank (zfs tank) is on vdc, {NEW}");
        // One of its devices is enough, in any case.
        for (target, refused) in [
            (None, vec![raid.clone(), tank.clone()]),
            (Some("U-VDC1"), vec![tank]),
            (Some("u-vdc2"), vec![raid]),
        ] {
            assert_lines(&check_with(&["vda"], &[], target, &f), &[], &refused);
        }
    }

    #[test]
    fn on_no_disk_of_the_machine() {
        // autorewritten
        let mut f = machine();
        add_device(&mut f, "nbd0", &[]);
        add_device(&mut f, "loop0", &[]);
        f.elsewhere.insert("nbd0".into());
        f.mounts = vec![
            mount("/net", "ext4", "/dev/nbd0"),
            mount("/net/again", "ext4", "/dev/nbd0"),
            // On a file or in memory: nothing to say.
            mount("/loop", "ext4", "/dev/loop0"),
        ];
        let said = [format!("/net (ext4 /dev/nbd0) {NO_DISK}")];
        assert_lines(&check_with(&["vda"], &[], None, &f), &said, &[]);
        let got = check_with(&["vda"], &[uuid("u-nbd0")], None, &f);
        assert_lines(&got, &said, &[]);
        assert_lines(&check_with(&["vda"], &[], Some("u-nbd0"), &f), &[], &[]);

        // One device elsewhere is enough, if no other is on a disk.
        f.mounts = vec![mount("/raid", "btrfs", "/dev/nbd0")];
        add_btrfs(&mut f, &["loop0", "nbd0"]);
        let said = [format!("/raid (btrfs /dev/nbd0) {NO_DISK}")];
        assert_lines(&check_with(&["vda"], &[], None, &f), &said, &[]);
        add_btrfs(&mut f, &["vdb1", "nbd0"]);
        let refused = [format!("/raid (btrfs /dev/nbd0) is on vdb, {NEW}")];
        assert_lines(&check_with(&["vda"], &[], None, &f), &[], &refused);
        assert_lines(&check_with(&["vda", "vdb"], &[], None, &f), &[], &[]);
    }

    #[test]
    fn each_file_system_is_named_once() {
        // autorewritten
        let mut f = machine();
        f.resolve.insert("/dev/mapper/b".into(), "vdb1".into());
        f.pools.insert("tank".into(), list(&["vdc1"]));
        // Two whose first device is the same: the whole list tells them
        // apart.
        f.members.insert("vdb2".into(), list(&["vdc2", "vdb2"]));
        f.members.insert("vdc2".into(), list(&["vdc2", "vda1"]));
        f.mounts = vec![
            mount("/b", "ext4", "/dev/vdb1"),
            mount("/b/again", "ext4", "/dev/mapper/b"),
            mount("/tank/a", "zfs", "tank/a"),
            mount("/tank/a/again", "zfs", "tank/a"),
            mount("/tank/b", "zfs", "tank/b"),
            mount("/one", "btrfs", "/dev/vdb2"),
            mount("/two", "btrfs", "/dev/vdc2"),
        ];
        let refused = [
            format!("/b (ext4 /dev/vdb1) is on vdb, {NEW}"),
            format!("/tank/a (zfs tank/a) is on vdc, {NEW}"),
            format!("/tank/b (zfs tank/b) is on vdc, {NEW}"),
            format!("/one (btrfs /dev/vdb2) is on vdb, vdc, {NEW}"),
            format!("/two (btrfs /dev/vdc2) is on vda, vdc, {NEW}"),
        ];
        assert_lines(&check_with(&[], &[], None, &f), &[], &refused);
    }

    #[test]
    fn left_out_by_uuid() {
        // autorewritten
        let mut f = machine();
        add_btrfs(&mut f, &["vdb1", "vdc1"]);
        f.mounts = vec![mount("/raid", "btrfs", "/dev/vdb1")];
        let said = [format!("/raid (btrfs /dev/vdb1) on vdb, vdc: {LEFT_OUT}")];
        let refused = [format!("/raid (btrfs /dev/vdb1) is on vdb, vdc, {NEW}")];
        // Any device's, in any case.
        for id in [uuid("u-vdb1"), uuid("U-VDC1")] {
            assert_lines(&check_with(&["vda"], &[id], None, &f), &said, &[]);
        }
        let got = check_with(&["vda"], &[uuid("u-vdb2")], None, &f);
        assert_lines(&got, &[], &refused);
        // What fstab mounts too.
        f.mounts.clear();
        f.fstab = vec![fstab("/dev/vdb2", "/data", "ext4", "defaults")];
        let said = [format!("fstab's /data (ext4 /dev/vdb2) on vdb: {LEFT_OUT}")];
        let got = check_with(&["vda"], &[uuid("u-vdb2")], None, &f);
        assert_lines(&got, &said, &[]);
    }

    #[test]
    fn left_out_datasets_and_pools() {
        // autorewritten
        let mut f = machine();
        f.pools.insert("tank".into(), list(&["vdb1"]));
        f.mounts = vec![
            mount("/tank/a", "zfs", "tank/a"),
            mount("/tank/a/b", "zfs", "tank/a/b"),
            mount("/tank/c", "zfs", "tank/c"),
        ];
        // GUID the imported pool's; LEFT how many of the three are left out.
        for (id, guid, left) in [
            (dataset("tank"), None, 3),
            (dataset("tank/a"), None, 2),
            (dataset("tan"), None, 0),
            (pool("tank", "77"), Some("77"), 3),
            // QA 22: another pool that has its name since isn't left out;
            // the same one under another name is.
            (pool("tank", "77"), Some("88"), 0),
            (pool("tank", "77"), None, 0),
            (pool("old", "77"), Some("77"), 3),
            // A dataset goes by its name, not by its vdev's UUID.
            (uuid("u-vdb1"), None, 0),
        ] {
            f.pool_guids = guid
                .map(|g| ("tank".to_string(), g.to_string()))
                .into_iter()
                .collect();
            let lines = |names: &[&str], end: &str| -> Vec<String> {
                let line = |n: &&str| format!("/{n} (zfs {n}) {end}");
                names.iter().map(line).collect()
            };
            let (out, kept) = ["tank/a", "tank/a/b", "tank/c"].split_at(left);
            let said = lines(out, &format!("on vdb: {LEFT_OUT}"));
            let refused = lines(kept, &format!("is on vdb, {NEW}"));
            assert_lines(&check_with(&["vda"], &[id], None, &f), &said, &refused);
        }
    }

    /// A file system on ZFS volumes is left out with their pools: all its
    /// devices on volumes, and all the pools left out.
    #[test]
    fn left_out_with_the_pools_of_its_volumes() {
        // autorewritten
        let mut f = machine();
        add_btrfs(&mut f, &["vdb1", "vdc1"]);
        f.mounts = vec![mount("/vm", "btrfs", "/dev/vdb1")];
        f.pool_guids.insert("fast".into(), "77".into());
        let both = [dataset("tank"), pool("fast", "77")];
        for (vdb1_on, vdc1_on, ids, left) in [
            (&["tank"][..], &["fast"][..], &both[..], true),
            (&["tank", "fast"], &["tank"], &both, true),
            (&["tank"], &["tank"], &both[..1], true),
            (&["fast"], &["fast"], &both[1..], true),
            (&["tank", "fast"], &["tank"], &both[..1], false),
            (&["tank"], &["fast"], &both[..1], false),
            // One device isn't on a volume.
            (&["tank"], &[], &both, false),
            // Only one dataset of the pool is left out.
            (&["tank"], &["tank"], &[dataset("tank/a")], false),
        ] {
            f.volume_pools = [("vdb1", vdb1_on), ("vdc1", vdc1_on)]
                .into_iter()
                .filter(|(_, pools)| !pools.is_empty())
                .map(|(dev, pools)| (dev.to_string(), set(pools)))
                .collect();
            let (said, refused) = check_with(&["vda"], ids, None, &f);
            let counts = (said.len(), refused.len());
            let expected = if left { (1, 0) } else { (0, 1) };
            assert_eq!(counts, expected, "{vdb1_on:?} {vdc1_on:?} {ids:?}");
        }
    }

    /// QA 8: a file system on several disks: all its internal ones are
    /// recorded, or none.
    #[test]
    fn recorded_in_part() {
        // autorewritten
        let mut f = machine();
        add_device(&mut f, "md0", &["vdb", "vdc"]);
        add_btrfs(&mut f, &["vdb1", "vdc1"]);
        f.pools.insert("tank".into(), list(&["vdb2", "vdc2"]));
        f.mounts = vec![
            mount("/raid", "btrfs", "/dev/vdb1"),
            mount("/raid/sub", "btrfs", "/dev/vdb1"),
            mount("/tank", "zfs", "tank"),
            mount("/tank/a", "zfs", "tank/a"),
            mount("/md", "ext4", "/dev/md0"),
        ];
        // The pool once, not each dataset.
        let in_part_lines = |end: &str| {
            [
                "/raid (btrfs /dev/vdb1)",
                "ZFS pool tank",
                "/md (ext4 /dev/md0)",
            ]
            .map(|what| format!("{what} {end}"))
        };
        assert_lines(&check_with(&["vdb", "vdc"], &[], None, &f), &[], &[]);
        // Left out or not: load can't make half of it either way.
        let left_out = [uuid("u-vdb1"), uuid("u-md0"), dataset("tank")];
        for ids in [&[][..], &left_out] {
            for (recorded, other) in [("vdb", "vdc"), ("vdc", "vdb")] {
                let refused = in_part_lines(&format!("is on {other} too, {NEW_IN_PART}"));
                assert_lines(&check_with(&[recorded], ids, None, &f), &[], &refused);
            }
        }
        // None of them: as a file system on one disk, each dataset named.
        let refused = [
            "/raid (btrfs /dev/vdb1)",
            "/tank (zfs tank)",
            "/tank/a (zfs tank/a)",
            "/md (ext4 /dev/md0)",
        ]
        .map(|what| format!("{what} is on vdb, vdc, {NEW}"));
        assert_lines(&check_with(&["vda"], &[], None, &f), &[], &refused);
        // The other disk a USB one: accepted, and said, left out or not.
        f.disks.get_mut("vdc").unwrap().usb = true;
        let said = in_part_lines(&format!("is on vdc {REMOVABLE_IN_PART}"));
        for ids in [&[][..], &left_out] {
            assert_lines(&check_with(&["vdb"], ids, None, &f), &said, &[]);
        }
    }

    #[test]
    fn a_refusal_names_the_internal_disks_only() {
        // autorewritten
        let mut f = machine();
        add_device(&mut f, "md0", &["sdu", "vda", "vdb"]);
        f.mounts = vec![mount("/md", "ext4", "/dev/md0")];
        let line = |end: &str| [format!("/md (ext4 /dev/md0) {end}")];
        let refused = line(&format!("is on vda, vdb, {NEW}"));
        assert_lines(&check_with(&[], &[], None, &f), &[], &refused);
        let said = line(&format!("on vda, vdb: {LEFT_OUT}"));
        assert_lines(&check_with(&[], &[uuid("u-md0")], None, &f), &said, &[]);
        let refused = line(&format!("is on vdb too, {NEW_IN_PART}"));
        assert_lines(&check_with(&["vda"], &[], None, &f), &[], &refused);
    }

    #[test]
    fn in_part_looks_at_every_mount() {
        // autorewritten
        let mut f = machine();
        add_device(&mut f, "md0", &["vdb", "sdu"]);
        f.resolve.insert("9:0".into(), "md0".into());
        // On one disk each: neither is in part.
        f.mounts = vec![
            mount("/", "ext4", "/dev/vda1"),
            mount("/srv", "ext4", "/dev/vdb1"),
        ];
        f.fstab = vec![fstab("/dev/md0", "/md", "ext4", "defaults")];
        assert!(!in_part(&set(&["vda"]), &f));
        // The tool's own and pseudo ones too, and one its number alone finds.
        for m in [
            mount("/md", "ext4", "/dev/md0"),
            mount("/run/bko-backup/target", "ext4", "/dev/md0"),
            mount("/snap/x", "squashfs", "/dev/md0"),
            Mount {
                devno: "9:0".into(),
                ..mount("/md", "ext4", "/dev/root")
            },
        ] {
            f.mounts.truncate(2);
            f.mounts.push(m);
            for (recorded, expected) in [
                (&["vda", "vdb"][..], true),
                (&["sdu"], true),
                (&["vda"], false),
                (&["vda", "vdb", "sdu"], false),
            ] {
                assert_eq!(in_part(&set(recorded), &f), expected, "{recorded:?}");
            }
        }
    }
}
