//! What a live read is checked by (docs/design/bko-backup.md, "Consistency
//! model", Run steps 6 and 10).  A file system's listing (names, sizes,
//! mtimes, ctimes), taken before the snapshots and again after the backup:
//! `live-unchanged` needs both the same.  And the marks of the package
//! managers' databases, which must not move while a root is read live.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The most entries a listing holds: a file system with more is never
/// `live-unchanged` (a boot file system has a few hundred).
pub const LISTING_MAX: usize = 100_000;

/// What is compared of one entry; the times are seconds and nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marks {
    /// The file type and permission bits.
    pub mode: u32,
    pub size: u64,
    pub mtime: (i64, i64),
    pub ctime: (i64, i64),
}

impl Marks {
    fn of(meta: &std::fs::Metadata) -> Self {
        Marks {
            mode: meta.mode(),
            size: meta.size(),
            mtime: (meta.mtime(), meta.mtime_nsec()),
            ctime: (meta.ctime(), meta.ctime_nsec()),
        }
    }
}

/// A file system's listing: each entry by its path under the root, which is
/// itself `.`.  Only that file system's: a mount point under it is left out
/// (what is mounted there is its own), a btrfs subvolume (its own device
/// number, but no mount) is in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: BTreeMap<String, Marks>,
}

/// ROOT's listing.  No link is followed and no other file system entered:
/// the mount points under ROOT in this thread's mount table are left out.
///
/// # Errors
///
/// The mount table, ROOT or a directory or entry under it can't be read, or
/// there are more than MAX entries.
pub fn list(root: &Path, max: usize) -> Result<Listing, String> {
    let table =
        std::fs::read("/proc/thread-self/mountinfo").map_err(|e| format!("mountinfo: {e}"))?;
    let mounts = mount_points(&table)
        .filter(|at| at.starts_with(root))
        .collect();
    list_in(root, max, &mounts)
}

/// The mount points in INFO (mountinfo), whatever their bytes.  The parser
/// takes text, so each byte goes through it as the character of its number.
fn mount_points(info: &[u8]) -> impl Iterator<Item = PathBuf> {
    let text: String = info.iter().copied().map(char::from).collect();
    bko_holt::mounts::parse_mountinfo(&text)
        .into_iter()
        .map(|mount| {
            let bytes = mount.target.chars().filter_map(|c| u8::try_from(c).ok());
            PathBuf::from(OsString::from_vec(bytes.collect()))
        })
}

/// `list`, with MOUNTS the mount points to leave out.  An entry on another
/// device that isn't one of them is a btrfs subvolume, part of the file
/// system: it is listed, and so is what is under it.
///
/// # Errors
///
/// As `list`, but for the mount table.
pub fn list_in(root: &Path, max: usize, mounts: &BTreeSet<PathBuf>) -> Result<Listing, String> {
    // autorewritten
    let top = std::fs::symlink_metadata(root).map_err(failed_at(root))?;
    if !top.is_dir() {
        return Err(format!("{} isn't a directory", root.display()));
    }
    let mut entries = BTreeMap::from([(".".to_string(), Marks::of(&top))]);
    // The directories still to read, each with what its entries' keys begin with.
    let mut todo = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = todo.pop() {
        for entry in std::fs::read_dir(&dir).map_err(failed_at(&dir))? {
            let entry = entry.map_err(failed_at(&dir))?;
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).map_err(failed_at(&path))?;
            if mounts.contains(&path) {
                continue;
            }
            if entries.len() >= max {
                return Err(format!(
                    "{} has more than {max} entries: not listed",
                    root.display()
                ));
            }
            let key = format!("{prefix}{}", utf8_or_quoted(entry.file_name()));
            if meta.is_dir() {
                todo.push((path, format!("{key}/")));
            }
            entries.insert(key, Marks::of(&meta));
        }
    }
    Ok(Listing { entries })
}

/// NAME as text.  One that isn't UTF-8 is quoted, each such byte as `\xNN`,
/// so that two names that differ only there stay apart.
fn utf8_or_quoted(name: OsString) -> String {
    name.into_string()
        .unwrap_or_else(|name| format!("{name:?}"))
}

/// An error's text, PATH before it.
fn failed_at(path: &Path) -> impl FnOnce(std::io::Error) -> String {
    move |e| format!("{}: {e}", path.display())
}

/// The package managers' databases (Run step 10: "a live-read root whose
/// package database moved fails the run"): each a file, or a folder whose own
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

/// The marks of each of PATHS under ROOT, and for a folder of each entry
/// directly in it: the path, and its `mode size mtime ctime`.  What isn't
/// there is left out, and so are a folder's entries that can't be read; no
/// link is followed.
pub fn package_marks(root: &Path, paths: &[String]) -> BTreeMap<String, String> {
    // autorewritten
    let mut marks = BTreeMap::new();
    for path in paths {
        // `join` would drop ROOT before an absolute path.
        let at = root.join(path.trim_start_matches('/'));
        let Ok(meta) = std::fs::symlink_metadata(&at) else {
            continue;
        };
        marks.insert(path.clone(), marks_line(&meta));
        if !meta.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            if let Ok(meta) = std::fs::symlink_metadata(entry.path()) {
                let name = entry.file_name();
                let key = format!("{path}/{}", name.to_string_lossy());
                marks.insert(key, marks_line(&meta));
            }
        }
    }
    marks
}

/// META's marks as `mode size mtime ctime`: the mode octal, the times in
/// seconds with nine decimals.
fn marks_line(meta: &std::fs::Metadata) -> String {
    // autorewritten
    let Marks {
        mode,
        size,
        mtime,
        ctime,
    } = Marks::of(meta);
    format!(
        "{mode:o} {size} {}.{:09} {}.{:09}",
        mtime.0, mtime.1, ctime.0, ctime.1
    )
}

/// The most differences said.
pub const SAID_MAX: usize = 10;

/// What changed from listing A to B, one line each (at most `SAID_MAX`, then
/// how many more).
pub fn changes(a: &Listing, b: &Listing) -> Vec<String> {
    differences(&a.entries, &b.entries)
}

/// What moved between two `package_marks`, said as `changes` does.
pub fn moved(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> Vec<String> {
    differences(a, b)
}

/// What went away or changed from A to B, then what was made, each part in the
/// order of the names; past `SAID_MAX` only their number.
fn differences<V: PartialEq>(a: &BTreeMap<String, V>, b: &BTreeMap<String, V>) -> Vec<String> {
    // autorewritten
    let gone_or_changed = a.iter().filter_map(|(name, was)| match b.get(name) {
        None => Some((name, "went away")),
        Some(is) if is != was => Some((name, "changed")),
        Some(_) => None,
    });
    let made = b
        .keys()
        .filter(|name| !a.contains_key(*name))
        .map(|name| (name, "was made"));
    let mut all = gone_or_changed.chain(made);
    let mut said: Vec<String> = all
        .by_ref()
        .take(SAID_MAX)
        .map(|(name, what)| format!("{name} {what}"))
        .collect();
    let more = all.count();
    if more > 0 {
        said.push(format!("and {more} more"));
    }
    said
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
