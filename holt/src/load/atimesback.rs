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
    use super::{Atime, EPERM, Kind, Sys, Tally, one, parse_record, parse_time, put_back};
    use std::cell::RefCell;
    use std::io::{self, BufReader, Read};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    #[test]
    fn times_as_find_prints_them() {
        for (text, sec, nsec) in [
            ("0.0000000000", 0, 0),
            ("1733580000.1234567890", 1_733_580_000, 123_456_789),
            ("4102444800.9999999990", 4_102_444_800, 999_999_999),
            // Before 1970: the timespec's own fields (-1.5 s is -2 and 0.5e9).
            ("-2.5000000000", -2, 500_000_000),
            ("-2000000001.9999999990", -2_000_000_001, 999_999_999),
            // Fewer digits, none, and more, which aren't rounded.
            ("7.5", 7, 500_000_000),
            ("7.000000001", 7, 1),
            ("7", 7, 0),
            ("7.0000000019", 7, 1),
            ("7.99999999999999999999999999", 7, 999_999_999),
            ("0000000000000000000000007.05", 7, 50_000_000),
            // An i64's limits, but for its lowest.
            ("9223372036854775807.0", i64::MAX, 0),
            ("-9223372036854775807.0", -i64::MAX, 0),
        ] {
            let want = Some(Atime { sec, nsec });
            assert_eq!(parse_time(text.as_bytes()), want, "{text}");
        }
        // Among the shapes, the neighbours of 0 and 9.
        let shapes = [
            "", "-", ".", ".5", "-.5", "7.", "7.x", "7.-5", "7.5.5", "7,5", "x", "7x", "1e9", "+7",
            "--7", " 7", "7 ", "7/", "7:", "7./", "7.:",
        ];
        let long = [
            "7.000000000x",
            "7.00000000001x",
            "9223372036854775808",
            "-9223372036854775808",
            "99999999999999999990",
            "99999999999999999999",
        ];
        for bad in shapes.into_iter().chain(long) {
            assert_eq!(parse_time(bad.as_bytes()), None, "{bad:?}");
        }
    }

    #[test]
    fn records_split_at_the_first_tab() {
        let split = |r| parse_record(r).map(|(at, p)| (at.sec, at.nsec, p.as_os_str().as_bytes()));
        assert_eq!(
            split(b"12.3400000000\t/t/a\tb\nc"),
            Some((12, 340_000_000, &b"/t/a\tb\nc"[..]))
        );
        // A path's bytes as they are, whatever they are.
        for path in [&b"/t/\xff\t"[..], b"\t", b"/t/d/", b"/t/../f", b"/t/a\0b"] {
            let record = [b"1.0\t", path].concat();
            let (at, p) = parse_record(&record).unwrap();
            assert_eq!((at.sec, at.nsec, p.as_os_str().as_bytes()), (1, 0, path));
        }
        for bad in [
            &b""[..],
            b"1.0",
            b"1.0\t",
            b"\t/t",
            b"x\t/t",
            b"1.0 /t",
            b" 5.0\t/t",
        ] {
            assert_eq!(split(bad), None, "{}", bad.escape_ascii());
        }
    }

    /// How a call goes: well, with the flags it was asked for if any, or with
    /// the error of this number.
    type Answer = Result<Option<u32>, i32>;
    const DONE: Answer = Ok(None);
    const REFUSED: Answer = Err(EPERM);

    /// A `Sys` in memory, for records of the atime -2.5 only.
    struct Fake<'a> {
        /// What is at every path.
        kind: Option<Kind>,
        /// How the calls after `kind` go, in turn.
        answers: &'a [Answer],
        /// Each call made, in order, and the reads of `Pieces`.
        log: &'a RefCell<Vec<String>>,
    }

    impl Fake<'_> {
        fn answer(&mut self, call: &str, p: &Path) -> io::Result<Option<u32>> {
            let call = format!("{call} {}", p.display());
            self.log.borrow_mut().push(call);
            let (answer, rest) = self.answers.split_first().expect("no more calls");
            self.answers = rest;
            answer.map_err(io::Error::from_raw_os_error)
        }
    }

    impl Sys for Fake<'_> {
        fn kind(&mut self, p: &Path) -> Option<Kind> {
            self.log.borrow_mut().push(format!("kind {}", p.display()));
            self.kind
        }
        fn set_atime(&mut self, p: &Path, t: Atime) -> io::Result<()> {
            assert_eq!((t.sec, t.nsec), (-2, 500_000_000));
            self.answer("atime", p).map(|_| ())
        }
        fn flags(&mut self, p: &Path) -> io::Result<Option<u32>> {
            self.answer("flags", p)
        }
        fn set_flags(&mut self, p: &Path, flags: u32) -> io::Result<()> {
            self.answer(&format!("set {flags:#x}"), p).map(|_| ())
        }
    }

    /// Deals with a record of `/\`, where a KIND is, and counts it in T, the
    /// calls after `kind` going as ANSWERS say.  Gives the calls, without the
    /// path.
    fn calls(kind: Option<Kind>, answers: &[Answer], t: &mut Tally) -> String {
        let log = RefCell::default();
        let mut sys = Fake {
            kind,
            answers,
            log: &log,
        };
        one(b"-2.5000000000\t/\\", &mut sys, t);
        log.take().join(", ").replace(" /\\", "")
    }

    #[test]
    fn immutable_and_append_only_unflagged_and_flagged_again() {
        let mut t = Tally::default();
        // Immutable with extents (0x80000), append-only, and both.
        for (had, off) in [
            (0x80010, 0x80000),
            (0x20, 0),
            (0x8000_0031, 0x8000_0001_u32),
        ] {
            let answers = [REFUSED, Ok(Some(had)), DONE, DONE, DONE];
            assert_eq!(
                calls(Some(Kind::FileOrDir), &answers, &mut t),
                format!("kind, atime, flags, set {off:#x}, atime, set {had:#x}")
            );
        }
        // One set does for the rest, whatever they are.
        for kind in [Kind::FileOrDir, Kind::Symlink, Kind::Special] {
            assert_eq!(calls(Some(kind), &[DONE], &mut t), "kind, atime");
        }
        assert_eq!(calls(None, &[], &mut t), "kind");
        assert_eq!((t.back, t.unflagged, t.gone), (6, 3, 1));
        assert_eq!(t.failed, [""; 0]);
    }

    /// What is said of each failure, and the calls made up to it: flags once
    /// off are put back whatever became of the atime.  What failed counts
    /// neither as put back nor as gone.
    #[test]
    #[cfg(target_os = "linux")]
    fn failures_are_told_and_counted() {
        const EACCES: Answer = Err(13);
        const EROFS: Answer = Err(30);
        const FILE: Kind = Kind::FileOrDir;
        const RO: &str = r"/\x5c: Read-only file system (os error 30)";
        const DENIED: &str = r"/\x5c: Permission denied (os error 13)";
        const NONE: &str = r"/\x5c: No such file or directory (os error 2)";
        const NOT_PERMITTED: &str = r"/\x5c: Operation not permitted (os error 1)";
        const UNREAD: &str = r"/\x5c: Operation not permitted (os error 1) (and its flags not read: Permission denied (os error 13))";
        const STAYED: &str = r"/\x5c: Operation not permitted (os error 1) (it is i a, and that wasn't taken off: Read-only file system (os error 30))";
        const ATIME: &str = r"/\x5c: Read-only file system (os error 30) (with its i taken off)";
        const FLAGS: &str =
            r"/\x5c: its flags (i) NOT put back after its atime: Permission denied (os error 13)";
        const ATIME_A: &str = r"/\x5c: Read-only file system (os error 30) (with its a taken off)";
        const FLAGS_A: &str =
            r"/\x5c: its flags (a) NOT put back after its atime: Permission denied (os error 13)";
        let had = |flags| Ok(Some(flags));
        let i = had(0x11);
        let set = "kind, atime";
        let read = "kind, atime, flags";
        let off = "kind, atime, flags, set 0x0";
        let all = "kind, atime, flags, set 0x1, atime, set 0x11";
        let cases: [(Kind, &[Answer], &str, &[&str]); 13] = [
            // Not EPERM, or not a file or directory: its flags aren't read.
            (FILE, &[EROFS], set, &[RO]),
            (FILE, &[EACCES], set, &[DENIED]),
            (FILE, &[Err(2)], set, &[NONE]),
            (Kind::Symlink, &[REFUSED], set, &[NOT_PERMITTED]),
            (Kind::Special, &[REFUSED], set, &[NOT_PERMITTED]),
            // No flags kept, none set, and all but the two that restrict.
            (FILE, &[REFUSED, Ok(None)], read, &[NOT_PERMITTED]),
            (FILE, &[REFUSED, had(0)], read, &[NOT_PERMITTED]),
            (FILE, &[REFUSED, had(!0x30)], read, &[NOT_PERMITTED]),
            (FILE, &[REFUSED, EACCES], read, &[UNREAD]),
            (FILE, &[REFUSED, had(0x30), EROFS], off, &[STAYED]),
            (FILE, &[REFUSED, i, DONE, EROFS, DONE], all, &[ATIME]),
            (FILE, &[REFUSED, i, DONE, DONE, EACCES], all, &[FLAGS]),
            (
                FILE,
                &[REFUSED, had(0x20), DONE, EROFS, EACCES],
                "kind, atime, flags, set 0x0, atime, set 0x20",
                &[ATIME_A, FLAGS_A],
            ),
        ];
        let mut t = Tally::default();
        for (kind, answers, want, why) in cases {
            assert_eq!(calls(Some(kind), answers, &mut t), want, "{why:?}");
            assert_eq!(std::mem::take(&mut t.failed), why);
        }
        assert_eq!((t.back, t.unflagged, t.gone), (0, 0, 0));
    }

    /// Input that comes a piece a read, then fails.
    struct Pieces<'a> {
        left: &'a [&'a str],
        log: &'a RefCell<Vec<String>>,
    }

    impl Read for Pieces<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.log.borrow_mut().push("read".into());
            let Some((piece, rest)) = self.left.split_first() else {
                return Err(io::Error::from_raw_os_error(5));
            };
            self.left = rest;
            piece.as_bytes().read(buf)
        }
    }

    /// Each record is dealt with before more is read, so a read that fails
    /// costs only what was still to come, the record it cut short included.
    #[test]
    fn records_dealt_with_as_they_come() {
        let log = RefCell::default();
        let input = Pieces {
            left: &["-2.5\t/a\0", "-2.5\t/b\0-2.5\t", "/c\0-2.5\t/cut"],
            log: &log,
        };
        let mut sys = Fake {
            kind: None,
            answers: &[],
            log: &log,
        };
        let e = put_back(BufReader::new(input), &mut sys).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(5));
        assert_eq!(
            log.take().join(", "),
            "read, kind /a, read, kind /b, read, kind /c, read"
        );
    }

    /// What isn't a record is told and takes no call, an empty one is passed
    /// over, and the last needs no NUL.
    #[test]
    fn what_is_no_record_does_not_stop_it() {
        let log = RefCell::default();
        let mut sys = Fake {
            kind: None,
            answers: &[],
            log: &log,
        };
        let long = "y".repeat(5000);
        let input = [
            b"\0x\0\0-2.5\t/a\0x\t/t\xff\n\0-2.5\t\0",
            long.as_bytes(),
            b"\0-2.5\t/b",
        ];
        let t = put_back(&input.concat()[..], &mut sys).unwrap();
        assert_eq!(log.take(), ["kind /a", "kind /b"]);
        assert_eq!((t.back, t.unflagged, t.gone), (0, 0, 2));
        assert_eq!(
            t.failed,
            [
                r"not a record of find's %A@\t%p: x",
                r"not a record of find's %A@\t%p: x\x09/t\xff\x0a",
                r"not a record of find's %A@\t%p: -2.5\x09",
                &format!(r"not a record of find's %A@\t%p: {long}"),
            ]
        );
    }

    /// The kernel's calls on a real tree: a file's, a directory's and a
    /// symlink's own atime set to the nanosecond (the link's target kept),
    /// mtimes kept, a gone path skipped.
    ///
    /// The tree is `Tree::hidden`: another reader of d meanwhile (the du
    /// -sk that `HoltTest2`'s gate:holt runs over its RAM directory every
    /// 0.2 s) moved its atime between `put_back` and the check (relatime:
    /// the -2.5 set is older than its ctime).
    #[test]
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn sets_atimes_exactly_on_a_tree() {
        use std::os::unix::fs::MetadataExt;
        use std::time::{Duration, SystemTime};
        let tree = crate::testutil::Tree::hidden("atimes-back");
        tree.file("/f", "f").dir("/d");
        let path = |p| tree.root().join(std::ffi::OsStr::from_bytes(p));
        std::os::unix::fs::symlink("f", path(b"l")).unwrap();
        std::os::unix::fs::symlink("none", path(b"dangling \xff")).unwrap();
        // An mtime of the past, lest one set to now pass for one kept.
        let past = SystemTime::UNIX_EPOCH + Duration::new(1_100_000_000, 500);
        for p in ["/f", "/d"] {
            let f = std::fs::File::open(tree.p(p)).unwrap();
            f.set_modified(past).unwrap();
        }
        let set: [(&[u8], &str, (i64, i64)); 4] = [
            (b"f", "1000000000.1234567890", (1_000_000_000, 123_456_789)),
            (b"d", "-2.5000000000", (-2, 500_000_000)),
            (b"l", "1234567890.0000000010", (1_234_567_890, 1)),
            (b"dangling \xff", "5.0000000000", (5, 0)),
        ];
        let meta = |p| std::fs::symlink_metadata(path(p)).unwrap();
        let mtimes = || set.map(|(p, ..)| (meta(p).mtime(), meta(p).mtime_nsec()));
        let before = mtimes();
        let record = |p, atime: &str| {
            let p = path(p);
            [atime.as_bytes(), b"\t", p.as_os_str().as_bytes(), b"\0"].concat()
        };
        let mut input = record(b"gone", "5.0");
        for (p, atime, _) in set {
            input.extend(record(p, atime));
        }
        let t = put_back(&input[..], &mut super::Real).unwrap();
        assert_eq!(t.failed, [""; 0]);
        assert_eq!((t.back, t.unflagged, t.gone), (4, 0, 1));
        // After all the sets, so the link's left f's as its record's.
        for (p, _, atime) in set {
            let p = meta(p);
            assert_eq!((p.atime(), p.atime_nsec()), atime);
        }
        assert_eq!(mtimes(), before);
    }

    /// What `Real` finds at a path, a symlink not followed, and its errors.
    #[test]
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn the_kernels_kinds_and_errors() {
        use super::Real;
        let tree = crate::testutil::Tree::new("atimes-back-kinds");
        tree.file("/f", "f").dir("/d");
        tree.symlink("/to-d", "d").symlink("/null", "/dev/null");
        for (p, want) in [
            ("/f", Some(Kind::FileOrDir)),
            ("/d", Some(Kind::FileOrDir)),
            ("/to-d", Some(Kind::Symlink)),
            ("/null", Some(Kind::Symlink)),
            ("/gone", None),
        ] {
            assert_eq!(Real.kind(&tree.p(p)), want, "{p}");
        }
        assert_eq!(Real.kind(Path::new("/dev/null")), Some(Kind::Special));

        let gone = tree.p("/gone");
        let none = "No such file or directory (os error 2)";
        let at = Atime { sec: 1, nsec: 0 };
        for (p, why) in [
            (&*gone, none),
            (Path::new("/f\0"), "Invalid argument (os error 22)"),
        ] {
            assert_eq!(Real.set_atime(p, at).unwrap_err().to_string(), why);
        }
        // Something else has taken the place of what lstat found: a device,
        // or a symlink to one.
        let changed = "changed while it was put back";
        for (p, why) in [
            (&*gone, none),
            (Path::new("/dev/null"), changed),
            (&tree.p("/null"), changed),
        ] {
            assert_eq!(Real.flags(p).unwrap_err().to_string(), why);
            assert_eq!(Real.set_flags(p, 0).unwrap_err().to_string(), why);
        }
    }

    /// `Real`'s flags are those of the file or directory at the path: nodump,
    /// which takes no root, as `Kernel` sets and reads it.  Those that can't be
    /// set fail as `Kernel`'s do: immutable without root, and the top bit where
    /// the file system refuses it.  Not where that keeps no flags, or not nodump.
    #[test]
    #[cfg(target_os = "linux")]
    fn the_kernels_flags() {
        use super::super::unflag::{Flags as _, IMMUTABLE, Kernel};
        use super::Real;
        use std::os::unix::fs::MetadataExt;
        const NODUMP: u32 = 0x40;
        let tree = crate::testutil::Tree::new("atimes-back-flags");
        tree.file("/f", "f").dir("/d");
        for p in [tree.p("/f"), tree.p("/d")] {
            let f = std::fs::File::open(&p).unwrap();
            let Ok(Some(had)) = Kernel.get(&f) else {
                continue;
            };
            if Kernel.set(&f, had ^ NODUMP).is_err() {
                continue;
            }
            assert_eq!(Real.flags(&p).unwrap(), Kernel.get(&f).unwrap());
            let errno = |set: io::Result<()>| set.err().map(|e| e.raw_os_error());
            let root = f.metadata().unwrap().uid() == 0;
            for more in [if root { 0 } else { IMMUTABLE }, 0x8000_0000] {
                let flags = had | more;
                let kernels = errno(Kernel.set(&f, flags));
                assert_eq!(errno(Real.set_flags(&p, flags)), kernels, "{more:#x}");
            }
            Real.set_flags(&p, had).unwrap();
            assert_eq!(Kernel.get(&f).unwrap(), Some(had));
        }
    }

    /// Everything `main` prints, where and in what order, and its exit status.
    #[test]
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn main_prints_and_exits() {
        use std::fs::File;
        // Set for the processes this starts: main's arguments there, a line each.
        const CHILD: &str = "BKO_HOLT_TEST_ATIMES_BACK_MAIN";
        // Before it, the test harness's own.
        const MARK: &str = "=== atimes-back main ===\n";
        if let Ok(args) = std::env::var(CHILD) {
            let args: Vec<String> = args.lines().map(String::from).collect();
            print!("{MARK}");
            eprint!("{MARK}");
            std::process::exit(super::main(&args).into());
        }
        let tree = crate::testutil::Tree::new("atimes-back-main");
        tree.file("/f", "").dir("/d").symlink("/l", "f");
        let (_, module) = module_path!().split_once("::").unwrap();
        // The paths in STDIN are from the tree.
        let child = |args: &str, stdin: &str| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", &format!("{module}::main_prints_and_exits")])
                .args(["--nocapture", "--test-threads", "1"])
                .env(CHILD, args)
                .current_dir(tree.root())
                .stdin(File::open(tree.p(stdin)).unwrap());
            child
        };
        let own = |out: Vec<u8>| {
            let out = String::from_utf8(out).unwrap();
            out.rsplit_once(MARK).expect("no mark").1.to_string()
        };

        // Standard input a directory, which can't be read.
        let usage = "usage: ... | bko-holt atimes-back  (comm -z -23's records of find -printf '%A@\\t%p\\0', on stdin)\n";
        let unread = "bko-holt atimes-back: stdin: Is a directory (os error 21)\n";
        for (args, status, stderr) in [("-h", 2, usage), ("\n", 2, usage), ("", 1, unread)] {
            let o = child(args, "/").output().unwrap();
            assert_eq!(o.status.code(), Some(status), "{args:?}");
            assert_eq!([own(o.stdout), own(o.stderr)], ["", stderr], "{args:?}");
        }

        // Twenty failures are shown, and the rest counted.
        for failed in [0, 20, 21, 22] {
            let mut input = ["f", "d", "l", "gone"]
                .map(|p| format!("5.0\t{p}\0"))
                .to_vec();
            input.extend((1..=failed).map(|i| format!("junk {i}\0")));
            let warning = |i| {
                format!(
                    "warning: bko-holt atimes-back: not a record of find's %A@\\t%p: junk {i}\n"
                )
            };
            let mut stderr: Vec<String> = (1..=failed.min(20)).map(warning).collect();
            if failed > 20 {
                let more = failed - 20;
                stderr.push(format!(
                    "warning: bko-holt atimes-back: {more} more not put back\n"
                ));
            }
            let stderr = stderr.concat();
            let stdout = format!(
                "atimes-back: 3 put back (0 immutable or append-only for the moment), 1 gone (skipped), {failed} failed\n"
            );
            tree.file("/in", input.concat());
            let o = child("", "/in").output().unwrap();
            assert_eq!(o.status.code(), Some(0));
            assert_eq!([own(o.stdout), own(o.stderr)], [&*stdout, &*stderr]);
            // Both into one file: the warnings come first.
            let both = File::create(tree.p("/both")).unwrap();
            let mut child = child("", "/in");
            child.stdout(both.try_clone().unwrap()).stderr(both);
            assert_eq!(child.status().unwrap().code(), Some(0));
            let both = std::fs::read(tree.p("/both")).unwrap();
            assert_eq!(own(both), stderr + &stdout);
        }
    }
}
