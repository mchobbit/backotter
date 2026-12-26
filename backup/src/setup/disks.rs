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
use crate::tree::others::{Facts, OWN_MOUNTS, waited_for};
use crate::tree::sources::pool_of;
use bko_holt::disksel::{Here, resolve};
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
    /// The system needs it: recorded, can't be left out.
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

/// What the pool of dataset DS is left out by: its GUID, or its name when
/// `zpool` gave none.
fn pool_id(facts: &Facts, ds: &str) -> LeftOutId {
    let name = pool_of(ds).to_string();
    match facts.pool_guids.get(&name).cloned() {
        Some(guid) => LeftOutId::Pool { name, guid },
        None => LeftOutId::Dataset(name),
    }
}

/// The disks of FACTS that hold a file system the system mounts or fstab
/// mounts at boot, each with its file systems, in kernel-name order; and
/// the needed disks NEEDED (kernel name, why) among them, or added when
/// no such file system is found on them.  The tool's own mounts are left
/// out, and so is TARGET's file system (a local target, by UUID).
pub fn survey(facts: &Facts, needed: &[(String, String)], target: Option<&str>) -> Vec<Disk> {
    let fstab_disks: BTreeSet<String> = facts
        .fstab
        .iter()
        .filter(|e| waited_for(e))
        .flat_map(|e| facts.disks_under(&facts.devices(&e.vfstype, &e.spec, None)))
        .collect();
    let mut by_disk: BTreeMap<String, Vec<Fs>> = BTreeMap::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut add = |what: String, fstype: &str, source: &str, devs: &[String], waited: bool| {
        if devs.is_empty() {
            return;
        }
        let uuid = devs.iter().find_map(|d| facts.uuid_of.get(d)).cloned();
        if target.is_some_and(|t| uuid.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(t))) {
            return;
        }
        let id = if fstype == "zfs" {
            Some(pool_id(facts, source))
        } else {
            uuid.map(LeftOutId::Uuid)
        };
        let key = match &id {
            Some(LeftOutId::Dataset(p) | LeftOutId::Pool { name: p, .. }) => {
                format!("zfs:{p}:{what}")
            }
            Some(
                LeftOutId::Uuid(u) | LeftOutId::Partuuid(u) | LeftOutId::Held { partuuid: u, .. },
            ) => {
                format!("uuid:{}", u.to_lowercase())
            }
            None => format!("dev:{}", devs.join(",")),
        };
        for d in facts.disks_under(devs) {
            if !seen.insert((d.clone(), key.clone())) {
                // fstab's line for a file system already listed mounted:
                // it says whether the boot waits for it.
                if waited {
                    if let Some(f) = by_disk
                        .get_mut(&d)
                        .and_then(|v| v.iter_mut().find(|f| f.id == id && id.is_some()))
                    {
                        f.waited_for = true;
                    }
                }
                continue;
            }
            by_disk.entry(d).or_default().push(Fs {
                what: what.clone(),
                fstype: fstype.to_string(),
                source: source.to_string(),
                id: id.clone(),
                waited_for: waited,
            });
        }
    };
    for m in &facts.mounts {
        if !bko_holt::mounts::is_layout_mount(m)
            || m.target == OWN_MOUNTS
            || m.target.starts_with(&format!("{OWN_MOUNTS}/"))
        {
            continue;
        }
        let devs = facts.devices(&m.fstype, &m.source, Some(&m.devno));
        add(m.target.clone(), &m.fstype, &m.source, &devs, false);
    }
    for e in facts.fstab.iter().filter(|e| waited_for(e)) {
        let devs = facts.devices(&e.vfstype, &e.spec, None);
        add(
            format!("fstab's {}", e.file),
            &e.vfstype,
            &e.spec,
            &devs,
            true,
        );
    }
    let mut names: BTreeSet<String> = by_disk.keys().cloned().collect();
    names.extend(needed.iter().map(|(d, _)| d.clone()));
    names
        .into_iter()
        .map(|name| {
            let x = facts.disks.get(&name);
            let role = match needed.iter().find(|(d, _)| *d == name) {
                Some((_, why)) => Role::Needed(why.clone()),
                None if fstab_disks.contains(&name)
                    || x.is_some_and(|x| !(x.removable || x.usb || x.sd)) =>
                {
                    Role::Ask
                }
                None => Role::Removable,
            };
            Disk {
                shown: shown(facts, &name),
                serials: x
                    .map(crate::tree::others::Disk::serials)
                    .unwrap_or_default(),
                serial: own_serial(facts, &name),
                fss: by_disk.get(&name).cloned().unwrap_or_default(),
                role,
                name,
            }
        })
        .collect()
}

/// `vdb (MODEL, 1 TiB, serial S)`.
pub fn shown(facts: &Facts, d: &str) -> String {
    let Some(x) = facts.disks.get(d) else {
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

/// The serial of disk D of FACTS that `--only-disk` can be given: the first
/// `serial_ok` that bko-holt's own rule finds D by.  It refuses one that
/// two disks here have (two cheap disks, an `NVMe` drive's namespaces, to
/// each of which udev 257 gives an `ID_SERIAL` of its own).
fn own_serial(facts: &Facts, d: &str) -> Option<String> {
    let here: Vec<Here<'_>> = facts
        .disks
        .iter()
        .map(|(name, x)| Here {
            name,
            serials: x.serials(),
            parts: Vec::new(),
        })
        .collect();
    // (The system is read only for a path, which a serial isn't.)
    let found = |s: &str| resolve(&Sys::host(), "--only-disk", s, &here);
    facts
        .disks
        .get(d)?
        .serials()
        .into_iter()
        .find(|s| serial_ok(s) && found(s).as_deref() == Ok(d))
}

/// How config.json records disk D (each run's `--only-disk`): its serial;
/// with none of its own, its kernel name, and the line that says so (a
/// kernel name can change when disks are added or moved; bko-holt's
/// `--only-disk` takes both).
pub fn record_id(d: &Disk) -> (String, Option<String>) {
    match &d.serial {
        Some(s) => (s.clone(), None),
        None => (
            d.name.clone(),
            Some(format!(
                "{} has no serial{}: recorded by its kernel name {}, which can change when disks are added or moved (run setup again then)",
                d.shown,
                if d.serials.is_empty() {
                    ""
                } else {
                    " of its own"
                },
                d.name
            )),
        ),
    }
}

/// A serial `--only-disk` can be given: printable (a space in it too), and
/// not one it would take for a path.
fn serial_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('/')
        && s.chars().all(|c| c == ' ' || c.is_ascii_graphic())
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

    #[test]
    fn disks_by_role() {
        let d = survey(&facts(), &needed(), Some("U-SDC1"));
        let names: Vec<&str> = d.iter().map(|x| x.name.as_str()).collect();
        // sdc holds only the target: not listed.
        assert_eq!(names, ["vda", "vdb", "vdd", "vde"]);
        assert_eq!(d[0].role, Role::Needed("/ is on it".into()));
        assert_eq!(d[0].fss.len(), 2);
        assert_eq!(d[1].role, Role::Ask);
        assert_eq!(d[1].shown, "vdb (M, 1 GiB, serial SB)");
        let srv = &d[1].fss[0];
        assert_eq!(srv.what, "/srv");
        assert!(srv.waited_for, "fstab's /srv line marks the mounted one");
        assert_eq!(d[1].fss[1].what, "fstab's /data");
        assert_eq!(d[1].fss.len(), 2);
        // The pool once per dataset mounted, each named by the pool, and
        // by its GUID (QA 22: another may have its name later).
        let mut f = facts();
        f.pool_guids.insert("tank".into(), "77".into());
        let by_guid = survey(&f, &needed(), Some("U-SDC1"));
        let pool = LeftOutId::Pool {
            name: "tank".into(),
            guid: "77".into(),
        };
        for (d, id) in [(&d, LeftOutId::Dataset("tank".into())), (&by_guid, pool)] {
            let ids: Vec<_> = d[2].fss.iter().map(|f| f.id.clone()).collect();
            assert_eq!(ids, [Some(id.clone()), Some(id)]);
            assert!(names_fs("tank", &d[2].fss[1]));
        }
        // Without the target named, the USB drive is listed, removable.
        let d = survey(&facts(), &needed(), None);
        let sdc = d.iter().find(|x| x.name == "sdc").unwrap();
        assert_eq!(sdc.role, Role::Removable);
        assert_eq!(sdc.fss.len(), 1, "{:?}", sdc.fss);
    }

    #[test]
    fn left_out_entries() {
        let d = survey(&facts(), &needed(), Some("u-sdc1"));
        let (lo, said) = leave_out(&d[1]).unwrap();
        assert_eq!(
            lo,
            [
                LeftOut {
                    id: LeftOutId::Uuid("u-vdb1".into()),
                    path: Some("/srv".into())
                },
                LeftOut {
                    id: LeftOutId::Uuid("u-vdb2".into()),
                    path: Some("/data".into())
                },
            ]
        );
        assert!(
            said.iter()
                .any(|l| l.contains("/srv's fstab line lacks nofail"))
        );
        assert!(
            said.iter()
                .any(|l| l.contains("/data's fstab line lacks nofail"))
        );
        let (lo, _) = leave_out(&d[2]).unwrap();
        assert_eq!(lo.len(), 1, "one entry for the pool: {lo:?}");
        let e = leave_out(&d[3]).unwrap_err();
        assert!(e.contains("no file system UUID"), "{e}");
    }

    #[test]
    fn record_ids() {
        let d = survey(&facts(), &needed(), Some("u-sdc1"));
        assert_eq!(record_id(&d[0]), ("SA".into(), None));
        let vde = d.iter().find(|x| x.name == "vde").unwrap();
        let (id, why) = record_id(vde);
        assert_eq!(id, "vde");
        assert!(why.unwrap().contains("no serial"));
    }

    /// Every serial bko-holt reads names the disk; the first that
    /// `--only-disk` can be given is recorded, with a space in it too.
    #[test]
    fn every_serial() {
        let mut f = facts();
        let vda = f.disks.get_mut("vda").unwrap();
        vda.serial = Some("S A".into());
        vda.other_serials = vec!["S_A".into(), "M_S_A".into()];
        let d = survey(&f, &needed(), Some("u-sdc1"));
        assert_eq!(record_id(&d[0]), ("S A".into(), None));
        for yes in ["S A", "S_A", "M_S_A", "/dev/disk/by-id/ata-M_S_A"] {
            assert!(names_disk(yes, &d[0]), "{yes}");
        }
        assert!(!names_disk("S_A", &d[1]));
    }

    /// A serial another disk here has too (sdc, not even one setup lists)
    /// is one `--only-disk` refuses: the disk is recorded by kernel name.
    #[test]
    fn a_serial_two_disks_have() {
        let mut f = facts();
        f.disks.get_mut("sdc").unwrap().serial = Some("SB".into());
        let d = survey(&f, &needed(), Some("u-sdc1"));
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

    #[test]
    fn answer_names() {
        let d = survey(&facts(), &needed(), Some("u-sdc1"));
        let vdb = &d[1];
        for yes in [
            "vdb",
            "/dev/vdb",
            "SB",
            "/dev/disk/by-id/ata-M_SB",
            "/dev/disk/by-id/virtio-SB",
        ] {
            assert!(names_disk(yes, vdb), "{yes}");
        }
        for no in [
            "vdb1",
            "SA",
            "/dev/disk/by-id/ata-M_SBX",
            "/dev/disk/by-id/virtio-XSB",
        ] {
            assert!(!names_disk(no, vdb), "{no}");
        }
        assert!(names_fs("/srv", &vdb.fss[0]));
        assert!(names_fs("U-VDB1", &vdb.fss[0]));
        assert!(names_fs("/data", &vdb.fss[1]));
        assert!(!names_fs("/srv/x", &vdb.fss[0]));
        assert!(names_fs("tank", &d[2].fss[0]));
    }

    #[test]
    fn serials() {
        for ok in ["S4EWNX0R123456", "QM00001", "a b", "a/b", "a,b"] {
            assert!(serial_ok(ok), "{ok}");
        }
        for bad in ["", "/a", "a\u{7}b"] {
            assert!(!serial_ok(bad), "{bad:?}");
        }
    }
}
