//! What a live read is checked by (docs/design/bko-backup.md, "Consistency
//! model", Run steps 6 and 10): a file system's listing (names, sizes,
//! mtimes, ctimes) before the snapshots and after the backup, the same
//! both times for `live-unchanged`; and the package managers' databases,
//! which must not move while a root is read live.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The most entries a listing holds: a file system with more is never
/// `live-unchanged` (a boot file system has a few hundred).
pub const LISTING_MAX: usize = 100_000;
/// The most differences said.
pub const SAID_MAX: usize = 10;

/// One entry's marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marks {
    /// The file type and permission bits.
    pub mode: u32,
    pub size: u64,
    pub mtime: (i64, i64),
    pub ctime: (i64, i64),
}

impl Marks {
    fn of(m: &std::fs::Metadata) -> Self {
        Marks {
            mode: m.mode(),
            size: m.size(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
        }
    }
}

/// A file system's listing: each entry by its path under its root (`.`
/// the root itself), that file system's only: a mount point under it is
/// left out (what is mounted there is its own), a btrfs subvolume under it
/// (its own device number, no mount) is in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: BTreeMap<String, Marks>,
}

/// ROOT's listing, no link followed and no other file system entered (the
/// mount points under it in this namespace's mount table left out).
///
/// # Errors
///
/// ROOT or a directory under it can't be read, the mount table can't, or
/// it has more than MAX entries.
pub fn list(root: &Path, max: usize) -> Result<Listing, String> {
    let t = std::fs::read("/proc/thread-self/mountinfo").map_err(|e| format!("mountinfo: {e}"))?;
    let mounts: BTreeSet<PathBuf> = mount_points(&t)
        .filter(|p| p.starts_with(root) && p != root)
        .collect();
    list_in(root, max, &mounts)
}

/// The mount points in INFO (mountinfo), whatever their bytes: each byte
/// goes through the parser as the character of its number.
fn mount_points(info: &[u8]) -> impl Iterator<Item = PathBuf> {
    let text: String = info.iter().map(|b| char::from(*b)).collect();
    bko_holt::mounts::parse_mountinfo(&text)
        .into_iter()
        .map(|m| {
            let bytes = m.target.chars().filter_map(|c| u8::try_from(c).ok());
            PathBuf::from(OsString::from_vec(bytes.collect()))
        })
}

/// `list`, MOUNTS the mount points to leave out.  An entry on another
/// device that isn't one is a btrfs subvolume (each has its own device
/// number), part of the file system: listed, and what is under it.
///
/// # Errors
///
/// As `list`.
pub fn list_in(root: &Path, max: usize, mounts: &BTreeSet<PathBuf>) -> Result<Listing, String> {
    let top = std::fs::symlink_metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if !top.is_dir() {
        return Err(format!("{} isn't a directory", root.display()));
    }
    let mut out = Listing::default();
    out.entries.insert(".".into(), Marks::of(&top));
    let mut todo = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = todo.pop() {
        let read = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for ent in read {
            let ent = ent.map_err(|e| format!("{}: {e}", dir.display()))?;
            // One that isn't UTF-8 quoted, each such byte as `\xNN`.
            let name = ent
                .file_name()
                .into_string()
                .unwrap_or_else(|n| format!("{n:?}"));
            let path = ent.path();
            let meta =
                std::fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if mounts.contains(&path) {
                continue;
            }
            let key = format!("{rel}{name}");
            if out.entries.len() >= max {
                return Err(format!(
                    "{} has more than {max} entries: not listed",
                    root.display()
                ));
            }
            out.entries.insert(key.clone(), Marks::of(&meta));
            if meta.is_dir() {
                todo.push((path, format!("{key}/")));
            }
        }
    }
    Ok(out)
}

/// What changed from A to B, one line each (at most `SAID_MAX`, then how
/// many more).
pub fn changes(a: &Listing, b: &Listing) -> Vec<String> {
    let mut out = Vec::new();
    for (k, m) in &a.entries {
        match b.entries.get(k) {
            None => out.push(format!("{k} went away")),
            Some(n) if n != m => out.push(format!("{k} changed")),
            Some(_) => {}
        }
    }
    for k in b.entries.keys() {
        if !a.entries.contains_key(k) {
            out.push(format!("{k} was made"));
        }
    }
    cap(out)
}

fn cap(mut out: Vec<String>) -> Vec<String> {
    if out.len() > SAID_MAX {
        let more = out.len() - SAID_MAX;
        out.truncate(SAID_MAX);
        out.push(format!("and {more} more"));
    }
    out
}

/// The package managers' databases (Run step 10: "a live-read root whose
/// package database moved fails the run"): a file, or a folder whose own
/// entries are marked too.  dpkg, rpm (both places), pacman, apk, xbps,
/// Portage (its merge counter), eopkg, Slackware's pkgtools.
pub const PACKAGE_DBS: &[&str] = &[
    "/var/lib/dpkg/status",
    "/var/lib/rpm",
    "/usr/lib/sysimage/rpm",
    "/var/lib/pacman/local",
    "/lib/apk/db/installed",
    "/var/db/xbps",
    "/var/cache/edb/counter",
    "/var/lib/eopkg/info",
    "/var/lib/pkgtools/packages",
];

/// The marks of each of PATHS under ROOT (a path's own, and for a folder
/// each entry directly in it): `path` and `mode size mtime ctime`.  What
/// isn't there is left out; no link is followed.
pub fn package_marks(root: &Path, paths: &[String]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let show = |m: &std::fs::Metadata| {
        let k = Marks::of(m);
        format!(
            "{:o} {} {}.{:09} {}.{:09}",
            k.mode, k.size, k.mtime.0, k.mtime.1, k.ctime.0, k.ctime.1
        )
    };
    for p in paths {
        let at = root.join(p.trim_start_matches('/'));
        let Ok(m) = std::fs::symlink_metadata(&at) else {
            continue;
        };
        out.insert(p.clone(), show(&m));
        if m.is_dir() {
            for e in std::fs::read_dir(&at).into_iter().flatten().flatten() {
                if let Ok(n) = std::fs::symlink_metadata(e.path()) {
                    out.insert(format!("{p}/{}", e.file_name().to_string_lossy()), show(&n));
                }
            }
        }
    }
    out
}

/// What moved between two `package_marks`.
pub fn moved(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in a {
        match b.get(k) {
            None => out.push(format!("{k} went away")),
            Some(w) if w != v => out.push(format!("{k} changed")),
            Some(_) => {}
        }
    }
    for k in b.keys() {
        if !a.contains_key(k) {
            out.push(format!("{k} was made"));
        }
    }
    cap(out)
}

#[cfg(test)]
#[allow(clippy::many_single_char_names, reason = "short-lived test values")]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn set_mtime(p: &Path, secs: u64) {
        let f = std::fs::File::open(p).unwrap();
        f.set_times(
            std::fs::FileTimes::new()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
        )
        .unwrap();
    }

    /// Names that differ only in a byte that isn't UTF-8 stay apart: a
    /// mount point's and another folder's, and two files'.
    #[cfg(target_os = "linux")]
    #[test]
    fn names_that_arent_utf8() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let t = bko_holt::testutil::TempDir::new("bkob-latin1");
        let r = t.path();
        for d in [&b"caf\xe9"[..], b"caf\xe8", b"a b"] {
            std::fs::create_dir(r.join(OsStr::from_bytes(d))).unwrap();
        }
        let line = |at: &[u8]| {
            let r = r.as_os_str().as_bytes();
            [b"36 1 0:9 / ", r, b"/", at, b" rw - ext4 /dev/sdb1 rw\n"].concat()
        };
        let info = [line(b"caf\xe9"), line(b"a\\040b")].concat();
        let mounts: BTreeSet<PathBuf> = mount_points(&info).collect();
        let a = list_in(r, LISTING_MAX, &mounts).unwrap();
        assert_eq!(a.entries.len(), 2, "{:?}", a.entries.keys());
        for f in [&b"\xe9"[..], b"\xe8"] {
            std::fs::write(r.join(OsStr::from_bytes(f)), f).unwrap();
        }
        let b = list_in(r, LISTING_MAX, &mounts).unwrap();
        assert_eq!(b.entries.len(), 4, "{:?}", b.entries.keys());
    }

    #[test]
    fn listings() {
        let t = bko_holt::testutil::TempDir::new("bkob-listing");
        let r = t.path();
        std::fs::create_dir_all(r.join("EFI/BOOT")).unwrap();
        std::fs::write(r.join("EFI/BOOT/BOOTX64.EFI"), b"x").unwrap();
        std::os::unix::fs::symlink("EFI", r.join("link")).unwrap();
        let a = list(r, LISTING_MAX).unwrap();
        assert_eq!(
            a.entries.keys().collect::<Vec<_>>(),
            [".", "EFI", "EFI/BOOT", "EFI/BOOT/BOOTX64.EFI", "link"]
        );
        assert_eq!(list(r, LISTING_MAX).unwrap(), a);
        assert!(changes(&a, &a).is_empty());
        // A kernel installed: a new file, its folder's times.
        std::fs::write(r.join("EFI/BOOT/new"), b"y").unwrap();
        let b = list(r, LISTING_MAX).unwrap();
        let c = changes(&a, &b);
        assert!(c.contains(&"EFI/BOOT changed".to_string()), "{c:?}");
        assert!(c.contains(&"EFI/BOOT/new was made".to_string()), "{c:?}");
        // A file rewritten in place, same size: its mtime.
        let f = r.join("EFI/BOOT/BOOTX64.EFI");
        set_mtime(&f, 1_000_000);
        let c2 = list(r, LISTING_MAX).unwrap();
        assert!(changes(&b, &c2).contains(&"EFI/BOOT/BOOTX64.EFI changed".to_string()));
        std::fs::remove_file(r.join("EFI/BOOT/new")).unwrap();
        let d = list(r, LISTING_MAX).unwrap();
        assert!(changes(&c2, &d).contains(&"EFI/BOOT/new went away".to_string()));
        // A mount point under it is left out (a subvolume, on its own
        // device but no mount point, would be in).
        let mut m = BTreeSet::new();
        m.insert(r.join("EFI/BOOT"));
        let x = list_in(r, LISTING_MAX, &m).unwrap();
        assert_eq!(x.entries.keys().collect::<Vec<_>>(), [".", "EFI", "link"]);
        // Too many entries: not listed.
        assert!(list(r, 2).unwrap_err().contains("more than 2"));
        assert!(list(&r.join("link"), 10).is_err());
        // Many differences: capped.
        for i in 0..15 {
            std::fs::write(r.join(format!("f{i}")), b"").unwrap();
        }
        let e = list(r, LISTING_MAX).unwrap();
        let c = changes(&d, &e);
        assert_eq!(c.len(), SAID_MAX + 1);
        assert!(c[SAID_MAX].starts_with("and "), "{c:?}");
    }

    #[test]
    fn package_databases() {
        let t = bko_holt::testutil::TempDir::new("bkob-pkgdb");
        let r = t.path();
        std::fs::create_dir_all(r.join("var/lib/dpkg")).unwrap();
        std::fs::write(r.join("var/lib/dpkg/status"), b"Package: a\n").unwrap();
        std::fs::create_dir_all(r.join("var/lib/pacman/local/a-1")).unwrap();
        let paths: Vec<String> = PACKAGE_DBS.iter().map(|s| (*s).to_string()).collect();
        let a = package_marks(r, &paths);
        assert_eq!(
            a.keys().collect::<Vec<_>>(),
            [
                "/var/lib/dpkg/status",
                "/var/lib/pacman/local",
                "/var/lib/pacman/local/a-1"
            ]
        );
        assert!(moved(&a, &package_marks(r, &paths)).is_empty());
        // An upgrade: the status file rewritten, a package folder replaced.
        std::fs::write(r.join("var/lib/dpkg/status"), b"Package: a\nVersion: 2\n").unwrap();
        std::fs::remove_dir(r.join("var/lib/pacman/local/a-1")).unwrap();
        std::fs::create_dir(r.join("var/lib/pacman/local/a-2")).unwrap();
        let m = moved(&a, &package_marks(r, &paths));
        assert!(
            m.contains(&"/var/lib/dpkg/status changed".to_string()),
            "{m:?}"
        );
        assert!(
            m.contains(&"/var/lib/pacman/local/a-1 went away".to_string()),
            "{m:?}"
        );
        assert!(
            m.contains(&"/var/lib/pacman/local/a-2 was made".to_string()),
            "{m:?}"
        );
    }
}
