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

/// What the caller's flags ask for, the stop flag first.
fn flagged(call: &Call<'_>) -> Option<End> {
    let set = |flag: Option<&AtomicBool>| flag.is_some_and(|f| f.load(Ordering::SeqCst));
    if set(call.stop) {
        Some(End::Stopped)
    } else if set(call.halt) {
        Some(End::Halted)
    } else {
        None
    }
}

/// How a child that wasn't stopped ended.
fn ended(status: std::process::ExitStatus) -> End {
    use std::os::unix::process::ExitStatusExt;
    match status.code() {
        Some(code) => End::Exit(code),
        None => End::Signal(status.signal().unwrap_or(0)),
    }
}

/// Waits until CHILD, running CALL, has ended.  Stops it once OVER or one of
/// CALL's flags is set, or its time is up: one SIGTERM, then with `kill` a
/// SIGKILL after `GRACE`, again at each turn.  Why it was stopped is then how
/// it ended, whatever its status, even if that can't be had.
fn wait(
    child: &mut std::process::Child,
    call: &Call<'_>,
    over: &AtomicBool,
) -> std::io::Result<End> {
    // autorewritten
    let start = Instant::now();
    // Why it was stopped, and when.
    let mut stopped: Option<(End, Instant)> = None;
    let mut nap = Duration::from_millis(5);
    loop {
        match (child.try_wait(), stopped) {
            (Ok(None), _) => {}
            (_, Some((why, _))) => return Ok(why),
            (Ok(Some(status)), None) => return Ok(ended(status)),
            (Err(e), None) => return Err(e),
        }
        let now = Instant::now();
        if let Some((_, at)) = stopped {
            if call.kill && now.duration_since(at) >= GRACE {
                let _ = child.kill();
            }
        } else {
            let late = call.timeout.is_some_and(|t| now.duration_since(start) >= t);
            let why = if over.load(Ordering::SeqCst) {
                Some(End::TooMuch)
            } else {
                flagged(call).or(late.then_some(End::TimedOut))
            };
            if let Some(why) = why {
                // It hasn't been waited for, so its pid is still its own.
                if let Ok(pid) = i32::try_from(child.id()) {
                    sys::kill(pid, sys::SIGTERM);
                }
                stopped = Some((why, now));
            }
        }
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(100));
    }
}

/// What READER read: nothing if it panicked (in the caller's `each`).
fn joined<T: Default>(reader: Option<std::thread::ScopedJoinHandle<'_, T>>) -> T {
    reader.and_then(|r| r.join().ok()).unwrap_or_default()
}

/// Runs CALL to its end, each filtered standard error line also given to
/// EACH as it comes.  When one of its flags is set already, it isn't started
/// (`End::Stopped`, `End::Halted`).
///
/// # Errors
///
/// It couldn't be started, or waited for (the reason).
pub fn run(call: &Call<'_>, each: &mut (dyn FnMut(&str) + Send)) -> Result<Ran, String> {
    // autorewritten
    let name = call.exe.name().display();
    let mut log = call.log.and_then(|f| f.try_clone().ok());
    // The command line holds no secret (the driver's argv never does);
    // filtered all the same.
    let line = format!("$ {name} {}", call.argv.join(" "));
    log_line(log.as_mut(), &call.redactor.line(&line));
    if let Some(end) = flagged(call) {
        log_line(log.as_mut(), &format!("rustic-bko {end}"));
        return Ok(Ran {
            end,
            stdout: Vec::new(),
            stderr: Vec::new(),
            stderr_dropped: 0,
        });
    }

    let mut child = spawn(command(call)).map_err(|e| {
        let start = call.exe.start();
        let copy = if start == call.exe.name() {
            String::new()
        } else {
            format!(" (its checked copy, {})", start.display())
        };
        format!("{name}{copy} couldn't be started: {e}")
    })?;
    let over = &AtomicBool::new(false);
    let (waited, mut stdout, (stderr, stderr_dropped)) = std::thread::scope(|s| {
        let out = child.stdout.take();
        let out = out.map(|o| s.spawn(move || read_stdout(o, call.stdout_max, over)));
        let err = child.stderr.take().map(|e| {
            let log = log.as_ref().and_then(|f| f.try_clone().ok());
            s.spawn(move || read_stderr(e, call.redactor, log, each))
        });
        let waited = wait(&mut child, call, over);
        // The readers end when nobody has the pipes open any more: not the
        // child, nor one that it started and left behind.
        (waited, joined(out), joined(err))
    });

    let end = match waited {
        // Said as that however it ended: of the closed pipe's SIGPIPE, of the
        // SIGTERM sent here, or by itself before either.
        _ if over.load(Ordering::SeqCst) => End::TooMuch,
        Ok(end) => end,
        Err(e) => {
            stdout.fill(0);
            return Err(format!("{name}: {e}"));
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
    use bko_holt::testutil::TempDir;
    use std::io::{Error, ErrorKind};

    /// A script for sh, with what a call of it borrows.
    struct Script {
        exe: Program,
        argv: Vec<String>,
        env: Vec<(String, String)>,
        red: Redactor,
    }

    impl Script {
        fn new(script: &str) -> Self {
            Script {
                exe: "/bin/sh".into(),
                argv: vec!["-c".into(), script.into()],
                env: vec![("PATH".into(), "/usr/bin:/bin".into())],
                red: Redactor::new(),
            }
        }

        /// The call the tests start from: no timeout, flag or log.
        fn call(&self) -> Call<'_> {
            // autorewritten
            Call {
                exe: &self.exe,
                argv: &self.argv,
                env: &self.env,
                stdout_max: 1000,
                timeout: None,
                redactor: &self.red,
                stop: None,
                halt: None,
                log: None,
                kill: true,
            }
        }
    }

    /// Runs CALL, which must start.
    fn ran(call: &Call<'_>) -> Ran {
        run(call, &mut |_| {}).unwrap()
    }

    /// Runs CALL, and sets FLAG at its first line of standard error: by
    /// then the script has its traps set, however slow the machine.
    fn ran_until_ready(call: &Call<'_>, flag: &AtomicBool) -> Ran {
        run(call, &mut |_| flag.store(true, Ordering::SeqCst)).unwrap()
    }

    fn text(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).unwrap()
    }

    /// Runs CALL with a log: what it gave, and the log.
    fn logged(call: &Call<'_>) -> (Result<Ran, String>, String) {
        let t = TempDir::new("bkob-exec");
        let p = t.path().join("log");
        let f = std::fs::File::create(&p).unwrap();
        let log = Some(&f);
        let r = run(&Call { log, ..*call }, &mut |_| {});
        (r, std::fs::read_to_string(&p).unwrap())
    }

    /// Gives each of its reads in turn, then the end.
    struct Reads(VecDeque<Result<&'static [u8], ErrorKind>>);

    impl Read for Reads {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let bytes = self.0.pop_front().unwrap_or(Ok(b""))?;
            buf[..bytes.len()].copy_from_slice(bytes);
            Ok(bytes.len())
        }
    }

    #[test]
    fn how_it_ended_in_words() {
        // autorewritten
        for (end, words) in [
            (End::Exit(3), "exited 3"),
            (End::Signal(9), "was killed by signal 9"),
            (End::TimedOut, "took too long and was stopped"),
            (End::TooMuch, "wrote more than it may and was stopped"),
            (End::Stopped, "was stopped (bko-backup is stopping)"),
            (
                End::Halted,
                "was stopped by the run's watch of its snapshots",
            ),
        ] {
            assert_eq!(end.to_string(), words);
        }
    }

    #[test]
    fn output_and_status() {
        let s = Script::new("printf out; echo err1 >&2; echo err2 >&2; exit 3");
        let r = ran(&s.call());
        assert_eq!(r.end, End::Exit(3));
        assert_eq!(r.stdout, b"out");
        assert_eq!(r.stderr, ["err1", "err2"]);
        assert_eq!(r.stderr_dropped, 0);
        // Not taken for a signal, as a shell says those.
        assert_eq!(ran(&Script::new("exit 200").call()).end, End::Exit(200));
    }

    #[test]
    fn killed_by_signal() {
        assert_eq!(ran(&Script::new("kill -9 $$").call()).end, End::Signal(9));
    }

    #[test]
    fn gets_only_what_is_given() {
        // autorewritten
        let mut s = Script::new(
            "echo \"[${RUSTIC_PASSWORD-unset}] [${HOME-unset}] [$PATH] [$SECOND]\"; \
             echo \"$# [$1] [$2]\"",
        );
        s.env.push(("SECOND".into(), "a  b".into()));
        s.argv.extend(["sh", "", "c  d"].map(String::from));
        assert_eq!(
            text(&ran(&s.call()).stdout),
            "[unset] [unset] [/usr/bin:/bin] [a  b]\n2 [] [c  d]\n"
        );
        // Standard input is empty: a prompt reads nothing.
        let s = Script::new(
            "read x; echo \"[${x-none}] $?\"; [ /dev/stdin -ef /dev/null ] && echo null",
        );
        assert_eq!(text(&ran(&s.call()).stdout), "[] 1\nnull\n");
    }

    /// A copy is what starts, under the program's own name.
    #[test]
    fn a_copy_keeps_the_name() {
        let t = TempDir::new("bkob-exec-copy");
        let shell = std::fs::read("/bin/sh").unwrap();
        let mut s = Script::new("printf %s \"$0\"");
        s.exe = Program::copied("/nonexistent/sh".as_ref(), &shell, t.path()).unwrap();
        assert_eq!(text(&ran(&s.call()).stdout), "/nonexistent/sh");
    }

    /// A program still open for writing is tried again, for about a second.
    /// The end is judged by the number of tries: on a busy machine each can
    /// take 0.1 s.  Some kernels start such a one at once: there this proves
    /// nothing.
    #[test]
    fn busy_program_is_tried_again() {
        // autorewritten
        use std::io::Seek;
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::process::CommandExt;
        let t = TempDir::new("bkob-exec-busy");
        let p = t.path().join("busy");
        let mut writer = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&p)
            .unwrap();
        writer.write_all(b"#!/bin/sh\nexit 7\n").unwrap();
        let mut s = Script::new("");
        s.exe = p.as_path().into();
        if std::process::Command::new(&p).status().is_ok() {
            return;
        }
        // Each try writes a byte; the 300th ends them with another error.
        let mut tries = std::fs::File::create(t.path().join("tries")).unwrap();
        let mut file = tries.try_clone().unwrap();
        let count = move || {
            file.write_all(b".")?;
            if file.stream_position()? < 300 {
                Ok(())
            } else {
                Err(ErrorKind::Other.into())
            }
        };
        let mut cmd = command(&s.call());
        // SAFETY: COUNT makes only async-signal-safe calls (write, lseek),
        // allocating nothing.
        unsafe { cmd.pre_exec(count) };
        let start = Instant::now();
        let e = spawn(cmd).unwrap_err();
        let tries = tries.stream_position().unwrap();
        assert_eq!(e.kind(), ErrorKind::ExecutableFileBusy, "{tries} tries");
        assert!(start.elapsed() >= Duration::from_secs(1));
        // One before each wait of 10 ms, and a last one.
        assert!(tries > 100, "only {tries} tries");
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                drop(writer);
            });
            assert_eq!(ran(&s.call()).end, End::Exit(7));
        });
    }

    /// The parent-death signal is the spawning thread's: one that ends
    /// takes its child along.
    #[cfg(target_os = "linux")]
    #[test]
    fn dies_with_its_parent() {
        // autorewritten
        use std::os::unix::process::ExitStatusExt;
        let s = Script::new("exec sleep 30");
        let mut child = std::thread::scope(|scope| {
            scope
                .spawn(|| spawn(command(&s.call())).unwrap())
                .join()
                .unwrap()
        });
        assert_eq!(child.wait().unwrap().signal(), Some(sys::SIGTERM));
    }

    #[test]
    fn stderr_filtered_stdout_not() {
        // autorewritten
        let mut s = Script::new("echo 'rest:http://u:s%40cret@h/r s@cret' >&2; printf s@cret");
        s.red.learn_url_password("s%40cret");
        let mut seen = Vec::new();
        let r = run(&s.call(), &mut |l| seen.push(l.to_string())).unwrap();
        // Ours makes it `***`; bko-holt's last net then writes a URL's
        // password as REDACTED.
        assert_eq!(r.stderr, ["rest:http://u:REDACTED@h/r ***"]);
        assert_eq!(seen, r.stderr);
        assert_eq!(r.stdout, b"s@cret");
        // Nor does the log see it, in the command line either.
        let (_, log) = logged(&s.call());
        assert!(!log.contains("cret@"), "{log}");
        assert!(!log.contains("s@cret"), "{log}");
        assert_eq!(log.matches("REDACTED").count(), 2, "{log}");
    }

    /// Whatever ends a line goes, and nothing else; bytes that are not
    /// UTF-8 are replaced; an empty line, and a last one without its
    /// newline, are lines.
    #[test]
    fn lines_of_stderr() {
        let raw: &[u8] = b" one \r\n\n\xfftwo\nth\rree\r\r\nlast";
        let mut seen = Vec::new();
        let (kept, dropped) = read_stderr(raw, &Redactor::new(), None, &mut |l| {
            seen.push(l.to_string());
        });
        assert_eq!(kept, [" one ", "", "\u{fffd}two", "th\rree", "last"]);
        assert_eq!(seen, kept);
        assert_eq!(dropped, 0);
    }

    #[test]
    fn keeps_the_last_lines() {
        for over in [0, 1, 3] {
            let lines: Vec<String> = (0..KEEP_LINES + over).map(|i| i.to_string()).collect();
            let raw = lines.join("\n");
            let (kept, dropped) = read_stderr(raw.as_bytes(), &Redactor::new(), None, &mut |_| {});
            assert_eq!(dropped, over);
            assert!(kept == lines[over..], "{over}: not the last lines");
        }
    }

    #[test]
    fn each_line_seen_past_the_tail() {
        // autorewritten
        let s = Script::new(&format!(
            "echo first >&2; i=0; while [ $i -lt {} ]; do echo x; i=$((i+1)); done >&2",
            KEEP_LINES + 2
        ));
        let mut first = None;
        let mut count = 0;
        let r = run(&s.call(), &mut |l| {
            first.get_or_insert_with(|| l.to_string());
            count += 1;
        })
        .unwrap();
        assert_eq!(first.as_deref(), Some("first"));
        assert_eq!(count, KEEP_LINES + 3);
        assert_eq!(r.stderr.len(), KEEP_LINES);
        assert_eq!(r.stderr_dropped, 3);
        assert!(!r.stderr.contains(&"first".to_string()));
    }

    /// An interrupted read is made again; another failure ends the output,
    /// and what came before is kept (of standard error, the whole lines).
    #[test]
    fn failed_reads() {
        // autorewritten
        let reads = || {
            Reads(VecDeque::from([
                Ok(&b"one\nt"[..]),
                Err(ErrorKind::Interrupted),
                Ok(b"wo\npart"),
                Err(ErrorKind::Other),
                Ok(b"never\n"),
            ]))
        };
        let over = AtomicBool::new(false);
        assert_eq!(text(&read_stdout(reads(), 100, &over)), "one\ntwo\npart");
        assert!(!over.load(Ordering::SeqCst));
        let (kept, _) = read_stderr(reads(), &Redactor::new(), None, &mut |_| {});
        assert_eq!(kept, ["one", "two"]);
    }

    /// The limit counts over all reads, and nothing is read once it is passed.
    #[test]
    fn reading_stops_over_the_limit() {
        for (max, left) in [(6, 0), (5, 1)] {
            let mut reads = Reads(VecDeque::from([Ok(&b"123"[..]), Ok(b"456"), Ok(b"")]));
            let over = AtomicBool::new(false);
            read_stdout(&mut reads, max, &over);
            assert_eq!(reads.0.len(), left);
            assert_eq!(over.into_inner(), left == 1);
        }
    }

    /// Both outputs are read at once, each more than a pipe holds, and
    /// until whoever has them open is done.
    #[test]
    fn outputs_read_to_their_end() {
        // autorewritten
        let s = Script::new(
            "head -c 200000 /dev/zero | tr '\\0' e >&2; head -c 200000 /dev/zero; \
             (sleep 0.3; echo late >&2) & exit 0",
        );
        let r = ran(&Call {
            stdout_max: 200_000,
            ..s.call()
        });
        assert_eq!(r.end, End::Exit(0));
        assert_eq!(r.stdout, vec![0; 200_000]);
        assert_eq!(r.stderr, ["e".repeat(200_000) + "late"]);
    }

    #[test]
    fn too_much_is_stopped() {
        // autorewritten
        let s = Script::new("yes 0123456789");
        let r = ran(&s.call());
        assert_eq!(r.end, End::TooMuch);
        assert_eq!(r.stdout, b"");
        // The limit itself is not too much; one more is, also when it
        // ended by itself.
        let s = Script::new("printf 12345");
        for (stdout_max, end, stdout) in [(5, End::Exit(0), "12345"), (4, End::TooMuch, "")] {
            let r = ran(&Call {
                stdout_max,
                ..s.call()
            });
            assert_eq!((r.end, text(&r.stdout)), (end, stdout));
        }
        // One that a closed pipe doesn't end gets the SIGTERM.
        let s = Script::new("printf 12345; exec sleep 30");
        let t = Instant::now();
        let r = ran(&Call {
            stdout_max: 4,
            ..s.call()
        });
        assert_eq!(r.end, End::TooMuch);
        assert!(t.elapsed() < GRACE);
    }

    #[test]
    fn timeout_stops_it() {
        // autorewritten
        let timeout = Some(Duration::from_millis(200));
        let s = Script::new("exec sleep 30");
        let t = Instant::now();
        let r = ran(&Call {
            timeout,
            ..s.call()
        });
        assert_eq!(r.end, End::TimedOut);
        assert!(t.elapsed() >= Duration::from_millis(200));
        assert!(t.elapsed() < GRACE);
        // One that ends in time isn't touched.
        let r = ran(&Call {
            timeout: Some(Duration::from_secs(60)),
            ..Script::new("exit 4").call()
        });
        assert_eq!(r.end, End::Exit(4));
    }

    #[test]
    fn stop_flag_stops_it() {
        // autorewritten
        let flag = AtomicBool::new(false);
        let s = Script::new("echo ready >&2; exec sleep 30");
        let call = Call {
            stop: Some(&flag),
            ..s.call()
        };
        let t = Instant::now();
        let r = ran_until_ready(&call, &flag);
        assert_eq!(r.end, End::Stopped);
        assert_eq!(r.stderr, ["ready"]);
        assert!(t.elapsed() < GRACE);
    }

    #[test]
    fn halt_flag_stops_it() {
        // autorewritten
        let flag = AtomicBool::new(false);
        let s = Script::new("echo ready >&2; exec sleep 30");
        let call = Call {
            halt: Some(&flag),
            ..s.call()
        };
        let t = Instant::now();
        assert_eq!(ran_until_ready(&call, &flag).end, End::Halted);
        assert!(t.elapsed() < GRACE);
    }

    /// With a flag set already it isn't started (which would fail here), and
    /// the log says so.
    #[test]
    fn not_started_with_a_flag_set() {
        // autorewritten
        let (set, unset) = (AtomicBool::new(true), AtomicBool::new(false));
        let mut s = Script::new("x");
        s.exe = "/nonexistent/rustic-bko".into();
        for (stop, halt, end) in [
            (&set, &unset, End::Stopped),
            (&unset, &set, End::Halted),
            (&set, &set, End::Stopped),
        ] {
            let (r, log) = logged(&Call {
                stop: Some(stop),
                halt: Some(halt),
                ..s.call()
            });
            let r = r.unwrap();
            assert_eq!(r.end, end);
            assert_eq!(r.stdout, b"");
            assert_eq!(r.stderr, Vec::<String>::new());
            assert_eq!(
                log,
                format!("$ /nonexistent/rustic-bko -c x\nrustic-bko {end}\n")
            );
        }
    }

    /// A stop sends one SIGTERM and lets the child end in its own time:
    /// what it does then still counts, but not how it ends.  With `kill`
    /// too, until `GRACE` has passed.
    #[test]
    fn term_only() {
        // autorewritten
        let s = Script::new(
            "trap 'echo term; i=300' TERM; i=0; echo ready >&2; \
             while [ $i -lt 300 ]; do sleep 0.1; i=$((i+1)); done; \
             sleep 0.3; echo done; exit 5",
        );
        for kill in [false, true] {
            let flag = AtomicBool::new(false);
            let call = Call {
                stop: Some(&flag),
                kill,
                ..s.call()
            };
            let r = ran_until_ready(&call, &flag);
            assert_eq!(r.end, End::Stopped);
            assert_eq!(text(&r.stdout), "term\ndone\n");
        }
    }

    /// What ignores the SIGTERM gets SIGKILL `GRACE` later with `kill`, and
    /// is waited for without.
    #[test]
    #[ignore = "takes more than GRACE, 12 s"]
    fn killed_after_grace() {
        // autorewritten
        std::thread::scope(|scope| {
            for (kill, then, stdout) in [
                (true, "exec sleep 60", ""),
                (false, "sleep 12; echo done", "done\n"),
            ] {
                scope.spawn(move || {
                    let s = Script::new(&format!("trap '' TERM; echo ready >&2; {then}"));
                    let flag = AtomicBool::new(false);
                    let call = Call {
                        stop: Some(&flag),
                        kill,
                        ..s.call()
                    };
                    let t = Instant::now();
                    let r = ran_until_ready(&call, &flag);
                    assert_eq!((r.end, text(&r.stdout)), (End::Stopped, stdout));
                    assert!(t.elapsed() >= GRACE);
                    assert!(t.elapsed() < Duration::from_secs(60));
                });
            }
        });
    }

    /// A caller's `each` that panics loses the lines, not the call.
    #[test]
    fn each_that_panics() {
        let s = Script::new("printf out; echo err >&2; exit 3");
        let r = run(&s.call(), &mut |_| panic!("as the test wants")).unwrap();
        assert_eq!(r.end, End::Exit(3));
        assert_eq!(r.stdout, b"out");
        assert_eq!(r.stderr, Vec::<String>::new());
        assert_eq!(r.stderr_dropped, 0);
    }

    #[test]
    fn log_gets_every_line() {
        let s = Script::new("echo one >&2; echo >&2; echo two >&2; echo out");
        let (r, log) = logged(&s.call());
        assert_eq!(r.unwrap().end, End::Exit(0));
        assert_eq!(
            log,
            "$ /bin/sh -c echo one >&2; echo >&2; echo two >&2; echo out\n\
             one\n\ntwo\nrustic-bko exited 0\n"
        );
    }

    /// `each` gets a line once the log has it.
    #[test]
    fn logged_before_each() {
        // autorewritten
        let t = TempDir::new("bkob-exec-order");
        let path = t.path().join("log");
        let file = std::fs::File::create(&path).unwrap();
        let s = Script::new("echo one >&2; echo two >&2");
        let call = Call {
            log: Some(&file),
            ..s.call()
        };
        let mut logs = Vec::new();
        let mut each = |_: &str| logs.push(std::fs::read_to_string(&path).unwrap());
        assert_eq!(run(&call, &mut each).unwrap().end, End::Exit(0));
        assert_eq!(logs.len(), 2);
        assert!(logs[0].ends_with("\none\n"), "{logs:?}");
        assert!(logs[1].ends_with("\none\ntwo\n"), "{logs:?}");
    }

    /// The error names the program, and its copy when that is what failed;
    /// the log has the command line alone.
    #[test]
    fn couldnt_be_started() {
        // autorewritten
        const NAME: &str = "/nonexistent/rustic-bko";
        let t = TempDir::new("bkob-exec-start");
        let copied = Program::copied(NAME.as_ref(), b"#!/nonexistent/sh\n", t.path()).unwrap();
        let copy = format!(" (its checked copy, {})", copied.start().display());
        let why = Error::from_raw_os_error(2);
        for (exe, copy) in [(NAME.into(), String::new()), (copied, copy)] {
            let s = Script {
                exe,
                ..Script::new("x")
            };
            let (r, log) = logged(&s.call());
            assert_eq!(
                r.unwrap_err(),
                format!("{NAME}{copy} couldn't be started: {why}")
            );
            assert_eq!(log, format!("$ {NAME} -c x\n"));
        }
    }
}
