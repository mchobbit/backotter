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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    use std::cell::RefCell;

    use super::*;
    use crate::app::scan::Found;

    const ID: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";
    /// A machine that isn't the one looked for.
    const OTHER: &str = "babbage-1";

    const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";
    const LUKS: &str = "5a5a5a5a-0000-4000-8000-000000000005";
    /// udev's links for the two.
    const LINK: &str = "/dev/disk/by-uuid/1b2c3d4e-0000-4000-8000-000000000001";
    const LUKS_LINK: &str = "/dev/disk/by-uuid/5a5a5a5a-0000-4000-8000-000000000005";

    /// The drive looked for, with every hint.
    fn drive() -> Drive {
        Drive {
            uuid: UUID.into(),
            label: Some("BKO".into()),
            serial: Some("WX12".into()),
            fstype: Some("ext4".into()),
            path: format!("backotter/machines/{ID}/repo"),
            luks_uuid: None,
        }
    }

    fn machine(repo: String) -> Found {
        // autorewritten
        Found {
            id: "its folder".into(),
            hostname: Some("lovelace".into()),
            os: None,
            repo,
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

    /// A store on DEV with the backups of machines IDS.  It fits the drive's
    /// hints, and names no UUID.
    fn store(dev: &str, ids: &[&str]) -> Store {
        // autorewritten
        let top = format!("/run/bko-store/tty1{dev}");
        Store {
            device: dev.into(),
            machines: ids
                .iter()
                .map(|id| machine(format!("{top}/backotter/machines/{id}/repo")))
                .collect(),
            top,
            disk: format!("disk of {dev}"),
            label: Some("BKO".into()),
            fstype: Some("ext4".into()),
            serial: Some("WX12".into()),
            uuid: None,
            read_only: true,
        }
    }

    /// The same, the scan naming its file system's UUID.
    fn store_u(dev: &str, uuid: &str, ids: &[&str]) -> Store {
        Store {
            uuid: Some(uuid.into()),
            ..store(dev, ids)
        }
    }

    fn skip(dev: &str, uuid: Option<&str>, why: Option<&str>) -> Skipped {
        Skipped {
            device: dev.into(),
            uuid: uuid.map(Into::into),
            why: why.map(Into::into),
        }
    }

    /// What the machine's `real_path` gives: where LINKS has P lead, nothing
    /// for a link of udev's or a mapper name that isn't in it, and any other
    /// path itself.
    fn resolved(links: &[(&str, &str)], p: &Path) -> Option<PathBuf> {
        match links.iter().find(|(link, _)| p == Path::new(link)) {
            Some((_, to)) => Some(to.into()),
            None if p.starts_with(BY_UUID) || p.starts_with("/dev/mapper") => None,
            None => Some(p.into()),
        }
    }

    fn look(d: &Drive, stores: &[Store], skipped: &[Skipped], links: &[(&str, &str)]) -> Look {
        find(d, stores, skipped, &|p| resolved(links, p))
    }

    /// `Found` on the `store` or `store_u` on DEV, all of it.
    fn found(dev: &str, by_uuid: bool) -> Look {
        // autorewritten
        Look::Found(At {
            place: Place {
                url: format!("/run/bko-store/tty1{dev}/backotter/machines/{ID}/repo"),
                host: None,
                port: 0,
            },
            disk: format!("disk of {dev}"),
            device: dev.into(),
            by_uuid,
            read_only: true,
        })
    }

    fn not_on(disk: &str) -> Look {
        Look::NotOnIt { disk: disk.into() }
    }

    fn cant_read(disk: &str, why: Option<&str>) -> Look {
        Look::CantRead {
            disk: disk.into(),
            why: why.map(Into::into),
        }
    }

    fn copies(disks: &[&str]) -> Look {
        Look::Copies(disks.iter().map(|&d| d.into()).collect())
    }

    #[test]
    fn by_the_device_its_uuid_links_to() {
        // autorewritten
        let stores = [store("/dev/sda2", &[ID]), store("/dev/sdb1", &[OTHER, ID])];
        let d = drive();
        let sdb1 = [(LINK, "/dev/sdb1")];
        assert_eq!(look(&d, &stores, &[], &sdb1), found("/dev/sdb1", true));
        // The scan names a mapped device by its mapper name: the links of
        // both sides are resolved.
        let mapped = [store("/dev/mapper/backup", &[ID])];
        let links = [(LINK, "/dev/dm-3"), ("/dev/mapper/backup", "/dev/dm-3")];
        assert_eq!(
            look(&d, &mapped, &[], &links),
            found("/dev/mapper/backup", true)
        );
    }

    #[test]
    fn by_the_uuid_the_scan_names() {
        // autorewritten
        // In any letter case, whether udev has no link or one to another
        // member of the same btrfs.
        let d = drive();
        let stores = [
            store_u("/dev/sda2", "other", &[ID]),
            store_u("/dev/sdc2", &UUID.to_uppercase(), &[ID]),
        ];
        let sdc2 = found("/dev/sdc2", true);
        assert_eq!(look(&d, &stores, &[], &[]), sdc2);
        assert_eq!(look(&d, &stores, &[], &[(LINK, "/dev/sdc1")]), sdc2);
        // It beats the link: a store that names another isn't the drive's,
        // even on the device the link names and with its hints.
        assert_eq!(
            look(&d, &stores[..1], &[], &[(LINK, "/dev/sda2")]),
            not_on("/dev/sda2")
        );
    }

    #[test]
    fn a_mount_that_isnt_read_only_is_said() {
        let rw = Store {
            read_only: false,
            ..store("/dev/sdb1", &[ID])
        };
        for links in [&[(LINK, "/dev/sdb1")][..], &[]] {
            let got = look(&drive(), &[rw.clone()], &[], links);
            assert!(matches!(&got, Look::Found(at) if !at.read_only), "{got:?}");
        }
    }

    #[test]
    fn two_file_systems_with_its_uuid_are_never_chosen_between() {
        // autorewritten
        let d = drive();
        let whole = store_u("/dev/sdb1", UUID, &[ID]);
        let copy = store_u("/dev/sdc1", UUID, &[ID]);
        let empty = store_u("/dev/sdd1", UUID, &[OTHER]);
        let unread = [
            skip("/dev/sde1", Some(UUID), Some("a copy of /dev/sdb1's")),
            skip("/dev/sdf1", Some("other"), None),
            skip("/dev/sdg1", Some(UUID), None),
        ];
        // A dd copy beside it, wherever the link points.
        let two = [whole.clone(), copy];
        assert_eq!(
            look(&d, &two, &[], &[(LINK, "/dev/sdb1")]),
            copies(&["disk of /dev/sdb1", "disk of /dev/sdc1"])
        );
        // One the scan couldn't read may hold the newer backups.
        assert_eq!(
            look(&d, &two[..1], &unread[..1], &[(LINK, "/dev/sde1")]),
            copies(&["disk of /dev/sdb1", "/dev/sde1"])
        );
        // One it read that lacks the repository is no copy to unplug.
        let one = [empty, whole];
        assert_eq!(look(&d, &one, &[], &[]), found("/dev/sdb1", true));
        assert_eq!(
            look(&d, &one, &unread, &[]),
            copies(&["disk of /dev/sdb1", "/dev/sde1", "/dev/sdg1"])
        );
    }

    #[test]
    fn its_uuid_here_but_unreadable_says_why() {
        // autorewritten
        let d = drive();
        let why = Some("mount: wrong fs type");
        let skipped = [
            skip("/dev/sdz9", Some("other"), Some("x")),
            skip("/dev/sdb1", Some(UUID), why),
            skip("/dev/sdc1", Some(UUID), None),
        ];
        assert_eq!(look(&d, &[], &skipped, &[]), cant_read("/dev/sdb1", why));
        // The first one's reason, even when only a later one has any.
        let swapped = [skipped[2].clone(), skipped[1].clone()];
        assert_eq!(look(&d, &[], &swapped, &[]), cant_read("/dev/sdc1", None));
        // A copy that was read and lacks the repository changes nothing.
        let without = [store_u("/dev/sdd1", UUID, &[OTHER])];
        assert_eq!(
            look(&d, &without, &skipped, &[]),
            cant_read("/dev/sdb1", why)
        );
        // An older scan's entry names no UUID: by the link, else not at all.
        let old = [skip("/dev/sdb1", None, why)];
        assert_eq!(
            look(&d, &[], &old, &[(LINK, "/dev/sdb1")]),
            cant_read("/dev/sdb1", why)
        );
        assert_eq!(look(&d, &[], &old, &[]), Look::Missing);
    }

    #[test]
    fn its_uuid_here_without_the_repository_is_never_guessed_past() {
        // autorewritten
        let d = drive();
        let fitting = store("/dev/sda1", &[ID]);
        let by_link = [fitting.clone(), store("/dev/sdb1", &[OTHER])];
        assert_eq!(
            look(&d, &by_link, &[], &[(LINK, "/dev/sdb1")]),
            not_on("disk of /dev/sdb1")
        );
        // The first store with it is named, not the one the link does.
        let by_scan = [
            fitting.clone(),
            store_u("/dev/sdb1", UUID, &[OTHER]),
            store_u("/dev/sdc1", UUID, &[]),
        ];
        for links in [&[(LINK, "/dev/sdc1")][..], &[]] {
            assert_eq!(look(&d, &by_scan, &[], links), not_on("disk of /dev/sdb1"));
        }
        // Plugged in, but the scan listed nothing there: by its device.
        assert_eq!(
            look(&d, &[fitting], &[], &[(LINK, "/dev/sdd1")]),
            not_on("/dev/sdd1")
        );
    }

    #[test]
    fn its_luks_container_is_here() {
        // autorewritten
        let d = Drive {
            luks_uuid: Some(LUKS.into()),
            ..drive()
        };
        let locked = |unlocked| Look::Locked {
            device: "/dev/sdb1".into(),
            unlocked,
        };
        let container = (LUKS_LINK, "/dev/sdb1");
        let open = ("/dev/mapper/bko-sdb1", "/dev/dm-0");
        // Another drive that fits its hints is never guessed past it.
        let fitting = [store("/dev/sdc1", &[ID])];
        assert_eq!(look(&d, &[], &[], &[container]), locked(false));
        assert_eq!(look(&d, &fitting, &[], &[container]), locked(false));
        // Unlocked as the screen says, its file system still not there (on
        // an LV); under another name, that can't be told.
        assert_eq!(look(&d, &fitting, &[], &[container, open]), locked(true));
        let mine = ("/dev/mapper/mine", "/dev/dm-0");
        assert_eq!(look(&d, &[], &[], &[container, mine]), locked(false));
        // Its file system there: found, or said to lack the backups, as an
        // unencrypted one's.
        let links = [container, open, (LINK, "/dev/dm-0")];
        let unlocked = [store("/dev/mapper/bko-sdb1", &[ID])];
        assert_eq!(
            look(&d, &unlocked, &[], &links),
            found("/dev/mapper/bko-sdb1", true)
        );
        assert_eq!(look(&d, &[], &[], &links), not_on("/dev/dm-0"));
        // The container not here either: by its hints, else missing.
        assert_eq!(look(&d, &fitting, &[], &[]), found("/dev/sdc1", false));
        assert_eq!(look(&d, &[], &[], &[]), Look::Missing);
    }

    #[test]
    fn each_hint_it_has_must_match() {
        // autorewritten
        // The drive's label, serial and type, a store's, and whether they
        // fit.
        type Hints = [Option<&'static str>; 3];
        const ALL: Hints = [Some("BKO"), Some("WX12"), Some("ext4")];
        let cases: &[(Hints, Hints, bool)] = &[
            (ALL, ALL, true),
            // A label is taken as it is, a serial in any ASCII letter case.
            (ALL, [Some("bko"), Some("WX12"), Some("ext4")], false),
            (ALL, [Some("BKO"), Some("wx12"), Some("ext4")], true),
            ([None, Some("É"), None], [None, Some("é"), None], false),
            // Each alone decides, and one the store lacks doesn't fit.
            (ALL, [Some("BKO"), Some("OTHER"), Some("ext4")], false),
            (ALL, [None, Some("WX12"), Some("ext4")], false),
            (ALL, [Some("BKO"), None, Some("ext4")], false),
            // One the drive lacks is ignored.
            ([Some("BKO"), None, None], ALL, true),
            ([None, Some("WX12"), None], ALL, true),
            // The type counts when both name one, and is no hint alone.
            (ALL, [Some("BKO"), Some("WX12"), Some("xfs")], false),
            (ALL, [Some("BKO"), Some("WX12"), None], true),
            ([None, None, Some("ext4")], ALL, false),
            ([None, None, None], ALL, false),
            // An empty label is one: only a store's empty one fits it.
            ([Some(""), None, None], [Some(" "), None, None], true),
            ([Some(""), None, None], [None, None, None], false),
            // Compared cleaned, on both sides.
            (
                [Some("BKO  BACKUP "), Some(" wx12"), Some("ntfs3")],
                [Some("BKO BACKUP"), Some("WX12"), Some("ntfs")],
                true,
            ),
            (
                [Some("BKO BACKUP"), Some("WX12"), Some("vfat")],
                [Some("BKO\tBACKUP"), Some("WX12\n"), Some("msdos")],
                true,
            ),
        ];
        for &(drives, stores, fits) in cases {
            let [label, serial, fstype] = drives.map(|h| h.map(String::from));
            let d = Drive {
                label,
                serial,
                fstype,
                ..drive()
            };
            let [label, serial, fstype] = stores.map(|h| h.map(String::from));
            let st = Store {
                label,
                fstype,
                serial,
                ..store("/dev/sdb1", &[ID])
            };
            let want = if fits {
                found("/dev/sdb1", false)
            } else {
                Look::Missing
            };
            assert_eq!(look(&d, &[st], &[], &[]), want, "{drives:?} {stores:?}");
        }
    }

    #[test]
    fn a_guess_needs_one_drive_that_fits_and_holds_the_repository() {
        // autorewritten
        let d = drive();
        // One that names another UUID fits too: a reformatted drive.
        let stores = [
            store("/dev/sda1", &[OTHER]),
            store("/dev/sdb1", &[ID]),
            store_u("/dev/sdc1", "other", &[ID]),
        ];
        assert_eq!(look(&d, &stores, &[], &[]), Look::Several(2));
        assert_eq!(look(&d, &stores[..2], &[], &[]), found("/dev/sdb1", false));
        assert_eq!(look(&d, &stores[2..], &[], &[]), found("/dev/sdc1", false));
        assert_eq!(look(&d, &stores[..1], &[], &[]), Look::Missing);
        assert_eq!(look(&d, &[], &[], &[]), Look::Missing);
    }

    #[test]
    fn labels_and_serials_as_bko_store_cleans_them() {
        // autorewritten
        let l63 = "L".repeat(63);
        let e65 = "é".repeat(65);
        for (raw, want) in [
            ("", ""),
            (" \t ", ""),
            ("  WD \u{a0}\t Elements\n", "WD Elements"),
            // A control character is white space.
            ("\u{7}a\u{7}b\u{85}c", "a b c"),
            // Cut at 64 characters, not bytes, and not trimmed after.
            (e65.as_str(), &e65[..128]),
            (&format!("{l63} X"), &format!("{l63} ")),
            // Squeezed before the cut.
            (&format!("{}X", " ".repeat(70)), "X"),
        ] {
            assert_eq!(cleaned(raw), want, "{raw:?}");
        }
    }

    /// Here bko-store differs: it makes a space of it.
    #[test]
    fn a_zero_width_space_is_kept() {
        assert_eq!(cleaned("c\u{200b}d"), "c\u{200b}d");
    }

    #[test]
    fn a_file_system_type_by_one_name() {
        // autorewritten
        for (one, names) in [
            ("ntfs", &["ntfs", "ntfs3", " NTFS3\n"][..]),
            ("vfat", &["vfat", "msdos", "fat", "fat16", "FAT32"]),
            ("ext4", &["ext4", "Ext4 "]),
            // No other name of anything.
            ("exfat", &["exfat"]),
            ("fat12", &["fat12"]),
            ("ext3", &["ext3"]),
            ("", &[""]),
        ] {
            for name in names {
                assert_eq!(kind(name), one, "{name:?}");
            }
        }
    }

    #[test]
    fn the_repository_is_at_the_drives_path_from_the_top() {
        // autorewritten
        // Where a store on TOP that lists REPO has the repository, for a
        // drive that has it at PATH.
        let at = |top: &str, path: &str, repo: &str| {
            let d = Drive {
                path: path.into(),
                ..drive()
            };
            let st = Store {
                top: top.into(),
                machines: vec![machine(repo.into()), machine(repo.into())],
                ..store_u("/dev/sdb1", UUID, &[])
            };
            match look(&d, &[st], &[], &[]) {
                Look::Found(at) => Some(at.place.url),
                Look::NotOnIt { .. } => None,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(at("/m", "p/r", "/m/p/r"), Some("/m/p/r".into()));
        assert_eq!(at("/m//", "p/r", "/m/p/r"), Some("/m/p/r".into()));
        // Not at the path, or not written as the scan writes it.
        for repo in ["/m/p", "/m/p/r2", "/m/P/r", "/m//p/r", "/n/p/r", "p/r"] {
            assert_eq!(at("/m", "p/r", repo), None, "{repo}");
        }
        // No top to be under.
        assert_eq!(at("", "p/r", "/p/r"), None);
        assert_eq!(at("/", "p/r", "/p/r"), None);
        // Listed there, but no local path that can be opened (repo.rs's
        // `place`): that isn't one either.
        for top in ["/m m", "/m\u{7}", "m", "rest:https://nas.local"] {
            assert_eq!(at(top, "p/r", &format!("{top}/p/r")), None, "{top:?}");
        }
        let longest = "p".repeat(253);
        let full = format!("/m/{longest}");
        assert_eq!(at("/m", &longest, &full), Some(full.clone()));
        assert_eq!(at("/m", &format!("{longest}p"), &format!("{full}p")), None);
        // The address is `place`'s, which trims it.
        assert_eq!(at("/m", "p\u{a0}", "/m/p\u{a0}"), Some("/m/p".into()));
    }

    #[test]
    fn the_mapping_is_named_by_the_device() {
        for (device, name) in [
            ("/dev/sdb1", "bko-sdb1"),
            ("sdb1", "bko-sdb1"),
            ("/dev/sdb1/", "bko-"),
            ("", "bko-"),
        ] {
            assert_eq!(mapping(device), name, "{device:?}");
        }
    }

    #[test]
    fn links_are_resolved_only_where_they_decide() {
        // autorewritten
        let d = Drive {
            luks_uuid: Some(LUKS.into()),
            ..drive()
        };
        let stores = [
            store("/dev/sda1", &[]),
            store_u("/dev/sdb1", "other", &[]),
            store("/dev//sdc1", &[]),
        ];
        let skipped = [
            skip("/dev/sdd1", None, None),
            skip("/dev/sde1", Some(UUID), None),
        ];
        let asked = |stores: &[Store], skipped: &[Skipped], links: &[(&str, &str)]| {
            let paths = RefCell::new(Vec::new());
            find(&d, stores, skipped, &|p| {
                paths.borrow_mut().push(p.display().to_string());
                resolved(links, p)
            });
            paths.into_inner()
        };
        // With a link, each device that names no UUID and isn't what the
        // link names already.
        assert_eq!(
            asked(&stores, &skipped, &[(LINK, "/dev/sdc1")]),
            [LINK, "/dev/sda1", "/dev/sdd1"]
        );
        // Without one, none; the container's only when the file system
        // isn't here, and its mapping only when the container is.
        assert_eq!(asked(&stores, &skipped, &[]), [LINK]);
        assert_eq!(asked(&stores, &[], &[]), [LINK, LUKS_LINK]);
        assert_eq!(
            asked(&stores, &[], &[(LUKS_LINK, "/dev/sdf1")]),
            [LINK, LUKS_LINK, "/dev/mapper/bko-sdf1"]
        );
    }
}
