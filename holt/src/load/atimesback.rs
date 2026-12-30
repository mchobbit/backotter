//! `bko-holt atimes-back`: puts back the atimes that load's boot stage moved.
//! It is not in the usage: that stage runs it, last but for the read-only flags
//! (commands.rs's `atimes_cmd_in`, the "restore" form).
//!
//! The restore stage lists the atimes of the target's paths as GNU find's
//! `%A@\t%p\0`, sorted (`atimes_cmd_in` says which paths, and in which files of
//! `RUN_DIR`).  What the boot stage reads then moves some of them: the
//! initramfs, the loader's config, and each directory that its own second
//! listing reads, as relatime gives one that the restore left with an old atime
//! a new one.  That listing goes into a pipe, never a file, and `comm -z -23`
//! of the two leaves the first one's record of each path whose atime moved, or
//! that is gone.
//!
//! Those records come here on stdin, `ATIME<TAB>PATH` each, NUL-ended.  A path
//! takes an lstat and one call to set its atime, where a `touch` for each took
//! a fork and an exec: minutes on a big tree (some 28,000 paths on
//! ubuntu26-uefi).  For each:
//!   - nothing at PATH (lstat fails): skipped, as the boot stage removed it;
//!   - else utimensat(2) sets its atime: a symlink's own, never its target's
//!     (`AT_SYMLINK_NOFOLLOW`).  The mtime stays (`UTIME_OMIT`); the ctime
//!     moves, which can't be helped;
//!   - on EPERM, a regular file or directory may be immutable or append-only
//!     (`FS_IMMUTABLE_FL`, `FS_APPEND_FL`): Linux refuses to set the times of
//!     either.  Then those flags go off, the atime is set, and the flags go
//!     back word for word.
//!
//! Whatever else fails is counted and doesn't stop it: a record that isn't one,
//! an atime that the file system refuses to set.  The first failures are
//! warnings on stderr, one line each, and stdout gets one line at the end:
//! `atimes-back: N put back (I immutable or append-only for the moment), G gone
//! (skipped), F failed`.  The exit status is 0 even then; 2 for any argument; 1
//! when stdin can't be read.
//!
//! Linux on a 64-bit architecture only (holt's `x86_64` and `aarch64` builds):
//! elsewhere every set fails.

use super::unflag::{Flags, Kernel, RESTRICTING, letters, show};
use std::ffi::OsStr;
use std::fs::{File, FileType};
use std::io::{self, BufRead};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// An atime as find's `%A@` gives it: a `timespec`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Atime {
    pub sec: i64,
    pub nsec: u32,
}

/// `%A@`'s text, `[-]DIGITS[.DIGITS]`.  GNU find prints the `timespec`'s two
/// integers: the seconds, signed, then a dot, the nanoseconds in nine digits
/// and a tenth that is always 0 (find 4.10).  The sign is the seconds' alone,
/// and the fraction counts nanoseconds up from them: 1.5 s before 1970 is
/// `-2.5000000000`, -2 s and 0.5e9 ns.  Read as a number, as `touch -d @` does,
/// that is -2.5 s: a second early, as is any atime before 1970 with a fraction.
/// Here the two are read apart and exactly, with no float: a fraction of fewer
/// than nine digits has zeros after it, and digits past the ninth are dropped.
pub fn parse_time(s: &[u8]) -> Option<Atime> {
    // autorewritten
    let (whole, fraction) = match s.iter().position(|&b| b == b'.') {
        Some(dot) => (&s[..dot], &s[dot + 1..]),
        None => (s, &b"0"[..]),
    };
    let (sign, seconds) = match whole.strip_prefix(b"-") {
        Some(seconds) => (-1, seconds),
        None => (1, whole),
    };
    let all_digits = |part: &[u8]| !part.is_empty() && part.iter().all(u8::is_ascii_digit);
    if !all_digits(seconds) || !all_digits(fraction) {
        return None;
    }
    let sec = seconds.iter().try_fold(0_i64, |n, d| {
        n.checked_mul(10)?.checked_add(i64::from(d - b'0'))
    })?;
    let nine = fraction.iter().chain(b"000000000").take(9);
    let nsec = nine.fold(0, |n, d| n * 10 + u32::from(d - b'0'));
    Some(Atime {
        sec: sign * sec,
        nsec,
    })
}

/// One `comm` record, `ATIME<TAB>PATH` (its NUL taken off): the atime and
/// the path, split at the first tab (PATH may hold more, and newlines).
pub fn parse_record(r: &[u8]) -> Option<(Atime, &Path)> {
    let tab = r.iter().position(|&b| b == b'\t')?;
    let (time, path) = (&r[..tab], &r[tab + 1..]);
    if path.is_empty() {
        return None;
    }
    Some((parse_time(time)?, Path::new(OsStr::from_bytes(path))))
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
    /// What is at P, itself if it's a symlink; None when lstat fails.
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
    /// Each failure, as said.  A path has two if neither its atime nor its
    /// flags could be put back.
    pub failed: Vec<String>,
}

/// Linux's EPERM.
const EPERM: i32 = 1;

/// One record (its NUL taken off) through SYS into T.
pub fn one(rec: &[u8], sys: &mut impl Sys, t: &mut Tally) {
    // autorewritten
    let Some((at, p)) = parse_record(rec) else {
        let rec = show(rec);
        t.failed
            .push(format!("not a record of find's %A@\\t%p: {rec}"));
        return;
    };
    let Some(kind) = sys.kind(p) else {
        t.gone += 1;
        return;
    };
    let Err(refused) = sys.set_atime(p, at) else {
        t.back += 1;
        return;
    };
    let failures = if refused.raw_os_error() == Some(EPERM) && kind == Kind::FileOrDir {
        set_unflagged(p, at, &refused, sys)
    } else {
        vec![refused.to_string()]
    };
    if failures.is_empty() {
        t.back += 1;
        t.unflagged += 1;
        return;
    }
    let name = show(p.as_os_str().as_bytes());
    let named = failures.iter().map(|why| format!("{name}: {why}"));
    t.failed.extend(named);
}

/// Sets the atime of P, a regular file or directory, to AT with its immutable
/// and append-only flags off for the moment, if it has either: they may be why
/// the first try was REFUSED.  Gives what failed, nothing when all went well.
fn set_unflagged(p: &Path, at: Atime, refused: &io::Error, sys: &mut impl Sys) -> Vec<String> {
    // autorewritten
    let had = match sys.flags(p) {
        Ok(Some(flags)) if flags & RESTRICTING != 0 => flags,
        // Neither immutable nor append-only: the EPERM stands.
        Ok(_) => return vec![refused.to_string()],
        Err(e) => return vec![format!("{refused} (and its flags not read: {e})")],
    };
    let which = letters(had);
    if let Err(e) = sys.set_flags(p, had & !RESTRICTING) {
        return vec![format!(
            "{refused} (it is {which}, and that wasn't taken off: {e})"
        )];
    }
    let set = sys
        .set_atime(p, at)
        .map_err(|e| format!("{e} (with its {which} taken off)"));
    // Whether or not the atime was set.
    let flagged = sys
        .set_flags(p, had)
        .map_err(|e| format!("its flags ({which}) NOT put back after its atime: {e}"));
    [set, flagged].into_iter().filter_map(Result::err).collect()
}

/// The kernel's calls: lstat, utimensat, and the inode flags' ioctls, which
/// take an open file.
pub struct Real;

impl Real {
    /// Opens the regular file or directory that lstat found at P, if what is
    /// there now still is one.
    fn open(p: &Path) -> io::Result<File> {
        let f = File::open(p)?;
        if can_have_flags(f.metadata()?.file_type()) {
            Ok(f)
        } else {
            Err(io::Error::other("changed while it was put back"))
        }
    }
}

/// Whether what is of type FT can have inode flags.
fn can_have_flags(ft: FileType) -> bool {
    ft.is_file() || ft.is_dir()
}

impl Sys for Real {
    fn kind(&mut self, p: &Path) -> Option<Kind> {
        let ft = std::fs::symlink_metadata(p).ok()?.file_type();
        Some(if ft.is_symlink() {
            Kind::Symlink
        } else if can_have_flags(ft) {
            Kind::FileOrDir
        } else {
            Kind::Special
        })
    }

    fn set_atime(&mut self, p: &Path, t: Atime) -> io::Result<()> {
        utimens::set_atime(p, t)
    }

    fn flags(&mut self, p: &Path) -> io::Result<Option<u32>> {
        Kernel.get(&Self::open(p)?)
    }

    fn set_flags(&mut self, p: &Path, flags: u32) -> io::Result<()> {
        Kernel.set(&Self::open(p)?, flags)
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod utimens {
    use super::Atime;
    use std::ffi::CString;
    use std::io;
    use std::os::raw::{c_char, c_int, c_long};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    /// `struct timespec` on 64-bit Linux, glibc's and musl's: `time_t` and
    /// the nanoseconds are both a long.
    #[repr(C)]
    struct Timespec {
        tv_sec: i64,
        tv_nsec: c_long,
    }

    const AT_FDCWD: c_int = -100;
    const AT_SYMLINK_NOFOLLOW: c_int = 0x100;
    /// As a `tv_nsec`: leave this time as it is.
    const UTIME_OMIT: c_long = (1 << 30) - 2;
    const EINVAL: i32 = 22;

    // SAFETY: utimensat(2)'s prototype in every Linux libc; on a 64-bit
    // architecture its timespec has Timespec's layout.
    unsafe extern "C" {
        fn utimensat(
            dirfd: c_int,
            path: *const c_char,
            times: *const Timespec,
            flags: c_int,
        ) -> c_int;
    }

    /// `Sys::set_atime`.
    pub(super) fn set_atime(p: &Path, t: Atime) -> io::Result<()> {
        // autorewritten
        let path = CString::new(p.as_os_str().as_bytes())
            .map_err(|_| io::Error::from_raw_os_error(EINVAL))?;
        let atime = Timespec {
            tv_sec: t.sec,
            tv_nsec: t.nsec.into(),
        };
        let mtime = Timespec {
            tv_sec: 0,
            tv_nsec: UTIME_OMIT,
        };
        let times = [atime, mtime];
        // SAFETY: path is NUL-ended and times is the two timespecs it takes;
        // both outlive the call, which only reads them.
        let rc = unsafe { utimensat(AT_FDCWD, path.as_ptr(), times.as_ptr(), AT_SYMLINK_NOFOLLOW) };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
mod utimens {
    use super::Atime;
    use std::io;
    use std::path::Path;

    /// `Sys::set_atime`, where utimensat isn't declared: always an error.
    pub(super) fn set_atime(_: &Path, _: Atime) -> io::Result<()> {
        Err(io::Error::other(
            "atimes are put back only on Linux, on a 64-bit architecture",
        ))
    }
}

/// Every NUL-ended record of INPUT through SYS, each before the next is read.
/// An empty one is skipped; the last may lack its NUL.
pub fn put_back(mut input: impl BufRead, sys: &mut impl Sys) -> io::Result<Tally> {
    // autorewritten
    let mut t = Tally::default();
    let mut buf = Vec::new();
    while input.read_until(0, &mut buf)? != 0 {
        let rec = buf.strip_suffix(&[0]).unwrap_or(&buf);
        if !rec.is_empty() {
            one(rec, sys, &mut t);
        }
        buf.clear();
    }
    Ok(t)
}

/// The failures shown one by one; the rest are only counted.
const SHOWN: usize = 20;

/// `bko-holt atimes-back`, the records on stdin.  Gives its exit status.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    if !args.is_empty() {
        eprintln!(
            "usage: ... | bko-holt atimes-back  \
             (comm -z -23's records of find -printf '%A@\\t%p\\0', on stdin)"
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
    let (shown, more) = t.failed.split_at(t.failed.len().min(SHOWN));
    for why in shown {
        eprintln!("warning: bko-holt atimes-back: {why}");
    }
    if !more.is_empty() {
        eprintln!(
            "warning: bko-holt atimes-back: {} more not put back",
            more.len()
        );
    }
    println!(
        "atimes-back: {} put back ({} immutable or append-only for the moment), \
         {} gone (skipped), {} failed",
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
