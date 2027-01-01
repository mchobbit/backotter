//! A password or passphrase, and the files it is handed on in
//! (docs/design/rescue-tui.md, "Security": "Passwords").
//!
//! - `Secret` is a buffer of fixed capacity (`CAP`, 1 KiB), allocated once
//!   and never grown, so no copy is left behind in freed memory.  It is
//!   zeroed with volatile writes and a compiler fence when dropped or
//!   cleared, and so is each character taken off it.
//! - It has no `Debug`, `Display` or `Clone`: it can't be printed or
//!   copied by accident.  A test checks that.
//! - It is written only to a 0600 file made with `O_EXCL`, in a 0700
//!   directory in RAM, with no trailing newline (`write_file`).  Never to
//!   argv, the environment or a log.  The one exception is a rest-server's
//!   login: rustic-bko reads its repository's address, that password in
//!   it, from its own environment only (app/restlogin.rs).

use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{compiler_fence, Ordering};

/// The most a secret holds, in bytes.
pub const CAP: usize = 1024;

/// Zero `buf` so the compiler can't leave the writes out.
pub(crate) fn wipe(buf: &mut [u8]) {
    for b in buf {
        // SAFETY: `b` is a unique reference to one initialised byte of
        // `buf`, so the pointer is valid, aligned and writable.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

#[cfg(test)]
thread_local! {
    /// How many bytes the last Secret dropped on this thread held, and
    /// whether its buffer was all zero after the wipe.
    static LAST_DROP: std::cell::Cell<Option<(usize, bool)>> = const { std::cell::Cell::new(None) };
}

/// A password or passphrase, as bytes: UTF-8 when typed as characters,
/// anything in plain mode.  The buffer past `len` is always zero.
pub struct Secret {
    buf: Box<[u8; CAP]>,
    len: usize,
}

impl Default for Secret {
    fn default() -> Self {
        Secret::new()
    }
}

impl Secret {
    pub fn new() -> Secret {
        Secret { buf: Box::new([0; CAP]), len: 0 }
    }

    /// A secret from bytes, for tests and the scripted Ui; what is past
    /// `CAP` is left out.  The caller's copy is its own to wipe.
    pub fn from_bytes(b: &[u8]) -> Secret {
        let mut s = Secret::new();
        s.len = b.len().min(CAP);
        s.buf[..s.len].copy_from_slice(&b[..s.len]);
        s
    }

    /// Empty it, the whole buffer zeroed.
    pub fn clear(&mut self) {
        wipe(&mut self.buf[..]);
        self.len = 0;
    }

    /// One more byte; false (and nothing kept) when it is full.
    pub fn push_byte(&mut self, b: u8) -> bool {
        if self.len == CAP {
            return false;
        }
        self.buf[self.len] = b;
        self.len += 1;
        true
    }

    /// One more character, as UTF-8; false (and nothing kept) when it
    /// doesn't fit whole.
    pub fn push_char(&mut self, c: char) -> bool {
        let end = self.len + c.len_utf8();
        if end > CAP {
            return false;
        }
        // Encoded in place, so there is no encoded copy on the stack to wipe.
        c.encode_utf8(&mut self.buf[self.len..end]);
        self.len = end;
        true
    }

    /// Take off the last character (its UTF-8 continuation bytes with it),
    /// zeroing what it held.  False when empty.
    pub fn pop_char(&mut self) -> bool {
        // autorewritten
        // A lead byte with just the continuation bytes it calls for goes
        // whole; stray bytes (plain mode reads bytes) go one at a time.
        let n = match self.expose() {
            [] => return false,
            [.., 0xf0..=0xff, 0x80..=0xbf, 0x80..=0xbf, 0x80..=0xbf] => 4,
            [.., 0xe0..=0xef, 0x80..=0xbf, 0x80..=0xbf] => 3,
            [.., 0xc0..=0xdf, 0x80..=0xbf] => 2,
            _ => 1,
        };
        let start = self.len - n;
        wipe(&mut self.buf[start..self.len]);
        self.len = start;
        true
    }

    /// Its length in bytes.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn is_full(&self) -> bool {
        self.len == CAP
    }

    /// How many `*` show: one for each byte that isn't a UTF-8
    /// continuation byte.  That is one for each character, one for a stray
    /// lead byte and none for a stray continuation byte.
    pub fn chars(&self) -> usize {
        self.expose().iter().filter(|&&b| b & 0xc0 != 0x80).count()
    }

    /// Whether any byte isn't ASCII: a console's keymap may send other
    /// bytes than the source system's desktop did, so the screens say so.
    pub fn non_ascii(&self) -> bool {
        // Not is_ascii: unoptimised, it leaves 8-byte pieces of the secret on the dead stack.
        self.expose().iter().any(|&b| b >= 0x80)
    }

    /// The bytes, to write to a key file or compare.  Named so every use
    /// stands out.
    pub fn expose(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    /// Write it to a new file `name` in `dir`: mode 0600, made with
    /// O_EXCL (an existing file or a symlink there is an error), no
    /// trailing newline.  `dir` must be `ram_dir`'s.  Returns the path.
    pub fn write_file(&self, dir: &Path, name: &str) -> io::Result<PathBuf> {
        // autoreviewed: original kept
        if !plain_name(name) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a key file's name is letters, digits, '.', '_' and '-'"));
        }
        check_dir(dir)?;
        let path = dir.join(name);
        let f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        // The umask can only take bits away; set exactly 0600 anyway.
        if let Err(e) = f.set_permissions(Permissions::from_mode(0o600)) {
            drop(f);
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        write_or_remove(&path, f, self.expose())?;
        Ok(path)
    }

    /// The whole buffer, the unused part too.
    #[cfg(test)]
    fn raw(&self) -> &[u8; CAP] {
        &self.buf
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        #[cfg(test)]
        let held = self.len;
        self.clear();
        #[cfg(test)]
        LAST_DROP.set(Some((held, self.buf.iter().all(|&b| b == 0))));
    }
}

/// Write `bytes` to `w`, the new file at `path`.  If that fails (ENOSPC
/// on a small tmpfs, EIO), the file is closed and removed: no part of a
/// secret is left behind where the caller can't find it.
fn write_or_remove(path: &Path, mut w: impl Write, bytes: &[u8]) -> io::Result<()> {
    let written = w.write_all(bytes).and_then(|()| w.flush());
    if written.is_err() {
        drop(w);
        // The write's error is the one to report, not this one's.
        let _ = fs::remove_file(path);
    }
    written
}

/// A key file's name: 1-64 of letters, digits, `.`, `_` and `-` (ASCII
/// only), not starting with a dot.
fn plain_name(n: &str) -> bool {
    (1..=64).contains(&n.len())
        && !n.starts_with('.')
        && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Check that `dir` is a real directory (not a symlink) with no group or
/// other bits, so only its owner can read it.  Who owns it isn't checked.
fn check_dir(dir: &Path) -> io::Result<()> {
    // autorewritten
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Err(io::Error::other(format!("{} is not a directory", dir.display())));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(io::Error::other(format!("{} can be read by others (mode {mode:o})", dir.display())));
    }
    Ok(())
}

/// The directory in RAM for key files: made 0700 if it isn't there; if
/// it is, it is left as it is, and must pass `check_dir`.
pub fn ram_dir(dir: &Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        // Exactly 0700, whatever the umask took away.
        Ok(()) => fs::set_permissions(dir, Permissions::from_mode(0o700))?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    check_dir(dir)
}

/// Where key files go on this platform (the RAM directory).  On Haiku
/// `/var/run` is on the stick's BFS, so bko-rescue mounts a RAM file
/// system there first (`ram_step`, ui.md's open question 4).
pub fn default_dir() -> &'static str {
    if cfg!(target_os = "linux") {
        "/run/bko-rescue"
    } else {
        "/var/run/bko-rescue"
    }
}

/// The file bko-rescue leaves at the root of the RAM file system it
/// mounted on Haiku, so a later bko-rescue knows the mount for its own.
pub const RAMFS_MARK: &str = ".bko-rescue-ramfs";

/// What Haiku's base directory needs before any secret is written there
/// (holt-json.md, "Secrets" step 1; its open question 1).
#[derive(Debug, PartialEq, Eq)]
pub enum RamStep {
    /// A RAM file system bko-rescue mounted is there already (its mark):
    /// used as it is.
    Ours,
    /// Nothing is mounted there: mount a RAM file system (`ramfs_argv`).
    Mount,
    /// Something else is mounted there, or it can't be told: no secret
    /// goes there (fail closed).  Holds the reason.
    Refuse(String),
}

/// The step for `dir` from its device and its parent's (a mount point's
/// differ from its parent's; None when it can't be read) and whether
/// bko-rescue's mark is at its root (a regular file, the directory's
/// owner's).
pub fn ram_step(dir: &Path, dev: Option<u64>, parent_dev: Option<u64>, marked: bool) -> RamStep {
    // autorewritten
    let (Some(dev), Some(parent_dev)) = (dev, parent_dev) else {
        return RamStep::Refuse(format!("{} or the directory it is in can't be read", dir.display()));
    };
    if dev == parent_dev {
        // Not a mount point, so a mark there says nothing.
        RamStep::Mount
    } else if marked {
        RamStep::Ours
    } else {
        RamStep::Refuse(format!("another file system is mounted on {}, not bko-rescue's own RAM file system", dir.display()))
    }
}

/// `mount`'s arguments for Haiku's RAM file system on `dir`.
pub fn ramfs_argv(dir: &Path) -> Vec<String> {
    vec!["-t".to_string(), "ramfs".to_string(), dir.display().to_string()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::symlink;
    use std::process::Command;

    // The buffer.

    /// The secret is `want`, and every byte of the buffer after it is zero.
    #[track_caller]
    fn assert_holds(s: &Secret, want: &[u8]) {
        assert_eq!(s.expose(), want);
        assert_eq!(s.len(), want.len());
        assert!(s.raw()[want.len()..].iter().all(|&b| b == 0), "stale bytes after {want:x?}");
    }

    #[test]
    fn wipe_zeroes_the_slice_and_nothing_beside_it() {
        let mut b = *b"abcde";
        wipe(&mut b[..0]);
        assert_eq!(&b, b"abcde");
        wipe(&mut b[1..4]);
        assert_eq!(&b, b"a\0\0\0e");
    }

    #[test]
    fn dropping_zeroes_it() {
        // autorewritten
        for text in ["", "correct horse ß", &"x".repeat(CAP)] {
            let mut s = Secret::from_bytes(text.as_bytes());
            // A stale byte past the end goes too.
            s.buf[CAP - 1] = b'x';
            LAST_DROP.set(None);
            drop(s);
            assert_eq!(LAST_DROP.take(), Some((text.len(), true)));
        }
        // Dropped by a panic's unwinding; resume_unwind prints no message.
        let s = Secret::from_bytes(b"hunter2");
        let unwound = std::panic::catch_unwind(move || {
            let _s = s;
            std::panic::resume_unwind(Box::new(()));
        });
        assert!(unwound.is_err());
        assert_eq!(LAST_DROP.take(), Some((7, true)));
    }

    #[test]
    fn clear_zeroes_it() {
        let mut s = Secret::from_bytes(b"hunter2");
        // A stale byte past the end goes too.
        s.buf[CAP - 1] = b'x';
        s.clear();
        assert_holds(&s, b"");
        assert!(s.push_char('y'), "it can be typed again");
        assert_holds(&s, b"y");
    }

    #[test]
    fn a_new_one_is_empty() {
        for s in [Secret::new(), Secret::default()] {
            assert_holds(&s, b"");
            assert!(s.is_empty() && !s.is_full() && !s.non_ascii());
            assert_eq!(s.chars(), 0);
        }
    }

    #[test]
    fn from_bytes_keeps_what_fits() {
        let long: Vec<u8> = (0..=CAP).map(|i| b'a' + (i % 26) as u8).collect();
        for n in [0, 1, CAP - 1, CAP, CAP + 1] {
            let s = Secret::from_bytes(&long[..n]);
            assert_holds(&s, &long[..n.min(CAP)]);
            assert_eq!((s.is_empty(), s.is_full()), (n == 0, n >= CAP), "{n} bytes");
        }
    }

    /// Whether a type has a trait, without a compile-fail test: `HAS` is
    /// the inherent constant when the bound holds, else the trait's.
    macro_rules! has {
        ($type:ty: $bound:path) => {{
            struct Probe<T>(T);
            trait Fallback {
                const HAS: bool = false;
            }
            impl<T> Fallback for Probe<T> {}
            impl<T: $bound> Probe<T> {
                const HAS: bool = true;
            }
            Probe::<$type>::HAS
        }};
    }

    #[test]
    #[allow(dead_code)] // The half of a probe that isn't picked.
    fn it_has_no_debug_display_or_clone() {
        use std::fmt::{Debug, Display};
        assert_eq!([has!(String: Debug), has!(String: Display), has!(String: Clone)], [true; 3], "the probe works");
        assert_eq!([has!(Secret: Debug), has!(Secret: Display), has!(Secret: Clone)], [false; 3]);
    }

    // Editing.

    #[test]
    fn it_never_grows_and_stops_at_its_cap() {
        // autorewritten
        assert_eq!(CAP, 1024);
        let mut s = Secret::new();
        let p = s.raw().as_ptr();
        let want: Vec<u8> = (0..CAP).map(|i| b'a' + (i % 26) as u8).collect();
        for &b in &want {
            assert!(!s.is_full());
            assert!(s.push_byte(b));
        }
        assert!(s.is_full());
        assert!(!s.push_byte(b'x') && !s.push_char('x'));
        assert_holds(&s, &want);
        assert!(s.pop_char() && s.push_byte(b'x'), "room for one again");
        s.clear();
        s.push_char('x');
        assert_eq!(s.raw().as_ptr(), p, "the same buffer");
    }

    #[test]
    fn a_character_is_kept_whole_or_not_at_all() {
        // autorewritten
        for c in ['a', 'é', '€', '🦦'] {
            let mut full = vec![b'x'; CAP - c.len_utf8()];
            let mut s = Secret::from_bytes(&full);
            assert!(s.push_char(c) && s.is_full(), "{c} fits exactly");
            full.extend(c.to_string().as_bytes());
            assert_holds(&s, &full);

            let short = vec![b'x'; CAP - c.len_utf8() + 1];
            let mut s = Secret::from_bytes(&short);
            assert!(!s.push_char(c), "{c} is one byte too long");
            assert_holds(&s, &short);
        }
    }

    #[test]
    fn pop_takes_a_whole_character_and_zeroes_it() {
        // autorewritten
        // The first and the last character of each length in UTF-8.
        let typed = "\0\u{7f}\u{80}\u{7ff}\u{800}\u{ffff}\u{10000}\u{10ffff}";
        let mut s = Secret::new();
        for c in typed.chars() {
            assert!(s.push_char(c));
        }
        assert_holds(&s, typed.as_bytes());
        for (start, _) in typed.char_indices().rev() {
            assert!(s.pop_char());
            assert_holds(&s, &typed.as_bytes()[..start]);
        }
        assert!(!s.pop_char(), "nothing left");
        assert_holds(&s, b"");
    }

    /// How many bytes one pop takes: a lead byte goes with its continuation
    /// bytes when they are as many as it calls for, else the last byte alone.
    fn one_pop(held: &[u8]) -> usize {
        let tail = held.iter().rev().take_while(|&&b| b & 0xc0 == 0x80).count();
        let called_for = match held.iter().rev().nth(tail) {
            Some(0xf0..) => 3,
            Some(0xe0..) => 2,
            Some(0xc0..) => 1,
            _ => 0,
        };
        if tail == called_for { 1 + tail } else { 1 }
    }

    #[test]
    fn pop_takes_stray_bytes_one_at_a_time() {
        // autorewritten
        // Every string of up to four of these: ASCII, and the first and the
        // last continuation byte and lead byte of each length.
        let edges = b"x\x7f\x80\xbf\xc0\xdf\xe0\xef\xf0\xff";
        let mut strings = vec![vec![]];
        // Each of the 1 + 10 + 100 + 1000 shorter than four, with one more byte.
        for i in 0..1111 {
            for &b in edges {
                strings.push([&strings[i][..], &[b]].concat());
            }
        }
        // More continuation bytes than any character has.
        strings.extend([b"\x80\x80\x80\x80\x80".to_vec(), b"\xf0\x80\x80\x80\x80".to_vec()]);
        // One secret for them all: making and wiping one for each is slow.
        let mut s = Secret::new();
        for held in &strings[1..] {
            s.buf[..held.len()].copy_from_slice(held);
            s.len = held.len();
            assert!(s.pop_char());
            assert_holds(&s, &held[..held.len() - one_pop(held)]);
        }
    }

    // Reading.

    #[test]
    fn it_counts_characters_and_tells_ascii() {
        // autorewritten
        // The bytes, how many stars show, whether some aren't ASCII.
        let cases: [(&[u8], usize, bool); 7] = [
            (b"pass phrase", 11, false),
            (b"\0\x7f", 2, false),
            ("aж€🦦".as_bytes(), 4, true),
            (b"x\x80", 1, true),
            // Stray bytes: a lead byte shows, a continuation byte doesn't.
            (b"\xc0\xff", 2, true),
            (b"\x80\xbf", 0, true),
            (b"pla\x80in", 5, true),
        ];
        for (held, stars, non_ascii) in cases {
            let s = Secret::from_bytes(held);
            assert_eq!((s.chars(), s.non_ascii()), (stars, non_ascii), "{held:x?}");
        }
    }

    // Key files.

    /// A new 0700 directory for one test, removed with all in it at the
    /// end, also when the test fails.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Scratch {
            // autorewritten
            let base = std::env::temp_dir();
            // A name that is there is never taken, so other tests, users
            // and left-over directories are never in the way.
            for n in 0.. {
                let dir = base.join(format!("bko-rescue-secret-{}-{n}", std::process::id()));
                match fs::DirBuilder::new().mode(0o700).create(&dir) {
                    Ok(()) => return Scratch(dir),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => panic!("{}: {e}", dir.display()),
                }
            }
            unreachable!()
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        /// A key directory, as `ram_dir` makes it.
        fn keys(&self) -> PathBuf {
            let dir = self.path("keys");
            ram_dir(&dir).unwrap();
            dir
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
    }

    fn set_mode(p: &Path, mode: u32) {
        fs::set_permissions(p, Permissions::from_mode(mode)).unwrap();
    }

    fn entries(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().count()
    }

    /// The error's kind and text.
    #[track_caller]
    fn failure<T>(r: io::Result<T>) -> (io::ErrorKind, String) {
        let e = r.err().expect("it must fail");
        (e.kind(), e.to_string())
    }

    #[test]
    fn key_files_are_0600_exclusive_and_have_no_newline() {
        // autorewritten
        let t = Scratch::new();
        let d = t.keys();
        let s = Secret::from_bytes(b"pass phrase");
        let p = s.write_file(&d, "0").unwrap();
        assert_eq!(p, d.join("0"));
        assert_eq!(fs::read(&p).unwrap(), b"pass phrase");
        assert_eq!(mode(&p), 0o600);

        // O_EXCL: never over an existing file.
        let other = Secret::from_bytes(b"other");
        assert_eq!(failure(other.write_file(&d, "0")).0, io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&p).unwrap(), b"pass phrase", "the first file is as it was");

        // Nor through a symlink planted there.
        symlink(t.path("elsewhere"), d.join("1")).unwrap();
        assert_eq!(failure(s.write_file(&d, "1")).0, io::ErrorKind::AlreadyExists);
        assert!(!t.path("elsewhere").exists());
    }

    #[test]
    fn a_key_file_holds_the_bytes_as_they_are() {
        let t = Scratch::new();
        let d = t.keys();
        for (name, held) in [("empty", &b""[..]), ("bytes", b"\0\xff\r\n"), ("full", &[b'x'; CAP])] {
            let p = Secret::from_bytes(held).write_file(&d, name).unwrap();
            assert_eq!(fs::read(p).unwrap(), held, "{name}");
        }
    }

    #[test]
    fn a_key_files_name_is_plain() {
        // autorewritten
        let allowed = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._-";
        for c in (0..=0xff).map(char::from) {
            assert_eq!(plain_name(&format!("k{c}")), allowed.contains(c), "{c:?}");
        }
        let t = Scratch::new();
        let d = t.keys();
        let s = Secret::from_bytes(b"x");
        for good in ["0", "-", "_", "a..b", "a.", &"x".repeat(64)] {
            assert!(plain_name(good), "{good:?}");
            assert_eq!(s.write_file(&d, good).unwrap(), d.join(good));
        }
        // The name is checked before the directory: this one isn't there.
        let missing = t.path("missing");
        let why = (io::ErrorKind::InvalidInput, "a key file's name is letters, digits, '.', '_' and '-'".to_string());
        for bad in ["", ".", "..", ".hidden", RAMFS_MARK, "../x", "a/b", "/a", &"x".repeat(65)] {
            assert!(!plain_name(bad), "{bad:?}");
            assert_eq!(failure(s.write_file(&missing, bad)), why, "{bad:?}");
        }
    }

    #[test]
    fn the_directory_is_checked_before_the_file() {
        // autorewritten
        let t = Scratch::new();
        let s = Secret::from_bytes(b"x");
        let missing = t.path("missing");
        assert_eq!(failure(s.write_file(&missing, "k")).0, io::ErrorKind::NotFound);
        assert!(!missing.exists(), "write_file doesn't make the directory");

        let d = t.keys();
        s.write_file(&d, "k").unwrap();
        set_mode(&d, 0o750);
        let open_dir = (io::ErrorKind::Other, format!("{} can be read by others (mode 750)", d.display()));
        assert_eq!(failure(s.write_file(&d, "k")), open_dir);
        assert_eq!(failure(s.write_file(&d, "new")), open_dir);
        assert_eq!(entries(&d), 1, "no new file");
    }

    /// The file at `path` on a disk with `room` bytes left, written at most
    /// four bytes at a time; `flushes` says whether its flush works.
    struct Disk<'a> {
        path: &'a Path,
        room: usize,
        flushes: bool,
        got: &'a RefCell<Vec<u8>>,
        /// Set on closing: whether the file was still there.
        there_at_close: &'a Cell<Option<bool>>,
    }

    impl Write for Disk<'_> {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if self.room == 0 {
                return Err(io::Error::new(io::ErrorKind::StorageFull, "the disk is full"));
            }
            let n = b.len().min(self.room).min(4);
            self.room -= n;
            self.got.borrow_mut().extend(&b[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            if self.flushes { Ok(()) } else { Err(io::Error::other("the flush failed")) }
        }
    }

    impl Drop for Disk<'_> {
        fn drop(&mut self) {
            self.there_at_close.set(Some(self.path.exists()));
        }
    }

    #[test]
    fn a_failed_write_leaves_no_file() {
        // autorewritten
        let t = Scratch::new();
        let path = t.path("k");
        let bytes = b"pass phrase";
        let full = Some((io::ErrorKind::StorageFull, "the disk is full".to_string()));
        let no_flush = Some((io::ErrorKind::Other, "the flush failed".to_string()));
        for (room, flushes, error) in
            [(0, true, full.clone()), (bytes.len() - 1, true, full), (bytes.len(), false, no_flush), (bytes.len(), true, None)]
        {
            fs::write(&path, b"").unwrap();
            let (got, there_at_close) = (RefCell::default(), Cell::default());
            let disk = Disk { path: &path, room, flushes, got: &got, there_at_close: &there_at_close };
            let r = write_or_remove(&path, disk, bytes);
            assert_eq!(path.exists(), error.is_none(), "kept only when the write and the flush worked");
            assert_eq!(r.err().map(|e| (e.kind(), e.to_string())), error);
            assert_eq!(*got.borrow(), &bytes[..room]);
            assert_eq!(there_at_close.get(), Some(true), "closed first, then removed");
        }
    }

    // The directory.

    #[test]
    fn the_directory_must_be_ours_alone() {
        // autorewritten
        let t = Scratch::new();
        let d = t.keys();
        let s = Secret::from_bytes(b"x");

        // Any one group or other bit is too many.
        for bit in [0o040, 0o020, 0o010, 0o004, 0o002, 0o001] {
            set_mode(&d, 0o700 | bit);
            let want = (io::ErrorKind::Other, format!("{} can be read by others (mode {:o})", d.display(), 0o700 | bit));
            assert_eq!(failure(ram_dir(&d)), want);
            assert_eq!(failure(s.write_file(&d, "k")), want);
            assert_eq!(mode(&d), 0o700 | bit, "refused, not mended");
        }
        // The sticky bit is neither a reason nor shown.
        set_mode(&d, 0o1755);
        assert_eq!(failure(ram_dir(&d)).1, format!("{} can be read by others (mode 755)", d.display()));
        // The owner's own bits are the owner's business.
        for fine in [0o700, 0o500, 0o1700] {
            set_mode(&d, fine);
            ram_dir(&d).unwrap();
            assert_eq!(mode(&d), fine, "used as it is");
        }
        set_mode(&d, 0o700);
        assert_eq!(entries(&d), 0, "no key file was made");
    }

    #[test]
    fn the_directory_must_be_a_real_one() {
        // autorewritten
        let t = Scratch::new();
        let s = Secret::from_bytes(b"x");
        // The first two would pass if only the mode counted, or the link's
        // target.
        let (file, link, dangling) = (t.path("file"), t.path("link"), t.path("dangling"));
        fs::write(&file, b"").unwrap();
        set_mode(&file, 0o600);
        symlink(t.keys(), &link).unwrap();
        symlink(t.path("nowhere"), &dangling).unwrap();
        for p in [&file, &link, &dangling] {
            let want = (io::ErrorKind::Other, format!("{} is not a directory", p.display()));
            assert_eq!(failure(ram_dir(p)), want);
            assert_eq!(failure(s.write_file(p, "k")), want);
        }
        assert_eq!(entries(&t.keys()), 0, "nothing went through the link");
    }

    #[test]
    fn ram_dir_makes_one_directory_not_its_parents() {
        let t = Scratch::new();
        let d = t.keys();
        assert_eq!(mode(&d) & 0o777, 0o700);
        let key = Secret::from_bytes(b"x").write_file(&d, "k").unwrap();
        ram_dir(&d).expect("again, now that it is there");
        assert!(key.exists(), "what is in it stays");
        assert_eq!(failure(ram_dir(&t.path("missing/keys"))).0, io::ErrorKind::NotFound);
        assert!(!t.path("missing").exists());
    }

    #[test]
    fn the_modes_are_exact_under_any_umask() {
        // autorewritten
        const CHILD: &str = "BKO_RESCUE_TEST_UMASK_DIR";
        if let Some(dir) = std::env::var_os(CHILD) {
            let d = PathBuf::from(dir);
            ram_dir(&d).unwrap();
            let p = Secret::from_bytes(b"x").write_file(&d, "k").unwrap();
            assert_eq!((mode(&d) & 0o777, mode(&p)), (0o700, 0o600));
            return;
        }
        // The umask is the whole process's, so this one test runs again in
        // a child, under umasks that take away nothing, the owner's write
        // bit and everything.
        let t = Scratch::new();
        let (_, module) = module_path!().split_once("::").unwrap();
        for umask in ["000", "277", "777"] {
            let out = Command::new("sh")
                .args(["-c", r#"umask "$1" && exec "$0" --exact "$2""#])
                .arg(std::env::current_exe().unwrap())
                .args([umask, &format!("{module}::the_modes_are_exact_under_any_umask")])
                .env(CHILD, t.path(umask))
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && text.contains("1 passed"), "umask {umask}: {text}{}", String::from_utf8_lossy(&out.stderr));
        }
    }

    #[test]
    fn key_files_go_in_ram() {
        let run = if cfg!(target_os = "linux") { "/run" } else { "/var/run" };
        assert_eq!(default_dir(), format!("{run}/bko-rescue"));
    }

    // Haiku.

    #[test]
    fn haikus_ram_file_system_is_mounted_once_and_only_ours_is_taken() {
        // autorewritten
        let d = Path::new("/var/run/bko-rescue");
        for marked in [false, true] {
            // On the stick's BFS, as its parent: a RAM file system goes on
            // it, also when a mark was left on the disk's own file system.
            assert_eq!(ram_step(d, Some(3), Some(3), marked), RamStep::Mount);
            // Nothing to tell by: refused, whatever the mark says.
            for (dev, parent_dev) in [(None, Some(3)), (Some(3), None), (None, None)] {
                let why = "/var/run/bko-rescue or the directory it is in can't be read";
                assert_eq!(ram_step(d, dev, parent_dev, marked), RamStep::Refuse(why.to_string()));
            }
        }
        // Ours, from an earlier bko-rescue (a detached load may use it).
        assert_eq!(ram_step(d, Some(9), Some(3), true), RamStep::Ours);
        // Another's mount.
        let why = "another file system is mounted on /var/run/bko-rescue, not bko-rescue's own RAM file system";
        assert_eq!(ram_step(d, Some(9), Some(3), false), RamStep::Refuse(why.to_string()));
    }

    #[test]
    fn the_ram_file_systems_mount_and_mark() {
        assert_eq!(ramfs_argv(Path::new("/var/run/bko-rescue")), ["-t", "ramfs", "/var/run/bko-rescue"]);
        // A later version must know an earlier one's mount.
        assert_eq!(RAMFS_MARK, ".bko-rescue-ramfs");
    }
}
