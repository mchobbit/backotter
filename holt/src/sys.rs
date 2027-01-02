//! The system being described.  Every file the tool reads (/sys, /proc, /dev,
//! /etc, /run, /boot, /var) goes through `Sys`, relative to a root that is "/"
//! for real and a fake tree in tests; every command it runs goes through a
//! `Runner`, so tests can answer for it.

use crate::bytes::{ByteSource, FileSource};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub trait Runner {
    /// The command's standard output when it exits 0, else None.
    fn run(&self, prog: &str, args: &[&str]) -> Option<String>;

    /// The same for a program named by its absolute path, wherever it is
    /// (load's archiver, which the rescue stick keeps in /usr/local/bin).
    /// The dump never uses this: it runs the system's own tools only.
    fn run_file(&self, path: &str, args: &[&str]) -> Option<String> {
        self.run(path, args)
    }

    /// load's archiver (its absolute path), as long as it takes: reading a
    /// repository over a slow link can outlast `time_limit`.  Its standard
    /// output when it exits 0, else why not, with its own last line where
    /// there is one.  ASKS: it may ask for the password on the terminal.
    /// ENV: the variables it runs with (an sftp repository's, crate::sftp).
    fn run_archiver(
        &self,
        path: &str,
        args: &[&str],
        env: &[(String, String)],
        asks: bool,
    ) -> Result<String, String> {
        let _ = (asks, env);
        self.run_file(path, args)
            .ok_or_else(|| format!("{path} failed"))
    }

    /// `run_archiver`, each piece of its output given to TO as it comes: of
    /// any length, and kept nowhere.
    fn read_archiver(
        &self,
        path: &str,
        args: &[&str],
        env: &[(String, String)],
        asks: bool,
        to: &mut dyn FnMut(&[u8]),
    ) -> Result<(), String> {
        self.run_archiver(path, args, env, asks)
            .map(|out| to(out.as_bytes()))
    }

    /// `run_archiver` for an answer load can do without: it asks nothing on
    /// the terminal, and is stopped after `ANSWER_LIMIT`.
    fn ask_archiver(
        &self,
        path: &str,
        args: &[&str],
        env: &[(String, String)],
    ) -> Result<String, String> {
        self.run_archiver(path, args, env, false)
    }

    /// As `run`, with ENV's variables set in its environment besides
    /// `run`'s own (luet's temporary, cache and log paths, pointed into
    /// bko-holt's own directory: `crate::boot::luet_packages`).  Fails
    /// closed: a runner that doesn't set ENV runs nothing here (None), so
    /// a command that needs ENV to keep its writes off the source is never
    /// run without it.
    fn run_env(&self, prog: &str, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
        let _ = (prog, args, env);
        None
    }

    /// The command's standard output whatever its exit status, for a tool
    /// that prints what's wanted and fails anyway (NetBSD's disklabel on a
    /// disk without a label: it prints the made-up one).
    fn run_any(&self, prog: &str, args: &[&str]) -> Option<String> {
        self.run(prog, args)
    }

    /// The command's standard output and its exit status, for a tool whose
    /// status says what happened (cryptsetup's 2: no key took the key
    /// file; any other failure: it couldn't tell).  None when it couldn't
    /// run, was killed by a signal, or ran out of time.  A runner that
    /// can't tell the status says 0 for a command `run` answers.
    fn run_code(&self, prog: &str, args: &[&str]) -> Option<(String, i32)> {
        self.run(prog, args).map(|o| (o, 0))
    }

    /// The command's standard output and its standard error, apart, when it
    /// exits 0: for a tool whose answer goes to standard error (FreeBSD's
    /// `tunefs -p`).  Every other way to run a command throws standard error
    /// away.  A runner that doesn't keep it says there was none.
    fn run_both(&self, prog: &str, args: &[&str]) -> Option<(String, String)> {
        self.run(prog, args).map(|o| (o, String::new()))
    }

    /// The command's exit status, and all it said (standard output, then
    /// standard error), within LIMIT: for one that writes a disk and whose
    /// own words say why it failed (`newfs`, `fsck_ffs`).  None when it
    /// couldn't run, was killed by a signal, or ran out of time.  A Ctrl-C
    /// on the terminal doesn't reach it: a `newfs` or `fsck_ffs` is finished.
    fn run_said(&self, prog: &str, args: &[&str], limit: Duration) -> Option<(i32, String)> {
        let _ = limit;
        self.run_code(prog, args).map(|(out, st)| (st, out))
    }

    /// `run` for a query a slow disk can hold up and whose answer the
    /// restore needs (rpm's package list, a btrfs's subvolume list): `SLOW`
    /// times the time limit, and why there is no answer, in words that
    /// follow the command's name.
    fn run_slow(&self, prog: &str, args: &[&str]) -> Result<String, String> {
        self.run(prog, args).ok_or_else(|| {
            String::from(if self.installed(prog) {
                "failed"
            } else {
                "isn't installed"
            })
        })
    }

    /// `run` for a command that may need longer than `time_limit`: one that
    /// goes through every dataset of a large ZFS pool, say.  LIMIT is its
    /// own.
    fn run_within(&self, prog: &str, args: &[&str], limit: Duration) -> Option<String> {
        let _ = limit;
        self.run(prog, args)
    }

    /// Whether PROG is installed where `run` looks for it: `run` says None
    /// both for a tool that isn't there and for one that ran and failed,
    /// and a caller whose answer differs (no zpool on a system with ZFS
    /// mounted) asks this.  True unless the runner knows otherwise.
    fn installed(&self, _prog: &str) -> bool {
        true
    }

    /// Whether no answer from PROG with ARGS means that it fails here.  Not
    /// where a test's runner just hasn't been told of it.
    fn no_answer_fails(&self, _prog: &str, _args: &[&str]) -> bool {
        true
    }

    /// How long a command may run before it counts as failed; `Sys` gives
    /// its in-process calls that can hang (statvfs on a dead NFS mount)
    /// the same limit.
    fn time_limit(&self) -> Duration {
        TIME_LIMIT
    }

    /// The program's stop signals held back until what this gives is dropped
    /// (`HeldSignals`), by the runner of the running system's commands.
    fn hold_signals(&self) -> Option<Box<dyn std::any::Any>> {
        None
    }

    /// The stop signal that came while `HeldSignals` held it back, if one
    /// did: whoever has something to put back first asks between steps.
    fn stopped(&self) -> Option<i32> {
        None
    }
}

/// The wait before `Sys::ask` asks a tool again.
const ASK_AGAIN: Duration = if cfg!(test) {
    Duration::from_millis(1)
} else {
    Duration::from_secs(1)
};

/// The time limit of the running system's commands (`Sys::host`), and any
/// runner's that doesn't say.
pub const TIME_LIMIT: Duration = Duration::from_secs(30);

/// How many times the time limit a `run_slow` may take: five minutes on the
/// running system (the user, 2026-12-22).
const SLOW: u32 = 10;

/// How long `Runner::ask_archiver` waits: rustic tries a repository that
/// doesn't answer again for minutes.
const ANSWER_LIMIT: Duration = Duration::from_secs(20);

/// How long `read_archiver` reads: bko-rescue ends a plan after 5 minutes.
const LISTING_LIMIT: Duration = Duration::from_secs(120);

/// Runs real commands, from the system directories only (NixOS's
/// /run/current-system/sw and Guix's /run/current-system/profile among
/// them), in the C locale,
/// with a time limit (a hung `zpool` must not hang the dump).
pub struct RealRunner {
    pub timeout: Duration,
}

/// NixOS keeps its system's tools (btrfs, lvm, zfs, efibootmgr...) only in
/// /run/current-system/sw: without it, a NixOS dump lists no btrfs
/// subvolumes, and load makes none of those its fstab mounts.  Guix System
/// keeps them in /run/current-system/profile (`crate::store::SYSTEMS` names
/// both, and its test holds this list to them).
pub(crate) const SYSTEM_PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin:/run/current-system/sw/sbin:/run/current-system/sw/bin:/run/current-system/profile/sbin:/run/current-system/profile/bin";

impl Runner for RealRunner {
    fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
        let ask = || self.run_env(prog, args, &[]);
        if (prog, args) == ("mount", &["-p"]) {
            return crate::fsstat::mount_p(ask);
        }
        ask()
    }

    fn run_env(&self, prog: &str, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
        if prog.contains('/') {
            return None;
        }
        let exe = SYSTEM_PATH
            .split(':')
            .map(|d| Path::new(d).join(prog))
            .find(|p| p.is_file())?;
        self.exec(&exe, args, env)
    }

    fn run_file(&self, path: &str, args: &[&str]) -> Option<String> {
        let p = Path::new(path);
        if !p.is_absolute() || !p.is_file() {
            return None;
        }
        self.exec(p, args, &[])
    }

    fn run_archiver(
        &self,
        path: &str,
        args: &[&str],
        env: &[(String, String)],
        asks: bool,
    ) -> Result<String, String> {
        archiver_said(path, args, env, asks, None)
    }

    fn read_archiver(
        &self,
        path: &str,
        args: &[&str],
        env: &[(String, String)],
        asks: bool,
        to: &mut dyn FnMut(&[u8]),
    ) -> Result<(), String> {
        let argv: Vec<String> = std::iter::once(&path)
            .chain(args)
            .map(ToString::to_string)
            .collect();
        crate::luksfetch::run_dump_to(&argv, env, !asks, asks, LISTING_LIMIT, to)
            .map_err(why_failed)
    }

    fn ask_archiver(
        &self,
        path: &str,
        args: &[&str],
        env: &[(String, String)],
    ) -> Result<String, String> {
        let limit = ANSWER_LIMIT.min(self.timeout);
        archiver_said(path, args, env, false, Some(limit))
    }

    fn run_any(&self, prog: &str, args: &[&str]) -> Option<String> {
        if prog.contains('/') {
            return None;
        }
        let exe = SYSTEM_PATH
            .split(':')
            .map(|d| Path::new(d).join(prog))
            .find(|p| p.is_file())?;
        self.exec_status(&exe, args, &[]).map(|(out, _)| out)
    }

    fn run_code(&self, prog: &str, args: &[&str]) -> Option<(String, i32)> {
        if prog.contains('/') {
            return None;
        }
        let exe = SYSTEM_PATH
            .split(':')
            .map(|d| Path::new(d).join(prog))
            .find(|p| p.is_file())?;
        let (out, st) = self.exec_full(&exe, args, &[])?;
        st.code().map(|c| (out, c))
    }

    fn run_both(&self, prog: &str, args: &[&str]) -> Option<(String, String)> {
        if prog.contains('/') {
            return None;
        }
        let exe = SYSTEM_PATH
            .split(':')
            .map(|d| Path::new(d).join(prog))
            .find(|p| p.is_file())?;
        let (out, err, st) = self.exec_streams(&exe, args, &[], true, false)?;
        st.success().then_some((out, err))
    }

    fn run_said(&self, prog: &str, args: &[&str], limit: Duration) -> Option<(i32, String)> {
        if prog.contains('/') {
            return None;
        }
        let exe = SYSTEM_PATH
            .split(':')
            .map(|d| Path::new(d).join(prog))
            .find(|p| p.is_file())?;
        let (out, err, st) = Self { timeout: limit }.exec_streams(&exe, args, &[], true, true)?;
        st.code().map(|c| (c, out + &err))
    }

    fn run_slow(&self, prog: &str, args: &[&str]) -> Result<String, String> {
        if !self.installed(prog) {
            return Err("isn't installed".into());
        }
        let slow = Self {
            timeout: self.timeout * SLOW,
        };
        let start = Instant::now();
        match slow.run_code(prog, args) {
            Some((out, 0)) => Ok(out),
            Some((_, n)) => Err(format!("failed (exit status {n})")),
            None if start.elapsed() >= slow.timeout => Err(format!(
                "gave no answer within {} s",
                slow.timeout.as_secs_f32()
            )),
            None => Err("failed".into()),
        }
    }

    fn run_within(&self, prog: &str, args: &[&str], limit: Duration) -> Option<String> {
        Self { timeout: limit }.run(prog, args)
    }

    fn installed(&self, prog: &str) -> bool {
        !prog.contains('/')
            && SYSTEM_PATH
                .split(':')
                .any(|d| Path::new(d).join(prog).is_file())
    }

    fn time_limit(&self) -> Duration {
        self.timeout
    }

    fn hold_signals(&self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new(HeldSignals::hold()))
    }

    fn stopped(&self) -> Option<i32> {
        stop_signal()
    }
}

/// `Runner::run_archiver` for real, for as long as LIMIT where there is one.
fn archiver_said(
    path: &str,
    args: &[&str],
    env: &[(String, String)],
    asks: bool,
    limit: Option<Duration>,
) -> Result<String, String> {
    let argv: Vec<String> = std::iter::once(&path)
        .chain(args)
        .map(ToString::to_string)
        .collect();
    crate::luksfetch::run_dump_within(&argv, env, MAX_STDOUT, !asks, asks, limit)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(why_failed)
}

fn why_failed(e: crate::luksfetch::DumpFailed) -> String {
    match e {
        crate::luksfetch::DumpFailed::Fetch { why, .. }
        | crate::luksfetch::DumpFailed::TooBig(why) => why,
    }
}

impl RealRunner {
    fn exec(&self, exe: &Path, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
        match self.exec_status(exe, args, env)? {
            (out, true) => Some(out),
            _ => None,
        }
    }

    /// Standard output, and whether it exited 0 (None: it couldn't run, or
    /// ran out of time).  ENV's variables are set after PATH and `LC_ALL`.
    fn exec_status(&self, exe: &Path, args: &[&str], env: &[(&str, &str)]) -> Option<(String, bool)> {
        self.exec_full(exe, args, env).map(|(out, st)| (out, st.success()))
    }

    /// Standard output, and its exit status (None: it couldn't run, or ran
    /// out of time).  ENV's variables are set after PATH and `LC_ALL`.
    fn exec_full(&self, exe: &Path, args: &[&str], env: &[(&str, &str)]) -> Option<(String, std::process::ExitStatus)> {
        self.exec_streams(exe, args, env, false, false)
            .map(|(out, _, st)| (out, st))
    }

    /// `exec_full`, with its standard error between the two when `KEEP_ERR`
    /// (else that goes to /dev/null, and is empty here).  Each stream has a
    /// thread and the cap of its own.
    fn exec_streams(
        &self,
        exe: &Path,
        args: &[&str],
        env: &[(&str, &str)],
        keep_err: bool,
        own_group: bool,
    ) -> Option<(String, String, std::process::ExitStatus)> {
        let (reader, rx) = read_aside().ok()?;
        let errs = if keep_err {
            Some(read_aside().ok()?)
        } else {
            None
        };
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .env("PATH", SYSTEM_PATH)
            .env("LC_ALL", "C")
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(if keep_err {
                Stdio::piped()
            } else {
                Stdio::null()
            });
        if own_group {
            // A Ctrl-C goes to the terminal's whole process group.
            std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        }
        let mut child = cmd.spawn().ok()?;
        reader.with(child.stdout.take());
        let err_rx = errs.map(|(reader, rx)| {
            reader.with(child.stderr.take());
            rx
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if start.elapsed() < self.timeout => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    // A process asleep in the kernel outlives SIGKILL until
                    // it wakes, maybe never (illumos' diskinfo -Hp in the
                    // rescuer, cinqcent 2026-11-21: two hours, until the
                    // test's own time limit): waited for a moment only, and
                    // left behind.  Its reader thread is left too.
                    let _ = child.kill();
                    let gone = Instant::now();
                    while !matches!(child.try_wait(), Ok(Some(_))) && gone.elapsed() < KILL_GRACE {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    break None;
                }
            }
        };
        let st = status?;
        // Its output ends when the pipe closes: a process it left in the
        // background with the pipe open (or one stuck as above) gets what's
        // left of the time limit, then the command counts as timed out.
        let text = |rx: std::sync::mpsc::Receiver<Vec<u8>>| {
            let out = rx
                .recv_timeout(self.timeout.saturating_sub(start.elapsed()).max(KILL_GRACE))
                .ok()?;
            // More than the cap: the command fails, rather than give a
            // listing cut short as if it were whole.
            (out.len() as u64 <= MAX_STDOUT).then(|| String::from_utf8_lossy(&out).into_owned())
        };
        let out = text(rx)?;
        let err = match err_rx {
            Some(rx) => text(rx)?,
            None => String::new(),
        };
        Some((out, err, st))
    }
}

/// A thread that reads a command's stream, so a chatty command can't block
/// on a full pipe while we wait for it, and what it read, once the stream
/// ends.  Capped so a runaway tool cannot OOM: a byte past the cap, so
/// output cut short is known as such.
#[allow(clippy::type_complexity)]
fn read_aside<P: Read + Send + 'static>()
-> std::io::Result<(Aside<P, ()>, std::sync::mpsc::Receiver<Vec<u8>>)> {
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = Aside::new(move |pipe: P| {
        let mut buf = Vec::new();
        let _ = pipe.take(MAX_STDOUT + 1).read_to_end(&mut buf);
        let _ = tx.send(buf);
    })?;
    Ok((reader, rx))
}

/// A thread for one end of a command's pipe, started before the command:
/// a thread the system refuses (no memory, a limit on processes) is then an
/// error with nothing running yet, where `std::thread::spawn` would panic
/// and leave the command to itself.
pub(crate) struct Aside<P, R> {
    pipe: std::sync::mpsc::Sender<P>,
    thread: std::thread::JoinHandle<Option<R>>,
}

impl<P: Send + 'static, R: Send + 'static> Aside<P, R> {
    /// A thread that waits for the pipe WORK is for.
    pub(crate) fn new(work: impl FnOnce(P) -> R + Send + 'static) -> std::io::Result<Self> {
        let (pipe, theirs) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new().spawn(move || theirs.recv().ok().map(work))?;
        Ok(Self { pipe, thread })
    }

    /// Gives it PIPE; its result is None without one.
    pub(crate) fn with(self, pipe: Option<P>) -> std::thread::JoinHandle<Option<R>> {
        if let Some(p) = pipe {
            let _ = self.pipe.send(p);
        }
        self.thread
    }
}

/// The most standard output `RealRunner` takes from a command, and the most
/// standard error where that is kept (`run_both`): one that prints more fails.
const MAX_STDOUT: u64 = 64 << 20;

/// The largest file `Sys::read_bytes` (and `read`) reads whole.
pub const READ_MAX: u64 = 128 << 20;

/// Dump's run directory: `Sys::with_ro_mount`'s mounts are made under it.
pub const RUN_DIR: &str = "/run/bko-holt";

/// The warnings of a `Sys::with_ro_mount`, verbatim as each caller words
/// them.
pub struct RoMountWords {
    /// When AT can't be made: ": " and the error follow it.
    pub cant_make: String,
    /// When the mount fails.
    pub mount_failed: String,
    /// When the umount fails (AT is left mounted).
    pub still_mounted: String,
}

/// The waits between a `RoMounted`'s umounts, in milliseconds: a mount just
/// made can answer EBUSY for a moment though nothing of dump's holds it
/// (`SteamOS`'s other efi partition, on the first dump after a boot).
const UMOUNT_WAITS_MS: &[u64] = if cfg!(test) {
    &[1, 1, 1, 1, 1]
} else {
    &[100, 200, 400, 800, 1600]
};

/// No umount is tried again once this long has gone: one that hangs until
/// the runner's time limit isn't worth five more.
const UMOUNT_GIVE_UP: Duration = if cfg!(test) {
    Duration::from_millis(500)
} else {
    Duration::from_secs(10)
};

/// A `Sys::with_ro_mount`'s mount, unmounted (and AT removed) when dropped:
/// when F returns, or when it panics.  A umount that fails is tried again
/// (`UMOUNT_WAITS_MS`) before it's said; never detached lazily, which would
/// hide a filesystem still held.
struct RoMounted<'a> {
    sys: &'a Sys,
    at: &'a str,
    still_mounted: &'a str,
}

impl Drop for RoMounted<'_> {
    fn drop(&mut self) {
        let start = Instant::now();
        let mut waits = UMOUNT_WAITS_MS.iter();
        loop {
            if self.sys.run("umount", &[self.at]).is_some() {
                let _ = std::fs::remove_dir(self.sys.p(self.at));
                return;
            }
            match waits.next() {
                Some(ms) if start.elapsed() < UMOUNT_GIVE_UP => {
                    std::thread::sleep(Duration::from_millis(*ms));
                }
                _ => break,
            }
        }
        self.sys.warn(self.still_mounted);
    }
}

/// Whether NAME is safe as one path component under `RUN_DIR`: not empty,
/// and only ASCII letters, digits and the bytes in EXTRA.
pub fn safe_name(name: &str, extra: &[u8]) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

/// Whether NAME is a name LVM itself would give a volume group, logical
/// volume or physical volume (lvm2's `validate_name`, without its reserved
/// words): 1 to 127 bytes of ASCII letters, digits and `+_.-`, not `.` or
/// `..`, and not starting with `-`.  So it is one path component under
/// `RUN_DIR`, and never read as an option.
pub fn safe_lvm_name(name: &str) -> bool {
    name.len() <= 127
        && name != "."
        && name != ".."
        && !name.starts_with('-')
        && safe_name(name, b"+_.-")
}

/// Whether ID is one LVM reads (lvm2's `id_read_format`) for a volume group,
/// physical volume or logical volume: 32 ASCII letters, digits, `!` and `#`
/// (LVM makes none with the last two, but takes them), hyphens not counted.
pub fn safe_lvm_id(id: &str) -> bool {
    id.bytes().filter(|&b| b != b'-').count() == 32 && safe_name(id, b"-!#")
}

/// Whether NAME can be a device-mapper or md name bko-holt puts in a path
/// (`/dev/mapper/NAME`, `/dev/md/NAME`) and in argv: 1 to 127 bytes (the
/// kernel's `DM_NAME_LEN` with its NUL), not `.` or `..`, no `/` or control
/// byte, and not starting with `-`.  Any other byte (`:`, a space, UTF-8) is
/// the source's and stays (a mapping's node has `dm_escaped`'s name).
pub fn safe_dev_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 127
        && name != "."
        && name != ".."
        && !name.starts_with('-')
        && !name.bytes().any(|b| b == b'/' || b.is_ascii_control())
}

/// The name device-mapper gives the mapping NAME, in the kernel
/// (`/sys/block/dm-N/dm/name`) and for its node under /dev/mapper:
/// libdevmapper, which cryptsetup and dmsetup name it through, writes every
/// byte but ASCII letters, digits and `#+-.:=@_` as `\xNN`, and takes a NAME
/// with a `\x` in it as written so already.
pub fn dm_escaped(name: &str) -> String {
    if name.contains("\\x") {
        return name.to_string();
    }
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if dm_plain(b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("\\x{b:02x}"));
        }
    }
    out
}

/// Whether device-mapper keeps the byte B of a name as it is.
fn dm_plain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"#+-.:=@_".contains(&b)
}

/// Whether `cryptsetup open` takes NAME for a LUKS container's mapping: a
/// `safe_dev_name` that is at most 127 bytes once escaped (`dm_escaped`),
/// and hasn't both a `\xNN` and a byte still to escape.  The mapping's UUID
/// ends in NAME, after 45 bytes: cryptsetup cuts it to 128, and it may be
/// no longer once escaped.  So NAME's first 83 bytes must fit in 83 when
/// escaped: 10 Cyrillic letters do (80), 11 don't (88).
pub fn safe_luks_name(name: &str) -> bool {
    // B's length once escaped; None where libdevmapper refuses it.
    let escaped = |b: &[u8]| -> Option<usize> {
        let (mut len, mut done, mut left, mut rest) = (0, false, false, b);
        while let [c, after @ ..] = rest {
            if rest.starts_with(br"\x") {
                rest = rest.get(4..)?;
                done = true;
                len += 4;
            } else {
                rest = after;
                left |= !dm_plain(*c);
                len += if dm_plain(*c) { 1 } else { 4 };
            }
        }
        (!(done && left)).then_some(len)
    };
    let b = name.as_bytes();
    safe_dev_name(name)
        // Escaped twice, to libdevmapper.
        && !name.contains(r"\x5cx")
        && escaped(b).is_some_and(|n| n <= 127)
        && escaped(&b[..b.len().min(83)]).is_some_and(|n| n <= 83)
}

/// Whether NAME is a name ZFS itself would give a pool (OpenZFS's
/// `pool_namecheck`, without its reserved words and length limit): a letter,
/// then ASCII letters, digits, blanks and `-_.:`.  So it is one path
/// component, and never read as an option.
pub fn safe_pool_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic()) && safe_name(name, b"-_.: ")
}

/// Whether ID is a pool's ID (its GUID) as zpool prints it: a decimal number
/// of 64 bits, digits only.
pub fn is_pool_id(id: &str) -> bool {
    id.bytes().all(|b| b.is_ascii_digit()) && id.parse::<u64>().is_ok()
}

/// Whether NAME is a name ZFS itself would give a filesystem or volume
/// (OpenZFS's `entity_namecheck`): its pool's, then parts of the same bytes
/// and `%`, none of them empty, `.` or `..`.
pub fn safe_dataset_name(name: &str) -> bool {
    let mut parts = name.split('/');
    parts.next().is_some_and(safe_pool_name)
        && parts.all(|c| c != "." && c != ".." && safe_name(c, b"-_.: %"))
}

/// BUF filled from R as far as it goes; how much was read (less only at
/// the end).
fn fill(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// How long a command killed for running out of time, or its output, is
/// waited for before `RealRunner` gives up on it.
pub(crate) const KILL_GRACE: Duration = Duration::from_secs(2);

/// The dump's two readings of the datasets' own properties
/// (`crate::report::zfs`), as `FakeRunner`'s answers name them: the values,
/// and the names of every dataset and of what is set on it.
pub const ZFS_OWN: &str =
    "zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all";
pub const ZFS_NAMES: &str =
    "zfs get -H -p -t filesystem,volume -s local,received,none -o name,property,source all";

/// Answers from a table, for tests: key "prog arg1 arg2".  A command it
/// has no answer for fails (`run_code`: with the status `exits` gives it,
/// else it couldn't run); a program named by `without` isn't installed.
/// `calls`, every command asked, is shared: a test keeps a clone of it to
/// read once the runner is boxed in a `Sys`.  `envs` the same for each
/// `run_env`'s command and its variables; `act`, when set, is called with
/// them (none for `run`'s) before the answer, as the command's own doings
/// (a test's fake luet writing where its variables, or luet's defaults,
/// point).
#[derive(Default)]
pub struct FakeRunner {
    pub answers: HashMap<String, String>,
    /// What a command says on standard error (`with_stderr`).
    pub errs: HashMap<String, String>,
    pub calls: std::rc::Rc<RefCell<Vec<String>>>,
    pub missing: Vec<String>,
    pub envs: std::rc::Rc<RefCell<Vec<(String, Vec<(String, String)>)>>>,
    #[allow(clippy::type_complexity)]
    pub act: Option<std::rc::Rc<dyn Fn(&str, &[(&str, &str)])>>,
    /// `run_code`'s status for a command with no answer.
    pub exits: HashMap<String, i32>,
    /// The command a Ctrl-C comes with (`Runner::stopped`).
    pub stop_at: Option<String>,
}

impl FakeRunner {
    /// The command recorded in `calls`, `act` called as it (with ENV), and
    /// its answer: `run`'s and `run_env`'s one way, so a command moved from
    /// one to the other acts the same.
    fn answer(&self, prog: &str, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
        let key = fake_key(prog, args);
        self.calls.borrow_mut().push(key.clone());
        if !self.installed(prog) {
            return None;
        }
        if let Some(act) = &self.act {
            act(&key, env);
        }
        let own = || (key == ZFS_NAMES).then(|| self.zfs_names()).flatten();
        self.answers.get(&key).cloned().or_else(own)
    }

    /// CMD fails with STATUS (for `run_code`; `run` says None).
    pub fn exits(mut self, cmd: &str, status: i32) -> Self {
        self.exits.insert(cmd.to_string(), status);
        self
    }

    pub fn with(mut self, cmd: &str, out: &str) -> Self {
        self.answers.insert(cmd.to_string(), out.to_string());
        self
    }

    /// CMD exits 0 with nothing on standard output and ERR on standard
    /// error, which only `run_both` sees: `run` says "", as `RealRunner`'s.
    pub fn with_stderr(mut self, cmd: &str, err: &str) -> Self {
        self.errs.insert(cmd.to_string(), err.to_string());
        self.with(cmd, "")
    }

    /// The datasets' own properties: OWN, what `zfs get -H -s
    /// local,received -o name,property,value,source all` prints, four fields
    /// a line (no value holding a tab or a newline).  The dump also asks for
    /// the names alone (`ZFS_NAMES`), which are told from OWN and from the
    /// `zfs list` the table has when it's asked, unless it has their answer.
    pub fn with_zfs_props(self, own: &str) -> Self {
        self.with(ZFS_OWN, own)
    }

    /// `ZFS_NAMES`'s answer that goes with the table's `zfs list` and
    /// `ZFS_OWN`: a line for each dataset's type, which every one has and
    /// none sets, then one for each of its own properties.
    fn zfs_names(&self) -> Option<String> {
        let list = self.answers.iter().find(|(k, _)| k.starts_with("zfs list -H -p "))?.1;
        let own: Vec<[&str; 3]> = self
            .answers
            .get(ZFS_OWN)
            .map_or("", String::as_str)
            .lines()
            .map(|l| match l.split('\t').collect::<Vec<_>>()[..] {
                [n, p, _, s] => [n, p, s],
                _ => panic!("not four fields: {l:?} (give the answer to {ZFS_NAMES} too)"),
            })
            .collect();
        let of = |ds: &str| -> String {
            own.iter().filter(|o| o[0] == ds).map(|o| o.join("\t") + "\n").collect()
        };
        let mut names = String::new();
        for ds in list.lines().filter_map(|l| l.split('\t').next()) {
            names.extend([ds, "\ttype\t-\n", &of(ds)]);
        }
        Some(names)
    }

    /// PROG isn't installed: every run of it fails, and `installed` says so.
    pub fn without(mut self, prog: &str) -> Self {
        self.missing.push(prog.to_string());
        self
    }
}

/// A command as `FakeRunner`'s answers name it: a descriptor of ours
/// (`crate::lukscopy`'s private copy) is /proc/PID/fd/N.
fn fake_key(prog: &str, args: &[&str]) -> String {
    let ours = format!("/proc/{}/fd/", std::process::id());
    std::iter::once(prog)
        .chain(args.iter().map(|a| if a.starts_with(&ours) { "/proc/PID/fd/N" } else { *a }))
        .collect::<Vec<_>>()
        .join(" ")
}

impl Runner for FakeRunner {
    fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
        self.answer(prog, args, &[])
    }

    fn run_env(&self, prog: &str, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
        let key = fake_key(prog, args);
        self.envs.borrow_mut().push((
            key,
            env.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
        ));
        self.answer(prog, args, env)
    }

    fn run_code(&self, prog: &str, args: &[&str]) -> Option<(String, i32)> {
        let key = fake_key(prog, args);
        match self.run(prog, args) {
            Some(o) => Some((o, 0)),
            None => self.exits.get(&key).map(|&c| (String::new(), c)),
        }
    }

    fn run_both(&self, prog: &str, args: &[&str]) -> Option<(String, String)> {
        let err = self.errs.get(&fake_key(prog, args)).cloned();
        self.run(prog, args).map(|o| (o, err.unwrap_or_default()))
    }

    fn installed(&self, prog: &str) -> bool {
        !self.missing.iter().any(|m| m == prog)
    }

    /// Only for a command `exits` names.
    fn no_answer_fails(&self, prog: &str, args: &[&str]) -> bool {
        let key = std::iter::once(prog)
            .chain(args.iter().copied())
            .collect::<Vec<_>>()
            .join(" ");
        self.exits.contains_key(&key)
    }

    fn stopped(&self) -> Option<i32> {
        let at = self.stop_at.as_ref()?;
        self.calls.borrow().contains(at).then_some(SIGINT)
    }
}

/// The installed system the dump describes when it runs chrooted into one
/// `bko-holt source open` mounted from the rescue stick
/// (docs/design/stick-stacks.md, step S3), not on the running system:
/// what the stick's own boot shows (its hostname, its firmware variables,
/// the opener's altroot in the ZFS mountpoints) is then not the machine's,
/// and the dump reads those from the disks instead.  None on the running
/// system, whose dump this never changes (`crate::source::chrooted_source`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceChroot {
    /// The altroot the opener mounted the system at, as the stick sees it
    /// (/mnt/bko-src): the pools' altroot, which their datasets' mountpoints
    /// carry.
    pub altroot: String,
    /// The upper directory of the installed system's /etc overlay, relative
    /// to its root (`ABRoot`'s var/lib/abroot/etc/LABEL), which the running
    /// system mounts over /etc and the opener doesn't: the dump reads /etc
    /// through it as the running system would (`Sys::p`).
    pub etc_upper: Option<String>,
    /// The ESPs the installed system never mounts that the opener mounted
    /// read-only on the stick for the backup, which puts each under
    /// `crate::boot::TREE_ESP_DIR` (docs/design/stick-stacks.md, D9, E2):
    /// the dump lists each in boot.esps and `backup_sources` at that path,
    /// reading it on its own mount.
    pub tree_esps: Vec<TreeEsp>,
    /// The inactive ZFS boot environments' datasets the opener mounted
    /// read-only on the stick for the backup, which puts each under
    /// `crate::zfs_be::BE_DIR` (F6, the user 2026-12-16): the dump takes
    /// them for unmounted, as the running system has them, and lists each
    /// BE as a backup source at its path (`crate::zfs_be`).
    pub tree_bes: Vec<TreeBe>,
}

/// A dataset of an inactive ZFS boot environment of the opened source: its
/// name, its path in the backup (/run/bko-be/NAME[/...], the path the dump's
/// backup source for it has), the options the opener mounted it with, and
/// where it is mounted on the stick, outside the tree (`at`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeBe {
    pub dataset: String,
    pub path: String,
    pub options: String,
    pub at: String,
}

/// An ESP of the opened source that the installed system never mounts:
/// its kernel name (vdb1), its path in the backup (/run/bko-esp/PARTUUID),
/// the options the opener mounted it with, and where it is mounted on the
/// stick, outside the tree (`at`; the backup puts it at its path, E2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeEsp {
    pub dev: String,
    pub path: String,
    pub options: String,
    pub at: String,
}

pub struct Sys {
    root: PathBuf,
    runner: Box<dyn Runner>,
    /// Whether we may read block devices and root-only files (euid 0).
    pub privileged: bool,
    /// Set when the dump runs in a source `bko-holt source open` mounted.
    source: Option<SourceChroot>,
    /// The running system's own root, where the dump runs outside the source
    /// instead of chrooted into it (`with_tree`): `root` is then the tree.
    outside: Option<PathBuf>,
    warnings: RefCell<Vec<String>>,
    /// The LUKS headers the dump has looked at, by node.
    pub(crate) luks_looks: RefCell<HashMap<String, crate::lukscopy::Looked>>,
    /// Why the disks here can't be listed at all (`no_disks`).
    no_disks: RefCell<Option<String>>,
    /// The warnings that say load refuses this dump, each with the load
    /// option that answers it, if one does (`warn_refused`).
    refused: RefCell<Vec<(String, Option<&'static str>)>>,
    /// The kernel's time zone (`sys_tz`'s `tz_minuteswest`, minutes west of
    /// UTC) when this is the running system: Linux's vfat reads and writes
    /// FAT's local-time stamps through it (`crate::report` records it, load
    /// mounts the FAT targets with it).  None for a --sysroot or a test.
    sys_tz: Option<i32>,
    /// dump's --keyboard-desktop: the keyboard section reads the users'
    /// own desktop layouts under their homes (`crate::keyboard`).
    keyboard_desktop: bool,
    /// `tree_handle`'s answers for a --sysroot or a test, by path.
    handles: HashMap<String, crate::ovlorigin::Handle>,
    /// `overlay_upper`'s xattrs for a test, by path and name.
    xattrs: HashMap<String, Vec<(String, Vec<u8>)>>,
    /// The places, and what lies below them, where `look_within` gets no
    /// answer, for a test: a dead NFS server's mount (`with_hung`).
    hung: Vec<String>,
    /// Where `look_beneath` looks, for a test (`with_beneath`).
    beneath: HashMap<String, String>,
    /// False for dump's --sysroot (`Sys::sysroot`), which runs no command:
    /// what only a command could list (luet's packages) or do (a mount, a
    /// LUKS header's backup) is left out, and nothing is made in the tree
    /// for one.
    runs_commands: bool,
    /// `crate::lukskeys::test_key`'s answers, by key file and device: the
    /// dump tries a key file on a LUKS device once, and its record
    /// (`content.key_files`) and `boot.initramfs.dracut_key.opens` both
    /// read that one answer.
    key_tests: RefCell<HashMap<(String, String), crate::lukskeys::KeyTest>>,
    /// How the dump reads a btrfs's trees to measure its subvolumes
    /// (`crate::btrfs_sizes`): the running system's alone, so None for a
    /// --sysroot, a test that gave none, and a dump that measures nothing.
    pub(crate) btrfs_trees: Option<crate::btrfs_sizes::Open>,
    /// How long measuring may still take, all file systems together.
    pub(crate) sizes_left: std::cell::Cell<Duration>,
    /// What the backup said it holds, for load's space check
    /// (`crate::load::space::confirm`).
    pub(crate) space_sums: RefCell<Vec<crate::load::space::Asked>>,
}

impl Sys {
    pub fn new(root: impl Into<PathBuf>, runner: Box<dyn Runner>, privileged: bool) -> Self {
        Self {
            root: root.into(),
            runner,
            privileged,
            source: None,
            outside: None,
            warnings: RefCell::new(Vec::new()),
            luks_looks: RefCell::default(),
            no_disks: RefCell::new(None),
            refused: RefCell::new(Vec::new()),
            sys_tz: None,
            keyboard_desktop: false,
            handles: HashMap::new(),
            xattrs: HashMap::new(),
            hung: Vec::new(),
            beneath: HashMap::new(),
            runs_commands: true,
            key_tests: RefCell::new(HashMap::new()),
            btrfs_trees: None,
            sizes_left: std::cell::Cell::new(crate::btrfs_sizes::LIMIT),
            space_sums: RefCell::new(Vec::new()),
        }
    }

    /// The tree under DIR as dump's --sysroot describes it: its files only,
    /// no command run (a runner that answers none), PRIVILEGED or not.
    pub fn sysroot(dir: impl Into<PathBuf>, privileged: bool) -> Self {
        let mut s = Self::new(dir, Box::new(FakeRunner::default()), privileged);
        s.runs_commands = false;
        s
    }

    /// Whether commands run at all (not under --sysroot: `Sys::sysroot`).
    pub fn runs_commands(&self) -> bool {
        self.runs_commands
    }

    /// The running system, as whoever we are.
    pub fn host() -> Self {
        let mut s = Self::new(
            "/",
            Box::new(RealRunner {
                timeout: TIME_LIMIT,
            }),
            euid() == 0,
        );
        s.sys_tz = kernel_sys_tz();
        s.btrfs_trees = crate::btrfs_sizes::RUNNING;
        s
    }

    /// With no size measured (`crate::btrfs_sizes`, ZFS's `space`): a dump
    /// made only to be compared, or for a bug report.
    pub fn without_sizes(mut self) -> Self {
        self.btrfs_trees = None;
        self.sizes_left.set(Duration::ZERO);
        self
    }

    /// As though the kernel's `sys_tz` were `minuteswest` (tests).
    pub fn with_sys_tz(mut self, minuteswest: Option<i32>) -> Self {
        self.sys_tz = minuteswest;
        self
    }

    /// With dump's --keyboard-desktop: the users' desktop layouts read too.
    pub fn with_keyboard_desktop(mut self, on: bool) -> Self {
        self.keyboard_desktop = on;
        self
    }

    /// As though a look at ABS, or below it, got no answer within the time
    /// limit (`look_within`; tests).
    #[cfg(test)]
    pub(crate) fn with_hung(mut self, abs: &str) -> Self {
        self.hung.push(abs.to_string());
        self
    }

    /// As though DIR were the directory under what is mounted at ABS (tests).
    #[cfg(test)]
    pub(crate) fn with_beneath(mut self, abs: &str, dir: &str) -> Self {
        self.beneath.insert(abs.to_string(), dir.to_string());
        self
    }

    /// As though `tree_handle` found H at ABS (tests).
    pub fn with_handle(mut self, abs: &str, h: crate::ovlorigin::Handle) -> Self {
        self.handles.insert(abs.to_string(), h);
        self
    }

    /// The file handle (`name_to_handle_at(2)`) of REL in the filesystem
    /// mounted at BASE, as that filesystem alone has it: what is mounted
    /// over BASE/REL on the running system isn't what is named
    /// (`crate::ovlorigin::handle_beneath`).  Under a --sysroot, BASE is
    /// looked for there, and only a filesystem really mounted at it (the
    /// host's /proc/self/mountinfo) is asked: a tree copied into a directory
    /// has handles of the copy's filesystem.  None unprivileged and in a
    /// test (unless `with_handle` gave one), and, with a warning, where the
    /// kernel can't say.
    pub fn tree_handle(&self, base: &str, rel: &str) -> Option<crate::ovlorigin::Handle> {
        if self.root != Path::new("/") {
            let abs = format!("{}/{rel}", base.trim_end_matches('/'));
            if let Some(h) = self.handles.get(&abs) {
                return Some(h.clone());
            }
            if !self.privileged {
                return None;
            }
            let joined = self.root.join(base.trim_start_matches('/'));
            return mounted_at(&joined)
                .then(|| self.handle_or_warn(&joined, base, rel))
                .flatten();
        }
        if !self.privileged {
            return None;
        }
        self.handle_or_warn(Path::new(base), base, rel)
    }

    /// `crate::ovlorigin::handle_beneath`'s answer for REL in the filesystem
    /// mounted at AT (BASE as the dump has it); None, with a warning, when
    /// it fails: the dump then has no `etc_handle` for the slot, and load
    /// can't tell that its /etc upper root's origin named this directory.
    fn handle_or_warn(&self, at: &Path, base: &str, rel: &str) -> Option<crate::ovlorigin::Handle> {
        match crate::ovlorigin::handle_beneath(at, rel) {
            Ok(h) => Some(h),
            Err(e) => {
                self.warn(format!(
                    "{}/{rel}'s file handle couldn't be read ({e}): none is recorded (etc_handle), so load leaves the trusted.overlay.origin of the /etc upper root over it, if it has one, naming the source's inode, and the restored slot's /etc overlay then may not mount (ESTALE)",
                    base.trim_end_matches('/')
                ));
                None
            }
        }
    }

    /// As though the file at ABS had the xattr NAME, V (tests: a test
    /// can't set trusted.*).
    pub fn with_xattr(mut self, abs: &str, name: &str, v: &[u8]) -> Self {
        self.xattrs
            .entry(abs.to_string())
            .or_default()
            .push((name.to_string(), v.to_vec()));
        self
    }

    /// The entries below the overlay upper directory UPPER that carry a
    /// `trusted.overlay.origin`, with their lower paths, the walk's errors
    /// and when it started (`crate::ovlorigin::read_upper`; under a
    /// --sysroot, UPPER there).  None unprivileged (trusted.* can't be
    /// read) or where UPPER can't be read or isn't a directory (a
    /// warning); a test reads `with_xattr`'s, when it gave some.  A
    /// missing UPPER (ENOENT) is an empty walk (`absent`: no warning, a
    /// fresh install's other slot has none until it boots; the dump notes
    /// it in the slot's record).  The walk's errors are a warning.
    pub fn overlay_upper(&self, upper: &str) -> Option<crate::ovlorigin::UpperWalk> {
        let path = if self.root == Path::new("/") {
            PathBuf::from(upper)
        } else {
            self.root.join(upper.trim_start_matches('/'))
        };
        let walk = if self.root != Path::new("/") && !self.xattrs.is_empty() {
            let get = |p: &Path, n: &std::ffi::CStr| -> std::io::Result<Option<Vec<u8>>> {
                let abs = format!("/{}", p.strip_prefix(&self.root).unwrap_or(p).display());
                let n = n.to_string_lossy();
                Ok(self
                    .xattrs
                    .get(&abs)
                    .and_then(|v| v.iter().find(|(k, _)| *k == n))
                    .map(|(_, v)| v.clone()))
            };
            crate::ovlorigin::walk_upper(&path, &get)
        } else if self.privileged {
            crate::ovlorigin::read_upper(&path)
        } else {
            return None;
        };
        let walk = match walk {
            Ok(w) => w,
            Err(e) => {
                self.warn(format!(
                    "{upper} couldn't be read for its entries' trusted.overlay.origin: {e}"
                ));
                return None;
            }
        };
        if let Some(first) = walk.errors.first() {
            self.warn(format!(
                "{} entries below {upper} couldn't be read for their trusted.overlay.origin (first: {first}): load leaves those as they are, and the dump counts them (etc_origins_walk_errors)",
                walk.errors.len()
            ));
        }
        Some(walk)
    }

    /// Of ENTRIES (`overlay_upper`), those whose origin is the handle of
    /// the lower file at their lower path below REL in the filesystem
    /// mounted at BASE, as that filesystem alone has it
    /// (`crate::ovlorigin::pair_lower`; UUID: its partition's), with the
    /// entries left unpaired and why.  None where the handles can't be read, as
    /// `tree_handle` (unprivileged, or under a --sysroot whose BASE isn't
    /// mounted there: silently), or where the lower couldn't be opened (a
    /// warning, as the walk's errors are); a test pairs with
    /// `with_handle`'s (by the lower file's path), when it gave some.
    pub fn overlay_pair(
        &self,
        entries: &[crate::ovlorigin::Entry],
        base: &str,
        rel: &str,
        uuid: Option<[u8; 16]>,
    ) -> Option<(
        Vec<crate::ovlorigin::Paired>,
        Vec<crate::ovlorigin::Unpaired>,
    )> {
        let dir = format!("{}/{rel}", base.trim_end_matches('/'));
        let (p, n, errs) = if self.root == Path::new("/") {
            if !self.privileged {
                return None;
            }
            self.pair_or_warn(entries, Path::new(base), rel, uuid, &dir)?
        } else if !self.handles.is_empty() {
            let look = |lp: &Path| -> std::io::Result<crate::ovlorigin::Found> {
                let abs = format!("{dir}/{}", lp.display());
                let Some(h) = self.handles.get(&abs) else {
                    return Ok(None);
                };
                let md = std::fs::symlink_metadata(self.root.join(abs.trim_start_matches('/')))?;
                Ok(Some((
                    h.clone(),
                    crate::ovlorigin::Kind::of(md.file_type()),
                    (0, 0),
                )))
            };
            crate::ovlorigin::pair(entries, &look, &uuid.into_iter().collect::<Vec<_>>())
        } else {
            let joined = self.root.join(base.trim_start_matches('/'));
            if !self.privileged || !mounted_at(&joined) {
                return None;
            }
            self.pair_or_warn(entries, &joined, rel, uuid, &dir)?
        };
        if let Some(first) = errs.first() {
            self.warn(format!(
                "{} lower files below {dir} couldn't be looked up to pair the /etc upper's copied-up entries (first: {first}): load leaves those as they are",
                errs.len()
            ));
        }
        Some((p, n))
    }

    /// `crate::ovlorigin::pair_lower`'s answer; None, with a warning naming
    /// DIR (the lower as the dump has it), when it fails: the dump then has
    /// no `etc_origins` for the slot, and load only checks its entries.
    fn pair_or_warn(
        &self,
        entries: &[crate::ovlorigin::Entry],
        base: &Path,
        rel: &str,
        uuid: Option<[u8; 16]>,
        dir: &str,
    ) -> Option<(
        Vec<crate::ovlorigin::Paired>,
        Vec<crate::ovlorigin::Unpaired>,
        Vec<String>,
    )> {
        match crate::ovlorigin::pair_lower(entries, base, rel, uuid) {
            Ok(r) => Some(r),
            Err(e) => {
                self.warn(format!(
                    "{dir} couldn't be opened beneath what is mounted over it to pair the /etc upper's {} copied-up entries with an origin ({e}): none is recorded (etc_origins), so load leaves them all as they are",
                    entries.len()
                ));
                None
            }
        }
    }

    /// Whether the users' desktop layouts are read (--keyboard-desktop).
    pub fn keyboard_desktop(&self) -> bool {
        self.keyboard_desktop
    }

    /// The dump runs chrooted into SOURCE (None: the running system).
    pub fn with_source(mut self, source: Option<SourceChroot>) -> Self {
        self.source = source;
        self
    }

    /// The dump describes the system mounted at ALTROOT from outside it
    /// (`crate::other::tree`, FreeBSD's `dump --altroot`): commands run here,
    /// on this system's devices, and files are read under ALTROOT, a link's
    /// target too.
    pub fn with_tree(mut self, altroot: &str) -> Self {
        let tree = self.root.join(altroot.trim_start_matches('/'));
        self.outside = Some(std::mem::replace(&mut self.root, tree));
        self.source = Some(SourceChroot {
            altroot: altroot.to_string(),
            ..SourceChroot::default()
        });
        self
    }

    /// Where the system that the dump describes from outside is mounted
    /// (`with_tree`), as the running system names it; None when the dump
    /// describes the system it runs in.
    pub fn tree(&self) -> Option<&str> {
        self.outside.as_ref()?;
        self.source.as_ref().map(|s| s.altroot.as_str())
    }

    /// ABS in the tree of a dump from outside (`with_tree`), its links
    /// followed there (the last part's only when FOLLOW): an absolute target
    /// is the tree's own path, and `..` doesn't leave it.
    fn in_tree(&self, abs: &str, follow: bool) -> PathBuf {
        self.root.join(self.words_in_tree(abs, follow).join("/"))
    }

    /// ABS of the tree of a dump from outside, its links followed there, as
    /// the system in the tree names it: /usr/home for /home, a link to it.
    /// ABS itself on the running system.
    pub fn real_in_tree(&self, abs: &str) -> String {
        if self.outside.is_none() {
            return abs.to_string();
        }
        format!("/{}", self.words_in_tree(abs, true).join("/"))
    }

    /// `in_tree`'s path, its parts.
    fn words_in_tree(&self, abs: &str, follow: bool) -> Vec<String> {
        let mut at: Vec<String> = Vec::new();
        let words = |p: &str| -> Vec<String> { p.split('/').rev().map(str::to_string).collect() };
        let mut left = words(abs);
        let mut links = 0;
        while let Some(c) = left.pop() {
            match c.as_str() {
                "" | "." => continue,
                ".." => {
                    at.pop();
                    continue;
                }
                _ => at.push(c),
            }
            if !follow && left.iter().all(|c| c.is_empty() || c == ".") {
                break;
            }
            if let Ok(t) = std::fs::read_link(self.root.join(at.join("/"))) {
                links += 1;
                if links > 32 {
                    at.insert(0, ".bko-holt-link-loop".into());
                    return at;
                }
                let t = t.to_string_lossy();
                if t.starts_with('/') {
                    at.clear();
                } else {
                    at.pop();
                }
                left.extend(words(&t));
            }
        }
        at
    }

    /// The source `bko-holt source open` mounted that the dump runs in;
    /// None on the running system.
    pub fn source(&self) -> Option<&SourceChroot> {
        self.source.as_ref()
    }

    /// Whether the dump is of an opened source, not of the running system.
    pub fn offline_source(&self) -> bool {
        self.source.is_some()
    }

    /// The running kernel's `sys_tz` minutes west of UTC (`hwclock --systz`
    /// sets it, Artix's dinit at every boot): None off Linux, for a
    /// --sysroot, or where it couldn't be read.
    pub fn sys_tz_minuteswest(&self) -> Option<i32> {
        self.sys_tz
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn p(&self, abs: &str) -> PathBuf {
        self.p_at(abs, true, 0)
    }

    /// `p` without following a link that is the path's last part in /etc's
    /// overlay upper: what `readlink` and `exists` look at.
    fn p_nofollow(&self, abs: &str) -> PathBuf {
        self.p_at(abs, false, 0)
    }

    /// `p`, through /etc's overlay (`SourceChroot::etc_upper`, `etc_overlay`).
    /// A link in the upper layer is followed here, as the running system's
    /// kernel would (the last part only when FOLLOW): its target is taken
    /// from the link's directory in /etc, not the upper directory's, and
    /// read through the overlay again; DEPTH counts the links followed.
    fn p_at(&self, abs: &str, follow: bool, depth: u32) -> PathBuf {
        if let Some(out) = &self.outside {
            if abs == "/dev" || abs.starts_with("/dev/") {
                return out.join(abs.trim_start_matches('/'));
            }
            return self.in_tree(abs, follow);
        }
        let plain = || self.root.join(abs.trim_start_matches('/'));
        match self.etc_overlay(abs) {
            None | Some(Layer::Lower) => plain(),
            Some(Layer::Hidden(rel)) => self.root.join(".bko-holt-whiteout").join(rel),
            Some(Layer::Via(next)) if depth < 8 => self.p_at(&next, follow, depth + 1),
            Some(Layer::Via(_)) => plain(),
            Some(Layer::Upper(p)) => match std::fs::read_link(&p) {
                Ok(t) if follow && depth < 8 => {
                    let dir = abs.rsplit_once('/').map_or("", |(d, _)| d);
                    self.p_at(&link_target(dir, &t.to_string_lossy()), true, depth + 1)
                }
                _ => p,
            },
        }
    }

    /// Which layer of /etc's overlay ABS (in /etc) is read from, as the
    /// kernel's overlay would: the upper's file when it has one; hidden
    /// when the upper has a whiteout (a 0:0 character device) for it or a
    /// directory above it, a file above it, or an opaque directory above it
    /// and not it; through a link the upper has for a directory above it,
    /// the path that names (`Layer::Via`); else the lower's.  None when /etc
    /// isn't read through an overlay.
    fn etc_overlay(&self, abs: &str) -> Option<Layer> {
        let (upper, rel) = self.etc_upper_of(abs)?;
        let up = self.source.as_ref()?.etc_upper.as_deref()?;
        let base = self.root.join(up.trim_start_matches('/'));
        let comps: Vec<&str> = rel.split('/').filter(|c| !c.is_empty()).collect();
        if comps.is_empty() {
            return Some(if base.is_dir() {
                Layer::Upper(base)
            } else {
                Layer::Lower
            });
        }
        let mut at = base;
        let mut opaque = false;
        for (i, c) in comps.iter().enumerate() {
            at = at.join(c);
            let last = i + 1 == comps.len();
            match at.symlink_metadata() {
                Ok(m) if is_whiteout(&m) => return Some(Layer::Hidden(rel)),
                Ok(_) if last => return Some(Layer::Upper(upper)),
                Ok(m) if m.file_type().is_symlink() => {
                    let t = std::fs::read_link(&at).ok()?;
                    let dir = format!("/etc/{}", comps[..i].join("/"));
                    let rest = comps[i + 1..].join("/");
                    let to = link_target(dir.trim_end_matches('/'), &t.to_string_lossy());
                    return Some(Layer::Via(format!("{}/{rest}", to.trim_end_matches('/'))));
                }
                Ok(m) if m.is_dir() => opaque = opaque || is_opaque(&at),
                Ok(_) => return Some(Layer::Hidden(rel)),
                Err(_) if opaque => return Some(Layer::Hidden(rel)),
                Err(_) => return Some(Layer::Lower),
            }
        }
        Some(Layer::Lower)
    }

    /// For a path in /etc when /etc is read through an overlay
    /// (`SourceChroot::etc_upper`): the same path in the upper directory,
    /// and the path below /etc.  None otherwise (the running system's
    /// kernel does its own overlay).
    fn etc_upper_of(&self, abs: &str) -> Option<(PathBuf, String)> {
        let up = self.source.as_ref()?.etc_upper.as_deref()?;
        let rel = abs.trim_start_matches('/').strip_prefix("etc")?;
        if !(rel.is_empty() || rel.starts_with('/')) {
            return None;
        }
        let rel = rel.trim_start_matches('/');
        let base = self.root.join(up.trim_start_matches('/'));
        let p = if rel.is_empty() { base } else { base.join(rel) };
        Some((p, rel.to_string()))
    }

    /// The file's bytes; None if it can't be read.  One larger than
    /// `READ_MAX` isn't read either, and that's said in the dump's warnings
    /// rather than passed off as a missing file.
    pub fn read_bytes(&self, abs: &str) -> Option<Vec<u8>> {
        match crate::bytes::read_bounded(&self.p(abs), READ_MAX) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                self.warn(format!("{abs}: larger than {READ_MAX} bytes, so not read"));
                None
            }
            Err(_) => None,
        }
    }

    /// `read_bytes` where a file that can't be read isn't one that isn't
    /// there: Ok(None) without one, Err with why it can't be read (nothing
    /// is warned of here).
    ///
    /// # Errors
    ///
    /// Any failure but that there is no such file.
    pub fn read_or_why(&self, abs: &str) -> Result<Option<Vec<u8>>, String> {
        use std::io::ErrorKind::{NotADirectory, NotFound};
        match crate::bytes::read_bounded(&self.p(abs), READ_MAX) {
            Ok(b) => Ok(Some(b)),
            Err(e) if matches!(e.kind(), NotFound | NotADirectory) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Whether the files at A and B hold the same bytes, read a piece at a
    /// time whatever their size; None if either can't be read.
    pub fn same_bytes(&self, a: &str, b: &str) -> Option<bool> {
        let (mut fa, mut fb) = (
            std::fs::File::open(self.p(a)).ok()?,
            std::fs::File::open(self.p(b)).ok()?,
        );
        if fa.metadata().ok()?.len() != fb.metadata().ok()?.len() {
            return Some(false);
        }
        let (mut ba, mut bb) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
        loop {
            let n = fill(&mut fa, &mut ba).ok()?;
            let m = fill(&mut fb, &mut bb).ok()?;
            if n != m || ba[..n] != bb[..m] {
                return Some(false);
            }
            if n == 0 {
                return Some(true);
            }
        }
    }

    /// A regular file's bytes, at most MAX, from a file a user of the
    /// machine owns (--keyboard-desktop): opened without following a link
    /// in its last part and without waiting (a FIFO or device put in its
    /// place is refused, not waited on), its type checked on the open
    /// file.  None: not such a file, bigger than MAX, or a platform whose
    /// open flags bko-holt doesn't know (review of RT10l).
    pub fn read_user_file(&self, abs: &str, max: u64) -> Option<Vec<u8>> {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(nofollow_nonblock()?)
            .open(self.p(abs))
            .ok()?;
        let m = f.metadata().ok()?;
        if !m.is_file() || m.len() > max {
            return None;
        }
        let mut b = Vec::new();
        f.take(max.saturating_add(1)).read_to_end(&mut b).ok()?;
        (b.len() as u64 <= max).then_some(b)
    }

    pub fn read(&self, abs: &str) -> Option<String> {
        self.read_bytes(abs)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    /// The file's text with surrounding white space removed; None if missing
    /// or empty.
    pub fn read_trim(&self, abs: &str) -> Option<String> {
        let s = self.read(abs)?;
        let s = s.trim();
        (!s.is_empty()).then(|| s.to_string())
    }

    pub fn read_u64(&self, abs: &str) -> Option<u64> {
        self.read_trim(abs)?.parse().ok()
    }

    /// Entry names in a directory, sorted ("naturally": sda2 before sda10).
    /// In /etc read through an overlay (`SourceChroot::etc_upper`): the
    /// lower directory's and the upper's, less the upper's whiteouts.
    pub fn list(&self, abs: &str) -> Vec<String> {
        // (name, whether a whiteout): only looked at in an overlay's upper.
        let names = |p: &Path, wh: bool| -> Vec<(String, bool)> {
            std::fs::read_dir(p)
                .map(|rd| {
                    rd.filter_map(Result::ok)
                        .map(|e| {
                            let w = wh && e.metadata().is_ok_and(|m| is_whiteout(&m));
                            (e.file_name().to_string_lossy().into_owned(), w)
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut v: Vec<String> = match self.etc_overlay(abs) {
            Some(Layer::Upper(upper)) if upper.is_dir() => {
                let up = names(&upper, true);
                let mut all: Vec<String> = if is_opaque(&upper) {
                    Vec::new()
                } else {
                    let lower = self.root.join(abs.trim_start_matches('/'));
                    names(&lower, false)
                        .into_iter()
                        .map(|(n, _)| n)
                        .filter(|n| !up.iter().any(|(u, _)| u == n))
                        .collect()
                };
                all.extend(up.into_iter().filter(|(_, wh)| !wh).map(|(n, _)| n));
                all
            }
            Some(Layer::Hidden(_)) => Vec::new(),
            _ => names(&self.p(abs), false)
                .into_iter()
                .map(|(n, _)| n)
                .collect(),
        };
        v.sort_by(|a, b| natural_cmp(a, b));
        v
    }

    pub fn readlink(&self, abs: &str) -> Option<String> {
        std::fs::read_link(self.p_nofollow(abs))
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    }

    pub fn exists(&self, abs: &str) -> bool {
        self.p_nofollow(abs).symlink_metadata().is_ok()
    }

    pub fn is_dir(&self, abs: &str) -> bool {
        self.p(abs).is_dir()
    }

    pub fn is_file(&self, abs: &str) -> bool {
        self.p(abs).is_file()
    }

    pub fn file_size(&self, abs: &str) -> Option<u64> {
        std::fs::metadata(self.p(abs))
            .ok()
            .filter(std::fs::Metadata::is_file)
            .map(|m| m.len())
    }

    /// A block device (or image) to read on-disk structures from.  Only when
    /// privileged: an unprivileged read would fail anyway, and would leave a
    /// warning per device.
    pub fn open_dev(&self, abs: &str) -> Option<FileSource> {
        self.try_open_dev(abs)?.ok()
    }

    /// `open_dev`, with the error of a device that can't be opened (it is
    /// warned of here too).  None when not privileged.
    pub fn try_open_dev(&self, abs: &str) -> Option<std::io::Result<FileSource>> {
        if !self.privileged {
            return None;
        }
        Some(match FileSource::open(&self.p(abs)) {
            // A BSD's raw disk device seeks to 0 for its end: its size
            // comes from the system's own tools.  The file already open
            // takes it: NetBSD refuses a second open of a block device
            // (/dev/ld1a) while the first is open, and the device would
            // then read as empty.
            Ok(f) if f.size() == 0 => Ok(match crate::other::dev_size(self, abs) {
                Some(n) => f.with_size(n),
                None => f,
            }),
            Ok(f) => Ok(f),
            Err(e) => {
                self.warn(format!("{abs}: {e}"));
                Err(e)
            }
        })
    }

    /// Whether a read of the device ABS, open as SRC, failed so far.  Warned
    /// of here: a dump goes on with what it read.
    pub fn warn_unread(&self, abs: &str, src: &FileSource) -> bool {
        let Some(why) = src.read_error() else {
            return false;
        };
        self.warn(format!(
            "{abs}: {why}: this may leave out something that is on it"
        ));
        true
    }

    /// Partition PART, which starts at byte START of the disk DISK, to read
    /// what it holds now; and the byte it starts at in what was opened.  Its
    /// own node is read, past the page cache (`FileSource::open_now`): the
    /// kernel keeps another cache for DISK, for as long as any partition of
    /// it is in use, and what is written to PART never gets there.  What
    /// either node has yet to write is written first.  With no such node (an
    /// image file's partition) DISK is read.
    pub fn open_part(&self, part: &str, disk: &str, start: u64) -> Option<(FileSource, u64)> {
        if !self.privileged {
            return None;
        }
        // PART last: what a file system mounted from it writes stands.
        self.flush(disk);
        self.flush(part);
        if let Ok(f) = FileSource::open_now(&self.p(part)) {
            return Some((f, 0));
        }
        match FileSource::open_now(&self.p(disk)) {
            Ok(f) => Some((f, start)),
            Err(e) => {
                self.warn(format!("{disk}: {e}"));
                None
            }
        }
    }

    /// Has the kernel write to the disk what NODE, the node of a disk or a
    /// partition, and a file system mounted from it have yet to write, and
    /// empty NODE's page cache.  A warning where that can't be done.  Nothing
    /// is done or said where this kernel has no such device, so that nothing
    /// was written through it: an image file, a partition it doesn't show.
    pub fn flush(&self, node: &str) {
        let name = node.trim_start_matches("/dev/").replace('/', "!");
        if !self.runs_commands || !self.exists(&format!("/sys/class/block/{name}")) {
            return;
        }
        let (why, what) = if !self.installed("blockdev") {
            ("blockdev isn't installed".to_string(), "the disks")
        } else if self.run("blockdev", &["--flushbufs", node]).is_some() {
            return;
        } else if let Err(e) = std::fs::File::open(self.p(node)) {
            (format!("{node} can't be opened ({e})"), node)
        } else {
            (format!("`blockdev --flushbufs {node}` failed"), node)
        };
        self.warn(format!("{why}, so changes to {what} that weren't synced yet may not have been read: run `sync`, then try again"));
    }

    pub fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
        self.runner.run(prog, args)
    }

    /// Runs a system tool that may take up to LIMIT; see
    /// `Runner::run_within`.
    pub fn run_within(&self, prog: &str, args: &[&str], limit: Duration) -> Option<String> {
        self.runner.run_within(prog, args, limit)
    }

    /// As `run`, with ENV's variables set; see `Runner::run_env`.
    pub fn run_env(&self, prog: &str, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
        self.runner.run_env(prog, args, env)
    }

    /// Runs a system tool and keeps its output even when it fails; see
    /// `Runner::run_any`.
    pub fn run_any(&self, prog: &str, args: &[&str]) -> Option<String> {
        self.runner.run_any(prog, args)
    }

    /// `run`, asked once more a moment later when it fails: for a listing of
    /// what is here or in use here, where no answer isn't "nothing".  None:
    /// it isn't installed, or failed or ran out of time twice.
    pub fn ask(&self, prog: &str, args: &[&str]) -> Option<String> {
        self.twice(prog, || self.run(prog, args))
    }

    /// `ask` for a tool that fails to say "none" (OpenBSD's swapctl): None
    /// only when it couldn't run or ran out of time (`run_any`).
    pub fn ask_any(&self, prog: &str, args: &[&str]) -> Option<String> {
        self.twice(prog, || self.run_any(prog, args))
    }

    fn twice(&self, prog: &str, run: impl Fn() -> Option<String>) -> Option<String> {
        run().or_else(|| {
            if !self.runs_commands || !self.installed(prog) {
                return None;
            }
            std::thread::sleep(ASK_AGAIN);
            run()
        })
    }

    /// Runs a system tool and gives its exit status too; see
    /// `Runner::run_code`.
    pub fn run_code(&self, prog: &str, args: &[&str]) -> Option<(String, i32)> {
        self.runner.run_code(prog, args)
    }

    /// Runs a system tool that answers on standard error; see
    /// `Runner::run_both`.
    pub fn run_both(&self, prog: &str, args: &[&str]) -> Option<(String, String)> {
        self.runner.run_both(prog, args)
    }

    /// Runs a system tool that may take up to LIMIT, and keeps its status and
    /// all it said; see `Runner::run_said`.
    pub fn run_said(&self, prog: &str, args: &[&str], limit: Duration) -> Option<(i32, String)> {
        self.runner.run_said(prog, args, limit)
    }

    /// Runs a system tool with a longer time limit, and says why it gave no
    /// answer; see `Runner::run_slow`.
    pub fn run_slow(&self, prog: &str, args: &[&str]) -> Result<String, String> {
        self.runner.run_slow(prog, args)
    }

    /// Runs the program at an absolute path; see `Runner::run_file`.
    pub fn run_file(&self, path: &str, args: &[&str]) -> Option<String> {
        self.runner.run_file(path, args)
    }

    /// Runs load's archiver; see `Runner::run_archiver`.
    pub fn run_archiver(
        &self,
        path: &str,
        args: &[&str],
        env: &[(String, String)],
        asks: bool,
    ) -> Result<String, String> {
        self.runner.run_archiver(path, args, env, asks)
    }

    /// Reads what load's archiver writes; see `Runner::read_archiver`.
    pub fn read_archiver(
        &self,
        path: &str,
        args: &[&str],
        env: &[(String, String)],
        asks: bool,
        to: &mut dyn FnMut(&[u8]),
    ) -> Result<(), String> {
        self.runner.read_archiver(path, args, env, asks, to)
    }

    /// Asks load's archiver; see `Runner::ask_archiver`.
    pub fn ask_archiver(
        &self,
        path: &str,
        args: &[&str],
        env: &[(String, String)],
    ) -> Result<String, String> {
        self.runner.ask_archiver(path, args, env)
    }

    /// Whether a system tool `run` would run is installed; see
    /// `Runner::installed`.
    pub fn installed(&self, prog: &str) -> bool {
        self.runner.installed(prog)
    }

    /// Whether PROG is installed here and doesn't work: ARGS, a question it
    /// can always answer, gets no answer, asked twice (`ask`).
    pub fn fails(&self, prog: &str, args: &[&str]) -> bool {
        self.runs_commands
            && self.installed(prog)
            && self.runner.no_answer_fails(prog, args)
            && self.ask(prog, args).is_none()
    }

    /// The stop signal held back since `hold_signals`, if one came; see
    /// `Runner::stopped`.
    pub fn stopped(&self) -> Option<i32> {
        self.runner.stopped()
    }

    /// See `Runner::hold_signals`: None under a --sysroot.
    pub fn hold_signals(&self) -> Option<Box<dyn std::any::Any>> {
        self.runner.hold_signals()
    }

    pub fn warn(&self, msg: impl Into<String>) {
        let msg = msg.into();
        let mut w = self.warnings.borrow_mut();
        if !w.contains(&msg) {
            w.push(msg);
        }
    }

    pub fn warnings(&self) -> Vec<String> {
        self.warnings.borrow().clone()
    }

    /// The listing of this system's disks gives no answer, WHY saying which:
    /// a dump then stops (`crate::other::dump`), as "none" would be wrong.
    pub fn no_disks(&self, why: impl Into<String>) {
        if self.runs_commands {
            self.no_disks.borrow_mut().get_or_insert(why.into());
        }
    }

    /// What `no_disks` was told.
    pub fn disks_unlisted(&self) -> Option<String> {
        self.no_disks.borrow().clone()
    }

    /// `warn`, for what makes load refuse this dump: also in the layout's
    /// `restore_refused`, which bko-stick-backup shows before it backs up.
    /// ACCEPT is the load option that answers the refusal, if one does.
    pub fn warn_refused(&self, msg: impl Into<String>, accept: Option<&'static str>) {
        let msg = msg.into();
        self.warn(msg.clone());
        let mut r = self.refused.borrow_mut();
        if !r.iter().any(|(m, _)| *m == msg) {
            r.push((msg, accept));
        }
    }

    /// What F returns, and nothing of what it warned of: for what the dump
    /// looks at to decide something, and says where it reports it.
    pub(crate) fn quietly<T>(&self, f: impl FnOnce() -> T) -> T {
        let warnings = self.warnings.borrow().clone();
        let refused = self.refused.borrow().clone();
        let out = f();
        *self.warnings.borrow_mut() = warnings;
        *self.refused.borrow_mut() = refused;
        out
    }

    /// The layout's `restore_refused`; None (no such key) without any.
    pub fn restore_refused(&self) -> Option<Vec<crate::json::Value>> {
        let r = self.refused.borrow();
        (!r.is_empty()).then(|| {
            r.iter()
                .map(|(text, accept)| {
                    crate::json::Obj::new()
                        .set("text", text.as_str())
                        .set("accept", *accept)
                        .build()
                })
                .collect()
        })
    }

    /// The answer `crate::lukskeys::test_key` kept for the key file and
    /// device of ID, when it has tried them.
    pub(crate) fn key_test(&self, id: &(String, String)) -> Option<crate::lukskeys::KeyTest> {
        self.key_tests.borrow().get(id).copied()
    }

    /// Keeps `crate::lukskeys::test_key`'s answer T for ID.
    pub(crate) fn keep_key_test(&self, id: (String, String), t: crate::lukskeys::KeyTest) {
        self.key_tests.borrow_mut().insert(id, t);
    }

    /// F(AT) with DEV (as `mount` takes it) mounted read-only at AT, a
    /// directory dump makes under its run directory (`RUN_DIR`) and removes
    /// after: the one way dump reads a filesystem the running system
    /// doesn't mount (an unmounted ESP, an inactive boot environment, an
    /// `ABRoot` root), unmounted when F returns, or panics.  TY and OPTS
    /// are `mount`'s -t and -o.  None when AT can't be made or the mount
    /// fails, each said in the caller's WORDS; an umount that fails is
    /// said too, and AT is then left in place.
    pub fn with_ro_mount<R>(
        &self,
        ty: &str,
        opts: &str,
        dev: &str,
        at: &str,
        words: &RoMountWords,
        f: impl FnOnce(&str) -> R,
    ) -> Option<R> {
        self.with_mount(ty, opts, dev, at, words, f)
    }

    /// As `with_ro_mount`, with OPTS as given: a read-write mount when
    /// they make one (`bko-holt stick --boot-default`'s of the stick's
    /// config partition, `crate::stick`).  Unmounted, and AT removed, the
    /// same way.  None, unsaid, where no command runs (dump's --sysroot,
    /// `Sys::sysroot`): no mount can be made, and AT isn't made in the tree
    /// the dump describes.
    pub fn with_mount<R>(
        &self,
        ty: &str,
        opts: &str,
        dev: &str,
        at: &str,
        words: &RoMountWords,
        f: impl FnOnce(&str) -> R,
    ) -> Option<R> {
        if !self.runs_commands {
            return None;
        }
        if let Err(e) = std::fs::create_dir_all(self.p(at)) {
            self.warn(format!("{}: {e}", words.cant_make));
            return None;
        }
        if self
            .run("mount", &["-t", ty, "-o", opts, dev, at])
            .is_none()
        {
            self.warn(words.mount_failed.as_str());
            let _ = std::fs::remove_dir(self.p(at));
            return None;
        }
        let _mounted = RoMounted {
            sys: self,
            at,
            still_mounted: &words.still_mounted,
        };
        Some(f(at))
    }

    /// Size, free and available bytes of the filesystem mounted at `abs`,
    /// from statvfs(2) within the runner's time limit: a hard NFS mount to
    /// a dead server, or a hung FUSE daemon, can't hang the dump (it gets
    /// None and a warning instead).
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    pub fn statvfs(&self, abs: &str) -> Option<(u64, u64, u64)> {
        self.usage_within(abs, self.runner.time_limit(), statvfs)
    }

    /// `probe`'s answer for `abs` (under the root), asked on a thread of its
    /// own and waited for at most `limit`.  Past it: None, a warning naming
    /// the mount, and the thread left behind, asleep in the kernel, as
    /// `RealRunner` leaves a stuck child; it dies with the process.
    #[cfg_attr(
        not(all(target_os = "linux", target_pointer_width = "64")),
        allow(dead_code)
    )]
    fn usage_within(
        &self,
        abs: &str,
        limit: Duration,
        probe: fn(&Path) -> Option<(u64, u64, u64)>,
    ) -> Option<(u64, u64, u64)> {
        let path = std::sync::Arc::new(self.p(abs));
        let (tx, rx) = std::sync::mpsc::channel();
        let theirs = std::sync::Arc::clone(&path);
        let spawned = std::thread::Builder::new()
            .name("bko-holt-statvfs".into())
            .spawn(move || {
                let _ = tx.send(probe(&theirs));
            });
        let Ok(handle) = spawned else {
            // No thread to be had: asked here, with no time limit, as
            // before there was one.
            return probe(&path);
        };
        match rx.recv_timeout(limit) {
            Ok(usage) => usage,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                self.warn(format!("{abs}: no answer from statvfs in {} s (a hung NFS or FUSE mount?); its usage is left out", limit.as_secs()));
                None
            }
            // The probe panicked (a bug, not a slow mount): the panic goes
            // on here, as it did when the probe ran on this thread, and the
            // dump doesn't claim the mount didn't answer.
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => match handle.join() {
                Err(panic) => std::panic::resume_unwind(panic),
                Ok(()) => None,
            },
        }
    }

    /// `probe`'s answer for `abs`, waited for at most `limit` (the runner's
    /// where None), as `usage_within` does: a mount can lie below a dead NFS
    /// server's.  None past it, without a word: the caller knows what it
    /// goes without.
    pub(crate) fn look_within<T: Send + 'static>(
        &self,
        abs: &str,
        limit: Option<Duration>,
        probe: impl Fn(&Path) -> T + Copy + Send + 'static,
    ) -> Option<T> {
        // (A test's hung place: no answer, without the wait.)
        let below = |h: &String| {
            abs.strip_prefix(h.as_str())
                .is_some_and(|r| r.is_empty() || r.starts_with('/'))
        };
        if self.hung.iter().any(below) {
            return None;
        }
        let path = self.p(abs);
        let theirs = path.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("bko-holt-look".into())
            .spawn(move || {
                let _ = tx.send(probe(&theirs));
            });
        match spawned {
            Ok(_) => rx
                .recv_timeout(limit.unwrap_or_else(|| self.runner.time_limit()))
                .ok(),
            // No thread to be had: asked here, as `usage_within` does.
            Err(_) => Some(probe(&path)),
        }
    }

    /// `probe`'s answer for the directory under what is mounted at `abs`, by
    /// `ovlorigin::view_beneath`, whose view goes when bko-holt does, if not before.
    /// None, without a word, where it can't be had: under a --sysroot, unprivileged, on
    /// an older kernel; or not within `limit`.
    pub(crate) fn look_beneath<T: Send + 'static>(
        &self,
        abs: &str,
        limit: Duration,
        probe: impl Fn(&Path) -> T + Copy + Send + 'static,
    ) -> Option<T> {
        if self.root != Path::new("/") {
            return self.look_within(self.beneath.get(abs)?, Some(limit), probe);
        }
        #[cfg(target_os = "linux")]
        if self.privileged {
            let look = move |dir: &Path| {
                let (_view, at) = crate::ovlorigin::view_beneath(dir).ok()?;
                Some(probe(&at))
            };
            return self.look_within(abs, Some(limit), look).flatten();
        }
        None
    }

    /// Size, free and available bytes of the filesystem mounted at `abs`:
    /// elsewhere (32-bit Linux), from `df -Pk`.
    #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
    pub fn statvfs(&self, abs: &str) -> Option<(u64, u64, u64)> {
        self.df_usage(abs)
    }

    /// `df -Pk`'s size, free and available bytes for `abs`, run through the
    /// runner like every other tool: from the system directories, with its
    /// time limit, so a hung NFS or FUSE mount can't hang the dump.  No
    /// test of `path.exists()` first: that stat would hang on such a mount
    /// with no time limit, and df fails on a missing path anyway.  The
    /// BSDs' and illumos' dumps ask it for every mount (RT10m), on any
    /// build, so their tests answer through the runner too.  A df that
    /// gets no answer within the limit is said, as statvfs's is: the dump
    /// then took that long, and the mount has no figures.
    pub fn df_usage(&self, abs: &str) -> Option<(u64, u64, u64)> {
        let path = self.p(abs);
        let start = Instant::now();
        let Some(out) = self.run("df", &["-Pk", path.to_str()?]) else {
            let limit = self.runner.time_limit();
            if start.elapsed() >= limit {
                self.warn(format!("{abs}: no answer from df in {} s (a hung NFS or FUSE mount?); its usage is left out", limit.as_secs()));
            }
            return None;
        };
        parse_df_pk(&out)
    }
}

/// `O_NOFOLLOW | O_NONBLOCK`, from each platform's fcntl.h (holt has no
/// libc crate): Linux's differ by architecture.  None elsewhere.
#[allow(clippy::unnecessary_wraps)]
pub(crate) const fn nofollow_nonblock() -> Option<i32> {
    if cfg!(target_os = "linux") {
        let nofollow = if cfg!(any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        )) {
            0o100_000
        } else {
            0o400_000
        };
        Some(nofollow | 0o4000)
    } else if cfg!(any(
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly",
        target_os = "macos"
    )) {
        Some(0x0100 | 0x0004)
    } else if cfg!(any(target_os = "illumos", target_os = "solaris")) {
        Some(0x2_0000 | 0x80)
    } else {
        None
    }
}

/// Whether a filesystem is mounted at P (canonical, so links on the way are
/// resolved as the kernel lists the mount), by this process's
/// /proc/self/mountinfo.
fn mounted_at(p: &Path) -> bool {
    let Ok(c) = std::fs::canonicalize(p) else {
        return false;
    };
    // Another mount's name may hold a byte that isn't UTF-8.
    let Ok(t) = std::fs::read("/proc/self/mountinfo") else {
        return false;
    };
    let t = String::from_utf8_lossy(&t);
    let c = c.to_string_lossy();
    crate::mounts::parse_mountinfo(&t)
        .iter()
        .any(|m| m.target == c)
}

/// An overlayfs whiteout: a character device numbered 0:0.
pub(crate) fn is_whiteout(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    m.file_type().is_char_device() && m.rdev() == 0
}

/// The layer of /etc's overlay a path is read from (`Sys::etc_overlay`).
enum Layer {
    /// The upper directory's file (its path).
    Upper(PathBuf),
    /// Through a link the upper has for a directory above it: this path
    /// (absolute, in the source) instead.
    Via(String),
    /// Not there: whited out, or below an opaque directory (the path below
    /// /etc).
    Hidden(String),
    /// The lower /etc's.
    Lower,
}

/// Whether the directory at P is an overlayfs opaque directory (its
/// `trusted.overlay.opaque` or, for an overlay mounted with userxattr,
/// `user.overlay.opaque` xattr is "y"): the lower layer shows nothing
/// through it.  Off Linux, never.
fn is_opaque(p: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" {
            fn lgetxattr(
                path: *const std::os::raw::c_char,
                name: *const std::os::raw::c_char,
                value: *mut std::os::raw::c_void,
                size: usize,
            ) -> isize;
        }
        let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
            return false;
        };
        for name in [c"trusted.overlay.opaque", c"user.overlay.opaque"] {
            let mut buf = [0u8; 4];
            // SAFETY: C and NAME are NUL-terminated; BUF is writable for
            // its length, which is passed.
            let n = unsafe {
                lgetxattr(
                    c.as_ptr(),
                    name.as_ptr(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                )
            };
            // Exactly "y", as the kernel reads it (a one-byte buffer:
            // a longer value is ERANGE, not opaque).
            if n == 1 && buf[0] == b'y' {
                return true;
            }
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = p;
        false
    }
}

/// Where a link in directory DIR (absolute) with target T points: T if
/// absolute, else T from DIR; `.` and `..` taken out (`lexical_normal`).
fn link_target(dir: &str, t: &str) -> String {
    if t.starts_with('/') {
        lexical_normal(t)
    } else {
        lexical_normal(&format!("{dir}/{t}"))
    }
}

/// ABS with `.` and `..` taken out lexically (`..` above / stays at /).
fn lexical_normal(abs: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for c in abs.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    format!("/{}", out.join("/"))
}

/// Compares names with runs of digits as numbers: "sda2" < "sda10".
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    loop {
        match (x.first(), y.first()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let nx = x.iter().take_while(|c| c.is_ascii_digit()).count();
                let ny = y.iter().take_while(|c| c.is_ascii_digit()).count();
                let (dx, dy) = (&x[..nx], &y[..ny]);
                let tx = dx.iter().skip_while(|&&c| c == b'0').count();
                let ty = dy.iter().skip_while(|&&c| c == b'0').count();
                let o = tx.cmp(&ty).then_with(|| dx[nx - tx..].cmp(&dy[ny - ty..]));
                if o != Ordering::Equal {
                    return o;
                }
                x = &x[nx..];
                y = &y[ny..];
            }
            (Some(c), Some(d)) => {
                if c != d {
                    return c.cmp(d);
                }
                x = &x[1..];
                y = &y[1..];
            }
        }
    }
}

// SAFETY: geteuid(2) has this signature on every target holt builds for,
// takes no arguments, has no preconditions and cannot fail, so it is safe
// to call.
unsafe extern "C" {
    safe fn geteuid() -> u32;
}

pub fn euid() -> u32 {
    geteuid()
}

/// The gettimeofday(2) syscall's number, where holt is built for that
/// architecture (none on the others: `sys_tz` is then not read).
#[cfg(target_os = "linux")]
const SYS_GETTIMEOFDAY: Option<std::os::raw::c_long> = if cfg!(target_arch = "x86_64") {
    Some(96)
} else if cfg!(any(target_arch = "aarch64", target_arch = "riscv64")) {
    Some(169)
} else if cfg!(any(target_arch = "x86", target_arch = "arm")) {
    Some(78)
} else {
    None
};

/// The kernel's `sys_tz.tz_minuteswest`, by the raw gettimeofday syscall:
/// glibc (2.31 on) zeroes the timezone it's given and musl ignores it, so
/// libc's gettimeofday can't say.  None when the call fails or answers
/// what settimeofday(2) would refuse (beyond 15 hours).
#[cfg(target_os = "linux")]
fn kernel_sys_tz() -> Option<i32> {
    use std::os::raw::{c_int, c_long};
    #[repr(C)]
    struct Timezone {
        tz_minuteswest: c_int,
        tz_dsttime: c_int,
    }
    // SAFETY: syscall(2) is variadic, long-numbered and returns long in
    // every Linux libc.
    unsafe extern "C" {
        fn syscall(n: c_long, ...) -> c_long;
    }
    let nr = SYS_GETTIMEOFDAY?;
    let mut tz = Timezone {
        tz_minuteswest: 0,
        tz_dsttime: 0,
    };
    // SAFETY: gettimeofday(NULL, &tz): the kernel skips a NULL timeval and
    // writes only a struct timezone (two ints) through the second pointer,
    // which points at one that lives for the call.
    let rc = unsafe { syscall(nr, std::ptr::null_mut::<u8>(), &mut tz as *mut Timezone) };
    let _ = tz.tz_dsttime;
    (rc == 0 && tz.tz_minuteswest.abs() <= 15 * 60).then_some(tz.tz_minuteswest)
}

#[cfg(not(target_os = "linux"))]
fn kernel_sys_tz() -> Option<i32> {
    None
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn statvfs(path: &Path) -> Option<(u64, u64, u64)> {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int};
    use std::os::unix::ffi::OsStrExt;

    // 64-bit Linux struct statvfs (glibc and musl share the same 112-byte
    // prefix through f_spare/__f_spare; extra trailing padding guards against
    // any libc variant with additional reserved words).
    #[repr(C)]
    struct StatVfs {
        f_bsize: u64,
        f_frsize: u64,
        f_blocks: u64,
        f_bfree: u64,
        f_bavail: u64,
        f_files: u64,
        f_ffree: u64,
        f_favail: u64,
        f_fsid: u64,
        f_flag: u64,
        f_namemax: u64,
        f_spare: [c_int; 6],
        _pad: [u64; 4],
    }
    // SAFETY: the declaration matches libc's statvfs(3) on 64-bit Linux;
    // the call site upholds its pointer requirements.
    unsafe extern "C" {
        fn statvfs(path: *const c_char, buf: *mut StatVfs) -> c_int;
    }
    let c = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut buf = std::mem::MaybeUninit::<StatVfs>::zeroed();
    // SAFETY: c is a valid NUL-terminated path and buf is zero-initialized
    // and at least as large as 64-bit Linux libc's struct statvfs.
    let rc = unsafe { statvfs(c.as_ptr(), buf.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    // SAFETY: buf was zero-initialized (valid for all integer fields) and
    // statvfs succeeded.
    let s = unsafe { buf.assume_init() };
    usage_bytes(s.f_blocks, s.f_bfree, s.f_bavail, s.f_frsize)
}

/// Size, free and available bytes from statvfs's block counts, or None
/// when they can't be a filesystem's: a product past u64, or more free or
/// available blocks than the filesystem has.  A filesystem being written
/// to hard or torn down can say so (bcachefs's free is capacity - used,
/// which underflows); a dump then records no usage for that mount rather
/// than a wrong one (load's fit reads it), and doesn't die on the overflow.
#[cfg_attr(
    not(all(target_os = "linux", target_pointer_width = "64")),
    allow(dead_code)
)]
fn usage_bytes(blocks: u64, bfree: u64, bavail: u64, frsize: u64) -> Option<(u64, u64, u64)> {
    if bfree > blocks || bavail > blocks {
        return None;
    }
    Some((
        blocks.checked_mul(frsize)?,
        bfree.checked_mul(frsize)?,
        bavail.checked_mul(frsize)?,
    ))
}

/// Size, free and available bytes from POSIX `df -Pk` output ("Filesystem
/// 1024-blocks Used Available Capacity Mounted on" and one line), or None
/// when it doesn't say or can't be a filesystem's.  The numbers are the
/// three before the first "NN%" column that follows three numbers, so a
/// filesystem name or mount point with spaces in it doesn't shift them.
fn parse_df_pk(text: &str) -> Option<(u64, u64, u64)> {
    let body: Vec<&str> = text
        .lines()
        .skip(1)
        .flat_map(str::split_whitespace)
        .collect();
    let i = (3..body.len()).find(|&i| {
        body[i].len() > 1
            && body[i].ends_with('%')
            && body[i][..body[i].len() - 1]
                .bytes()
                .all(|b| b.is_ascii_digit())
            && body[i - 3..i].iter().all(|c| c.parse::<u64>().is_ok())
    })?;
    let total_k: u64 = body[i - 3].parse().ok()?;
    let used_k: u64 = body[i - 2].parse().ok()?;
    let avail_k: u64 = body[i - 1].parse().ok()?;
    let total = total_k.checked_mul(1024)?;
    let avail = avail_k.checked_mul(1024)?;
    let free = total.saturating_sub(used_k.saturating_mul(1024)).max(avail);
    (avail <= free && free <= total).then_some((total, free, avail))
}

// ---- signals and limits, for --json's stop (holt-json.md, J7) -------------

/// SIGHUP's, SIGINT's, SIGKILL's and SIGTERM's numbers: the same on every
/// target holt builds for (Linux, the BSDs, illumos; Haiku's are 1, 2 and
/// 15 too, as rescue-tui.md's RT1 read them from its headers, and its
/// signal.h's SIGKILL is 9).
pub const SIGHUP: i32 = 1;
pub const SIGINT: i32 = 2;
pub const SIGQUIT: i32 = 3;
pub const SIGKILL: i32 = 9;
pub const SIGTERM: i32 = 15;
pub const SIGTSTP: i32 = if cfg!(any(target_os = "linux", target_os = "android")) {
    20
} else if cfg!(any(target_os = "illumos", target_os = "solaris")) {
    24
} else {
    18
};

/// The signals that stop a `load --json` (holt-json.md, J7 and open
/// question 6): SIGTERM, and SIGHUP and SIGINT taken the same way.
const STOP_SIGNALS: [i32; 3] = [SIGTERM, SIGHUP, SIGINT];

/// `RLIMIT_CORE`'s number: 4 on Linux, the BSDs and illumos, 0 on Haiku.
const RLIMIT_CORE: std::os::raw::c_int = if cfg!(target_os = "haiku") { 0 } else { 4 };

/// Set by the handler `catch_stop_signals` installs.
static STOP_TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The first of `STOP_SIGNALS` the handler took (0: none yet).
static STOP_SIGNAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// SIGHUP was ignored when load started (`nohup`): `catch_stop_signals`
/// leaves it ignored, and `sigint_to_default` passes that on.
static HUP_IGNORED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// signal(2)'s SIG_IGN.
const SIG_IGN: usize = 1;

// SAFETY: signal(2), kill(2) and setrlimit(2) have these signatures on
// every target holt builds for: a handler is pointer-sized (SIG_DFL is 0,
// SIG_ERR all ones), pid_t is a C int, and setrlimit reads one struct
// rlimit of two rlim_t through its pointer.
unsafe extern "C" {
    fn signal(sig: std::os::raw::c_int, handler: usize) -> usize;
    fn kill(pid: std::os::raw::c_int, sig: std::os::raw::c_int) -> std::os::raw::c_int;
    fn setrlimit(resource: std::os::raw::c_int, rlim: *const [u64; 2]) -> std::os::raw::c_int;
}

/// The stop signals' handler: it only records the first signal and sets
/// the flag, and puts itself back for a platform whose signal(2) resets
/// the handler on delivery (illumos's), so a second one is taken the same
/// way.
extern "C" fn on_stop_signal(sig: std::os::raw::c_int) {
    let _ = STOP_SIGNAL.compare_exchange(
        0,
        sig,
        std::sync::atomic::Ordering::SeqCst,
        std::sync::atomic::Ordering::SeqCst,
    );
    STOP_TAKEN.store(true, std::sync::atomic::Ordering::SeqCst);
    // SAFETY: signal(2) is async-signal-safe, and on_stop_signal is a valid
    // handler for as long as the program runs.
    unsafe {
        signal(
            sig,
            on_stop_signal as extern "C" fn(std::os::raw::c_int) as usize,
        );
    }
}

/// Under --json: SIGTERM, SIGHUP and SIGINT each set a flag
/// (`stop_taken`) instead of ending the process, so a writing run stops
/// between commands (open question 6: a detached load has no terminal to
/// lose, and a Ctrl-C meant for it stops it as SIGTERM does).  The stop's
/// own SIGINT goes to the archiver's process group, never load's (each
/// child has a group of its own under --json), so load never takes its own
/// stop for a second one.  A SIGHUP ignored when load started stays
/// ignored (`nohup bko-holt load ... &`, then a logout: the run goes on),
/// for load and the commands it runs.  Whether every handler went in.
pub fn catch_stop_signals() -> bool {
    STOP_SIGNALS.iter().fold(true, |all, &sig| {
        // SAFETY: on_stop_signal only stores to atomics and calls
        // signal(2), all async-signal-safe; it lives for the whole program.
        let old = unsafe {
            signal(
                sig,
                on_stop_signal as extern "C" fn(std::os::raw::c_int) as usize,
            )
        };
        if sig == SIGHUP && old == SIG_IGN {
            HUP_IGNORED.store(true, std::sync::atomic::Ordering::SeqCst);
            // SAFETY: as above; SIG_IGN has no other precondition.  (A
            // SIGHUP in the instant between is taken as a stop.)
            unsafe {
                signal(sig, SIG_IGN);
            }
        }
        all && old != usize::MAX
    })
}

/// Whether a stop signal has come since `catch_stop_signals`.
pub fn stop_taken() -> bool {
    STOP_TAKEN.load(std::sync::atomic::Ordering::SeqCst)
}

/// The first stop signal taken, if one has been.
pub fn stop_signal() -> Option<i32> {
    stop_taken().then(|| STOP_SIGNAL.load(std::sync::atomic::Ordering::SeqCst))
}

/// The name of the first stop signal taken (`SIGTERM` when none has been,
/// or it isn't one of the three).
pub fn stop_signal_name() -> &'static str {
    signal_name(STOP_SIGNAL.load(std::sync::atomic::Ordering::SeqCst))
}

/// SIG's name, for the stop signals; `SIGTERM` for any other.
pub fn signal_name(sig: i32) -> &'static str {
    match sig {
        SIGHUP => "SIGHUP",
        SIGINT => "SIGINT",
        SIGQUIT => "SIGQUIT",
        _ => "SIGTERM",
    }
}

/// SIGINT and SIGHUP back to their default actions, for a child about to
/// exec (load's `pre_exec` under --json): a load started where they are
/// ignored (a background job of a script, `nohup`) would otherwise pass
/// that on, and the stop's SIGINT would never reach the archiver.  (A
/// caught signal goes back to its default at exec by itself.)  SIGHUP
/// stays ignored when load's is (`HUP_IGNORED`, `nohup`).
/// Async-signal-safe.
pub fn sigint_to_default() {
    for sig in [SIGINT, SIGHUP] {
        if sig == SIGHUP && HUP_IGNORED.load(std::sync::atomic::Ordering::SeqCst) {
            continue;
        }
        // SAFETY: signal(2) with SIG_DFL (0) is async-signal-safe and has
        // no other precondition.
        unsafe {
            signal(sig, 0);
        }
    }
}

/// `HeldSignals`' handler: as `on_stop_signal`, but a SIGINT once a stop
/// signal has been taken ends the process.
extern "C" fn on_held_signal(sig: std::os::raw::c_int) {
    use std::sync::atomic::Ordering::SeqCst;
    if sig == SIGINT && STOP_TAKEN.load(SeqCst) {
        crate::tty::put_back();
        die_of_raw(sig);
        return;
    }
    let _ = STOP_SIGNAL.compare_exchange(0, sig, SeqCst, SeqCst);
    STOP_TAKEN.store(true, SeqCst);
    // SAFETY: as in on_stop_signal: illumos's signal(2) resets the handler.
    unsafe {
        signal(
            sig,
            on_held_signal as extern "C" fn(std::os::raw::c_int) as usize,
        );
    }
}

/// SIGINT, SIGTERM and SIGHUP held back for as long as this lives, while
/// the program has something it must put back before it ends (the LVs dump
/// activated: `crate::qubes`): the first is only recorded, for the program
/// to end by it between two steps (`Runner::stopped`, `end_if_stopped`).  A
/// second Ctrl-C ends the process at once.  A second SIGTERM or SIGHUP
/// doesn't: `timeout` sends its signal twice, and a dropped ssh session's
/// SIGHUP comes from the shell and from the kernel.  A signal that was
/// ignored stays ignored (`nohup`, a script's background job).  Dropping
/// this puts back what was.
#[must_use]
pub struct HeldSignals(Vec<(i32, usize)>);

impl HeldSignals {
    pub fn hold() -> Self {
        Self::hold_these(&STOP_SIGNALS)
    }

    /// The same for Ctrl-\ (SIGQUIT), which then is a stop as Ctrl-C is; and
    /// Ctrl-Z (SIGTSTP) does nothing, for the commands it runs too: a stopped
    /// run would hold the disks, and leave the terminal as it has it.
    pub fn hold_keys() -> Self {
        let mut held = Self::hold_these(&[SIGTERM, SIGHUP, SIGINT, SIGQUIT]);
        // SAFETY: SIG_IGN has no precondition.
        held.0
            .push((SIGTSTP, unsafe { signal(SIGTSTP, SIG_IGN) }));
        held
    }

    fn hold_these(signals: &[i32]) -> Self {
        let hold = signals.iter().map(|&sig| {
            // SAFETY: on_held_signal only uses atomics, signal(2) and
            // kill(2), all async-signal-safe; it lives for the whole
            // program.
            let old = unsafe {
                signal(
                    sig,
                    on_held_signal as extern "C" fn(std::os::raw::c_int) as usize,
                )
            };
            if old == SIG_IGN {
                // SAFETY: as above; SIG_IGN has no other precondition.
                unsafe {
                    signal(sig, SIG_IGN);
                }
            }
            (sig, old)
        });
        Self(hold.collect())
    }
}

impl Drop for HeldSignals {
    fn drop(&mut self) {
        for &(sig, old) in &self.0 {
            if old != usize::MAX {
                // SAFETY: OLD is the action signal(2) said SIG had.
                unsafe {
                    signal(sig, old);
                }
            }
        }
    }
}

/// Ends the process by the stop signal `HeldSignals` held back, if one came,
/// with LINE on standard error first (which a hang-up may have taken away).
pub fn end_if_stopped(line: &str) {
    use std::io::Write;
    if let Some(sig) = stop_signal() {
        let _ = writeln!(std::io::stderr(), "{line}");
        die_of(sig);
    }
}

// ---- text mode's SIGTERM and SIGHUP while a command runs -----------------

/// Text mode's guard: 0 no command running, so SIGTERM or SIGHUP ends the
/// process at once, as with no handler; 1 one running; 2 one of them came
/// while it ran (`TERM_SIGNAL` which).  (SIGINT too: `catch_interrupt`.)
static TERM_STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The signal `TERM_STATE` 2 is for.
static TERM_SIGNAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// SIG to its default action, then to this process: it ends as SIG ends a
/// process with no handler.  Async-signal-safe (in a handler the signal is
/// blocked, so it ends the process as the handler returns).
pub(crate) fn die_of_raw(sig: i32) {
    // SAFETY: signal(2) with SIG_DFL and kill(2) are async-signal-safe and
    // have no other precondition; getpid can't fail.
    unsafe {
        signal(sig, 0);
        kill(std::process::id() as std::os::raw::c_int, sig);
    }
}

/// Ends the process by SIG (text mode's stop, once its command has been
/// seen to and its ssh masters ended): as SIG would have, else exit 128+SIG.
pub fn die_of(sig: i32) -> ! {
    die_of_raw(sig);
    std::thread::sleep(Duration::from_millis(200));
    std::process::exit(128 + sig)
}

/// Text mode's SIGTERM and SIGHUP handler: with no command running, the
/// signal ends the process as before (`die_of_raw`); with one running, it
/// is only recorded, and `run_cmd` passes it on to the command, waits for
/// it and ends its ssh masters (crate::sftp::Masters), and then the run
/// dies of it.
extern "C" fn on_term_signal(sig: std::os::raw::c_int) {
    use std::sync::atomic::Ordering::SeqCst;
    if TERM_STATE.load(SeqCst) == 0 {
        die_of_raw(sig);
        return;
    }
    let _ = TERM_SIGNAL.compare_exchange(0, sig, SeqCst, SeqCst);
    if TERM_STATE.compare_exchange(1, 2, SeqCst, SeqCst).is_err()
        && TERM_STATE.load(SeqCst) == 0
    {
        die_of_raw(sig);
        return;
    }
    // SAFETY: as in on_stop_signal: illumos's signal(2) resets the handler.
    unsafe {
        signal(sig, on_term_signal as extern "C" fn(std::os::raw::c_int) as usize);
    }
}

/// A writing `load` in text mode: SIGTERM, and SIGHUP unless it was ignored
/// at the start (`nohup`), go to `on_term_signal`, so a signal sent to
/// bko-holt alone while a command runs doesn't leave that command (the
/// archiver, still writing to the target) and its ssh masters behind.
/// SIGINT stays as it is: a Ctrl-C reaches the command too (but see
/// `catch_interrupt`).  Whether every handler went in.  The real program
/// only.
pub fn catch_term_signals() -> bool {
    [SIGTERM, SIGHUP].iter().fold(true, |all, &sig| {
        // SAFETY: on_term_signal only uses atomics, signal(2) and kill(2),
        // all async-signal-safe; it lives for the whole program.
        let old = unsafe { signal(sig, on_term_signal as extern "C" fn(std::os::raw::c_int) as usize) };
        if sig == SIGHUP && old == SIG_IGN {
            // SAFETY: as above.
            unsafe {
                signal(sig, SIG_IGN);
            }
        }
        all && old != usize::MAX
    })
}

/// Text mode, before a command: whether SIGINT is to go to `on_term_signal`
/// too, for a stage that writes down what it has made before it ends (ON),
/// or is as it was.  Ignored at the start, it stays ignored.
pub fn catch_interrupt(on: bool) {
    let handler = if on {
        on_term_signal as extern "C" fn(std::os::raw::c_int) as usize
    } else {
        0
    };
    // SAFETY: as in catch_term_signals; SIG_DFL (0) has no precondition.
    let old = unsafe { signal(SIGINT, handler) };
    if old == SIG_IGN {
        // SAFETY: as above.
        unsafe {
            signal(SIGINT, SIG_IGN);
        }
    }
}

/// A command starts (`catch_term_signals`): a signal now waits for it.
pub fn term_begin() {
    TERM_STATE.store(1, std::sync::atomic::Ordering::SeqCst);
}

/// The signal that came since `term_begin`, if one did.
pub fn term_pending() -> Option<i32> {
    use std::sync::atomic::Ordering::SeqCst;
    (TERM_STATE.load(SeqCst) == 2).then(|| TERM_SIGNAL.load(SeqCst))
}

/// The command is done: a signal from now on ends the process at once.
/// The signal that came while it ran, if one did.
pub fn term_end() -> Option<i32> {
    use std::sync::atomic::Ordering::SeqCst;
    (TERM_STATE.swap(0, SeqCst) == 2).then(|| TERM_SIGNAL.load(SeqCst))
}

/// The signal a command was stopped by (`term_end`), if one was: what the
/// process is to die of.
pub fn term_taken() -> Option<i32> {
    match TERM_SIGNAL.load(std::sync::atomic::Ordering::SeqCst) {
        0 => None,
        sig => Some(sig),
    }
}

/// Sends SIG to PID (a negative PID: that process group).  Whether it was
/// sent.
pub fn send_signal(pid: i32, sig: i32) -> bool {
    // SAFETY: kill(2) takes any pid and signal number and reports what it
    // can't do by its return value.
    unsafe { kill(pid, sig) == 0 }
}

/// Whether process PID is alive: kill(PID, 0) succeeds, or fails only for
/// want of permission.
pub fn process_alive(pid: u32) -> bool {
    let Ok(p) = i32::try_from(pid) else {
        return false;
    };
    if p <= 0 {
        return false;
    }
    // SAFETY: as send_signal: signal 0 only checks the process is there.
    let rc = unsafe { kill(p, 0) };
    rc == 0 || std::io::Error::last_os_error().kind() == std::io::ErrorKind::PermissionDenied
}

/// When process PID started, as a string that is the same for as long as
/// that process lives and differs for a later one given the same PID: on
/// Linux /proc/PID/stat's starttime (clock ticks since boot), on illumos
/// /proc/PID/psinfo's `pr_start` (seconds and nanoseconds since the epoch:
/// ps's stime turns from a time into a date after a day), on the BSDs
/// ps's lstart, read in the C locale and UTC whatever load's environment
/// (FreeBSD's is strftime's %c, in the caller's locale and zone).  None
/// where none of them says (Haiku's ps has no -o).
pub fn process_start(pid: u32) -> Option<String> {
    if cfg!(target_os = "linux") {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // After the command's name, which is in parentheses and may hold
        // spaces: state is the first field, starttime the 20th.
        return stat
            .rsplit_once(')')?
            .1
            .split_whitespace()
            .nth(19)
            .map(str::to_string);
    }
    if cfg!(any(target_os = "illumos", target_os = "solaris")) {
        return psinfo_start(&std::fs::read(format!("/proc/{pid}/psinfo")).ok()?, pid);
    }
    if cfg!(target_os = "haiku") {
        return None;
    }
    let mut ps = Command::new("ps");
    ps.args(["-o", "lstart=", "-p", &pid.to_string()])
        .env_clear()
        .env("LC_ALL", "C")
        .env("TZ", "UTC");
    if let Some(path) = std::env::var_os("PATH") {
        ps.env("PATH", path);
    }
    let out = ps
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// `pr_start` of an illumos `psinfo_t` BUF (LP64, the only illumos holt is
/// built for: `pr_pid` at byte 8, `pr_start`'s `tv_sec` and `tv_nsec` at 88 and
/// 96), as "SECS.NANOS"; None unless `pr_pid` is PID and the time is one.
fn psinfo_start(buf: &[u8], pid: u32) -> Option<String> {
    let at = |o: usize, n: usize| buf.get(o..o + n);
    let i64_at = |o: usize| {
        at(o, 8)
            .and_then(|b| b.try_into().ok())
            .map(i64::from_ne_bytes)
    };
    let pr_pid = at(8, 4)
        .and_then(|b| b.try_into().ok())
        .map(i32::from_ne_bytes)?;
    let (secs, nanos) = (i64_at(88)?, i64_at(96)?);
    (i64::from(pid) == i64::from(pr_pid) && secs > 0 && (0..1_000_000_000).contains(&nanos))
        .then(|| format!("{secs}.{nanos:09}"))
}

/// One boot of this system, told from every other without the wall clock
/// (Haiku, RT14): 32 lowercase hex digits, 16 bytes of the random source
/// (`crate::recovery::random_bytes`), drawn by the first caller in a boot
/// and kept as the target of the symlink `BOOT_ID_LINK` (`boot_id`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootId(String);

impl BootId {
    /// TEXT as a boot's identity: 32 lowercase hex digits, else None.
    pub fn parse(text: &str) -> Option<Self> {
        (text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then(|| Self(text.to_string()))
    }

    /// The identity's 32 digits.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where Haiku keeps this boot's identity: a symlink in its root, which is
/// rootfs, held in memory and made anew, empty, at every boot (the disks'
/// volumes are mounted under it, never at it).  So the link is gone after
/// any restart, and nothing else changes it: setting the clock, even back
/// to the same time at every boot, doesn't (the restart's former test, the
/// clock less system_time(), did).
pub const BOOT_ID_LINK: &str = "/.bko-holt-boot-id";

/// This boot's identity (`BootId`), on a system that restarts after
/// partition (Haiku: `BOOT_ID_LINK`'s), or the reason it can't be had
/// there; None elsewhere, where nothing needs it.  The link's folder must
/// be rootfs (`fs_name`): anywhere else (a root that is a disk's volume)
/// the link would outlast a restart, every boot would have one identity,
/// and a restart after partition would never be seen.
#[cfg(target_os = "haiku")]
pub fn boot_id() -> Option<Result<BootId, String>> {
    let root = Path::new(BOOT_ID_LINK).parent().unwrap_or(Path::new("/"));
    let rootfs = fs_name(root).and_then(|n| {
        (n == "rootfs").then_some(()).ok_or_else(|| {
            format!(
                "{} is {n}, not rootfs: {BOOT_ID_LINK} would outlast a restart",
                root.display()
            )
        })
    });
    Some(rootfs.and_then(|()| {
        boot_id_at(Path::new(BOOT_ID_LINK), || {
            crate::recovery::random_bytes(crate::recovery::RANDOM_DEVICE)
        })
    }))
}

/// Where `fs_info`'s `fsh_name` (the file system's handler: rootfs, bfs,
/// ...) is, and how long: after `dev` (int32, padded), `root` (int64),
/// `flags` (uint32, padded), six off_t, `device_name[128]` and
/// `volume_name[B_FILE_NAME_LENGTH]` (256); `B_OS_NAME_LENGTH` (32) long.
/// The struct is 488 bytes (Haiku's fs_info.h, x86_64).
#[cfg(any(target_os = "haiku", test))]
const FSH_NAME: (usize, usize) = (456, 32);

/// `fsh_name` of the `fs_info` in BUF (`FSH_NAME`): up to its NUL, None
/// when empty, unterminated or not UTF-8.
#[cfg(any(target_os = "haiku", test))]
fn fsh_name_in(buf: &[u8]) -> Option<String> {
    let (at, n) = FSH_NAME;
    let field = buf.get(at..at + n)?;
    let end = field.iter().position(|&b| b == 0)?;
    if end == 0 {
        return None;
    }
    std::str::from_utf8(&field[..end]).ok().map(str::to_string)
}

/// The file system PATH is on, by its handler's name (Haiku's
/// `fs_stat_dev`): rootfs for the in-memory root, bfs for a disk's volume.
#[cfg(target_os = "haiku")]
pub fn fs_name(path: &Path) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: the declaration matches libroot's fs_stat_dev (fs_info.h):
    // dev_t is int32, status_t too; the call site upholds the pointer's
    // requirements.
    unsafe extern "C" {
        fn fs_stat_dev(dev: i32, info: *mut u8) -> i32;
    }
    let dev = std::fs::metadata(path)
        .map_err(|e| format!("can't stat {}: {e}", path.display()))?
        .dev();
    let dev = i32::try_from(dev).map_err(|_| format!("{}'s device {dev} isn't a dev_t", path.display()))?;
    let mut buf = [0u64; 128];
    // SAFETY: fs_stat_dev writes one fs_info (488 bytes on x86_64) through
    // the pointer, which points at BUF's 1024 bytes, aligned for fs_info's
    // int64 fields and living for the call.
    let rc = unsafe { fs_stat_dev(dev, buf.as_mut_ptr().cast()) };
    if rc != 0 {
        return Err(format!("can't read {}'s volume (fs_stat_dev: {rc})", path.display()));
    }
    let bytes: Vec<u8> = buf.iter().flat_map(|w| w.to_ne_bytes()).collect();
    fsh_name_in(&bytes).ok_or_else(|| format!("{}'s volume names no file system", path.display()))
}

/// When this boot began by the clock (Haiku: the clock less system_time(),
/// microseconds since boot), which a clock step moves: only for what an
/// older bko-holt reads or left, which named its boot so (a lock with no
/// `boot`, `exec::holder_since`; the `boot SECS` line beside `boot_id` in
/// the restart mark and format.began, `status::restart_mark_text`), never
/// to tell this boot from another.  None elsewhere.
#[cfg(target_os = "haiku")]
pub fn clock_boot_time() -> Option<std::time::SystemTime> {
    // SAFETY: system_time() is libroot's (OS.h), takes nothing, has no
    // preconditions and returns a bigtime_t (int64) for every caller.
    unsafe extern "C" {
        safe fn system_time() -> i64;
    }
    std::time::SystemTime::now()
        .checked_sub(Duration::from_micros(u64::try_from(system_time()).ok()?))
}

/// When this boot began by the clock: only Haiku's (`clock_boot_time`).
#[cfg(not(target_os = "haiku"))]
pub fn clock_boot_time() -> Option<std::time::SystemTime> {
    None
}

/// This boot's identity where a system needs one: only Haiku's.
#[cfg(not(target_os = "haiku"))]
pub fn boot_id() -> Option<Result<BootId, String>> {
    None
}

/// The boot identity kept at LINK: read, or, when there is none, made from
/// FRESH's bytes.  `symlink` makes LINK or fails when it is there, so of two
/// callers at once one makes it and the other reads that one's: every
/// caller in a boot gets the same.  Whatever is read back must be an
/// identity, else an error (nothing is replaced: a link this didn't make
/// says nothing of the boot).
#[cfg(any(target_os = "haiku", test))]
pub(crate) fn boot_id_at(
    link: &Path,
    fresh: impl FnOnce() -> Result<[u8; 16], String>,
) -> Result<BootId, String> {
    let read = || {
        let t = std::fs::read_link(link)
            .map_err(|e| format!("can't read {}, this boot's identity: {e}", link.display()))?;
        t.to_str().and_then(BootId::parse).ok_or_else(|| {
            format!(
                "{} names no boot identity ({}): not bko-holt's",
                link.display(),
                t.display()
            )
        })
    };
    if std::fs::symlink_metadata(link).is_ok() {
        return read();
    }
    let id: String = fresh()?.iter().map(|b| format!("{b:02x}")).collect();
    match std::os::unix::fs::symlink(&id, link) {
        Ok(()) => read(),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => read(),
        Err(e) => Err(format!("can't make {}, this boot's identity: {e}", link.display())),
    }
}

/// No core dumps for this process or its children (cryptsetup and the
/// archiver hold keys): `RLIMIT_CORE`'s soft and hard limits 0.  Whether it
/// took.  Zeros whatever `rlim_t`'s width: two of them fit in the 16 bytes
/// passed.
pub fn no_core_dumps() -> bool {
    let zero = [0u64; 2];
    // SAFETY: zero is 16 bytes, at least one struct rlimit on every target,
    // and outlives the call, which only reads it.
    unsafe { setrlimit(RLIMIT_CORE, &zero) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Tree;
    use std::cmp::Ordering;

    /// `run_env` fails closed: a runner that only answers `run` runs
    /// nothing with an env it can't set; a --sysroot runs no command.
    #[test]
    fn run_env_fails_closed() {
        struct Plain;
        impl Runner for Plain {
            fn run(&self, _: &str, _: &[&str]) -> Option<String> {
                Some("ran".into())
            }
        }
        assert_eq!(Plain.run("luet", &[]).as_deref(), Some("ran"));
        assert_eq!(Plain.run_env("luet", &[], &[("TMPDIR", "/x")]), None);
        let t = Tree::new("run-env");
        assert!(Sys::new(t.root(), Box::new(FakeRunner::default()), true).runs_commands());
        assert!(!Sys::sysroot(t.root(), true).runs_commands());
    }

    /// A --sysroot's `tree_handle` asks the kernel only where a filesystem
    /// is mounted (the copy in a test tree isn't).
    #[test]
    fn mounted_at_only_mount_points() {
        let t = Tree::new("mounted-at");
        assert!(!mounted_at(t.root()));
        assert!(!mounted_at(Path::new("/nonexistent-bko/x")));
        if Path::new("/proc/self/mountinfo").exists() {
            assert!(mounted_at(Path::new("/")));
        }
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(sys.tree_handle("/", "etc"), None);
    }

    /// A handle that can't be read on the running system is a warning (no
    /// `etc_handle` for the slot), not silence.
    #[test]
    fn tree_handle_warns_when_it_cant_be_read() {
        let sys = Sys::new("/", Box::new(FakeRunner::default()), true);
        assert_eq!(sys.tree_handle("/nonexistent-bko/rootfs", "etc"), None);
        let w = sys.warnings();
        assert!(
            w.len() == 1
                && w[0].starts_with("/nonexistent-bko/rootfs/etc's file handle couldn't be read")
                && w[0].contains("etc_handle"),
            "{w:?}"
        );
        // Unprivileged: nothing to say.
        let un = Sys::new("/", Box::new(FakeRunner::default()), false);
        assert_eq!(un.tree_handle("/nonexistent-bko/rootfs", "etc"), None);
        assert!(un.warnings().is_empty());
    }

    /// dump's pairing on the running system: a lower that can't be opened
    /// is a warning (no `etc_origins` for the slot), not silence.
    #[test]
    fn overlay_pair_warns_when_the_lower_cant_be_opened() {
        let sys = Sys::new("/", Box::new(FakeRunner::default()), true);
        let e = crate::ovlorigin::Entry {
            rel: "machine-id".into(),
            origin: vec![
                0, 0xfb, 22, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7,
            ],
            metacopy: false,
            kind: crate::ovlorigin::Kind::File,
            whiteout: false,
            lower: Some("machine-id".into()),
            id: (1, 1),
        };
        assert_eq!(
            sys.overlay_pair(&[e], "/nonexistent-bko/rootfs", "etc", None),
            None
        );
        let w = sys.warnings();
        assert!(
            w.iter().any(
                |w| w.starts_with("/nonexistent-bko/rootfs/etc couldn't be opened")
                    && w.contains("1 copied-up entries")
            ),
            "{w:?}"
        );
        // Unprivileged: nothing to say (trusted.* can't be read anyway).
        let un = Sys::new("/", Box::new(FakeRunner::default()), false);
        assert_eq!(
            un.overlay_pair(&[], "/nonexistent-bko/rootfs", "etc", None),
            None
        );
        assert!(un.warnings().is_empty());
    }

    /// Opaque only for exactly "y", as the kernel reads it (one byte).
    #[test]
    #[cfg(target_os = "linux")]
    fn opaque_is_exactly_y() {
        let t = Tree::new("opaque");
        let d = t.root().join("d");
        std::fs::create_dir(&d).unwrap();
        let set = |v: &str| {
            Command::new("setfattr")
                .args(["-n", "user.overlay.opaque", "-v", v])
                .arg(&d)
                .status()
                .is_ok_and(|s| s.success())
        };
        if !set("y") {
            crate::skip::skip("no setfattr, or no user.* xattrs here");
            return;
        }
        assert!(is_opaque(&d));
        assert!(set("yx"));
        assert!(!is_opaque(&d));
        assert!(set("x"));
        assert!(!is_opaque(&d));
    }

    #[test]
    fn natural_order() {
        let mut v = vec![
            "sda10",
            "sda2",
            "sda",
            "nvme0n1p10",
            "nvme0n1p9",
            "dm-11",
            "dm-2",
            "a01",
            "a1",
        ];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            v,
            vec![
                "a01",
                "a1",
                "dm-2",
                "dm-11",
                "nvme0n1p9",
                "nvme0n1p10",
                "sda",
                "sda2",
                "sda10"
            ]
        );
        assert_eq!(natural_cmp("x", "x"), Ordering::Equal);
        assert_eq!(natural_cmp("", "a"), Ordering::Less);
        assert_eq!(natural_cmp("b", ""), Ordering::Greater);
        assert_eq!(
            natural_cmp("a99999999999999999999999", "a100000000000000000000000"),
            Ordering::Less
        );
    }

    #[test]
    fn ro_mount_sequence() {
        let words = |at: &str| RoMountWords {
            cant_make: format!("X: can't make {at}"),
            mount_failed: format!("X: mount at {at} failed"),
            still_mounted: format!("X: still at {at}"),
        };
        // Mounted, read, unmounted: AT is removed after.
        let t = Tree::new("romount");
        let r = FakeRunner::default()
            .with("mount -t vfat -o ro,nodev /dev/sda1 /run/bko-holt/a", "")
            .with("umount /run/bko-holt/a", "");
        let s = Sys::new(t.root(), Box::new(r), true);
        assert_eq!(
            s.with_ro_mount(
                "vfat",
                "ro,nodev",
                "/dev/sda1",
                "/run/bko-holt/a",
                &words("/run/bko-holt/a"),
                ToString::to_string
            )
            .as_deref(),
            Some("/run/bko-holt/a")
        );
        assert!(!s.exists("/run/bko-holt/a"));
        assert!(s.warnings().is_empty());
        // The mount fails: said, AT removed, F not called.
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(
            s.with_ro_mount(
                "zfs",
                "ro",
                "p/b",
                "/run/bko-holt/b",
                &words("/run/bko-holt/b"),
                |_| unreachable!()
            ),
            None::<()>
        );
        assert!(!s.exists("/run/bko-holt/b"));
        assert_eq!(s.warnings(), vec!["X: mount at /run/bko-holt/b failed"]);
        // The umount fails: said, AT kept.
        let s = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with("mount -t zfs -o ro p/c /run/bko-holt/c", "")),
            true,
        );
        assert_eq!(
            s.with_ro_mount(
                "zfs",
                "ro",
                "p/c",
                "/run/bko-holt/c",
                &words("/run/bko-holt/c"),
                |_| 7
            ),
            Some(7)
        );
        assert!(s.is_dir("/run/bko-holt/c"));
        assert_eq!(s.warnings(), vec!["X: still at /run/bko-holt/c"]);
        // AT can't be made (a file is in the way): said with the error.
        t.file("/run/f", "");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(
            s.with_ro_mount("zfs", "ro", "p/d", "/run/f/d", &words("/run/f/d"), |_| ()),
            None
        );
        assert!(
            s.warnings()[0].starts_with("X: can't make /run/f/d: "),
            "{:?}",
            s.warnings()
        );
    }

    #[test]
    fn ro_mount_unmounts_on_panic() {
        let words = RoMountWords {
            cant_make: "X: can't make".into(),
            mount_failed: "X: mount failed".into(),
            still_mounted: "X: still mounted".into(),
        };
        let t = Tree::new("romount-panic");
        // F panics: the mount is still let go, and AT removed.
        let r = FakeRunner::default()
            .with("mount -t vfat -o ro /dev/sda1 /run/bko-holt/p", "")
            .with("umount /run/bko-holt/p", "");
        let s = Sys::new(t.root(), Box::new(r), true);
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            s.with_ro_mount::<()>("vfat", "ro", "/dev/sda1", "/run/bko-holt/p", &words, |_| {
                panic!("in F")
            })
        }));
        assert!(got.is_err());
        assert!(!s.exists("/run/bko-holt/p"));
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
        // The umount after the panic fails: said, AT kept.
        let s = Sys::new(
            t.root(),
            Box::new(
                FakeRunner::default().with("mount -t vfat -o ro /dev/sda1 /run/bko-holt/q", ""),
            ),
            true,
        );
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            s.with_ro_mount::<()>("vfat", "ro", "/dev/sda1", "/run/bko-holt/q", &words, |_| {
                panic!("in F")
            })
        }));
        assert!(got.is_err());
        assert!(s.is_dir("/run/bko-holt/q"));
        assert_eq!(s.warnings(), vec!["X: still mounted"]);
    }

    /// A umount that fails for a moment (EBUSY) is tried again; one that
    /// keeps failing is tried a bounded number of times, then said.
    #[test]
    fn ro_mount_tries_a_busy_umount_again() {
        struct Busy {
            fails: std::cell::Cell<u32>,
            calls: std::rc::Rc<RefCell<Vec<String>>>,
        }
        impl Runner for Busy {
            fn run(&self, prog: &str, _: &[&str]) -> Option<String> {
                self.calls.borrow_mut().push(prog.to_string());
                if prog == "umount" && self.fails.get() > 0 {
                    self.fails.set(self.fails.get() - 1);
                    return None;
                }
                Some(String::new())
            }
        }
        let words = RoMountWords {
            cant_make: "X: can't make".into(),
            mount_failed: "X: mount failed".into(),
            still_mounted: "X: still mounted".into(),
        };
        let t = Tree::new("romount-busy");
        let all = u32::try_from(UMOUNT_WAITS_MS.len()).unwrap() + 1;
        // (umounts that fail, umounts run, left mounted)
        for (fails, ran, left) in [(2, 3, false), (all - 1, all, false), (all, all, true)] {
            let calls = std::rc::Rc::new(RefCell::new(Vec::new()));
            let r = Busy {
                fails: std::cell::Cell::new(fails),
                calls: calls.clone(),
            };
            let s = Sys::new(t.root(), Box::new(r), true);
            let at = format!("/run/bko-holt/busy{fails}");
            assert_eq!(
                s.with_ro_mount("vfat", "ro", "/dev/sda1", &at, &words, |_| 7),
                Some(7)
            );
            let umounts = calls.borrow().iter().filter(|c| *c == "umount").count();
            assert_eq!(umounts, usize::try_from(ran).unwrap(), "{fails}");
            assert_eq!(s.is_dir(&at), left, "{fails}");
            assert_eq!(
                s.warnings(),
                if left {
                    vec!["X: still mounted".to_string()]
                } else {
                    vec![]
                },
                "{fails}"
            );
        }
    }

    /// A umount that fails only after `UMOUNT_GIVE_UP` (a hung one, killed
    /// at the runner's time limit) isn't tried again.
    #[test]
    fn ro_mount_gives_up_on_a_hung_umount() {
        struct Hung(std::rc::Rc<std::cell::Cell<u32>>);
        impl Runner for Hung {
            fn run(&self, prog: &str, _: &[&str]) -> Option<String> {
                if prog == "umount" {
                    self.0.set(self.0.get() + 1);
                    std::thread::sleep(UMOUNT_GIVE_UP + Duration::from_millis(50));
                    return None;
                }
                Some(String::new())
            }
        }
        let words = RoMountWords {
            cant_make: "X: can't make".into(),
            mount_failed: "X: mount failed".into(),
            still_mounted: "X: still mounted".into(),
        };
        let t = Tree::new("romount-hung");
        let umounts = std::rc::Rc::new(std::cell::Cell::new(0));
        let s = Sys::new(t.root(), Box::new(Hung(umounts.clone())), true);
        let at = "/run/bko-holt/hung";
        assert_eq!(
            s.with_ro_mount("vfat", "ro", "/dev/sda1", at, &words, |_| 7),
            Some(7)
        );
        assert_eq!(umounts.get(), 1);
        assert_eq!(s.warnings(), vec!["X: still mounted"]);
    }

    #[test]
    fn safe_names() {
        assert!(safe_name("a-b_c.1", b"-_."));
        assert!(!safe_name("a+b", b"-_."));
        assert!(safe_name("a+b", b"-_.+"));
        assert!(!safe_name("", b"-_.+"));
        assert!(!safe_name("a/b", b"-_.+"));
        assert!(!safe_name("..", b"-_"));
    }

    /// LVM's own names pass (thin pool metadata, the pool spare, RAID
    /// images, `+`), anything that could leave `RUN_DIR/lvm` or be read as
    /// an option doesn't (ext-audit 001).
    #[test]
    fn lvm_names() {
        let long = "v".repeat(127);
        for ok in [
            "vg0",
            "vos-root",
            "a+b",
            "_x",
            "pool_tmeta",
            "lvol0_pmspare",
            "lv_rimage_0",
            ".x",
            "x.",
            "...",
            long.as_str(),
        ] {
            assert!(safe_lvm_name(ok), "{ok}");
        }
        let too_long = "v".repeat(128);
        for bad in [
            "",
            ".",
            "..",
            "-vg",
            "a/b",
            "../x",
            "../../../etc/x",
            "a b",
            "[lv_tmeta]",
            "a\nb",
            "a\0b",
            "\u{e9}t\u{e9}",
            too_long.as_str(),
        ] {
            assert!(!safe_lvm_name(bad), "{bad:?}");
        }
    }

    /// LVM's IDs: 32 of its characters, `!` and `#` too, hyphens or not.
    #[test]
    fn lvm_ids() {
        for ok in [
            "qXlR0c-3m2T-Yh1f-0aZ9-kLmN-OpQr-StUvWx",
            "qXlR0c3m2TYh1f0aZ9kLmNOpQrStUvWx",
            "Ab0!9z-####-0000-0000-0000-0000-000000",
        ] {
            assert!(safe_lvm_id(ok), "{ok}");
        }
        for bad in [
            "",
            "-",
            "not-an-id",
            "qXlR0c-3m2T-Yh1f-0aZ9-kLmN-OpQr-StUvW",
            "qXlR0c-3m2T-Yh1f-0aZ9-kLmN-OpQr-StUvWxy",
            "qXlR0c-3m2T-Yh1f-0aZ9-kLmN-OpQr-StUv/x",
            "qXlR0c-3m2T-Yh1f-0aZ9-kLmN-OpQr-StUv x",
            "qXlR0c-3m2T-Yh1f-0aZ9-kLmN-OpQr-StUv'x",
            "qXlR0c-3m2T-Yh1f-0aZ9-kLmN-OpQr-StUv\u{e9}",
        ] {
            assert!(!safe_lvm_id(bad), "{bad:?}");
        }
    }

    /// Device-mapper and md names keep the source's bytes, `:` and spaces
    /// too; a `/`, a control byte, `.`/`..` or a leading `-` don't pass.
    #[test]
    fn dev_names() {
        let long = "d".repeat(127);
        for ok in [
            "cryptroot",
            "luks-0f3c2a1e-6b1d-4c8e-9f00-123456789abc",
            "vg0-root",
            "host:0",
            "my disk",
            "\u{e9}t\u{e9}",
            "a-",
            ".x",
            long.as_str(),
        ] {
            assert!(safe_dev_name(ok), "{ok}");
        }
        let too_long = "d".repeat(128);
        for bad in [
            "",
            ".",
            "..",
            "-x",
            "--key-file=/x",
            "a/b",
            "../sda",
            "a\nb",
            "a\tb",
            "a\0b",
            "a\u{7f}",
            too_long.as_str(),
        ] {
            assert!(!safe_dev_name(bad), "{bad:?}");
        }
    }

    /// What libdevmapper 1.02.205 made of each name: the kernel's name and
    /// the node of a LUKS container `cryptsetup open` opened under it
    /// (czerny, 2026-12-23).
    #[test]
    fn dm_escaped_is_device_mappers_name() {
        for (name, node) in [
            ("plain_1.2", "plain_1.2"),
            ("#+-.:=@_", "#+-.:=@_"),
            ("donn\u{e9}es", r"donn\xc3\xa9es"),
            ("\u{6570}\u{636e}", r"\xe6\x95\xb0\xe6\x8d\xae"),
            ("data(1)", r"data\x281\x29"),
            ("a b", r"a\x20b"),
            (
                "!\"$%&'()*,;<>?",
                r"\x21\x22\x24\x25\x26\x27\x28\x29\x2a\x2c\x3b\x3c\x3e\x3f",
            ),
            (r"[\]^`{|}~", r"\x5b\x5c\x5d\x5e\x60\x7b\x7c\x7d\x7e"),
            // Escaped already.
            (r"donn\xc3\xa9es", r"donn\xc3\xa9es"),
        ] {
            assert_eq!(dm_escaped(name), node, "{name}");
        }
    }

    /// Which names `cryptsetup open` gave a LUKS container, LUKS1 and LUKS2
    /// alike, and which it refused (cryptsetup 2.7.5, libdevmapper
    /// 1.02.205, czerny, 2026-12-23).
    #[test]
    fn a_safe_luks_name_is_one_cryptsetup_opens() {
        let d = |n: usize| "d".repeat(n);
        let ze = |n: usize| "\u{437}".repeat(n);
        for (name, opens) in [
            // Nothing to escape: the name's own 127 bytes are the limit.
            (d(127), true),
            (d(128), false),
            // 83 bytes once escaped, and more.
            (format!("({}", d(79)), true),
            (format!("({}", d(80)), false),
            (format!("ddd{}", ze(10)), true),
            (ze(11), false),
            (ze(15) + "ddd", false),
            // Byte 84 is the first that the UUID doesn't have.
            (format!("{}({}", d(82), d(17)), false),
            (format!("{}({}", d(83), d(16)), true),
            (format!("{}({}", d(83), d(40)), true),
            (format!("{}({}", d(83), d(41)), false),
            // Escaped already: as it is, unless the UUID ends inside a
            // `\xNN`.
            (r"\x41".to_string() + &d(123), true),
            (format!(r"{}\x41{}", d(79), d(17)), true),
            (format!(r"{}\x41{}", d(80), d(16)), false),
            (format!(r"{}\x41{}", d(82), d(14)), false),
            (format!(r"{}\x41{}", d(83), d(13)), true),
            // Only some of it, a `\xNN` cut short, and escaped twice.
            (r"a\x20b(c)".to_string(), false),
            (r"(a)\x20".to_string(), false),
            (r"a\x2".to_string(), false),
            (r"a\x5cx41".to_string(), false),
            (r"a\".to_string(), true),
            ("../sda".to_string(), false),
        ] {
            assert_eq!(safe_luks_name(&name), opens, "{name}");
        }
    }

    /// What ZFS itself takes passes, blanks too; anything that could leave
    /// a directory or be read as an option doesn't.
    #[test]
    fn zfs_names() {
        for ok in ["rpool", "my pool", "boot-pool", "a:b.c-d_1", "z ", "log"] {
            assert!(safe_pool_name(ok) && safe_dataset_name(ok), "{ok}");
        }
        for ok in [
            "boot-pool/.system",
            "rpool/ROOT/ubuntu_abc123",
            "tank/my data/x",
            "tank/-x",
            "tank/1/...",
            "tank/%recv",
        ] {
            assert!(safe_dataset_name(ok) && !safe_pool_name(ok), "{ok}");
        }
        for bad in [
            "",
            "-x",
            "1pool",
            ".x",
            "..",
            " x",
            "/a",
            "a/",
            "a//b",
            "a/.",
            "a/../b",
            "a%b",
            "a@b",
            "a/b@c",
            "a/b#c",
            "a\nb",
            "a/b\nc",
            "a\0b",
            "a'b",
            "a/b\"c",
            "a+b",
            "\u{e9}t\u{e9}",
            "a/\u{e9}",
        ] {
            assert!(!safe_pool_name(bad) && !safe_dataset_name(bad), "{bad:?}");
        }
        assert!(is_pool_id("777") && is_pool_id("18446744073709551615"));
        for bad in [
            "",
            "-",
            "-7",
            "+7",
            "77a",
            " 7",
            "7\n",
            "0x7",
            "18446744073709551616",
        ] {
            assert!(!is_pool_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn reads_under_root() {
        let t = Tree::new("sys");
        t.file("/a/b", "  hello \n")
            .file("/n", "42\n")
            .file("/empty", "\n")
            .symlink("/l", "../x/target");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(s.read("/a/b").as_deref(), Some("  hello \n"));
        assert_eq!(s.read_trim("/a/b").as_deref(), Some("hello"));
        assert_eq!(s.read_trim("/empty"), None);
        assert_eq!(s.read_trim("/missing"), None);
        assert_eq!(s.read_u64("/n"), Some(42));
        assert_eq!(s.read_u64("/a/b"), None);
        assert_eq!(s.readlink("/l").as_deref(), Some("../x/target"));
        assert!(s.exists("/l"));
        assert!(!s.exists("/nope"));
        assert!(s.is_dir("/a"));
        assert!(s.is_file("/n"));
        assert_eq!(s.file_size("/n"), Some(3));
        assert_eq!(s.file_size("/a"), None);
        assert_eq!(s.list("/a"), vec!["b"]);
        assert!(s.list("/missing").is_empty());
    }

    #[test]
    fn open_dev_needs_privilege() {
        let t = Tree::new("sys-dev");
        t.file("/dev/sda", vec![1u8; 1024]);
        let unpriv = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert!(unpriv.open_dev("/dev/sda").is_none());
        assert!(unpriv.warnings().is_empty());
        let priv_ = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert!(priv_.open_dev("/dev/sda").is_some());
        assert!(priv_.open_dev("/dev/sdb").is_none());
        assert_eq!(priv_.warnings().len(), 1);
        assert!(priv_.warnings()[0].starts_with("/dev/sdb: "));
    }

    /// A disk and its first partition, as the kernel has them.
    fn part_tree(tag: &str) -> Tree {
        let t = Tree::new(tag);
        t.file("/dev/sda", [1u8; 4096])
            .file("/dev/sda1", [2u8; 1024])
            .dir("/sys/class/block/sda")
            .dir("/sys/class/block/sda1");
        t
    }

    const FLUSHES: [&str; 2] = [
        "blockdev --flushbufs /dev/sda",
        "blockdev --flushbufs /dev/sda1",
    ];

    /// Its own node, the disk's and it flushed first; without one, its
    /// place on the disk.
    #[test]
    fn open_part_reads_the_partitions_own_node() {
        let t = part_tree("sys-part");
        let r = FakeRunner::default()
            .with(FLUSHES[0], "")
            .with(FLUSHES[1], "");
        let calls = r.calls.clone();
        let s = Sys::new(t.root(), Box::new(r), true);
        let read = |part: &str| {
            let (f, at) = s.open_part(part, "/dev/sda", 2048)?;
            Some((at, f.read_at(at, 1)))
        };
        assert_eq!(read("/dev/sda1"), Some((0, vec![2])));
        assert_eq!(*calls.borrow(), FLUSHES);
        // One the kernel doesn't show: nothing is written through its node.
        assert_eq!(read("/dev/sda2"), Some((2048, vec![1])));
        assert_eq!(calls.borrow()[2..], FLUSHES[..1]);
        assert!(s.warnings().is_empty());
        let unpriv = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert!(unpriv.open_part("/dev/sda1", "/dev/sda", 2048).is_none());
    }

    /// What was written to the partition through the disk's node, and isn't
    /// on the disk yet, is read too.
    #[test]
    fn open_part_reads_what_the_disks_node_has_yet_to_write() {
        struct Kernel(PathBuf);
        impl Runner for Kernel {
            fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
                if fake_key(prog, args) == FLUSHES[0] {
                    std::fs::write(&self.0, [3u8; 1024]).unwrap();
                }
                Some(String::new())
            }
        }
        let t = part_tree("sys-part-disk");
        let s = Sys::new(t.root(), Box::new(Kernel(t.p("/dev/sda1"))), true);
        let (f, at) = s.open_part("/dev/sda1", "/dev/sda", 2048).unwrap();
        assert_eq!((at, f.read_at(0, 1)), (0, vec![3]));
    }

    /// What may be older than the last write is said: blockdev isn't
    /// installed or fails, or the partition's node can't be opened, so that
    /// its place on the disk is read.  Not where nothing can be: a partition
    /// the kernel doesn't show, an image file, another root (--sysroot).
    #[test]
    fn open_part_says_what_it_may_have_missed() {
        let t = part_tree("sys-part-warn");
        t.dir("/sys/class/block/sda3").file("/a.img", [4u8; 4096]);
        let read = |s: &Sys, part: &str, disk: &str| {
            let (f, at) = s.open_part(part, disk, 2048).unwrap();
            (at, f.read_at(at, 1), s.warnings())
        };
        let runs = |r: FakeRunner| Sys::new(t.root(), Box::new(r.with(FLUSHES[0], "")), true);
        let said = |why: &str, what: &str| {
            vec![format!(
                "{why}, so changes to {what} that weren't synced yet may not have been read: run `sync`, then try again"
            )]
        };
        let s = runs(FakeRunner::default().without("blockdev"));
        let none = said("blockdev isn't installed", "the disks");
        assert_eq!(read(&s, "/dev/sda1", "/dev/sda"), (0, vec![2], none));
        let s = runs(FakeRunner::default());
        let failed = said("`blockdev --flushbufs /dev/sda1` failed", "/dev/sda1");
        assert_eq!(read(&s, "/dev/sda1", "/dev/sda"), (0, vec![2], failed));
        let s = runs(FakeRunner::default());
        let gone = said(
            "/dev/sda3 can't be opened (No such file or directory (os error 2))",
            "/dev/sda3",
        );
        assert_eq!(read(&s, "/dev/sda3", "/dev/sda"), (2048, vec![1], gone));

        let s = runs(FakeRunner::default());
        assert_eq!(read(&s, "/dev/sda2", "/dev/sda"), (2048, vec![1], vec![]));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(read(&s, "/a.img1", "/a.img"), (2048, vec![4], vec![]));
        let mut s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        s.runs_commands = false;
        assert_eq!(read(&s, "/dev/sda1", "/dev/sda"), (0, vec![2], vec![]));
        assert_eq!(read(&s, "/dev/sda3", "/dev/sda"), (2048, vec![1], vec![]));
    }

    #[test]
    fn warnings_dedupe() {
        let s = Sys::new("/nonexistent", Box::new(FakeRunner::default()), false);
        s.warn("x");
        s.warn("x");
        s.warn("y");
        assert_eq!(s.warnings(), vec!["x", "y"]);
    }

    /// A warning whose text says that load refuses, or can't restore, goes
    /// through `warn_refused`, or a backup would end as good (stick-backup.md).
    #[test]
    fn refusals_are_not_plain_warnings() {
        fn walk(d: &Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        let (mut plain, mut marked) = (Vec::new(), 0);
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            let code = text.split("\nmod tests {").next().unwrap();
            marked += code.matches("sys.warn_refused(").count();
            for call in code.split("sys.warn(").skip(1) {
                // (One in place only depends on what the target disk holds.)
                let call = call.split(");\n").next().unwrap();
                let call = call.replace("refuses to restore in place", "");
                if [
                    "load refuses",
                    "refuses to restore",
                    "refuses it",
                    "can't restore",
                ]
                .iter()
                .any(|w| call.contains(w))
                {
                    plain.push(format!("{}: {call}", f.display()));
                }
            }
        }
        assert!(plain.is_empty(), "{plain:#?}");
        assert!(marked > 15, "{marked}");
    }

    /// What load refuses is a warning too, and only then in `restore_refused`.
    #[test]
    fn warn_refused_is_a_warning_and_a_mark() {
        let s = Sys::new("/nonexistent", Box::new(FakeRunner::default()), false);
        s.warn("x");
        assert!(s.restore_refused().is_none());
        s.warn_refused("no", None);
        s.warn_refused("no", None);
        s.warn_refused("ask", Some("--accept-empty"));
        assert_eq!(s.warnings(), vec!["x", "no", "ask"]);
        assert_eq!(
            crate::json::Value::from(s.restore_refused().unwrap()).compact(),
            r#"[{"text":"no","accept":null},{"text":"ask","accept":"--accept-empty"}]"#
        );
    }

    #[test]
    fn fake_runner_answers_and_records() {
        let r = FakeRunner::default().with("zpool list -H", "rpool\n");
        assert_eq!(r.run("zpool", &["list", "-H"]).as_deref(), Some("rpool\n"));
        assert_eq!(r.run("zpool", &["status"]), None);
        assert_eq!(*r.calls.borrow(), vec!["zpool list -H", "zpool status"]);
        assert!(r.installed("zpool"));
        let r = FakeRunner::default()
            .with("zpool list -H", "rpool\n")
            .without("zpool");
        assert_eq!(r.run("zpool", &["list", "-H"]), None);
        assert!(!r.installed("zpool") && r.installed("zfs"));
    }

    /// A listing that fails is asked for once more, unless its tool isn't
    /// installed.
    #[test]
    fn a_failed_listing_is_asked_for_twice() {
        /// Fails the first time.
        struct Slow(std::rc::Rc<std::cell::Cell<u32>>);
        impl Runner for Slow {
            fn run(&self, _prog: &str, _args: &[&str]) -> Option<String> {
                self.0.set(self.0.get() + 1);
                (self.0.get() > 1).then(|| "rpool\n".to_string())
            }
        }
        let n = std::rc::Rc::default();
        let s = Sys::new("/", Box::new(Slow(std::rc::Rc::clone(&n))), true);
        assert_eq!(s.ask("zpool", &["list"]).as_deref(), Some("rpool\n"));
        assert_eq!(s.ask_any("zpool", &["list"]).as_deref(), Some("rpool\n"));
        assert_eq!(n.get(), 3);
        for (r, asked) in [
            (FakeRunner::default(), 2),
            (FakeRunner::default().without("zpool"), 1),
        ] {
            let calls = std::rc::Rc::clone(&r.calls);
            let s = Sys::new("/", Box::new(r), true);
            assert_eq!(s.ask("zpool", &["list"]), None);
            assert_eq!(calls.borrow().len(), asked);
        }
    }

    /// Only `run_slow` has the longer limit; it says why there's no answer.
    #[test]
    fn run_slow_waits_longer_and_says_why() {
        let r = RealRunner {
            timeout: Duration::from_millis(500),
        };
        let late = ["-c", "sleep 1; echo late"];
        assert_eq!(r.run("sh", &late), None);
        assert_eq!(r.run_slow("sh", &late).as_deref(), Ok("late\n"));
        let why = |prog: &str, args: &[&str]| r.run_slow(prog, args).unwrap_err();
        assert_eq!(
            why("sh", &["-c", "echo x; exit 3"]),
            "failed (exit status 3)"
        );
        assert_eq!(why("sleep", &["30"]), "gave no answer within 5 s");
        assert_eq!(why("bko-no-such-program", &[]), "isn't installed");
        let f = FakeRunner::default().with("rpm -qa", "x").without("btrfs");
        assert_eq!(f.run_slow("rpm", &["-qa"]).as_deref(), Ok("x"));
        assert_eq!(f.run_slow("rpm", &[]), Err("failed".into()));
        assert_eq!(f.run_slow("btrfs", &[]), Err("isn't installed".into()));
        assert_eq!(TIME_LIMIT * SLOW, Duration::from_secs(300));
    }

    /// `ZFS_NAMES` is answered from the list and the own properties the
    /// table has when it's asked, or as the table says.
    #[test]
    fn fake_runner_tells_the_zfs_names() {
        let names: Vec<&str> = ZFS_NAMES.split(' ').skip(1).collect();
        let list = "zfs list -H -p -t filesystem,volume -o name,mountpoint";
        let r = FakeRunner::default();
        assert_eq!(r.run("zfs", &names), None);
        let r = r.with(list, "a\t/a\na/b\t/b\n");
        assert_eq!(r.run("zfs", &names).unwrap(), "a\ttype\t-\na/b\ttype\t-\n");
        let r = r.with_zfs_props("a/b\tatime\toff\tlocal\na\tx:y\t\treceived\n");
        assert_eq!(
            r.run_within("zfs", &names, TIME_LIMIT).unwrap(),
            "a\ttype\t-\na\tx:y\treceived\na/b\ttype\t-\na/b\tatime\tlocal\n"
        );
        assert_eq!(r.with(ZFS_NAMES, "z\n").run("zfs", &names).as_deref(), Some("z\n"));
    }

    /// An archiver that doesn't answer is ended, with SIGTERM, though a
    /// program it ran still has its output; one that answers in time is
    /// heard, and `run_archiver` waits as long as it takes.
    #[test]
    fn an_answer_is_not_waited_for_long() {
        let r = RealRunner {
            timeout: Duration::from_millis(500),
        };
        let t = crate::testutil::TempDir::new("sys-ask-archiver");
        let ended = t.path().join("ended");
        let sh = |script: &str| r.ask_archiver("/bin/sh", &["-c", script], &[]);
        assert_eq!(sh("echo yes; echo no >&2"), Ok("yes\n".into()));
        let e = "/bin/sh exited 3: no".to_string();
        assert_eq!(sh("echo no >&2; exit 3"), Err(e));
        let start = Instant::now();
        let script = format!("trap 'echo > {}; exit' TERM; sleep 20 & wait", ended.display());
        assert_eq!(sh(&script), Err("/bin/sh gave no answer in 0 s".into()));
        assert!(start.elapsed() < Duration::from_secs(15) && ended.exists());
        let slow = ["-c", "sleep 1; echo late"];
        assert_eq!(r.run_archiver("/bin/sh", &slow, &[], false), Ok("late\n".into()));
    }

    #[test]
    fn real_runner_runs_and_times_out() {
        let r = RealRunner {
            timeout: Duration::from_secs(5),
        };
        assert_eq!(r.run("echo", &["a", "b"]).as_deref(), Some("a b\n"));
        assert_eq!(r.run("false", &[]), None);
        assert_eq!(r.run("bko-no-such-program", &[]), None);
        // A tool that ran and failed is installed; one that isn't there isn't.
        assert!(
            r.installed("false")
                && !r.installed("bko-no-such-program")
                && !r.installed("/bin/echo")
        );
        // Only the system directories are searched.
        assert_eq!(r.run("../bin/echo", &["x"]), None);
        assert_eq!(r.run("/bin/echo", &["x"]), None);
        let quick = RealRunner {
            timeout: Duration::from_millis(200),
        };
        let t = Instant::now();
        assert_eq!(quick.run("sleep", &["10"]), None);
        assert!(t.elapsed() < Duration::from_secs(5));
        // A process left holding its output open doesn't hold up the run
        // past the time limit (and a grace), whether the command ran out of
        // time or exited.
        let t = Instant::now();
        assert_eq!(quick.run("sh", &["-c", "sleep 9 & exec sleep 9"]), None);
        assert_eq!(quick.run("sh", &["-c", "sleep 9 & echo hi"]), None);
        assert!(t.elapsed() < Duration::from_secs(7), "{:?}", t.elapsed());
        // Under a limit of its own a command has that long, not the
        // runner's time.
        let late = quick.run_within("sh", &["-c", "sleep 1; echo hi"], Duration::from_secs(60));
        assert_eq!(late.as_deref(), Some("hi\n"));
        assert_eq!(r.run_within("sleep", &["10"], Duration::from_millis(200)), None);
        // One that ends within the limit is waited for.
        assert_eq!(
            r.run("sh", &["-c", "(sleep 1; echo late) & echo early"])
                .as_deref(),
            Some("early\nlate\n")
        );
        // A big output doesn't deadlock on the pipe.
        let big = r.run("head", &["-c", "1000000", "/dev/zero"]).unwrap();
        assert_eq!(big.len(), 1_000_000);
        // Output past the cap fails, even when the command exits 0 (here
        // the part past the cap fits the pipe): never a listing cut short.
        let cap = MAX_STDOUT.to_string();
        assert_eq!(
            r.run("head", &["-c", &cap, "/dev/zero"])
                .map(|o| o.len() as u64),
            Some(MAX_STDOUT)
        );
        let over = (MAX_STDOUT + 100).to_string();
        assert_eq!(r.run("head", &["-c", &over, "/dev/zero"]), None);
        assert_eq!(r.run_any("head", &["-c", &over, "/dev/zero"]), None);
    }

    /// `run_both` gives standard error too, apart from standard output, with
    /// `run`'s limits; `run` and `run_code` still throw it away.
    #[test]
    fn real_runner_keeps_stderr_only_where_asked() {
        let r = RealRunner {
            timeout: Duration::from_secs(20),
        };
        let both = |script: &str| r.run_both("sh", &["-c", script]);
        let said = |out: &str, err: &str| Some((out.to_string(), err.to_string()));
        assert_eq!(both("echo e >&2"), said("", "e\n"));
        assert_eq!(both("echo o; echo e >&2"), said("o\n", "e\n"));
        assert_eq!(both("echo o"), said("o\n", ""));
        let script = ["-c", "echo o; echo e >&2"];
        assert_eq!(r.run("sh", &script).as_deref(), Some("o\n"));
        assert_eq!(r.run_code("sh", &script), Some(("o\n".into(), 0)));
        // Exit 0 is needed, and the program in a system directory.
        assert_eq!(both("echo e >&2; exit 1"), None);
        assert_eq!(r.run_both("/bin/sh", &["-c", "echo e >&2"]), None);
        assert_eq!(r.run_both("bko-no-such-program", &[]), None);
        // More than a pipe holds on both, whichever comes first: no deadlock.
        let (big, small) = ("head -c 1000000 /dev/zero", 1_000_000);
        for script in [
            format!("{big} >&2; {big}"),
            format!("{big}; {big} >&2"),
        ] {
            let (o, e) = both(&script).unwrap();
            assert_eq!((o.len(), e.len()), (small, small), "{script}");
        }
        // Past the cap on standard error: fails, as on standard output.
        let over = MAX_STDOUT + 100;
        assert_eq!(both(&format!("head -c {over} /dev/zero >&2")), None);
        // Time out, and a process left holding standard error alone open.
        let quick = RealRunner {
            timeout: Duration::from_millis(200),
        };
        let t = Instant::now();
        assert_eq!(quick.run_both("sh", &["-c", "echo e >&2; exec sleep 9"]), None);
        assert_eq!(quick.run_both("sh", &["-c", "sleep 9 >/dev/null & echo e >&2"]), None);
        assert!(t.elapsed() < Duration::from_secs(7), "{:?}", t.elapsed());
    }

    /// A file over `READ_MAX` isn't read, and the dump says so; `same_bytes`
    /// compares files of any size.
    #[test]
    fn read_cap_warns_and_same_bytes() {
        let t = Tree::new("sys-read-cap");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let big = t.root().join("big");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(READ_MAX + 1)
            .unwrap();
        assert_eq!(s.read_bytes("/big"), None);
        assert_eq!(s.read_bytes("/missing"), None);
        assert_eq!(
            s.warnings(),
            vec![format!("/big: larger than {READ_MAX} bytes, so not read")]
        );
        let twin = t.root().join("twin");
        std::fs::File::create(&twin)
            .unwrap()
            .set_len(READ_MAX + 1)
            .unwrap();
        assert_eq!(s.same_bytes("/big", "/twin"), Some(true));
        t.file("/a", "abc").file("/b", "abd").file("/c", "abc");
        assert_eq!(
            (
                s.same_bytes("/a", "/b"),
                s.same_bytes("/a", "/c"),
                s.same_bytes("/a", "/big"),
                s.same_bytes("/a", "/missing")
            ),
            (Some(false), Some(true), Some(false), None)
        );
    }

    #[test]
    fn usage_within_times_out_on_a_hung_mount() {
        // RustAudit1 HD4-02: a probe that sleeps past the limit (statvfs on
        // a hard NFS mount to a dead server) gives None and a warning
        // within the limit, not a hung dump.
        fn hung(_: &Path) -> Option<(u64, u64, u64)> {
            std::thread::sleep(Duration::from_secs(5));
            Some((1, 1, 1))
        }
        fn quick(p: &Path) -> Option<(u64, u64, u64)> {
            p.to_str()
                .filter(|p| p.ends_with("/mnt/ok"))
                .map(|_| (3, 2, 1))
        }
        let s = Sys::new("/fake-root", Box::new(FakeRunner::default()), false);
        let start = Instant::now();
        assert_eq!(
            s.usage_within("/mnt/nfs", Duration::from_millis(100), hung),
            None
        );
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "waited {:?}",
            start.elapsed()
        );
        assert_eq!(s.warnings().len(), 1);
        assert!(
            s.warnings()[0].starts_with("/mnt/nfs: no answer from statvfs"),
            "{:?}",
            s.warnings()
        );
        // A probe that answers in time: its answer, under the root, and no
        // warning.
        let s = Sys::new("/fake-root", Box::new(FakeRunner::default()), false);
        assert_eq!(
            s.usage_within("/mnt/ok", Duration::from_secs(5), quick),
            Some((3, 2, 1))
        );
        assert_eq!(
            s.usage_within("/mnt/other", Duration::from_secs(5), quick),
            None
        );
        assert!(s.warnings().is_empty());
        assert_eq!(FakeRunner::default().time_limit(), TIME_LIMIT);
        assert_eq!(
            RealRunner {
                timeout: Duration::from_millis(7)
            }
            .time_limit(),
            Duration::from_millis(7)
        );
    }

    #[test]
    fn look_within_gives_up_on_a_hung_mount() {
        fn hung(_: &Path) -> bool {
            std::thread::sleep(Duration::from_secs(600));
            true
        }
        let t = Tree::new("look-within");
        t.dir("/mnt/ok");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let start = Instant::now();
        let limit = Some(Duration::from_millis(100));
        assert_eq!(s.look_within("/mnt/nas/disk", limit, hung), None);
        assert!(start.elapsed() < Duration::from_secs(60));
        assert_eq!(s.look_within("/mnt/ok", None, Path::is_dir), Some(true));
        assert_eq!(s.look_within("/mnt/no", None, Path::is_dir), Some(false));
        assert!(s.warnings.borrow().is_empty());
    }

    #[test]
    fn usage_within_passes_a_probe_panic_on() {
        // A probe that panics is a bug: the panic reaches the caller, as
        // when the probe ran on the caller's thread, and no "no answer"
        // warning is made up for it.
        fn broken(_: &Path) -> Option<(u64, u64, u64)> {
            panic!("probe bug")
        }
        let s = Sys::new("/fake-root", Box::new(FakeRunner::default()), false);
        let start = Instant::now();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            s.usage_within("/mnt/x", Duration::from_secs(5), broken)
        }));
        let panic = r.expect_err("the probe's panic");
        assert_eq!(panic.downcast_ref::<&str>(), Some(&"probe bug"));
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "waited {:?}",
            start.elapsed()
        );
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
    }

    #[test]
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn statvfs_of_root() {
        let s = Sys::new("/", Box::new(FakeRunner::default()), false);
        let (total, free, avail) = s.statvfs("/").expect("statvfs /");
        assert!(total > 0 && free <= total && avail <= free);
        assert_eq!(s.statvfs("/no/such/dir"), None);
    }

    /// `sys_tz`: read off the running kernel for the host only, never for a
    /// --sysroot (`Sys::new`) unless a test says so.
    #[test]
    fn sys_tz_is_the_hosts_only() {
        assert_eq!(
            Sys::new("/", Box::new(FakeRunner::default()), false).sys_tz_minuteswest(),
            None
        );
        assert_eq!(
            Sys::new("/", Box::new(FakeRunner::default()), false)
                .with_sys_tz(Some(-60))
                .sys_tz_minuteswest(),
            Some(-60)
        );
        if cfg!(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )) {
            let tz = kernel_sys_tz().expect("gettimeofday's timezone");
            assert!(tz.abs() <= 15 * 60, "{tz}");
            assert_eq!(Sys::host().sys_tz_minuteswest(), Some(tz));
        }
    }

    #[test]
    fn df_usage_runs_df_through_the_runner() {
        let out = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/ada0p2 1000 400 500 45% /mnt/data\n";
        let s = Sys::new(
            "/",
            Box::new(FakeRunner::default().with("df -Pk /mnt/data", out)),
            false,
        );
        assert_eq!(s.df_usage("/mnt/data"), Some((1_024_000, 614_400, 512_000)));
        // No answer (df failed, timed out, or isn't installed): no usage.
        assert_eq!(s.df_usage("/mnt/other"), None);
        let none = Sys::new(
            "/",
            Box::new(
                FakeRunner::default()
                    .with("df -Pk /mnt/data", out)
                    .without("df"),
            ),
            false,
        );
        assert_eq!(none.df_usage("/mnt/data"), None);
        // Under a test root, df is asked about the tree's own directory.
        let t = Tree::new("sys-df");
        t.file("/mnt/data/x", "");
        let path = t.root().join("mnt/data");
        let r = FakeRunner::default().with(&format!("df -Pk {}", path.display()), out);
        let rooted = Sys::new(t.root(), Box::new(r), false);
        assert_eq!(
            rooted.df_usage("/mnt/data"),
            Some((1_024_000, 614_400, 512_000))
        );
        // A df that failed at once isn't a hung mount: no warning.
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
    }

    /// A df that outlasts the runner's time limit: no usage, and the dump
    /// says which mount didn't answer.
    #[test]
    fn df_usage_says_a_hung_mount() {
        struct Hung;
        impl Runner for Hung {
            fn run(&self, _: &str, _: &[&str]) -> Option<String> {
                std::thread::sleep(Duration::from_millis(30));
                None
            }
            fn time_limit(&self) -> Duration {
                Duration::from_millis(10)
            }
        }
        let s = Sys::new("/", Box::new(Hung), false);
        assert_eq!(s.df_usage("/net/nfs"), None);
        assert_eq!(
            s.warnings(),
            ["/net/nfs: no answer from df in 0 s (a hung NFS or FUSE mount?); its usage is left out"]
        );
    }

    #[test]
    fn parse_df_pk_reads_posix_output() {
        let head = "Filesystem 1024-blocks Used Available Capacity Mounted on\n";
        assert_eq!(
            parse_df_pk(&format!("{head}/dev/ada0p2 1000 400 500 45% /")),
            Some((1_024_000, 614_400, 512_000))
        );
        // Spaces in the mount point and the filesystem's name.
        assert_eq!(
            parse_df_pk(&format!("{head}my pool/ds 1000 400 500 45% /mnt/my disk")),
            Some((1_024_000, 614_400, 512_000))
        );
        // A reserve: free (size - used) is more than available.
        assert_eq!(
            parse_df_pk(&format!("{head}/dev/sda1 1000 100 850 11% /")),
            Some((1_024_000, 921_600, 870_400))
        );
        // A long name on its own line (a df without -P's no-wrap).
        assert_eq!(
            parse_df_pk(&format!(
                "{head}/dev/mapper/a-very-long-name\n 1000 400 500 45% /"
            )),
            Some((1_024_000, 614_400, 512_000))
        );
        // No numbers, no data line, or numbers that can't be a filesystem's.
        assert_eq!(parse_df_pk(&format!("{head}proc - - - - /proc")), None);
        assert_eq!(parse_df_pk(head), None);
        assert_eq!(parse_df_pk(""), None);
        assert_eq!(parse_df_pk(&format!("{head}x 1000 400 2000 45% /")), None);
        assert_eq!(parse_df_pk(&format!("{head}x {} 0 0 0% /", u64::MAX)), None);
    }

    #[test]
    fn usage_bytes_refuses_impossible_counts() {
        assert_eq!(
            usage_bytes(100, 40, 30, 4096),
            Some((409_600, 163_840, 122_880))
        );
        assert_eq!(usage_bytes(0, 0, 0, 2 << 20), Some((0, 0, 0)));
        // Free past the size: an underflowed capacity - used.
        assert_eq!(usage_bytes(100, u64::MAX - 5, 30, 4096), None);
        assert_eq!(usage_bytes(100, 40, 101, 4096), None);
        // A size past u64 in bytes.
        assert_eq!(usage_bytes(1 << 60, 1, 1, 4096), None);
        assert_eq!(
            usage_bytes(u64::MAX / 4096, 0, 0, 4096),
            Some(((u64::MAX / 4096) * 4096, 0, 0))
        );
    }

    /// The environment variable `sigterm_child` runs under, the number of
    /// the signal it sends first: only then does it install the handlers
    /// and signal itself (in a process of its own, so the flag never
    /// reaches the other tests).
    const SIGTERM_CHILD: &str = "BKO_HOLT_TEST_SIGTERM_CHILD";

    /// In a child of its own (`catch_sigterm_in_a_child`'s): the handlers
    /// are installed, the signal named by `SIGTERM_CHILD` to this process
    /// only sets the flag and is recorded as the first; then each stop
    /// signal twice still only sets it (illumos's re-arm), the first one's
    /// name kept; and the core limit goes to 0.
    #[test]
    fn sigterm_child() {
        let Some(first) = std::env::var(SIGTERM_CHILD)
            .ok()
            .and_then(|v| v.parse::<i32>().ok())
        else {
            return;
        };
        assert!(!stop_taken());
        assert_eq!(stop_signal_name(), "SIGTERM");
        assert!(catch_stop_signals());
        let me = std::process::id() as i32;
        let wait = || {
            let t0 = Instant::now();
            while !stop_taken() && t0.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(stop_taken());
        };
        assert!(send_signal(me, first));
        wait();
        assert_eq!(stop_signal_name(), signal_name(first));
        for sig in [SIGTERM, SIGHUP, SIGINT, SIGTERM, SIGHUP, SIGINT] {
            assert!(send_signal(me, sig));
            // Taken and not fatal: the next line still runs.
            std::thread::sleep(Duration::from_millis(50));
            assert!(stop_taken());
        }
        assert_eq!(stop_signal_name(), signal_name(first));
        assert!(no_core_dumps());
        println!("SIGTERM-CHILD-OK {}", stop_signal_name());
    }

    /// `sigterm_child`, run in a new process of this test binary, once for
    /// each stop signal sent first.
    #[test]
    fn catch_sigterm_in_a_child() {
        let exe = std::env::current_exe().unwrap();
        for (sig, name) in [(SIGTERM, "SIGTERM"), (SIGHUP, "SIGHUP"), (SIGINT, "SIGINT")] {
            let out = Command::new(&exe)
                .args([
                    "--exact",
                    "sys::tests::sigterm_child",
                    "--nocapture",
                    "--test-threads",
                    "1",
                ])
                .env(SIGTERM_CHILD, sig.to_string())
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                out.status.success() && text.contains(&format!("SIGTERM-CHILD-OK {name}")),
                "{name}: {:?}: {text}",
                out.status
            );
        }
    }

    /// What `held_signals_child` does in its process.
    const HELD_CHILD: &str = "BKO_HOLT_TEST_HELD_CHILD";

    /// In a child of its own (`held_signals_in_a_child`'s): with the signals
    /// held, the first stop signal is only recorded, and so is each SIGTERM
    /// and SIGHUP after it; then, as `HELD_CHILD` says, a Ctrl-C ends the
    /// process (`again`), or the actions are put back and a signal does
    /// (`after`), or the program ends itself by the one recorded (`end`).
    /// Started with SIGHUP ignored (`ignored`), a SIGHUP is none, before
    /// and after.
    #[test]
    fn held_signals_child() {
        let Ok(how) = std::env::var(HELD_CHILD) else {
            return;
        };
        // One that ends the process does so within the 5 s it is given.
        let send = |sig: i32, ms: u64| {
            assert!(send_signal(std::process::id() as i32, sig));
            std::thread::sleep(Duration::from_millis(ms));
        };
        end_if_stopped("nothing to end by");
        // (As the dump does, by the running system's runner.)
        let real = RealRunner {
            timeout: TIME_LIMIT,
        };
        let held = real.hold_signals();
        assert_eq!(real.stopped(), None);
        if how == "ignored" {
            send(SIGHUP, 100);
            assert_eq!(real.stopped(), None);
            drop(held);
            send(SIGHUP, 100);
            println!("HELD-CHILD-OK");
            return;
        }
        let first = if how == "again" { SIGINT } else { SIGTERM };
        send(first, 0);
        let t0 = Instant::now();
        while real.stopped().is_none() && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        for sig in [SIGHUP, SIGTERM, SIGHUP, SIGTERM] {
            assert_eq!(real.stopped(), Some(first));
            send(sig, 50);
        }
        assert_eq!(real.stopped(), Some(first));
        println!("HELD-CHILD-OK");
        match how.as_str() {
            "again" => send(SIGINT, 5000),
            "after" => {
                drop(held);
                send(SIGHUP, 5000);
            }
            _ => {
                drop(held);
                end_if_stopped("HELD-CHILD-END");
            }
        }
        println!("HELD-CHILD-STILL-HERE");
    }

    /// `held_signals_child`, run in a new process of this test binary, once
    /// for each of its ways to end.
    #[test]
    fn held_signals_in_a_child() {
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        for (how, by) in [
            ("again", Some(SIGINT)),
            ("after", Some(SIGHUP)),
            ("end", Some(SIGTERM)),
            ("ignored", None),
        ] {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.args([
                "--exact",
                "sys::tests::held_signals_child",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env(HELD_CHILD, how)
            .stdin(Stdio::null());
            // The default action for each, whatever these tests run under (a
            // script's background job ignores SIGINT), but for `ignored`.
            let hup = if how == "ignored" { SIG_IGN } else { 0 };
            let actions = move || {
                for (sig, to) in [(SIGINT, 0), (SIGTERM, 0), (SIGHUP, hup)] {
                    // SAFETY: SIG_DFL and SIG_IGN have no precondition.
                    unsafe {
                        signal(sig, to);
                    }
                }
                Ok(())
            };
            // SAFETY: between fork and exec it only calls signal(2), which is
            // async-signal-safe.
            unsafe {
                cmd.pre_exec(actions);
            }
            let out = cmd.output().unwrap();
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(out.status.signal(), by, "{how}: {text}");
            assert_eq!(out.status.success(), by.is_none(), "{how}: {text}");
            assert!(text.contains("HELD-CHILD-OK"), "{how}: {text}");
            assert!(!text.contains("STILL-HERE"), "{how}: {text}");
            assert!(!text.contains("nothing to end by"), "{how}: {text}");
            let ended = text.contains("HELD-CHILD-END");
            assert_eq!(ended, how == "end", "{how}: {text}");
        }
    }

    /// Set (to anything) in `nohup_child`'s process.
    const NOHUP_CHILD: &str = "BKO_HOLT_TEST_NOHUP_CHILD";

    /// In a child started with SIGHUP ignored (`a_nohup_load_ignores_sighup`'s):
    /// after `catch_stop_signals`, a SIGHUP is no stop, and a command run as
    /// load runs them (`sigint_to_default` in its pre_exec) ignores it too.
    #[test]
    fn nohup_child() {
        if std::env::var_os(NOHUP_CHILD).is_none() {
            return;
        }
        use std::os::unix::process::CommandExt;
        assert!(catch_stop_signals());
        assert!(send_signal(std::process::id() as i32, SIGHUP));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!stop_taken());
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "kill -HUP $$; echo alive"]);
        // SAFETY: as load's own pre_exec: only signal(2).
        unsafe {
            cmd.pre_exec(|| {
                sigint_to_default();
                Ok(())
            });
        }
        let out = cmd.stdin(Stdio::null()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "alive\n");
        println!("NOHUP-CHILD-OK");
    }

    /// `nohup_child`, run in a new process of this test binary with SIGHUP
    /// ignored, as `nohup bko-holt load --json ...` starts it.
    #[test]
    fn a_nohup_load_ignores_sighup() {
        use std::os::unix::process::CommandExt;
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "sys::tests::nohup_child",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(NOHUP_CHILD, "1")
        .stdin(Stdio::null());
        // SAFETY: only signal(2), async-signal-safe, between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                signal(SIGHUP, SIG_IGN);
                Ok(())
            });
        }
        let out = cmd.output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("NOHUP-CHILD-OK"),
            "{:?}: {text}",
            out.status
        );
    }

    #[test]
    fn processes_alive_and_started() {
        let me = std::process::id();
        assert!(process_alive(me));
        assert!(!process_alive(0));
        // A child that has exited and been waited for is gone.
        let mut c = Command::new("true").spawn().unwrap();
        let gone = c.id();
        c.wait().unwrap();
        assert!(!process_alive(gone) || process_start(gone).is_none());
        if cfg!(target_os = "linux") {
            let s = process_start(me).unwrap();
            assert!(s.bytes().all(|b| b.is_ascii_digit()), "{s}");
            assert_eq!(process_start(me), Some(s));
        }
        // Elsewhere ps's (the BSDs, and macOS where the tests run): the
        // same whatever load's own locale and zone.
        if !cfg!(any(
            target_os = "linux",
            target_os = "illumos",
            target_os = "solaris",
            target_os = "haiku"
        )) {
            let s = process_start(me).unwrap();
            assert_eq!(process_start(me), Some(s));
        }
    }

    /// illumos's `psinfo_t`, LP64: `pr_pid` at 8, `pr_start` at 88.
    #[test]
    fn psinfo_starts() {
        let mut b = vec![0u8; 416];
        b[8..12].copy_from_slice(&4711i32.to_ne_bytes());
        b[88..96].copy_from_slice(&1_795_000_000i64.to_ne_bytes());
        b[96..104].copy_from_slice(&12_345i64.to_ne_bytes());
        assert_eq!(
            psinfo_start(&b, 4711).as_deref(),
            Some("1795000000.000012345")
        );
        // Another process's, a short read, no time.
        assert_eq!(psinfo_start(&b, 4712), None);
        assert_eq!(psinfo_start(&b[..100], 4711), None);
        b[96..104].copy_from_slice(&1_000_000_000i64.to_ne_bytes());
        assert_eq!(psinfo_start(&b, 4711), None);
        b[88..104].fill(0);
        assert_eq!(psinfo_start(&b, 4711), None);
        assert_eq!(boot_id().is_some(), cfg!(target_os = "haiku"));
    }

    /// Haiku's own (RT14): kept in rootfs at `BOOT_ID_LINK`, every call in
    /// a boot the same.  Printed, for the by-hand check across a clock
    /// change and a restart (docs/design/rescue-tui.md, "The boot's
    /// identity").
    #[cfg(target_os = "haiku")]
    #[test]
    fn haiku_boot_id_kept_in_rootfs() {
        let a = boot_id().unwrap().unwrap();
        assert_eq!(boot_id().unwrap().unwrap(), a);
        let t = std::fs::read_link(BOOT_ID_LINK).unwrap();
        assert_eq!(t.to_str(), Some(a.as_str()));
        eprintln!("boot id {}", a.as_str());
        // The link's folder is rootfs; the boot volume isn't (fs_info's
        // layout, `FSH_NAME`, read right).
        assert_eq!(fs_name(Path::new("/")).unwrap(), "rootfs");
        assert_eq!(fs_name(Path::new("/boot")).unwrap(), "bfs");
        assert!(clock_boot_time().is_some());
    }

    /// `fs_info`'s `fsh_name` (`FSH_NAME`): up to its NUL; none when empty
    /// or unterminated.
    #[test]
    fn fsh_name_read_from_fs_info() {
        let (at, n) = FSH_NAME;
        let mut b = vec![0xffu8; 488];
        b[at..at + n].fill(0);
        assert_eq!(fsh_name_in(&b), None, "empty");
        b[at..at + 6].copy_from_slice(b"rootfs");
        assert_eq!(fsh_name_in(&b).as_deref(), Some("rootfs"));
        b[at..at + n].fill(b'x');
        assert_eq!(fsh_name_in(&b), None, "unterminated");
        assert_eq!(fsh_name_in(&b[..at + 3]), None, "short");
        assert_eq!(clock_boot_time().is_some(), cfg!(target_os = "haiku"));
    }

    /// The boot identity (RT14): the first call makes the link, every
    /// later one reads the same (its bytes not drawn again); a link of
    /// another's, or one that names no identity, is an error and stays.
    #[test]
    fn boot_id_made_once_then_read() {
        let t = Tree::new("boot-id");
        let link = t.root().join("boot-id");
        let calls = std::cell::Cell::new(0);
        let fresh = |b: u8| {
            let calls = &calls;
            move || {
                calls.set(calls.get() + 1);
                let mut x = [b; 16];
                x[0] = 0xab;
                Ok(x)
            }
        };
        let a = boot_id_at(&link, fresh(1)).unwrap();
        assert_eq!(a.as_str(), "ab010101010101010101010101010101");
        assert_eq!(std::fs::read_link(&link).unwrap().to_str(), Some(a.as_str()));
        assert_eq!(boot_id_at(&link, fresh(2)).unwrap(), a);
        assert_eq!(calls.get(), 1, "drawn once");
        // A random source that fails: no link, an error.
        let other = t.root().join("other");
        let e = boot_id_at(&other, || Err("no source".to_string())).unwrap_err();
        assert_eq!(e, "no source");
        assert!(std::fs::symlink_metadata(&other).is_err());
        // Something else at the link: refused, left as it is.
        std::os::unix::fs::symlink("not-an-id", &other).unwrap();
        assert!(boot_id_at(&other, fresh(3)).unwrap_err().contains("names no boot identity"));
        assert_eq!(std::fs::read_link(&other).unwrap().to_str(), Some("not-an-id"));
        std::fs::remove_file(&other).unwrap();
        std::fs::write(&other, "ab010101010101010101010101010101").unwrap();
        assert!(boot_id_at(&other, fresh(4)).unwrap_err().contains("can't read"));
        // Two at once: one makes it, both get that one.
        let race = t.root().join("race");
        let got: Vec<BootId> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..8u8)
                .map(|i| {
                    let race = &race;
                    sc.spawn(move || boot_id_at(race, move || Ok([i + 0x10; 16])).unwrap())
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(got.iter().all(|g| *g == got[0]), "{got:?}");
        assert_eq!(std::fs::read_link(&race).unwrap().to_str(), Some(got[0].as_str()));
        // What parses as one.
        assert!(BootId::parse("0123456789abcdef0123456789abcdef").is_some());
        assert!(BootId::parse("0123456789ABCDEF0123456789abcdef").is_none());
        assert!(BootId::parse("0123456789abcdef").is_none());
        assert!(BootId::parse("0123456789abcdef0123456789abcdeg").is_none());
        assert!(BootId::parse("1800000000").is_none(), "an older mark's boot SECS");
    }

    /// ABRoot's /etc overlay, read in a source the stick opened: the
    /// upper's files win, the lower's show through, a directory lists
    /// both; on the running system (no source) nothing changes.
    #[test]
    fn etc_read_through_the_overlay_upper_only_offline() {
        let t = Tree::new("etc-upper");
        let up = "/var/lib/abroot/etc/vos-b";
        t.file("/etc/fstab", "")
            .file("/etc/hostname", "lower\n")
            .file("/etc/abroot/x", "")
            .file(&format!("{up}/fstab"), "UUID=a / btrfs ro 0 0\n")
            .file(&format!("{up}/machine-id"), "5bb3\n")
            .file(&format!("{up}/abroot/abroot.json"), "{}")
            .file("/var/lib/other", "v");
        let run = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let off = Sys::new(t.root(), Box::new(FakeRunner::default()), true).with_source(Some(
            SourceChroot {
                altroot: "/mnt/bko-src".into(),
                etc_upper: Some(up.trim_start_matches('/').into()),
                ..Default::default()
            },
        ));
        assert_eq!(run.read("/etc/fstab").as_deref(), Some(""));
        assert_eq!(run.read("/etc/machine-id"), None);
        assert_eq!(run.list("/etc/abroot"), vec!["x".to_string()]);
        assert!(!run.offline_source());
        assert!(off.offline_source());
        assert_eq!(
            off.read("/etc/fstab").as_deref(),
            Some("UUID=a / btrfs ro 0 0\n")
        );
        assert_eq!(off.read_trim("/etc/machine-id").as_deref(), Some("5bb3"));
        assert_eq!(off.read_trim("/etc/hostname").as_deref(), Some("lower"));
        assert!(off.is_file("/etc/abroot/abroot.json"));
        assert_eq!(
            off.list("/etc/abroot"),
            vec!["abroot.json".to_string(), "x".to_string()]
        );
        assert!(off.list("/etc").contains(&"machine-id".to_string()));
        assert!(off.list("/etc").contains(&"hostname".to_string()));
        // Only /etc: /etcetera and the rest read as they are.
        assert_eq!(off.read("/var/lib/other").as_deref(), Some("v"));
        assert_eq!(off.p("/etcetera"), run.p("/etcetera"));
        // A link in the upper reads from its place in /etc, not from the
        // upper directory (os-release -> ../usr/lib/os-release); readlink
        // gives its target as it is.
        t.file("/usr/lib/os-release", "ID=vanilla\n")
            .file("/usr/share/zoneinfo/Europe/Rome", "TZif")
            .symlink(&format!("{up}/os-release"), "../usr/lib/os-release")
            .symlink(
                &format!("{up}/localtime"),
                "/usr/share/zoneinfo/Europe/Rome",
            )
            .file(&format!("{up}/real/d/f"), "upper f")
            .symlink(&format!("{up}/alias"), "real")
            .file("/etc/real/d/g", "lower g");
        assert_eq!(off.read("/etc/os-release").as_deref(), Some("ID=vanilla\n"));
        assert_eq!(
            off.readlink("/etc/os-release").as_deref(),
            Some("../usr/lib/os-release")
        );
        assert_eq!(
            off.readlink("/etc/localtime").as_deref(),
            Some("/usr/share/zoneinfo/Europe/Rome")
        );
        assert_eq!(off.read("/etc/localtime").as_deref(), Some("TZif"));
        assert!(off.exists("/etc/os-release"));
        // A directory link in the upper: the path below it through the
        // overlay again (upper's f, the lower's g shows through).
        assert_eq!(off.read("/etc/alias/d/f").as_deref(), Some("upper f"));
        assert_eq!(off.read("/etc/alias/d/g").as_deref(), Some("lower g"));
        assert_eq!(
            off.list("/etc/real/d"),
            vec!["f".to_string(), "g".to_string()]
        );
        // A file in the upper where the path goes on: nothing below it.
        assert_eq!(off.read("/etc/machine-id/x"), None);
        // The running system: no overlay read (the kernel's does).
        assert_eq!(run.read("/etc/os-release"), None);
    }
}
