//! One hook command (docs/design/bko-backup.md, "Hooks"), run as root (the
//! run's own user) in the run's mount namespace, with no shell (`sh -c`
//! only when the hook says so).  It starts with:
//!
//! - an environment of `PATH`, `HOME`, `BKO_BACKUP_STAGE` and
//!   `BKO_BACKUP_STAMP` only, its folder `/`, umask 022;
//! - standard input empty, and no other descriptor: every one above 2 is
//!   closed at its exec, those bko-backup was started with too;
//! - a session of its own, with no controlling terminal: a command that
//!   asks at `/dev/tty` fails at once, as under the timer, never waits
//!   stopped;
//! - the parent-death signal rustic-bko's calls get (decision 6).
//!
//! A timeout, or the run's stop flag for a `pre`, stops its whole process
//! group: SIGTERM, then SIGKILL `GRACE` later.  What the group left is
//! killed once the hook's own process has ended.  A `pre` that ends badly
//! while the stop flag is set was stopped with the run (systemd's stop may
//! signal it along with bko-backup).
//!
//! Its standard output and error go to the run's log, a line at a time (one
//! write each).  A line goes through the run's `Redactor` first (the
//! repository's password, a REST login's, bko-holt's scrubs: no secret
//! reaches a log through a hook); only then is a long one cut into pieces of
//! `LINE_MAX` (at a character's edge).  The log gets `LOG_LINES` of them at
//! most, the result the last `TAIL`.
//!
//! A lock-style hook may leave a process holding its lock, and that process
//! its output.  So the call ends when the hook's own process does: it waits
//! `OUTPUT_GRACE` for the output to close, then leaves the reading to
//! threads of its own.  What is written later still goes to the log, and
//! the pipes are never closed on the holder (its next write would kill it
//! by SIGPIPE).
//!
//! `end_group` ends what a killed run's `pre` left running (its group, as
//! `hooks-pending` recorded it), before the next run's pending `post`s.

use crate::rustic::redact::Redactor;
use std::collections::VecDeque;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The hooks' `PATH`, where a bare `argv[0]` is looked for: tool.rs's
/// with `/usr/local` first (where people put their own scripts).
pub const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
/// Root's home: what `psql`, `mysqldump` and the like read their own
/// files from (`~/.pgpass`, `~/.my.cnf`).
pub const HOME: &str = "/root";
/// The umask a hook starts with (systemd's default for services).
pub const UMASK: u32 = 0o022;

/// Between the group's SIGTERM and its SIGKILL.
pub const GRACE: Duration = Duration::from_secs(10);
/// How long the output may stay open once the hook's process ended.
pub const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// The longest line filtered whole (a longer one is filtered in pieces of
/// this size: a secret across their edge isn't caught).
pub const READ_MAX: usize = 64 * 1024;
/// The longest line written (a longer one goes on in the next).
pub const LINE_MAX: usize = 4096;
/// The most lines one call writes to the log.
pub const LOG_LINES: usize = 10_000;
/// The last lines kept for the result.
pub const TAIL: usize = 3;

/// Which half of a hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Pre,
    Post,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Pre => "pre",
            Stage::Post => "post",
        }
    }
}

/// How a call ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Exit(i32),
    Signal(i32),
    /// `timeout_s` (this many seconds) ran out: the group was stopped.
    TimedOut(u64),
    /// The run's stop flag (a `pre` only): the group was stopped, or the
    /// command not started.
    Stopped,
    /// It couldn't be started: why.
    NotStarted(String),
}

impl End {
    pub fn ok(&self) -> bool {
        *self == End::Exit(0)
    }
}

impl std::fmt::Display for End {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            End::Exit(code) => write!(f, "exited {code}"),
            End::Signal(sig) => write!(f, "was killed by signal {sig}"),
            End::TimedOut(s) => write!(f, "ran past its timeout ({s} s) and was stopped"),
            End::Stopped => write!(f, "was stopped (bko-backup is stopping)"),
            End::NotStarted(why) => write!(f, "couldn't be started ({why})"),
        }
    }
}

/// One call.
pub struct Cmd<'a> {
    pub name: &'a str,
    pub stage: Stage,
    pub argv: &'a [String],
    pub timeout_s: u64,
    /// The run's stamp (`BKO_BACKUP_STAMP`): a killed run's for its
    /// pending posts.
    pub stamp: &'a str,
    /// Stops the call when set (a `pre`'s; never a `post`'s: those run on
    /// the way out of a stopped run).
    pub stop: Option<&'a AtomicBool>,
    /// The run's log.
    pub log: Option<&'a std::fs::File>,
    pub redactor: &'a Arc<Redactor>,
    /// Told the hook's process group once it is started (for
    /// `hooks-pending`: a killed run's `pre` is ended by the next run).
    pub spawned: Option<&'a dyn Fn(Group)>,
}

/// A hook's process group: its leader's PID (the group's ID) and the
/// leader's start time (clock ticks since boot, `/proc/PID/stat`'s 22nd
/// field), so a number used again by another process is told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    pub pgid: i32,
    pub start: u64,
}

/// What a call gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub end: End,
    /// How long it took, its output's `OUTPUT_GRACE` included (0 when it
    /// wasn't started).
    pub secs: u64,
    /// Its last lines of output, filtered.
    pub tail: Vec<String>,
    /// Its output was still open `OUTPUT_GRACE` after it ended (a process
    /// it left holds it).
    pub left_open: bool,
}

/// ARGV0 as run: an absolute path as it is, a bare name looked for in
/// `PATH`.
///
/// # Errors
///
/// A relative path, or a name no folder of `PATH` has as an executable
/// file.
pub fn resolve(argv0: &str) -> Result<PathBuf, String> {
    // autorewritten
    use std::os::unix::fs::PermissionsExt;
    if argv0.starts_with('/') {
        return Ok(PathBuf::from(argv0));
    }
    if argv0.is_empty() || argv0.contains('/') {
        return Err(format!(
            "{argv0:?} is neither an absolute path nor a bare name"
        ));
    }
    let executable = |p: &PathBuf| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    PATH.split(':')
        .map(|dir| Path::new(dir).join(argv0))
        .find(executable)
        .ok_or_else(|| format!("{argv0} isn't in {PATH}"))
}

/// Why the command ARGV0 (as `resolve` finds it) mustn't run as root: it,
/// or a folder on its way (as named and as its links lead), is one another
/// user could change.  None: it may (or isn't there: its call fails as not
/// started).
pub fn unsafe_command(argv0: &str) -> Option<String> {
    let named = resolve(argv0).ok()?;
    let real = std::fs::canonicalize(&named).ok().filter(|r| *r != named);
    let me = bko_holt::sys::euid();
    std::iter::once(&named)
        .chain(&real)
        .flat_map(|way| way.ancestors())
        .find_map(|p| others_can_change(p, me))
}

/// Why another user could change P, a file or folder: it belongs to one who
/// is neither root nor ME (the run's own), or others than its owner may
/// write it (a folder with the sticky bit set excepted: only a file's owner
/// may replace it there).  None too when P can't be looked at.
fn others_can_change(p: &Path, me: u32) -> Option<String> {
    // autorewritten
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(p).ok()?;
    let (owner, mode) = (m.uid(), m.mode());
    if owner != 0 && owner != me {
        return Some(format!("{} belongs to user {owner}", p.display()));
    }
    let sticky_folder = m.is_dir() && mode & 0o1000 != 0;
    if mode & 0o022 != 0 && !sticky_folder {
        return Some(format!(
            "{} can be written by others than its owner (mode {:04o})",
            p.display(),
            mode & 0o7777
        ));
    }
    None
}

#[cfg(target_os = "linux")]
mod sys {
    use std::ffi::{c_int, c_long, c_uint, c_ulong};
    use std::io::{Error, Result};

    pub(super) const SIGTERM: c_int = 15;
    pub(super) const SIGKILL: c_int = 9;
    const ESRCH: i32 = 3;
    const PR_SET_PDEATHSIG: c_int = 1;
    const F_SETFD: c_int = 2;
    const FD_CLOEXEC: c_int = 1;
    const RLIMIT_NOFILE: c_int = 7;
    /// `close_range(2)` (Linux 5.11 for its `CLOEXEC` flag): the same number
    /// on every architecture.
    const SYS_CLOSE_RANGE: c_long = 436;
    const CLOSE_RANGE_CLOEXEC: c_uint = 1 << 2;

    #[repr(C)]
    struct Rlimit {
        cur: c_ulong,
        max: c_ulong,
    }

    // SAFETY: getppid(2), setsid(2), umask(2) and kill(2) take integers
    // and no pointer, so they are safe to call; prctl(2), fcntl(2) and
    // syscall(2) are variadic in every Linux libc; getrlimit(2) writes the
    // struct it is given.
    unsafe extern "C" {
        safe fn getppid() -> c_int;
        safe fn setsid() -> c_int;
        safe fn umask(mask: c_uint) -> c_uint;
        pub(super) safe fn kill(pid: c_int, sig: c_int) -> c_int;
        fn prctl(option: c_int, ...) -> c_int;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        fn syscall(n: c_long, ...) -> c_long;
        fn getrlimit(resource: c_int, rlim: *mut Rlimit) -> c_int;
    }

    /// In the child, between fork and exec: a session of its own (its own
    /// process group, no controlling terminal), `UMASK`, no other
    /// descriptor past the exec, SIGTERM when the parent (PARENT) dies, an
    /// error should it be gone already.  Only async-signal-safe calls, no
    /// allocation, here and in what it calls.
    pub(super) fn child(parent: c_int) -> Result<()> {
        // autorewritten
        if setsid() < 0 {
            return Err(Error::last_os_error());
        }
        umask(super::UMASK);
        cloexec_above_2();
        // SAFETY: PR_SET_PDEATHSIG takes one unsigned long, the signal;
        // the call reads no memory of ours.
        let rc = unsafe { prctl(PR_SET_PDEATHSIG, c_ulong::from(SIGTERM.unsigned_abs())) };
        if rc != 0 {
            return Err(Error::last_os_error());
        }
        // Asked for first, looked at after: a parent that dies in between
        // is caught by one or the other.
        if getppid() != parent {
            return Err(Error::from_raw_os_error(ESRCH));
        }
        Ok(())
    }

    /// Every descriptor above 2 closed at the exec (those bko-backup was
    /// started with included: a caller's `flock` or pipe is no hook's).
    /// Marked, not closed now: a failed exec is told to the parent through
    /// one of them.
    fn cloexec_above_2() {
        // autorewritten
        let first: c_uint = 3;
        // SAFETY: close_range takes three integers; with
        // CLOSE_RANGE_CLOEXEC it only marks descriptors.
        let rc = unsafe { syscall(SYS_CLOSE_RANGE, first, c_uint::MAX, CLOSE_RANGE_CLOEXEC) };
        if rc == 0 {
            return;
        }
        // An older kernel: one by one.
        for fd in 3..fd_top() {
            // SAFETY: F_SETFD takes one int; an fd not open gives EBADF.
            unsafe {
                fcntl(fd, F_SETFD, FD_CLOEXEC);
            }
        }
    }

    /// Where marking one by one ends: the soft limit on descriptors, but at
    /// most 131072 (one above that is missed); 1024 when the limit can't be
    /// read.
    fn fd_top() -> c_int {
        const MOST: c_int = 1 << 17;
        let mut limit = Rlimit { cur: 0, max: 0 };
        // SAFETY: LIMIT is a live struct of getrlimit's layout.
        let rc = unsafe { getrlimit(RLIMIT_NOFILE, &raw mut limit) };
        if rc != 0 {
            return 1024;
        }
        c_int::try_from(limit.cur).map_or(MOST, |n| n.min(MOST))
    }
}

/// Elsewhere (macOS, the BSDs) a hook gets its session and umask, but no
/// parent-death signal, and keeps the descriptors not marked close-on-exec.
#[cfg(not(target_os = "linux"))]
mod sys {
    use std::ffi::c_int;

    pub(super) const SIGTERM: c_int = 15;
    pub(super) const SIGKILL: c_int = 9;

    // SAFETY: setsid(2), umask(2) and kill(2) take integers and no
    // pointer (mode_t is 16 bits on the BSDs and macOS).
    unsafe extern "C" {
        safe fn setsid() -> c_int;
        safe fn umask(mask: u16) -> u16;
        pub(super) safe fn kill(pid: c_int, sig: c_int) -> c_int;
    }

    /// In the child, between fork and exec: only async-signal-safe calls,
    /// no allocation.
    pub(super) fn child(_parent: c_int) -> std::io::Result<()> {
        if setsid() < 0 {
            return Err(std::io::Error::last_os_error());
        }
        umask(0o022); // `UMASK`, as a mode_t
        Ok(())
    }
}

/// C's command, EXE (its `argv[0]` resolved), ready to start as the head of
/// this file says.  C's argv isn't empty.
fn command(exe: &Path, c: &Cmd<'_>) -> std::process::Command {
    // autorewritten
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(exe);
    cmd.arg0(&c.argv[0])
        .args(&c.argv[1..])
        .env_clear()
        .env("PATH", PATH)
        .env("HOME", HOME)
        .env("BKO_BACKUP_STAGE", c.stage.as_str())
        .env("BKO_BACKUP_STAMP", c.stamp)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let parent = i32::try_from(std::process::id()).unwrap_or(0);
    // SAFETY: the closure runs in the child between fork and exec and
    // makes only async-signal-safe calls (setsid, umask, close_range or
    // fcntl, getrlimit, prctl, getppid), allocating nothing.
    unsafe {
        cmd.pre_exec(move || sys::child(parent));
    }
    cmd
}

/// SIG to the process group PID leads (never to "every process", -1, or
/// this one's own group, 0).
fn kill_group(pid: i32, sig: std::ffi::c_int) {
    if pid > 1 {
        sys::kill(-pid, sig);
    }
}

/// PID's process group, start time and whether it is a zombie, from
/// `PROC/PID/stat` (Linux's).
fn stat_of(proc: &Path, pid: &str) -> Option<(i32, u64, bool)> {
    let stat = crate::ns::read_lossy(proc.join(pid).join("stat")).ok()?;
    // pid (comm) state ppid pgrp ...: comm may hold any byte, spaces and
    // ')' too, so the fields are counted from the last ')': the 3rd is the
    // first after it.
    let after_comm: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let field = |n: usize| after_comm.get(n - 3).copied();
    let zombie = matches!(field(3), Some("Z" | "X"));
    Some((field(5)?.parse().ok()?, field(22)?.parse().ok()?, zombie))
}

/// The group a hook started as PID leads (it is its session's leader).
fn group_of(pid: i32) -> Option<Group> {
    let (_, start, _) = stat_of(Path::new("/proc"), &pid.to_string())?;
    Some(Group { pgid: pid, start })
}

/// G's members still running under PROC, in order: the processes of its
/// group started no earlier than its leader.  There are none when the
/// leader's number is another process's now.  (A group is never given a
/// number in use, so a group of that number with its leader gone is G's,
/// but for a new process of that number that made a group and left: not
/// guarded against.)
fn members(proc: &Path, g: Group) -> Vec<i32> {
    // autorewritten
    if g.pgid <= 1 {
        return Vec::new();
    }
    let leader = stat_of(proc, &g.pgid.to_string());
    if leader.is_some_and(|(_, start, _)| start != g.start) {
        return Vec::new();
    }
    let running_member = |name: &str| {
        let pid: i32 = name.parse().ok()?;
        let (pgrp, start, zombie) = stat_of(proc, name)?;
        (pgrp == g.pgid && start >= g.start && !zombie).then_some(pid)
    };
    let Ok(entries) = std::fs::read_dir(proc) else {
        return Vec::new();
    };
    let mut pids: Vec<i32> = entries
        .flatten()
        .filter_map(|e| running_member(e.file_name().to_str()?))
        .collect();
    pids.sort_unstable();
    pids
}

/// Ends what a killed run's hook left running in its group G (its leader
/// had the parent-death SIGTERM; a dump under `sh -c`, a lock holder or a
/// script that traps it may be left): SIGKILL to each member, again until
/// none is left or `GRACE` has passed.  The members killed, and those still
/// there (in the kernel's hands).  Never this process, never group 1.
pub fn end_group(g: Group) -> (Vec<i32>, Vec<i32>) {
    // autorewritten
    let me = i32::try_from(std::process::id()).unwrap_or(0);
    let mut killed = std::collections::BTreeSet::new();
    let until = Instant::now() + GRACE;
    loop {
        let mut left = members(Path::new("/proc"), g);
        left.retain(|pid| *pid != me);
        if left.is_empty() || Instant::now() >= until {
            return (killed.into_iter().collect(), left);
        }
        for pid in left {
            sys::kill(pid, sys::SIGKILL);
            killed.insert(pid);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// What the readers of one call share.
struct Shared {
    /// Before each line: whose it is.
    prefix: String,
    log: Mutex<Option<std::fs::File>>,
    redactor: Arc<Redactor>,
    /// The last `TAIL` pieces.
    tail: Mutex<VecDeque<String>>,
    /// The pieces so far, those the log didn't get too.
    lines: AtomicUsize,
}

impl Shared {
    /// One line of the log: `TIME PREFIX LINE`, in one write (another
    /// call's readers, or the run's own lines, never land inside it).
    fn write(&self, l: &str) {
        let text = format!("{} {}{l}\n", bko_holt::timestamp(), self.prefix);
        if let Ok(mut log) = self.log.lock()
            && let Some(f) = log.as_mut()
        {
            let _ = f.write_all(text.as_bytes());
        }
    }

    /// RAW, a line read (up to `READ_MAX` bytes), filtered whole, then
    /// kept in pieces of at most `LINE_MAX` bytes.
    fn line(&self, raw: &[u8]) {
        let text = String::from_utf8_lossy(raw);
        let line = self.redactor.line(text.trim_end_matches(['\n', '\r']));
        for piece in pieces(&line, LINE_MAX) {
            self.log_piece(piece);
            self.keep_in_tail(piece);
        }
    }

    /// PIECE to the log, unless `LOG_LINES` went there already; the first
    /// one too many is told as such.
    fn log_piece(&self, piece: &str) {
        match self.lines.fetch_add(1, Ordering::SeqCst) {
            ..LOG_LINES => self.write(piece),
            LOG_LINES => self.write("(more output, not kept)"),
            _ => {}
        }
    }

    fn keep_in_tail(&self, piece: &str) {
        if let Ok(mut tail) = self.tail.lock() {
            tail.push_back(piece.to_string());
            if tail.len() > TAIL {
                tail.pop_front();
            }
        }
    }
}

/// LINE cut into pieces of at most MAX bytes, each at a character's edge
/// (an empty line is one empty piece).  MAX must hold any character of LINE
/// (4 always does), or it never ends.
fn pieces(line: &str, max: usize) -> Vec<&str> {
    // autorewritten
    let mut out = Vec::new();
    let mut rest = line;
    while rest.len() > max {
        let (piece, more) = rest.split_at(rest.floor_char_boundary(max));
        out.push(piece);
        rest = more;
    }
    out.push(rest);
    out
}

/// How many bytes at RAW's end begin a character that goes on past it.
fn cut_char(raw: &[u8]) -> usize {
    match std::str::from_utf8(raw) {
        Err(e) if e.error_len().is_none() => raw.len() - e.valid_up_to(),
        _ => 0,
    }
}

/// Reads PIPE to its end, a line at a time (at most `READ_MAX` bytes, a
/// character cut at that edge carried to the next), then says so on DONE.
fn read(pipe: impl Read, s: &Shared, done: &mpsc::Sender<()>) {
    // autorewritten
    let mut pipe = std::io::BufReader::new(pipe);
    let mut raw = Vec::new();
    loop {
        let room = (READ_MAX - raw.len()) as u64;
        let got = pipe.by_ref().take(room).read_until(b'\n', &mut raw);
        if matches!(got, Ok(0) | Err(_)) {
            break;
        }
        // Short of `READ_MAX`, it is the line's end, or the output's.
        let carried = if raw.len() < READ_MAX {
            0
        } else {
            cut_char(&raw)
        };
        let end = raw.len() - carried;
        s.line(&raw[..end]);
        raw.drain(..end);
    }
    // A character never finished, or what came before an error.
    if !raw.is_empty() {
        s.line(&raw);
    }
    raw.fill(0);
    let _ = done.send(());
}

/// Starts a thread reading PIPE into S, telling DONE at its end.
fn reader(
    pipe: impl Read + Send + 'static,
    s: &Arc<Shared>,
    done: &mpsc::Sender<()>,
) -> std::io::Result<()> {
    // autorewritten
    let (s, done) = (Arc::clone(s), done.clone());
    std::thread::Builder::new()
        .name("hook-output".into())
        .spawn(move || read(pipe, &s, &done))?;
    Ok(())
}

/// A hook that was started.
struct Running {
    child: std::process::Child,
    /// Its PID, its group's number too.
    pid: i32,
    /// Told once by each of its two readers, at its pipe's end.
    closed: mpsc::Receiver<()>,
}

impl Running {
    /// Starts C's command and the readers of its output (into SHARED).
    ///
    /// # Errors
    ///
    /// Why it couldn't be: nothing of it is left running.
    fn start(c: &Cmd<'_>, shared: &Arc<Shared>) -> Result<Running, String> {
        // autorewritten
        let argv0 = c.argv.first().ok_or("an empty command")?;
        let exe = resolve(argv0)?;
        let mut child = command(&exe, c)
            .spawn()
            .map_err(|e| format!("{}: {e}", exe.display()))?;
        let pid = i32::try_from(child.id()).unwrap_or(0);
        let (done, closed) = mpsc::channel();
        let readers = [
            child.stdout.take().map(|p| reader(p, shared, &done)),
            child.stderr.take().map(|p| reader(p, shared, &done)),
        ];
        // Of two errors, the last is told.
        if let Some(e) = readers.into_iter().rev().flatten().find_map(Result::err) {
            // No thread to read its output (the system's limit): it never
            // outlives its call.
            kill_group(pid, sys::SIGKILL);
            let _ = child.wait();
            let why = format!("no thread for its output: {e}; stopped");
            shared.write(&End::NotStarted(why.clone()).to_string());
            return Err(why);
        }
        Ok(Running { child, pid, closed })
    }

    /// Waits for its process, stopping the group (SIGTERM, then SIGKILL
    /// `GRACE` later) once there is a reason to (`why_stop`): that reason,
    /// if there was one, and the process's status.
    fn wait(
        &mut self,
        c: &Cmd<'_>,
        begun: Instant,
    ) -> (Option<End>, std::io::Result<std::process::ExitStatus>) {
        // autorewritten
        let mut stopping = None;
        let mut kill_at = None;
        let mut nap = Duration::from_millis(5);
        loop {
            match self.child.try_wait() {
                Ok(None) => {}
                Ok(Some(status)) => return (stopping, Ok(status)),
                Err(e) => return (stopping, Err(e)),
            }
            let now = Instant::now();
            if stopping.is_none() {
                stopping = why_stop(c, now.duration_since(begun));
                if stopping.is_some() {
                    kill_group(self.pid, sys::SIGTERM);
                    kill_at = Some(now + GRACE);
                }
            } else if kill_at.take_if(|at| now >= *at).is_some() {
                kill_group(self.pid, sys::SIGKILL);
            }
            std::thread::sleep(nap);
            nap = (nap * 2).min(Duration::from_millis(100));
        }
    }

    /// Whether its output, which closes with it unless a process it left
    /// holds it, is still open `OUTPUT_GRACE` from now.
    fn left_open(&self) -> bool {
        let until = Instant::now() + OUTPUT_GRACE;
        let closes = || {
            let left = until.saturating_duration_since(Instant::now());
            self.closed.recv_timeout(left).is_ok()
        };
        // One for each reader: `command` pipes both outputs.
        !(closes() && closes())
    }
}

/// Whether the run's stop flag, if C heeds it, is set.
fn stop_set(c: &Cmd<'_>) -> bool {
    c.stop.is_some_and(|s| s.load(Ordering::SeqCst))
}

/// Why C, running for RAN, is to be stopped now, if it is.
fn why_stop(c: &Cmd<'_>, ran: Duration) -> Option<End> {
    if stop_set(c) {
        Some(End::Stopped)
    } else if ran >= Duration::from_secs(c.timeout_s) {
        Some(End::TimedOut(c.timeout_s))
    } else {
        None
    }
}

/// The end a call is told as: why it was stopped (STOPPING), else its
/// status; one that didn't pass while the run's stop flag was set
/// (`STOP_SET`) was stopped with the run (systemd's stop, its control
/// group's SIGTERM, reaches the hook with bko-backup), whatever it says.
fn settle(
    stopping: Option<End>,
    status: std::io::Result<std::process::ExitStatus>,
    stop_set: bool,
) -> End {
    // autorewritten
    use std::os::unix::process::ExitStatusExt;
    if let Some(why) = stopping {
        return why;
    }
    let end = match status {
        Ok(s) => match s.code() {
            Some(code) => End::Exit(code),
            None => End::Signal(s.signal().unwrap_or(0)),
        },
        Err(e) => End::NotStarted(format!("couldn't be waited for: {e}")),
    };
    if stop_set && !end.ok() {
        End::Stopped
    } else {
        end
    }
}

/// What C's readers share, as the call starts.
fn shared_of(c: &Cmd<'_>) -> Shared {
    Shared {
        prefix: format!("hook {} {}: ", c.name, c.stage.as_str()),
        log: Mutex::new(c.log.and_then(|f| f.try_clone().ok())),
        redactor: Arc::clone(c.redactor),
        tail: Mutex::new(VecDeque::new()),
        lines: AtomicUsize::new(0),
    }
}

/// Runs C to its end (spawned from the calling thread, whose death the
/// parent-death signal follows).
pub fn run(c: &Cmd<'_>) -> Outcome {
    // autorewritten
    let begun = Instant::now();
    let shared = Arc::new(shared_of(c));
    shared.write(&c.redactor.line(&format!("$ {}", c.argv.join(" "))));
    let never_ran = |end: End| Outcome {
        end,
        secs: 0,
        tail: Vec::new(),
        left_open: false,
    };
    if stop_set(c) {
        return never_ran(End::Stopped);
    }
    let mut hook = match Running::start(c, &shared) {
        Ok(hook) => hook,
        Err(why) => return never_ran(End::NotStarted(why)),
    };
    if let (Some(tell), Some(g)) = (c.spawned, group_of(hook.pid)) {
        tell(g);
    }
    let (stopping, status) = hook.wait(c, begun);
    let end = settle(stopping, status, stop_set(c));
    if matches!(end, End::Stopped | End::TimedOut(_)) {
        // What its group left (a lock's holder): a stopped hook keeps
        // none, whether it was stopped here or with the run.
        kill_group(hook.pid, sys::SIGKILL);
    }
    let left_open = hook.left_open();
    let tail = shared
        .tail
        .lock()
        .map(|t| t.iter().cloned().collect())
        .unwrap_or_default();
    let secs = begun.elapsed().as_secs();
    let held = if left_open {
        "; a process it left holds its output, which goes on into this log"
    } else {
        ""
    };
    shared.write(&format!("{end} ({secs} s){held}"));
    Outcome {
        end,
        secs,
        tail,
        left_open,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Vec<String> {
        vec!["/bin/sh".into(), "-c".into(), script.into()]
    }

    fn call(argv: &[String], stage: Stage, timeout_s: u64, stop: Option<&AtomicBool>) -> Outcome {
        call_logged(
            argv,
            stage,
            timeout_s,
            stop,
            None,
            &Arc::new(Redactor::new()),
        )
    }

    fn call_logged(
        argv: &[String],
        stage: Stage,
        timeout_s: u64,
        stop: Option<&AtomicBool>,
        log: Option<&std::fs::File>,
        red: &Arc<Redactor>,
    ) -> Outcome {
        run(&Cmd {
            name: "t",
            stage,
            argv,
            timeout_s,
            stamp: "20261221-120000",
            stop,
            log,
            redactor: red,
            spawned: None,
        })
    }

    #[test]
    fn environment_and_folder() {
        let o = call(
            &sh(
                "echo \"[$BKO_BACKUP_STAGE] [$BKO_BACKUP_STAMP] [$PATH] [$HOME] [${RUSTIC_PASSWORD-unset}] [${USER-unset}]\"; pwd; read x; echo \"read $?\"",
            ),
            Stage::Post,
            10,
            None,
        );
        assert_eq!(o.end, End::Exit(0));
        assert_eq!(
            o.tail,
            [
                format!("[post] [20261221-120000] [{PATH}] [/root] [unset] [unset]"),
                "/".to_string(),
                "read 1".to_string()
            ]
        );
        assert!(!o.left_open);
    }

    #[test]
    fn a_bare_name_is_looked_for_in_path() {
        // sh is in one of PATH's folders on every Linux this builds for.
        let o = call(
            &["sh".into(), "-c".into(), "exit 4".into()],
            Stage::Pre,
            10,
            None,
        );
        assert_eq!(o.end, End::Exit(4));
        assert!(!o.end.ok());
        let o = call(&["no-such-hook-here".into()], Stage::Pre, 10, None);
        assert!(
            matches!(&o.end, End::NotStarted(w) if w.contains("isn't in")),
            "{o:?}"
        );
        let o = call(&["/nonexistent/dump".into()], Stage::Pre, 10, None);
        assert!(matches!(o.end, End::NotStarted(_)), "{o:?}");
        assert!(resolve("bin/x").is_err());
        assert_eq!(resolve("/x/y").unwrap(), PathBuf::from("/x/y"));
    }

    #[test]
    fn a_timeout_stops_the_whole_group() {
        let t = bko_holt::testutil::TempDir::new("bkob-hook-to");
        let pidf = t.path().join("pid");
        let o = call(
            &sh(&format!(
                "sleep 30 & echo $! > {}; exec sleep 30",
                pidf.display()
            )),
            Stage::Pre,
            1,
            None,
        );
        assert_eq!(o.end, End::TimedOut(1));
        assert!(o.secs < 10);
        let pid: i32 = std::fs::read_to_string(&pidf)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // The background sleep went with its group (reaped by init).
        let gone = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            sys::kill(pid, 0) != 0
                || std::fs::read_to_string(format!("/proc/{pid}/stat"))
                    .is_ok_and(|s| s.contains(") Z "))
        });
        assert!(gone, "the group's other process lives on");
    }

    #[test]
    fn the_stop_flag_stops_a_pre() {
        let stop = AtomicBool::new(false);
        let t0 = Instant::now();
        let o = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                stop.store(true, Ordering::SeqCst);
            });
            call(&sh("exec sleep 30"), Stage::Pre, 60, Some(&stop))
        });
        assert_eq!(o.end, End::Stopped);
        assert!(t0.elapsed() < Duration::from_secs(5));
        // Set already: not started.
        let o = call(&sh("echo ran"), Stage::Pre, 60, Some(&stop));
        assert_eq!(o.end, End::Stopped);
        assert!(o.tail.is_empty());
    }

    #[test]
    fn a_lock_holder_left_behind_doesnt_hold_the_call() {
        let t = bko_holt::testutil::TempDir::new("bkob-hook-hold");
        let pidf = t.path().join("pid");
        let t0 = Instant::now();
        // The holder keeps the hook's stdout and stderr open.
        let o = call(
            &sh(&format!(
                "echo taken; sleep 60 & echo $! > {}; exit 0",
                pidf.display()
            )),
            Stage::Pre,
            30,
            None,
        );
        assert_eq!(o.end, End::Exit(0));
        assert!(o.left_open);
        assert!(t0.elapsed() < Duration::from_secs(10));
        assert_eq!(o.tail, ["taken"]);
        let pid: i32 = std::fs::read_to_string(&pidf)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // Still holding: a hook that ended by itself keeps what it left.
        assert_eq!(sys::kill(pid, 0), 0);
        sys::kill(pid, sys::SIGKILL);
    }

    #[test]
    fn output_goes_to_the_log_filtered_and_capped() {
        let t = bko_holt::testutil::TempDir::new("bkob-hook-log");
        let p = t.path().join("run.log");
        let f = std::fs::File::create(&p).unwrap();
        let mut red = Redactor::new();
        red.learn_password("hunter2 horse");
        let red = Arc::new(red);
        let o = call_logged(
            &sh(&format!(
                "echo 'pw: hunter2 horse'; echo err >&2; i=0; while [ $i -lt {} ]; do echo x; i=$((i+1)); done; printf '%05000d' 0",
                LOG_LINES + 5
            )),
            Stage::Pre,
            30,
            None,
            Some(&f),
            &red,
        );
        assert_eq!(o.end, End::Exit(0));
        let log = std::fs::read_to_string(&p).unwrap();
        assert!(!log.contains("hunter2"), "a password in the log");
        assert!(log.contains("hook t pre: pw: ***"));
        assert!(log.contains("hook t pre: err"));
        assert!(log.contains("hook t pre: (more output, not kept)"));
        assert!(log.contains("hook t pre: exited 0 ("));
        assert!(log.contains("hook t pre: $ /bin/sh -c"));
        let kept = log.lines().filter(|l| l.contains("hook t pre: x")).count();
        assert!(kept < LOG_LINES, "{kept}");
        // The last line, longer than LINE_MAX, goes in two.
        assert_eq!(o.tail.len(), TAIL);
        assert_eq!(o.tail[TAIL - 1].len(), 5000 - LINE_MAX);
    }

    #[test]
    fn killed_by_a_signal() {
        let o = call(&sh("kill -9 $$"), Stage::Post, 10, None);
        assert_eq!(o.end, End::Signal(9));
        assert_eq!(o.end.to_string(), "was killed by signal 9");
    }

    #[test]
    fn its_own_session_umask_and_no_other_descriptor() {
        // SAFETY: dup(2) takes an integer; the copy has no close-on-exec
        // flag, as a descriptor bko-backup was started with may not.
        unsafe extern "C" {
            safe fn dup(fd: i32) -> i32;
            safe fn close(fd: i32) -> i32;
        }
        let f = std::fs::File::open("/dev/null").unwrap();
        let open = dup(std::os::fd::AsRawFd::as_raw_fd(&f));
        assert!(open > 2);
        let o = call(
            &sh(&format!(
                "set -- $(sed 's/.*) //' /proc/$$/stat); echo \"sid $4 pgrp $3 me $$\"; umask; [ -e /proc/$$/fd/{open} ] && f=leaked || f=closed; ( : </dev/tty ) 2>/dev/null && echo \"$f tty\" || echo \"$f no-tty\""
            )),
            Stage::Pre,
            10,
            None,
        );
        close(open);
        assert_eq!(o.end, End::Exit(0), "{o:?}");
        let me = o.tail[0].rsplit(' ').next().unwrap().to_string();
        assert_eq!(o.tail[0], format!("sid {me} pgrp {me} me {me}"), "{o:?}");
        assert_eq!(o.tail[1..], ["0022", "closed no-tty"], "{o:?}");
    }

    #[test]
    fn a_hook_ended_badly_while_the_run_stops_was_stopped() {
        use std::os::unix::process::ExitStatusExt;
        let st = |raw: i32| Ok(std::process::ExitStatus::from_raw(raw));
        // Killed by the stop's SIGTERM before the wait saw the flag.
        assert_eq!(settle(None, st(15), true), End::Stopped);
        assert_eq!(settle(None, st(143 << 8), true), End::Stopped);
        assert_eq!(settle(None, st(1 << 8), true), End::Stopped);
        // Passed all the same; no flag; stopped by the wait itself.
        assert_eq!(settle(None, st(0), true), End::Exit(0));
        assert_eq!(settle(None, st(15), false), End::Signal(15));
        assert_eq!(settle(None, st(1 << 8), false), End::Exit(1));
        assert_eq!(
            settle(Some(End::TimedOut(5)), st(15), true),
            End::TimedOut(5)
        );
        // In a real call: the hook killed by the same signal as the run.
        let stop = AtomicBool::new(false);
        let o = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                stop.store(true, Ordering::SeqCst);
            });
            call(
                &sh("sleep 1; kill -TERM $$; sleep 5"),
                Stage::Pre,
                60,
                Some(&stop),
            )
        });
        assert_eq!(o.end, End::Stopped);
    }

    #[test]
    fn a_secret_across_a_cut_is_filtered() {
        let t = bko_holt::testutil::TempDir::new("bkob-hook-cut");
        let p = t.path().join("run.log");
        let f = std::fs::File::create(&p).unwrap();
        let mut red = Redactor::new();
        red.learn_password("hunter2 horse");
        let red = Arc::new(red);
        // The password over the 4 KiB edge, then a character over it.
        let pad = LINE_MAX - 5;
        let o = call_logged(
            &sh(&format!(
                "printf '%0{pad}d' 0; echo 'hunter2 horse'; printf '%0{}d' 0; printf '\\303\\251 end\\n'",
                LINE_MAX - 1
            )),
            Stage::Pre,
            30,
            None,
            Some(&f),
            &red,
        );
        assert_eq!(o.end, End::Exit(0));
        let log = std::fs::read_to_string(&p).unwrap();
        assert!(!log.contains("hunter"), "a password in the log");
        assert!(!log.contains("horse"), "a password in the log");
        assert!(!log.contains('\u{fffd}'), "a character cut");
        assert!(log.contains("\u{e9} end"), "{}", &log[log.len() - 200..]);
        assert!(log.lines().all(|l| l.len() < LINE_MAX + 100));
        // The pieces of a long line each fit, at a character's edge.
        assert_eq!(pieces("", 4), [""]);
        assert_eq!(pieces("abcdefgh", 4), ["abcd", "efgh"]);
        assert_eq!(pieces("ab\u{e9}cd", 3), ["ab", "\u{e9}c", "d"]);
        assert_eq!(cut_char(b"ab\xc3"), 1);
        assert_eq!(cut_char(b"ab\xc3\xa9"), 0);
        assert_eq!(cut_char(b"\xff ab"), 0);
    }

    #[test]
    fn a_killed_run_s_group_is_ended() {
        let t = bko_holt::testutil::TempDir::new("bkob-hook-group");
        let pidf = t.path().join("pid");
        let got = Mutex::new(None);
        let tell = |g: Group| *got.lock().unwrap() = Some(g);
        // What a killed run's pre leaves: its leader gone, a member on.
        let o = run(&Cmd {
            name: "t",
            stage: Stage::Pre,
            argv: &sh(&format!(
                "sleep 60 >/dev/null 2>&1 & echo $! > {}; exit 0",
                pidf.display()
            )),
            timeout_s: 30,
            stamp: "20261221-120000",
            stop: None,
            log: None,
            redactor: &Arc::new(Redactor::new()),
            spawned: Some(&tell),
        });
        assert_eq!(o.end, End::Exit(0));
        let g = got.lock().unwrap().expect("the group told");
        let pid: i32 = std::fs::read_to_string(&pidf)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(sys::kill(pid, 0), 0);
        // A group recorded as started after its member: not that member's,
        // left alone.  (Past the member's own start, not the leader's: sh
        // forks the member in a later clock tick about one time in ten, and
        // a member started at the leader's start + 1 is that group's.)
        let (_, mstart, _) = stat_of(Path::new("/proc"), &pid.to_string()).unwrap();
        assert!(mstart >= g.start, "{mstart} {g:?}");
        let (k, left) = end_group(Group {
            pgid: g.pgid,
            start: mstart + 1,
        });
        assert!(k.is_empty() && left.is_empty(), "{k:?} {left:?}");
        assert_eq!(members(Path::new("/proc"), g), [pid]);
        let (k, left) = end_group(g);
        assert_eq!((k, left), (vec![pid], vec![]));
        let gone = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            sys::kill(pid, 0) != 0
                || std::fs::read_to_string(format!("/proc/{pid}/stat"))
                    .is_ok_and(|s| s.contains(") Z "))
        });
        assert!(gone);
        // Group 1, never.
        assert!(members(Path::new("/proc"), Group { pgid: 1, start: 0 }).is_empty());
    }

    #[test]
    fn a_group_s_members_go_by_its_number_and_start() {
        let t = bko_holt::testutil::TempDir::new("bkob-hook-proc");
        let p = t.path();
        let stat = |pid: i32, comm: &str, state: &str, pgrp: i32, start: u64| {
            let d = p.join(pid.to_string());
            std::fs::create_dir_all(&d).unwrap();
            // pid (comm) state ppid pgrp session tty tpgid flags, 4 fault
            // counts, 4 times, priority nice threads itrealvalue starttime.
            std::fs::write(
                d.join("stat"),
                format!(
                    "{pid} ({comm}) {state} 1 {pgrp} {pgrp} 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0\n"
                ),
            )
            .unwrap();
        };
        let g = Group {
            pgid: 500,
            start: 1000,
        };
        // Its leader gone: started in its tick, later, a zombie, before it,
        // another group's.
        stat(501, "sleep", "S", 500, 1000);
        stat(502, "a) b", "R", 500, 1001);
        stat(503, "dump", "Z", 500, 1002);
        stat(504, "old", "S", 500, 999);
        stat(505, "other", "S", 600, 1001);
        std::fs::create_dir(p.join("self")).unwrap();
        assert_eq!(members(p, g), [501, 502]);
        assert_eq!(members(p, Group { start: 1001, ..g }), [502]);
        // Its leader there: itself too.
        stat(500, "sh", "S", 500, 1000);
        assert_eq!(members(p, g), [500, 501, 502]);
        // Its number another process's now: none.
        stat(500, "new", "S", 500, 2000);
        assert!(members(p, g).is_empty());
        assert!(members(p, Group { pgid: 1, start: 0 }).is_empty());
    }

    /// A process's name is any 15 bytes: a script's longer one cut inside a
    /// letter, one with a `)`, spaces and a line's end in it.
    #[test]
    fn a_process_s_name_is_any_bytes() {
        let t = bko_holt::testutil::TempDir::new("bkob-hook-comm");
        std::fs::create_dir(t.path().join("500")).unwrap();
        for comm in [
            &b"\xd1\x80\xd0\xb5\xd0\xb7\xd0\xb5\xd1\x80\xd0\xb2\xd0\xbd\xd0"[..],
            b"\xe9) Z 1 2 3 (",
            b") Z 1\n) R",
        ] {
            let after = b") S 1 400 400 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 1000 0\n";
            let stat = [&b"500 ("[..], comm, after].concat();
            std::fs::write(t.path().join("500/stat"), stat).unwrap();
            assert_eq!(
                stat_of(t.path(), "500"),
                Some((400, 1000, false)),
                "{}",
                comm.escape_ascii()
            );
        }
    }

    #[test]
    fn commands_others_could_change_are_named() {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(unsafe_command("sh"), None);
        assert_eq!(unsafe_command("/nonexistent/x"), None);
        let t = bko_holt::testutil::TempDir::new("bkob-hook-safe");
        let d = t.path().join("bin");
        std::fs::create_dir(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        let x = d.join("dump");
        std::fs::write(&x, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&x, std::fs::Permissions::from_mode(0o755)).unwrap();
        let xs = x.display().to_string();
        assert_eq!(unsafe_command(&xs), None);
        std::fs::set_permissions(&x, std::fs::Permissions::from_mode(0o775)).unwrap();
        assert!(
            unsafe_command(&xs).is_some_and(|w| w.contains("mode 0775")),
            "{:?}",
            unsafe_command(&xs)
        );
        std::fs::set_permissions(&x, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(unsafe_command(&xs).is_some());
        // Sticky: only the file's owner may replace it.
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o1777)).unwrap();
        assert_eq!(unsafe_command(&xs), None);
        // Through a link in an open folder.
        let l = t.path().join("open");
        std::fs::create_dir(&l).unwrap();
        std::fs::set_permissions(&l, std::fs::Permissions::from_mode(0o777)).unwrap();
        std::os::unix::fs::symlink(&x, l.join("dump")).unwrap();
        assert!(unsafe_command(&l.join("dump").display().to_string()).is_some());
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}
