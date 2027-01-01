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
mod tests {
    use super::*;
    use bko_holt::testutil::TempDir;
    use std::fs::{create_dir, create_dir_all, symlink_metadata, write};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn set_mtime(at: &Path, time: SystemTime) {
        std::fs::File::open(at).unwrap().set_modified(time).unwrap();
    }

    fn set_mode(at: &Path, mode: u32) {
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn keys<V>(of: &BTreeMap<String, V>) -> String {
        of.keys().map(String::as_str).collect::<Vec<_>>().join(" ")
    }

    fn strings(of: &[&str]) -> Vec<String> {
        of.iter().map(ToString::to_string).collect()
    }

    fn path(bytes: &[u8]) -> PathBuf {
        PathBuf::from(OsString::from_vec(bytes.to_vec()))
    }

    /// Names that differ only in a byte that isn't UTF-8 stay apart: a
    /// mount point's and another folder's, and two files'.
    #[cfg(target_os = "linux")]
    #[test]
    fn names_that_arent_utf8() {
        // autorewritten
        let tmp = TempDir::new("bkob-latin1");
        let root = tmp.path();
        for dir in [&b"caf\xe9"[..], b"caf\xe8", b"a b"] {
            create_dir(root.join(path(dir))).unwrap();
        }
        let top = root.as_os_str().as_encoded_bytes();
        let line = |at: &[u8]| [b"36 1 0:9 / ", top, b"/", at, b" rw - ext4 /dev/b rw\n"].concat();
        let mounts = mount_points(&[line(b"caf\xe9"), line(b"a\\040b")].concat()).collect();
        let dirs = list_in(root, LISTING_MAX, &mounts).unwrap();
        assert_eq!(keys(&dirs.entries), r#""caf\xE8" ."#);
        // What is under such a folder too, and a name that is UTF-8.
        for file in [&b"\xe9"[..], b"\xe8", b"caf\xe8/x", b"\xc3\xa9"] {
            write(root.join(path(file)), file).unwrap();
        }
        let all = list_in(root, LISTING_MAX, &mounts).unwrap();
        let want = r#""\xE8" "\xE9" "caf\xE8" "caf\xE8"/x . é"#;
        assert_eq!(keys(&all.entries), want);
        // `package_marks` has U+FFFD for such a byte.
        write(root.join(path(b"a b/\xe9")), b"").unwrap();
        let marks = package_marks(root, &strings(&["a b"]));
        assert_eq!(keys(&marks), "a b a b/\u{fffd}");
    }

    /// A name that reads like another's quoted form shares its key, but
    /// both are met: the marks are those of the one met last, and the second
    /// is one too many for a full listing.
    #[cfg(target_os = "linux")]
    #[test]
    fn names_that_collide() {
        // autorewritten
        let tmp = TempDir::new("bkob-collide");
        let [raw, quoted] = [&b"\xe9"[..], br#""\xE9""#].map(|dir| tmp.path().join(path(dir)));
        let inside = BTreeSet::from([raw.join("one"), quoted.join("two")]);
        for dir in &inside {
            create_dir_all(dir).unwrap();
        }
        set_mode(&quoted, 0o700);
        assert!(list_in(tmp.path(), 3, &inside).is_ok());
        assert!(list_in(tmp.path(), 2, &inside).is_err());
        let all = list_in(tmp.path(), LISTING_MAX, &BTreeSet::new()).unwrap();
        assert_eq!(keys(&all.entries), r#""\xE9" "\xE9"/one "\xE9"/two ."#);
        let last = std::fs::read_dir(tmp.path()).unwrap().last();
        let last = last.unwrap().unwrap().metadata().unwrap();
        assert_eq!(all.entries[r#""\xE9""#], Marks::of(&last));
    }

    /// The second line is a bind mount's: its fourth field is a folder.
    #[test]
    fn mount_points_of_mountinfo() {
        let info = b"1 0 8:1 / / rw shared:1 master:2 - ext4 /dev/sda1 rw\n\
            2 1 0:5 /sub /a\\040b\\011c\\134d rw - tmpfs  rw\n\
            not a whole line\n\
            3 1 0:6 / /\xe9\xff\xc3\xa9 rw - xfs /dev/sdb rw\n";
        let want = [&b"/"[..], b"/a b\tc\\d", b"/\xe9\xff\xc3\xa9"].map(path);
        assert_eq!(mount_points(info).collect::<Vec<_>>(), want);
    }

    /// `list` leaves out this thread's mount points, deep ones too, also under
    /// a root that is one (/dev); in /sys/fs only root can read one of them.
    /// Another device not among MOUNTS is listed and entered, like a subvolume.
    #[cfg(target_os = "linux")]
    #[test]
    fn mounts_of_this_machine() {
        // autorewritten
        let info = std::fs::read("/proc/thread-self/mountinfo").unwrap();
        for root in ["/sys/fs", "/proc/sys", "/dev"] {
            // What was met: an error (no /sys, an entry gone) begins with it.
            let met: Vec<String> = match list(Path::new(root), LISTING_MAX) {
                Ok(all) => all.entries.keys().map(|k| format!("{root}/{k}")).collect(),
                Err(e) => vec![e.replace(": ", "/")],
            };
            assert!(!met.is_empty(), "{root}");
            for at in mount_points(&info).filter(|at| at != root && at.starts_with(root)) {
                assert!(!met.iter().any(|m| Path::new(m).starts_with(&at)), "{at:?}");
            }
        }
        // An automount alone is left be: reading it would mount.
        let is_misc = |line: &str| {
            line.contains(" /proc/sys/fs/binfmt_misc ") && line.contains(" - binfmt_misc ")
        };
        if String::from_utf8_lossy(&info).lines().any(is_misc) {
            let all = list_in(Path::new("/proc/sys/fs"), LISTING_MAX, &BTreeSet::new());
            assert!(all.unwrap().entries.contains_key("binfmt_misc/status"));
        }
    }

    #[test]
    fn marks() {
        // autorewritten
        let tmp = TempDir::new("bkob-marks");
        let file = tmp.path().join("f");
        // Over 4 GiB, all of it a hole, and from before 1970.
        let made = std::fs::File::create(&file);
        made.unwrap().set_len(0x1_0000_0003).unwrap();
        set_mtime(&file, UNIX_EPOCH - Duration::new(1, 999_993_000));
        set_mode(&file, 0o4750);
        let mut meta = symlink_metadata(&file).unwrap();
        // Until the ctime's nanoseconds, too, begin with a zero.
        while meta.ctime_nsec() >= 100_000_000 {
            std::thread::sleep(Duration::from_millis(5));
            set_mode(&file, 0o4750);
            meta = symlink_metadata(&file).unwrap();
        }
        let (secs, nanos) = (meta.ctime(), meta.ctime_nsec());
        let marks = Marks::of(&meta);
        assert_eq!((marks.mode, marks.size), (0o104_750, 0x1_0000_0003));
        assert_eq!((marks.mtime, marks.ctime), ((-2, 7000), (secs, nanos)));
        // The same as a package database's line.
        let line = &package_marks(tmp.path(), &strings(&["f"]))["f"];
        let want = format!("104750 4294967299 -2.000007000 {secs}.{nanos:09}");
        assert_eq!(*line, want);
    }

    #[test]
    fn listings() {
        // autorewritten
        let tmp = TempDir::new("bkob-listing");
        let root = tmp.path();
        create_dir_all(root.join("EFI/BOOT")).unwrap();
        create_dir(root.join("grub")).unwrap();
        write(root.join("EFI/BOOT/BOOTX64.EFI"), b"x").unwrap();
        write(root.join(".hidden"), b"").unwrap();
        symlink("EFI", root.join("link")).unwrap();
        symlink("nowhere", root.join("grub/BOOT")).unwrap();
        set_mtime(&root.join("EFI/BOOT"), UNIX_EPOCH);
        let first = list(root, LISTING_MAX).unwrap();
        let all = ". .hidden EFI EFI/BOOT EFI/BOOT/BOOTX64.EFI grub grub/BOOT link";
        assert_eq!(keys(&first.entries), all);
        for (key, marks) in &first.entries {
            let meta = symlink_metadata(root.join(key)).unwrap();
            assert_eq!(*marks, Marks::of(&meta), "{key}");
        }
        assert_eq!(list(root, LISTING_MAX).unwrap(), first);
        // A file rewritten in place, same size: its mtime.
        set_mtime(&root.join("EFI/BOOT/BOOTX64.EFI"), UNIX_EPOCH);
        let touched = list(root, LISTING_MAX).unwrap();
        assert_eq!(changes(&first, &touched), ["EFI/BOOT/BOOTX64.EFI changed"]);
        // A kernel installed: a new file, its folder's times.
        write(root.join("EFI/BOOT/new"), b"y").unwrap();
        let new = list(root, LISTING_MAX).unwrap();
        let said = changes(&touched, &new).join(", ");
        assert_eq!(said, "EFI/BOOT changed, EFI/BOOT/new was made");
        let said = changes(&new, &touched).join(", ");
        assert_eq!(said, "EFI/BOOT changed, EFI/BOOT/new went away");
        // A mount point under it is left out, a file's too, and doesn't count
        // (a subvolume would be in); the root is listed, one itself.
        let mounts = BTreeSet::from(["", "EFI/BOOT", "link"].map(|at| root.join(at)));
        let rest = list_in(root, 5, &mounts).unwrap();
        assert_eq!(keys(&rest.entries), ". .hidden EFI grub grub/BOOT");
        let rest = list_in(&root.join("EFI"), 1, &mounts).unwrap();
        assert_eq!(keys(&rest.entries), ".");
        // Too many entries: not listed.
        let many = |max| format!("{} has more than {max} entries: not listed", root.display());
        assert_eq!(list(root, 9).unwrap(), new);
        assert_eq!(list(root, 8).unwrap_err(), many(8));
        assert_eq!(list(root, 0).unwrap_err(), many(0));
    }

    #[test]
    fn what_cant_be_listed() {
        // autorewritten
        let tmp = TempDir::new("bkob-unlisted");
        let root = tmp.path();
        let text = |at: &Path, e: std::io::Error| format!("{}: {e}", at.display());
        let none = root.join("none");
        let want = text(&none, symlink_metadata(&none).unwrap_err());
        assert_eq!(list(&none, 10).unwrap_err(), want);
        write(root.join("file"), b"").unwrap();
        symlink(".", root.join("link")).unwrap();
        for at in [root.join("file"), root.join("link")] {
            let want = format!("{} isn't a directory", at.display());
            assert_eq!(list(&at, 10).unwrap_err(), want);
        }
        // What only root can read, or look at: a mount point is looked at too.
        let (shut, inside) = (root.join("shut"), root.join("shut/f"));
        create_dir(&shut).unwrap();
        write(&inside, b"").unwrap();
        let mounts = BTreeSet::from([inside.clone()]);
        for mode in [0o000, 0o444] {
            set_mode(&shut, mode);
            let read = std::fs::read_dir(&shut).map_err(|e| text(&shut, e));
            let want = read.and_then(|_| symlink_metadata(&inside).map_err(|e| text(&inside, e)));
            let got = list_in(root, 10, &mounts);
            let marks = package_marks(root, &strings(&["shut"]));
            set_mode(&shut, 0o755);
            assert_eq!(marks.len(), 1 + usize::from(want.is_ok()));
            assert_eq!(got.map(drop), want.map(drop));
        }
    }

    /// Marks that differ from those of 0 in their Nth field only.
    fn marks_no(n: usize) -> Marks {
        let field = |i| i64::from(i != n);
        Marks {
            mode: u32::from(n != 1),
            size: u64::from(n != 2),
            mtime: (field(3), field(4)),
            ctime: (field(5), field(6)),
        }
    }

    /// NAMES, each with the mark of its number.
    fn named<V>(names: &[(&str, usize)], mark: impl Fn(usize) -> V) -> BTreeMap<String, V> {
        let marked = names.iter().map(|(name, n)| (name.to_string(), mark(*n)));
        marked.collect()
    }

    /// `changes` and `moved` of the same names, each with its `marks_no`.
    fn said(a: &[(&str, usize)], b: &[(&str, usize)]) -> String {
        let [old, new] = [a, b].map(|names| Listing {
            entries: named(names, marks_no),
        });
        let [a, b] = [a, b].map(|names| named(names, |n| n.to_string()));
        let said = changes(&old, &new);
        assert_eq!(moved(&a, &b), said);
        said.join(", ")
    }

    /// By name, what was made last, and at most ten.
    #[test]
    fn differences_said() {
        // autorewritten
        for n in 1..=6 {
            assert_eq!(said(&[("f", 0)], &[("f", n)]), "f changed");
        }
        let a = [("b", 1), ("c", 1), ("d", 1), ("e", 1)];
        let b = [("a", 1), ("c", 2), ("d", 1), ("f", 1)];
        let want = "b went away, c changed, e went away, a was made, f was made";
        assert_eq!(said(&a, &b), want);
        assert_eq!(said(&a, &a), "");
        let new = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "91"].map(|k| (k, 1));
        let ten = "0 was made, 1 was made, 2 was made, 3 was made, 4 was made, \
            5 was made, 6 was made, 7 was made, 8 was made, 9 was made";
        assert_eq!(said(&[], &new[..10]), ten);
        assert_eq!(said(&[], &new), format!("{ten}, and 1 more"));
        let gone = ten.replace("was made", "went away");
        assert_eq!(said(&new, &a), format!("{gone}, and 5 more"));
        assert_eq!((SAID_MAX, LISTING_MAX), (10, 100_000));
    }

    #[test]
    fn package_databases() {
        // autorewritten
        let tmp = TempDir::new("bkob-pkgdb");
        let root = tmp.path();
        let paths = strings(PACKAGE_DBS);
        assert!(package_marks(root, &paths).is_empty());
        let dirs = "lib/apk/db usr/lib/sysimage/rpm var/cache/edb var/db/xbps var/lib/dpkg \
            var/lib/rpm var/lib/eopkg/info var/lib/pacman/local/a-1/in var/lib/pkgtools/packages";
        for dir in dirs.split(' ') {
            create_dir_all(root.join(dir)).unwrap();
        }
        for file in "lib/apk/db/installed var/cache/edb/counter var/lib/dpkg/status".split(' ') {
            write(root.join(file), b"Package: a\n").unwrap();
        }
        let old = package_marks(root, &paths);
        let want = "/lib/apk/db/installed /usr/lib/sysimage/rpm /var/cache/edb/counter \
            /var/db/xbps /var/lib/dpkg/status /var/lib/eopkg/info /var/lib/pacman/local \
            /var/lib/pacman/local/a-1 /var/lib/pkgtools/packages /var/lib/rpm";
        assert_eq!(keys(&old), want);
        assert!(moved(&old, &package_marks(root, &paths)).is_empty());
        // An upgrade: the status file rewritten, a package folder replaced.
        let status = root.join("var/lib/dpkg/status");
        write(status, b"Package: a\nVersion: 2\n").unwrap();
        let local = root.join("var/lib/pacman/local");
        std::fs::rename(local.join("a-1"), local.join("a-2")).unwrap();
        set_mtime(&local, UNIX_EPOCH);
        let want = "/var/lib/dpkg/status changed, /var/lib/pacman/local changed, \
            /var/lib/pacman/local/a-1 went away, /var/lib/pacman/local/a-2 was made";
        let new = package_marks(root, &paths);
        assert_eq!(moved(&old, &new).join(", "), want);
    }

    /// The keys are PATHS as given; no link is followed, a path's or an
    /// entry's, but one with a slash after it is the folder it points to.
    #[test]
    fn package_paths() {
        // autorewritten
        let tmp = TempDir::new("bkob-pkgpath");
        let root = tmp.path();
        create_dir_all(root.join("db/sub")).unwrap();
        symlink("sub", root.join("db/ln")).unwrap();
        symlink("db", root.join("link")).unwrap();
        let marks = package_marks(root, &strings(&["//db", "none", "link", "db", "link/"]));
        let want = "//db //db/ln //db/sub db db/ln db/sub link link/ link//ln link//sub";
        assert_eq!(keys(&marks), want);
        for key in ["link", "db/ln"] {
            let meta = symlink_metadata(root.join(key)).unwrap();
            let want = format!("{:o} {} ", meta.mode(), meta.size());
            assert!(marks[key].starts_with(&want), "{key}: {}", marks[key]);
        }
    }
}
