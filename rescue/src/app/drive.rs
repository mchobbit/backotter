//! A machine's backup drive (docs/design/bko-backup.md, "Targets and
//! repository layout", 2026-12-22): bko-backup names a local repository by
//! the drive's file system (system.json's `repository.drive`, passed on by
//! `bko-holt stick --json`; stick.rs's `Drive`), never by the path it
//! reached it at, which was its own run's mount namespace's.
//!
//! Once such a machine is chosen, before the password, the drive is looked
//! for among the backups found on this computer's disks.  scan.rs has found
//! them: `bko-store scan` mounts every file system it can read-only, no
//! journal or log replayed, under /run/bko-store, and keeps the one the
//! restore reads until the end.  Three ways, each tried only when the one
//! before finds nothing of the drive here:
//!
//! 1. By its UUID: the stores whose file system has it, as the scan names
//!    each one's (lsblk's `UUID`, so any member of a btrfs on more than one
//!    device counts).  A scan from before it named any (an older bko-store):
//!    by the device `/dev/disk/by-uuid/UUID` names, both sides' links
//!    resolved.  The store must list the machine's repository at the drive's
//!    path from its top.
//!    - `Copies`: two file systems here have the UUID (a dd copy, an offsite
//!      clone plugged in beside it) and hold the repository, or one does and
//!      one the scan couldn't read (`skipped`: an XFS copy refused, a btrfs
//!      copy).  Never chosen between, as the newest backups may be on
//!      either: the screen asks for all but one to be unplugged.
//!    - The UUID is here but not the repository: `CantRead` when the scan
//!      couldn't read it (its reason given), else `NotOnIt`.
//! 2. An encrypted drive's by the UUID of its LUKS container, which
//!    `/dev/disk/by-uuid` names locked or not: `Locked`, and the screen says
//!    how to unlock it for reading from the shell.
//! 3. By its hints: the one store whose label and disk serial are the
//!    drive's.  Each hint the drive has must match, and its type when both
//!    name one; compared as bko-store cleans them, a type's other names
//!    taken as one.  That is a guess: its UUID isn't the one the stick
//!    names, so it is a reformatted drive or a copy, and the password screen
//!    says so (`At::by_uuid` false).
//!
//! The repository found is the machine's target, its ID checked against
//! the stick's as any other.
//!
//! Nothing is written to the drive: the scan's own mounts are read-only,
//! and bko-rescue only ever reads a repository (repo.rs).  A mount the scan
//! reused that isn't read-only (one made from the shell) is said on the
//! password screen (`At::read_only`).
//!
//! An older system.json that names the repository by bko-backup's own
//! path (`/run/bko-backup/target/...`) has no drive: it is read as
//! before, an absolute path, and the password then finds "no backups at
//! that address", whose help offers Type a location (the drive among the
//! backups found there).

use std::path::{Path, PathBuf};

use super::repo::{self, Place};
use super::scan::{Skipped, Store};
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
    /// Found by its UUID; else by its label and serial (a guess).
    pub by_uuid: bool,
    /// Its mount is read-only (scan.rs's `Store::read_only`).
    pub read_only: bool,
}

/// What looking for it found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Look {
    Found(At),
    /// No disk here has it (or none this computer can read).
    Missing,
    /// Its UUID is here, on DISK, but no repository of the machine's is at
    /// the drive's path on it.  DISK is the store's name for it, or its
    /// device when no store the scan listed has the UUID.
    NotOnIt {
        disk: String,
    },
    /// Its UUID is here, on the device DISK, which the scan couldn't read
    /// read-only, for WHY.
    CantRead {
        disk: String,
        why: Option<String>,
    },
    /// Its file system isn't here, but the LUKS container it is in is, on
    /// DEVICE: locked, or UNLOCKED under the name the screen gives
    /// (`mapping`) and the file system still not there (it is on an LVM
    /// volume, which nothing on the stick starts by itself).
    Locked {
        device: String,
        unlocked: bool,
    },
    /// More than one file system here has its UUID and holds the
    /// repository, or can't be read: their disks, then the unread devices.
    Copies(Vec<String>),
    /// Its UUID isn't here, and this many drives fit its hints and hold the
    /// repository.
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

/// A label or serial nearly as bko-store's `clean` gives it: each run of
/// white space and control characters one space, none at the ends, then cut
/// at 64 characters.  bko-store makes a space of every other character that
/// can't be printed too, such as U+200B; here those stay.
fn cleaned(s: &str) -> String {
    let words: Vec<&str> = s
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ").chars().take(64).collect()
}

/// A file system type by one name: lsblk's (`ntfs`, `vfat`) for the names
/// a mount gives it (`ntfs3`, `msdos`).
fn kind(t: &str) -> String {
    let t = t.trim().to_ascii_lowercase();
    match t.as_str() {
        "ntfs3" => "ntfs".into(),
        "msdos" | "fat" | "fat16" | "fat32" => "vfat".into(),
        _ => t,
    }
}

/// The name the screens have the container on DEVICE unlocked under
/// (`bko-sdb1`), in /dev/mapper then.
pub fn mapping(device: &str) -> String {
    let name = device.rsplit_once('/').map_or(device, |(_, name)| name);
    format!("bko-{name}")
}

/// Drive D among STORES and SKIPPED, the scan's; REAL resolves a path's
/// links (`Sys::real_path`).
pub fn find(
    d: &Drive,
    stores: &[Store],
    skipped: &[Skipped],
    real: &dyn Fn(&Path) -> Option<PathBuf>,
) -> Look {
    let found = |st: &Store, place: Place, by_uuid: bool| {
        Look::Found(At {
            place,
            disk: st.disk.clone(),
            device: st.device.clone(),
            by_uuid,
            read_only: st.read_only,
        })
    };
    let link = real(&Path::new(BY_UUID).join(&d.uuid));
    let named = |dev: &str| {
        link.as_ref()
            .is_some_and(|l| Path::new(dev) == l || real(Path::new(dev)).as_ref() == Some(l))
    };
    // The scan's UUID where it names one; an older scan's device by udev's
    // link.
    let its = |uuid: &Option<String>, dev: &str| match uuid {
        Some(u) => u.eq_ignore_ascii_case(&d.uuid),
        None => named(dev),
    };
    let mine: Vec<&Store> = stores
        .iter()
        .filter(|st| its(&st.uuid, &st.device))
        .collect();
    let unread: Vec<&Skipped> = skipped.iter().filter(|k| its(&k.uuid, &k.device)).collect();
    let hits: Vec<(&Store, Place)> = mine
        .iter()
        .filter_map(|st| repo_in(d, st).map(|p| (*st, p)))
        .collect();
    if !hits.is_empty() && hits.len() + unread.len() > 1 {
        return Look::Copies(
            hits.iter()
                .map(|(st, _)| st.disk.clone())
                .chain(unread.iter().map(|k| k.device.clone()))
                .collect(),
        );
    }
    if let [(st, p)] = hits.as_slice() {
        return found(st, p.clone(), true);
    }
    if let Some(k) = unread.first() {
        return Look::CantRead {
            disk: k.device.clone(),
            why: k.why.clone(),
        };
    }
    if let Some(st) = mine.first() {
        return Look::NotOnIt {
            disk: st.disk.clone(),
        };
    }
    // Plugged in, but the scan listed nothing there (no store on it, or a
    // type it doesn't mount).
    if let Some(dev) = &link {
        return Look::NotOnIt {
            disk: dev.display().to_string(),
        };
    }
    if let Some(dev) = d
        .luks_uuid
        .as_ref()
        .and_then(|u| real(&Path::new(BY_UUID).join(u)))
    {
        let device = dev.display().to_string();
        let unlocked = real(&Path::new("/dev/mapper").join(mapping(&device))).is_some();
        return Look::Locked { device, unlocked };
    }
    if d.label.is_none() && d.serial.is_none() {
        return Look::Missing;
    }
    let fits = |st: &&Store| {
        d.label.as_ref().is_none_or(|l| {
            st.label
                .as_deref()
                .is_some_and(|x| cleaned(x) == cleaned(l))
        }) && d.serial.as_ref().is_none_or(|sn| {
            st.serial
                .as_deref()
                .is_some_and(|x| cleaned(x).eq_ignore_ascii_case(&cleaned(sn)))
        }) && match (&d.fstype, &st.fstype) {
            (Some(a), Some(b)) => kind(a) == kind(b),
            _ => true,
        }
    };
    let hits: Vec<(&Store, Place)> = stores
        .iter()
        .filter(fits)
        .filter_map(|st| repo_in(d, st).map(|p| (st, p)))
        .collect();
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
            uuid: None,
            read_only: true,
        }
    }

    /// The same, the scan naming its file system's UUID U.
    fn store_u(dev: &str, u: &str, ids: &[&str]) -> Store {
        Store {
            uuid: Some(u.into()),
            ..store(dev, Some("BKO"), Some("WX12"), ids)
        }
    }

    fn skip(dev: &str, u: Option<&str>, why: &str) -> Skipped {
        Skipped {
            device: dev.into(),
            uuid: u.map(str::to_string),
            why: Some(why.into()),
        }
    }

    fn drive(label: Option<&str>, serial: Option<&str>) -> Drive {
        Drive {
            uuid: UUID.into(),
            label: label.map(str::to_string),
            serial: serial.map(str::to_string),
            fstype: Some("ext4".into()),
            path: format!("backotter/machines/{ID}/repo"),
            luks_uuid: None,
        }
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
        let stores = [
            store("/dev/sda2", Some("BKO"), Some("A"), &["other"]),
            store("/dev/sdb1", Some("BKO"), Some("WX12"), &[ID, "babbage-1"]),
        ];
        let d = drive(Some("BKO"), Some("WX12"));
        match find(&d, &stores, &[], &links(Some("/dev/sdb1"))) {
            Look::Found(at) => {
                assert_eq!(
                    at.place.url,
                    format!("/run/bko-store/tty1/sdb1/backotter/machines/{ID}/repo")
                );
                assert_eq!(
                    (
                        at.device.as_str(),
                        at.disk.as_str(),
                        at.by_uuid,
                        at.read_only,
                        at.place.host.clone()
                    ),
                    ("/dev/sdb1", "disk of /dev/sdb1", true, true, None)
                );
            }
            l => panic!("{l:?}"),
        }
        // The scan names a mapped device by its mapper name: the links of
        // both sides resolved.
        let stores = [store("/dev/mapper/backup", None, None, &[ID])];
        assert!(
            matches!(find(&d, &stores, &[], &links(Some("/dev/dm-3"))), Look::Found(at) if at.by_uuid)
        );
    }

    #[test]
    fn its_uuid_is_here_but_not_the_backups() {
        // The UUID names sdb1, which holds other machines only: never
        // another drive by its hints past it.
        let stores = [
            store("/dev/sdb1", Some("BKO"), Some("WX12"), &["babbage-1"]),
            store("/dev/sdc1", Some("BKO"), Some("WX12"), &[ID]),
        ];
        let d = drive(Some("BKO"), Some("WX12"));
        assert_eq!(
            find(&d, &stores, &[], &links(Some("/dev/sdb1"))),
            Look::NotOnIt {
                disk: "disk of /dev/sdb1".into()
            }
        );
        // Plugged in, but the scan listed nothing there (no store, or it
        // couldn't be mounted): named by its device.
        assert_eq!(
            find(&d, &[], &[], &links(Some("/dev/sdd1"))),
            Look::NotOnIt {
                disk: "/dev/sdd1".into()
            }
        );
    }

    #[test]
    fn its_luks_container_is_here() {
        const LUKS: &str = "5a5a5a5a-0000-4000-8000-000000000005";
        let d = Drive {
            luks_uuid: Some(LUKS.into()),
            ..drive(Some("BKO"), None)
        };
        // udev's links: the container's to sdb1, and those of HERE.
        let here = |here: &'static [(&'static str, &'static str)]| {
            move |p: &Path| {
                let luks = Path::new(BY_UUID).join(LUKS);
                let at = here
                    .iter()
                    .find(|(l, _)| p == Path::new(l) || p == Path::new(BY_UUID).join(l))
                    .map(|(_, dev)| PathBuf::from(dev));
                at.or_else(|| (p == luks).then(|| PathBuf::from("/dev/sdb1")))
            }
        };
        let locked = |unlocked| Look::Locked {
            device: "/dev/sdb1".into(),
            unlocked,
        };
        assert_eq!(find(&d, &[], &[], &here(&[])), locked(false));
        // Another drive with its label is never guessed past it.
        let other = [store("/dev/sdc1", Some("BKO"), None, &[ID])];
        assert_eq!(find(&d, &other, &[], &here(&[])), locked(false));
        // Unlocked as the screen says, its file system still not there (on
        // an LV); under another name, that can't be told.
        assert_eq!(mapping("/dev/sdb1"), "bko-sdb1");
        assert_eq!(
            find(
                &d,
                &[],
                &[],
                &here(&[("/dev/mapper/bko-sdb1", "/dev/dm-0")])
            ),
            locked(true)
        );
        assert_eq!(
            find(&d, &[], &[], &here(&[("/dev/mapper/mine", "/dev/dm-0")])),
            locked(false)
        );
        // Its file system there: found, or said to lack the backups, as an
        // unencrypted one.
        let open = here(&[(UUID, "/dev/dm-0"), ("/dev/mapper/bko-sdb1", "/dev/dm-0")]);
        let stores = [store_u("/dev/mapper/bko-sdb1", UUID, &[ID])];
        assert!(matches!(find(&d, &stores, &[], &open), Look::Found(at) if at.by_uuid));
        assert_eq!(
            find(&d, &[], &[], &open),
            Look::NotOnIt {
                disk: "/dev/dm-0".into()
            }
        );
        // The container not here either: by its hints, else missing.
        let none = |_: &Path| None;
        assert!(matches!(find(&d, &other, &[], &none), Look::Found(at) if !at.by_uuid));
        assert_eq!(find(&d, &[], &[], &none), Look::Missing);
    }

    #[test]
    fn by_its_label_and_serial_when_the_uuid_cant_be_looked_up() {
        let d = drive(Some("BKO"), Some("wx12"));
        let stores = [
            store("/dev/sda2", Some("BKO"), Some("OTHER"), &[ID]),
            store("/dev/sdb1", Some("BKO"), Some("WX12"), &[ID]),
        ];
        match find(&d, &stores, &[], &links(None)) {
            Look::Found(at) => assert_eq!((at.device.as_str(), at.by_uuid), ("/dev/sdb1", false)),
            l => panic!("{l:?}"),
        }
        // Each hint the drive has must match; a type both name too.
        let mut xfs = store("/dev/sdb1", Some("BKO"), Some("WX12"), &[ID]);
        xfs.fstype = Some("xfs".into());
        assert_eq!(find(&d, &[xfs], &[], &links(None)), Look::Missing);
        assert_eq!(
            find(
                &d,
                &[store("/dev/sdb1", Some("bko"), Some("WX12"), &[ID])],
                &[],
                &links(None)
            ),
            Look::Missing,
            "labels as they are"
        );
        // The label alone, when that is all it has; two drives fitting it
        // that both hold the backups: neither.
        let d = drive(Some("BKO"), None);
        let two = [
            store("/dev/sdb1", Some("BKO"), Some("A"), &[ID]),
            store("/dev/sdc1", Some("BKO"), Some("B"), &[ID]),
        ];
        assert_eq!(find(&d, &two, &[], &links(None)), Look::Several(2));
        assert!(matches!(
            find(&d, &two[..1], &[], &links(None)),
            Look::Found(_)
        ));
        // The machine's folder must be there.
        assert_eq!(
            find(
                &d,
                &[store("/dev/sdb1", Some("BKO"), None, &["babbage-1"])],
                &[],
                &links(None)
            ),
            Look::Missing
        );
        // No hint at all: nothing to go by.
        assert_eq!(
            find(&drive(None, None), &two, &[], &links(None)),
            Look::Missing
        );
        assert_eq!(
            find(&drive(Some("BKO"), Some("WX12")), &[], &[], &links(None)),
            Look::Missing
        );
    }

    #[test]
    fn hints_compare_as_bko_store_cleans_them() {
        // bko-store squeezes white space and cuts at 64; lsblk calls a
        // type by one name, a mount by another.
        let mut d = drive(Some("BKO  BACKUP "), Some(" wx12"));
        d.fstype = Some("ntfs3".into());
        let mut st = store("/dev/sdb1", Some("BKO BACKUP"), Some("WX12"), &[ID]);
        st.fstype = Some("ntfs".into());
        assert!(
            matches!(find(&d, &[st.clone()], &[], &links(None)), Look::Found(at) if !at.by_uuid)
        );
        d.fstype = Some("msdos".into());
        st.fstype = Some("vfat".into());
        assert!(matches!(
            find(&d, &[st.clone()], &[], &links(None)),
            Look::Found(_)
        ));
        let long = "L".repeat(80);
        d.label = Some(long.clone());
        st.label = Some(long[..64].to_string());
        assert!(
            matches!(find(&d, &[st.clone()], &[], &links(None)), Look::Found(_)),
            "cut at 64 on both sides"
        );
        st.fstype = Some("ext4".into());
        assert_eq!(
            find(&d, &[st], &[], &links(None)),
            Look::Missing,
            "another type"
        );
    }

    #[test]
    fn by_the_uuid_the_scan_names() {
        let d = drive(Some("BKO"), Some("WX12"));
        // No link (udev's names another member, or none): the scan's UUID
        // decides, in any letter case, any member of a btrfs.
        let stores = [
            store_u("/dev/sda2", "other", &[ID]),
            store_u("/dev/sdc2", &UUID.to_uppercase(), &[ID]),
        ];
        match find(&d, &stores, &[], &links(None)) {
            Look::Found(at) => assert_eq!((at.device.as_str(), at.by_uuid), ("/dev/sdc2", true)),
            l => panic!("{l:?}"),
        }
        match find(&d, &stores, &[], &links(Some("/dev/sdc1"))) {
            Look::Found(at) => assert_eq!(at.device, "/dev/sdc2", "the link names another member"),
            l => panic!("{l:?}"),
        }
        // A mount someone made read-write: said.
        let mut rw = store_u("/dev/sdb1", UUID, &[ID]);
        rw.read_only = false;
        assert!(matches!(find(&d, &[rw], &[], &links(None)), Look::Found(at) if !at.read_only));
        // The UUID here without the backups: never another by its hints.
        let stores = [
            store_u("/dev/sdb1", UUID, &["babbage-1"]),
            store("/dev/sdc1", Some("BKO"), Some("WX12"), &[ID]),
        ];
        assert_eq!(
            find(&d, &stores, &[], &links(None)),
            Look::NotOnIt {
                disk: "disk of /dev/sdb1".into()
            }
        );
    }

    #[test]
    fn two_file_systems_with_its_uuid_are_never_chosen_between() {
        let d = drive(Some("BKO"), Some("WX12"));
        // A dd copy beside it: both hold the repository.
        let two = [
            store_u("/dev/sdb1", UUID, &[ID]),
            store_u("/dev/sdc1", UUID, &[ID]),
        ];
        assert_eq!(
            find(&d, &two, &[], &links(Some("/dev/sdb1"))),
            Look::Copies(vec!["disk of /dev/sdb1".into(), "disk of /dev/sdc1".into()])
        );
        // One the scan couldn't read (an XFS copy refused, a btrfs copy):
        // it may hold the newer backups.
        let k = [skip(
            "/dev/sdc1",
            Some(UUID),
            "a copy of /dev/sdb1's filesystem",
        )];
        assert_eq!(
            find(&d, &two[..1], &k, &links(Some("/dev/sdc1"))),
            Look::Copies(vec!["disk of /dev/sdb1".into(), "/dev/sdc1".into()])
        );
        // A copy without the repository: the one that has it.
        let one = [
            store_u("/dev/sdb1", UUID, &[ID]),
            store_u("/dev/sdc1", UUID, &["babbage-1"]),
        ];
        assert!(
            matches!(find(&d, &one, &[], &links(None)), Look::Found(at) if at.device == "/dev/sdb1")
        );
    }

    #[test]
    fn its_uuid_here_but_unreadable_says_why() {
        let d = drive(Some("BKO"), Some("WX12"));
        let k = [
            skip("/dev/sdb1", Some(UUID), "mount: wrong fs type"),
            skip("/dev/sdz9", Some("other"), "x"),
        ];
        assert_eq!(
            find(&d, &[], &k, &links(None)),
            Look::CantRead {
                disk: "/dev/sdb1".into(),
                why: Some("mount: wrong fs type".into())
            }
        );
        // An older scan's skipped entry (no UUID): by the link.
        let k = [skip("/dev/sdb1", None, "mount failed")];
        assert!(matches!(
            find(&d, &[], &k, &links(Some("/dev/sdb1"))),
            Look::CantRead { .. }
        ));
        assert_eq!(find(&d, &[], &k, &links(None)), Look::Missing);
    }
}
