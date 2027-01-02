//! What `source open` and `close` do to the machine, behind one trait: the
//! commands they run, the files they read (sysfs, /proc, the opened tree)
//! and the few files of their own they write (the state file, the log, mount
//! points under /run).  `RealHost` does it; the tests' `FakeHost`
//! (`super::tests`) answers from tables, so every layer is tested on fake
//! devices.

use crate::fsstat::{self, Mounted};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A command's end: its exit code (None: it couldn't be run, or ran out of
/// time), its standard output and its standard error.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Out {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Out {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    /// A successful command printing TEXT.
    pub fn text(text: &str) -> Self {
        Self {
            code: Some(0),
            stdout: text.to_string(),
            stderr: String::new(),
        }
    }

    /// A command that failed with CODE, saying ERR.
    pub fn fail(code: i32, err: &str) -> Self {
        Self {
            code: Some(code),
            stdout: String::new(),
            stderr: err.to_string(),
        }
    }

    /// Why it failed, in a few words: its last lines of standard error.
    pub fn why(&self) -> String {
        let err: Vec<&str> = self
            .stderr
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let tail = err[err.len().saturating_sub(3)..].join("; ");
        match (self.code, tail.is_empty()) {
            (None, true) => "it couldn't be run (not installed?) or ran out of time".into(),
            (None, false) => tail,
            (Some(c), true) => format!("exit {c}"),
            (Some(c), false) => format!("exit {c}: {tail}"),
        }
    }
}

pub trait Host {
    /// ARGV run with standard input from /dev/null, in the C locale.
    fn run(&self, argv: &[&str]) -> Out;
    /// A text file (sysfs, /proc, a file of the opened tree), whole.  A byte
    /// that isn't UTF-8 (a Latin-1 comment) becomes U+FFFD, as in the dump
    /// (`Sys::read`) and in a command's output.
    fn read(&self, path: &str) -> Option<String>;
    /// Why PATH, a file that is there, can't be read; None when it can, or
    /// isn't there (an overlay's whiteout says so too).
    fn unreadable(&self, _path: &str) -> Option<String> {
        None
    }
    /// The first LEN bytes of a device (fewer at its end).
    fn read_dev(&self, path: &str, len: usize) -> Option<Vec<u8>>;
    /// A device to read past the page cache.
    fn direct(&self, path: &str) -> Option<Box<dyn crate::bytes::ByteSource>>;
    /// Whether PATH is there, a symbolic link counting as itself (never
    /// followed: a link in the opened tree may point anywhere on the host).
    fn lexists(&self, path: &str) -> bool;
    /// Whether PATH is a directory and no symbolic link.
    fn is_real_dir(&self, path: &str) -> bool;
    /// What the symbolic link PATH says, when it is one.
    fn readlink(&self, path: &str) -> Option<String>;
    /// Whether something is mounted at TARGET.
    ///
    /// # Errors
    ///
    /// When the mount table can't be read (`FreeBSD`'s; `super::freebsd`).
    fn mounted(&self, target: &str) -> Result<bool, String> {
        Ok(super::close::is_mounted(self, target))
    }
    /// The kernel's mount table, the last mount last, where a close goes by
    /// it (`FreeBSD`'s; `super::freebsd`): empty elsewhere.
    ///
    /// # Errors
    ///
    /// When it can't be read.
    fn mount_table(&self) -> Result<Vec<Mounted>, String> {
        Ok(Vec::new())
    }
    /// What keeps the file system at TARGET busy, or the volumes below it
    /// (/dev/zvol/POOL), in words, where that can be told (`super::freebsd`).
    fn held_by(&self, _target: &str) -> Option<String> {
        None
    }
    /// The stop signal that has come, where the program catches them
    /// (`super::freebsd`).
    fn stopped(&self) -> Option<&'static str> {
        None
    }
    /// PATH with every link resolved (a device's /dev path).
    fn realpath(&self, path: &str) -> Option<String>;
    /// The names in directory PATH; none, too, when it can't be listed
    /// (`empty`).
    fn list(&self, path: &str) -> Vec<String>;
    /// Whether directory PATH has nothing in it; None when it can't be
    /// listed.
    fn empty(&self, path: &str) -> Option<bool> {
        Some(self.list(path).is_empty())
    }
    /// Whether directory PATH, the top of a file system, has nothing but
    /// directories in it, at any depth; None when one can't be listed.
    fn only_dirs(&self, path: &str) -> Option<bool> {
        self.empty(path)
    }
    /// A directory of our own (mode 0700), with its parents.
    ///
    /// # Errors
    ///
    /// Why it couldn't be made.
    fn mkdir(&self, path: &str) -> Result<(), String>;
    /// TEXT into PATH, a file of our own (0600): written beside it and
    /// renamed over it.  NEW: only when nothing is at PATH yet.
    ///
    /// # Errors
    ///
    /// Why it couldn't be written (NEW and something there: `File exists`).
    fn write_private(&self, path: &str, text: &str, new: bool) -> Result<(), String>;
    fn remove(&self, path: &str);
    /// An exclusive lock on PATH (a file of our own, made 0600), held until
    /// the guard is dropped: one `source open` or `close` at a time.
    /// Ok(None): another process holds it.
    ///
    /// # Errors
    ///
    /// Why PATH can't be opened or locked.
    fn lock(&self, path: &str) -> Result<Option<Box<dyn std::any::Any>>, String>;
    /// Why the key file PATH can't be taken (`load`'s key-file checks), or
    /// None.  It never reads the key.
    fn key_problem(&self, path: &str) -> Option<String>;
    fn sleep(&self, secs: u64);
    /// LINE into the run's log.
    fn log(&self, line: &str);
}

/// Where the commands are looked for: the stick's own system directories.
const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// The longest a command may run: `cryptsetup open` spends seconds a try
/// on its KDF, `zpool import` scans, `udevadm settle` waits.
const TIME_LIMIT: Duration = Duration::from_secs(600);

/// Standard output and error kept of a command, each.
const MAX_OUT: u64 = 64 << 20;

/// The longest text file read.
const MAX_TEXT: u64 = 16 << 20;

/// The rescue system is `FreeBSD`'s (`super::freebsd`): no /proc, and stop
/// signals are caught.
const FREEBSD: bool = cfg!(target_os = "freebsd");

/// How long the lock is waited for on `FreeBSD`, in tries a second apart: the
/// last command of a killed run holds it until it ends.
const LOCK_TRIES: u32 = 10;

pub struct RealHost {
    pub log_path: String,
}

impl RealHost {
    fn exec(argv: &[&str]) -> Out {
        let Some((prog, args)) = argv.split_first() else {
            return Out::default();
        };
        let reader = || {
            let (tx, rx) = std::sync::mpsc::channel();
            let aside = crate::sys::Aside::new(move |r: Box<dyn Read + Send>| {
                let mut buf = Vec::new();
                let _ = r.take(MAX_OUT).read_to_end(&mut buf);
                let _ = tx.send(buf);
            });
            aside.map(|a| (a, rx))
        };
        let ((out_a, out), (err_a, err)) =
            match reader().and_then(|out| reader().map(|err| (out, err))) {
                Ok(r) => r,
                Err(e) => {
                    return Out {
                        code: None,
                        stdout: String::new(),
                        stderr: format!("{prog}: not started, no thread for it: {e}"),
                    };
                }
            };
        let mut cmd = Command::new(prog);
        if FREEBSD {
            // A Ctrl-C is for the opener, which stops between two commands;
            // an import or a mount goes to its end.
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let Ok(mut child) = cmd
            .args(args)
            .env("PATH", PATH)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        else {
            return Out {
                code: None,
                stdout: String::new(),
                stderr: format!("{prog}: can't be run (not installed?)"),
            };
        };
        out_a.with(
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        );
        err_a.with(
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        );
        let start = Instant::now();
        let code = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s.code(),
                Ok(None) if start.elapsed() < TIME_LIMIT => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let grace = Duration::from_secs(5);
        let text = |rx: std::sync::mpsc::Receiver<Vec<u8>>| {
            rx.recv_timeout(grace)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default()
        };
        Out {
            code,
            stdout: text(out),
            stderr: text(err),
        }
    }
}

/// `Host::only_dirs`, up to the first thing that is no directory.  Not into
/// another file system, nor ZFS's own `.zfs` (shown with snapdir=visible).
pub(super) fn only_dirs(top: &Path) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    let dev = std::fs::symlink_metadata(top).ok()?.dev();
    let mut dirs = vec![top.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).ok()? {
            let e = e.ok()?;
            if !e.file_type().ok()?.is_dir() {
                return Some(false);
            }
            let zfs = dir == top && e.file_name() == ".zfs";
            if !zfs && e.metadata().ok()?.dev() == dev {
                dirs.push(e.path());
            }
        }
    }
    Some(true)
}

impl Host for RealHost {
    fn run(&self, argv: &[&str]) -> Out {
        self.log(&format!("$ {}", super::shell_words(argv)));
        let mut o = Self::exec(argv);
        if FREEBSD && argv == ["mount", "-p"] && o.ok() {
            // (Its text again, with the names it can't show.)
            let again = || Some(Self::exec(argv)).filter(Out::ok).map(|o| o.stdout);
            match fsstat::mount_p(again) {
                Some(t) => o.stdout = t,
                None => o = Out::fail(1, "it doesn't fit the kernel's own mount table"),
            }
        }
        if !o.ok() {
            self.log(&format!("  -> {}", o.why()));
        } else if !o.stderr.trim().is_empty() {
            let err: Vec<&str> = o.stderr.lines().collect();
            self.log(&format!(
                "  stderr: {}",
                err[err.len().saturating_sub(5)..].join(" | ")
            ));
        }
        o
    }

    fn read(&self, path: &str) -> Option<String> {
        crate::bytes::read_bounded(Path::new(path), MAX_TEXT)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    fn unreadable(&self, path: &str) -> Option<String> {
        use std::io::ErrorKind::{NotADirectory, NotFound};
        let e = crate::bytes::read_bounded(Path::new(path), MAX_TEXT).err()?;
        let absent = matches!(e.kind(), NotFound | NotADirectory)
            || std::fs::symlink_metadata(path).is_ok_and(|m| crate::sys::is_whiteout(&m));
        (!absent).then(|| e.to_string())
    }

    fn read_dev(&self, path: &str, len: usize) -> Option<Vec<u8>> {
        let f = std::fs::File::open(path).ok()?;
        let mut buf = Vec::new();
        f.take(len as u64).read_to_end(&mut buf).ok()?;
        Some(buf)
    }

    fn direct(&self, path: &str) -> Option<Box<dyn crate::bytes::ByteSource>> {
        let f = crate::bytes::FileSource::open_direct(Path::new(path)).ok()?;
        Some(Box::new(f))
    }

    fn mounted(&self, target: &str) -> Result<bool, String> {
        if !FREEBSD {
            return Ok(super::close::is_mounted(self, target));
        }
        let target = crate::mounts::mount_point(target);
        Ok(self.mount_table()?.iter().any(|m| m.target == target))
    }

    fn mount_table(&self) -> Result<Vec<Mounted>, String> {
        if FREEBSD {
            fsstat::table()
        } else {
            Ok(Vec::new())
        }
    }

    fn held_by(&self, target: &str) -> Option<String> {
        if !FREEBSD {
            return None;
        }
        if let Some(volumes) = target.strip_prefix("/dev/") {
            return super::freebsd::volume_holders(&self.run(&["fstat"]).stdout, volumes);
        }
        let table = self.run(&["mount", "-p"]).stdout;
        let open = self.run(&["fstat", "-m", "-f", target]).stdout;
        super::freebsd::holders(&table, &open, target)
    }

    fn stopped(&self) -> Option<&'static str> {
        crate::sys::stop_taken().then(crate::sys::stop_signal_name)
    }

    fn lexists(&self, path: &str) -> bool {
        std::fs::symlink_metadata(path).is_ok()
    }

    fn is_real_dir(&self, path: &str) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
    }

    fn readlink(&self, path: &str) -> Option<String> {
        std::fs::read_link(path)
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn realpath(&self, path: &str) -> Option<String> {
        std::fs::canonicalize(path)
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn list(&self, path: &str) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(path)
            .map(|d| {
                d.filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    fn empty(&self, path: &str) -> Option<bool> {
        match std::fs::read_dir(path).ok()?.next() {
            None => Some(true),
            Some(e) => e.ok().map(|_| false),
        }
    }

    fn only_dirs(&self, path: &str) -> Option<bool> {
        only_dirs(Path::new(path))
    }

    fn mkdir(&self, path: &str) -> Result<(), String> {
        use std::os::unix::fs::DirBuilderExt;
        if self.is_real_dir(path) {
            return Ok(());
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|e| format!("{path}: {e}"))
    }

    fn write_private(&self, path: &str, text: &str, new: bool) -> Result<(), String> {
        let p = Path::new(path);
        if new {
            return crate::recoverycmd::write_new(p, text.as_bytes())
                .map_err(|e| format!("{path}: {e}"));
        }
        let tmp = format!("{path}.new");
        let _ = std::fs::remove_file(&tmp);
        crate::recoverycmd::write_new(Path::new(&tmp), text.as_bytes())
            .and_then(|()| std::fs::rename(&tmp, p))
            .map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!("{path}: {e}")
            })
    }

    fn remove(&self, path: &str) {
        let _ = std::fs::remove_file(path);
    }

    fn lock(&self, path: &str) -> Result<Option<Box<dyn std::any::Any>>, String> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::OpenOptionsExt;
        const LOCK_EX: i32 = 2;
        const LOCK_NB: i32 = 4;
        const F_SETFD: i32 = 2;
        unsafe extern "C" {
            safe fn flock(fd: i32, op: i32) -> i32;
            fn fcntl(fd: i32, cmd: i32, ...) -> i32;
        }
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
            .map_err(|e| format!("{path}: {e}"))?;
        // The commands run here have the lock too: when this process is
        // killed, nobody opens or closes anything before its last one ended.
        // SAFETY: F_SETFD takes one int, on a descriptor this File owns.
        if FREEBSD && unsafe { fcntl(f.as_raw_fd(), F_SETFD, 0) } != 0 {
            return Err(format!("{path}: {}", std::io::Error::last_os_error()));
        }
        // flock(2) on a descriptor this File owns; the lock goes with it.
        let mut tries = if FREEBSD { LOCK_TRIES } else { 1 };
        let e = loop {
            if flock(f.as_raw_fd(), LOCK_EX | LOCK_NB) == 0 {
                return Ok(Some(Box::new(f)));
            }
            let e = std::io::Error::last_os_error();
            tries -= 1;
            if tries == 0 || e.kind() != std::io::ErrorKind::WouldBlock {
                break e;
            }
            std::thread::sleep(Duration::from_secs(1));
        };
        if e.kind() == std::io::ErrorKind::WouldBlock {
            Ok(None)
        } else {
            Err(format!("{path}: {e}"))
        }
    }

    fn key_problem(&self, path: &str) -> Option<String> {
        crate::load::plan::key_file_unsafe(&crate::sys::Sys::host(), path, false).map(|(_, w)| w)
    }

    fn sleep(&self, secs: u64) {
        std::thread::sleep(Duration::from_secs(secs));
    }

    fn log(&self, line: &str) {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.log_path)
        {
            let _ = writeln!(f, "{} {line}", crate::timestamp());
        }
    }
}
