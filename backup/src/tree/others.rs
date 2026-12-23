//! File systems on the machine's other disks (docs/design/bko-backup.md,
//! Run step 4, third rule; Setup step 3): every file system the system
//! mounts, or fstab mounts without `nofail` (and not `noauto`), on an
//! internal disk that isn't recorded must be left out by setup (said in
//! the result), else the run is refused: a disk added after setup needs
//! setup again (planted fault F15).  One on several disks (a btrfs or
//! bcachefs, a ZFS pool, an md array) has all its internal ones recorded,
//! or none: load can't make it from some of them, left out or not.  A disk
//! is internal when it is neither removable nor on USB (nor an SD card), or
//! when fstab names a file system of it without `nofail` (the restored
//! system would wait for it at boot).  The target's own file system and
//! the tool's own mounts are never judged; nor are file systems with no
//! block device (network ones).  A mounted file system on a removable disk
//! isn't judged either, but said: not in the backup, or, when its other
//! disks are recorded, that a restore can't make it without that one.  So
//! is one on no disk of the machine (a network block device, nbd).
//!
//! Pure: the machine's facts are gathered by `facts.rs`.

use super::Setup;
use super::sources::pool_of;
use crate::config::Config;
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
    pub serial: Option<String>,
    /// The others bko-holt reads for it, which `--only-disk` takes too
    /// (udev's; `disksel::linux_serials`).
    pub other_serials: Vec<String>,
    pub size_bytes: u64,
}

impl Disk {
    /// Every serial `--only-disk` takes it by, the one shown first.
    pub fn serials(&self) -> Vec<String> {
        self.serial
            .iter()
            .chain(&self.other_serials)
            .cloned()
            .collect()
    }
}

/// What the machine shows, gathered once (`facts::gather`).
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// The mount table (the tool's own namespace).
    pub mounts: Vec<Mount>,
    pub fstab: Vec<FstabEntry>,
    /// A mount's source, an fstab spec, or a `MAJ:MIN`, to the kernel name
    /// of its block device.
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
    /// Each imported pool's vdevs, by kernel name.
    pub pools: BTreeMap<String, Vec<String>>,
    /// Each imported pool's GUID.
    pub pool_guids: BTreeMap<String, String>,
    /// The pools of the ZFS volumes a block device is on.
    pub volume_pools: BTreeMap<String, BTreeSet<String>>,
    /// The devices of each mounted btrfs or bcachefs on several, under the
    /// name of each of them (a mount names one).
    pub members: BTreeMap<String, Vec<String>>,
}

/// Mounts the tool makes for itself: never judged.
pub const OWN_MOUNTS: &str = "/run/bko-backup";

fn has_opt(options: &str, o: &str) -> bool {
    options.split(',').any(|x| x == o)
}

impl Facts {
    /// The block devices a mount of FSTYPE from SOURCE (device number
    /// DEVNO) rests on: a pool's vdevs for ZFS, else its device, with the
    /// others of a btrfs or bcachefs on several.
    pub fn devices(&self, fstype: &str, source: &str, devno: Option<&str>) -> Vec<String> {
        if fstype == "zfs" {
            return self.pools.get(pool_of(source)).cloned().unwrap_or_default();
        }
        let dev = self.resolve.get(source).or_else(|| {
            devno
                .filter(|d| !d.starts_with("0:"))
                .and_then(|d| self.resolve.get(d))
        });
        match dev {
            Some(d) => self
                .members
                .get(d)
                .cloned()
                .unwrap_or_else(|| vec![d.clone()]),
            None => Vec::new(),
        }
    }

    /// The whole disks under DEVS.
    pub fn disks_under(&self, devs: &[String]) -> BTreeSet<String> {
        devs.iter()
            .flat_map(|d| self.disks_of.get(d).cloned().unwrap_or_default())
            .collect()
    }

    fn disk_shown(&self, d: &str) -> String {
        let Some(x) = self.disks.get(d) else {
            return d.to_string();
        };
        let mut parts = Vec::new();
        if let Some(m) = &x.model {
            parts.push(m.clone());
        }
        if x.size_bytes > 0 {
            parts.push(bko_holt::report::human(x.size_bytes));
        }
        if let Some(s) = &x.serial {
            parts.push(format!("serial {s}"));
        }
        if parts.is_empty() {
            d.to_string()
        } else {
            format!("{d} ({})", parts.join(", "))
        }
    }
}

/// An fstab entry the restored system mounts at boot and waits for: a
/// file system at an absolute path, not swap, `noauto`, `nofail`, a bind
/// or a pseudo file system.
pub fn waited_for(e: &FstabEntry) -> bool {
    e.file.starts_with('/')
        && e.vfstype != "swap"
        && !matches!(
            e.vfstype.as_str(),
            "proc" | "sysfs" | "devpts" | "tmpfs" | "devtmpfs" | "none" | "nfs" | "nfs4" | "cifs"
        )
        && !["noauto", "nofail", "bind", "rbind", "_netdev"]
            .iter()
            .any(|o| has_opt(&e.options, o))
}

/// One check's state: what was judged, said and refused.
struct Judge<'a> {
    recorded: &'a BTreeSet<String>,
    setup: &'a Setup<'a>,
    facts: &'a Facts,
    /// Disks fstab names without `nofail`: internal, whatever sysfs says.
    fstab_disks: BTreeSet<String>,
    judged: BTreeSet<String>,
    said: Vec<String>,
    refused: Vec<String>,
    /// Those of `refused` that a bko-backup from before `Config::asked_all`
    /// didn't look at.
    unasked: Vec<String>,
}

impl Judge<'_> {
    fn internal(&self, d: &str) -> bool {
        self.fstab_disks.contains(d)
            || self
                .facts
                .disks
                .get(d)
                .is_some_and(|x| !(x.removable || x.usb || x.sd))
    }

    fn is_target(&self, devs: &[String]) -> bool {
        self.setup.target_uuid.is_some_and(|t| {
            devs.iter().any(|d| {
                self.facts
                    .uuid_of
                    .get(d)
                    .is_some_and(|u| u.eq_ignore_ascii_case(t))
            })
        })
    }

    /// WHAT, a file system of FSTYPE from SOURCE on block devices DEVS.
    fn judge(&mut self, what: &str, fstype: &str, source: &str, devs: &[String]) {
        if devs.is_empty() || self.is_target(devs) {
            return;
        }
        let disks = self.facts.disks_under(devs);
        let part = disks.iter().any(|d| self.recorded.contains(d));
        let elsewhere = disks.is_empty() && devs.iter().any(|d| self.facts.elsewhere.contains(d));
        let disks: Vec<&String> = disks
            .iter()
            .filter(|d| !self.recorded.contains(*d))
            .collect();
        if disks.is_empty() && !elsewhere {
            return;
        }
        let inner: Vec<&String> = disks.iter().copied().filter(|d| self.internal(d)).collect();
        // Of a pool some of whose disks are recorded, the pool is judged.
        let (what, key) = match fstype {
            "zfs" if part => {
                let pool = format!("ZFS pool {}", pool_of(source));
                (pool.clone(), pool)
            }
            "zfs" => (what.to_string(), source.to_string()),
            _ => (what.to_string(), devs.join(",")),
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
        if inner.is_empty() {
            // A removable, USB or SD disk's: not judged, but said, so every
            // file system left out of the backup is named.
            let on: Vec<String> = disks.iter().map(|d| self.facts.disk_shown(d)).collect();
            let on = on.join(", ");
            self.said.push(if part {
                format!("{what} is on {on} too (removable), which isn't recorded: a restore can't make it without that disk")
            } else {
                format!("{what} on {on} (removable): not in the backup")
            });
            return;
        }
        let left_pool = |p: &str| {
            let guid = self.facts.pool_guids.get(p);
            self.setup.left_out_dataset(p) || guid.is_some_and(|g| self.setup.left_out_pool(g))
        };
        let left = if fstype == "zfs" {
            self.setup.left_out_dataset(source) || left_pool(pool_of(source))
        } else {
            // On volumes of a left-out pool: left out with it.
            let of_left_pool = |d: &String| {
                let pools = self.facts.volume_pools.get(d);
                pools.is_some_and(|p| p.iter().all(|p| left_pool(p)))
            };
            devs.iter()
                .filter_map(|d| self.facts.uuid_of.get(d))
                .any(|u| self.setup.left_out_uuid(u))
                || devs.iter().all(of_left_pool)
        };
        let on: Vec<String> = inner.iter().map(|d| self.facts.disk_shown(d)).collect();
        let on = on.join(", ");
        let why = if part {
            format!(
                "{what} is on {on} too, an internal disk setup didn't record: a restore can't make it without that disk: run setup again, to record it"
            )
        } else if left {
            self.said.push(format!(
                "{what} on {on}: left out by setup: a restore doesn't bring it back"
            ));
            return;
        } else {
            format!(
                "{what} is on {on}, an internal disk setup didn't record: run setup again, to record the disk or leave this file system out"
            )
        };
        // (A bcachefs on several is mounted by all their names.)
        if part
            || (fstype == "bcachefs" && source.contains(':'))
            || devs.iter().any(|d| self.facts.volume_pools.contains_key(d))
        {
            self.unasked.push(why.clone());
        }
        self.refused.push(why);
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
    let j = judged(recorded, setup, facts);
    (j.said, j.refused)
}

fn judged<'a>(recorded: &'a BTreeSet<String>, setup: &'a Setup<'a>, facts: &'a Facts) -> Judge<'a> {
    let fstab_disks = facts
        .fstab
        .iter()
        .filter(|e| waited_for(e))
        .flat_map(|e| facts.disks_under(&facts.devices(&e.vfstype, &e.spec, None)))
        .collect();
    let mut j = Judge {
        recorded,
        setup,
        facts,
        fstab_disks,
        judged: BTreeSet::new(),
        said: Vec::new(),
        refused: Vec::new(),
        unasked: Vec::new(),
    };
    for m in &facts.mounts {
        if !bko_holt::mounts::is_layout_mount(m)
            || m.target == OWN_MOUNTS
            || m.target.starts_with(&format!("{OWN_MOUNTS}/"))
        {
            continue;
        }
        let devs = facts.devices(&m.fstype, &m.source, Some(&m.devno));
        let what = format!("{} ({} {})", m.target, m.fstype, m.source);
        j.judge(&what, &m.fstype, &m.source, &devs);
    }
    for e in facts.fstab.iter().filter(|e| waited_for(e)) {
        let devs = facts.devices(&e.vfstype, &e.spec, None);
        let what = format!("fstab's {} ({} {})", e.file, e.vfstype, e.spec);
        j.judge(&what, &e.vfstype, &e.spec, &devs);
    }
    j
}

/// `check` for a run on a machine whose setup wrote CONFIG.  From before
/// `Config::asked_all`, that setup and its runs didn't look at all of it
/// (`Judge::unasked`): the runs go on, and that is returned last, to be said.
pub fn check_run(
    recorded: &BTreeSet<String>,
    config: &Config,
    facts: &Facts,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let setup = Setup::of(config);
    let mut j = judged(recorded, &setup, facts);
    if config.asked_all {
        j.unasked.clear();
    }
    j.refused.retain(|l| !j.unasked.contains(l));
    (j.said, j.refused, j.unasked)
}

/// Whether a mounted file system is on a disk of RECORDED and on another
/// that isn't: load refuses half a pool or array, and `check` says or
/// refuses it.
pub fn in_part(recorded: &BTreeSet<String>, facts: &Facts) -> bool {
    facts.mounts.iter().any(|m| {
        let devs = facts.devices(&m.fstype, &m.source, Some(&m.devno));
        let disks = facts.disks_under(&devs);
        disks.iter().any(|d| recorded.contains(d)) && !disks.is_subset(recorded)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{LeftOut, LeftOutId};

    fn mount(target: &str, fstype: &str, source: &str, devno: &str) -> Mount {
        Mount {
            id: 1,
            parent: 0,
            devno: devno.into(),
            root: "/".into(),
            target: target.into(),
            options: "rw".into(),
            fstype: fstype.into(),
            source: source.into(),
            super_options: String::new(),
        }
    }

    fn fstab(spec: &str, file: &str, ty: &str, opts: &str) -> FstabEntry {
        FstabEntry {
            spec: spec.into(),
            file: file.into(),
            vfstype: ty.into(),
            options: opts.into(),
            freq: 0,
            passno: 0,
        }
    }

    fn facts() -> Facts {
        let mut f = Facts::default();
        let disk = |removable: bool, usb: bool| Disk {
            removable,
            usb,
            model: Some("M".into()),
            serial: Some("S".into()),
            size_bytes: 1 << 30,
            ..Disk::default()
        };
        f.disks.insert("vda".into(), disk(false, false));
        f.disks.insert("vdb".into(), disk(false, false));
        f.disks.insert("sdc".into(), disk(false, true));
        f.disks.insert("sdd".into(), disk(true, false));
        for (dev, d) in [
            ("vda2", "vda"),
            ("vdb1", "vdb"),
            ("vdb2", "vdb"),
            ("sdc1", "sdc"),
            ("sdd1", "sdd"),
            ("dm-0", "vdb"),
        ] {
            f.disks_of.insert(dev.into(), vec![d.into()]);
            f.resolve.insert(format!("/dev/{dev}"), dev.into());
            f.uuid_of.insert(dev.into(), format!("u-{dev}"));
        }
        f.resolve.insert("UUID=u-vdb2".into(), "vdb2".into());
        f.resolve.insert("UUID=u-sdd1".into(), "sdd1".into());
        f.resolve.insert("253:0".into(), "dm-0".into());
        f.pools.insert("tank".into(), vec!["vdb1".into()]);
        f.mounts = vec![
            mount("/", "ext4", "/dev/vda2", "254:2"),
            mount("/srv", "xfs", "/dev/vdb1", "254:17"),
            mount("/media/usb", "ext4", "/dev/sdc1", "8:33"),
            mount("/run/bko-backup/target", "ext4", "/dev/vdb2", "254:18"),
            mount("/proc", "proc", "proc", "0:22"),
            mount("/nfs", "nfs4", "host:/x", "0:55"),
            mount("/tank/a", "zfs", "tank/a", "0:60"),
            mount("/lv", "ext4", "/dev/mapper/vg-lv", "253:0"),
        ];
        f.fstab = vec![
            fstab("UUID=u-vdb2", "/data", "ext4", "defaults"),
            fstab("UUID=u-sdd1", "/backup", "ext4", "defaults,nofail"),
        ];
        f
    }

    #[test]
    fn other_internal_disks() {
        let recorded: BTreeSet<String> = ["vda".to_string()].into();
        let setup = Setup {
            left_out: &[],
            target_uuid: Some("U-SDC1"),
        };
        let (said, refused) = check(&recorded, &setup, &facts());
        // /media/usb: the target, not said.
        assert!(said.is_empty(), "{said:?}");
        // /srv, the zfs dataset, the LV by its device number, fstab's /data;
        // never /, /media/usb (USB, and the target), /run/bko-backup, /proc,
        // /nfs, nor /backup (nofail, removable).
        assert_eq!(refused.len(), 4, "{refused:#?}");
        assert!(
            refused[0].starts_with("/srv (xfs /dev/vdb1) is on vdb (M, 1 GiB, serial S)"),
            "{}",
            refused[0]
        );
        assert!(refused[1].starts_with("/tank/a (zfs tank/a)"));
        assert!(refused[2].starts_with("/lv (ext4 /dev/mapper/vg-lv)"));
        assert!(refused[3].starts_with("fstab's /data (ext4 UUID=u-vdb2)"));
    }

    /// QA 22: a pool left out by its GUID is that one: another that has its
    /// name since isn't.
    #[test]
    fn another_pool_of_a_left_out_pools_name() {
        let recorded: BTreeSet<String> = ["vda".to_string()].into();
        let lo = [LeftOut {
            id: LeftOutId::Pool {
                name: "tank".into(),
                guid: "77".into(),
            },
            path: Some("/tank".into()),
        }];
        let setup = Setup {
            left_out: &lo,
            target_uuid: Some("u-sdc1"),
        };
        for (guid, left) in [(Some("77"), true), (Some("88"), false), (None, false)] {
            let mut f = facts();
            f.pool_guids
                .extend(guid.map(|g| ("tank".to_string(), g.to_string())));
            let (said, refused) = check(&recorded, &setup, &f);
            let of = |v: &[String]| v.iter().any(|l| l.starts_with("/tank/a (zfs tank/a)"));
            assert_eq!((of(&said), of(&refused)), (left, !left), "{guid:?}");
        }
    }

    #[test]
    fn left_out_said() {
        let recorded: BTreeSet<String> = ["vda".to_string()].into();
        let lo = [
            LeftOut {
                id: LeftOutId::Uuid("U-VDB1".into()),
                path: None,
            },
            LeftOut {
                id: LeftOutId::Uuid("u-vdb2".into()),
                path: None,
            },
            LeftOut {
                id: LeftOutId::Uuid("u-dm-0".into()),
                path: None,
            },
            LeftOut {
                id: LeftOutId::Dataset("tank".into()),
                path: None,
            },
        ];
        let setup = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let (said, refused) = check(&recorded, &setup, &facts());
        assert!(refused.is_empty(), "{refused:#?}");
        // The four left out, and /media/usb (USB): not in the backup.
        assert_eq!(said.len(), 5, "{said:#?}");
        assert!(
            said[1].starts_with("/media/usb (ext4 /dev/sdc1) on sdc (M, 1 GiB, serial S) (removable): not in the backup"),
            "{said:?}"
        );
        // vdb recorded: nothing about it is judged.
        let recorded: BTreeSet<String> = ["vda".to_string(), "vdb".to_string()].into();
        let (said, refused) = check(
            &recorded,
            &Setup {
                left_out: &[],
                target_uuid: None,
            },
            &facts(),
        );
        assert!(
            said.len() == 1 && refused.is_empty(),
            "{said:?} {refused:?}"
        );
    }

    /// QA 8: a file system on several disks: all its internal ones are
    /// recorded, or none.  /raid a btrfs on vdb1 and vde1 (its mount names
    /// one of them), /tank a pool on vdb2 and vde2, /md on an array on
    /// both, vde an internal disk.
    #[test]
    fn recorded_in_part() {
        let mut f = facts();
        f.disks.insert(
            "vde".into(),
            Disk {
                serial: Some("E".into()),
                ..Disk::default()
            },
        );
        for (dev, on) in [
            ("vde1", &["vde"][..]),
            ("vde2", &["vde"]),
            ("md0", &["vdb", "vde"]),
        ] {
            f.disks_of
                .insert(dev.into(), on.iter().map(|d| (*d).to_string()).collect());
            f.resolve.insert(format!("/dev/{dev}"), dev.into());
        }
        let raid = vec!["vdb1".to_string(), "vde1".to_string()];
        for d in &raid {
            f.members.insert(d.clone(), raid.clone());
            f.uuid_of.insert(d.clone(), "u-raid".into());
        }
        f.pools
            .insert("tank".into(), vec!["vdb2".into(), "vde2".into()]);
        f.mounts = vec![
            mount("/", "ext4", "/dev/vda2", "254:2"),
            mount("/raid", "btrfs", "/dev/vdb1", "0:50"),
            mount("/raid/sub", "btrfs", "/dev/vdb1", "0:50"),
            mount("/tank", "zfs", "tank", "0:60"),
            mount("/tank/a", "zfs", "tank/a", "0:61"),
            mount("/md", "ext4", "/dev/md0", "9:0"),
        ];
        f.fstab = vec![
            fstab("UUID=u-raid", "/raid", "btrfs", "defaults,nofail"),
            fstab("/dev/md0", "/md", "ext4", "defaults,nofail"),
        ];
        f.resolve.insert("UUID=u-raid".into(), "vde1".into());
        let on = |l: &[&str]| -> BTreeSet<String> { l.iter().map(|d| (*d).to_string()).collect() };
        let view = Setup {
            left_out: &[],
            target_uuid: None,
        };
        // All of them recorded.
        let none: (Vec<String>, Vec<String>) = (vec![], vec![]);
        assert_eq!(check(&on(&["vda", "vdb", "vde"]), &view, &f), none);
        assert!(!in_part(&on(&["vda", "vdb", "vde"]), &f));
        assert!(in_part(&on(&["vda", "vdb"]), &f) && !in_part(&on(&["vda"]), &f));
        // One of two: refused, each once, the other named.  What setup left
        // out too: load can't make what it has half of.
        let lo = [
            LeftOut {
                id: LeftOutId::Uuid("u-raid".into()),
                path: None,
            },
            LeftOut {
                id: LeftOutId::Dataset("tank".into()),
                path: None,
            },
        ];
        for left_out in [&[][..], &lo] {
            let view = Setup {
                left_out,
                target_uuid: None,
            };
            let (said, refused) = check(&on(&["vda", "vdb"]), &view, &f);
            assert_eq!(said, Vec::<String>::new());
            let why = "is on vde (serial E) too, an internal disk setup didn't record: a restore can't make it without that disk: run setup again, to record it";
            assert_eq!(
                refused,
                [
                    format!("/raid (btrfs /dev/vdb1) {why}"),
                    format!("ZFS pool tank {why}"),
                    format!("/md (ext4 /dev/md0) {why}"),
                ]
            );
        }
        // The other one: the mount's own device isn't recorded.
        let (_, refused) = check(&on(&["vda", "vde"]), &view, &f);
        assert_eq!(refused.len(), 3, "{refused:#?}");
        assert!(
            refused[0].starts_with("/raid (btrfs /dev/vdb1) is on vdb (M, 1 GiB, serial S) too"),
            "{refused:#?}"
        );
        // Neither: as a file system on one disk.
        let (_, refused) = check(&on(&["vda"]), &view, &f);
        assert_eq!(refused.len(), 4, "{refused:#?}");
        assert!(
            refused[0].starts_with("/raid (btrfs /dev/vdb1) is on vdb (M, 1 GiB, serial S), vde (serial E), an internal disk setup didn't record: run setup again"),
            "{refused:#?}"
        );
        // The other disk a USB one: accepted, and said.
        f.disks.get_mut("vde").unwrap().usb = true;
        let (said, refused) = check(&on(&["vda", "vdb"]), &view, &f);
        assert_eq!(refused, Vec::<String>::new());
        let why = "is on vde (serial E) too (removable), which isn't recorded: a restore can't make it without that disk";
        assert_eq!(
            said,
            [
                format!("/raid (btrfs /dev/vdb1) {why}"),
                format!("ZFS pool tank {why}"),
                format!("/md (ext4 /dev/md0) {why}"),
            ]
        );
    }

    /// QA 8, 43: an update stops no run: what an earlier bko-backup didn't
    /// look at (a file system partly on a recorded disk, one on a ZFS volume,
    /// a bcachefs mounted by the names of two devices) is said, with what to
    /// do, until setup has run again.  What it refused stays refused.
    #[test]
    fn runs_of_an_earlier_setup_go_on() {
        let recorded: BTreeSet<String> = ["vda".to_string()].into();
        let config = |asked: &str| {
            let t = crate::config::tests::minimal();
            Config::parse(&t.replace(r#""disks""#, &format!("{asked}\"disks\""))).unwrap()
        };
        let (before, since) = (config(""), config(r#""asked_all": true, "#));
        let mut f = facts();
        f.pools
            .insert("grown".into(), vec!["vda2".into(), "vdb2".into()]);
        f.volume_pools
            .insert("dm-0".into(), ["tank".to_string()].into());
        let two = "/dev/vdb1:/dev/vdb2";
        f.resolve.insert(two.into(), "vdb1".into());
        f.mounts = vec![
            mount("/grown", "zfs", "grown", "0:61"),
            mount("/lv", "ext4", "/dev/mapper/vg-lv", "253:0"),
            mount("/bc", "bcachefs", two, "0:62"),
        ];
        f.fstab.clear();
        let (_, all, none) = check_run(&recorded, &since, &f);
        assert_eq!(all, check(&recorded, &Setup::of(&since), &f).1);
        assert_eq!((all.len(), none.len()), (3, 0), "{all:#?}");
        let (said, refused, again) = check_run(&recorded, &before, &f);
        assert_eq!((said, refused, again), (vec![], vec![], all));
        f.mounts.push(mount("/srv", "xfs", "/dev/vdb2", "254:18"));
        let (_, refused, _) = check_run(&recorded, &before, &f);
        assert!(
            refused.len() == 1 && refused[0].starts_with("/srv (xfs /dev/vdb2) is on vdb"),
            "{refused:#?}"
        );
    }

    #[test]
    fn fstab_makes_internal() {
        let mut f = facts();
        f.fstab
            .push(fstab("UUID=u-sdd1", "/b2", "ext4", "defaults"));
        let recorded: BTreeSet<String> = ["vda".to_string(), "vdb".to_string()].into();
        let (_, refused) = check(
            &recorded,
            &Setup {
                left_out: &[],
                target_uuid: None,
            },
            &f,
        );
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert!(refused[0].starts_with("fstab's /b2"), "{refused:?}");
        assert!(!waited_for(&fstab("/dev/x", "/a", "ext4", "noauto,user")));
        assert!(!waited_for(&fstab("/dev/x", "none", "swap", "sw")));
        assert!(waited_for(&fstab("/dev/x", "/a", "xfs", "defaults")));
    }
}
