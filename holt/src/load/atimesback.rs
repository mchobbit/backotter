//! `bko-holt atimes-back` (not in the usage: run by load's boot stage, last
//! but for the read-only flags: commands.rs `atimes_cmd_in`'s "restore"
//! form).  The restore stage lists every path's atime under the target
//! (`RUN_DIR/atimes.before.gz`, GNU find's `%A@\t%p\0`, sorted, then
//! gzipped); the boot stage's reads (the initramfs, the loader's config, and
//! the listing's own readdir, which relatime turns into a new atime on
//! every directory the restore left with an old one) move some of them; the
//! boot stage lists them again (into a pipe, never a file), and `comm -z
//! -23` of the two gives the "before" record of each path whose atime
//! moved, or that is gone.
//! This reads those NUL-ended records on stdin and puts each atime back,
//! one system call a path where a `touch` a path took a fork and an exec
//! (minutes on a big tree: ~28,000 paths on ubuntu26-uefi).
//!
//! For each record, `ATIME<TAB>PATH`:
//!   - nothing at PATH (lstat fails): skipped, as the shell's `[ -L ] ||
//!     [ -e ] || continue` did; the boot stage removed or replaced it;
//!   - else its atime is set with utimensat(2), `AT_SYMLINK_NOFOLLOW` (a
//!     symlink's own atime, never its target's: `touch -a -h`), the mtime
//!     `UTIME_OMIT`; the ctime moves, as touch's did;
//!   - on EPERM, a regular file or directory that is immutable or
//!     append-only (`FS_IMMUTABLE_FL`, `FS_APPEND_FL`; Linux refuses either
//!     a set time) has those flags taken off, its atime set, and its flags
//!     put back as they were, word for word (the shell's `chattr -i; touch;
//!     chattr +i`, which left an append-only one's atime moved).
//!
//! ATIME is `%A@` as GNU find prints it: the `timespec`'s seconds, signed,
//! a dot, then its nanoseconds in nine digits and a tenth that is always 0
//! (find 4.10: `-1.5` s, before 1970, is `-2.5000000000`, -2 s and 0.5e9
//! ns).  It is read as those two integers, exactly: no float, and a
//! fraction past nine digits is dropped.  `touch -d @-2.5000000000` read it
//! as a number, -2.5 s, a second early for any atime before 1970 with a
//! fraction; this puts back what find listed.
//!
//! Anything else that fails (a record that isn't one, a file system that
//! keeps no atimes as set) is counted, not fatal, as the loop's `2>/dev/null`
//! made it: one line at the end, `atimes-back: N put back (I immutable or
//! append-only for the moment), G gone (skipped), F failed`, and the
//! first failures each on stderr as a warning.  Exit status 0, 2 for any
//! argument, 1 when stdin can't be read.  Linux on a 64-bit architecture
//! (holt's `x86_64` and `aarch64` builds); elsewhere every set fails.

use super::unflag::{Flags, Kernel, RESTRICTING, letters, show};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// An atime as find's `%A@` gives it: a `timespec`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Atime {
    pub sec: i64,
    pub nsec: u32,
}

/// `%A@`'s text: `[-]DIGITS[.DIGITS]`, the seconds as they are and the
/// fraction's first nine digits as nanoseconds (fewer padded with zeros).
pub fn parse_time(s: &[u8]) -> Option<Atime> {
    let (int, frac) = match s.iter().position(|&b| b == b'.') {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    };
    let (neg, digits) = match int.split_first() {
        Some((b'-', rest)) => (true, rest),
        _ => (false, int),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut sec: i64 = 0;
    for &d in digits {
        sec = sec.checked_mul(10)?.checked_add(i64::from(d - b'0'))?;
    }
    if neg {
        sec = -sec;
    }
    let mut nsec: u32 = 0;
    if let Some(f) = frac {
        if f.is_empty() || !f.iter().all(u8::is_ascii_digit) {
            return None;
        }
        for i in 0..9 {
            nsec = nsec * 10 + f.get(i).map_or(0, |&d| u32::from(d - b'0'));
        }
    }
    Some(Atime { sec, nsec })
}

/// One `comm` record, `ATIME<TAB>PATH` (its NUL taken off): the atime and
/// the path, split at the first tab (PATH may hold more, and newlines).
pub fn parse_record(r: &[u8]) -> Option<(Atime, &Path)> {
    let tab = r.iter().position(|&b| b == b'\t')?;
    let path = &r[tab + 1..];
    if path.is_empty() {
        return None;
    }
    Some((parse_time(&r[..tab])?, Path::new(OsStr::from_bytes(path))))
}

/// What lstat says is at a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Symlink,
    /// A regular file or a directory: what can have inode flags.
    FileOrDir,
    /// A device, FIFO or socket.
    Special,
}

/// The calls a record takes, by path.
pub trait Sys {
    /// None when nothing is at P (lstat fails); a symlink isn't followed.
    fn kind(&mut self, p: &Path) -> Option<Kind>;
    /// P's atime set to T, P itself if it's a symlink, the mtime left.
    fn set_atime(&mut self, p: &Path, t: Atime) -> io::Result<()>;
    /// The inode flags of the regular file or directory at P; None where
    /// its file system keeps none.
    fn flags(&mut self, p: &Path) -> io::Result<Option<u32>>;
    /// Sets them to FLAGS.
    fn set_flags(&mut self, p: &Path, flags: u32) -> io::Result<()>;
}

/// What the records came to.
#[derive(Debug, Default)]
pub struct Tally {
    /// Atimes put back.
    pub back: u64,
    /// Of those, the immutable or append-only ones.
    pub unflagged: u64,
    /// Paths no longer there.
    pub gone: u64,
    /// Each failure, as said.
    pub failed: Vec<String>,
}

/// Linux's EPERM.
const EPERM: i32 = 1;

/// One record (its NUL taken off) through SYS into T.
pub fn one(rec: &[u8], sys: &mut impl Sys, t: &mut Tally) {
    let Some((at, p)) = parse_record(rec) else {
        t.failed
            .push(format!("not a record of find's %A@\\t%p: {}", show(rec)));
        return;
    };
    let Some(kind) = sys.kind(p) else {
        t.gone += 1;
        return;
    };
    let err = match sys.set_atime(p, at) {
        Ok(()) => {
            t.back += 1;
            return;
        }
        Err(e) => e,
    };
    let name = show(p.as_os_str().as_bytes());
    if err.raw_os_error() != Some(EPERM) || kind != Kind::FileOrDir {
        t.failed.push(format!("{name}: {err}"));
        return;
    }
    let fl = match sys.flags(p) {
        Ok(Some(fl)) if fl & RESTRICTING != 0 => fl,
        // Not immutable or append-only: the EPERM stands.
        Ok(_) => {
            t.failed.push(format!("{name}: {err}"));
            return;
        }
        Err(e) => {
            t.failed
                .push(format!("{name}: {err} (and its flags not read: {e})"));
            return;
        }
    };
    if let Err(e) = sys.set_flags(p, fl & !RESTRICTING) {
        t.failed.push(format!(
            "{name}: {err} (it is {}, and that wasn't taken off: {e})",
            letters(fl)
        ));
        return;
    }
    let set = sys.set_atime(p, at);
    let back = sys.set_flags(p, fl);
    match (set, back) {
        (Ok(()), Ok(())) => {
            t.back += 1;
            t.unflagged += 1;
        }
        (set, back) => {
            if let Err(e) = set {
                t.failed
                    .push(format!("{name}: {e} (with its {} taken off)", letters(fl)));
            }
            if let Err(e) = back {
                t.failed.push(format!(
                    "{name}: its flags ({}) NOT put back after its atime: {e}",
                    letters(fl)
                ));
            }
        }
    }
}

/// The kernel's calls: lstat, utimensat, and the inode flags' ioctls on
/// the path opened (only once lstat says it's a regular file or
/// directory, and only if what was opened is still one).
pub struct Real;

impl Real {
    fn open(p: &Path) -> io::Result<File> {
        let f = File::open(p)?;
        let ft = f.metadata()?.file_type();
        if ft.is_file() || ft.is_dir() {
            Ok(f)
        } else {
            Err(io::Error::other("changed while it was put back"))
        }
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod sys {
    use std::os::raw::{c_char, c_int, c_long};

    /// `struct timespec` on 64-bit Linux, glibc's and musl's: `time_t` and
    /// the nanoseconds both a long.
    #[repr(C)]
    pub(super) struct Timespec {
        pub(super) tv_sec: i64,
        pub(super) tv_nsec: c_long,
    }

    pub(super) const AT_FDCWD: c_int = -100;
    pub(super) const AT_SYMLINK_NOFOLLOW: c_int = 0x100;
    pub(super) const UTIME_OMIT: c_long = (1 << 30) - 2;

    // SAFETY: utimensat(2)'s prototype in every Linux libc; on a 64-bit
    // architecture its timespec is Timespec's layout.
    unsafe extern "C" {
        pub(super) fn utimensat(
            dirfd: c_int,
            path: *const c_char,
            times: *const Timespec,
            flags: c_int,
        ) -> c_int;
    }
}

impl Sys for Real {
    fn kind(&mut self, p: &Path) -> Option<Kind> {
        let ft = std::fs::symlink_metadata(p).ok()?.file_type();
        Some(if ft.is_symlink() {
            Kind::Symlink
        } else if ft.is_file() || ft.is_dir() {
            Kind::FileOrDir
        } else {
            Kind::Special
        })
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn set_atime(&mut self, p: &Path, t: Atime) -> io::Result<()> {
        let c = std::ffi::CString::new(p.as_os_str().as_bytes())
            .map_err(|_| io::Error::from_raw_os_error(22))?;
        let times = [
            sys::Timespec {
                tv_sec: t.sec,
                tv_nsec: std::os::raw::c_long::from(t.nsec),
            },
            sys::Timespec {
                tv_sec: 0,
                tv_nsec: sys::UTIME_OMIT,
            },
        ];
        // SAFETY: c is a NUL-ended path and times two timespecs, both
        // living for the call, which only reads them.
        let rc = unsafe {
            sys::utimensat(
                sys::AT_FDCWD,
                c.as_ptr(),
                times.as_ptr(),
                sys::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
    fn set_atime(&mut self, _p: &Path, _t: Atime) -> io::Result<()> {
        Err(io::Error::other(
            "atimes are put back only on Linux, on a 64-bit architecture",
        ))
    }

    fn flags(&mut self, p: &Path) -> io::Result<Option<u32>> {
        Kernel.get(&Self::open(p)?)
    }

    fn set_flags(&mut self, p: &Path, flags: u32) -> io::Result<()> {
        Kernel.set(&Self::open(p)?, flags)
    }
}

/// The failures shown one by one; the rest are only counted.
const SHOWN: usize = 20;

/// Every NUL-ended record of IN through SYS.
pub fn put_back(input: impl BufRead, sys: &mut impl Sys) -> io::Result<Tally> {
    let mut t = Tally::default();
    for rec in input.split(0) {
        let rec = rec?;
        if !rec.is_empty() {
            one(&rec, sys, &mut t);
        }
    }
    Ok(t)
}

/// `bko-holt atimes-back` (the records on stdin).
pub fn main(args: &[String]) -> u8 {
    if !args.is_empty() {
        eprintln!(
            "usage: ... | bko-holt atimes-back  (comm -z -23's records of find -printf '%A@\\t%p\\0', on stdin)"
        );
        return 2;
    }
    let t = match put_back(io::stdin().lock(), &mut Real) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("bko-holt atimes-back: stdin: {e}");
            return 1;
        }
    };
    for f in t.failed.iter().take(SHOWN) {
        eprintln!("warning: bko-holt atimes-back: {f}");
    }
    if t.failed.len() > SHOWN {
        eprintln!(
            "warning: bko-holt atimes-back: {} more not put back",
            t.failed.len() - SHOWN
        );
    }
    println!(
        "atimes-back: {} put back ({} immutable or append-only for the moment), {} gone (skipped), {} failed",
        t.back,
        t.unflagged,
        t.gone,
        t.failed.len()
    );
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;

    #[test]
    fn times_as_find_prints_them() {
        let t = |s: &str| parse_time(s.as_bytes());
        let a = |sec, nsec| Some(Atime { sec, nsec });
        assert_eq!(t("0.0000000000"), a(0, 0));
        assert_eq!(t("1733580000.1234567890"), a(1_733_580_000, 123_456_789));
        assert_eq!(t("4102444800.9999999990"), a(4_102_444_800, 999_999_999));
        // Before 1970: the timespec's own fields (-1.5 s is -2 and 0.5e9).
        assert_eq!(t("-2.5000000000"), a(-2, 500_000_000));
        assert_eq!(t("-2000000001.9999999990"), a(-2_000_000_001, 999_999_999));
        // Fewer digits, more, none.
        assert_eq!(t("7.5"), a(7, 500_000_000));
        assert_eq!(t("7.0000000019"), a(7, 1));
        assert_eq!(t("7"), a(7, 0));
        for bad in [
            "",
            "-",
            ".5",
            "7.",
            "7.x",
            "x",
            "1e9",
            "+7",
            "7.5.5",
            "99999999999999999999",
        ] {
            assert_eq!(t(bad), None, "{bad}");
        }
    }

    #[test]
    fn records_split_at_the_first_tab() {
        let (a, p) = parse_record(b"12.3400000000\t/t/a\tb\nc").unwrap();
        assert_eq!(
            a,
            Atime {
                sec: 12,
                nsec: 340_000_000
            }
        );
        assert_eq!(p, Path::new("/t/a\tb\nc"));
        // A path's bytes as they are, UTF-8 or not, and a trailing tab kept
        // (bash's read took that off).
        let (_, p) = parse_record(b"1.0\t/t/\xff\t").unwrap();
        assert_eq!(p.as_os_str().as_bytes(), b"/t/\xff\t");
        assert!(parse_record(b"1.0").is_none());
        assert!(parse_record(b"1.0\t").is_none());
        assert!(parse_record(b"x\t/t").is_none());
    }

    /// Paths and their kinds, atimes and flags in memory; a set atime is
    /// refused (EPERM) while the path has a restricting flag, and always
    /// as REFUSE says.
    #[derive(Default)]
    struct Fake {
        kinds: HashMap<PathBuf, Kind>,
        atimes: HashMap<PathBuf, Atime>,
        flags: HashMap<PathBuf, u32>,
        flag_sets: Vec<(PathBuf, u32)>,
        refuse: HashMap<PathBuf, i32>,
    }

    impl Sys for Fake {
        fn kind(&mut self, p: &Path) -> Option<Kind> {
            self.kinds.get(p).copied()
        }
        fn set_atime(&mut self, p: &Path, t: Atime) -> io::Result<()> {
            if let Some(e) = self.refuse.get(p) {
                return Err(io::Error::from_raw_os_error(*e));
            }
            if self.flags.get(p).is_some_and(|f| f & RESTRICTING != 0) {
                return Err(io::Error::from_raw_os_error(EPERM));
            }
            self.atimes.insert(p.into(), t);
            Ok(())
        }
        fn flags(&mut self, p: &Path) -> io::Result<Option<u32>> {
            Ok(Some(*self.flags.get(p).unwrap_or(&0)))
        }
        fn set_flags(&mut self, p: &Path, flags: u32) -> io::Result<()> {
            self.flag_sets.push((p.into(), flags));
            self.flags.insert(p.into(), flags);
            Ok(())
        }
    }

    #[test]
    fn immutable_and_append_only_unflagged_and_flagged_again() {
        let mut f = Fake::default();
        for (p, k) in [
            ("/t/i", Kind::FileOrDir),
            ("/t/a", Kind::FileOrDir),
            ("/t/plain", Kind::FileOrDir),
            ("/t/link", Kind::Symlink),
            ("/t/ro", Kind::FileOrDir),
            ("/t/eperm", Kind::FileOrDir),
            ("/t/linkperm", Kind::Symlink),
        ] {
            f.kinds.insert(p.into(), k);
        }
        // Immutable with extents (0x80000), and append-only.
        f.flags.insert("/t/i".into(), 0x80010);
        f.flags.insert("/t/a".into(), 0x20);
        // EROFS; an EPERM with no flag to blame; a symlink's EPERM (its
        // flags never looked at).
        f.refuse.insert("/t/ro".into(), 30);
        f.refuse.insert("/t/eperm".into(), EPERM);
        f.refuse.insert("/t/linkperm".into(), EPERM);
        let mut input = Vec::new();
        for p in [
            "/t/i",
            "/t/a",
            "/t/plain",
            "/t/link",
            "/t/gone",
            "/t/ro",
            "/t/eperm",
            "/t/linkperm",
        ] {
            input.extend_from_slice(format!("-2.5000000000\t{p}\0").as_bytes());
        }
        input.extend_from_slice(b"junk\0\0");
        let t = put_back(&input[..], &mut f).unwrap();
        let want = Atime {
            sec: -2,
            nsec: 500_000_000,
        };
        for p in ["/t/i", "/t/a", "/t/plain", "/t/link"] {
            assert_eq!(f.atimes.get(Path::new(p)), Some(&want), "{p}");
        }
        assert_eq!(f.atimes.len(), 4);
        assert_eq!((t.back, t.unflagged, t.gone), (4, 2, 1));
        assert_eq!(t.failed.len(), 4, "{:?}", t.failed);
        for p in ["/t/ro: ", "/t/eperm: ", "/t/linkperm: ", "junk"] {
            assert!(
                t.failed.iter().any(|e| e.contains(p)),
                "{p}: {:?}",
                t.failed
            );
        }
        // Each flagged one: off, then back word for word; no other sets.
        assert_eq!(
            f.flag_sets,
            vec![
                ("/t/i".into(), 0x80000),
                ("/t/i".into(), 0x80010),
                ("/t/a".into(), 0),
                ("/t/a".into(), 0x20),
            ]
        );
    }

    /// The kernel's calls on a real tree: a file's, a directory's and a
    /// symlink's own atime set to the nanosecond (the link's target kept),
    /// mtimes kept, a gone path skipped.
    ///
    /// The tree is `Tree::hidden`: another reader of d meanwhile (the du -sk
    /// that HoltTest2's gate:holt runs over its RAM directory every 0.2 s)
    /// moved its atime between `put_back` and the check (relatime: the -2.5
    /// set is older than its ctime).
    #[test]
    #[cfg(target_os = "linux")]
    fn sets_atimes_exactly_on_a_tree() {
        use std::os::unix::fs::MetadataExt;
        let d = crate::testutil::Tree::hidden("atimes-back");
        let r = d.root();
        std::fs::write(r.join("f"), "f").unwrap();
        std::fs::create_dir(r.join("d")).unwrap();
        std::os::unix::fs::symlink("f", r.join("l")).unwrap();
        let m = |p: &str| std::fs::symlink_metadata(r.join(p)).unwrap();
        let (fm, dm, lm) = (m("f").mtime_nsec(), m("d").mtime(), m("l").mtime());
        let mut input = Vec::new();
        for (t, p) in [
            ("1000000000.1234567890", "f"),
            ("-2.5000000000", "d"),
            ("1234567890.0000000010", "l"),
            ("5.0000000000", "gone"),
        ] {
            input.extend_from_slice(t.as_bytes());
            input.push(b'\t');
            input.extend_from_slice(r.join(p).as_os_str().as_bytes());
            input.push(0);
        }
        let t = put_back(&input[..], &mut Real).unwrap();
        assert_eq!(
            (t.back, t.gone, t.failed.len()),
            (3, 1, 0),
            "{:?}",
            t.failed
        );
        assert_eq!(
            (m("f").atime(), m("f").atime_nsec()),
            (1_000_000_000, 123_456_789)
        );
        assert_eq!((m("d").atime(), m("d").atime_nsec()), (-2, 500_000_000));
        assert_eq!((m("l").atime(), m("l").atime_nsec()), (1_234_567_890, 1));
        assert_eq!(m("f").mtime_nsec(), fm);
        assert_eq!(m("d").mtime(), dm);
        assert_eq!(m("l").mtime(), lm);
        // The link's own atime, not its target's: f kept its record's.
        assert_ne!(m("l").atime(), m("f").atime());
    }
}
