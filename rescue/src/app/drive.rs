//! A machine's backup drive (docs/design/bko-backup.md, "Targets and
//! repository layout", 2026-12-22): bko-backup names a local repository by
//! the drive's file system (system.json's `repository.drive`, passed on by
//! `bko-holt stick --json`; stick.rs's `Drive`), never by the path it
//! reached it at, which was its own run's mount namespace's.
//!
//! Once such a machine is chosen, before the password, the drive is looked
//! for among the backups found on this computer's disks (scan.rs: `bko-store
//! scan` mounts every file system it can read-only, no journal or log
//! replayed, under /run/bko-store, and keeps the one the restore reads
//! until the end): the store whose device `/dev/disk/by-uuid/UUID` names
//! (both sides' links resolved), else, when that link isn't there, the one
//! store whose label and disk serial are the drive's (each hint the drive
//! has must match, and its type when both name one).  Either way the
//! store must list the machine's repository at the drive's path from its
//! top; the repository there is the machine's target, its ID checked
//! against the stick's as any other.  A drive whose UUID names a device
//! here is taken as the one: the hints are never tried past it.
//!
//! Nothing is written to the drive: the scan's mounts are read-only, and
//! bko-rescue only ever reads a repository (repo.rs).
//!
//! An older system.json that names the repository by bko-backup's own
//! path (`/run/bko-backup/target/...`) has no drive: it is read as
//! before, an absolute path, and the password then finds "no backups at
//! that address", whose help offers Type a location (the drive among the
//! backups found there).

use std::path::{Path, PathBuf};

use super::repo::{self, Place};
use super::scan::Store;
use super::stick::Drive;

/// Where udev's links name each file system by its UUID (Linux).
pub const BY_UUID: &str = "/dev/disk/by-uuid";

/// Where a machine's drive was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct At {
    /// The repository on it, under the scan's read-only mount.
    pub place: Place,
    /// Its disk as the store names it ("WD Elements 25A3, 4.00 TB").
    pub disk: String,
    pub device: String,
    /// Found by its UUID; else by its label and serial.
    pub by_uuid: bool,
}

/// What looking for it found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Look {
    Found(At),
    /// No disk here has it (or none this computer can read).
    Missing,
    /// Its UUID names a device here, but no repository of the machine's
    /// is at the drive's path on it: DISK is how it is named.
    NotOnIt { disk: String },
    /// Its UUID can't be looked up, and N drives fit its hints and hold
    /// the repository.
    Several(usize),
}

/// The repository at D's path in store ST, when the scan listed it there.
fn repo_in(d: &Drive, st: &Store) -> Option<Place> {
    let top = st.top.trim_end_matches('/');
    if top.is_empty() {
        return None;
    }
    let want = format!("{top}/{}", d.path);
    if !st.machines.iter().any(|m| m.repo == want) {
        return None;
    }
    repo::place(&want).filter(|p| p.host.is_none())
}

/// Drive D among STORES, the scan's; REAL resolves a path's links
/// (`Sys::real_path`).
pub fn find(d: &Drive, stores: &[Store], real: &dyn Fn(&Path) -> Option<PathBuf>) -> Look {
    let found = |st: &Store, place: Place, by_uuid: bool| Look::Found(At { place, disk: st.disk.clone(), device: st.device.clone(), by_uuid });
    if let Some(dev) = real(&Path::new(BY_UUID).join(&d.uuid)) {
        let same = |st: &&Store| Path::new(&st.device) == dev || real(Path::new(&st.device)).as_deref() == Some(dev.as_path());
        let on: Vec<&Store> = stores.iter().filter(same).collect();
        if let Some((st, p)) = on.iter().find_map(|st| repo_in(d, st).map(|p| (*st, p))) {
            return found(st, p, true);
        }
        let disk = on.first().map_or_else(|| dev.display().to_string(), |st| st.disk.clone());
        return Look::NotOnIt { disk };
    }
    if d.label.is_none() && d.serial.is_none() {
        return Look::Missing;
    }
    let fits = |st: &&Store| {
        d.label.as_ref().is_none_or(|l| st.label.as_deref() == Some(l.as_str()))
            && d.serial.as_ref().is_none_or(|sn| st.serial.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(sn)))
            && match (&d.fstype, &st.fstype) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => true,
            }
    };
    let hits: Vec<(&Store, Place)> = stores.iter().filter(fits).filter_map(|st| repo_in(d, st).map(|p| (st, p))).collect();
    match hits.as_slice() {
        [] => Look::Missing,
        [(st, p)] => found(st, p.clone(), false),
        more => Look::Several(more.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::scan::Found;

    const ID: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";
    const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";

    fn machine(top: &str, id: &str) -> Found {
        Found {
            id: id.into(),
            hostname: Some("lovelace".into()),
            os: None,
            repo: format!("{top}/backotter/machines/{id}/repo"),
            backups: Some(2),
            checked: Some(1),
            newest: None,
            old: false,
            finished: true,
            checked_snapshot: None,
            layouts: Vec::new(),
            layout: None,
        }
    }

    fn store(dev: &str, label: Option<&str>, serial: Option<&str>, ids: &[&str]) -> Store {
        let top = format!("/run/bko-store/tty1/{}", dev.trim_start_matches("/dev/"));
        Store {
            device: dev.into(),
            machines: ids.iter().map(|i| machine(&top, i)).collect(),
            top,
            disk: format!("disk of {dev}"),
            label: label.map(str::to_string),
            fstype: Some("ext4".into()),
            serial: serial.map(str::to_string),
        }
    }

    fn drive(label: Option<&str>, serial: Option<&str>) -> Drive {
        Drive { uuid: UUID.into(), label: label.map(str::to_string), serial: serial.map(str::to_string), fstype: Some("ext4".into()), path: format!("backotter/machines/{ID}/repo") }
    }

    /// udev's link for UUID to DEV (as a link: `../../sdb1`), and the
    /// scan's mapper names to the kernel's.
    fn links(dev: Option<&'static str>) -> impl Fn(&Path) -> Option<PathBuf> {
        move |p: &Path| {
            if p == Path::new(BY_UUID).join(UUID) {
                return dev.map(PathBuf::from);
            }
            match p.to_str() {
                Some("/dev/mapper/backup") => Some(PathBuf::from("/dev/dm-3")),
                Some(x) if x.starts_with("/dev/") => Some(p.to_path_buf()),
                _ => None,
            }
        }
    }

    #[test]
    fn by_its_uuid() {
        let stores = [store("/dev/sda2", Some("BKO"), Some("A"), &["other"]), store("/dev/sdb1", Some("BKO"), Some("WX12"), &[ID, "babbage-1"])];
        let d = drive(Some("BKO"), Some("WX12"));
        match find(&d, &stores, &links(Some("/dev/sdb1"))) {
            Look::Found(at) => {
                assert_eq!(at.place.url, format!("/run/bko-store/tty1/sdb1/backotter/machines/{ID}/repo"));
                assert_eq!((at.device.as_str(), at.disk.as_str(), at.by_uuid, at.place.host.clone()), ("/dev/sdb1", "disk of /dev/sdb1", true, None));
            }
            l => panic!("{l:?}"),
        }
        // The scan names a mapped device by its mapper name: the links of
        // both sides resolved.
        let stores = [store("/dev/mapper/backup", None, None, &[ID])];
        assert!(matches!(find(&d, &stores, &links(Some("/dev/dm-3"))), Look::Found(at) if at.by_uuid));
    }

    #[test]
    fn its_uuid_is_here_but_not_the_backups() {
        // The UUID names sdb1, which holds other machines only: never
        // another drive by its hints past it.
        let stores = [store("/dev/sdb1", Some("BKO"), Some("WX12"), &["babbage-1"]), store("/dev/sdc1", Some("BKO"), Some("WX12"), &[ID])];
        let d = drive(Some("BKO"), Some("WX12"));
        assert_eq!(find(&d, &stores, &links(Some("/dev/sdb1"))), Look::NotOnIt { disk: "disk of /dev/sdb1".into() });
        // Plugged in, but the scan listed nothing there (no store, or it
        // couldn't be mounted): named by its device.
        assert_eq!(find(&d, &[], &links(Some("/dev/sdd1"))), Look::NotOnIt { disk: "/dev/sdd1".into() });
    }

    #[test]
    fn by_its_label_and_serial_when_the_uuid_cant_be_looked_up() {
        let d = drive(Some("BKO"), Some("wx12"));
        let stores = [store("/dev/sda2", Some("BKO"), Some("OTHER"), &[ID]), store("/dev/sdb1", Some("BKO"), Some("WX12"), &[ID])];
        match find(&d, &stores, &links(None)) {
            Look::Found(at) => assert_eq!((at.device.as_str(), at.by_uuid), ("/dev/sdb1", false)),
            l => panic!("{l:?}"),
        }
        // Each hint the drive has must match; a type both name too.
        let mut xfs = store("/dev/sdb1", Some("BKO"), Some("WX12"), &[ID]);
        xfs.fstype = Some("xfs".into());
        assert_eq!(find(&d, &[xfs], &links(None)), Look::Missing);
        assert_eq!(find(&d, &[store("/dev/sdb1", Some("bko"), Some("WX12"), &[ID])], &links(None)), Look::Missing, "labels as they are");
        // The label alone, when that is all it has; two drives fitting it
        // that both hold the backups: neither.
        let d = drive(Some("BKO"), None);
        let two = [store("/dev/sdb1", Some("BKO"), Some("A"), &[ID]), store("/dev/sdc1", Some("BKO"), Some("B"), &[ID])];
        assert_eq!(find(&d, &two, &links(None)), Look::Several(2));
        assert!(matches!(find(&d, &two[..1], &links(None)), Look::Found(_)));
        // The machine's folder must be there.
        assert_eq!(find(&d, &[store("/dev/sdb1", Some("BKO"), None, &["babbage-1"])], &links(None)), Look::Missing);
        // No hint at all: nothing to go by.
        assert_eq!(find(&drive(None, None), &two, &links(None)), Look::Missing);
        assert_eq!(find(&drive(Some("BKO"), Some("WX12")), &[], &links(None)), Look::Missing);
    }
}
