//! Runs rustic-bko as a child (docs/design/bko-backup.md, decision 6), and
//! the system's own tools the same way (tool.rs):
//!
//! - Its environment is only what the call gives: the caller's `RUSTIC_*`,
//!   `RESTIC_*` and `OPENDAL_*` never reach it.
//! - Its standard input is empty: it never prompts.
//! - Its standard output is read up to a limit, and never logged.
//! - Its standard error goes through the `Redactor` line by line, as it
//!   comes, into the run's log and to the caller's `each`.  Only the last
//!   `KEEP_LINES` lines are kept: what must be found wherever it stands is
//!   looked for in `each`.
//! - A timeout, too much output or one of the caller's two flags stops it:
//!   SIGTERM, then, if `Call::kill` is set, SIGKILL `GRACE` later.
//!   bko-backup's own SIGTERM, SIGINT and SIGHUP set the stop flag, and its
//!   exit path waits for the child before it unmounts the tree; the run's
//!   watch of its snapshots sets the halt flag.
//! - Should bko-backup die first, the child gets a SIGTERM (Linux).  The kernel
//!   sends that when the thread that spawned it ends, so the thread that
//!   spawns must be the one that waits.

use super::redact::Redactor;
use crate::program::Program;
use std::collections::VecDeque;
use std::io::{BufRead, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Standard error lines kept for the caller (every line goes to the log).
pub const KEEP_LINES: usize = 20_000;

/// Between the SIGTERM that stops a call and its SIGKILL.
pub const GRACE: Duration = Duration::from_secs(10);

/// How a call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// It exited with this status.
    Exit(i32),
    /// A signal killed it, not one sent here.
    Signal(i32),
    /// Stopped: the timeout ran out.
    TimedOut,
    /// Stopped: it wrote more than the limit on standard output.
    TooMuch,
    /// Stopped, or not started: the caller's stop flag was set.
    Stopped,
    /// Stopped, or not started: the caller's halt flag was set (the run's
    /// watch of its snapshots).
    Halted,
}

impl std::fmt::Display for End {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            End::Exit(status) => write!(f, "exited {status}"),
            End::Signal(signal) => write!(f, "was killed by signal {signal}"),
            End::TimedOut => f.write_str("took too long and was stopped"),
            End::TooMuch => f.write_str("wrote more than it may and was stopped"),
            End::Stopped => f.write_str("was stopped (bko-backup is stopping)"),
            End::Halted => f.write_str("was stopped by the run's watch of its snapshots"),
        }
    }
}

/// What a call gave.
#[derive(Debug)]
pub struct Ran {
    pub end: End,
    /// Its standard output, unfiltered; empty after `End::TooMuch`.
    pub stdout: Vec<u8>,
    /// Its standard error, filtered: the last `KEEP_LINES` lines.
    pub stderr: Vec<String>,
    /// How many lines came before those (in the log, if there is one).
    pub stderr_dropped: usize,
}

/// One call.
pub struct Call<'a> {
    pub exe: &'a Program,
    pub argv: &'a [String],
    /// Its whole environment.
    pub env: &'a [(String, String)],
    /// The most bytes it may write on standard output.
    pub stdout_max: u64,
    pub timeout: Option<Duration>,
    pub redactor: &'a Redactor,
    /// Set by the caller to stop the call (as a timeout stops it).
    pub stop: Option<&'a AtomicBool>,
    /// The same, set by something else than a signal (`End::Halted`).
    pub halt: Option<&'a AtomicBool>,
    /// Gets the command line, each filtered standard error line, and how
    /// the call ended.
    pub log: Option<&'a std::fs::File>,
    /// Whether SIGKILL follows the SIGTERM after `GRACE`.  Not for lvcreate:
    /// it holds its origin suspended, the file system on it frozen, until it
    /// ends, and acts on a SIGTERM once it may.  Such a child is waited for,
    /// however long it takes.
    pub kill: bool,
}

/// The system calls std doesn't offer.
mod sys {
    use std::ffi::c_int;

    pub(super) const SIGTERM: c_int = 15;

    // SAFETY: kill(2) takes two integers and no pointer.
    unsafe extern "C" {
        pub(super) safe fn kill(pid: c_int, sig: c_int) -> c_int;
    }

    /// In the child, between fork and exec: asks for a SIGTERM when the
    /// thread that spawned it ends.  An error when PARENT, its process, has
    /// died already, as that signal would never come.
    #[cfg(target_os = "linux")]
    pub(super) fn pdeathsig(parent: u32) -> std::io::Result<()> {
        // autorewritten
        use std::io::Error;
        const PR_SET_PDEATHSIG: c_int = 1;
        const ESRCH: i32 = 3;
        // SAFETY: as prctl(2) is declared in every Linux libc.
        unsafe extern "C" {
            fn prctl(option: c_int, ...) -> c_int;
        }
        let signal = std::ffi::c_ulong::from(SIGTERM.unsigned_abs());
        // SAFETY: PR_SET_PDEATHSIG takes one unsigned long, the signal; the
        // call reads no memory of ours.
        if unsafe { prctl(PR_SET_PDEATHSIG, signal) } != 0 {
            return Err(Error::last_os_error());
        }
        if std::os::unix::process::parent_id() != parent {
            return Err(Error::from_raw_os_error(ESRCH));
        }
        Ok(())
    }
}

/// CALL's command: started from the program's checked copy, if it has one,
/// but called by its own name.
fn command(call: &Call<'_>) -> std::process::Command {
    // autorewritten
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut c = Command::new(call.exe.start());
    c.arg0(call.exe.name())
        .args(call.argv)
        .env_clear()
        .envs(call.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "linux")]
    {
        let parent = std::process::id();
        // SAFETY: the closure runs in the child between fork and exec and
        // makes only async-signal-safe calls (prctl, getppid), allocating
        // nothing.
        unsafe {
            c.pre_exec(move || sys::pdeathsig(parent));
        }
    }
    c
}

/// Starts C.  A program just written (program.rs) can be busy for a moment:
/// a child that another thread forked meanwhile has it open for writing
/// until it runs its own program.  So a busy one is tried for a second.
fn spawn(mut c: std::process::Command) -> std::io::Result<std::process::Child> {
    // autorewritten
    for _ in 0..100 {
        match c.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(Duration::from_millis(10));
            }
            done => return done,
        }
    }
    c.spawn()
}

/// Writes LINE to LOG, if there is one.  A log that can't be written (a full
/// disk) fails no call.
pub(super) fn log_line(log: Option<&mut std::fs::File>, line: &str) {
    if let Some(f) = log {
        let _ = writeln!(f, "{line}");
    }
}

/// Reads standard output to its end, or until it is longer than MAX bytes:
/// then sets OVER and stops reading (the child meets a closed pipe).  What
/// came before a failed read counts as all of it.
fn read_stdout(mut out: impl Read, max: u64, over: &AtomicBool) -> Vec<u8> {
    // autorewritten
    let mut buf = Vec::new();
    let mut chunk = vec![0u8; 65536];
    loop {
        match out.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        if buf.len() as u64 > max {
            over.store(true, Ordering::SeqCst);
            break;
        }
    }
    // dump's bytes can be a secret.  A best effort: what BUF left behind as
    // it grew isn't wiped.
    chunk.fill(0);
    buf
}

/// Reads standard error to its end, each line through RED into LOG and to
/// EACH: the last `KEEP_LINES` lines, and how many came before those.  A line
/// that a failed read cut short is left out: half a secret isn't known as one.
fn read_stderr(
    err: impl Read,
    red: &Redactor,
    mut log: Option<std::fs::File>,
    each: &mut (dyn FnMut(&str) + Send),
) -> (Vec<String>, usize) {
    // autorewritten
    let mut kept = VecDeque::new();
    let mut dropped = 0;
    let mut err = std::io::BufReader::new(err);
    let mut raw = Vec::new();
    while matches!(err.read_until(b'\n', &mut raw), Ok(1..)) {
        let text = String::from_utf8_lossy(&raw);
        let line = red.line(text.trim_end_matches(['\n', '\r']));
        raw.clear();
        log_line(log.as_mut(), &line);
        each(&line);
        if kept.len() == KEEP_LINES {
            kept.pop_front();
            dropped += 1;
        }
        kept.push_back(line);
    }
    // What a failed read left of a line, unfiltered.  A best effort: the
    // lines before it, in RAW's and ERR's memory, aren't wiped.
    raw.fill(0);
    (kept.into(), dropped)
}

/// Waits for CHILD (PID), stopping it (SIGTERM, then with KILL SIGKILL
/// after `GRACE`) once OVER, STOP or HALT is set or TIMEOUT has passed:
/// why it was stopped, if it was, and its status.
fn wait(
    child: &mut std::process::Child,
    pid: i32,
    over: &AtomicBool,
    (stop, halt): (Option<&AtomicBool>, Option<&AtomicBool>),
    (timeout, kill): (Option<Duration>, bool),
) -> (Option<End>, std::io::Result<std::process::ExitStatus>) {
    let start = Instant::now();
    let mut stopped: Option<(End, Instant)> = None;
    let mut nap = Duration::from_millis(5);
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return (stopped.map(|(why, _)| why), Ok(s)),
            Ok(None) => {}
            Err(e) => return (stopped.map(|(why, _)| why), Err(e)),
        }
        let now = Instant::now();
        match stopped {
            None => {
                let why = if over.load(Ordering::SeqCst) {
                    Some(End::TooMuch)
                } else if stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
                    Some(End::Stopped)
                } else if halt.is_some_and(|s| s.load(Ordering::SeqCst)) {
                    Some(End::Halted)
                } else if timeout.is_some_and(|t| now.duration_since(start) >= t) {
                    Some(End::TimedOut)
                } else {
                    None
                };
                if let Some(why) = why {
                    sys::kill(pid, sys::SIGTERM);
                    stopped = Some((why, now));
                }
            }
            Some((_, at)) if kill && now.duration_since(at) >= GRACE => {
                let _ = child.kill();
            }
            Some(_) => {}
        }
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(100));
    }
}

/// Runs CALL to its end, each filtered standard error line also given to
/// EACH as it comes.  When the stop flag is set already, it isn't started
/// (`End::Stopped`).
///
/// # Errors
///
/// It couldn't be started, or waited for (the reason).
pub fn run(call: &Call<'_>, each: &mut (dyn FnMut(&str) + Send)) -> Result<Ran, String> {
    let mut log = call.log.and_then(|f| f.try_clone().ok());
    // The command line holds no secret (the driver's argv never does);
    // filtered all the same.
    log_line(
        log.as_mut(),
        &call.redactor.line(&format!(
            "$ {} {}",
            call.exe.name().display(),
            call.argv.join(" ")
        )),
    );
    let unstarted = if call.stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
        Some(End::Stopped)
    } else if call.halt.is_some_and(|s| s.load(Ordering::SeqCst)) {
        Some(End::Halted)
    } else {
        None
    };
    if let Some(end) = unstarted {
        log_line(log.as_mut(), &format!("rustic-bko {end}"));
        return Ok(Ran {
            end,
            stdout: Vec::new(),
            stderr: Vec::new(),
            stderr_dropped: 0,
        });
    }
    let mut child = spawn(command(call)).map_err(|e| {
        let (name, start) = (call.exe.name(), call.exe.start());
        let copy = if start == name {
            String::new()
        } else {
            format!(" (its checked copy, {})", start.display())
        };
        format!("{}{copy} couldn't be started: {e}", name.display())
    })?;
    let pid = i32::try_from(child.id()).unwrap_or(0);
    let over = AtomicBool::new(false);
    let out = child.stdout.take();
    let err = child.stderr.take();
    let (stopped, status, mut stdout, (stderr, stderr_dropped)) = std::thread::scope(|s| {
        let out_thread = out.map(|o| {
            let over = &over;
            let max = call.stdout_max;
            s.spawn(move || read_stdout(o, max, over))
        });
        let err_thread = err.map(|e| {
            let red = call.redactor;
            let log = log.as_ref().and_then(|f| f.try_clone().ok());
            s.spawn(move || read_stderr(e, red, log, each))
        });
        let (stopped, status) = wait(
            &mut child,
            pid,
            &over,
            (call.stop, call.halt),
            (call.timeout, call.kill),
        );
        let stdout = out_thread.and_then(|t| t.join().ok()).unwrap_or_default();
        let stderr = err_thread.and_then(|t| t.join().ok()).unwrap_or_default();
        (stopped, status, stdout, stderr)
    });
    // Over the limit is said as that, however it ended (a closed pipe's
    // SIGPIPE, or the SIGTERM sent here).
    let end = match (stopped, status) {
        _ if over.load(Ordering::SeqCst) => End::TooMuch,
        (Some(why), _) => why,
        (None, Ok(s)) => {
            use std::os::unix::process::ExitStatusExt;
            match (s.code(), s.signal()) {
                (Some(c), _) => End::Exit(c),
                (None, Some(sig)) => End::Signal(sig),
                (None, None) => End::Signal(0),
            }
        }
        (None, Err(e)) => {
            stdout.fill(0);
            return Err(format!("{}: {e}", call.exe.name().display()));
        }
    };
    if end == End::TooMuch {
        stdout.fill(0);
        stdout.clear();
    }
    log_line(log.as_mut(), &format!("rustic-bko {end}"));
    Ok(Ran {
        end,
        stdout,
        stderr,
        stderr_dropped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str, max: u64, timeout: Option<Duration>, red: &Redactor) -> Ran {
        sh_stop(script, max, timeout, red, None)
    }

    fn sh_stop(
        script: &str,
        max: u64,
        timeout: Option<Duration>,
        red: &Redactor,
        stop: Option<&AtomicBool>,
    ) -> Ran {
        let argv = vec!["-c".to_string(), script.to_string()];
        let env = vec![("PATH".to_string(), "/usr/bin:/bin".to_string())];
        run(
            &Call {
                exe: &Program::from("/bin/sh"),
                argv: &argv,
                env: &env,
                stdout_max: max,
                timeout,
                redactor: red,
                stop,
                halt: None,
                log: None,
                kill: true,
            },
            &mut |_| {},
        )
        .unwrap()
    }

    /// Without KILL, a timeout sends only SIGTERM, and the child is waited
    /// for however long it takes to end (here past `GRACE` would be too
    /// slow to test: it ignores the SIGTERM and ends by itself).
    #[test]
    fn term_only() {
        let argv = vec![
            "-c".to_string(),
            "trap '' TERM; i=0; while [ $i -lt 30 ]; do i=$((i+1)); sleep 0.1; done; echo done"
                .to_string(),
        ];
        let env = vec![("PATH".to_string(), "/usr/bin:/bin".to_string())];
        let red = Redactor::new();
        let start = Instant::now();
        let r = run(
            &Call {
                exe: &Program::from("/bin/sh"),
                argv: &argv,
                env: &env,
                stdout_max: 100,
                timeout: Some(Duration::from_millis(200)),
                redactor: &red,
                stop: None,
                halt: None,
                log: None,
                kill: false,
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(r.end, End::TimedOut);
        assert_eq!(String::from_utf8_lossy(&r.stdout), "done\n");
        assert!(start.elapsed() >= Duration::from_secs(2));
    }

    #[test]
    fn output_and_status() {
        let r = sh(
            "printf out; echo err1 >&2; echo err2 >&2; exit 3",
            100,
            None,
            &Redactor::new(),
        );
        assert_eq!(r.end, End::Exit(3));
        assert_eq!(r.stdout, b"out");
        assert_eq!(r.stderr, ["err1", "err2"]);
        assert_eq!(r.stderr_dropped, 0);
    }

    #[test]
    fn environment_is_only_what_is_given() {
        let r = sh(
            "echo \"[${RUSTIC_PASSWORD-unset}] [${HOME-unset}] [$PATH]\"",
            100,
            None,
            &Redactor::new(),
        );
        assert_eq!(
            String::from_utf8_lossy(&r.stdout),
            "[unset] [unset] [/usr/bin:/bin]\n"
        );
        // Standard input is empty: a prompt reads nothing.
        let r = sh(
            "read x; echo \"[${x-none}] $?\"",
            100,
            None,
            &Redactor::new(),
        );
        assert_eq!(String::from_utf8_lossy(&r.stdout), "[] 1\n");
    }

    #[test]
    fn stderr_filtered_stdout_not() {
        let mut red = Redactor::new();
        red.learn_url_password("s%40cret");
        let r = sh(
            "echo 'rest:http://u:s%40cret@h/r s@cret' >&2; printf s@cret",
            100,
            None,
            &red,
        );
        // Ours makes it `***`; bko-holt's last net then writes a URL's
        // password as REDACTED.
        assert_eq!(r.stderr, ["rest:http://u:REDACTED@h/r ***"]);
        assert_eq!(r.stdout, b"s@cret");
    }

    #[test]
    fn too_much_is_stopped() {
        let r = sh("yes 0123456789", 1000, None, &Redactor::new());
        assert_eq!(r.end, End::TooMuch);
        assert_eq!(r.stdout.len(), 0);
    }

    #[test]
    fn timeout_stops_it() {
        let t = Instant::now();
        let r = sh(
            "exec sleep 30",
            10,
            Some(Duration::from_millis(200)),
            &Redactor::new(),
        );
        assert_eq!(r.end, End::TimedOut);
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn stop_flag_stops_it() {
        let stop = AtomicBool::new(false);
        let t = Instant::now();
        let r = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                stop.store(true, Ordering::SeqCst);
            });
            sh_stop("exec sleep 30", 10, None, &Redactor::new(), Some(&stop))
        });
        assert_eq!(r.end, End::Stopped);
        assert!(t.elapsed() < Duration::from_secs(5));
        // Set already: not started.
        let r = sh_stop("echo ran >&2", 10, None, &Redactor::new(), Some(&stop));
        assert_eq!(r.end, End::Stopped);
        assert_eq!(r.stderr, Vec::<String>::new());
    }

    #[test]
    fn halt_flag_stops_it() {
        let halt = AtomicBool::new(false);
        let argv = vec!["-c".to_string(), "exec sleep 30".to_string()];
        let red = Redactor::new();
        let call = Call {
            exe: &Program::from("/bin/sh"),
            argv: &argv,
            env: &[],
            stdout_max: 10,
            timeout: None,
            redactor: &red,
            stop: None,
            halt: Some(&halt),
            log: None,
            kill: true,
        };
        let t = Instant::now();
        let r = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                halt.store(true, Ordering::SeqCst);
            });
            run(&call, &mut |_| {}).unwrap()
        });
        assert_eq!(r.end, End::Halted);
        assert!(t.elapsed() < Duration::from_secs(5));
        // Set already: not started.
        assert_eq!(run(&call, &mut |_| {}).unwrap().end, End::Halted);
    }

    #[test]
    fn each_line_seen_past_the_tail() {
        let argv = vec![
            "-c".to_string(),
            format!(
                "echo first >&2; i=0; while [ $i -lt {} ]; do echo x; i=$((i+1)); done >&2",
                KEEP_LINES + 2
            ),
        ];
        let mut seen = Vec::new();
        let r = run(
            &Call {
                exe: &Program::from("/bin/sh"),
                argv: &argv,
                env: &[],
                stdout_max: 10,
                timeout: None,
                redactor: &Redactor::new(),
                stop: None,
                halt: None,
                log: None,
                kill: true,
            },
            &mut |l| {
                if seen.len() < 2 {
                    seen.push(l.to_string());
                }
            },
        )
        .unwrap();
        assert_eq!(seen, ["first", "x"]);
        assert_eq!(r.stderr.len(), KEEP_LINES);
        assert_eq!(r.stderr_dropped, 3);
        assert!(!r.stderr.contains(&"first".to_string()));
    }

    #[test]
    fn killed_by_signal() {
        let r = sh("kill -9 $$", 10, None, &Redactor::new());
        assert_eq!(r.end, End::Signal(9));
    }

    #[test]
    fn log_gets_every_line() {
        let t = bko_holt::testutil::TempDir::new("bkob-exec");
        let p = t.path().join("log");
        let f = std::fs::File::create(&p).unwrap();
        let argv = vec!["-c".to_string(), "echo one >&2; echo two >&2".to_string()];
        let red = Redactor::new();
        run(
            &Call {
                exe: &Program::from("/bin/sh"),
                argv: &argv,
                env: &[],
                stdout_max: 10,
                timeout: None,
                redactor: &red,
                stop: None,
                halt: None,
                log: Some(&f),
                kill: true,
            },
            &mut |_| {},
        )
        .unwrap();
        let log = std::fs::read_to_string(&p).unwrap();
        assert_eq!(
            log,
            "$ /bin/sh -c echo one >&2; echo two >&2\none\ntwo\nrustic-bko exited 0\n"
        );
        let missing = run(
            &Call {
                exe: &Program::from("/nonexistent/rustic-bko"),
                argv: &[],
                env: &[],
                stdout_max: 10,
                timeout: None,
                redactor: &red,
                stop: None,
                halt: None,
                log: None,
                kill: true,
            },
            &mut |_| {},
        );
        assert!(missing.unwrap_err().contains("couldn't be started"));
    }
}
