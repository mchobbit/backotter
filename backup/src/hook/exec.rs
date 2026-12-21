//! One hook command (docs/design/bko-backup.md, "Hooks"): run as root (the
//! run's own user), no shell (`sh -c` only when the hook says so), in the
//! run's mount namespace, its environment only `PATH`, `HOME`,
//! `BKO_BACKUP_STAGE` and `BKO_BACKUP_STAMP`, its folder `/`, standard
//! input empty, no other file of the run's open in it (every one the run
//! opens is close-on-exec), the parent-death signal rustic-bko's calls get
//! (decision 6), and a process group of its own: a timeout, or the run's
//! stop flag for a `pre`, stops the whole group (SIGTERM, then SIGKILL
//! `GRACE` later), and what the group left is killed after it.
//!
//! Its standard output and error go to the run's log, a line at a time,
//! each through the run's `Redactor` (the repository's password, a REST
//! login's, bko-holt's scrubs: no secret reaches a log through a hook),
//! `LOG_LINES` of them at most, the last `TAIL` kept for the result.  A
//! lock-style hook may leave a process holding its lock, and that process
//! its output: the call ends when the hook's own process does, waits
//! `OUTPUT_GRACE` for its output to close, then leaves the reading to
//! threads of its own (what it writes later still goes to the log), never
//! closing the pipes on it (a holder that writes would die of SIGPIPE).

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
/// Between the group's SIGTERM and its SIGKILL.
pub const GRACE: Duration = Duration::from_secs(10);
/// How long the output may stay open once the hook's process ended.
pub const OUTPUT_GRACE: Duration = Duration::from_secs(2);
/// The most lines one call writes to the log.
pub const LOG_LINES: usize = 10_000;
/// The longest line written (a longer one goes on in the next).
pub const LINE_MAX: usize = 4096;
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
    /// `timeout_s` ran out: the group was stopped.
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
            End::Exit(c) => write!(f, "exited {c}"),
            End::Signal(s) => write!(f, "was killed by signal {s}"),
            End::TimedOut(t) => write!(f, "ran past its timeout ({t} s) and was stopped"),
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
}

/// What a call gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub end: End,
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
    use std::os::unix::fs::PermissionsExt;
    if argv0.starts_with('/') {
        return Ok(PathBuf::from(argv0));
    }
    if argv0.contains('/') || argv0.is_empty() {
        return Err(format!(
            "{argv0:?} is neither an absolute path nor a bare name"
        ));
    }
    PATH.split(':')
        .map(|d| Path::new(d).join(argv0))
        .find(|p| {
            std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
        .ok_or_else(|| format!("{argv0} isn't in {PATH}"))
}

#[cfg(target_os = "linux")]
mod sys {
    use std::ffi::{c_int, c_ulong};
    pub(super) const SIGTERM: c_int = 15;
    pub(super) const SIGKILL: c_int = 9;
    const PR_SET_PDEATHSIG: c_int = 1;
    const ESRCH: i32 = 3;

    // SAFETY: getppid(2), setpgid(2) and kill(2) take integers and no
    // pointer, so they are safe to call; prctl(2) is variadic in every
    // Linux libc.
    unsafe extern "C" {
        safe fn getppid() -> c_int;
        safe fn setpgid(pid: c_int, pgid: c_int) -> c_int;
        pub(super) safe fn kill(pid: c_int, sig: c_int) -> c_int;
        fn prctl(option: c_int, ...) -> c_int;
    }

    /// In the child, between fork and exec: a process group of its own,
    /// SIGTERM when the parent (PARENT) dies, an error should it be gone
    /// already.  Only async-signal-safe calls, no allocation.
    pub(super) fn child(parent: c_int) -> std::io::Result<()> {
        if setpgid(0, 0) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: PR_SET_PDEATHSIG takes one unsigned long, the signal;
        // the call reads no memory of ours.
        let rc = unsafe { prctl(PR_SET_PDEATHSIG, c_ulong::from(SIGTERM.unsigned_abs())) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        if getppid() != parent {
            return Err(std::io::Error::from_raw_os_error(ESRCH));
        }
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
mod sys {
    use std::ffi::c_int;
    pub(super) const SIGTERM: c_int = 15;
    pub(super) const SIGKILL: c_int = 9;
    // SAFETY: setpgid(2) and kill(2) take integers and no pointer.
    unsafe extern "C" {
        safe fn setpgid(pid: c_int, pgid: c_int) -> c_int;
        pub(super) safe fn kill(pid: c_int, sig: c_int) -> c_int;
    }

    pub(super) fn child(_parent: c_int) -> std::io::Result<()> {
        if setpgid(0, 0) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

/// What the readers of one call share.
struct Shared {
    prefix: String,
    log: Mutex<Option<std::fs::File>>,
    redactor: Arc<Redactor>,
    tail: Mutex<VecDeque<String>>,
    lines: AtomicUsize,
}

impl Shared {
    fn line(&self, raw: &[u8]) {
        let text = String::from_utf8_lossy(raw);
        let line = self.redactor.line(text.trim_end_matches(['\n', '\r']));
        let n = self.lines.fetch_add(1, Ordering::SeqCst);
        if n <= LOG_LINES {
            let l = if n == LOG_LINES {
                "(more output, not kept)".to_string()
            } else {
                line.clone()
            };
            if let Ok(mut g) = self.log.lock() {
                if let Some(f) = g.as_mut() {
                    let _ = writeln!(f, "{} {}{l}", bko_holt::timestamp(), self.prefix);
                }
            }
        }
        if let Ok(mut t) = self.tail.lock() {
            t.push_back(line);
            if t.len() > TAIL {
                t.pop_front();
            }
        }
    }
}

/// Reads PIPE to its end, a line at a time (at most `LINE_MAX` bytes),
/// then says so on DONE.
fn read(pipe: impl Read, s: &Shared, done: &mpsc::Sender<()>) {
    let mut r = std::io::BufReader::new(pipe);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        match r.by_ref().take(LINE_MAX as u64).read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => break,
            Ok(_) => s.line(&raw),
        }
    }
    raw.fill(0);
    let _ = done.send(());
}

fn command(exe: &Path, c: &Cmd<'_>) -> std::process::Command {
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
    // makes only async-signal-safe calls (setpgid, prctl, getppid),
    // allocating nothing.
    unsafe {
        cmd.pre_exec(move || sys::child(parent));
    }
    cmd
}

/// Waits for CHILD (PID, its group's too), stopping the group (SIGTERM,
/// then SIGKILL `GRACE` later) once C's stop flag is set or its timeout
/// has passed since START, and killing what the group left after a stop:
/// why it was stopped, if it was, and its status.
fn wait(
    child: &mut std::process::Child,
    pid: i32,
    c: &Cmd<'_>,
    start: Instant,
) -> (Option<End>, std::io::Result<std::process::ExitStatus>) {
    let timeout = Duration::from_secs(c.timeout_s);
    let mut stopping: Option<(End, Instant)> = None;
    let mut killed = false;
    let mut nap = Duration::from_millis(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Ok(None) => {}
            Err(e) => break Err(e),
        }
        let now = Instant::now();
        match &stopping {
            None => {
                let why = if c.stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
                    Some(End::Stopped)
                } else if now.duration_since(start) >= timeout {
                    Some(End::TimedOut(c.timeout_s))
                } else {
                    None
                };
                if let Some(why) = why {
                    sys::kill(-pid, sys::SIGTERM);
                    stopping = Some((why, now));
                }
            }
            Some((_, at)) if !killed && now.duration_since(*at) >= GRACE => {
                sys::kill(-pid, sys::SIGKILL);
                killed = true;
            }
            Some(_) => {}
        }
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(100));
    };
    if stopping.is_some() {
        // What its group left (a lock's holder): a stopped hook keeps none.
        sys::kill(-pid, sys::SIGKILL);
    }
    (stopping.map(|(why, _)| why), status)
}

/// Runs C to its end (spawned from the calling thread, whose death the
/// parent-death signal follows).
pub fn run(c: &Cmd<'_>) -> Outcome {
    let start = Instant::now();
    let shared = Arc::new(Shared {
        prefix: format!("hook {} {}: ", c.name, c.stage.as_str()),
        log: Mutex::new(c.log.and_then(|f| f.try_clone().ok())),
        redactor: Arc::clone(c.redactor),
        tail: Mutex::new(VecDeque::new()),
        lines: AtomicUsize::new(0),
    });
    let note = |s: &Shared, l: &str| {
        if let Ok(mut g) = s.log.lock() {
            if let Some(f) = g.as_mut() {
                let _ = writeln!(f, "{} {}{l}", bko_holt::timestamp(), s.prefix);
            }
        }
    };
    note(
        &shared,
        &c.redactor.line(&format!("$ {}", c.argv.join(" "))),
    );
    let not_started = |why: String| Outcome {
        end: End::NotStarted(why),
        secs: 0,
        tail: Vec::new(),
        left_open: false,
    };
    if c.stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
        return Outcome {
            end: End::Stopped,
            ..not_started(String::new())
        };
    }
    let exe = match c.argv.first().map(|a| resolve(a)) {
        Some(Ok(e)) => e,
        Some(Err(e)) => return not_started(e),
        None => return not_started("an empty command".into()),
    };
    let mut child = match command(&exe, c).spawn() {
        Ok(ch) => ch,
        Err(e) => return not_started(format!("{}: {e}", exe.display())),
    };
    let pid = i32::try_from(child.id()).unwrap_or(0);
    let (tx, rx) = mpsc::channel();
    let mut readers = 0;
    if let Some(o) = child.stdout.take() {
        let (s, d) = (Arc::clone(&shared), tx.clone());
        std::thread::spawn(move || read(o, &s, &d));
        readers += 1;
    }
    if let Some(e) = child.stderr.take() {
        let (s, d) = (Arc::clone(&shared), tx.clone());
        std::thread::spawn(move || read(e, &s, &d));
        readers += 1;
    }
    drop(tx);
    let (stopping, status) = wait(&mut child, pid, c, start);
    let end = match (stopping, status) {
        (Some(why), _) => why,
        (None, Ok(s)) => {
            use std::os::unix::process::ExitStatusExt;
            match (s.code(), s.signal()) {
                (Some(code), _) => End::Exit(code),
                (None, Some(sig)) => End::Signal(sig),
                (None, None) => End::Signal(0),
            }
        }
        (None, Err(e)) => End::NotStarted(format!("couldn't be waited for: {e}")),
    };
    // Its output closes with it, unless a process it left holds it.
    let until = Instant::now() + OUTPUT_GRACE;
    let mut closed = 0;
    while closed < readers {
        let left = until.saturating_duration_since(Instant::now());
        if rx.recv_timeout(left).is_err() {
            break;
        }
        closed += 1;
    }
    let left_open = closed < readers;
    let tail = shared
        .tail
        .lock()
        .map(|t| t.iter().cloned().collect())
        .unwrap_or_default();
    let secs = start.elapsed().as_secs();
    note(
        &shared,
        &format!(
            "{end} ({secs} s){}",
            if left_open {
                "; a process it left holds its output, which goes on into this log"
            } else {
                ""
            }
        ),
    );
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
}
