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
use bko_holt::recovery::{zeroize_bytes, zeroize_string};
use std::collections::VecDeque;
use std::fs::Metadata;
use std::io::{ErrorKind, Read, Write};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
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
/// or a folder or link on its way (as named and as its links lead), is one
/// another user could change.  None: it may (or isn't there: its call fails
/// as not started).
pub fn unsafe_command(argv0: &str) -> Option<String> {
    unsafe_path(&resolve(argv0).ok()?).ok()?
}

/// `unsafe_command` for NAMED, an absolute path.
///
/// # Errors
///
/// Nothing on its way is unsafe, but it isn't there (or can't be looked at).
fn unsafe_path(named: &Path) -> std::io::Result<Option<String>> {
    // autorewritten
    let real = std::fs::canonicalize(named).ok().filter(|r| r != named);
    let me = bko_holt::sys::euid();
    let (seen, end) = way(named);
    // The two ends' own folders first, each from the command up: what is
    // told is the nearest to it.
    let why = std::iter::once(named)
        .chain(real.as_deref())
        .flat_map(Path::ancestors)
        .find_map(|p| others_can_change(p, &std::fs::metadata(p).ok()?, me))
        .or_else(|| seen.iter().find_map(|(p, m)| others_can_change(p, m, me)));
    match why {
        Some(why) => Ok(Some(why)),
        None => end.map(|()| None),
    }
}

/// Whether EXE (as `resolve` gives it) may be started now: the run's start
/// looked at it, but it may be another by now, or not have been there.
///
/// Between this and the exec no other user can put another in its place:
/// each folder, link and file on its way was there, and is one only root or
/// the run's user can change or replace.  That holds for none that is
/// missing (in a sticky folder anybody may make it in that instant), so a
/// command that isn't there is never tried.
///
/// # Errors
///
/// Why it may not.
fn may_start(exe: &Path) -> Result<(), String> {
    let shown = exe.display();
    match unsafe_path(exe) {
        Ok(None) => Ok(()),
        Ok(Some(why)) => Err(format!(
            "{shown} is refused, as it would run as root: {why}"
        )),
        Err(e) => Err(format!("{shown}: {e}")),
    }
}

/// Every folder and link the kernel goes through from `/` to NAMED (an
/// absolute path), and the file at its end, in that order.  With an error
/// they are as far as it gets: one isn't there, or there are too many links.
fn way(named: &Path) -> (Vec<(PathBuf, Metadata)>, std::io::Result<()>) {
    // autorewritten
    /// Linux's limit: one more and the path can't be opened.
    const MOST_LINKS: usize = 40;
    let mut seen = Vec::new();
    let mut links = 0;
    // No link in it, so its parent is its `..`.
    let mut at = PathBuf::new();
    let mut ahead = named.to_path_buf();
    loop {
        let mut names = ahead.components();
        let Some(name) = names.next() else {
            return (seen, Ok(()));
        };
        let rest = names.as_path().to_path_buf();
        if matches!(name, Component::ParentDir | Component::CurDir) {
            if name == Component::ParentDir {
                at.pop();
            }
            ahead = rest;
            continue;
        }
        let next = at.join(name);
        let m = match next.symlink_metadata() {
            Ok(m) => m,
            Err(e) => return (seen, Err(e)),
        };
        let target = m.is_symlink().then(|| std::fs::read_link(&next));
        seen.push((next.clone(), m));
        ahead = match target {
            None => {
                at = next;
                rest
            }
            Some(Ok(to)) if links < MOST_LINKS => {
                links += 1;
                to.join(rest)
            }
            Some(Ok(_)) => return (seen, Err(std::io::Error::other("too many links"))),
            Some(Err(e)) => return (seen, Err(e)),
        };
    }
}

/// Why another user could change P, a file, folder or link (M is what it
/// is): it belongs to one who is neither root nor ME (the run's own), or
/// others than its owner may write it (a folder with the sticky bit set
/// excepted: only a file's or link's owner may replace it there).
fn others_can_change(p: &Path, m: &Metadata, me: u32) -> Option<String> {
    // autorewritten
    use std::os::unix::fs::MetadataExt;
    if m.is_symlink() {
        // Nobody can write to a link, only put another in its place.  Its
        // owner can where a sticky folder lets others write; in a closed
        // one a link of any user's is harmless (tar unpacks such).
        let folder = p.parent().map(std::fs::metadata);
        if matches!(folder, Some(Ok(f)) if f.mode() & 0o022 == 0) {
            return None;
        }
    }
    let (owner, mode) = (m.uid(), m.mode());
    if owner != 0 && owner != me {
        return Some(format!("{} belongs to user {owner}", p.display()));
    }
    let sticky_folder = m.is_dir() && mode & 0o1000 != 0;
    if mode & 0o022 != 0 && !sticky_folder && !m.is_symlink() {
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
        let mut copy = String::new();
        let text = if let Ok(text) = std::str::from_utf8(raw) {
            text
        } else {
            copy = lossy(raw);
            &copy
        };
        let line = self.redactor.line(text.trim_end_matches(['\n', '\r']));
        zeroize_string(&mut copy);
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

/// RAW as `String::from_utf8_lossy` has it, its room taken at once: a
/// string that grew would leave copies of it in memory.
fn lossy(raw: &[u8]) -> String {
    // autorewritten
    const BAD: char = char::REPLACEMENT_CHARACTER;
    let mut text = String::with_capacity(raw.len() * BAD.len_utf8());
    for chunk in raw.utf8_chunks() {
        text.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            text.push(BAD);
        }
    }
    text
}

/// Output read and not filtered yet, so it may hold a secret: it is only
/// here, in room that never grows, and wiped once done with.
struct Raw {
    /// `READ_MAX` bytes, all 0 but those of `at`.
    bytes: Box<[u8]>,
    at: Range<usize>,
}

impl Raw {
    fn new() -> Raw {
        Raw {
            bytes: vec![0; READ_MAX].into(),
            at: 0..0,
        }
    }

    fn held(&self) -> &[u8] {
        &self.bytes[self.at.clone()]
    }

    /// Reads once from PIPE, to behind what is held (less than `READ_MAX`):
    /// how many bytes came, 0 at its end.
    fn fill(&mut self, mut pipe: impl Read) -> std::io::Result<usize> {
        // autorewritten
        let Range { start, end } = self.at;
        let len = end - start;
        self.bytes.copy_within(start..end, 0);
        zeroize_bytes(&mut self.bytes[start.max(len)..end]);
        self.at = 0..len;
        loop {
            match pipe.read(&mut self.bytes[len..]) {
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
                Ok(n) => {
                    self.at.end += n;
                    return Ok(n);
                }
            }
        }
    }

    /// Hands the first N bytes held to S, as a line, and wipes them.
    fn line(&mut self, n: usize, s: &Shared) {
        let line = &mut self.bytes[self.at.start..][..n];
        s.line(line);
        zeroize_bytes(line);
        self.at.start += n;
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        zeroize_bytes(&mut self.bytes);
    }
}

/// Reads PIPE to its end, a line at a time (at most `READ_MAX` bytes, a
/// character cut at that edge carried to the next), then says so on DONE.
fn read(mut pipe: impl Read, s: &Shared, done: &mpsc::Sender<()>) {
    // autorewritten
    let mut raw = Raw::new();
    // How many of the bytes held are known to have no line break.
    let mut seen = 0;
    loop {
        let held = raw.held();
        let line = match held[seen..].iter().position(|b| *b == b'\n') {
            Some(at) => seen + at + 1,
            None if held.len() == READ_MAX => READ_MAX - cut_char(held),
            None => {
                seen = held.len();
                if matches!(raw.fill(&mut pipe), Ok(0) | Err(_)) {
                    break;
                }
                continue;
            }
        };
        raw.line(line, s);
        seen = 0;
    }
    // The last line has no break, or an error came.
    let left = raw.held().len();
    if left > 0 {
        raw.line(left, s);
    }
    // Wiped before the call may end.
    drop(raw);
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
        may_start(&exe)?;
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
    // The program only: an argument may hold a password the redactor can't
    // know, and run.log is copied to the drive unencrypted.
    let program = c.argv.first().map_or("", String::as_str);
    shared.write(&c.redactor.line(&format!("$ {program}")));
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
    use bko_holt::testutil::TempDir;
    use std::fs::File;
    use std::sync::LazyLock;

    /// The repository's password, as every test's redactor knows it.
    const SECRET: &str = "hunter2 horse";

    static REDACTOR: LazyLock<Arc<Redactor>> = LazyLock::new(|| {
        let mut r = Redactor::new();
        r.learn_password(SECRET);
        Arc::new(r)
    });

    fn words(argv: &[&str]) -> Vec<String> {
        argv.iter().map(ToString::to_string).collect()
    }

    fn sh(script: &str) -> Vec<String> {
        words(&["/bin/sh", "-c", script])
    }

    /// A `pre` with nothing special to it: a test names what it changes.
    fn pre(argv: &[String]) -> Cmd<'_> {
        // autorewritten
        Cmd {
            name: "t",
            stage: Stage::Pre,
            argv,
            timeout_s: 60,
            stamp: "20261221-120000",
            stop: None,
            log: None,
            redactor: &REDACTOR,
            spawned: None,
        }
    }

    /// What F gives once it gives something, waited for far longer than a
    /// loaded machine needs.
    fn soon<T>(mut f: impl FnMut() -> Option<T>) -> Option<T> {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let got = f();
            if got.is_some() || Instant::now() >= until {
                return got;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A folder for what one test's hooks write, and a run's log in it.
    struct Desk {
        dir: TempDir,
        log: File,
    }

    impl Desk {
        fn new(tag: &str) -> Desk {
            let dir = TempDir::new(&format!("bkob-hook-{tag}"));
            let log = File::create(dir.path().join("run.log")).unwrap();
            Desk { dir, log }
        }

        fn path(&self, name: &str) -> String {
            self.dir.path().join(name).display().to_string()
        }

        /// The number a script writes to the file NAME, waited for.
        fn number(&self, name: &str) -> i32 {
            let line = || std::fs::read_to_string(self.path(name)).ok();
            soon(|| line()?.strip_suffix('\n')?.parse().ok()).expect("a script's number")
        }

        /// The log's lines, each without its time.
        fn lines(&self) -> Vec<String> {
            let log = std::fs::read_to_string(self.path("run.log")).unwrap();
            // Not `lines`, which would take a "\r" away too.
            log.split_terminator('\n')
                .map(|l| l.split_once(' ').expect("a time").1.to_string())
                .collect()
        }

        /// What a hook's readers share, its log this one.
        fn shared(&self) -> Shared {
            Shared {
                prefix: "P ".into(),
                log: Mutex::new(Some(self.log.try_clone().unwrap())),
                redactor: Arc::clone(&REDACTOR),
                tail: Mutex::new(VecDeque::new()),
                lines: AtomicUsize::new(0),
            }
        }
    }

    /// A process a hook left (its number), killed when the test ends.
    struct Left(i32);

    impl Left {
        /// There, and no zombie (its new parent may be slow to reap it).
        fn alive(&self) -> bool {
            let stat = std::fs::read_to_string(format!("/proc/{}/stat", self.0));
            stat.is_ok_and(|s| !s.contains(") Z ") && !s.contains(") X "))
        }

        fn dies(&self) -> bool {
            soon(|| (!self.alive()).then_some(())).is_some()
        }

        /// Alive, and not about to die of a signal just sent.
        fn stays(&self) -> bool {
            std::thread::sleep(Duration::from_millis(100));
            self.alive()
        }
    }

    impl Drop for Left {
        fn drop(&mut self) {
            if self.0 > 1 && self.alive() {
                sys::kill(self.0, sys::SIGKILL);
            }
        }
    }

    /// Set in the environment of a test's second run.
    const AGAIN: &str = "BKO_HOOK_TEST_AGAIN";

    fn is_again() -> bool {
        std::env::var_os(AGAIN).is_some()
    }

    /// The command that runs the test NAME once more, alone, in a process
    /// of its own (for what is a whole process's, not a thread's).
    fn again(name: &str) -> Vec<String> {
        let exe = std::env::current_exe().unwrap().display().to_string();
        let (_crate, module) = module_path!().split_once("::").unwrap();
        words(&[&exe, "--exact", &format!("{module}::{name}")])
    }

    /// Runs CMD, an `again` in some way, and wants its one test passed.
    fn passes_again(cmd: &mut std::process::Command) {
        let o = cmd.env(AGAIN, "1").output().unwrap();
        let said = String::from_utf8_lossy(&o.stdout);
        assert!(o.status.success() && said.contains("1 passed"), "{o:?}");
    }

    // The words.

    #[test]
    fn the_numbers_and_the_words() {
        // autorewritten
        assert_eq!(
            PATH,
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
        );
        assert_eq!((HOME, UMASK), ("/root", 0o022));
        assert_eq!((GRACE.as_secs(), OUTPUT_GRACE.as_secs()), (10, 2));
        assert_eq!(
            (READ_MAX, LINE_MAX, LOG_LINES, TAIL),
            (65536, 4096, 10_000, 3)
        );
        assert_eq!((Stage::Pre.as_str(), Stage::Post.as_str()), ("pre", "post"));
        for (end, text) in [
            (End::Exit(0), "exited 0"),
            (End::Exit(4), "exited 4"),
            (End::Signal(9), "was killed by signal 9"),
            (
                End::TimedOut(5),
                "ran past its timeout (5 s) and was stopped",
            ),
            (End::Stopped, "was stopped (bko-backup is stopping)"),
            (End::NotStarted("why".into()), "couldn't be started (why)"),
        ] {
            assert_eq!(end.to_string(), text);
            assert_eq!(end.ok(), end == End::Exit(0), "{end}");
        }
    }

    // The commands.

    #[test]
    fn a_bare_name_is_looked_for_in_path() {
        // autorewritten
        // sh is in one of PATH's folders on every Linux this builds for.
        let first = PATH
            .split(':')
            .map(|d| PathBuf::from(format!("{d}/sh")))
            .find(|p| p.exists());
        assert_eq!(resolve("sh").ok(), first);
        // As it is, there or not.
        assert_eq!(resolve("/x/../y"), Ok(PathBuf::from("/x/../y")));
        // "." is in each of them, but is a folder.
        for name in ["no-such-hook-here", "."] {
            assert_eq!(resolve(name), Err(format!("{name} isn't in {PATH}")));
        }
        for name in ["bin/x", "./x", "x/", ""] {
            assert_eq!(
                resolve(name),
                Err(format!(
                    "{name:?} is neither an absolute path nor a bare name"
                ))
            );
        }
    }

    fn chmod(p: &str, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn commands_others_could_change_are_named() {
        // autorewritten
        let desk = Desk::new("safe");
        let [outer, bin, dump] = ["outer", "outer/bin", "outer/bin/dump"].map(|p| desk.path(p));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(&dump, "").unwrap();
        for p in [&outer, &bin, &dump] {
            chmod(p, 0o755);
        }
        for fine in ["sh", "/nonexistent/x", "no-such-hook-here", "bin/x", &dump] {
            assert_eq!(unsafe_command(fine), None, "{fine}");
        }
        let open = |p: &str, mode: &str| {
            Some(format!(
                "{p} can be written by others than its owner (mode {mode})"
            ))
        };
        for (p, mode, why) in [
            (&dump, 0o775, open(&dump, "0775")),
            (&dump, 0o757, open(&dump, "0757")),
            (&bin, 0o777, open(&bin, "0777")),
            (&outer, 0o770, open(&outer, "0770")),
            // Sticky: only the file's owner may replace it.
            (&bin, 0o1777, None),
            // That is a folder's bit: a file's means nothing.
            (&dump, 0o1777, open(&dump, "1777")),
        ] {
            chmod(p, mode);
            assert_eq!(unsafe_command(&dump), why);
            chmod(p, 0o755);
        }
        // Through a link: its own folder counts, and the one it leads to.
        let [links, link] = ["links", "links/dump"].map(|p| desk.path(p));
        std::fs::create_dir(&links).unwrap();
        std::os::unix::fs::symlink(&dump, &link).unwrap();
        chmod(&links, 0o755);
        assert_eq!(unsafe_command(&link), None);
        chmod(&bin, 0o777);
        assert_eq!(unsafe_command(&link), open(&bin, "0777"));
        chmod(&links, 0o777);
        assert_eq!(unsafe_command(&link), open(&links, "0777"));
    }

    /// Each link's own folder counts, not only the first's and the last's.
    #[test]
    fn a_chain_of_links_is_followed_link_by_link() {
        // autorewritten
        use std::os::unix::fs::symlink;
        let desk = Desk::new("chain");
        let [a, b, c] = ["a", "b", "c"].map(|d| desk.path(d));
        for d in [&a, &b, &c] {
            std::fs::create_dir(d).unwrap();
            chmod(d, 0o755);
        }
        std::fs::write(format!("{c}/dump"), "").unwrap();
        chmod(&format!("{c}/dump"), 0o755);
        // A file's link, relative, then absolute; and a folder's.
        symlink("../b/dump", format!("{a}/dump")).unwrap();
        symlink(format!("{c}/dump"), format!("{b}/dump")).unwrap();
        symlink("../b/.././c", format!("{a}/dir")).unwrap();
        for named in [format!("{a}/dump"), format!("{a}/dir/dump")] {
            assert_eq!(unsafe_command(&named), None);
            for (mode, why) in [
                (0o1777, None),
                (
                    0o777,
                    Some(format!(
                        "{b} can be written by others than its owner (mode 0777)"
                    )),
                ),
            ] {
                chmod(&b, mode);
                assert_eq!(unsafe_command(&named), why, "{named}");
                chmod(&b, 0o755);
            }
        }
    }

    /// In a sticky folder a link's owner may turn it elsewhere, in a closed
    /// one he can't.
    #[test]
    fn a_link_is_its_owner_s_to_change() {
        // autorewritten
        let desk = Desk::new("owner");
        let link = desk.path("sh");
        std::os::unix::fs::symlink("/bin/sh", &link).unwrap();
        let (on_the_way, end) = way(Path::new(&link));
        end.unwrap();
        let (p, m) = on_the_way
            .iter()
            .find(|(p, _)| p.ends_with("sh") && p.is_symlink())
            .unwrap();
        let me = std::os::unix::fs::MetadataExt::uid(m);
        // To another user it is another's, but for root's.
        let theirs = (me != 0).then(|| format!("{} belongs to user {me}", p.display()));
        for (mode, why) in [(0o755, None), (0o1777, theirs)] {
            chmod(&desk.path(""), mode);
            assert_eq!(others_can_change(p, m, me + 1), why, "{mode:o}");
            assert_eq!(others_can_change(p, m, me), None, "whatever its mode");
        }
    }

    /// The kernel's way, to its end or as far as it gets.
    #[test]
    fn the_way_is_the_kernel_s() {
        // autorewritten
        use std::os::unix::fs::symlink;
        let desk = Desk::new("way");
        // Its own way may have links (a TMPDIR's).
        let top = desk.dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(top.join("d/e")).unwrap();
        std::fs::write(top.join("d/f"), "").unwrap();
        for (link, to) in [
            ("rel", "d/e"),
            ("up", "./rel/../f"),
            ("abs", top.join("up").to_str().unwrap()),
            ("gone", "d/none/f"),
            ("loop", "loop"),
        ] {
            symlink(to, top.join(link)).unwrap();
        }
        let mut from_root: Vec<PathBuf> = top.ancestors().map(PathBuf::from).collect();
        from_root.reverse();
        // "" is where an absolute target starts at `/` again.
        for (named, want) in [
            ("d/./e/", &["", "d", "d/e"][..]),
            // `..` is the folder's the link leads to.
            ("rel/../f", &["", "rel", "d", "d/e", "d/f"]),
            ("abs", &["", "abs", "", "up", "rel", "d", "d/e", "d/f"]),
            ("gone", &["", "gone", "d"]),
            ("none/f", &[""]),
        ] {
            let mut stops = Vec::new();
            for w in want {
                match *w {
                    "" => stops.extend_from_slice(&from_root),
                    w => stops.push(top.join(w)),
                }
            }
            let (got, end) = way(&top.join(named));
            let got: Vec<PathBuf> = got.into_iter().map(|(p, _)| p).collect();
            assert_eq!(got, stops, "{named}");
            assert_eq!(end.is_ok(), top.join(named).exists(), "{named}");
        }
        // 40 links are followed, not 41.
        let mut to = "d/f".to_string();
        for n in 1..=41 {
            let link = format!("n{n}");
            symlink(&to, top.join(&link)).unwrap();
            to = link;
        }
        for (first, opens) in [("n40", true), ("n41", false), ("loop", false)] {
            let (got, end) = way(&top.join(first));
            assert_eq!(got.last().unwrap().0 == top.join("d/f"), opens, "{first}");
            assert_eq!(end.is_ok(), opens, "{first}");
            assert_eq!(top.join(first).exists(), opens, "{first}");
        }
    }

    /// A path of another user than root and this one: made by root, else
    /// found, if this machine has one.
    fn another_user_s(desk: &Desk) -> Option<(String, u32)> {
        // autorewritten
        use std::os::unix::fs::MetadataExt;
        if bko_holt::sys::euid() == 0 {
            let p = desk.path("theirs");
            std::fs::write(&p, "").unwrap();
            std::os::unix::fs::chown(&p, Some(12345), None).unwrap();
            return Some((p, 12345));
        }
        ["/var/lib", "/var/cache", "/var/spool", "/var/log", "/run"]
            .iter()
            .filter_map(|d| std::fs::read_dir(d).ok())
            .flat_map(Iterator::flatten)
            .filter_map(|e| {
                // As `unsafe_command` looks: through a link.
                let uid = std::fs::metadata(e.path()).ok()?.uid();
                Some((e.path().to_str()?.to_string(), uid))
            })
            .find(|(_, uid)| *uid != 0 && *uid != bko_holt::sys::euid())
    }

    #[test]
    fn another_user_s_command_is_named() {
        let desk = Desk::new("theirs");
        if let Some((p, uid)) = another_user_s(&desk) {
            assert_eq!(
                unsafe_command(&p),
                Some(format!("{p} belongs to user {uid}"))
            );
        }
    }

    // The child.

    #[test]
    fn a_hook_s_environment_is_four_variables() {
        // autorewritten
        let desk = Desk::new("env");
        let o = run(&Cmd {
            stage: Stage::Post,
            log: Some(&desk.log),
            ..pre(&words(&["env"]))
        });
        assert_eq!(o.end, End::Exit(0));
        let mut lines = desk.lines();
        lines[1..5].sort();
        assert_eq!(
            lines,
            [
                "hook t post: $ env".to_string(),
                "hook t post: BKO_BACKUP_STAGE=post".into(),
                "hook t post: BKO_BACKUP_STAMP=20261221-120000".into(),
                "hook t post: HOME=/root".into(),
                format!("hook t post: PATH={PATH}"),
                format!("hook t post: exited 0 ({} s)", o.secs),
            ]
        );
    }

    #[test]
    fn a_hook_s_words_go_as_they_are() {
        // No shell reads them.
        let o = run(&pre(&words(&["printf", "%s\\n", "$HOME *", "a  b", ""])));
        assert_eq!(o.tail, ["$HOME *", "a  b", ""]);
        // Its name too, not where it was found.
        assert_eq!(run(&pre(&words(&["sh", "-c", "echo $0"]))).tail, ["sh"]);
    }

    #[test]
    fn its_own_session_folder_and_no_other_descriptor() {
        // autorewritten
        // SAFETY: dup(2) and close(2) take an integer; the copy has no
        // close-on-exec flag, as a descriptor bko-backup was started with
        // may not.
        unsafe extern "C" {
            safe fn dup(fd: i32) -> i32;
            safe fn close(fd: i32) -> i32;
        }
        let desk = Desk::new("child");
        let open = dup(std::os::fd::AsRawFd::as_raw_fd(&desk.log));
        assert!(open > 2);
        let o = run(&Cmd {
            log: Some(&desk.log),
            ..pre(&sh("ls /proc/$$/fd
                set -- $$ $(sed 's/.*) //' /proc/$$/stat)
                [ $1 = $4 ] && [ $1 = $5 ] && echo leads || echo \"$*\"
                ( : </dev/tty ) 2>/dev/null && echo tty || echo no tty
                pwd"))
        });
        close(open);
        assert_eq!(o.end, End::Exit(0));
        let lines = desk.lines();
        // Its command (only its first line has the prefix) comes first, its
        // end last.
        let said: Vec<&str> = lines
            .iter()
            .filter_map(|l| l.strip_prefix("hook t pre: "))
            .skip(1)
            .collect();
        let end = format!("exited 0 ({} s)", o.secs);
        assert_eq!(said, ["0", "1", "2", "leads", "no tty", "/", &end]);
    }

    /// Run again with another umask, words to be read, and a descriptor 3
    /// that isn't marked close-on-exec.
    #[test]
    fn umask_standard_input_and_descriptor_3_arent_handed_down() {
        // autorewritten
        if !is_again() {
            let again = again("umask_standard_input_and_descriptor_3_arent_handed_down");
            let argv = sh("umask 077; echo words | \"$0\" \"$@\" 3</dev/null");
            passes_again(
                std::process::Command::new(&argv[0])
                    .args(&argv[1..])
                    .args(again),
            );
            return;
        }
        assert!(Path::new("/proc/self/fd/3").exists());
        let o = run(&pre(&sh("umask; read x; echo \"read $? [$x]\"
            [ -e /proc/$$/fd/3 ] && echo open || echo closed")));
        assert_eq!(o.tail, ["0022", "read 1 []", "closed"]);
    }

    #[test]
    fn a_hook_dies_with_the_thread_that_started_it() {
        // autorewritten
        use std::os::unix::process::ExitStatusExt;
        let spawn = || {
            let argv = words(&["sleep", "30"]);
            command(&resolve("sleep").unwrap(), &pre(&argv)).spawn()
        };
        let mut child = std::thread::spawn(spawn).join().unwrap().unwrap();
        let status = soon(|| child.try_wait().unwrap());
        let _ = child.kill();
        assert_eq!(status.and_then(|s| s.signal()), Some(sys::SIGTERM));
    }

    #[test]
    fn a_hook_whose_parent_is_gone_isnt_started() {
        // autorewritten
        use std::os::unix::process::CommandExt;
        let not_its_parent = i32::try_from(std::process::id()).unwrap() + 1;
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "exit 0"]);
        // SAFETY: `sys::child` is made to run between fork and exec.
        unsafe {
            cmd.pre_exec(move || sys::child(not_its_parent));
        }
        let esrch = 3;
        let e = cmd.status().expect_err("started all the same");
        assert_eq!(e.raw_os_error(), Some(esrch));
    }

    // The groups.

    /// Writes PROC/PID/stat, as proc(5) has it.
    fn write_stat(proc: &Path, pid: i32, comm: &[u8], state: &str, pgrp: i32, start: u64) {
        // autorewritten
        let dir = proc.join(pid.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        // pid (comm) state ppid pgrp session tty tpgid flags, 4 fault
        // counts, 4 times, priority nice threads itrealvalue starttime.
        let before = format!("{pid} (");
        let after =
            format!(") {state} 1 {pgrp} 77 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 88 99\n");
        let stat = [before.as_bytes(), comm, after.as_bytes()].concat();
        std::fs::write(dir.join("stat"), stat).unwrap();
    }

    #[test]
    fn a_process_s_name_is_any_bytes() {
        // autorewritten
        let t = TempDir::new("bkob-hook-comm");
        for comm in [
            &b"sh"[..],
            // A script's longer name, cut inside a letter.
            b"\xd1\x80\xd0\xb5\xd0\xb7\xd0\xb5\xd1\x80\xd0\xb2\xd0\xbd\xd0",
            b"\xe9) Z 1 2 3 (",
            b") Z 1\n) R",
        ] {
            for (state, zombie) in [("S", false), ("R", false), ("Z", true), ("X", true)] {
                write_stat(t.path(), 500, comm, state, 400, 1000);
                assert_eq!(
                    stat_of(t.path(), "500"),
                    Some((400, 1000, zombie)),
                    "{} {state}",
                    comm.escape_ascii()
                );
            }
        }
        assert_eq!(stat_of(t.path(), "501"), None);
        for bad in ["", "500 sh S 1 400", "500 (sh) S 1 400 77 0"] {
            std::fs::write(t.path().join("500/stat"), bad).unwrap();
            assert_eq!(stat_of(t.path(), "500"), None, "{bad:?}");
        }
    }

    #[test]
    fn a_group_s_members_go_by_its_number_and_start() {
        // autorewritten
        let t = TempDir::new("bkob-hook-proc");
        let proc = t.path();
        let g = Group {
            pgid: 500,
            start: 1000,
        };
        assert!(members(proc, g).is_empty());
        assert!(members(&proc.join("none"), g).is_empty());
        // Its leader gone: later than it, in its tick, a zombie, before it,
        // another group's.
        write_stat(proc, 1002, b"a) b", "R", 500, 1001);
        write_stat(proc, 501, b"sleep", "S", 500, 1000);
        write_stat(proc, 503, b"dump", "Z", 500, 1002);
        write_stat(proc, 504, b"old", "S", 500, 999);
        write_stat(proc, 505, b"other", "S", 600, 1001);
        std::fs::create_dir(proc.join("self")).unwrap();
        assert_eq!(members(proc, g), [501, 1002]);
        assert_eq!(members(proc, Group { start: 1001, ..g }), [1002]);
        // In order, whatever the folder's is.
        for pid in [2003, 2001, 2004, 2002] {
            write_stat(proc, pid, b"many", "S", 2000, 1000);
        }
        assert_eq!(
            members(proc, Group { pgid: 2000, ..g }),
            [2001, 2002, 2003, 2004]
        );
        // Its leader there: itself too, but for a zombie.
        write_stat(proc, 500, b"sh", "S", 500, 1000);
        assert_eq!(members(proc, g), [500, 501, 1002]);
        write_stat(proc, 500, b"sh", "Z", 500, 1000);
        assert_eq!(members(proc, g), [501, 1002]);
        // Its number another process's now: none.
        for start in [999, 2000] {
            write_stat(proc, 500, b"new", "S", 500, start);
            assert!(members(proc, g).is_empty());
        }
        // Group 1, and what is no group, never.
        for pgid in [1, 0, -1] {
            write_stat(proc, 700, b"init", "S", pgid, 0);
            assert!(members(proc, Group { pgid, start: 0 }).is_empty(), "{pgid}");
        }
    }

    #[test]
    fn a_killed_run_s_group_is_ended() {
        // autorewritten
        let desk = Desk::new("group");
        let told = Mutex::new(None);
        // What a killed run's pre leaves: its leader gone, two members on,
        // deaf to SIGTERM.
        let o = run(&Cmd {
            spawned: Some(&|g| *told.lock().unwrap() = Some(g)),
            ..pre(&sh(&format!(
                "trap '' TERM; exec >/dev/null 2>&1
                echo $$ > {}; sleep 30 & echo $! > {}; sleep 30 & echo $! > {}",
                desk.path("leader"),
                desk.path("a"),
                desk.path("b")
            )))
        });
        let mut left = ["a", "b"].map(|f| Left(desk.number(f)));
        left.sort_by_key(|l| l.0);
        assert_eq!((o.end, o.left_open), (End::Exit(0), false));
        let g = told.lock().unwrap().expect("the group told");
        assert_eq!(g.pgid, desk.number("leader"));
        // A hook that ended by itself keeps what it left.
        assert!(left.iter().all(Left::stays));
        let proc = Path::new("/proc");
        let pids = left.each_ref().map(|l| l.0);
        assert_eq!(members(proc, g), pids);
        // A group recorded as started after its members isn't theirs: they
        // are left alone.  (Past their own start, not the leader's: a clock
        // tick may pass between the forks.)
        let starts = pids.map(|pid| stat_of(proc, &pid.to_string()).unwrap().1);
        assert!(starts.iter().all(|s| *s >= g.start), "{starts:?} {g:?}");
        let later = Group {
            start: starts[0].max(starts[1]) + 1,
            ..g
        };
        assert_eq!(end_group(later), (vec![], vec![]));
        assert!(left.iter().all(Left::stays));
        assert_eq!(end_group(g), (pids.to_vec(), vec![]));
        assert!(left.iter().all(Left::dies));
        assert_eq!(end_group(g), (vec![], vec![]));
    }

    /// Run again as a hook, so that the group it ends, its own, holds only
    /// itself and a child.
    #[test]
    fn ending_a_group_spares_this_process() {
        // autorewritten
        if !is_again() {
            let mut argv = sh(&format!("{AGAIN}=1 exec \"$0\" \"$@\""));
            argv.extend(again("ending_a_group_spares_this_process"));
            let o = run(&pre(&argv));
            assert_eq!(o.end, End::Exit(0), "{o:?}");
            assert!(o.tail.iter().any(|l| l.contains("1 passed")), "{o:?}");
            return;
        }
        let me = i32::try_from(std::process::id()).unwrap();
        let g = group_of(me).unwrap();
        let pgrp = stat_of(Path::new("/proc"), &me.to_string()).unwrap().0;
        assert_eq!(pgrp, me, "not a group of its own");
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = i32::try_from(child.id()).unwrap();
        let ended = end_group(g);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(ended, (vec![pid], vec![]));
    }

    // The output.

    #[test]
    fn a_line_is_cut_at_a_character_s_edge() {
        // autorewritten
        assert_eq!(pieces("", 4), [""]);
        assert_eq!(pieces("abcd", 4), ["abcd"]);
        assert_eq!(pieces("abcdefghi", 4), ["abcd", "efgh", "i"]);
        assert_eq!(pieces("ab\u{e9}cd", 3), ["ab", "\u{e9}c", "d"]);
        assert_eq!(pieces("a\u{1f9a6}b", 4), ["a", "\u{1f9a6}", "b"]);
        for (raw, cut) in [
            (&b""[..], 0),
            (b"ab", 0),
            (b"ab\xc3", 1),
            (b"ab\xc3\xa9", 0),
            (b"ab\xe2\x82", 2),
            (b"ab\xf0\x9f\xa6", 3),
            // No character's beginning.
            (b"\xff ab", 0),
            (b"ab\xff", 0),
        ] {
            assert_eq!(cut_char(raw), cut, "{}", raw.escape_ascii());
        }
    }

    /// What `read` makes of PIPE: the lines logged.
    fn lines_of(pipe: impl Read) -> Vec<String> {
        // autorewritten
        let desk = Desk::new("read");
        let (done, closed) = mpsc::channel();
        read(pipe, &desk.shared(), &done);
        drop(done);
        assert_eq!(closed.iter().count(), 1, "its end is told once");
        let lines = desk.lines().into_iter();
        lines
            .map(|l| l.strip_prefix("P ").unwrap().to_string())
            .collect()
    }

    #[test]
    fn output_is_read_a_line_at_a_time() {
        assert!(lines_of(&b""[..]).is_empty());
        assert_eq!(lines_of(&b"a\r\n\n b \nc"[..]), ["a", "", " b ", "c"]);
        assert_eq!(lines_of(&b"caf\xe9\n"[..]), ["caf\u{fffd}"]);
        // A last line that ends inside a character is still one line.
        assert_eq!(lines_of(&b"caf\xc3"[..]), ["caf\u{fffd}"]);
    }

    #[test]
    fn a_line_past_read_max_goes_on_whole() {
        // autorewritten
        // A 3-byte character has its 1st byte before the edge, 2 after it.
        let text = "\u{20ac}".repeat(READ_MAX / 3 + 5);
        let lines = lines_of(format!("{text}\nnext\n").as_bytes());
        assert_eq!(lines.concat(), format!("{text}next"));
        // What was read ends short of the edge: 16 pieces and a rest.
        let sizes: Vec<usize> = lines.iter().map(String::len).collect();
        let mut want = vec![LINE_MAX - 1; 16];
        want.extend([15, 15, 4]);
        assert_eq!(sizes, want);
        // A 4-byte one with 3 before it: those count in the next READ_MAX,
        // so 4 bytes are left for a third.
        let pad = "0".repeat(READ_MAX - 3);
        let text = format!("{pad}\u{1f9a6}{}", "x".repeat(READ_MAX));
        let lines = lines_of(format!("{text}\n").as_bytes());
        assert_eq!(lines.concat(), text);
        assert_eq!(lines.len(), 16 + 16 + 1);
        assert!(lines[16].starts_with('\u{1f9a6}'));
        assert_eq!(lines[32], "xxxx");
        // Cut there, and never finished.
        let lines = lines_of(&[pad.as_bytes(), b"00\xc3"].concat()[..]);
        assert_eq!(lines.concat(), format!("{pad}00\u{fffd}"));
        assert_eq!(lines.last().unwrap(), "\u{fffd}");
    }

    /// A pipe that gives one of these at each read, then its end.  The room
    /// it is given must hold nothing of what was read before.
    struct Reads<I>(I);

    impl<I: Iterator<Item = std::io::Result<&'static [u8]>>> Read for Reads<I> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            assert!(buf.iter().all(|b| *b == 0), "output left in memory");
            let got = self.0.next().unwrap_or(Ok(b""))?;
            buf[..got.len()].copy_from_slice(got);
            Ok(got.len())
        }
    }

    #[test]
    fn output_done_with_is_wiped() {
        let reads = ["pw hunter2 horse\nhun", "ter2", " horse\n\nx\ny", "\nend"];
        let pipe = Reads(reads.into_iter().map(|r| Ok(r.as_bytes())));
        assert_eq!(lines_of(pipe), ["pw ***", "***", "", "x", "y", "end"]);
    }

    /// All but what is held is 0 at each step, the stretch a move leaves too.
    #[test]
    fn only_what_is_held_is_in_memory() {
        // autorewritten
        let desk = Desk::new("raw");
        let s = desk.shared();
        let mut raw = Raw::new();
        let holds = |raw: &Raw, at: Range<usize>, held: &[u8]| {
            assert_eq!((&raw.at, raw.held()), (&at, held));
            let rest = [&raw.bytes[..at.start], &raw.bytes[at.end..]].concat();
            assert!(rest.iter().all(|b| *b == 0), "{at:?}");
        };
        assert_eq!(raw.fill(&b"one\nthree and"[..]).unwrap(), 13);
        raw.line(4, &s);
        holds(&raw, 4..13, b"three and");
        assert_eq!(raw.fill(&b" 4\n"[..]).unwrap(), 3);
        holds(&raw, 0..12, b"three and 4\n");
        raw.line(12, &s);
        holds(&raw, 12..12, b"");
        assert_eq!(desk.lines(), ["P one", "P three and 4"]);
    }

    /// As std's, in the room first taken.
    #[test]
    fn bytes_that_are_no_characters_are_replaced() {
        for raw in [
            &b""[..],
            b"caf\xe9 au lait",
            b"\xff\xfe\xfd",
            b"a\xf0\x9f\xa6",
        ] {
            let text = lossy(raw);
            assert_eq!(text, String::from_utf8_lossy(raw));
            assert!(text.len() <= 3 * raw.len());
        }
    }

    #[test]
    fn output_that_can_t_be_read_ends_there() {
        // autorewritten
        let broken = Err(std::io::Error::other("broken"));
        let pipe = Reads([Ok(&b"a\nb"[..]), broken, Ok(b"c\n")].into_iter());
        // What came before the error is kept, nothing asked for after it.
        assert_eq!(lines_of(pipe), ["a", "b"]);
    }

    #[test]
    fn a_secret_across_a_cut_is_filtered() {
        // The password over the 4 KiB edge.
        let pad = "0".repeat(LINE_MAX - 5);
        let lines = lines_of(format!("{pad}{SECRET} end\n").as_bytes());
        assert_eq!(lines, [format!("{pad}*** e"), "nd".into()]);
    }

    #[test]
    fn the_log_has_a_limit_and_the_tail_goes_on() {
        // autorewritten
        let desk = Desk::new("cap");
        let s = desk.shared();
        for i in 0..LOG_LINES - 1 {
            s.line(i.to_string().as_bytes());
        }
        // Three pieces, with room for one.
        let long = ["a", "b", "c"].map(|c| c.repeat(LINE_MAX));
        s.line(long.concat().as_bytes());
        s.line(b"last\n");
        // What isn't output is said all the same.
        s.write("the end");
        let lines = desk.lines();
        assert_eq!(lines.len(), LOG_LINES + 2);
        assert_eq!(lines[LOG_LINES - 2], format!("P {}", LOG_LINES - 2));
        assert_eq!(lines[LOG_LINES - 1], format!("P {}", long[0]));
        assert_eq!(
            lines[LOG_LINES..],
            ["P (more output, not kept)", "P the end"]
        );
        let tail = s.tail.lock().unwrap();
        assert_eq!(*tail, [&long[1], &long[2], "last"]);
    }

    // The call.

    /// Its log a socket, where each write is a message.
    #[test]
    fn each_line_of_the_log_is_one_write() {
        // autorewritten
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixDatagram;
        let (log, messages) = UnixDatagram::pair().unwrap();
        let o = run(&Cmd {
            log: Some(&File::from(OwnedFd::from(log))),
            ..pre(&words(&[
                "sh",
                "-c",
                "echo out; echo \"$1\" >&2",
                "sh",
                SECRET,
            ]))
        });
        assert_eq!(o.end, End::Exit(0));
        messages.set_nonblocking(true).unwrap();
        let mut buf = [0; 1000];
        let mut lines = Vec::new();
        while let Ok(n) = messages.recv(&mut buf) {
            let text = std::str::from_utf8(&buf[..n]).unwrap();
            let (time, line) = text.split_once(' ').unwrap();
            assert!(time.len() == 20 && time.ends_with('Z'), "{time}");
            lines.push(line.to_string());
        }
        // Two readers: either may come first.
        lines[1..3].sort();
        assert_eq!(
            lines,
            [
                "hook t pre: $ sh\n".to_string(),
                "hook t pre: ***\n".into(),
                "hook t pre: out\n".into(),
                format!("hook t pre: exited 0 ({} s)\n", o.secs),
            ]
        );
        let mut tail = o.tail;
        tail.sort();
        assert_eq!(tail, ["***", "out"]);
    }

    #[test]
    fn a_hook_s_own_end_is_told() {
        for (script, end) in [
            ("exit 4", End::Exit(4)),
            ("kill -9 $$", End::Signal(9)),
            ("kill -TERM $$", End::Signal(15)),
        ] {
            assert_eq!(run(&pre(&sh(script))).end, end);
        }
    }

    #[test]
    fn what_isnt_started_says_why() {
        // autorewritten
        let set = AtomicBool::new(true);
        let not_started = |why: &str| End::NotStarted(why.into());
        for (argv, stop, end) in [
            (words(&[]), None, not_started("an empty command")),
            (
                words(&["no-such-hook-here"]),
                None,
                not_started(&format!("no-such-hook-here isn't in {PATH}")),
            ),
            (
                words(&["/nonexistent/dump"]),
                None,
                not_started("/nonexistent/dump: No such file or directory (os error 2)"),
            ),
            // The run is stopping: not even looked for.
            (sh("echo ran"), Some(&set), End::Stopped),
            (words(&["no-such-hook-here"]), Some(&set), End::Stopped),
        ] {
            let desk = Desk::new("not");
            let o = run(&Cmd {
                stop,
                log: Some(&desk.log),
                spawned: Some(&|g| panic!("started: {g:?}")),
                ..pre(&argv)
            });
            assert_eq!(
                o,
                Outcome {
                    end,
                    secs: 0,
                    tail: vec![],
                    left_open: false
                }
            );
            let program = argv.first().map_or("", String::as_str);
            assert_eq!(desk.lines(), [format!("hook t pre: $ {program}")]);
        }
    }

    /// run.log is copied to the drive, outside the encrypted repository.
    #[test]
    fn no_argument_is_logged() {
        for argv in [
            sh("PGPASSWORD=s3cret true"),
            sh("MYSQL_PWD=s3cret true"),
            words(&["true", "-ps3cret"]),
            words(&["no-such-hook-here", "-ps3cret"]),
        ] {
            let desk = Desk::new("args");
            run(&Cmd {
                log: Some(&desk.log),
                ..pre(&argv)
            });
            let lines = desk.lines();
            assert_eq!(lines[0], format!("hook t pre: $ {}", argv[0]));
            assert!(!lines.join("\n").contains("s3cret"), "{lines:?}");
        }
    }

    /// However it was when the run started.
    #[test]
    fn a_command_others_could_change_isnt_started() {
        // autorewritten
        let desk = Desk::new("again");
        let [bin, dump] = ["bin", "bin/dump"].map(|p| desk.path(p));
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(&dump, "#!/bin/sh\necho ran\n").unwrap();
        let argv = words(&[&dump]);
        for (bin_mode, mode, open) in [
            (0o755, 0o755, None),
            (0o1777, 0o755, None),
            (0o755, 0o777, Some((&dump, "0777"))),
            (0o777, 0o755, Some((&bin, "0777"))),
        ] {
            chmod(&dump, mode);
            chmod(&bin, bin_mode);
            let Some((p, mode)) = open else {
                // Not run: a file just written may be busy, in a child
                // another test is starting.
                assert_eq!(may_start(Path::new(&dump)), Ok(()));
                continue;
            };
            let o = run(&pre(&argv));
            let why = format!(
                "{dump} is refused, as it would run as root: {p} can be written by others than its owner (mode {mode})"
            );
            assert_eq!((o.end, o.tail), (End::NotStarted(why), vec![]));
        }
    }

    /// Another user could make it once it was looked for.
    #[test]
    fn a_missing_command_is_never_tried() {
        let desk = Desk::new("missing");
        chmod(&desk.path(""), 0o1777);
        let gone = desk.path("gone");
        assert_eq!(unsafe_command(&gone), None);
        let why = format!("{gone}: No such file or directory (os error 2)");
        assert_eq!(may_start(Path::new(&gone)), Err(why));
    }

    /// Run again with stacks no thread can have (the test harness then runs
    /// the test on its main thread).
    #[test]
    fn a_hook_nobody_can_read_is_killed() {
        // autorewritten
        if !is_again() {
            let argv = again("a_hook_nobody_can_read_is_killed");
            passes_again(
                std::process::Command::new(&argv[0])
                    .args(&argv[1..])
                    .env("RUST_MIN_STACK", (1_u64 << 60).to_string()),
            );
            return;
        }
        let desk = Desk::new("mute");
        let begun = Instant::now();
        let o = run(&Cmd {
            log: Some(&desk.log),
            spawned: Some(&|g| panic!("told: {g:?}")),
            ..pre(&words(&["sleep", "30"]))
        });
        assert!(begun.elapsed() < Duration::from_secs(25), "waited out");
        let End::NotStarted(why) = &o.end else {
            panic!("{o:?}")
        };
        assert!(why.starts_with("no thread for its output: "), "{why}");
        assert!(why.ends_with("; stopped"), "{why}");
        assert_eq!((o.secs, o.left_open), (0, false));
        assert_eq!(
            desk.lines(),
            [
                "hook t pre: $ sleep".to_string(),
                format!("hook t pre: couldn't be started ({why})")
            ]
        );
    }

    #[test]
    fn a_timeout_stops_the_whole_group() {
        // autorewritten
        let desk = Desk::new("timeout");
        let begun = Instant::now();
        // The other process is deaf to SIGTERM: it goes once the hook has.
        // Both are as the test wants them before the wait starts.
        let o = run(&Cmd {
            timeout_s: 1,
            spawned: Some(&|_| {
                desk.number("deaf");
                desk.number("pid");
            }),
            ..pre(&sh(&format!(
                "(trap '' TERM; echo 1 > {}; exec sleep 30) & echo $! > {}; exec sleep 30",
                desk.path("deaf"),
                desk.path("pid")
            )))
        });
        let other = Left(desk.number("pid"));
        assert_eq!(o.end, End::TimedOut(1));
        assert!(o.secs >= 1 && begun.elapsed() >= Duration::from_secs(1));
        assert!(other.dies(), "the group's other process lives on");
        assert!(!o.left_open, "its output outlived it");
    }

    #[test]
    fn the_stop_flag_stops_the_group_which_may_clean_up() {
        // autorewritten
        let desk = Desk::new("stop");
        let stop = AtomicBool::new(false);
        // The hook waits for its helper, which takes a while over its end.
        let argv = sh(&format!(
            "exec 2>/dev/null
            (trap 'sleep 0.3; echo helped; exit 0' TERM; echo 1 > {}
            i=0; while [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done) &
            trap 'wait; echo cleaned; exit 0' TERM; echo 1 > {}; wait",
            desk.path("helper"),
            desk.path("hook")
        ));
        let o = std::thread::scope(|s| {
            s.spawn(|| {
                desk.number("helper");
                desk.number("hook");
                std::thread::sleep(Duration::from_millis(100));
                stop.store(true, Ordering::SeqCst);
            });
            run(&Cmd {
                stop: Some(&stop),
                log: Some(&desk.log),
                ..pre(&argv)
            })
        });
        // Stopped, though it exited 0.
        assert_eq!(o.end, End::Stopped);
        assert_eq!(o.tail, ["helped", "cleaned"]);
        assert_eq!(
            *desk.lines().last().unwrap(),
            format!(
                "hook t pre: was stopped (bko-backup is stopping) ({} s)",
                o.secs
            )
        );
    }

    #[test]
    fn the_stop_flag_goes_before_the_timeout() {
        // autorewritten
        let stop = AtomicBool::new(false);
        let argv = words(&["sleep", "30"]);
        for (set, end) in [(false, End::TimedOut(0)), (true, End::Stopped)] {
            let o = run(&Cmd {
                timeout_s: 0,
                stop: Some(&stop),
                spawned: Some(&|_| stop.store(set, Ordering::SeqCst)),
                ..pre(&argv)
            });
            assert_eq!(o.end, end);
        }
    }

    #[test]
    fn a_hook_ended_badly_while_the_run_stops_was_stopped() {
        // autorewritten
        use std::os::unix::process::ExitStatusExt;
        let ended = |raw: i32| Ok(std::process::ExitStatus::from_raw(raw));
        let exited = |code: i32| ended(code << 8);
        // Killed by the stop's SIGTERM before the wait saw the flag.
        assert_eq!(settle(None, ended(15), true), End::Stopped);
        assert_eq!(settle(None, exited(143), true), End::Stopped);
        assert_eq!(settle(None, exited(1), true), End::Stopped);
        // Passed all the same; no flag; stopped by the wait itself.
        assert_eq!(settle(None, exited(0), true), End::Exit(0));
        assert_eq!(settle(None, exited(0), false), End::Exit(0));
        assert_eq!(settle(None, ended(15), false), End::Signal(15));
        assert_eq!(settle(None, exited(1), false), End::Exit(1));
        for why in [End::TimedOut(5), End::Stopped] {
            assert_eq!(settle(Some(why.clone()), ended(15), true), why);
            assert_eq!(settle(Some(why.clone()), exited(0), false), why);
        }
        // Neither a code nor a signal (a stopped process's): not passed.
        assert_eq!(settle(None, ended(0x137f), false), End::Signal(0));
        assert_eq!(settle(None, ended(0x137f), true), End::Stopped);
        // No status to be had.
        let lost = || Err(std::io::Error::other("lost"));
        assert_eq!(settle(None, lost(), true), End::Stopped);
        assert_eq!(
            settle(None, lost(), false),
            End::NotStarted("couldn't be waited for: lost".into())
        );
    }

    /// In a real call: the hook has ended, leaving a process deaf to
    /// SIGTERM, by the time the flag is set, and the wait starts only then.
    #[test]
    fn what_a_hook_stopped_with_the_run_left_goes_too() {
        // autorewritten
        for (code, stopping, end) in [
            (3, true, End::Stopped),
            (0, true, End::Exit(0)),
            (3, false, End::Exit(3)),
        ] {
            let desk = Desk::new("with-run");
            let stop = AtomicBool::new(false);
            let ended = |g: Group| {
                let stat = || stat_of(Path::new("/proc"), &g.pgid.to_string());
                soon(|| stat()?.2.then_some(())).expect("the hook ends");
                stop.store(stopping, Ordering::SeqCst);
            };
            let o = run(&Cmd {
                stop: Some(&stop),
                spawned: Some(&ended),
                ..pre(&sh(&format!(
                    "trap '' TERM; sleep 30 >/dev/null 2>&1 & echo $! > {}; exit {code}",
                    desk.path("pid")
                )))
            });
            let left = Left(desk.number("pid"));
            assert_eq!(o.end, end);
            if end == End::Stopped {
                assert!(left.dies(), "what it left lives on");
            } else {
                assert!(left.stays(), "{end}: what it left was killed");
            }
        }
    }

    #[test]
    fn a_lock_holder_left_behind_doesnt_hold_the_call() {
        // autorewritten
        let desk = Desk::new("hold");
        // The holder keeps one of the hook's two outputs open, and writes
        // to it when told to (or gives up).
        let o = run(&Cmd {
            log: Some(&desk.log),
            ..pre(&sh(&format!(
                "(i=0; while [ ! -e {} ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done; echo late >&2) >/dev/null & echo $! > {}; echo taken",
                desk.path("go"),
                desk.path("pid")
            )))
        });
        let holder = Left(desk.number("pid"));
        assert_eq!((&o.end, o.left_open), (&End::Exit(0), true));
        assert_eq!(o.tail, ["taken"]);
        assert!(o.secs >= OUTPUT_GRACE.as_secs());
        assert!(o.secs < 20, "waited for the holder");
        assert!(holder.stays());
        // What it writes now still goes to the log.
        std::fs::write(desk.path("go"), "").unwrap();
        let lines = soon(|| Some(desk.lines()).filter(|l| l.len() > 3)).expect("its line");
        assert_eq!(
            lines[1..],
            [
                "hook t pre: taken".to_string(),
                format!(
                    "hook t pre: exited 0 ({} s); a process it left holds its output, which goes on into this log",
                    o.secs
                ),
                "hook t pre: late".into(),
            ]
        );
        assert!(holder.dies());
    }
}
