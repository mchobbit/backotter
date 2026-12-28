//! Setup step 3, "What is backed up" (docs/design/bko-backup.md): every
//! file system the system mounts or fstab names (and every ZFS pool's
//! datasets), by disk with model, size and serial.  The disks the system
//! needs (bko-holt's `needed_by_system`) are recorded and can't be left
//! out; every other internal disk is recorded or has each of its file
//! systems left out; removable ones are said, not in the backup.  The
//! rules of internal and of what is judged are the run's (tree/others.rs),
//! so a setup that passes is one the run's step 4 accepts.
//!
//! Pure: the facts are gathered by the host.

use crate::config::{LeftOut, LeftOutId};
use crate::tree::others::{self, Facts, OWN_MOUNTS, waited_for};
use crate::tree::sources::pool_of;
use bko_holt::disksel::{Here, resolve};
use bko_holt::mounts::{FstabEntry, Mount, is_layout_mount};
use bko_holt::report::human;
use bko_holt::sys::Sys;
use std::collections::{BTreeMap, BTreeSet};

/// One file system of a disk, as setup shows it and leaves it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fs {
    /// Where it is mounted, or fstab's mount point (`fstab's /data`).
    pub what: String,
    pub fstype: String,
    pub source: String,
    /// What a left-out entry names it by: its file system's UUID, or for
    /// ZFS its pool (every dataset of a pool on the disk goes with it).
    /// None: a file system with no UUID, which can't be left out.
    pub id: Option<LeftOutId>,
    /// fstab mounts it at boot without `nofail`: the restored system would
    /// wait for it, were it left out.
    pub waited_for: bool,
}

/// What setup does with a disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    /// The system needs it (why): recorded, can't be left out.
    Needed(String),
    /// Another internal disk: recorded, or its file systems left out.
    Ask,
    /// Removable, USB or SD: not in the backup, said.
    Removable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// The kernel name.
    pub name: String,
    /// `vdb (Samsung SSD 990, 1 TiB, serial S7...)`.
    pub shown: String,
    /// Every serial bko-holt reads for it.
    pub serials: Vec<String>,
    /// The one of them config.json can name it by (`own_serial`).
    pub serial: Option<String>,
    pub role: Role,
    pub fss: Vec<Fs>,
}

/// The disks of FACTS that hold a file system the system mounts or fstab
/// mounts at boot, each with its file systems, in kernel-name order; and
/// the needed disks NEEDED (kernel name, why) among them, or added when
/// no such file system is found on them.  The tool's own mounts are left
/// out, and so is TARGET's file system (a local target, by UUID).
pub fn survey(facts: &Facts, needed: &[(String, String)], target: Option<&str>) -> Vec<Disk> {
    // autorewritten
    let mut found = Found {
        facts,
        target,
        by_disk: BTreeMap::new(),
        seen: BTreeSet::new(),
    };
    // The mounts first: what is both mounted and in fstab is named by its
    // mount.
    for m in &facts.mounts {
        if is_layout_mount(m) && !is_own_mount(m) {
            let devs = facts.devices(&m.fstype, &m.source, Some(&m.devno));
            found.add(&m.target, &m.fstype, &m.source, &devs, false);
        }
    }
    let waited: Vec<(&FstabEntry, Vec<String>)> = facts
        .fstab
        .iter()
        .filter(|e| waited_for(e))
        .map(|e| (e, facts.devices(&e.vfstype, &e.spec, None)))
        .collect();
    for (e, devs) in &waited {
        let what = format!("fstab's {}", e.file);
        found.add(&what, &e.vfstype, &e.spec, devs, true);
    }

    let mut by_disk = found.by_disk;
    for (d, _) in needed {
        by_disk.entry(d.clone()).or_default();
    }
    let fstab_disks: BTreeSet<String> = waited
        .iter()
        .flat_map(|(_, devs)| facts.disks_under(devs))
        .collect();
    // Internal, whatever sysfs says, when the boot waits for it.
    let is_internal = |d: &str| {
        let built_in = |x: &others::Disk| !(x.removable || x.usb || x.sd);
        fstab_disks.contains(d) || facts.disks.get(d).is_some_and(built_in)
    };
    by_disk
        .into_iter()
        .map(|(name, fss)| Disk {
            shown: shown(facts, &name),
            serials: facts
                .disks
                .get(&name)
                .map(others::Disk::serials)
                .unwrap_or_default(),
            serial: own_serial(facts, &name),
            role: match needed.iter().find(|(d, _)| *d == name) {
                Some((_, why)) => Role::Needed(why.clone()),
                None if is_internal(&name) => Role::Ask,
                None => Role::Removable,
            },
            // Copied, so that a disk's rows lie together in memory: every
            // answer is compared with each of them.
            fss: fss.clone(),
            name,
        })
        .collect()
}

/// Whether M is `OWN_MOUNTS` or under it.
fn is_own_mount(m: &Mount) -> bool {
    m.target
        .strip_prefix(OWN_MOUNTS)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The file systems `survey` has found.
struct Found<'a> {
    facts: &'a Facts,
    target: Option<&'a str>,
    /// Each disk's, in the order found.
    by_disk: BTreeMap<String, Vec<Fs>>,
    /// Each disk with the key of every file system listed on it.
    seen: BTreeSet<(String, String)>,
}

impl Found<'_> {
    /// Lists the file system WHAT, of FSTYPE from SOURCE on block devices
    /// DEVS, on each disk under them, once; the target's isn't listed.
    fn add(&mut self, what: &str, fstype: &str, source: &str, devs: &[String], waited_for: bool) {
        // autorewritten
        let uuid = devs.iter().find_map(|d| self.facts.uuid_of.get(d));
        let is_target = |u: &String| self.target.is_some_and(|t| u.eq_ignore_ascii_case(t));
        if uuid.is_some_and(is_target) {
            return;
        }
        // One mounted at several places is listed once, but each dataset of
        // a pool for itself.
        let (id, key) = if fstype == "zfs" {
            let key = format!("zfs:{}:{what}", pool_of(source));
            (Some(pool_id(self.facts, source)), key)
        } else if let Some(u) = uuid {
            let key = format!("uuid:{}", u.to_lowercase());
            (Some(LeftOutId::Uuid(u.clone())), key)
        } else {
            (None, format!("dev:{}", devs.join(",")))
        };
        let fs = Fs {
            what: what.to_string(),
            fstype: fstype.to_string(),
            source: source.to_string(),
            id,
            waited_for,
        };
        for d in self.facts.disks_under(devs) {
            let listed = self.by_disk.entry(d.clone()).or_default();
            if self.seen.insert((d, key.clone())) {
                listed.push(fs.clone());
            } else if waited_for && fs.id.is_some() {
                // fstab's line for a file system already listed mounted:
                // it says whether the boot waits for it.
                if let Some(first) = listed.iter_mut().find(|f| f.id == fs.id) {
                    first.waited_for = true;
                }
            }
        }
    }
}

/// What the pool of dataset DS is left out by: its GUID, or its name when
/// `zpool` gave none.
fn pool_id(facts: &Facts, ds: &str) -> LeftOutId {
    let name = pool_of(ds).to_string();
    match facts.pool_guids.get(&name).cloned() {
        Some(guid) => LeftOutId::Pool { name, guid },
        None => LeftOutId::Dataset(name),
    }
}

/// Disk D with what is known of it: `vdb (MODEL, 1 TiB, serial S)`.
pub fn shown(facts: &Facts, d: &str) -> String {
    // autorewritten
    let Some(disk) = facts.disks.get(d) else {
        return d.to_string();
    };
    let size = (disk.size_bytes > 0).then(|| human(disk.size_bytes));
    let serial = disk.serial.as_ref().map(|s| format!("serial {s}"));
    let known: Vec<String> = [disk.model.clone(), size, serial]
        .into_iter()
        .flatten()
        .collect();
    if known.is_empty() {
        d.to_string()
    } else {
        format!("{d} ({})", known.join(", "))
    }
}

/// The serial of disk D of FACTS that `--only-disk` can be given: the first
/// `serial_ok` that bko-holt's own rule finds D by.  It refuses one that
/// two disks here have (two cheap disks, an `NVMe` drive's namespaces, to
/// each of which udev 257 gives an `ID_SERIAL` of its own).
fn own_serial(facts: &Facts, d: &str) -> Option<String> {
    // autorewritten
    let serials = facts.disks.get(d)?.serials();
    let here: Vec<Here<'_>> = facts
        .disks
        .iter()
        .map(|(name, disk)| Here {
            name,
            serials: disk.serials(),
            parts: Vec::new(),
        })
        .collect();
    // The system is read only for a path, which a `serial_ok` one isn't.
    let sys = Sys::host();
    let finds_d = |s: &str| resolve(&sys, "--only-disk", s, &here).is_ok_and(|found| found == d);
    serials.into_iter().find(|s| serial_ok(s) && finds_d(s))
}

/// How config.json records disk D (each run's `--only-disk`): its serial;
/// with none of its own, its kernel name, and the line that says so (a
/// kernel name can change when disks are added or moved; bko-holt's
/// `--only-disk` takes both).
pub fn record_id(d: &Disk) -> (String, Option<String>) {
    // autorewritten
    if let Some(serial) = &d.serial {
        return (serial.clone(), None);
    }
    let of_its_own = if d.serials.is_empty() {
        ""
    } else {
        " of its own"
    };
    let line = format!(
        "{} has no serial{of_its_own}: recorded by its kernel name {}, which can change when disks are added or moved (run setup again then)",
        d.shown, d.name
    );
    (d.name.clone(), Some(line))
}

/// A serial `--only-disk` can be given: printable (a space in it too), and
/// not one it would take for a path.
fn serial_ok(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && !s.starts_with('/')
        && s.bytes().all(|b| matches!(b, b' '..=b'~'))
}

/// What one disk's answer was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Record,
    /// Its file systems left out.
    LeaveOut,
}

/// Whether answer entry E names disk D: any of its serials, its kernel
/// name, `/dev/` path or a by-id link the facts can't check (taken as its
/// serial's: `ata-MODEL_SERIAL`, `virtio-SERIAL`).
pub fn names_disk(e: &str, d: &Disk) -> bool {
    // autoreviewed: original kept
    e == d.name
        || e.strip_prefix("/dev/") == Some(d.name.as_str())
        || d.serials.iter().any(|s| {
            e == s
                || e.strip_prefix("/dev/disk/by-id/").is_some_and(|l| {
                    l.ends_with(&format!("_{s}"))
                        || l == s
                        || l.split_once('-').is_some_and(|(_, id)| id == s)
                })
        })
}

/// Whether answer entry E names file system F: its mount point, its
/// UUID, or its ZFS pool.
pub fn names_fs(e: &str, f: &Fs) -> bool {
    // autoreviewed: original kept
    let point = f.what.strip_prefix("fstab's ").unwrap_or(&f.what);
    e == point
        || match &f.id {
            Some(
                LeftOutId::Uuid(u) | LeftOutId::Partuuid(u) | LeftOutId::Held { partuuid: u, .. },
            ) => e.eq_ignore_ascii_case(u),
            Some(LeftOutId::Dataset(p)) => e == p,
            Some(LeftOutId::Pool { name, guid }) => e == name || e == guid,
            None => false,
        }
}

/// The left-out entries for disk D's file systems (Setup step 3), each
/// with where it was seen; the lines said (a restore doesn't bring it
/// back; the boot waits for one fstab names without `nofail`).
///
/// # Errors
///
/// A file system with no UUID: it can't be left out, so the disk must be
/// recorded.
pub fn leave_out(d: &Disk) -> Result<(Vec<LeftOut>, Vec<String>), String> {
    // autoreviewed: original kept
    let mut out: Vec<LeftOut> = Vec::new();
    let mut said = Vec::new();
    for f in &d.fss {
        let Some(id) = &f.id else {
            return Err(format!(
                "{} on {} has no file system UUID to leave it out by: record the disk",
                f.what, d.shown
            ));
        };
        if out.iter().any(|l| l.id == *id) {
            continue;
        }
        let point = f.what.strip_prefix("fstab's ").unwrap_or(&f.what);
        out.push(LeftOut {
            id: id.clone(),
            path: point.starts_with('/').then(|| point.to_string()),
        });
        said.push(format!(
            "{} ({} {}) is left out: a restore doesn't bring it back",
            f.what, f.fstype, f.source
        ));
        if f.waited_for {
            said.push(format!(
                "{point}'s fstab line lacks nofail: the restored system will stop at boot waiting for it: add nofail"
            ));
        }
    }
    Ok((out, said))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::tree::others::Disk as FDisk;
    use bko_holt::mounts::{FstabEntry, Mount};

    pub(crate) fn mount(target: &str, fstype: &str, source: &str, devno: &str) -> Mount {
        // autorewritten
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

    pub(crate) fn fstab(spec: &str, file: &str, ty: &str, opts: &str) -> FstabEntry {
        FstabEntry {
            spec: spec.into(),
            file: file.into(),
            vfstype: ty.into(),
            options: opts.into(),
            freq: 0,
            passno: 0,
        }
    }

    /// vda the system's (/, /boot/efi), vdb another internal disk (/srv,
    /// and fstab's /data without nofail), sdc a USB drive (the target),
    /// vdd an internal ZFS disk (pool tank), vde internal with no serial.
    pub(crate) fn facts() -> Facts {
        // autorewritten
        let mut f = Facts::default();
        let disk = |removable: bool, usb: bool, serial: Option<&str>| FDisk {
            removable,
            usb,
            model: Some("M".into()),
            serial: serial.map(str::to_string),
            size_bytes: 1 << 30,
            ..FDisk::default()
        };
        f.disks.insert("vda".into(), disk(false, false, Some("SA")));
        f.disks.insert("vdb".into(), disk(false, false, Some("SB")));
        f.disks.insert("sdc".into(), disk(false, true, Some("SC")));
        f.disks.insert("vdd".into(), disk(false, false, Some("SD")));
        f.disks.insert("vde".into(), disk(false, false, None));
        for (dev, d) in [
            ("vda1", "vda"),
            ("vda2", "vda"),
            ("vdb1", "vdb"),
            ("vdb2", "vdb"),
            ("sdc1", "sdc"),
            ("vdd1", "vdd"),
            ("vde1", "vde"),
        ] {
            f.disks_of.insert(dev.into(), vec![d.into()]);
            f.resolve.insert(format!("/dev/{dev}"), dev.into());
            if dev != "vde1" {
                f.uuid_of.insert(dev.into(), format!("u-{dev}"));
            }
        }
        f.resolve.insert("UUID=u-vdb2".into(), "vdb2".into());
        f.resolve.insert("UUID=u-vdb1".into(), "vdb1".into());
        f.pools.insert("tank".into(), vec!["vdd1".into()]);
        f.mounts = vec![
            mount("/", "ext4", "/dev/vda2", "254:2"),
            mount("/boot/efi", "vfat", "/dev/vda1", "254:1"),
            mount("/srv", "xfs", "/dev/vdb1", "254:17"),
            mount("/media/usb", "ext4", "/dev/sdc1", "8:33"),
            mount("/run/bko-backup/target", "ext4", "/dev/sdc1", "8:33"),
            mount("/tank", "zfs", "tank", "0:60"),
            mount("/tank/a", "zfs", "tank/a", "0:61"),
            mount("/scratch", "ext2", "/dev/vde1", "254:65"),
            mount("/proc", "proc", "proc", "0:22"),
        ];
        f.fstab = vec![
            fstab("UUID=u-vdb2", "/data", "ext4", "defaults"),
            fstab("UUID=u-vdb1", "/srv", "xfs", "defaults"),
        ];
        f
    }

    fn needed() -> Vec<(String, String)> {
        vec![("vda".into(), "/ is on it".into())]
    }

    /// With sdc's file system the target.
    fn surveyed(f: &Facts) -> Vec<Disk> {
        survey(f, &needed(), Some("u-sdc1"))
    }

    fn names(disks: &[Disk]) -> Vec<&str> {
        disks.iter().map(|d| d.name.as_str()).collect()
    }

    fn named<'a>(disks: &'a [Disk], name: &str) -> &'a Disk {
        let found = disks.iter().find(|d| d.name == name);
        found.unwrap_or_else(|| panic!("no {name} in {disks:?}"))
    }

    /// Each file system of D, and whether the boot waits for it.
    fn rows(d: &Disk) -> Vec<(&str, bool)> {
        let fss = d.fss.iter();
        fss.map(|f| (f.what.as_str(), f.waited_for)).collect()
    }

    fn uuid(u: &str) -> LeftOutId {
        LeftOutId::Uuid(u.into())
    }

    fn pool(name: &str, guid: &str) -> LeftOutId {
        LeftOutId::Pool {
            name: name.into(),
            guid: guid.into(),
        }
    }

    fn fs(what: &str, id: Option<LeftOutId>, waited_for: bool) -> Fs {
        Fs {
            what: what.into(),
            fstype: "ext4".into(),
            source: "/dev/x1".into(),
            id,
            waited_for,
        }
    }

    #[test]
    fn disks_by_role() {
        // autorewritten
        // The target's UUID in any case.  sdc holds only the target: not
        // listed.
        let d = survey(&facts(), &needed(), Some("U-SDC1"));
        assert_eq!(names(&d), ["vda", "vdb", "vdd", "vde"]);
        assert_eq!(d[0].role, Role::Needed("/ is on it".into()));
        assert_eq!(rows(&d[0]), [("/", false), ("/boot/efi", false)]);
        assert_eq!(d[1].role, Role::Ask);
        assert_eq!(d[1].shown, "vdb (M, 1 GiB, serial SB)");
        // fstab's /srv line marks the mounted one.
        assert_eq!(rows(&d[1]), [("/srv", true), ("fstab's /data", true)]);
        // Without the target named, the USB drive is listed, removable.
        let d = survey(&facts(), &needed(), None);
        let sdc = named(&d, "sdc");
        assert_eq!(sdc.role, Role::Removable);
        assert_eq!(rows(sdc), [("/media/usb", false)]);
    }

    /// Removable, USB or SD: internal all the same when the boot waits for
    /// it, and needed when the system needs it.
    #[test]
    fn removable_disks() {
        // autorewritten
        let marks: [fn(&mut FDisk); 3] =
            [|d| d.removable = true, |d| d.usb = true, |d| d.sd = true];
        for mark in marks {
            let mut f = facts();
            mark(f.disks.get_mut("vde").unwrap());
            let role =
                |f: &Facts, needed: &[_]| named(&survey(f, needed, None), "vde").role.clone();
            assert_eq!(role(&f, &[]), Role::Removable);
            f.fstab = vec![fstab("/dev/vde1", "/scratch", "ext2", "nofail")];
            assert_eq!(role(&f, &[]), Role::Removable);
            f.fstab = vec![fstab("/dev/vde1", "/scratch", "ext2", "defaults")];
            assert_eq!(role(&f, &[]), Role::Ask);
            let needed = [("vde".into(), "swap".into())];
            assert_eq!(role(&f, &needed), Role::Needed("swap".into()));
        }
    }

    /// A needed disk is listed with no file system found on it, and with
    /// nothing known of it; the first reason is the one given.
    #[test]
    fn needed_disks() {
        // autorewritten
        let needed = [("vdz", "swap"), ("sdc", "/boot"), ("vdz", "/")];
        let needed = needed.map(|(d, why)| (d.to_string(), why.to_string()));
        let d = survey(&facts(), &needed, Some("u-sdc1"));
        assert_eq!(names(&d), ["sdc", "vda", "vdb", "vdd", "vde", "vdz"]);
        assert_eq!(d[0].role, Role::Needed("/boot".into()));
        assert_eq!(rows(&d[0]), []);
        let unknown = Disk {
            name: "vdz".into(),
            shown: "vdz".into(),
            serials: vec![],
            serial: None,
            role: Role::Needed("swap".into()),
            fss: vec![],
        };
        assert_eq!(d[5], unknown);
    }

    #[test]
    fn mounts_that_count() {
        // autorewritten
        let mut f = facts();
        f.resolve.insert("254:65".into(), "vde1".into());
        f.mounts = vec![
            mount("/run/bko-backup", "ext4", "/dev/vda1", "254:1"),
            mount("/run/bko-backup/t", "ext4", "/dev/vda2", "254:2"),
            mount("/run/bko-backup2", "ext4", "/dev/vdb1", "254:17"),
            mount("/merged", "overlay", "/dev/vdb2", "254:18"),
            mount("/net", "nfs", "nas:/export", "0:70"),
            // Found by its device number.
            mount("/old", "ext2", "/dev/root", "254:65"),
        ];
        f.fstab = vec![
            fstab("/dev/vdd1", "/late", "ext4", "nofail"),
            fstab("/dev/sdc1", "/run/bko-backup/t", "ext4", "defaults"),
        ];
        let d = survey(&f, &[], None);
        assert_eq!(names(&d), ["sdc", "vdb", "vde"]);
        assert_eq!(rows(&d[0]), [("fstab's /run/bko-backup/t", true)]);
        assert_eq!(rows(&d[1]), [("/run/bko-backup2", false)]);
        assert_eq!(rows(&d[2]), [("/old", false)]);
    }

    /// However often it is mounted (btrfs subvolumes), by its UUID in any
    /// case, or by its device when it has none.
    #[test]
    fn a_file_system_is_listed_once() {
        // autorewritten
        let mut f = facts();
        f.uuid_of.insert("vdb2".into(), "U-VDB1".into());
        f.mounts = vec![
            mount("/srv", "btrfs", "/dev/vdb1", "0:50"),
            mount("/home", "btrfs", "/dev/vdb1", "0:51"),
            mount("/var", "btrfs", "/dev/vdb2", "0:52"),
            mount("/scratch", "ext2", "/dev/vde1", "254:65"),
            mount("/scratch2", "ext2", "/dev/vde1", "254:65"),
        ];
        f.fstab = vec![fstab("/dev/vde1", "/scratch", "ext2", "defaults")];
        let d = survey(&f, &[], None);
        assert_eq!(rows(named(&d, "vdb")), [("/srv", false)]);
        // With no UUID it can't be left out: nothing to say of the boot.
        assert_eq!(rows(named(&d, "vde")), [("/scratch", false)]);
        assert_eq!(named(&d, "vde").fss[0].id, None);
    }

    /// The pool once per dataset mounted, each named by the pool, and by
    /// its GUID (QA 22: another may have its name later).
    #[test]
    fn datasets() {
        // autorewritten
        let mut f = facts();
        f.fstab = vec![fstab("tank/a", "/tank/a", "zfs", "defaults")];
        let by_name = LeftOutId::Dataset("tank".into());
        for id in [by_name, pool("tank", "77")] {
            if let LeftOutId::Pool { name, guid } = &id {
                f.pool_guids.insert(name.clone(), guid.clone());
            }
            let d = surveyed(&f);
            let vdd = named(&d, "vdd");
            assert_eq!(
                rows(vdd),
                [
                    ("/tank", false),
                    ("/tank/a", false),
                    ("fstab's /tank/a", true)
                ]
            );
            for f in &vdd.fss {
                assert_eq!(f.id.as_ref(), Some(&id));
                assert!(names_fs("tank", f));
            }
            let (lo, _) = leave_out(vdd).unwrap();
            assert_eq!(lo.len(), 1, "one entry for the pool: {lo:?}");
        }
    }

    /// On each of its disks, by the first UUID its devices have; the target
    /// goes by that one alone.
    #[test]
    fn a_file_system_on_two_disks() {
        // autorewritten
        let mut f = facts();
        let members = vec!["vde1".into(), "vdb1".into(), "vda2".into()];
        f.members.insert("vdb1".into(), members);
        f.mounts = vec![mount("/srv", "btrfs", "/dev/vdb1", "0:50")];
        f.fstab = vec![fstab("/dev/vdb1", "/srv", "btrfs", "defaults")];
        let d = survey(&f, &[], Some("u-vda2"));
        assert_eq!(names(&d), ["vda", "vdb", "vde"]);
        for disk in &d {
            assert_eq!(rows(disk), [("/srv", true)]);
            assert_eq!(disk.fss[0].id, Some(uuid("u-vdb1")));
        }
        assert_eq!(survey(&f, &[], Some("u-vdb1")), []);
    }

    #[test]
    fn what_is_known_is_shown() {
        // autorewritten
        let mut f = facts();
        for (model, size_bytes, serial, want) in [
            (Some("M"), 1 << 40, Some("S"), "vda (M, 1 TiB, serial S)"),
            (None, 1 << 30, None, "vda (1 GiB)"),
            (Some("M"), 0, None, "vda (M)"),
            (None, 0, Some("S"), "vda (serial S)"),
            (None, 0, None, "vda"),
        ] {
            let vda = FDisk {
                model: model.map(str::to_string),
                serial: serial.map(str::to_string),
                other_serials: vec!["OTHER".into()],
                size_bytes,
                ..FDisk::default()
            };
            f.disks.insert("vda".into(), vda);
            assert_eq!(shown(&f, "vda"), want);
        }
        assert_eq!(shown(&f, "vdz"), "vdz");
    }

    #[test]
    fn record_ids() {
        // autorewritten
        let d = surveyed(&facts());
        assert_eq!(record_id(&d[0]), ("SA".into(), None));
        assert_eq!(
            record_id(named(&d, "vde")),
            (
                "vde".into(),
                Some("vde (M, 1 GiB) has no serial: recorded by its kernel name vde, which can change when disks are added or moved (run setup again then)".into())
            )
        );
    }

    /// Every serial bko-holt reads names the disk; the first that
    /// `--only-disk` can be given is recorded, with a space in it too.
    #[test]
    fn every_serial() {
        // autorewritten
        let mut f = facts();
        let vda = f.disks.get_mut("vda").unwrap();
        vda.serial = Some("S A".into());
        vda.other_serials = vec!["S_A".into(), "M_S_A".into()];
        let d = surveyed(&f);
        assert_eq!(record_id(&d[0]), ("S A".into(), None));
        for yes in ["S A", "S_A", "M_S_A", "/dev/disk/by-id/ata-M_S_A"] {
            assert!(names_disk(yes, &d[0]), "{yes}");
        }
        assert!(!names_disk("S_A", &d[1]));
    }

    /// `--only-disk` would take the first for a path, the second for
    /// another disk's kernel name.
    #[test]
    fn a_later_serial_is_recorded() {
        // autorewritten
        for first in ["/dev/vda", "vdb"] {
            let mut f = facts();
            let vda = f.disks.get_mut("vda").unwrap();
            vda.serial = Some(first.into());
            vda.other_serials = vec!["S2".into(), "S3".into()];
            let d = surveyed(&f);
            assert_eq!(d[0].serials, [first, "S2", "S3"]);
            assert_eq!(d[0].serial.as_deref(), Some("S2"), "{first}");
        }
    }

    /// A serial another disk here has too (sdc, not even one setup lists)
    /// is one `--only-disk` refuses: the disk is recorded by kernel name.
    #[test]
    fn a_serial_two_disks_have() {
        // autorewritten
        let mut f = facts();
        f.disks.get_mut("sdc").unwrap().serial = Some("SB".into());
        let d = surveyed(&f);
        assert_eq!(record_id(&d[0]), ("SA".into(), None));
        assert_eq!(
            record_id(&d[1]),
            (
                "vdb".into(),
                Some("vdb (M, 1 GiB, serial SB) has no serial of its own: recorded by its kernel name vdb, which can change when disks are added or moved (run setup again then)".into())
            )
        );
        assert!(names_disk("SB", &d[1]) && names_disk("vdb", &d[1]));
    }

    /// An eMMC's boot partitions, disks to the kernel, have its serial: it
    /// is the eMMC's.
    #[test]
    fn an_emmcs_serial() {
        let mut f = facts();
        let vda = f.disks["vda"].clone();
        let disks = ["mmcblk0", "mmcblk0boot0"].map(|d| (d.to_string(), vda.clone()));
        f.disks = disks.into();
        let needed = ["mmcblk0", "mmcblk0boot0"].map(|d| (d.to_string(), String::new()));
        let d = survey(&f, &needed, None);
        assert_eq!(named(&d, "mmcblk0").serial.as_deref(), Some("SA"));
        assert_eq!(named(&d, "mmcblk0boot0").serial, None);
    }

    #[test]
    fn serials() {
        // autorewritten
        let longest = "x".repeat(128);
        for ok in [
            "S4EWNX0R123456",
            "QM00001",
            "a b",
            "a/b",
            "a,b",
            "~",
            &longest,
        ] {
            assert!(serial_ok(ok), "{ok}");
        }
        let too_long = "x".repeat(129);
        for bad in ["", "/a", "a\u{7}b", "a\u{7f}", "é", &too_long] {
            assert!(!serial_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn answers_that_name_a_disk() {
        // autorewritten
        let mut f = facts();
        f.disks.get_mut("vdb").unwrap().other_serials = vec!["A-B".into()];
        let vdb = &surveyed(&f)[1];
        for yes in [
            "vdb",
            "/dev/vdb",
            "SB",
            "A-B",
            "/dev/disk/by-id/SB",
            "/dev/disk/by-id/ata-M_SB",
            "/dev/disk/by-id/virtio-SB",
            "/dev/disk/by-id/virtio-A-B",
        ] {
            assert!(names_disk(yes, vdb), "{yes}");
        }
        for no in [
            "",
            "vdb1",
            "SA",
            "sb",
            "/dev/SB",
            "ata-M_SB",
            "/dev/disk/by-id/vdb",
            "/dev/disk/by-id/ata-M_SBX",
            "/dev/disk/by-id/ata-M_SB-part1",
            "/dev/disk/by-id/virtio-XSB",
            "/dev/disk/by-id/usb-M-SB",
        ] {
            assert!(!names_disk(no, vdb), "{no}");
        }
    }

    #[test]
    fn answers_that_name_a_file_system() {
        // autorewritten
        let held = LeftOutId::Held {
            partuuid: "p-2".into(),
            holds: "swap".into(),
        };
        let srv = fs("/srv", Some(uuid("u-1")), false);
        let data = fs("fstab's /data", None, true);
        let part = fs("/part", Some(LeftOutId::Partuuid("p-1".into())), false);
        let held = fs("/held", Some(held), false);
        let by_name = fs("/tank/a", Some(LeftOutId::Dataset("tank".into())), false);
        let by_guid = fs("/tank/a", Some(pool("tank", "77")), false);
        for (f, yes, no) in [
            (&srv, vec!["/srv", "u-1", "U-1"], vec!["", "/srv/x", "u-2"]),
            (&data, vec!["/data"], vec!["", "fstab's /data"]),
            (&part, vec!["/part", "P-1"], vec!["p-2"]),
            (&held, vec!["/held", "P-2"], vec!["swap"]),
            (&by_name, vec!["/tank/a", "tank"], vec!["TANK", "tank/a"]),
            (&by_guid, vec!["tank", "77"], vec!["TANK", "7"]),
        ] {
            for e in yes {
                assert!(names_fs(e, f), "{e} {f:?}");
            }
            for e in no {
                assert!(!names_fs(e, f), "{e} {f:?}");
            }
        }
    }

    #[test]
    fn left_out_entries() {
        // autorewritten
        let d = surveyed(&facts());
        let (lo, said) = leave_out(&d[1]).unwrap();
        let entry = |u: &str, path: &str| LeftOut {
            id: uuid(u),
            path: Some(path.into()),
        };
        assert_eq!(lo, [entry("u-vdb1", "/srv"), entry("u-vdb2", "/data")]);
        assert_eq!(
            said,
            [
                "/srv (xfs /dev/vdb1) is left out: a restore doesn't bring it back",
                "/srv's fstab line lacks nofail: the restored system will stop at boot waiting for it: add nofail",
                "fstab's /data (ext4 UUID=u-vdb2) is left out: a restore doesn't bring it back",
                "/data's fstab line lacks nofail: the restored system will stop at boot waiting for it: add nofail",
            ]
        );
    }

    /// What goes with an entry made already adds nothing; a mount point
    /// that is no path isn't recorded; `nofail` is spoken of only where the
    /// boot waits.
    #[test]
    fn left_out_with_another() {
        // autorewritten
        let mut d = surveyed(&facts()).remove(1);
        d.fss = vec![
            fs("none", Some(pool("tank", "77")), false),
            fs("fstab's /tank/a", Some(pool("tank", "77")), true),
        ];
        let (lo, said) = leave_out(&d).unwrap();
        let entry = LeftOut {
            id: pool("tank", "77"),
            path: None,
        };
        assert_eq!(lo, [entry]);
        assert_eq!(
            said,
            ["none (ext4 /dev/x1) is left out: a restore doesn't bring it back"]
        );
        d.fss.clear();
        assert_eq!(leave_out(&d), Ok((vec![], vec![])));
    }

    /// One with no UUID refuses the whole disk, whatever came before it.
    #[test]
    fn no_uuid_to_leave_out_by() {
        let mut d = surveyed(&facts()).remove(1);
        d.fss.push(fs("fstab's /x", None, true));
        d.fss.push(fs("/y", None, false));
        assert_eq!(
            leave_out(&d).unwrap_err(),
            "fstab's /x on vdb (M, 1 GiB, serial SB) has no file system UUID to leave it out by: record the disk"
        );
    }
}
