//! Running the writing stages: the checks `plan` makes, then each stage's
//! commands, then a read-back of the disks to see the stage took.
//!
//! Without --commit a stage prints its commands and writes nothing.  Every
//! command and its output goes to `RUN_DIR/log/load.log`, which `boot` copies
//! into the restored system's /var/log/bko-holt/.
//!
//! Under --json (docs/design/holt-json.md, "bko-holt-events"; `RT10f`,
//! `RT10g`) the same run writes its events as they happen: each command's
//! output is read as it comes (`run_cmd_json`), its standard input is
//! /dev/null when the step gives none, it runs in a process group of its
//! own, the archiver's status lines become `progress` and its `[WARN]`
//! lines `warning`; SIGTERM, SIGHUP or SIGINT stops the run between
//! commands (the archiver's group gets SIGINT), and a --commit run holds
//! `RUN_DIR/load.lock`.  The text the run would print is built all the
//! same (the tests read it), but only standard error is printed.  A dry
//! run under `BKO_HOLT_NO_COMMIT` runs the restore's archiver read-only
//! (`dry_stage`).

use super::anew;
use super::asmade;
use super::codes::{FailureCode, Problem, ProblemCode, Problems};
use super::commands::{Built, Cmd};
use super::jsonout::{self, FailFacts};
use super::kept;
use super::keptwipe;
use super::late::{self, Kind, Lacks, Missing, Run, Turn};
use super::layout::Layout;
use super::reposecrets::{Given, RepoSecrets};
use super::snapid;
use super::snapshots::{self, Left};
use super::snapstage;
use super::status::{self, State};
use super::treestate;
use super::{
    EXIT_FAILED, EXIT_OK, EXIT_PLAN_PROBLEMS, EXIT_RESTART, EXIT_SNAPSHOTS, EXIT_STOPPED, Options,
    RUN_DIR, Stage, plan,
};
use crate::json::{Obj, Value};
use crate::sys::{Aside, Sys};
use std::io::{BufRead, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// TEXT into the log, whatever the mode: every secret's value as
/// <password> and a network mount's options as <mount-options>
/// (`crate::redact::scrub_passwords`: LILO's copy of lilo.conf, `RustAudit1`
/// HD1-01; an fstab heredoc's cifs line, audit P-7), and the password of every repository URL in it as
/// `REDACTED` (`plan::text_repo_redacted`: text mode takes `--repo
/// rest:https://user:pass@host/`, and the URL is in the run's arguments, the
/// archiver's command and maybe its stderr, ext-audit 006).  The log goes
/// to the restored /var/log/bko-holt and into report-bug's bundle.
fn log_line(log: &mut Option<std::fs::File>, text: &str) {
    if let Some(f) = log {
        let text = plan::text_repo_redacted(text);
        let text = crate::redact::scrub_passwords(&text);
        let _ = f.write_all(text.as_bytes());
        if !text.ends_with('\n') {
            let _ = f.write_all(b"\n");
        }
    }
}

/// A key step's `BKO_HOLT`: this bko-holt, which its script runs as
/// `"${BKO_HOLT:-bko-holt}" key-path` (`crate::keylink::call`), so the plan's
/// text names no machine's path and the step finds the bko-holt that runs
/// it, on PATH or not (`HoltTest1`'s /mnt/share/bko-holt).
fn key_step_env(c: &Cmd, cmd: &mut Command) {
    if c.key_step {
        if let Ok(exe) = std::env::current_exe() {
            cmd.env("BKO_HOLT", exe);
        }
    }
}

/// How the names begin of the variables that tell the archivers where the
/// repository is and give them its secrets.  Known by its beginning, since
/// several have no end of names (`RUSTIC_REPO_OPT_*`, `RCLONE_CONFIG_*`).
const REPO_VARS: [&str; 20] = [
    // The archivers' own (rustic src/commands.rs and src/config; restic
    // internal/global).
    "RUSTIC_",
    "RESTIC_",
    "OPENDAL_",
    "OPENDALHOT_",
    "OPENDALCOLD_",
    // rclone, which both start.
    "RCLONE_",
    // The storage services', which restic (internal/backend) or rustic's
    // OpenDAL (its reqsign crates) reads: S3, Backblaze, Azure, Google,
    // Swift (the last two), Alibaba, Huawei, Tencent.
    "AWS_",
    "MINIO_",
    "B2_",
    "AZURE_",
    "AZBLOB_",
    "GOOGLE_",
    "ST_",
    "OS_",
    "ALIBABA_CLOUD_",
    "OSS_",
    "HUAWEI_CLOUD_",
    "TENCENTCLOUD_",
    "TKE_",
    "QCLOUD_",
];

/// CMD, which runs the step C, without the repository's variables that
/// bko-holt itself was given (`REPO_VARS`), unless C runs the archiver: the
/// boot stage's programs are the restored system's own, and none needs them.
/// Before C's own variables are set, which it keeps.
fn no_repo_vars(c: &Cmd, cmd: &mut Command) {
    if c.archiver {
        return;
    }
    for (name, _) in std::env::vars_os() {
        let bytes = name.as_encoded_bytes();
        if REPO_VARS.iter().any(|v| bytes.starts_with(v.as_bytes())) {
            cmd.env_remove(&name);
        }
    }
}

/// Runs one step for real.  A command's output goes to the log (and, for
/// the restore's archiver, the terminal sees nothing until it's done).  It
/// gives back, for a command that `warns`, its stderr's `warning:` lines,
/// for the terminal.  A read-back runs here, with SYS's probe.
/// Meanwhile DISKS, the run's targets, are watched (`Watched`).  KEPT: the
/// repository's secrets, once their files are wiped.
fn run_cmd_on(
    c: &Cmd,
    log: &mut Option<std::fs::File>,
    sys: &Sys,
    disks: &[String],
    kept: Option<&RepoSecrets>,
) -> Result<Vec<String>, String> {
    log_line(log, &c.shell());
    if c.is_note() {
        return Ok(Vec::new());
    }
    if c.check.is_some() {
        return read_back(c, log, sys);
    }
    if let Some(path) = &c.write {
        return write_file(path, c.stdin.as_deref().unwrap_or(""), c.private).map(|()| Vec::new());
    }
    // --repo-file's address, read now (crate::repofile), for the archiver's
    // environment alone; its password in none of what it writes, as the log
    // and a failure quote it.  After boot's wipe, all the secrets, from KEPT.
    let given = Given::to(c, kept)?;
    let (tx, rx) = std::sync::mpsc::channel::<Piece>();
    let no_thread = |e| no_thread(&c.argv[0], &e);
    let (feeder, out_r, err_r) = (
        feed(c).map_err(no_thread)?,
        reader(false, tx.clone()).map_err(no_thread)?,
        reader(true, tx).map_err(no_thread)?,
    );
    // A SIGTERM or SIGHUP to bko-holt from here on waits for the command
    // (crate::sys::catch_term_signals): passed on to it, then its masters
    // ended, then the run dies of it (`term_stop`).
    crate::sys::term_begin();
    // An sftp repository's ssh masters ended when it is done
    // (crate::sftp::Masters).
    let masters = crate::sftp::Masters::for_env(&c.env);
    let mut cmd = Command::new(&c.argv[0]);
    no_repo_vars(c, &mut cmd);
    masters.set(&mut cmd);
    cmd.args(given.args(c))
        .env("LC_ALL", "C")
        .envs(c.env.iter().map(|(k, v)| (k, v)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    key_step_env(c, &mut cmd);
    given.set(&mut cmd);
    // The archiver's thread cap, when the step has one (archcap.rs).
    super::archcap::pin(&mut cmd, &c.env);
    // No stdin given: the terminal's, so cryptsetup can ask for a passphrase.
    cmd.stdin(if c.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::inherit()
    });
    let mut child = match cmd.spawn() {
        Ok(child) => Running {
            child,
            shell: by_shell(&c.argv),
        },
        Err(e) => {
            term_stop(log, masters)?;
            return Err(format!("{}: {e}", c.argv[0]));
        }
    };
    let feeder = feeder.map(|f| f.with(child.child.stdin.take()));
    out_r.with(child.child.stdout.take());
    err_r.with(child.child.stderr.take());
    // Its standard output and error, and how many of the two are open.
    let mut got = [Vec::new(), Vec::new()];
    let mut open = got.len();
    let mut seen = 0;
    let mut silence = Silence::new();
    let mut disks = Watched::new(sys, disks, c.archiver);
    let waited = wait_passing_term(&mut child.child, &mut || {
        for (is_err, piece) in rx.try_iter() {
            silence.broken();
            match piece {
                Some(p) => got[usize::from(is_err)].extend(p),
                None => open -= 1,
            }
        }
        if c.archiver {
            for l in outage_lines(&got[1], &mut seen) {
                eprintln!("bko-holt load: {l}");
            }
        }
        if let Some(text) = disks.gone() {
            log_line(log, &text);
            eprintln!("bko-holt load: {text}");
        }
        if let Some(secs) = silence.due() {
            let text = silent_text(c, secs);
            log_line(log, &text);
            eprintln!("bko-holt load: {text}");
        }
    });
    // Stopped: the rest of its output is left unread (an orphan of the
    // command's may hold its pipes).
    term_stop(log, masters)?;
    let status = waited.map_err(|e| format!("{}: {e}", c.argv[0]))?;
    let ended = Instant::now();
    while open > 0 && !drained(ended, &silence) {
        match rx.recv_timeout(DRAIN_POLL) {
            Ok((is_err, Some(p))) => {
                silence.broken();
                got[usize::from(is_err)].extend(p);
            }
            Ok((_, None)) => open -= 1,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let [stdout, stderr] = got;
    let mut out = std::process::Output {
        status,
        stdout,
        stderr,
    };
    out.stdout = given.scrub(out.stdout);
    out.stderr = given.scrub(out.stderr);
    let unfed = fed_error(feeder);
    log_line(log, &String::from_utf8_lossy(&out.stdout));
    log_line(log, &String::from_utf8_lossy(&out.stderr));
    if out.status.success() {
        if let Some(e) = unfed {
            return Err(format!("{}: writing its input: {e}", c.argv[0]));
        }
        let err = err_redacted(&out.stderr);
        Ok(if c.warns {
            err.lines()
                .filter(|l| l.contains("warning:"))
                .map(str::to_string)
                .collect()
        } else {
            Vec::new()
        })
    } else {
        let err = err_redacted(&out.stderr);
        Err(failed_text(c, &c.argv[0], &out.status, &err, &stderr_tail(&err)))
    }
}

/// `run_cmd_on`, with no target disk to watch.
#[cfg(test)]
fn run_cmd(c: &Cmd, log: &mut Option<std::fs::File>, sys: &Sys) -> Result<Vec<String>, String> {
    run_cmd_on(c, log, sys, &[], None)
}

/// The read-back C, and its warning, where a failure of C is only that.
pub(super) fn read_back(
    c: &Cmd,
    log: &mut Option<std::fs::File>,
    sys: &Sys,
) -> Result<Vec<String>, String> {
    let Some((dev, content)) = &c.check else {
        return Ok(Vec::new());
    };
    let (said, warnings) = match super::readback::check(sys, dev, content) {
        Ok(()) => (format!("{dev}: read back as the source's"), Vec::new()),
        Err(e) if c.warns => (format!("warning: {e}"), vec![format!("warning: {e}")]),
        Err(e) => return Err(e),
    };
    log_line(log, &said);
    Ok(warnings)
}

/// Whether ARGV runs a shell, by itself or in the target (chroot DIR sh).
fn by_shell(argv: &[String]) -> bool {
    argv.iter()
        .any(|a| matches!(a.as_str(), "sh" | "bash" | "/bin/sh" | "/bin/bash"))
}

/// Why PROG wasn't started: E, the system refused a thread for its pipes.
fn no_thread(prog: &str, e: &std::io::Error) -> String {
    format!("{prog}: not started, no thread for it: {e}")
}

/// `run_cmd`'s command, killed when a panic unwinds past it: std would
/// leave it running, and a rerun mustn't meet a second archiver on the
/// tree.  Under --json the panic hook does it
/// (`arm`), to its whole process group; here the command shares load's, so
/// of a SHELL command only the shell goes, and the operator is told.
struct Running {
    child: std::process::Child,
    shell: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // (Nothing to signal once it has been waited for: std knows.)
            let _ = self.child.kill();
            if self.shell {
                eprintln!(
                    "bko-holt load: it was running a shell command, whose programs (the archiver, say) may still run: see that they have ended before another load"
                );
            }
        }
    }
}

/// How long a command given text mode's SIGTERM or SIGHUP may take to end
/// before it gets SIGKILL.
const TERM_GRACE: Duration = Duration::from_secs(10);

/// How long the pipes of a step that has ended are read on while nothing
/// comes: what it wrote is in them by then, and what still holds one open is
/// a program it left running (LVM's dmeventd, a FUSE driver), whose end
/// load would wait for forever.
const DRAIN: Duration = Duration::from_secs(3);

/// The same, of a program that keeps writing.
const DRAIN_MOST: Duration = Duration::from_secs(60);

/// One wait for a step's output.
const DRAIN_POLL: Duration = Duration::from_millis(100);

/// Whether the pipes of a step that ENDED then are read enough.
fn drained(ended: Instant, silence: &Silence) -> bool {
    let t = ended.elapsed();
    (t >= DRAIN && silence.since.elapsed() >= DRAIN) || t >= DRAIN_MOST
}

/// How long a step is without output before load says so, and each time as
/// long again after that (5, 10, 20, 40 minutes...).
const SILENT: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 300 });

/// How long a running step has written nothing.
struct Silence {
    since: Instant,
    next: Duration,
}

impl Silence {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            next: SILENT,
        }
    }

    /// It wrote something.
    fn broken(&mut self) {
        *self = Self::new();
    }

    /// Its seconds, when it is time to say so.
    fn due(&mut self) -> Option<u64> {
        let t = self.since.elapsed();
        (t >= self.next).then(|| {
            self.next *= 2;
            t.as_secs()
        })
    }
}

/// What load says of step C, SECS without output.  Nothing is wrong with it
/// for that, and nothing is done to it.
fn silent_text(c: &Cmd, secs: u64) -> String {
    let what = c.why.clone().unwrap_or_else(|| c.shown_argv().join(" "));
    let what = plan::text_repo_redacted(what.lines().next().unwrap_or_default());
    format!(
        "no output for {} minutes, still running (a copy, a mkfs or a dd can be silent for hours): {}",
        secs / 60,
        jsonout::clipped(&what, 200)
    )
}

/// The archiver's whole lines in ERR from *SEEN on that say its repository
/// went away (a backup drive pulled out, a network down: it waits for it, for
/// minutes) or is back: shown as they come, the rest only at a failure.
fn outage_lines(err: &[u8], seen: &mut usize) -> Vec<String> {
    let new = &err[*seen..];
    let Some(end) = new.iter().rposition(|b| *b == b'\n') else {
        return Vec::new();
    };
    *seen += end + 1;
    String::from_utf8_lossy(&new[..end])
        .lines()
        .filter(|l| l.contains("the repository doesn't answer") || l.contains("the repository answers again"))
        .map(|l| plan::text_repo_redacted(l.trim_end()).into_owned())
        .collect()
}

/// The run's target disks, watched while a command runs: a ZFS
/// pool whose disk is pulled out waits for it for good, and the archiver or
/// a boot step with it, which not even SIGKILL ends (FreeBSD 15.1).  Nothing
/// said why nothing came any more.
struct Watched {
    nodes: Vec<(String, std::path::PathBuf)>,
    looked: Instant,
    /// How many looks in a row must miss one: with the archiver, one; with
    /// another command, three, as it may stop an array and make it again.
    looks: u32,
    missed: u32,
}

/// How often `Watched` looks.
const WATCH: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 5 });

impl Watched {
    /// Those of DISKS with a node in /dev now.
    fn new(sys: &Sys, disks: &[String], archiver: bool) -> Self {
        let nodes = disks
            .iter()
            .map(|n| (n.clone(), sys.p(&format!("/dev/{n}"))))
            .filter(|(_, p)| p.exists())
            .collect();
        Self {
            nodes,
            looked: Instant::now(),
            looks: if archiver { 1 } else { 3 },
            missed: 0,
        }
    }

    /// What to say of one that isn't there any more, once.
    fn gone(&mut self) -> Option<String> {
        if self.nodes.is_empty() || self.looked.elapsed() < WATCH {
            return None;
        }
        self.looked = Instant::now();
        let Some(i) = self.nodes.iter().position(|(_, p)| !p.exists()) else {
            self.missed = 0;
            return None;
        };
        self.missed += 1;
        if self.missed < self.looks {
            return None;
        }
        let (name, _) = self.nodes.remove(i);
        Some(format!("the target disk {name} isn't there any more: it was pulled out, or it failed.  If this doesn't end by itself within a minute, restart this system (with the power button if need be), check the disk, then start again"))
    }
}

/// Waits for CHILD, `run_cmd`'s command, with TICK at each look.  A SIGTERM
/// or SIGHUP bko-holt took meanwhile (crate::sys::catch_term_signals) goes
/// on to CHILD (alone: it shares bko-holt's process group), and SIGKILL
/// after `TERM_GRACE`.
fn wait_passing_term(
    child: &mut std::process::Child,
    tick: &mut dyn FnMut(),
) -> std::io::Result<std::process::ExitStatus> {
    let pid = i32::try_from(child.id()).unwrap_or(0);
    let mut passed: Option<Instant> = None;
    let mut nap = Duration::from_millis(1);
    loop {
        if let Some(s) = child.try_wait()? {
            return Ok(s);
        }
        if let Some(sig) = crate::sys::term_pending() {
            match passed {
                None if pid > 0 => {
                    crate::sys::send_signal(pid, sig);
                    passed = Some(Instant::now());
                }
                Some(t) if t.elapsed() >= TERM_GRACE => {
                    let _ = child.kill();
                }
                _ => {}
            }
        }
        tick();
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(10));
    }
}

/// The end of `run_cmd`'s command: MASTERS ended, and when a signal came
/// while it ran (crate::sys::term_end), the log told, and an error.  The run
/// dies of the signal then (crate::sys::term_taken), as it would have with
/// no handler, but first writes down what the stage made.
fn term_stop(log: &mut Option<std::fs::File>, masters: crate::sftp::Masters) -> Result<(), String> {
    // Ended first: a signal meanwhile still waits for them.
    drop(masters);
    let Some(sig) = crate::sys::term_end() else {
        return Ok(());
    };
    let sig = crate::sys::signal_name(sig);
    log_line(
        log,
        &format!("STOPPED: {sig} (the command it ran ended first)"),
    );
    Err(format!("stopped by {sig}"))
}

/// Text mode's step: `run_cmd`.  While a stage makes something, a Ctrl-C
/// waits for the command too, which gets its own.
fn run_text(
    c: &Cmd,
    log: &mut Option<std::fs::File>,
    sys: &Sys,
    ev: &mut Events<'_>,
    at: &At,
) -> Result<Vec<String>, StepFail> {
    crate::sys::catch_interrupt(at.stage.makes());
    run_cmd_on(c, log, sys, &ev.targets, ev.secrets.as_ref()).map_err(StepFail::of_text)
}

/// A command's standard error ERR as its failure, its warnings and their
/// events quote it: every repository URL's password as `REDACTED`
/// (`plan::text_repo_redacted`: text mode takes `--repo
/// rest:https://user:pass@host/`, and the archiver may say the URL),
/// before any line is picked or cut (ext-audit 006).
fn err_redacted(err: &[u8]) -> String {
    plan::text_repo_redacted(&String::from_utf8_lossy(err)).into_owned()
}

/// How many of the files an archiver could not restore a failure's text
/// names (the log has every one).
const LOST_FILES_SHOWN: usize = 10;

/// ERR's last 5 lines: a failed command's `tail`.
fn stderr_tail(err: &str) -> Vec<&str> {
    let mut tail: Vec<&str> = err.lines().rev().take(5).collect();
    tail.reverse();
    tail
}

/// How step C, PROG (vgcfgrestore where vgname.rs's script runs it, as in
/// the events), failed with STATUS: `PROG failed (STATUS)`, then its
/// standard error's TAIL, a line each.  For the archiver, the cause its
/// standard error ERR gives where its last lines don't
/// (`crate::sftp::archiver_cause`: ssh's reason an sftp login failed, which
/// rustic-bko writes above its multi-line summary), else rustic-bko's own
/// `Message:` (`crate::sftp::archiver_message`: e.g. that the repository
/// has no config file, which sits above its last 5 lines) after the
/// status: `PROG failed (STATUS): CAUSE`.
///
/// A full disk comes first, if ERR has it: that is what to do something about,
/// and the files that got no contents for it say nothing of the repository.
fn failed_text(
    c: &Cmd,
    prog: &str,
    status: &std::process::ExitStatus,
    err: &str,
    tail: &[&str],
) -> String {
    let behind = super::vgname::vgcfgrestore_of(c).and_then(|a| a.first());
    let prog = behind.map_or(prog, String::as_str);
    // Said already: in the tail's lines joined as the cause joins its own
    // (a `Message:` paragraph of 2 or 3 lines is in no one tail line).
    let joined = tail
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let said = |k: &String| joined.contains(k.as_str());
    let cause = if c.archiver {
        match crate::sftp::archiver_cause(err) {
            Some(k) => Some(k).filter(|k| !said(k)),
            None => crate::sftp::archiver_message(err).filter(|k| !said(k)),
        }
    } else {
        None
    };
    let mut text = format!("{prog} failed ({status})");
    let is_full = late::no_space(err).filter(|_| c.archiver || c.late.is_some());
    if let Some(x) = is_full.filter(|x| cause.as_ref().is_none_or(|k| !k.contains(x))) {
        text.push_str(&format!(": {x}"));
    }
    // rustic-bko's exit 1: it restored what it could and names each file it
    // could not, one `[ERROR] restore PATH: contents not restored` line
    // each, above its "Some additional details / Backtrace" lines; the
    // names say more than those lines (B1's VM check).
    let lost = if c.archiver {
        crate::sftp::archiver_lost_files(err)
    } else {
        Vec::new()
    };
    if !lost.is_empty() {
        text.push_str(&format!(
            ": the contents of {} {} could not be restored, so {} no contents on the target:",
            lost.len(),
            if lost.len() == 1 { "file" } else { "files" },
            if lost.len() == 1 { "it has" } else { "they have" },
        ));
        for f in lost.iter().take(LOST_FILES_SHOWN) {
            text.push_str("\n    ");
            text.push_str(f);
        }
        if lost.len() > LOST_FILES_SHOWN {
            text.push_str(&format!(
                "\n    ... and {} more; the log names every one",
                lost.len() - LOST_FILES_SHOWN
            ));
        }
        if is_full.is_none() {
            // (rustic-bko's word for having given up on its repository.)
            text.push_str(if err.contains("the repository doesn't answer any more") {
                REPO_GONE
            } else {
                CHECK_REPO
            });
        }
        return text;
    }
    if let Some(k) = cause {
        text.push_str(": ");
        text.push_str(&k);
        for l in tail {
            text.push_str("\n    ");
            text.push_str(l);
        }
    } else if !tail.is_empty() {
        text.push_str(":\n    ");
        text.push_str(&tail.join("\n    "));
    }
    // (137: a shell's word for its command's SIGKILL.)
    use std::os::unix::process::ExitStatusExt;
    if c.archiver && (status.signal() == Some(crate::sys::SIGKILL) || status.code() == Some(137)) {
        text.push_str(KILLED);
    }
    text
}

/// What ends an archiver by SIGKILL, when load doesn't.
const KILLED: &str = "\n    Something killed it: most often this system had too little memory (`dmesg` says so then). Close other programs, or give the machine 1 GB or more, and run the restore stage again.";

/// How a step failed: the text text mode prints after `bko-holt load:
/// STAGE: `, what the `failed` event adds, and whether it was the stop's
/// doing (the archiver's group sent SIGINT).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct StepFail {
    pub text: String,
    pub facts: FailFacts,
    pub stopped: bool,
}

impl StepFail {
    fn of_text(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }

    /// The exit status the step ended with; in text mode only its text has it
    /// (`failed_text`).
    fn exit(&self) -> Option<i32> {
        let said = || {
            let (_, n) = self.text.lines().next()?.split_once("(exit status: ")?;
            n.split_once(')')?.0.parse().ok()
        };
        self.facts.status.or_else(said)
    }
}

/// Where a step is, for its events: its stage, its number in the stage,
/// and for one that runs the archiver, which of the stage's it is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct At {
    pub stage: Stage,
    pub n: usize,
    pub part: Option<(usize, usize)>,
}

/// A run's events (none in text mode, nor when a test reads the text
/// alone), and whether it has been asked to stop.
pub struct Events<'a> {
    sink: Option<&'a mut dyn FnMut(&str)>,
    stop: &'a dyn Fn() -> bool,
    /// The name of the signal that asked for the stop, for `stopping`, the
    /// log and standard error.
    signal: fn() -> &'static str,
    /// A dry run under `BKO_HOLT_NO_COMMIT` (open question 5): the
    /// restore stage's archiver runs as `restore --dry-run` (`dry_archiver`).
    dry_archiver: bool,
    /// This boot's identity, on a system that sees a new table's
    /// partitions only once restarted (Haiku's: `restart_boot`), or why it
    /// can't be had there; else None.  A committed partition stage writes
    /// it in its restart mark, and a committed run's later stage stops for
    /// a restart while the mark names this boot
    /// (`status::partitioned_this_boot`: `restart_needed`, exit 6).  With
    /// no identity, or a mark that names no boot one can be told by, a
    /// committed run writes nothing from partition on (`commit_refused`).
    booted_at: Option<Result<crate::sys::BootId, String>>,
    /// When this boot began by the clock, where `booted_at` is wanted
    /// (Haiku's: `crate::sys::clock_boot_time`): the `boot SECS` line the
    /// marks carry for an older bko-holt (`status::restart_mark_text`),
    /// never read to tell a boot.
    clock_boot: Option<std::time::SystemTime>,
    /// The run's target disks, by their kernel names (`Watched`).
    targets: Vec<String>,
    /// The repository's secrets, from boot's wipe of their files to the last
    /// step after it that runs the archiver (load/reposecrets.rs).
    secrets: Option<RepoSecrets>,
    stopping: bool,
    /// How many snapshots the restored system lacks, for `end`.
    lacking: usize,
    /// The run's lock, let go just before `end`, so a reader acting on
    /// `end` finds it gone.
    lock: Option<Lock>,
}

impl<'a> Events<'a> {
    /// No events: STOP alone says when to stop.
    pub fn none(stop: &'a dyn Fn() -> bool) -> Self {
        Events {
            sink: None,
            stop,
            signal: || "SIGTERM",
            dry_archiver: false,
            booted_at: restart_boot(),
            clock_boot: restart_clock(),
            targets: Vec::new(),
            secrets: None,
            stopping: false,
            lacking: 0,
            lock: None,
        }
    }

    /// Events to SINK, a line each; STOP says when to stop.
    pub fn to(sink: &'a mut dyn FnMut(&str), stop: &'a dyn Fn() -> bool) -> Self {
        Events {
            sink: Some(sink),
            stop,
            signal: || "SIGTERM",
            dry_archiver: false,
            booted_at: restart_boot(),
            clock_boot: restart_clock(),
            targets: Vec::new(),
            secrets: None,
            stopping: false,
            lacking: 0,
            lock: None,
        }
    }

    /// The same, the stop's signal named by SIGNAL (SIGTERM unless told).
    #[must_use]
    pub fn named(self, signal: fn() -> &'static str) -> Self {
        Events { signal, ..self }
    }

    /// The same, the dry run's restore stage running the archiver as
    /// `restore --dry-run` when ON (`dry_archiver`).
    #[must_use]
    pub fn dry_archiver(self, on: bool) -> Self {
        Events {
            dry_archiver: on,
            ..self
        }
    }

    /// The same, on a system that restarts after partition in the boot
    /// BOOT (or whose boot can't be told: Err), or (None) on one that
    /// doesn't (`booted_at`; tests).
    #[must_use]
    pub fn booted_at(self, boot: Option<Result<crate::sys::BootId, String>>) -> Self {
        Events {
            booted_at: boot,
            clock_boot: None,
            ..self
        }
    }

    /// The same, the marks' `boot SECS` line (for an older bko-holt) from
    /// CLOCK_BOOT (`clock_boot`; tests: `booted_at` leaves none).
    #[must_use]
    pub fn clock_boot(self, clock_boot: Option<std::time::SystemTime>) -> Self {
        Events { clock_boot, ..self }
    }

    /// This boot's identity, where one is needed and known (`booted_at`).
    fn boot(&self) -> Option<crate::sys::BootId> {
        self.booted_at.as_ref().and_then(|b| b.as_ref().ok()).cloned()
    }

    fn emit(&mut self, v: Value) {
        if let Some(s) = self.sink.as_mut() {
            s(&jsonout::event_line(v));
        }
    }

    /// Whether a stop has been asked for: the first time it is seen, the
    /// `stopping` event.
    fn stop_asked(&mut self) -> bool {
        if !self.stopping && (self.stop)() {
            self.stopping = true;
            self.emit(
                jsonout::event("stopping")
                    .set("signal", (self.signal)())
                    .build(),
            );
        }
        self.stopping
    }

    /// The `end` event, the lock let go first, and the panic hook told the
    /// stream is complete.
    fn end(&mut self, exit: u8, stopped: bool, t0: Instant) {
        self.lock = None;
        let secs = jsonout::secs(t0.elapsed());
        self.emit(jsonout::end_event(exit, stopped, secs, self.lacking));
        hook::note(|h| h.ended = true);
    }

    /// A `failed` event F, then `end` with exit 1.
    fn fail(&mut self, f: Obj, t0: Instant) {
        self.fail_with(EXIT_FAILED, f, t0);
    }

    /// A `failed` event F, then `end` with EXIT.
    fn fail_with(&mut self, exit: u8, f: Obj, t0: Instant) {
        self.emit(f.build());
        self.end(exit, false, t0);
    }
}

/// This boot's identity (`crate::sys::boot_id`), on a system that sees a
/// new partition table's partitions only once restarted: Haiku publishes
/// them at boot (RT14: the format stage found no disk device for them).
/// Err there when it can't be had; None elsewhere.
fn restart_boot() -> Option<Result<crate::sys::BootId, String>> {
    crate::sys::boot_id()
        .filter(|_| crate::other::Family::current() == Some(crate::other::Family::Haiku))
}

/// When this boot began by the clock, where `restart_boot` is wanted
/// (`Events::clock_boot`): for an older bko-holt's reading of the marks.
fn restart_clock() -> Option<std::time::SystemTime> {
    crate::sys::clock_boot_time()
        .filter(|_| crate::other::Family::current() == Some(crate::other::Family::Haiku))
}

/// The text of the stop for a restart after the partition stage
/// (`restart_needed`), NEXT the stage the run would have gone on with.
fn restart_text(next: Stage) -> String {
    format!(
        "this system sees the new partitions only once restarted: restart it, then run the same load again; it goes on from {}",
        next.name()
    )
}

/// What each of P's targets' partitions begin with now
/// (`target::partition_heads`, by its partition record's lines), for the
/// restart mark and format.began; a target that can't be read gets no
/// line, so its record makes it no one's after the restart
/// (`target::recorded_ours`).
fn restart_heads(layout: &Layout, p: &plan::Planned, sys: &Sys) -> Vec<(String, String)> {
    p.mapping
        .pairs
        .iter()
        .filter_map(|(src, tgt)| {
            let ss = layout.disk(src)?.sector_size;
            let path = super::target::table_record(tgt);
            let rec = p.mapping.records.iter().find(|(x, _)| *x == path)?;
            let h = super::target::partition_heads(&rec.1, tgt, ss, sys)?;
            Some((tgt.clone(), h))
        })
        .collect()
}

/// What runs one step under `run_core`: `run_cmd_json`, `run_cmd`, or a test's
/// stand-in.
type Step<'a> = &'a dyn Fn(
    &Cmd,
    &mut Option<std::fs::File>,
    &Sys,
    &mut Events<'_>,
    &At,
) -> Result<Vec<String>, StepFail>;

/// A step's log line: `shell()`'s, but under --json a private write's text
/// as its size and SHA-256 only (holt-json.md, "What differs under
/// --json" 7).
fn logged_shell(c: &Cmd) -> String {
    match (&c.write, &c.stdin) {
        (Some(_), Some(text)) if c.private => Cmd {
            stdin: Some(format!(
                "# ({} bytes, sha256 {}, private: not shown)\n",
                text.len(),
                crate::bytes::sha256_hex(text.as_bytes())
            )),
            ..c.clone()
        }
        .shell(),
        _ => c.shell(),
    }
}

/// A child's output as it comes, a line or a piece of one, from its
/// standard output (false) or error (true); None at the end of that stream.
type Piece = (bool, Option<Vec<u8>>);

/// The line PIECE ends, of the stream whose unfinished line is REST; at the
/// stream's end, what is left of one.
fn line_of(rest: &mut Vec<u8>, piece: Option<Vec<u8>>) -> Option<Vec<u8>> {
    let end = piece.is_none();
    rest.extend(piece.unwrap_or_default());
    (!rest.is_empty() && (end || rest.ends_with(b"\n"))).then(|| std::mem::take(rest))
}

/// Reads what it is given into TX, never more than a line at a time, then
/// says it ended.  It reads on with nobody there to take it: a program a
/// step left running would die of its next write.
fn reader<R: Read + Send + 'static>(
    is_err: bool,
    tx: std::sync::mpsc::Sender<Piece>,
) -> std::io::Result<Aside<R, ()>> {
    Aside::new(move |r: R| {
        let mut r = std::io::BufReader::new(r);
        loop {
            let n = match r.fill_buf() {
                Ok([]) => break,
                Ok(b) => {
                    let n = b.iter().position(|c| *c == b'\n').map_or(b.len(), |i| i + 1);
                    let _ = tx.send((is_err, Some(b[..n].to_vec())));
                    n
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => 0,
                Err(_) => break,
            };
            r.consume(n);
        }
        let _ = tx.send((is_err, None));
    })
}

/// C's input written to the child on a thread of its own, beside the
/// reading: a child that writes much before it reads can't stall the two,
/// and one that exits before reading it all still has its exit and output
/// seen.
fn feed(
    c: &Cmd,
) -> std::io::Result<Option<Aside<std::process::ChildStdin, std::io::Result<()>>>> {
    let Some(input) = c.stdin.clone() else {
        return Ok(None);
    };
    Aside::new(move |mut pipe: std::process::ChildStdin| pipe.write_all(input.as_bytes())).map(Some)
}

/// How FEEDER's writing failed, if it did.
fn fed_error(
    feeder: Option<std::thread::JoinHandle<Option<std::io::Result<()>>>>,
) -> Option<std::io::Error> {
    feeder.and_then(|f| {
        f.join()
            .unwrap_or_else(|_| Some(Err(std::io::Error::other("its writer panicked"))))?
            .err()
    })
}

/// `run_cmd` under --json: the same command, the same log (but the
/// archiver's progress lines, of which the last is kept, and a private
/// write's text), the same result; its standard input /dev/null when the
/// step gives none, in a process group of its own with SIGINT and SIGHUP
/// at their defaults, its output read as it comes: the archiver's status lines as
/// `progress` (at most one a second, one every 5 s once the command has run
/// an hour: `progress_every`; and the last), its `[WARN]` lines as
/// `warning`.  When a stop is asked for while it runs the archiver, its
/// group gets SIGINT, and the step is stopped whatever its exit.
fn run_cmd_json(
    c: &Cmd,
    log: &mut Option<std::fs::File>,
    sys: &Sys,
    ev: &mut Events<'_>,
    at: &At,
) -> Result<Vec<String>, StepFail> {
    run_cmd_json_out(c, log, sys, ev, at, true).map(|(w, _)| w)
}

/// What a command printed, for the dry run's archiver (`DryRestore`): its
/// standard output as logged (the archiver's status lines but the last
/// left out) and its standard error.
type Printed = (String, String);

/// `run_cmd_json`, with what the command printed.  OWN_GROUP: the command
/// in a process group of its own (J7); without it, in load's, as the dry
/// run's bare archiver is (`dry_stage`): a kill of load's group (bko-rescue
/// quitting a dry run) takes it too, and the stop's SIGINT goes to its pid.
fn run_cmd_json_out(
    c: &Cmd,
    log: &mut Option<std::fs::File>,
    sys: &Sys,
    ev: &mut Events<'_>,
    at: &At,
    own_group: bool,
) -> Result<(Vec<String>, Printed), StepFail> {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    log_line(log, &logged_shell(c));
    if c.is_note() {
        return Ok((Vec::new(), Printed::default()));
    }
    if c.check.is_some() {
        return read_back(c, log, sys)
            .map(|w| (w, Printed::default()))
            .map_err(StepFail::of_text);
    }
    if let Some(path) = &c.write {
        return write_file(path, c.stdin.as_deref().unwrap_or(""), c.private)
            .map(|()| (Vec::new(), Printed::default()))
            .map_err(StepFail::of_text);
    }
    let prog = &c.argv[0];
    // The repository's secrets, as in `run_cmd_on`.
    let given = Given::to(c, ev.secrets.as_ref()).map_err(StepFail::of_text)?;
    let no_thread = |e| StepFail::of_text(no_thread(prog, &e));
    let (tx, rx) = std::sync::mpsc::channel::<Piece>();
    let feeder = feed(c).map_err(no_thread)?;
    let out_r = reader(false, tx.clone()).map_err(no_thread)?;
    let err_r = reader(true, tx).map_err(no_thread)?;
    // An sftp repository's ssh masters ended when it is done, however
    // (crate::sftp::Masters): dropped after the wait below.
    let masters = crate::sftp::Masters::for_env(&c.env);
    let mut cmd = Command::new(prog);
    no_repo_vars(c, &mut cmd);
    masters.set(&mut cmd);
    cmd.args(given.args(c))
        .env("LC_ALL", "C")
        .envs(c.env.iter().map(|(k, v)| (k, v)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    key_step_env(c, &mut cmd);
    given.set(&mut cmd);
    // The archiver's thread cap, when the step has one (archcap.rs).
    super::archcap::pin(&mut cmd, &c.env);
    // No prompt can be answered: nothing reads a terminal's input.
    cmd.stdin(if c.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    // A group of its own (its pgid its pid), so the stop's SIGINT reaches
    // the archiver inside an `sh -c` too (J7).
    if own_group {
        cmd.process_group(0);
    }
    // SIGINT and SIGHUP at their defaults in the child (an ignored one,
    // from nohup or a script's background job, would be inherited; the
    // caught ones go back to their defaults at exec).
    // SAFETY: the closure runs in the child between fork and exec and only
    // calls signal(2), which is async-signal-safe; it touches no memory of
    // the parent's and takes no lock.
    unsafe {
        cmd.pre_exec(|| {
            crate::sys::sigint_to_default();
            Ok(())
        });
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| StepFail::of_text(format!("{prog}: {e}")))?;
    let pgid = i32::try_from(child.id()).unwrap_or(0);
    // What the stop's SIGINT and a panic's SIGKILL go to: the child's
    // group, or the child alone when it is in load's.
    let target = if own_group { -pgid } else { pgid };
    hook::note(|h| h.child = (pgid > 0).then_some(target));
    let feeder = feeder.map(|f| f.with(child.stdin.take()));
    out_r.with(child.stdout.take());
    err_r.with(child.stderr.take());
    let stage = at.stage.name();
    // Each stream's line not ended yet, and how many of the two are open.
    let mut rest = [Vec::new(), Vec::new()];
    let mut open = rest.len();
    // When the child was seen to have ended.
    let mut ended: Option<Instant> = None;
    let mut silence = Silence::new();
    let mut disks = Watched::new(sys, &ev.targets, c.archiver);
    // Standard output's lines in order, each marked when it is one of the
    // archiver's status lines; standard error as it came.
    let mut stdout: Vec<(Vec<u8>, bool)> = Vec::new();
    let mut stderr: Vec<u8> = Vec::new();
    let mut warnings = 0usize;
    // The newest status not yet sent, and when the last was.
    let mut pending: Option<(Option<u64>, Option<u64>, Option<u64>)> = None;
    let mut sent: Option<Instant> = None;
    let mut signalled = false;
    let t0 = Instant::now();
    let (part, parts) = at.part.unwrap_or((1, 1));
    let progress = |ev: &mut Events<'_>,
                    (bytes, total, secs): (Option<u64>, Option<u64>, Option<u64>),
                    errors: usize| {
        ev.emit(
            jsonout::event("progress")
                .set("stage", stage)
                .set("n", at.n)
                .set("part", part)
                .set("parts", parts)
                .set("bytes", bytes)
                .set("total_bytes", total)
                .set("secs", secs.unwrap_or_else(|| t0.elapsed().as_secs()))
                .set("errors", errors)
                .build(),
        );
    };
    while open > 0 {
        let line = match rx.recv_timeout(DRAIN_POLL) {
            Ok((is_err, p)) => {
                silence.broken();
                open -= usize::from(p.is_none());
                line_of(&mut rest[usize::from(is_err)], p)
                    .map(|l| (is_err, if is_err { given.scrub(l) } else { l }))
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        match line {
            Some((false, l)) => {
                let st = if c.archiver {
                    jsonout::archiver_status(&String::from_utf8_lossy(&l))
                } else {
                    None
                };
                if st.is_some() {
                    pending = st;
                    // Only the last status line is logged: an earlier one's
                    // text needn't be kept (a long copy writes one a second).
                    if let Some(prev) = stdout.iter_mut().rev().find(|(_, s)| *s) {
                        prev.0 = Vec::new();
                    }
                }
                stdout.push((l, st.is_some()));
            }
            Some((true, l)) => {
                if c.archiver {
                    if let Some((text, item)) =
                        jsonout::archiver_warning(&err_redacted(&l))
                    {
                        warnings += 1;
                        ev.emit(
                            jsonout::event("warning")
                                .set("stage", stage)
                                .set("n", at.n)
                                .set("source", "archiver")
                                .set("text", jsonout::clipped(&text, 4096))
                                .set("item", item)
                                .build(),
                        );
                    }
                }
                stderr.extend_from_slice(&l);
            }
            None => {}
        }
        if let Some(text) = disks.gone() {
            log_line(log, &text);
            ev.emit(
                jsonout::event("warning")
                    .set("stage", stage)
                    .set("n", at.n)
                    .set("source", "cmd")
                    .set("text", text)
                    .set("item", Value::Null)
                    .set("now", true)
                    .build(),
            );
        }
        if let Some(p) = pending {
            if sent.is_none_or(|t| t.elapsed() >= progress_every(t0.elapsed())) {
                progress(ev, p, warnings);
                pending = None;
                sent = Some(Instant::now());
            }
        }
        // To the archiver's own process group (or the archiver alone, in
        // load's group), never load's: load, which takes SIGINT as a stop
        // under --json, never gets this one.
        if ev.stop_asked() && c.archiver && !signalled && pgid > 0 && ended.is_none() {
            signalled = crate::sys::send_signal(target, crate::sys::SIGINT);
            let whom = if own_group {
                "the archiver's process group"
            } else {
                "the archiver"
            };
            log_line(log, &format!("STOPPING: SIGINT to {whom} {pgid}"));
        }
        if let Some(t) = ended {
            // (SIGINT ends an archiver's shell at once, and the archiver
            // when it has cleaned up: one still there is waited for.)
            let cleaning_up = signalled && crate::sys::send_signal(target, 0);
            if !cleaning_up && drained(t, &silence) {
                break;
            }
        } else if let Ok(Some(_)) = child.try_wait() {
            // (Its group's number may be another's from here on.)
            hook::note(|h| h.child = None);
            ended = Some(Instant::now());
        } else if let Some(secs) = silence.due() {
            log_line(log, &silent_text(c, secs));
            ev.emit(
                jsonout::event("silent")
                    .set("stage", stage)
                    .set("n", at.n)
                    .set("secs", secs)
                    .build(),
            );
        }
    }
    let [out_rest, err_rest] = rest;
    stdout.push((out_rest, false));
    stderr.extend(given.scrub(err_rest));
    let waited = child.wait();
    hook::note(|h| h.child = None);
    let status = waited.map_err(|e| StepFail::of_text(format!("{prog}: {e}")))?;
    let unfed = fed_error(feeder);
    // The last status always.
    if let Some(p) = pending {
        progress(ev, p, warnings);
    }
    let last = stdout.iter().rposition(|(_, st)| *st);
    let mut kept = Vec::new();
    for (i, (l, st)) in stdout.iter().enumerate() {
        if !st || Some(i) == last {
            kept.extend_from_slice(l);
        }
    }
    // As logged only: the figures are read from it as it came.
    log_line(log, &String::from_utf8_lossy(&given.scrub(kept.clone())));
    let kept = String::from_utf8_lossy(&kept).into_owned();
    log_line(log, &String::from_utf8_lossy(&stderr));
    let err = err_redacted(&stderr);
    let tail = stderr_tail(&err);
    let facts = FailFacts {
        status: status.code(),
        signal: status.signal(),
        tail: tail.iter().map(ToString::to_string).collect(),
    };
    if signalled {
        return Err(StepFail {
            text: format!("{prog} stopped on request ({status})"),
            facts,
            stopped: true,
        });
    }
    if status.success() {
        // A failed write matters only when the exit doesn't say more.
        if let Some(e) = unfed {
            return Err(StepFail {
                text: format!("{prog}: writing its input: {e}"),
                facts,
                stopped: false,
            });
        }
        let warned = if c.warns {
            err.lines()
                .filter(|l| l.contains("warning:"))
                .map(str::to_string)
                .collect()
        } else {
            Vec::new()
        };
        Ok((warned, (kept, err)))
    } else {
        let text = failed_text(c, &prog, &status, &err, &tail);
        Err(StepFail {
            text,
            facts,
            stopped: false,
        })
    }
}

/// How long `progress` events wait after the last one, ELAPSED into the
/// command (from its own start): a second for the first hour, then 5 s, so
/// a 20-hour copy writes ~3.3 MiB of them (holt-json.md, open question 7).
/// The last status line is sent whatever the wait.
fn progress_every(elapsed: Duration) -> Duration {
    if elapsed < Duration::from_secs(3600) {
        Duration::from_secs(1)
    } else {
        Duration::from_secs(5)
    }
}

// ---- the dry run's archiver (holt-json.md, open question 5) --------------

/// Where the dry run's archiver restores to: an empty directory of load's
/// own, made for it and removed after.  rustic-bko's `restore --dry-run`
/// makes its destination when it isn't there (`LocalDestination::new`,
/// 0.12.0+backotter.7) and compares it with the snapshot, so it is never
/// given the target: in RAM, it compares with nothing, and gives the
/// figures of a restore into new file systems.  One per run
/// (`dry-restore.PID`): two dry runs at once never share it.
fn dry_dest() -> String {
    format!("{RUN_DIR}/{DRY_DEST_PREFIX}{}", std::process::id())
}

/// `dry_dest`'s name but its pid.
const DRY_DEST_PREFIX: &str = "dry-restore.";

/// The empty destinations of dry runs that were killed (their pid gone),
/// and the fixed `dry-restore` of older bko-holts, removed from RUN (load's
/// RUN_DIR): only an empty one goes (remove_dir), never through a link.
fn clear_dead_dry_dests(run: &std::path::Path) {
    let _ = std::fs::remove_dir(run.join("dry-restore"));
    let Ok(rd) = std::fs::read_dir(run) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.strip_prefix(DRY_DEST_PREFIX))
            .and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        if pid != std::process::id() && !crate::sys::process_alive(pid) {
            let _ = std::fs::remove_dir(e.path());
        }
    }
}

/// The dry run's form of step C, a command of the restore stage STAGE
/// whose archiver is ARCHIVER: for the restore's own archiver command (C
/// tagged `archiver`, its argv ARCHIVER's own, or the msdosfs wrapper's
/// `sh -c SCRIPT sh ARCHIVER ...`), that archiver alone, read-only:
/// `--dry-run --no-cache` before `restore`; the wrapper's script left out
/// (it writes `RUN_DIR/restore.err`, and a dry run sets no metadata for it
/// to excuse); a `--glob-file` the stage would write given as its
/// `--glob`s, after the others as the archiver reads them; the destination
/// DEST.  None for every other step, the `restore --help` check and a
/// shared snapshot's script (its btrfs commands write) included.  The plan
/// (its text, its document, `plan_sha256`) is unchanged.
fn dry_archiver_cmd(c: &Cmd, archiver: &str, stage: &[Cmd], dest: &str) -> Option<Cmd> {
    if !c.archiver || asks_restore_help(c) || c.write.is_some() || c.check.is_some() {
        return None;
    }
    let argv: &[String] = match c.argv.as_slice() {
        [a, ..] if a == archiver => &c.argv,
        [sh, dash_c, _, zero, a, ..]
            if sh == "sh" && dash_c == "-c" && zero == "sh" && a == archiver =>
        {
            &c.argv[4..]
        }
        _ => return None,
    };
    let at = restore_at(argv)?;
    // The snapshot and the destination, last.
    if argv.len() < at + 3 {
        return None;
    }
    let mut out: Vec<String> = argv[..at].to_vec();
    out.extend(["--dry-run".into(), "--no-cache".into()]);
    let mut opts: Vec<String> = Vec::new();
    let mut from_files: Vec<String> = Vec::new();
    let mut words = argv[at..argv.len() - 2].iter();
    while let Some(w) = words.next() {
        if w == "--glob-file" {
            let file = words.next()?;
            let text = stage
                .iter()
                .find(|x| x.write.as_deref() == Some(file.as_str()))
                .and_then(|x| x.stdin.as_deref())?;
            for g in text.lines() {
                from_files.extend(["--glob".into(), g.to_string()]);
            }
        } else {
            opts.push(w.clone());
        }
    }
    out.extend(opts);
    out.extend(from_files);
    out.push(argv[argv.len() - 2].clone());
    out.push(dest.to_string());
    Some(Cmd {
        argv: out,
        env: c.env.clone(),
        why: c.why.clone(),
        archiver: true,
        repo: c.repo.clone(),
        ..Cmd::default()
    })
}

/// Where ARGV's `restore` subcommand is: after the archiver and the
/// global options commands.rs puts before it (`-P PROFILE`, `--repository
/// REPO`, `--password-file FILE`, `--json-progress`, `--progress-interval
/// I`, `--no-progress`), so a repository or password file named `restore`
/// is never taken for it.  None when the word there isn't `restore`, or
/// an option is one load never gives.
fn restore_at(argv: &[String]) -> Option<usize> {
    let mut i = 1;
    while let Some(w) = argv.get(i) {
        match w.as_str() {
            "-P" | "--repository" | "--password-file" | "--progress-interval" => i += 2,
            "--json-progress" | "--no-progress" => i += 1,
            "restore" => return Some(i),
            _ => return None,
        }
    }
    None
}

/// What the dry run's archiver said it would restore (holt-json.md,
/// `stage_done`'s `would_restore`): its `Files:  N to restore` and `Dirs:
/// N to restore` lines on standard output, and its `total restore size:
/// SIZE` on standard error (rounded as rustic-bko prints it, to a tenth
/// of its unit), summed over the runs.
#[derive(Debug, Default, Clone, PartialEq)]
struct DryRestore {
    files: Option<u64>,
    dirs: Option<u64>,
    bytes: Option<u64>,
    size: Vec<String>,
    /// The archiver commands run, and those left as `would`.
    ran: usize,
    not_run: usize,
}

impl DryRestore {
    /// One run's PRINTED output added.
    fn add(&mut self, (out, err): &Printed) {
        let count = |text: &str, head: &str| {
            text.lines().find_map(|l| {
                let rest = l.trim().strip_prefix(head)?.trim_start();
                let (n, tail) = rest.split_once(' ')?;
                tail.starts_with("to restore")
                    .then(|| n.parse::<u64>().ok())?
            })
        };
        let sum = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (Some(a), Some(b)) => Some(a.saturating_add(b)),
            (a, None) => a,
            (None, b) => b,
        };
        self.ran += 1;
        self.files = sum(self.files, count(out, "Files:"));
        self.dirs = sum(self.dirs, count(out, "Dirs:"));
        let size = err.lines().find_map(|l| {
            let l = jsonout::strip_ansi(l);
            l.split_once("total restore size: ")
                .map(|(_, s)| s.trim().to_string())
        });
        if let Some(sz) = size {
            self.bytes = sum(self.bytes, size_bytes(&sz));
            self.size.push(sz);
        }
    }

    fn to_json(&self) -> Value {
        Obj::new()
            .set("files", self.files)
            .set("dirs", self.dirs)
            .set("bytes", self.bytes)
            .set(
                "size",
                (!self.size.is_empty()).then(|| self.size.join(" + ")),
            )
            .set("ran", self.ran)
            .set("not_run", self.not_run)
            .build()
    }
}

/// A size as rustic-bko prints it (`bytesize`: `293.0 KiB`, `12 B`) in
/// bytes; None for anything else.
fn size_bytes(text: &str) -> Option<u64> {
    let (n, unit) = text.trim().split_once(' ')?;
    let mult: u64 = match unit {
        "B" => 1,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        "TiB" => 1 << 40,
        "PiB" => 1 << 50,
        "EiB" => 1 << 60,
        "kB" | "KB" => 1_000,
        "MB" => 1_000_000,
        "GB" => 1_000_000_000,
        "TB" => 1_000_000_000_000,
        "PB" => 1_000_000_000_000_000,
        _ => return None,
    };
    // Tenths, in integers: no float's rounding.
    let (whole, frac) = n.split_once('.').unwrap_or((n, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || frac.len() > 3
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let scale = 10u64.pow(u32::try_from(frac.len()).ok()?);
    let fixed = whole
        .parse::<u64>()
        .ok()?
        .checked_mul(scale)?
        .checked_add(if frac.is_empty() {
            0
        } else {
            frac.parse::<u64>().ok()?
        })?;
    u64::try_from(u128::from(fixed) * u128::from(mult) / u128::from(scale)).ok()
}

/// The failure code of step C in stage S, failed as F.
fn failure_code(c: &Cmd, s: Stage, f: &StepFail, sys: &Sys) -> FailureCode {
    if c.check.is_some() {
        return FailureCode::ReadbackFailed;
    }
    if c.write.is_some() {
        return FailureCode::WriteFailed;
    }
    // The archiver's own failure, which running it again may cure; but not
    // the check that it has the restore options a layout needs (its
    // `restore --help`), which only a newer archiver passes.
    if c.archiver && !asks_restore_help(c) {
        return FailureCode::ArchiverFailed;
    }
    let prog = jsonout::program_of(c).unwrap_or_default();
    // cryptsetup's exit 2 is "no key available with this passphrase": in
    // assemble, only a kept header's open can meet it (every other
    // container is opened with the key it was just made with).
    if prog == "cryptsetup"
        && s == Stage::Assemble
        && c.argv.iter().any(|a| a == "open" || a == "luksOpen")
        && f.facts.status == Some(2)
    {
        return FailureCode::WrongPassphrase;
    }
    // The open stage's `cryptsetup open`, inside its guard (load/open.rs):
    // its exit is the script's.
    if s == Stage::Open
        && prog == "sh"
        && c.argv.get(2).is_some_and(|x| x.contains("|| cryptsetup open "))
        && f.facts.status == Some(2)
    {
        return FailureCode::WrongPassphrase;
    }
    // A step that writes UEFI variables on a machine that can't.
    if writes_efi_vars(c) && jsonout::efivars_here(sys) == Some(false) {
        return FailureCode::EfiVars;
    }
    FailureCode::CmdFailed
}

/// Whether step C writes UEFI variables: efibootmgr, or a grub-install
/// (grub2-install) for an EFI target (`--target=*-efi`) without
/// --no-nvram.  A BIOS grub-install, and an EFI one with --no-nvram (as
/// every one load builds), write none: their failure is `cmd_failed`'s.  The
/// program may stand anywhere in argv (after `chroot DIR`, or as the
/// arguments of `GRUB_BIOS_NILFS2`'s wrapper); a program named only inside
/// an `sh -c` script isn't looked for (no step load builds has one).
fn writes_efi_vars(c: &Cmd) -> bool {
    let named = |progs: &[&str]| {
        c.argv
            .iter()
            .any(|a| progs.contains(&a.rsplit('/').next().unwrap_or(a)))
    };
    if named(&["efibootmgr"]) {
        return true;
    }
    let efi_target = c.argv.iter().enumerate().any(|(i, a)| {
        let t = match a.strip_prefix("--target=") {
            Some(t) => Some(t),
            None if a == "--target" => c.argv.get(i + 1).map(String::as_str),
            None => None,
        };
        t.is_some_and(|t| t.ends_with("-efi"))
    });
    named(&["grub-install", "grub2-install"])
        && efi_target
        && !c.argv.iter().any(|a| a == "--no-nvram")
}

/// Whether step C is the check of the archiver's restore options (its
/// `restore --help`, commands.rs's for btrfs's snapshots and aliases).
fn asks_restore_help(c: &Cmd) -> bool {
    c.argv.iter().any(|a| a.contains(" restore --help > "))
}

/// What a copy that left files without contents says to do.
const CHECK_REPO: &str = "\n    To find what is damaged in the repository, run `rustic-bko check --read-data` on it.";

/// The same where the repository went away in the middle (its drive pulled
/// out, the network down): nothing says it is damaged.
const REPO_GONE: &str = "\n    The repository didn't answer any more: its drive was pulled out, or the network is down. Once it is back (mounted again where it was), run the restore stage again: it copies only what is missing.";

/// After a copy that failed: the plan's mount points (status's mount row;
/// on some systems --target itself is none) aren't all mounted any more,
/// though they were as the copy began.  FreeBSD unmounts a UFS whose disk stops
/// answering (pulled out, or a bad block under a directory), and the
/// archiver goes on into the empty directory: this system's own memory.
fn target_gone(layout: &Layout, opts: &Options, sys: &Sys) -> Option<String> {
    let (st, _) = state_of(layout, opts, sys, Stage::Mount);
    if !matches!(st, State::NotDone | State::Partly) {
        return None;
    }
    Some(format!(
        "\n    The target disk failed, or was pulled out, in the middle of the copy: its file systems aren't mounted any more. `dmesg` may say more. What was copied after that is in this system's own {}: check the disk, restart this system, then start again.",
        opts.target
    ))
}

/// Close's read-back after a stop before everything was made: close's row
/// (STATE, WHY) says only that things aren't made, never that anything is
/// open ("not made: ..." is its word for that alone, and nothing at all where
/// not even the partition table is made), and FORMAT, format's
/// row as close began, says the making wasn't done either.  Close then did
/// its part.  A "not made" where format read done stays close's failure
/// (A14, r2stacks-2), and so does one after a copy began (COPY_BEGAN:
/// restore.started is there, which the partition stage removes): a stop
/// before format never got that far, and a full run's real close failure
/// isn't turned into 0 and advice to erase (audit review P-4).
fn closed_before_made(state: State, why: &str, format: State, copy_began: bool) -> bool {
    state == State::NotDone
        && (why.is_empty() || why.starts_with("not made: "))
        && matches!(format, State::NotDone | State::Partly)
        && !copy_began
}

fn state_of(layout: &Layout, opts: &Options, sys: &Sys, s: Stage) -> (State, String) {
    let (rows, _) = status::rows(layout, opts, sys);
    // open's read-back is assemble's row: every node there, every pool in.
    let s = if s == Stage::Open { Stage::Assemble } else { s };
    rows.into_iter()
        .find(|r| r.0 == s)
        .map_or((State::Unknown, String::new()), |r| (r.1, r.2))
}

/// What runs one step: a test's stand-in.
type Runner<'a> = &'a dyn Fn(&Cmd, &mut Option<std::fs::File>, &Sys) -> Result<Vec<String>, String>;

/// The writing stages STAGES, as OPTS asks for them: the exit status, the
/// text standard output would print, and standard error.  Under --json each
/// command runs as `run_cmd_json` runs it, but no event is written (exec's
/// own tests read the text).
pub fn run(layout: &Layout, opts: &Options, sys: &Sys, stages: &[Stage]) -> (u8, String, String) {
    let never = || false;
    let step: Step<'_> = if opts.json { &run_cmd_json } else { &run_text };
    run_core(layout, opts, sys, stages, step, &mut Events::none(&never))
}

/// `load ... --json` with a writing stage (holt-json.md, "bko-holt-events"):
/// run, each event written to SINK as it happens, stopped between commands
/// once SIGTERM, SIGHUP or SIGINT has come (`crate::sys::catch_stop_signals`,
/// the first one's name in `stopping`).  Standard output is
/// the events alone: the text is dropped.
pub fn json_run(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    stages: &[Stage],
    sink: &mut dyn FnMut(&str),
) -> (u8, String, String) {
    let stop = crate::sys::stop_taken;
    // A dry run under the lock, on the host itself: its restore stage
    // runs the archiver read-only (holt-json.md, open question 5).
    let dry = !opts.commit && opts.sysroot.is_none() && jsonout::no_commit().is_some();
    let mut ev = Events::to(sink, &stop)
        .named(crate::sys::stop_signal_name)
        .dry_archiver(dry);
    let (code, _, err) = run_core(layout, opts, sys, stages, &run_cmd_json, &mut ev);
    (code, String::new(), err)
}

/// run, each step run by STEP.  `RUN_DIR`'s own files (the log, boot.done,
/// the copy marks, the partition records) are SYS's: with --commit SYS is
/// the host's (--sysroot is refused), so they are `RUN_DIR`'s; in a test,
/// the test's tree.
pub(crate) fn run_with(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    stages: &[Stage],
    step: Runner<'_>,
) -> (u8, String, String) {
    let never = || false;
    run_core(
        layout,
        opts,
        sys,
        stages,
        &|c, log, sys, _, _| step(c, log, sys).map_err(StepFail::of_text),
        &mut Events::none(&never),
    )
}

/// The writing run, each step run by STEP, its events to EV.
/// `RUN_DIR/keys` wiped (holt-json.md's open question 25): each regular
/// file in it overwritten with zeros to its length, then the whole
/// directory removed; a symbolic link is removed, never followed.  Gone
/// already is done.
fn wipe_run_keys(sys: &Sys) -> Result<(), String> {
    fn zero_in(dir: &std::path::Path) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            match std::fs::symlink_metadata(&p) {
                Ok(m) if m.is_dir() => zero_in(&p),
                Ok(m) if m.is_file() => zero_file(&p, m.len()),
                _ => {}
            }
        }
    }
    let name = format!("{RUN_DIR}/keys");
    let dir = sys.p(&name);
    match std::fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{name}: {e}")),
        Ok(m) if !m.is_dir() => std::fs::remove_file(&dir).map_err(|e| format!("{name}: {e}")),
        Ok(_) => {
            zero_in(&dir);
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{name}: {e}"))
        }
    }
}

/// The regular file P overwritten with zeros to its length LEN, best
/// effort (its removal is what counts); the caller saw it was one.
fn zero_file(p: &std::path::Path, len: u64) {
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(p) {
        let zeros = [0u8; 4096];
        let mut left = len;
        while left > 0 {
            let n = usize::try_from(left.min(4096)).unwrap_or(4096);
            if f.write_all(&zeros[..n]).is_err() {
                break;
            }
            left -= n as u64;
        }
        let _ = f.sync_data();
    }
}

/// `--wipe-secret FILE` (holt-json.md's open question 25): the caller's
/// key and password files, wiped with `RUN_DIR/keys` by the same step,
/// so they are gone before anything runs from the restored system, not
/// only once the caller has read `keys_done`.  A regular file is zeroed,
/// then removed; a symbolic link is removed, never followed; one gone
/// already is done; anything else (a directory, a device) fails the
/// step, so the boot stage stops before its chroot.
fn wipe_secret_files(sys: &Sys, files: &[String]) -> Result<(), String> {
    for f in files {
        let p = sys.p(f);
        match std::fs::symlink_metadata(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("--wipe-secret {f}: {e}")),
            Ok(m) if m.is_file() => {
                zero_file(&p, m.len());
                std::fs::remove_file(&p).map_err(|e| format!("--wipe-secret {f}: {e}"))?;
            }
            Ok(m) if m.file_type().is_symlink() => {
                std::fs::remove_file(&p).map_err(|e| format!("--wipe-secret {f}: {e}"))?;
            }
            Ok(_) => {
                return Err(format!(
                    "--wipe-secret {f}: not a regular file, so bko-holt doesn't wipe it"
                ));
            }
        }
    }
    Ok(())
}

/// Whether the archiver runs in stage S from its step FROM on, or in one of
/// the run's STAGES after S.
fn archiver_ahead(built: &Built, stages: &[Stage], s: Stage, from: usize) -> bool {
    let later = stages.iter().skip_while(|t| **t != s).skip(1);
    let mut later = later.flat_map(|t| built.stage(*t));
    built.stage(s)[from..].iter().any(|c| c.archiver) || later.any(|c| c.archiver)
}

/// Whether C is bko-holt's step VERB for the lists on the btrfs's (load/snapshots.rs).
fn is_list(c: &Cmd, verb: &str) -> bool {
    c.argv.windows(2).any(|w| w[0] == snapshots::VERB && w[1] == verb)
}

/// The `--wipe-secret` files go, as in boot's key step (`Cmd::keys_wipe`), once the
/// snapshots stage needs them no more, at its step N, where this run had no boot stage
/// before it; and `keys_done` says so.  (A stage that is skipped or refused leaves them.)
/// The line for standard error, if one stays.
fn wipe_after_boot(
    opts: &Options,
    sys: &Sys,
    ev: &mut Events<'_>,
    log: &mut Option<std::fs::File>,
    n: usize,
) -> String {
    for f in &opts.wipe_secrets {
        log_line(log, &format!("wipe {f} (--wipe-secret)"));
    }
    let wiped = wipe_secret_files(sys, &opts.wipe_secrets);
    let stage = Stage::Snapshots.name();
    ev.emit(jsonout::event("keys_done").set("stage", stage).set("n", n).build());
    let Err(why) = wiped else { return String::new() };
    log_line(log, &format!("WARNING: {why}"));
    format!("bko-holt load: {stage}: WARNING: {why}\n")
}

/// What `run_core` returns where it fails with TEXT: after ERR, which has the
/// warnings of the commands before, as the terminal gets them only from here.
fn fail_with(out: String, err: String, text: &str) -> (u8, String, String) {
    (EXIT_FAILED, out, err + &format!("bko-holt load: {text}\n"))
}

fn run_core(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    stages: &[Stage],
    step: Step<'_>,
    ev: &mut Events<'_>,
) -> (u8, String, String) {
    let t0 = Instant::now();
    let mut out = String::new();
    let mut err = String::new();
    let commit_ok = opts.sysroot.is_none() && sys.privileged;
    // For the panic hook's own `start`, should a panic come before ours.
    hook::note(|h| {
        h.commit = opts.commit;
        h.layout = Some((
            layout.str_at(&["host", "hostname"]).map(str::to_string),
            layout.str_at(&["generated"]).map(str::to_string),
        ));
    });
    // Refused before the checks while another load holds the lock (J8): the
    // shell is one key away from a detached load.
    if !opts.json && opts.commit {
        if let Some(holder) = lock_holder(sys) {
            return fail_with(out, err, &lock_held_text(holder));
        }
    }
    // A --commit run takes the lock before its checks, so they read disks
    // no other load is writing.  In text mode too: two of them on one
    // target, started from two terminals, wiped and wrote into each other.
    let lock = (opts.commit && commit_ok).then(|| Lock::take(sys));
    let p = plan::check(layout, opts, sys);
    // (--only has asked for it: there it says that there is nothing to do.)
    let has = |s: &Stage| opts.only.is_some() || !snapstage::is_absent(*s, &p.built);
    let stages: Vec<Stage> = stages.iter().copied().filter(has).collect();
    let stages = &stages[..];
    let counts: Vec<(&str, usize)> = stages
        .iter()
        .map(|s| (s.name(), p.built.stage(*s).len()))
        .collect();
    ev.emit(jsonout::start_event(
        layout,
        opts,
        &counts,
        p.json.as_ref().map(|f| f.plan_sha256.as_str()),
    ));
    hook::note(|h| h.started = true);
    let log_path = opts.commit.then(|| format!("{RUN_DIR}/log/load.log"));
    let log_at = log_path.as_deref();
    match lock {
        Some(Ok(l)) => ev.lock = Some(l),
        Some(Err(LockErr::Held(holder))) => {
            let text = lock_held_text(holder);
            ev.fail(
                jsonout::failed_event(
                    None,
                    None,
                    FailureCode::LockHeld,
                    None,
                    &FailFacts::default(),
                    &text,
                    None,
                )
                .set("pid", holder),
                t0,
            );
            return fail_with(out, err, &text);
        }
        Some(Err(LockErr::Io(text))) => {
            ev.fail(
                jsonout::failed_event(
                    None,
                    None,
                    FailureCode::WriteFailed,
                    None,
                    &FailFacts::default(),
                    &text,
                    None,
                ),
                t0,
            );
            return fail_with(out, err, &text);
        }
        None => {}
    }
    if !p.problems.is_empty() {
        for x in &p.problems {
            err += &format!("bko-holt load: {x}\n");
        }
        err += "bko-holt load: nothing was written; `bko-holt load LAYOUT ...` without a stage shows the whole plan\n";
        ev.emit(
            jsonout::event("problems")
                .set("problems", p.problems.to_json())
                .set("exit", EXIT_PLAN_PROBLEMS)
                .build(),
        );
        ev.end(EXIT_PLAN_PROBLEMS, false, t0);
        return (EXIT_PLAN_PROBLEMS, out, err);
    }
    if opts.commit && !commit_ok {
        let why = if opts.sysroot.is_some() {
            "with --sysroot"
        } else {
            "except as root"
        };
        let text = format!("--commit can't write {why}");
        ev.fail(
            jsonout::failed_event(
                None,
                None,
                FailureCode::CommitRefused,
                None,
                &FailFacts::default(),
                &text,
                None,
            ),
            t0,
        );
        return fail_with(out, err, &text);
    }
    let mut log = None;
    if opts.commit {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let _ = mkdir_private(&sys.p(RUN_DIR));
        let _ = mkdir_private(&sys.p(&format!("{RUN_DIR}/log")));
        let log_path = sys.p(&format!("{RUN_DIR}/log/load.log"));
        log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&log_path)
            .ok();
        let _ = std::fs::set_permissions(&log_path, std::fs::Permissions::from_mode(0o600));
        log_line(
            &mut log,
            &format!(
                "==== bko-holt load {} {:?}",
                env!("CARGO_PKG_VERSION"),
                plan::args_shown(&std::env::args().collect::<Vec<_>>())
            ),
        );
    }
    // The plan's notes, in text mode, before the first stage (audit b5
    // text-commit-notes): a run straight from the plan's "To run it" line,
    // or a rerun, showed none of them, and a WARNING among them can be the
    // only word that a partition won't come back.  Under --json the plan
    // document has them, and a --commit needs its hash (--expect-plan).
    // The WARNINGs are said again on stderr at the end.
    // (Scrubbed as the plan's text is: plan::render.)
    // Then each fitted disk's own notes, which the plan says under "Fit"
    // (A36's XFS made of two groups, among others), as "SRC -> TARGET,
    // fitted: ..." (audit list A 9).  They stay out of `p.notes`, so the
    // plan's text and hash are as they were.
    let fit_notes = p
        .fit
        .disks
        .iter()
        .filter(|_| opts.fitting())
        .flat_map(|d| {
            d.notes
                .iter()
                .map(move |n| format!("{} -> {}, fitted: {n}", d.disk, d.target))
        });
    let scrubbed = |x: String| {
        crate::redact::scrub_passwords(&crate::redact::scrub_recovery_keys(&x)).into_owned()
    };
    let mut note_texts: Vec<String> = if opts.json {
        Vec::new()
    } else {
        p.notes
            .iter()
            .map(|x| x.text.clone())
            .chain(fit_notes)
            .map(scrubbed)
            .collect()
    };
    if !note_texts.is_empty() {
        out += "# Notes (the plan's):\n";
        for x in &note_texts {
            out += &format!("#   - {x}\n");
            log_line(&mut log, &format!("note: {x}"));
        }
        out += "#\n";
    }
    // A stop asked for (J7): no later command or stage runs, close
    // included; `end` says so, exit 5.
    let stopped = |ev: &mut Events<'_>,
                   log: &mut Option<std::fs::File>,
                   out: String,
                   mut err: String| {
        let sig = (ev.signal)();
        log_line(
            log,
            &format!("STOPPED: on request ({sig}); nothing after this ran"),
        );
        err += &format!(
            "bko-holt load: stopped on request ({sig}): nothing after the command then running ran; the log is {RUN_DIR}/log/load.log\n"
        );
        ev.end(EXIT_STOPPED, true, t0);
        (EXIT_STOPPED, out, err)
    };
    // Once the partition stage runs on disks named with --erase, no later
    // stage is skipped as done: what status would read before them is what
    // was on the disks before the wipe (in a dry run, the old system's
    // filesystems and files, still there).  A stage the layout needs
    // nothing from is still skipped, and without --erase nothing changes.
    let mut wiped = false;
    // The marks' text (status::restore_mark_text; the copy marks add the
    // snapshot), and the options the restore's read-back reads the tree
    // with.
    let mark = status::restore_mark_text(layout, &p.mapping);
    // The target disks, by kernel name, for settle.rs's fsync.
    let disks: Vec<String> = p.mapping.pairs.iter().map(|(_, t)| t.clone()).collect();
    ev.targets.clone_from(&disks);
    let mut tree_opts = opts.clone();
    tree_opts.json = false;
    // The stages --through skipped, with what status read.
    let mut skipped: Vec<(Stage, State)> = Vec::new();
    // The snapshots that this session's stages left out, once one of this run's has
    // run: what the run says at its end, even if no mark of them can be written.
    let mut left_out: Option<Option<Missing>> = None;
    // The last stage in which one failed.
    let mut lacks_at: Option<Stage> = None;
    // The lists on the btrfs's said, as close began, that the system is complete.
    let mut is_told = false;
    // The keys' files are wiped, and `keys_done` has said so.
    let mut keys_gone = false;
    // Whether a tree of these targets was mounted as the run began.
    let mut mounts = p.system.mounts.iter();
    let mounted = mounts.any(|m| p.built.mount_points.contains(&m.target));
    for &s in stages {
        if ev.stop_asked() {
            return stopped(ev, &mut log, out, err);
        }
        // The targets aren't just emptied any more (load/keptwipe.rs), be
        // the stage skipped or not: assemble may not clear them again.
        // (Where mount is refused below, assemble is to run again.)
        let refused = s == Stage::Mount && anew::unfinished(layout, &p.mapping, sys).is_some();
        if opts.commit && !p.built.kept.is_empty() && keptwipe::ends(s, mounted) && !refused {
            if let Err(e) = forget_mark(sys, &keptwipe::emptied_marker()) {
                log_line(&mut log, &format!("FAILED: {e}"));
                ev.fail(
                    jsonout::failed_event(
                        Some(s.name()),
                        None,
                        FailureCode::WriteFailed,
                        None,
                        &FailFacts::default(),
                        &e,
                        log_at,
                    ),
                    t0,
                );
                return fail_with(out, err, &format!("{}: {e}", s.name()));
            }
        }
        if snapstage::is_absent(s, &p.built) {
            let why = "every btrfs snapshot is restored with the system, or there is none";
            out += &format!("# ---- {}: nothing to do: {why}\n", s.name());
            let skip = jsonout::event("skip").set("stage", s.name());
            ev.emit(skip.set("state", "nothing").set("why", why).build());
            continue;
        }
        // --through skips what's done already; --only does what it's told.  (Once all
        // snapshots are made, and the lists of them gone, nothing could tell which is
        // whole.)
        if opts.through.is_some() || s == Stage::Snapshots {
            let (st, why) = state_of(layout, opts, sys, s);
            if st == State::Nothing || (st == State::Done && !wiped) {
                skipped.push((s, st));
                out += &format!("# ---- {}: {} already\n", s.name(), st_word(st));
                ev.emit(
                    jsonout::event("skip")
                        .set("stage", s.name())
                        .set(
                            "state",
                            if st == State::Nothing {
                                "nothing"
                            } else {
                                "done"
                            },
                        )
                        .set("why", why)
                        .build(),
                );
                continue;
            }
        }
        // Haiku sees a new table's partitions only after a restart (RT14):
        // while the restart mark names this boot, no later stage of a
        // committed run runs, whatever the run's shape (`--only format`
        // after `--only partition`, a `--through` that skipped partition as
        // done).  After the restart the same run goes on.
        // Where a boot can't be told from the next (no identity, or a mark
        // an older bko-holt left, by the clock), whether the system
        // restarted since a partition stage can't be: nothing from
        // partition on is written (fail safe: format on a table not yet
        // seen could write at the old one's extents).
        let cant_tell = match &ev.booted_at {
            Some(Err(why)) if opts.commit && s >= Stage::Partition => Some(format!(
                "this system's boots can't be told apart ({why}), so whether it restarted since partitioning can't be checked; nothing from {} on was written",
                s.name()
            )),
            Some(Ok(boot)) if opts.commit && s > Stage::Partition
                && status::partitioned_this_boot(sys, boot) == status::ThisBoot::CantTell =>
            {
                Some(format!(
                    "{} names no boot this bko-holt can tell (an older bko-holt's, by the clock), so whether this system restarted since partitioning can't be checked; nothing from {} on was written, and running this again won't change that. To go on, from the shell: run the partition stage again (`bko-holt load LAYOUT --map ... --only partition --erase TARGET --commit`: it erases the targets), restart, then go on (in bko-rescue, Resume)",
                    status::restart_marker(),
                    s.name()
                ))
            }
            _ => None,
        };
        if let Some(text) = cant_tell {
            log_line(&mut log, &format!("FAILED: {text}"));
            ev.fail(
                jsonout::failed_event(
                    Some(s.name()),
                    None,
                    FailureCode::CommitRefused,
                    None,
                    &FailFacts::default(),
                    &text,
                    log_at,
                ),
                t0,
            );
            return fail_with(out, err, &text);
        }
        if let Some(boot) = ev.boot().filter(|_| opts.commit && s > Stage::Partition) {
            if status::partitioned_this_boot(sys, &boot) == status::ThisBoot::Yes {
                let text = restart_text(s);
                log_line(&mut log, &format!("RESTART: {text}"));
                out += &format!("# Restart needed: {text}\n");
                err += &format!("bko-holt load: {text}\n");
                ev.emit(
                    jsonout::event("restart_needed")
                        .set("stage", Stage::Partition.name())
                        .set("next", s.name())
                        .set("why", text.as_str())
                        .build(),
                );
                ev.end(EXIT_RESTART, false, t0);
                return (EXIT_RESTART, out, err);
            }
        }
        let marker = crate::other::restored_marker(&layout.v);
        let no_tree = s == Stage::Boot && !sys.exists(&format!("{}/{marker}", opts.target));
        // A run without --commit that restores the files before this stage is
        // the plan of a whole restore: it goes through boot and close as it
        // does the other stages, and says what it can't see.  Under --json so
        // does `--only boot`, which a front end's dry run asks for (J11); in
        // text mode that one needs the files, as it does with --commit.
        let planned = !opts.commit && (opts.json || stages.contains(&Stage::Restore));
        let unseen = (no_tree && planned).then(|| tree_unseen_text(&opts.target, marker));
        if no_tree && !planned {
            let text = format!(
                "{}/{marker} isn't there; restore the system into {} first",
                opts.target, opts.target
            );
            ev.fail(
                jsonout::failed_event(
                    Some(s.name()),
                    None,
                    FailureCode::NoRestoredTree,
                    None,
                    &FailFacts::default(),
                    &text,
                    log_at,
                ),
                t0,
            );
            return fail_with(out, err, &format!("boot: {text}"));
        }
        // `--through` restores nothing over a system that may be in use, nor makes it
        // bootable again: that takes --only.  And before the snapshots comes what the
        // system needs to start.
        let goes_over = matches!(s, Stage::Mount | Stage::Restore | Stage::Boot)
            && opts.through.is_some_and(|t| t >= Stage::Restore);
        if opts.commit && !p.built.late.is_empty() && (goes_over || s == Stage::Snapshots) {
            let r = status::read(layout, opts, sys);
            let is_booted = { r.rows.iter() }
                .any(|r| r.0 == Stage::Boot && matches!(r.1, State::Done | State::Nothing));
            let needs_boot = s == Stage::Snapshots && !is_booted;
            let doubt = status::in_doubt(&r, sys).filter(|_| goes_over || needs_boot);
            let first = "the live system comes first, and its boot stage hasn't ended well: run that first";
            let text = doubt.map(|why| format!("{why}{IN_DOUBT}"));
            let text = text.or_else(|| needs_boot.then(|| first.into()));
            if let Some(text) = text {
                log_line(&mut log, &format!("FAILED: {text}"));
                let (code, none) = (FailureCode::CommitRefused, FailFacts::default());
                let f = jsonout::failed_event(Some(s.name()), None, code, None, &none, &text, log_at);
                ev.fail(f, t0);
                return fail_with(out, err, &format!("{}: {text}", s.name()));
            }
        }
        wiped |= s == Stage::Partition && !opts.erase.is_empty();
        let cmds = p.built.stage(s);
        out += &format!("# ---- {} ----\n", s.name());
        if let Some(text) = &unseen {
            out += &format!("# {text}\n");
        }
        if opts.commit && s == Stage::Snapshots {
            out += "# The system is complete and can start.  Now its other snapshots.\n";
        }
        ev.emit(
            jsonout::event("stage")
                .set("stage", s.name())
                .set("commands", cmds.len())
                .set_some("unseen", unseen)
                .build(),
        );
        hook::note(|h| {
            h.stage = Some(s.name());
            h.n = None;
        });
        let stage_t0 = Instant::now();
        let parts = cmds.iter().filter(|c| c.archiver).count();
        let mut part = 0;
        let mut part_of = |c: &Cmd| {
            c.archiver.then(|| {
                part += 1;
                (part, parts)
            })
        };
        if !opts.commit {
            if s == Stage::Boot && !opts.json {
                let (m, sy) = (&p.mapping, &p.system);
                let this = kept::Restore::of(layout, m, sy, &opts.target, sys);
                if let Some(text) = kept::by_hand(&this, sys) {
                    out += &format!("# WARNING: {text}\n");
                }
            }
            // (The stage's own figures leave these out too.)
            let later = match s {
                Stage::Restore if stages.contains(&Stage::Snapshots) => p.built.stage(Stage::Snapshots),
                _ => &[],
            };
            let later = later.iter().filter(|c| c.archiver && !asks_restore_help(c)).count();
            match dry_stage(
                s,
                cmds,
                later,
                opts,
                sys,
                ev,
                &mut log,
                &mut out,
                &mut part_of,
                t0,
                log_at,
            ) {
                DryEnd::Done => continue,
                DryEnd::Stopped => return stopped(ev, &mut log, out, err),
                DryEnd::Failed(e) => return (EXIT_FAILED, out, err + &e),
            }
        }
        // The plan lets a run copy another snapshot where format is to run
        // before it (`status::snapshot_problems`), and format reads done
        // after all where an md array made again gives back what it held:
        // asked again before anything is copied.  So too before a stage
        // makes anything anew (`anew::problems`): what is in an array or a
        // container shows only once that is open.  Nor is a tree mounted
        // that is older than the partition stage or that an assemble or
        // format stage didn't end with, or copied into where files are that
        // this session's load didn't copy.
        let now = plan::WouldRun {
            remaking: Vec::from_iter(matches!(s, Stage::Assemble | Stage::Format).then_some(s)),
            restore: s == Stage::Restore,
            ..Default::default()
        };
        let (m, sy, b) = (&p.mapping, &p.system, &p.built);
        let older = || anew::older(layout, m, sy, b, sys);
        let mut again = status::snapshot_problems(m, sy, &now, opts, sys);
        again.extend(anew::problems(layout, opts, sy, sys, m, b, &now));
        let mut way = "--only close before --only partition".to_string();
        let not = match s {
            Stage::Mount => {
                let unfinished = anew::unfinished_problem(layout, opts, sy, sys, m, b);
                let older = || older().map(|node| anew::older_problem(&node));
                let (x, run) = match unfinished {
                    Some((x, run)) => (Some(x), run),
                    None => (older(), "--only format".into()),
                };
                again.extend(x);
                way = run;
                if again.is_empty() && !b.late.is_empty() {
                    again.extend(snapstage::hibernated(layout, opts, sys));
                    way = "this again then".into();
                }
                "mounted"
            }
            Stage::Snapshots => {
                again.extend(snapstage::hibernated(layout, opts, sys));
                way = "this again then".into();
                "made"
            }
            Stage::Restore => {
                if again.is_empty() {
                    let there = super::target::prepare(layout, opts, sys).system;
                    again = anew::copy_problems(opts, &there, sys, m, b);
                }
                // A copy into a tree that isn't mounted (mount failed, or this
                // system started again since) would go into this system's own
                // memory or disk.
                if again.is_empty() {
                    if let (State::NotDone | State::Partly, why) =
                        state_of(layout, opts, sys, Stage::Mount)
                    {
                        again.push(
                            Problem::new(
                                ProblemCode::TreeNotTargets,
                                format!(
                                    "the target's file systems aren't all mounted ({why}): the copy would go into this system's own"
                                ),
                            )
                            .with("target", opts.target.as_str()),
                        );
                        way = "--only mount first".into();
                    }
                }
                // DECISION(restore-over-own-folders): where something is still mounted over
                // the tree's /dev, /proc, /sys or /run, as by a boot stage that failed, the
                // copy is refused until close and mount have run. Alternative: unmount it
                // without asking. User, 2027-01-01.
                // (Where close would shut a container that can't be opened again, the
                // text says to unmount those places instead. The user was told of that
                // and approved it, 2027-01-01.)
                if again.is_empty() {
                    let over = over_the_tree(&opts.target, &b.mount_points, sys);
                    if !over.is_empty() {
                        let lost = !status::lost_key_problems(layout, opts, b, sys).is_empty();
                        let (x, run) = over_problem(&opts.target, &over, b, lost);
                        again.push(x);
                        way = run;
                    }
                }
                "copied"
            }
            _ => "made",
        };
        if !again.is_empty() {
            for x in &again {
                log_line(&mut log, &format!("FAILED: {x}"));
                err += &format!("bko-holt load: {x}\n");
            }
            err += &format!("bko-holt load: nothing was {not}; run {way}\n");
            ev.emit(
                jsonout::event("problems")
                    .set("problems", Problems::from(again).to_json())
                    .set("exit", EXIT_PLAN_PROBLEMS)
                    .build(),
            );
            ev.end(EXIT_PLAN_PROBLEMS, false, t0);
            return (EXIT_PLAN_PROBLEMS, out, err);
        }
        // Whether the stage's end shows that the file systems it goes on
        // with are there to stay, whoever made them (`anew::LEFT`).
        let settles = keptwipe::ends(s, mounted) && older().is_none();
        let by_hand = settles
            && matches!(s, Stage::Boot | Stage::Close)
            && anew::by_hand(layout, opts, sy, sys, m, b);
        // What load knows of what is there, as a stage that makes something
        // begins, and once it has ended, stopped or failed.  (Not where it
        // makes nothing: assemble, with partitions alone.)
        let makes = s.makes() && b.stage(s).iter().any(|c| !c.is_note());
        let mut before = makes.then(|| anew::Before::look(layout, m, sy, b, sys));
        let left_was = status::disk_marked(anew::LEFT, m, sy, sys).into_iter();
        let left_was = left_was.filter_map(|f| sys.read(&f).map(|text| (f, text)));
        let left_was: Vec<_> = left_was.collect();
        // What an earlier attempt of assemble that didn't end made and left
        // open comes down first.
        let mut began = status::AssembleBegan::default();
        let mut signal = None;
        if s == Stage::Assemble {
            // (A partition stage before it let go of the pools the plan saw.)
            let now = (!b.pools.is_empty()).then(|| super::target::prepare(layout, opts, sys));
            let is_open = |n: &str| {
                let pools = now.iter().flat_map(|now| &now.system.pools);
                n.starts_with('/') && sys.exists(n) || pools.into_iter().any(|p| p.name == n)
            };
            if let Some(was) = status::assemble_began(layout, m, sys) {
                signal = undo_assemble(b, &was.open, &is_open, step, sys, ev, &mut log);
                before = before.map(|x| x.undone(layout, m, sy, b, sys));
                began = was;
            } else {
                let nodes = b.undo.iter().flat_map(|u| &u.nodes);
                began.open.extend(nodes.filter(|n| is_open(n)).cloned());
                let whole = before.iter().flat_map(|x| &x.agreed);
                began.whole.extend(whole.cloned());
            }
        }
        let write_left = |ended: Option<bool>| {
            let Some(was) = &before else { return Ok(()) };
            let text = match ended {
                None => was.begins(s),
                Some(ended) => was.after(s, ended, layout, m, sy, b, sys),
            };
            mark_left(sys, &status::disk_marks(anew::LEFT, &text, m, sy, sys), &p)
        };
        // What load keeps for the boot stage (load/kept.rs): the restore that
        // begins, whether the mark says only since this stage began that the
        // tree may be gone, and the warnings the events don't have yet.
        let this = kept::Restore::of(layout, m, sy, &opts.target, sys);
        let doubted = std::cell::Cell::new(false);
        let mut discarded: Vec<String> = Vec::new();
        let part_way = |log: &mut Option<std::fs::File>, begun: bool| {
            if s == Stage::Format {
                // (One that stays is logged, and the next mkfs says so.)
                let _ = unmount_leftovers(s, layout, opts, sys, log);
            }
            // It left nothing half done where its first command failed and
            // changed nothing, nor opened anything (else, or after an earlier
            // attempt, it has BEGUN): what is there, a finished restore
            // maybe, is as it was, and so is what load knows of it.
            let mut nodes = b.undo.iter().flat_map(|u| &u.nodes);
            let opened = s == Stage::Assemble
                && nodes.any(|n| n.starts_with('/') && sys.exists(n) && !began.open.contains(n));
            let still = |was: &anew::Before| !opened && was.still(layout, m, sy, b, sys);
            let nothing = !begun && s != Stage::Partition && before.as_ref().is_some_and(still);
            let marked = if nothing {
                let _ = std::fs::remove_file(sys.p(&status::unfinished_marker(s)));
                let mut now = status::disk_marked(anew::LEFT, m, sy, sys).into_iter();
                let gone = now.try_for_each(|f| forget_mark(sys, &f));
                gone.and_then(|()| write_records(sys, &left_was))
            } else {
                write_left(Some(false))
            };
            let kept = if doubted.get() && before.as_ref().is_some_and(still) {
                kept::not_begun(sys)
            } else {
                Ok(())
            };
            if let Err(e) = marked.and(kept) {
                log_line(log, &format!("note: {e}"));
            }
        };
        if let Some(sig) = signal {
            part_way(&mut log, true);
            crate::sys::die_of(sig);
        }
        // Whose copy the restore stage makes, and whose is there until that
        // has written something.
        let (mut snap, mut there): (Option<String>, Option<String>) = (None, None);
        let copy_marks = |ended: bool, of: Option<&str>| {
            status::marks_of_copy(ended, layout, &p.mapping, &p.system, of, sys)
        };
        if s == Stage::Restore {
            there = status::copied_snapshot(&p.mapping, &p.system, sys).map(|(x, _)| x);
            let unnamed;
            (snap, unnamed) = status::copying(&p.mapping, &p.system, opts, sys);
            // Said here where the plan's notes didn't.
            let note = status::snapshot_note(&p.mapping, &p.system, &now, opts, sys);
            for x in note.map(|n| n.text).into_iter().chain(unnamed) {
                let x = scrubbed(x);
                if !note_texts.contains(&x) {
                    out += &format!("# {x}\n");
                    log_line(&mut log, &format!("note: {x}"));
                    note_texts.push(x);
                }
            }
        }
        log_line(&mut log, &format!("==== stage {}", s.name()));
        // A run killed in one of these, or in format, left its btrfs top
        // level (format: or its keystore) mounted; a boot stage that failed or
        // was killed, true over the restored os-prober.  Before any mark changes:
        // where one stays, this stage hasn't begun.  Close takes it off before
        // its own commands, as what is under it can't be closed before that,
        // and Start again's partition stage can't wipe it (audit r2rerun-3).
        if matches!(s, Stage::Restore | Stage::Boot | Stage::Snapshots | Stage::Close) {
            if let Err(e) = unmount_leftovers(s, layout, opts, sys, &mut log) {
                log_line(&mut log, &format!("FAILED: {e}"));
                ev.fail(
                    jsonout::failed_event(
                        Some(s.name()),
                        None,
                        FailureCode::CmdFailed,
                        None,
                        &FailFacts::default(),
                        &e,
                        log_at,
                    ),
                    t0,
                );
                return fail_with(out, err, &format!("{}: {e}", s.name()));
            }
        }
        // Assemble or format makes what the copy is in anew (a text run with
        // --erase over a finished restore, or an array again, as nothing else
        // here runs them then): this session's copy is no longer complete, so
        // status's Go on doesn't skip it (audit review P-1).
        if matches!(s, Stage::Assemble | Stage::Format) {
            let _ = std::fs::remove_file(sys.p(&status::restore_done_marker()));
            let _ = forget_mark(sys, &status::snapshots_done_marker());
        }
        // Haiku (RT14): what's on the targets from here is format's, not
        // as the partition stage left them (`status::format_began_marker`,
        // with the boot it began in).
        if let Some(boot) = ev.boot().filter(|_| s == Stage::Format) {
            let text = status::restart_mark_text(layout, &p.mapping, &boot, ev.clock_boot, &[]);
            if let Err(e) = write_mark(sys, &status::format_began_marker(), &text) {
                log_line(&mut log, &format!("FAILED: {e}"));
                ev.fail(
                    jsonout::failed_event(
                        Some(s.name()),
                        None,
                        FailureCode::WriteFailed,
                        None,
                        &FailFacts::default(),
                        &e,
                        log_at,
                    ),
                    t0,
                );
                return fail_with(out, err, &format!("format: {e}"));
            }
        }
        // A new tree needs its own boot stage.
        if s == Stage::Restore {
            let _ = std::fs::remove_file(sys.p(&status::boot_marker()));
            let _ = std::fs::remove_file(sys.p(&status::boot_started_marker()));
            // Its restored key files are new too: boot's key steps run
            // again for them.
            let _ = std::fs::remove_file(sys.p(&status::keys_done_marker()));
            // The copy begins: not complete until the stage's end (J10).
            let _ = std::fs::remove_file(sys.p(&status::restore_done_marker()));
            forget_copy(sys, &p);
            // The snapshots known to be whole are, only while they are of the
            // backup that is copied now.
            let is_id = |x: &String| snapid::is_id(x.split(':').next().unwrap_or_default());
            if there != snap || !snap.as_ref().is_some_and(is_id) {
                let _ = forget_mark(sys, &whole_snapshots());
            }
            if let Err(e) = write_records(sys, &copy_marks(false, snap.as_deref())) {
                if opts.json {
                    log_line(&mut log, &format!("FAILED: {e}"));
                    ev.fail(
                        jsonout::failed_event(
                            Some(s.name()),
                            None,
                            FailureCode::WriteFailed,
                            None,
                            &FailFacts::default(),
                            &e,
                            log_at,
                        ),
                        t0,
                    );
                    return fail_with(out, err, &format!("restore: {e}"));
                }
            }
        }
        // A partition, assemble or format stage under way isn't done until
        // its end, whatever the disks show after a stop or a failure part
        // way (audit exec-1, exec-3: status::unfinished_marker).  Run again
        // over an earlier attempt of it that didn't end (AGAIN), format
        // first takes off what that one left mounted in RUN_DIR.
        // Partition's names each target's size and kernel identity too,
        // for the erase gate's rerun exemption (Batch 6 concern 2).
        let unfinishing = s.makes();
        // Format's row as close begins, with what's open still open (once
        // closed, pools and volumes can't be looked into, and format's row
        // reads partly after any close): `closed_before_made`.
        let format_before = (s == Stage::Close && opts.commit)
            .then(|| state_of(layout, opts, sys, Stage::Format).0);
        let umark = match s {
            Stage::Partition => {
                status::partition_unfinished_text(layout, &p.mapping, &p.system, sys)
            }
            Stage::Assemble => status::assemble_unfinished_text(layout, &p.mapping, &began),
            _ => mark.clone(),
        };
        let again = unfinishing
            && sys.read(&status::unfinished_marker(s)).as_deref() == Some(umark.as_str());
        if s == Stage::Format && again {
            let _ = unmount_leftovers(s, layout, opts, sys, &mut log);
        }
        if unfinishing {
            // What it makes anew isn't as the last one left it.
            for f in status::disk_marked(asmade::MADE, &p.mapping, &p.system, sys) {
                if let Err(e) = forget_mark(sys, &f) {
                    log_line(&mut log, &format!("note: {e}"));
                }
            }
            // DECISION(unfinished-mark): without the mark the stage doesn't
            // begin, in text mode either.  Alternative: say so and go on.
            // User, 2026-12-28.
            if let Err(e) = write_mark(sys, &status::unfinished_marker(s), &umark) {
                let text = format!(
                    "{e}; without this mark a half-done {0} could pass for a finished one, so {0} wasn't started",
                    s.name()
                );
                log_line(&mut log, &format!("FAILED: {text}"));
                ev.fail(
                    jsonout::failed_event(
                        Some(s.name()),
                        None,
                        FailureCode::WriteFailed,
                        None,
                        &FailFacts::default(),
                        &text,
                        log_at,
                    ),
                    t0,
                );
                return fail_with(out, err, &format!("{}: {text}", s.name()));
            }
        }
        // A table load wrote is recorded only once the stage has run: until
        // then, with --erase, a rerun takes the disk as it finds it.  (Only
        // now that partition.unfinished is written: a stage that is refused
        // for want of it leaves an earlier half-done restore's marks.)
        if s == Stage::Partition {
            for (path, _) in &p.mapping.records {
                let _ = std::fs::remove_file(sys.p(path));
            }
            // The disks are new again: no copy has begun on them, and
            // under --json no boot stage has run for them either.
            forget_copy(sys, &p);
            for m in [
                status::restore_done_marker(),
                status::opened_marker(),
                status::keys_done_marker(),
                keptwipe::emptied_marker(),
                status::unfinished_marker(Stage::Assemble),
                status::unfinished_marker(Stage::Format),
                status::format_began_marker(),
            ] {
                let _ = std::fs::remove_file(sys.p(&m));
            }
            // Haiku (RT14): from here the table may be one this boot can't
            // see; the mark says so before the stage writes anything.
            if let Some(boot) = ev.boot() {
                let text = status::restart_mark_text(layout, &p.mapping, &boot, ev.clock_boot, &[]);
                if let Err(e) = write_mark(sys, &status::restart_marker(), &text) {
                    log_line(&mut log, &format!("FAILED: {e}"));
                    ev.fail(
                        jsonout::failed_event(
                            Some(s.name()),
                            None,
                            FailureCode::WriteFailed,
                            None,
                            &FailFacts::default(),
                            &e,
                            log_at,
                        ),
                        t0,
                    );
                    return fail_with(out, err, &format!("partition: {e}"));
                }
            }
            if opts.json {
                let _ = std::fs::remove_file(sys.p(&status::boot_marker()));
                let _ = std::fs::remove_file(sys.p(&status::boot_started_marker()));
            }
        }
        // A boot stage run again isn't done until its end either: the
        // earlier run's mark goes (audit rewrite-6), and boot.started says
        // it began, for the mount row (it unmounts the inactive boot
        // environments and the tree ESPs first), and with the copy marks'
        // text, for status's `next` once the tree is closed (audit list A,
        // entry 1).
        if s == Stage::Boot {
            let _ = std::fs::remove_file(sys.p(&status::boot_marker()));
            // (The snapshots' mark says that the system can start, too.)
            let forgotten = forget_mark(sys, &status::snapshots_done_marker());
            // What another restore's stages kept isn't this tree's.
            let mut say = |text: String, warns: bool| {
                said_of_kept(s, text, warns, &mut log, &mut out, &mut err, &mut discarded);
            };
            let taken = forgotten
                .and_then(|()| kept::take(&this, false, sys, &mut say))
                .and_then(|()| write_mark(sys, &status::boot_started_marker(), &mark));
            if let Err(e) = taken {
                log_line(&mut log, &format!("FAILED: {e}"));
                ev.fail(
                    jsonout::failed_event(
                        Some(s.name()),
                        None,
                        FailureCode::WriteFailed,
                        None,
                        &FailFacts::default(),
                        &e,
                        log_at,
                    ),
                    t0,
                );
                return fail_with(out, err, &format!("boot: {e}"));
            }
        }
        // Close's commands take the mounts down, and umount reports no
        // writeback error: the file systems are synced and checked first
        // (settle.rs), the devices after its commands too.
        if s == Stage::Close {
            // (Once their container is closed, the lists can't be read.)
            is_told = !p.built.late.is_empty()
                && status::read(layout, opts, sys).snapshots.is_some_and(|s| s.is_booted);
            if let Err(e) = settle_stage(sys, opts, &disks, true, &mut log) {
                log_line(&mut log, &format!("FAILED: {e}"));
                ev.fail(
                    jsonout::failed_event(
                        Some(s.name()),
                        None,
                        FailureCode::WriteFailed,
                        None,
                        &FailFacts::default(),
                        &e,
                        log_at,
                    ),
                    t0,
                );
                return fail_with(
                    out,
                    err,
                    &format!(
                        "close: {e}\nbko-holt load: the log is {RUN_DIR}/log/load.log"
                    ),
                );
            }
        }
        // Containers made anew need boot's key steps again.
        if s == Stage::Assemble {
            let _ = std::fs::remove_file(sys.p(&status::keys_done_marker()));
        }
        // The boot stage run again once its key steps ran and RUN_DIR/keys
        // was wiped (holt-json.md's open question 25): they aren't run
        // again.  The restored key files have their keyslots, the temporary
        // keys are gone (luksAddKey with one would fail), and nothing is
        // asked for them; the wipe after them still runs.
        let keys_were_done = s == Stage::Boot && status::keys_done_here(layout, &p.mapping, sys);
        if matches!(s, Stage::Partition | Stage::Format) {
            if let Err(e) = write_left(None) {
                log_line(&mut log, &format!("note: {e}"));
            }
        }
        if before.is_some() && s != Stage::Assemble {
            match kept::begins(s.name(), &this, sys) {
                Ok(only_now) => doubted.set(only_now),
                Err(e) => {
                    log_line(&mut log, &format!("FAILED: {e}"));
                    ev.fail(
                        jsonout::failed_event(
                            Some(s.name()),
                            None,
                            FailureCode::WriteFailed,
                            None,
                            &FailFacts::default(),
                            &e,
                            log_at,
                        ),
                        t0,
                    );
                    return fail_with(out, err, &format!("{}: {e}", s.name()));
                }
            }
        }
        // The restore's copy is its first archiver command but the check of
        // the archiver's options.  Where it wrote nothing (an ID the archiver
        // doesn't know, a repository it can't open), what is there isn't of
        // the snapshot the marks name.
        let mut copied = s != Stage::Restore || there == snap;
        // Whether anything ran before the Nth command, but what gets load's
        // own files ready.
        let ready = |c: &Cmd| c.write.is_some() || c.argv.first().is_some_and(|p| p == "mkdir");
        let mut late = Run::default();
        let any_before = |n: usize| cmds[..n].iter().any(|c| !c.is_note() && !ready(c));
        let copies = |c: &Cmd| c.archiver && !asks_restore_help(c);
        // The live system's: a snapshot's may be skipped, and what the boot stage puts
        // back is in none.
        let is_systems = |c: &Cmd| copies(c) && c.late.is_none();
        let last_copy = cmds.iter().rposition(is_systems).filter(|_| s == Stage::Restore);
        // (By its text: another restore's mark says nothing of these targets' lists.)
        let all_made = sys.read(&status::snapshots_done_marker()).is_some_and(|t| t == mark);
        let stop_came = |ev: &mut Events<'_>| ev.stop_asked() || crate::sys::term_taken().is_some();
        let wipes_after = |gone: bool| s == Stage::Snapshots && !gone;
        // The last command that ended.
        let mut ended = None;
        for (i, c) in cmds.iter().enumerate() {
            if ev.secrets.is_some() && !archiver_ahead(&p.built, stages, s, i) {
                ev.secrets = None;
            }
            let is_stop = stop_came(ev);
            let wipes =
                wipes_after(keys_gone) && (is_stop || !archiver_ahead(&p.built, stages, s, i));
            if let Some(n) = ended.filter(|_| wipes) {
                err += &wipe_after_boot(opts, sys, ev, &mut log, n);
                keys_gone = true;
            }
            // A stop is taken between commands.  (Text mode's signal: one that came while
            // a snapshot that failed was put aside.)
            if is_stop {
                if !copied {
                    nothing_copied(sys, &copy_marks(false, there.as_deref()), &mut log);
                }
                part_way(&mut log, again || any_before(i));
                if let Some(sig) = crate::sys::term_taken() {
                    crate::sys::die_of(sig);
                }
                return stopped(ev, &mut log, out, err);
            }
            if is_list(c, "list-end") && !all_made {
                log_line(&mut log, "skipped (not all snapshots are made): the end of their list");
                continue;
            }
            if keys_were_done && c.key_step {
                log_line(
                    &mut log,
                    &format!(
                        "skipped (the key steps ran before, {}): {}",
                        status::keys_done_marker(),
                        c.shell().trim_end().replace('\n', " / ")
                    ),
                );
                continue;
            }
            let at = At {
                stage: s,
                n: i + 1,
                part: part_of(c),
            };
            if let Some(l) = &c.late {
                let turn = late.turn(l);
                if turn != Turn::Run {
                    let line = c.shell().trim_end().replace('\n', " / ");
                    log_line(
                        &mut log,
                        &format!("skipped (its snapshot isn't there): {line}"),
                    );
                }
                match turn {
                    Turn::Run => {}
                    Turn::Skip => continue,
                    Turn::Fail(why) => {
                        late.fail(l, &why, None);
                        err += &snapshot_failed(&late, &mut log, ev, &at);
                        continue;
                    }
                }
            }
            // The plan may only have `latest` for the backup.
            let with_backup;
            let is_named = ["list-begin", "list-booted"].iter().any(|verb| is_list(c, verb));
            let c = if let Some(id) = is_named.then(|| snapid::named(opts, sys).ok()).flatten() {
                let mut named = c.clone();
                named.env.push((super::state::BACKUP.into(), id));
                with_backup = named;
                &with_backup
            } else {
                c
            };
            ev.emit(jsonout::cmd_event(
                s.name(),
                at.n,
                cmds.len(),
                c,
                false,
                at.part,
            ));
            hook::note(|h| h.n = Some(at.n));
            // The events have a warning only while a command runs.
            for text in std::mem::take(&mut discarded) {
                ev.emit(
                    jsonout::event("warning")
                        .set("stage", s.name())
                        .set("n", at.n)
                        .set("source", "cmd")
                        .set("text", text)
                        .set("item", Value::Null)
                        .build(),
                );
            }
            let tree = sys.p(&opts.target);
            let copy = !copied && copies(c);
            let held = if copy { treestate::of(&tree) } else { None };
            let cmd_t0 = Instant::now();
            // Once a btrfs's snapshots are made: what those that failed left.
            let mut unsettled = None;
            let makes_on = |fs: &str| {
                let later = cmds[i..].iter().filter_map(|c| c.late.as_ref());
                later.into_iter().any(|l| l.kind == Kind::Makes && l.fs == fs)
            };
            let is_making = c.late.as_ref().is_some_and(|l| makes_on(&l.fs));
            if !is_making {
                for (n, undo) in late.owed() {
                    let left = sys.p(&format!("{RUN_DIR}/{}", snapshots::LEFT));
                    let _ = std::fs::remove_file(&left);
                    let undone = step(&undo, &mut log, sys, ev, &at);
                    if stop_came(ev) {
                        unsettled = Some(StepFail {
                            stopped: true,
                            ..StepFail::of_text("stopped".into())
                        });
                        break;
                    }
                    let left = std::fs::read_to_string(&left).ok();
                    let left = left.and_then(|t| Left::read(&t));
                    let lacks = late.undone(n, left, undone.err().map(|e| e.text).as_deref());
                    log_line(&mut log, &format!("note: {}", late.failed[n].text()));
                    unsettled = unsettled.or(lacks.map(StepFail::of_text));
                }
            }
            let is_settled = unsettled.is_none();
            // The wipe after boot's key steps is bko-holt's own (no `rm`
            // to find): each file zeroed, then the directory removed.
            let ran = if let Some(why) = unsettled {
                Err(why)
            } else if c.wipes_keys {
                log_line(&mut log, &c.shell().trim_end().replace('\n', " / "));
                for f in &opts.wipe_secrets {
                    log_line(&mut log, &format!("wipe {f} (--wipe-secret)"));
                }
                // (The last moment that the archiver's own are there.)
                let mut warnings = Vec::new();
                let is_made = || {
                    let row = state_of(layout, opts, sys, Stage::Snapshots);
                    row.0 == State::Done
                };
                if archiver_ahead(&p.built, stages, s, i) && !is_made() {
                    match RepoSecrets::read(opts, sys) {
                        Ok(kept) => ev.secrets = Some(kept),
                        Err(why) => warnings.push(format!(
                            "warning: {why}; without it the archiver can't open the repository after this stage"
                        )),
                    }
                }
                for w in &warnings {
                    log_line(&mut log, w);
                }
                wipe_run_keys(sys)
                    .and_then(|()| wipe_secret_files(sys, &opts.wipe_secrets))
                    .map(|()| warnings)
                    .map_err(StepFail::of_text)
            } else {
                step(c, &mut log, sys, ev, &at)
            };
            ended = Some(at.n);
            if copy {
                copied = ran.is_ok() || held.is_none_or(|h| !treestate::still(&tree, h));
            }
            let done = |status: Option<i32>, signal: Option<i32>| {
                jsonout::event("cmd_done")
                    .set("stage", s.name())
                    .set("n", at.n)
                    .set("status", status)
                    .set("signal", signal)
                    .set("secs", jsonout::secs(cmd_t0.elapsed()))
                    .build()
            };
            let is_stopped = |f: &StepFail, ev: &mut Events<'_>| f.stopped || stop_came(ev);
            // A snapshot's, with the live system there: the rest goes on.
            let mut goes_on = false;
            if let (Err(f), Some(l)) = (&ran, &c.late) {
                let status = f.exit();
                goes_on = is_settled && l.may_fail(status) && !is_stopped(f, ev);
                if goes_on {
                    log_line(&mut log, &format!("FAILED: {}", f.text));
                    late.fail(l, &f.text, status);
                    err += &snapshot_failed(&late, &mut log, ev, &at);
                    // (The next ones need its room.)
                    if let Some(u) = l.undo.as_deref().filter(|_| l.is_full(&f.text, status)) {
                        let drop = late::in_state(u, Some(late::DROP));
                        let _ = step(&drop, &mut log, sys, ev, &at);
                    }
                }
            }
            match ran {
                Ok(warnings) => {
                    // A `warns` command's warnings come with its end, but
                    // before its cmd_done: they are the command's.
                    for w in warnings {
                        ev.emit(
                            jsonout::event("warning")
                                .set("stage", s.name())
                                .set("n", at.n)
                                .set("source", "cmd")
                                .set("text", jsonout::clipped(&w, 4096))
                                .set("item", Value::Null)
                                .build(),
                        );
                        err += &format!("bko-holt load: {}: {w}\n", s.name());
                    }
                    ev.emit(done((jsonout::kind(c) == "run").then_some(0), None));
                    // The key steps are done and RUN_DIR/keys is gone: the
                    // event bko-rescue wipes its own on, at once (whatever
                    // becomes of the mark), then the mark, which names this
                    // layout and these targets (`status::keys_done_here`).
                    if c.wipes_keys {
                        keys_gone = true;
                        ev.emit(
                            jsonout::event("keys_done")
                                .set("stage", s.name())
                                .set("n", at.n)
                                .build(),
                        );
                        if let Err(e) = write_mark(sys, &status::keys_done_marker(), &mark) {
                            let text = e;
                            log_line(&mut log, &format!("FAILED: {text}"));
                            ev.fail(
                                jsonout::failed_event(
                                    Some(s.name()),
                                    Some(at.n),
                                    FailureCode::WriteFailed,
                                    None,
                                    &FailFacts::default(),
                                    &text,
                                    log_at,
                                ),
                                t0,
                            );
                            return fail_with(out, err, &format!("boot: {text}"));
                        }
                    }
                }
                Err(f) if goes_on => ev.emit(done(f.facts.status, f.facts.signal)),
                Err(mut f) => {
                    ev.emit(done(f.facts.status, f.facts.signal));
                    if let Some((l, lacks)) = c.late.as_ref().and_then(|l| Some((l, l.lacks()?))) {
                        let later = p.built.stage(Stage::Snapshots);
                        let advice = Run::advice(l, &f.text, f.exit(), later);
                        f.text = format!("{lacks}: {}\n    {advice}", f.text);
                    }
                    if s == Stage::Restore && c.archiver && !asks_restore_help(c) {
                        if let Some(gone) = target_gone(layout, opts, sys) {
                            f.text = f.text.replace(CHECK_REPO, "");
                            f.text.push_str(&gone);
                        }
                    }
                    log_line(&mut log, &format!("FAILED: {}", f.text));
                    if !copied {
                        nothing_copied(sys, &copy_marks(false, there.as_deref()), &mut log);
                    }
                    part_way(&mut log, again || any_before(i));
                    if wipes_after(keys_gone) {
                        err += &wipe_after_boot(opts, sys, ev, &mut log, at.n);
                    }
                    // Text mode's stop by a signal (`term_stop`).
                    if let Some(sig) = crate::sys::term_taken() {
                        crate::sys::die_of(sig);
                    }
                    // Stopped: the archiver was interrupted, or the command
                    // that ran on after the stop failed; either way no
                    // `failed`, and nothing after it runs.
                    if f.stopped || ev.stop_asked() {
                        return stopped(ev, &mut log, out, err);
                    }
                    err += &format!("bko-holt load: {}: {}\n", s.name(), f.text);
                    // A rerun can't make over what it made before (pvcreate
                    // refuses a group's PV), but where it takes that down
                    // first (`undo_assemble`).
                    if s == Stage::Assemble {
                        let was = status::assemble_began(layout, &p.mapping, sys);
                        let own = was.is_some_and(|was| was.open.is_empty());
                        let then = if own && !p.built.undo.is_empty() {
                            "run again, it first takes down what it made"
                        } else {
                            "it can't make again what an earlier run of it made"
                        };
                        let erase: Vec<String> = disks
                            .iter()
                            .map(|d| {
                                let path = p.system.disk(d).map_or_else(
                                    || format!("/dev/{d}"),
                                    super::target::TargetDisk::path,
                                );
                                format!("--erase {path}")
                            })
                            .collect();
                        // A pool it made stays imported, holds nothing in
                        // sysfs for the partition stage to let go of, and
                        // is load's own (the plan refuses it, naming
                        // close): close exports it first (open-findings-A
                        // 2, exec-3's reguid stop).
                        if p.built.pools.is_empty() {
                            err += &format!(
                                "bko-holt load: assemble: {then}; to start again, run --only partition with {}, which lets go of that and wipes it\n",
                                erase.join(" ")
                            );
                        } else {
                            err += &format!(
                                "bko-holt load: assemble: {then}; to start again, run --only close, which exports the {} it made ({}), then --only partition with {}, which wipes it\n",
                                if p.built.pools.len() == 1 { "pool" } else { "pools" },
                                p.built.pools.join(", "),
                                erase.join(" ")
                            );
                        }
                    }
                    // Format run again makes its filesystems anew (each
                    // mkfs forces), but not a ZFS dataset the earlier
                    // attempt made.
                    if s == Stage::Format && again && !p.built.datasets.is_empty() {
                        let erase: Vec<String> = disks
                            .iter()
                            .map(|d| {
                                let path = p.system.disk(d).map_or_else(
                                    || format!("/dev/{d}"),
                                    super::target::TargetDisk::path,
                                );
                                format!("--erase {path}")
                            })
                            .collect();
                        err += &format!(
                            "bko-holt load: format: an earlier attempt of it stopped or failed part way; if this failed on what that one made (a ZFS dataset there already), start again: run --only partition with {}, which wipes it\n",
                            erase.join(" ")
                        );
                    }
                    err += &format!("bko-holt load: the log is {RUN_DIR}/log/load.log\n");
                    let code = failure_code(c, s, &f, sys);
                    ev.fail(
                        jsonout::failed_event(
                            Some(s.name()),
                            Some(at.n),
                            code,
                            Some(c),
                            &f.facts,
                            &f.text,
                            log_at,
                        ),
                        t0,
                    );
                    return (EXIT_FAILED, out, err);
                }
            }
            // The whole tree is new: what an earlier boot stage kept goes,
            // and this restore's own list of the atimes comes next.
            if last_copy == Some(i) {
                let mut say = |text: String, warns: bool| {
                    said_of_kept(s, text, warns, &mut log, &mut out, &mut err, &mut discarded);
                };
                if let Err(e) = kept::take(&this, true, sys, &mut say) {
                    log_line(&mut log, &format!("FAILED: {e}"));
                    ev.fail(
                        jsonout::failed_event(
                            Some(s.name()),
                            None,
                            FailureCode::WriteFailed,
                            None,
                            &FailFacts::default(),
                            &e,
                            log_at,
                        ),
                        t0,
                    );
                    return fail_with(out, err, &format!("restore: {e}"));
                }
            }
        }
        hook::note(|h| h.n = None);
        let none_failed = late.failed.iter().all(|f| f.is_absent);
        if !none_failed {
            lacks_at = Some(s);
        }
        if matches!(s, Stage::Restore | Stage::Snapshots | Stage::Close) {
            let mut now = Missing::of(&late.failed, b.late.len());
            now.all.iter_mut().for_each(|x| x.is_late = s != Stage::Restore);
            // What the stages before it left out, without what an earlier run of this one
            // said.
            let stays = |x: &Lacks| match s {
                Stage::Restore => false,
                Stage::Snapshots => !x.is_late,
                // (What has no name is then only that an earlier close couldn't end a list.)
                _ => !x.is_late || x.path.is_some() || !all_made,
            };
            // (The mark may not have been written.)
            let was = left_out.take();
            let was = was.unwrap_or_else(|| status::missing_snapshots(layout, &p.mapping, sys));
            let was = was.into_iter().flat_map(|m| m.all);
            now.all.splice(0..0, was.filter(stays));
            left_out = Some(if now.all.is_empty() {
                let _ = forget_mark(sys, &status::snapshots_failed_marker());
                None
            } else {
                write_missing(sys, &mark, &now, &mut log);
                Some(now)
            });
        }
        // What the stage wrote, on the disks (settle.rs): a write the disk
        // refused in the kernel's writeback fails the stage here, not a
        // later one, before its records and marks say it's done.
        if let Err(e) = settle_stage(sys, opts, &disks, s != Stage::Close, &mut log) {
            log_line(&mut log, &format!("FAILED: {e}"));
            ev.fail(
                jsonout::failed_event(
                    Some(s.name()),
                    None,
                    FailureCode::WriteFailed,
                    None,
                    &FailFacts::default(),
                    &e,
                    log_at,
                ),
                t0,
            );
            err += &format!("bko-holt load: {}: {e}\n", s.name());
            err += &format!("bko-holt load: the log is {RUN_DIR}/log/load.log\n");
            return (EXIT_FAILED, out, err);
        }
        // First, what is there now: what an array gives back, or a partition
        // stage leaves, is older than the partitions, and format is due.
        if let Err(e) = write_left(Some(true)) {
            log_line(&mut log, &format!("FAILED: {e}"));
            ev.fail(
                jsonout::failed_event(
                    Some(s.name()),
                    None,
                    FailureCode::WriteFailed,
                    None,
                    &FailFacts::default(),
                    &e,
                    log_at,
                ),
                t0,
            );
            return fail_with(out, err, &format!("{}: {e}", s.name()));
        }
        if s == Stage::Partition {
            // (And, for a kept header's container, that the disks are empty.)
            let wrote = write_records(sys, &p.mapping.records)
                .and_then(|()| {
                    if p.built.kept.is_empty() {
                        return Ok(());
                    }
                    write_mark(sys, &keptwipe::emptied_marker(), &mark)
                })
                .and_then(|()| match ev.boot() {
                    // (Haiku: the restart mark again, with what the
                    // partitions begin with, for after the restart.)
                    Some(boot) => {
                        let heads = restart_heads(layout, &p, sys);
                        let text = status::restart_mark_text(layout, &p.mapping, &boot, ev.clock_boot, &heads);
                        write_mark(sys, &status::restart_marker(), &text)
                    }
                    None => Ok(()),
                });
            if let Err(e) = wrote {
                log_line(&mut log, &format!("FAILED: {e}"));
                ev.fail(
                    jsonout::failed_event(
                        Some(s.name()),
                        None,
                        FailureCode::WriteFailed,
                        None,
                        &FailFacts::default(),
                        &e,
                        log_at,
                    ),
                    t0,
                );
                return fail_with(out, err, &format!("partition: {e}"));
            }
        }
        if s == Stage::Boot {
            // (Once what it is in is closed, nobody can see that there is no list.)
            let has_none =
                !p.built.late.is_empty() && { status::read(layout, opts, sys).snapshots }
                    .is_some_and(|s| s.has_none());
            let text = if has_none { status::NO_LIST } else { "" };
            if let Err(e) = std::fs::write(sys.p(&status::boot_marker()), text) {
                log_line(&mut log, &format!("FAILED: {e}"));
                let text = format!("{}: {e}", status::boot_marker());
                ev.fail(
                    jsonout::failed_event(
                        Some(s.name()),
                        None,
                        FailureCode::WriteFailed,
                        None,
                        &FailFacts::default(),
                        &text,
                        log_at,
                    ),
                    t0,
                );
                return fail_with(out, err, &format!("boot: {text}"));
            }
            if let Err(e) = kept::not_begun(sys) {
                log_line(&mut log, &format!("note: {e}"));
            }
            if opts.removable {
                if let Err(e) = kept::fallback_written(sys) {
                    log_line(&mut log, &format!("note: {e}"));
                }
            }
        }
        // All are made: close deletes the lists.
        if s == Stage::Snapshots && none_failed {
            if let Err(e) = write_mark(sys, &status::snapshots_done_marker(), &mark) {
                log_line(&mut log, &format!("FAILED: {e}"));
                let (code, none) = (FailureCode::WriteFailed, FailFacts::default());
                let f = jsonout::failed_event(Some(s.name()), None, code, None, &none, &e, log_at);
                ev.fail(f, t0);
                return fail_with(out, err, &format!("{}: {e}", s.name()));
            }
        }
        // Every command ran and is on the disks: the stage is no longer
        // under way, and its read-back decides.
        if unfinishing {
            let _ = std::fs::remove_file(sys.p(&status::unfinished_marker(s)));
        }
        // Every file system is new: no copy an earlier run began is in them,
        // nor has a boot stage run for them.
        if s == Stage::Format {
            forget_copy(sys, &p);
            let _ = std::fs::remove_file(sys.p(&status::boot_marker()));
            let _ = std::fs::remove_file(sys.p(&status::boot_started_marker()));
        }
        // Read the disks back: the stage must show as done.  The restore's
        // by the tree alone: its row needs the mark written next (under
        // --json, and in text mode while restore.started is there).
        let mut lacking = vec![];
        let (st, why) = if s == Stage::Restore {
            status::read_as(layout, &tree_opts, sys, false)
                .rows
                .into_iter()
                .find(|r| r.0 == s)
                .map_or((State::Unknown, String::new()), |r| (r.1, r.2))
        } else if s == Stage::Close {
            let read = status::read(layout, opts, sys);
            lacking = read.lacking;
            let row = read.rows.into_iter().find(|r| r.0 == s);
            row.map_or((State::Unknown, String::new()), |r| (r.1, r.2))
        } else {
            state_of(layout, opts, sys, s)
        };
        // Close after a stop before everything was made (a stop or failure
        // in assemble or format, then `--only close`, bko-rescue's Start
        // again's first run): its row wants everything made as well as
        // nothing open, and says "not made" only when nothing of load's is
        // open.  When format's row as close began said the making wasn't
        // done either, close did its part: a note, not a failure
        // (open-findings-A 2, exec-3's reguid stop).  Where format read
        // done, close's "not made" is still a failure (A14, r2stacks-2).
        let copy_began = sys.exists(&status::restore_started_marker());
        if format_before.is_some_and(|f| closed_before_made(st, &why, f, copy_began)) {
            let erase: Vec<String> = disks
                .iter()
                .map(|d| {
                    let path = p
                        .system
                        .disk(d)
                        .map_or_else(|| format!("/dev/{d}"), super::target::TargetDisk::path);
                    format!("--erase {path}")
                })
                .collect();
            // (Never the erase where a system there is complete, or may be: the run's
            // end says how to go on, `status::kept_text`.)
            let is_kept = status::kept_text(&status::read(layout, opts, sys), sys).is_some();
            let again = format!(
                "; to start again, run --only partition with {}",
                erase.join(" ")
            );
            let note = format!(
                "close: nothing of load's is open now, but the restore isn't made ({}; format wasn't done as close began){}",
                if why.is_empty() { "the disks haven't the source's partition table" } else { why.as_str() },
                if is_kept { "" } else { again.as_str() },
            );
            log_line(&mut log, &format!("note: {note}"));
            err += &format!("bko-holt load: {note}\n");
        // (A snapshot that is missing is no failure of its stage: the run names it.)
        } else if s != Stage::Snapshots && !matches!(st, State::Done | State::Nothing) {
            let msg = format!(
                "{} ran, but the disks don't show it done: {}{}",
                s.name(),
                st_word(st),
                if why.is_empty() {
                    String::new()
                } else {
                    format!(" ({why})")
                }
            );
            log_line(&mut log, &format!("FAILED: {msg}"));
            ev.fail(
                jsonout::failed_event(
                    Some(s.name()),
                    None,
                    FailureCode::NotDoneAfter,
                    None,
                    &FailFacts::default(),
                    &msg,
                    log_at,
                ),
                t0,
            );
            return fail_with(out, err, &msg);
        } else if s == Stage::Close && !why.is_empty() {
            // Done, without what load makes nothing of.
            log_line(&mut log, &format!("note: {why}"));
            err += &format!("bko-holt load: close: {why}\n");
            // No plan's note has these, and a reader of events has no other
            // word of them.  After close's last command, as they are read
            // once all have run.
            for text in lacking {
                ev.emit(
                    jsonout::event("warning")
                        .set("stage", s.name())
                        .set("n", cmds.len())
                        .set("source", "cmd")
                        .set("text", text)
                        .set("item", Value::Null)
                        .build(),
                );
            }
        }
        // Haiku (RT14): format.began again once the disks show format
        // done, with what format made on each target, which ties it to the
        // disk after a restart before anything else writes there
        // (`target::recorded_ours`).  Unwritten, the mark keeps the boot
        // alone: after a restart the target is refused without --erase, as
        // after a format that didn't end.
        if let Some(boot) = ev.boot().filter(|_| s == Stage::Format) {
            let heads = restart_heads(layout, &p, sys);
            let text = status::restart_mark_text(layout, &p.mapping, &boot, ev.clock_boot, &heads);
            if let Err(e) = write_mark(sys, &status::format_began_marker(), &text) {
                log_line(&mut log, &format!("note: {e}"));
            }
        }
        // What the targets hold now, for status (load/asmade.rs).  Unwritten,
        // status refuses the targets that it can't tell otherwise.
        if s.makes() {
            if let Err(e) = write_records(sys, &asmade::marks(s, layout, opts, sys)) {
                log_line(&mut log, &format!("note: {e}"));
            }
        }
        // open (J14): what it opened is load's own, an earlier session's:
        // each target it opened with no record of this session gets one,
        // as the partition stage writes it, so the runs after it take the
        // disks as this session's (the erase gate, partition's skip).  Only
        // a target the open gate takes (`target::resumable`): never the
        // source's own disk.
        if s == Stage::Open {
            // (Read as status reads them: the layout as fitted, the disks
            // as they are now.)
            let r = status::read(layout, opts, sys);
            let adopt: Vec<(String, String)> = r
                .mapping
                .pairs
                .iter()
                .filter_map(|(src, tgt)| {
                    let (d, t) = (r.layout.disk(src)?, r.system.disk(tgt)?);
                    (!super::target::load_wrote(&r.layout, d, t, sys)
                        && super::target::resumable(&r.layout, d, t).is_ok())
                    .then(|| {
                        let path = super::target::table_record(&t.b.name);
                        r.mapping.records.iter().find(|(x, _)| *x == path).cloned()
                    })
                    .flatten()
                })
                .collect();
            let wrote = write_records(sys, &adopt)
                .and_then(|()| write_mark(sys, &status::opened_marker(), &mark));
            if let Err(e) = wrote {
                log_line(&mut log, &format!("FAILED: {e}"));
                ev.fail(
                    jsonout::failed_event(
                        Some(s.name()),
                        None,
                        FailureCode::WriteFailed,
                        None,
                        &FailFacts::default(),
                        &e,
                        log_at,
                    ),
                    t0,
                );
                return fail_with(out, err, &format!("open: {e}"));
            }
            for (path, _) in &adopt {
                log_line(&mut log, &format!("adopted: {path} (an earlier session's restore, opened)"));
            }
        }
        // The volumes are there, whoever made them: neither assemble nor
        // format is due any more, or was left half done.
        if settles && matches!(st, State::Done | State::Nothing) {
            let marks = anew::settled(s, by_hand, m, sy, sys);
            if let Err(e) = mark_left(sys, &marks, &p) {
                log_line(&mut log, &format!("note: {e}"));
            }
            for x in [Stage::Assemble, Stage::Format] {
                let _ = std::fs::remove_file(sys.p(&status::unfinished_marker(x)));
            }
        }
        // The copy is complete: after the stage's last command (the shared
        // snapshots' flags, thin_restore, the atimes' capture all come
        // after the archiver) and its read-back (J10).
        if s == Stage::Restore {
            if let Err(e) = write_records(sys, &copy_marks(true, snap.as_deref())) {
                if opts.json {
                    log_line(&mut log, &format!("FAILED: {e}"));
                    ev.fail(
                        jsonout::failed_event(
                            Some(s.name()),
                            None,
                            FailureCode::WriteFailed,
                            None,
                            &FailFacts::default(),
                            &e,
                            log_at,
                        ),
                        t0,
                    );
                    return fail_with(out, err, &format!("restore: {e}"));
                }
            }
        }
        if before.is_some() && s != Stage::Assemble {
            match kept::made_anew(&this, s == Stage::Format, sys) {
                Ok(None) => {}
                Ok(Some(text)) => {
                    log_line(&mut log, &text);
                    out += &format!("# {text}\n");
                }
                Err(e) => log_line(&mut log, &format!("note: {e}")),
            }
        }
        out += &format!("# {} done\n", s.name());
        log_line(&mut log, &format!("==== stage {} done", s.name()));
        ev.emit(
            jsonout::event("stage_done")
                .set("stage", s.name())
                .set("secs", jsonout::secs(stage_t0.elapsed()))
                .set("checked", true)
                .build(),
        );
    }
    for x in note_texts.iter().filter(|x| x.contains("WARNING")) {
        err += &format!("bko-holt load: {x}\n");
    }
    if let Some(w) = restored_nothing(layout, opts, sys, &p, stages, &skipped) {
        log_line(&mut log, &format!("WARNING: {w}"));
        err += &format!("bko-holt load: WARNING: {w}\n");
    }
    if !opts.commit {
        out += "\n# Nothing was written: add --commit to run these.\n";
    }
    // The snapshots that aren't there, this run's stages' or an
    // earlier one's: a run that was to restore them didn't do all of it.
    let missing = left_out.unwrap_or_else(|| status::missing_snapshots(layout, &p.mapping, sys));
    let missing = missing.filter(|_| opts.commit);
    let lacks = missing.as_ref().is_some_and(Missing::is_failure);
    let has_stage = !p.built.late.is_empty();
    let ends = stages.contains(&Stage::Boot) || stages.contains(&Stage::Close);
    let asks = opts.commit && has_stage && (ends || missing.is_some());
    let now = asks.then(|| status::read(layout, opts, sys));
    let seen = now.as_ref().and_then(|r| r.snapshots.as_ref());
    is_told |= seen.is_some_and(|s| s.is_booted);
    if let Some(m) = missing {
        // (After a restart the boot stage has no mark.)
        let is_booted = is_told
            || lacks_at == Some(Stage::Snapshots)
            || sys.exists(&status::boot_marker());
        let mut text = missing_text(&m, is_booted, has_stage.then_some(is_told));
        if !opts.erase.is_empty() && text.contains(MAKE_LATER) {
            text += LATER_NO_ERASE;
        }
        log_line(&mut log, &format!("WARNING: {text}"));
        for l in text.lines() {
            err += &format!("bko-holt load: WARNING: {l}\n");
        }
        if m.is_failure() {
            ev.lacking = m.names().len().max(1);
        }
        let restores = stages.contains(&Stage::Restore).then_some(Stage::Restore);
        if let Some(at) = lacks_at.or(restores).filter(|_| m.is_failure()) {
            err += &format!("bko-holt load: the log is {RUN_DIR}/log/load.log\n");
            let (code, none) = (FailureCode::SnapshotsFailed, FailFacts::default());
            let f = jsonout::failed_event(Some(at.name()), None, code, None, &none, &text, log_at);
            ev.fail_with(EXIT_SNAPSHOTS, f.set("missing", m.json()), t0);
            return (EXIT_SNAPSHOTS, out, err);
        }
    }
    // Stopped after boot, or closed then: what is still to come.
    let text = { now.as_ref().filter(|_| !lacks) }.and_then(|r| status::to_come(r, is_told, sys));
    if let Some(text) = text {
        log_line(&mut log, &format!("note: {text}"));
        out += &format!("\n# {text}\n");
    }
    ev.end(EXIT_OK, false, t0);
    (EXIT_OK, out, err)
}

/// A --through run that restored nothing, though its stages reach the
/// restore (audit mut-10b, residual 2 of mut-1's text-mode gate): every
/// stage that makes or fills the disks (partition, assemble, format,
/// restore, snapshots) was skipped as done already (SKIPPED, of STAGES), and this
/// session has no record of a restore onto these targets (no partition
/// record, restore.started not this layout's).  That is the source's
/// own disk as found, unchanged, with no --erase, which text mode takes as
/// it is, as it always did (it wipes nothing, so the erase gate lets it
/// by); or an earlier session's restore after a reboot.  Either way the
/// run ends 0 and nothing was restored: what to say, once.  Under --json it
/// can't come about: the erase gate refuses every target with no record
/// and no --erase, and the restore row is done only with this session's
/// restore.done (J10), written with restore.started.
fn restored_nothing(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    p: &plan::Planned,
    stages: &[Stage],
    skipped: &[(Stage, State)],
) -> Option<String> {
    opts.through?;
    let making = [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Restore,
        Stage::Snapshots,
    ];
    if !stages.contains(&Stage::Restore)
        || making
            .iter()
            .any(|m| stages.contains(m) && !skipped.iter().any(|(s, _)| s == m))
    {
        return None;
    }
    if status::copy_marked(&status::restore_started_marker(), layout, &p.mapping, sys) {
        return None;
    }
    // (Against the layout as fitted: the records are of the tables the
    // partition stage wrote.)
    let r = super::target::prepare(layout, opts, sys);
    let recorded = r.mapping.pairs.iter().any(|(s, t)| {
        matches!(
            (r.layout.disk(s), r.system.disk(t)),
            (Some(d), Some(t)) if super::target::load_wrote(&r.layout, d, t, sys)
        )
    });
    if recorded {
        return None;
    }
    let done: Vec<&str> = skipped
        .iter()
        .filter(|(s, st)| making.contains(s) && *st == State::Done)
        .map(|(s, _)| s.name())
        .collect();
    let paths: Vec<String> = p
        .mapping
        .pairs
        .iter()
        .map(|(_, t)| {
            p.system
                .disk(t)
                .map_or_else(|| format!("/dev/{t}"), super::target::TargetDisk::path)
        })
        .collect();
    let erase: Vec<String> = paths.iter().map(|x| format!("--erase {x}")).collect();
    let (was, restored) = if opts.commit {
        ("were", "nothing was restored")
    } else {
        ("would be", "this run would restore nothing")
    };
    Some(format!(
        "{restored}: no stage made or restored anything, because the plan found nothing to do ({} {was} skipped as done already), and this session has no record of a restore onto {}.  They hold what they held before: an earlier session's restore, or the old system as found (the source's own disk, taken as it is without --erase).  To restore onto them anyway, run again with {}, which wipes them first.",
        done.join(", "),
        paths.join(", "),
        erase.join(" ")
    ))
}

/// What the plan of a whole restore says at its boot stage, before the files
/// are in TARGET: MARKER is the one that the real run looks for there.
fn tree_unseen_text(target: &str, marker: &str) -> String {
    format!(
        "The system's files aren't in {target} yet, so this plan can't say what these commands will find in them.  The real run stops here if {target}/{marker} isn't there by then."
    )
}

/// How a dry run's stage ended (`dry_stage`): done; stopped on request;
/// failed, with standard error's lines (its `failed` and `end` written).
enum DryEnd {
    Done,
    Stopped,
    Failed(String),
}

/// Stage S of a run without --commit, its commands CMDS: each printed (to
/// OUT) and sent as `would`; then `stage_done`, unchecked.  In a dry run
/// under `BKO_HOLT_NO_COMMIT` (open question 5) the restore's archiver runs
/// read-only (`dry_archiver_cmd`) into an empty directory of load's own,
/// and `stage_done` says what it would restore (`would_restore`), and that LATER
/// commands of the snapshots stage aren't in that.  T0 is
/// the run's start, `log_at` the log's path for `failed`.
#[allow(clippy::too_many_arguments)]
fn dry_stage(
    s: Stage,
    cmds: &[Cmd],
    later: usize,
    opts: &Options,
    sys: &Sys,
    ev: &mut Events<'_>,
    log: &mut Option<std::fs::File>,
    out: &mut String,
    part_of: &mut dyn FnMut(&Cmd) -> Option<(usize, usize)>,
    t0: Instant,
    log_at: Option<&str>,
) -> DryEnd {
    let stage_t0 = Instant::now();
    let dry_restore = ev.dry_archiver && s == Stage::Restore;
    let dest = sys.p(&dry_dest());
    let dest_text = dest.to_string_lossy().into_owned();
    let mut dry = DryRestore {
        not_run: later,
        ..DryRestore::default()
    };
    let mut made = false;
    // The stage's `failed` (code CODE, step N's C) and `end`.
    let fail = |ev: &mut Events<'_>, n: Option<usize>, code, c: Option<&Cmd>, f: &StepFail| {
        ev.fail(
            jsonout::failed_event(Some(s.name()), n, code, c, &f.facts, &f.text, log_at),
            t0,
        );
        DryEnd::Failed(format!("bko-holt load: {}: {}\n", s.name(), f.text))
    };
    for (i, c) in cmds.iter().enumerate() {
        if ev.stop_asked() {
            if made {
                let _ = std::fs::remove_dir(&dest);
            }
            return DryEnd::Stopped;
        }
        *out += &c.shell();
        let part = part_of(c);
        let runs = if dry_restore {
            dry_archiver_cmd(c, &opts.archiver, cmds, &dest_text)
        } else {
            None
        };
        let mut v = jsonout::cmd_event(s.name(), i + 1, cmds.len(), c, true, part);
        if runs.is_some() {
            v.put("runs_dry", true);
        } else if dry_restore && c.archiver && !asks_restore_help(c) {
            dry.not_run += 1;
        }
        ev.emit(v);
        let Some(dc) = runs else {
            continue;
        };
        let at = At {
            stage: s,
            n: i + 1,
            part,
        };
        if !made {
            // Leftovers of runs that were killed go only when they are
            // empty; then a new one, never through a link.
            clear_dead_dry_dests(&sys.p(RUN_DIR));
            let _ = std::fs::remove_dir(&dest);
            let made_now = mkdir_private(&sys.p(RUN_DIR)).and_then(|()| {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new().mode(0o700).create(&dest)
            });
            if let Err(e) = made_now {
                let f = StepFail::of_text(format!("{dest_text}: {e}"));
                return fail(ev, Some(at.n), FailureCode::WriteFailed, None, &f);
            }
            // rustic-bko's empty profile, which the stage's own step
            // writes in a real run (archprofile.rs): a dry run runs no
            // step's write, so it is made here, in load's RUN_DIR as the
            // destination is.
            if !super::archprofile::args(&opts.archiver).is_empty() {
                let profile = sys.p(&super::archprofile::path());
                if let Err(e) = super::archprofile::make_at(&profile) {
                    let _ = std::fs::remove_dir(&dest);
                    let f = StepFail::of_text(format!("{}: {e}", profile.display()));
                    return fail(ev, Some(at.n), FailureCode::WriteFailed, None, &f);
                }
            }
            made = true;
        }
        // In load's group: a kill of load's group ends it too.
        match run_cmd_json_out(&dc, log, sys, ev, &at, false) {
            Ok((_, printed)) => dry.add(&printed),
            Err(f) => {
                let _ = std::fs::remove_dir(&dest);
                if f.stopped || ev.stop_asked() {
                    return DryEnd::Stopped;
                }
                let code = failure_code(&dc, s, &f, sys);
                return fail(ev, Some(at.n), code, Some(&dc), &f);
            }
        }
    }
    // Empty still, or the archiver wrote where it shouldn't have.
    if made {
        let gone = std::fs::remove_dir(&dest).or_else(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(e),
        });
        if let Err(e) = gone {
            let f = StepFail::of_text(format!(
                "{dest_text}: the dry run's archiver left something in its empty destination: {e}"
            ));
            return fail(ev, None, FailureCode::WriteFailed, None, &f);
        }
    }
    let mut done = jsonout::event("stage_done")
        .set("stage", s.name())
        .set("secs", jsonout::secs(stage_t0.elapsed()))
        .set("checked", false);
    if dry.ran > 0 {
        done = done.set("would_restore", dry.to_json());
    }
    ev.emit(done.build());
    DryEnd::Done
}

// ---- one load at a time (J8) ---------------------------------------------

/// The lock a --json --commit run holds for as long as it runs: a line of
/// JSON, its pid and its start time (`crate::sys::process_start`), and on
/// Haiku its boot (`crate::sys::boot_id`), for a restarted bko-rescue to
/// find it and for the stop to signal it.
pub fn lock_path() -> String {
    format!("{RUN_DIR}/load.lock")
}

/// Who holds a lock: a live load (its pid, or None while the file is
/// being written), or nobody (the process is gone, or another has its
/// pid now).
#[derive(Debug, PartialEq)]
enum Holder {
    Live(Option<u32>),
    Stale,
}

/// Who holds the lock at PATH.  Asked only by a run that doesn't hold it
/// (`Lock::take` before its own is made, text mode's look).
fn holder(path: &std::path::Path) -> Holder {
    let boot = crate::sys::boot_id().and_then(Result::ok);
    holder_since(path, boot.as_ref(), crate::sys::clock_boot_time())
}

/// holder, in the boot BOOT where that is known (Haiku's: there no start
/// time tells a reused pid, and `RUN_DIR` outlives a reboot), when a lock
/// whose `boot` is another boot's is stale whatever its pid.  Where the
/// lock's boot and this one can't be compared there (CLOCK_BOOT, this
/// boot's start by the clock, is Haiku's alone: `crate::sys::
/// clock_boot_time`), a lock with no `boot` (an older bko-holt's, or one
/// written in a boot whose identity couldn't be had) or a boot unknown
/// now: stale when it names this process (no lock is this run's yet, so
/// its pid has come round again: Haiku's team ids repeat from boot to
/// boot), or was written before CLOCK_BOOT (the older bko-holt's own test,
/// no worse than it was; a clock step can mislead it, which a lock with a
/// `boot` never meets); else by its pid, as elsewhere.
fn holder_since(
    path: &std::path::Path,
    boot: Option<&crate::sys::BootId>,
    clock_boot: Option<std::time::SystemTime>,
) -> Holder {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Holder::Stale;
    };
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let v = crate::json::parse(text.trim()).ok();
    let theirs = v.as_ref().and_then(|v| v.get_str("boot"));
    let pid = v
        .as_ref()
        .and_then(|v| v.get_u64("pid"))
        .and_then(|p| u32::try_from(p).ok());
    match (boot, theirs) {
        (Some(b), Some(t)) if t != b.as_str() => return Holder::Stale,
        (Some(_), Some(_)) => {}
        _ => {
            if let Some(cb) = clock_boot {
                if pid == Some(std::process::id()) || modified.is_some_and(|m| m < cb) {
                    return Holder::Stale;
                }
            }
        }
    }
    let Some(pid) = pid else {
        // Not a lock's line: one being written now, or one left torn long
        // ago.
        let young = modified
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|age| age < Duration::from_secs(10));
        return if young {
            Holder::Live(None)
        } else {
            Holder::Stale
        };
    };
    if !crate::sys::process_alive(pid) {
        return Holder::Stale;
    }
    let started = v
        .as_ref()
        .and_then(|v| v.get_str("start"))
        .map(str::to_string);
    match (started, crate::sys::process_start(pid)) {
        (Some(a), Some(b)) if a != b => Holder::Stale,
        _ => Holder::Live(Some(pid)),
    }
}

/// The live holder of SYS's lock, if any.
fn lock_holder(sys: &Sys) -> Option<Option<u32>> {
    let path = sys.p(&lock_path());
    if !path.exists() {
        return None;
    }
    match holder(&path) {
        Holder::Live(pid) => Some(pid),
        Holder::Stale => None,
    }
}

/// What a run says when another holds the lock.
fn lock_held_text(holder: Option<u32>) -> String {
    match holder {
        Some(pid) => format!("another bko-holt load is running: pid {pid}"),
        None => "another bko-holt load is running (its lock is being written)".to_string(),
    }
}

#[derive(Debug)]
enum LockErr {
    Held(Option<u32>),
    Io(String),
}

/// The lock, held: removed when dropped (the run's end, however it ends;
/// the panic hook removes it too).
#[derive(Debug)]
struct Lock {
    path: std::path::PathBuf,
}

impl Lock {
    /// Takes SYS's lock: made anew (`O_EXCL`), or taken over from a holder
    /// that is gone.  A takeover holds `RUN_DIR/load.lock.takeover` (`O_EXCL`
    /// too) from its second look at the old lock until its own is written,
    /// so two runs that both found the old one stale can't both hold the
    /// lock (the second removing the first's new one).
    fn take(sys: &Sys) -> Result<Self, LockErr> {
        use std::os::unix::fs::OpenOptionsExt;
        let path = sys.p(&lock_path());
        let guard = sys.p(&format!("{}.takeover", lock_path()));
        let _ = mkdir_private(&sys.p(RUN_DIR));
        let me = std::process::id();
        let boot = crate::sys::boot_id().and_then(Result::ok);
        let line = Obj::new()
            .set("pid", me)
            .set("start", crate::sys::process_start(me))
            .set("boot", boot.as_ref().map(crate::sys::BootId::as_str))
            .build()
            .compact()
            + "\n";
        for _ in 0..50 {
            if let Some(l) = Self::make(&path, &line)? {
                return Ok(l);
            }
            if let Holder::Live(pid) = holder(&path) {
                return Err(LockErr::Held(pid));
            }
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&guard)
            {
                Ok(_) => {
                    // Looked at again under the guard: a lock made since
                    // the first look is another's, and stays.
                    let gone = path.exists() && holder(&path) == Holder::Stale;
                    if gone {
                        let _ = std::fs::remove_file(&path);
                    }
                    let made = Self::make(&path, &line);
                    let _ = std::fs::remove_file(&guard);
                    match made? {
                        Some(l) => return Ok(l),
                        None => continue,
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // Another run is taking it over; a guard left by one
                    // that died doing so goes after 10 s.
                    let old = std::fs::metadata(&guard)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|m| m.elapsed().ok())
                        .is_some_and(|age| age >= Duration::from_secs(10));
                    if old {
                        let _ = std::fs::remove_file(&guard);
                    } else {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                Err(e) => return Err(LockErr::Io(format!("{}.takeover: {e}", lock_path()))),
            }
        }
        Err(LockErr::Held(None))
    }

    /// The lock at PATH made anew with LINE (`O_EXCL`), or None when there is
    /// one.  A lock whose line can't be written is removed, not left to
    /// read as one being written.
    fn make(path: &std::path::Path, line: &str) -> Result<Option<Self>, LockErr> {
        use std::os::unix::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(line.as_bytes()) {
                    let _ = std::fs::remove_file(path);
                    return Err(LockErr::Io(format!("{}: {e}", lock_path())));
                }
                hook::note(|h| h.lock = Some(path.to_path_buf()));
                Ok(Some(Self {
                    path: path.to_path_buf(),
                }))
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
            Err(e) => Err(LockErr::Io(format!("{}: {e}", lock_path()))),
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        release(&self.path);
        hook::note(|h| h.lock = None);
    }
}

/// Removes the lock at PATH if it is still this process's.
fn release(path: &std::path::Path) {
    let mine = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| crate::json::parse(t.trim()).ok())
        .and_then(|v| v.get_u64("pid"))
        == Some(u64::from(std::process::id()));
    if mine {
        let _ = std::fs::remove_file(path);
    }
}

// ---- the panic hook under --json -----------------------------------------

/// `load --json` with a writing stage, before it runs: SIGTERM, SIGHUP or
/// SIGINT stops it between commands instead of ending it (J7, open question
/// 6), no core dumps for it or its
/// children, and a panic ends the stream with `failed` (`internal`) and
/// `end` 101 and lets the lock go.  The real program only: a test would
/// change the whole test process's.
pub fn arm() {
    crate::sys::catch_stop_signals();
    hook::arm();
}

mod hook {
    use crate::load::codes::FailureCode;
    use crate::load::jsonout;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    static ARMED: AtomicBool = AtomicBool::new(false);

    /// What the hook needs of the run: whether `start` and `end` have been
    /// written, the run's --commit and layout (host name, dump time) for a
    /// `start` of its own, where it is, what to signal for the command
    /// running now (its process group as a negative pid, or its pid when it
    /// runs in load's group), and the lock it holds.
    pub(super) struct State {
        pub started: bool,
        pub ended: bool,
        pub commit: bool,
        pub layout: Option<(Option<String>, Option<String>)>,
        pub stage: Option<&'static str>,
        pub n: Option<usize>,
        pub child: Option<i32>,
        pub lock: Option<std::path::PathBuf>,
        pub t0: Option<std::time::Instant>,
    }

    static STATE: Mutex<State> = Mutex::new(State {
        started: false,
        ended: false,
        commit: false,
        layout: None,
        stage: None,
        n: None,
        child: None,
        lock: None,
        t0: None,
    });

    /// Tells the hook of the run, when it is armed (the program's own run;
    /// never a test's).
    pub(super) fn note(f: impl FnOnce(&mut State)) {
        if ARMED.load(Ordering::SeqCst) {
            if let Ok(mut s) = STATE.lock() {
                f(&mut s);
            }
        }
    }

    pub(super) fn arm() {
        if let Ok(mut s) = STATE.lock() {
            s.t0 = Some(std::time::Instant::now());
        }
        ARMED.store(true, Ordering::SeqCst);
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // The message on standard error, as ever.
            before(info);
            // A panic of a reader thread isn't the run's end.
            if std::thread::current().name() != Some("main") {
                return;
            }
            let Ok(mut s) = STATE.try_lock() else { return };
            if s.ended {
                return;
            }
            let msg = info
                .payload()
                .downcast_ref::<&str>()
                .map(ToString::to_string)
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic".to_string());
            let at = info
                .location()
                .map(|l| format!(" at {}:{}", l.file(), l.line()))
                .unwrap_or_default();
            let text = format!("bko-holt panicked{at}: {msg}");
            // The command running now (its own group, or itself in load's)
            // dies with the run, and the lock goes, before
            // `end`: a Try again mustn't meet a second archiver on the
            // tree, nor the lock.
            if let Some(g) = s.child.take() {
                crate::sys::send_signal(g, crate::sys::SIGKILL);
            }
            if let Some(p) = s.lock.take() {
                super::release(&p);
            }
            if !s.started {
                let layout = match &s.layout {
                    Some((host, generated)) => crate::json::Obj::new()
                        .set("hostname", host.clone())
                        .set("generated", generated.clone())
                        .build(),
                    None => crate::json::Value::Null,
                };
                let start = jsonout::event("start")
                    .set("format", "bko-holt-events")
                    .set("schema", jsonout::SCHEMA)
                    .set("version", env!("CARGO_PKG_VERSION"))
                    .set("generated", crate::timestamp())
                    .set("pid", std::process::id())
                    .set("commit", s.commit)
                    .set("dry_run", jsonout::dry_run())
                    .set("stages", Vec::<String>::new())
                    .set("stage_commands", crate::json::Obj::new())
                    .set("plan_sha256", crate::json::Value::Null)
                    .set(
                        "log",
                        s.commit
                            .then(|| format!("{}/log/load.log", crate::load::RUN_DIR)),
                    )
                    .set("layout", layout)
                    .build();
                jsonout::write_stdout(&jsonout::event_line(start));
            }
            let log = s
                .commit
                .then(|| format!("{}/log/load.log", crate::load::RUN_DIR));
            let failed = jsonout::failed_event(
                s.stage,
                s.n,
                FailureCode::Internal,
                None,
                &jsonout::FailFacts::default(),
                &text,
                log.as_deref(),
            );
            jsonout::write_stdout(&jsonout::event_line(failed.build()));
            let secs = s.t0.map_or(0.0, |t| jsonout::secs(t.elapsed()));
            jsonout::write_stdout(&jsonout::event_line(jsonout::end_event(
                101, false, secs, 0,
            )));
            s.ended = true;
        }));
    }
}

/// Whether P is no path bko-holt writes or makes private: relative, or with
/// a `..` in it.  Asked before whether P is under `RUN_DIR`, which
/// `Path::starts_with` answers by P's words alone (`RUN_DIR/lvm/../../etc`
/// would be; ext-audit 001).
fn unsafe_path(p: &std::path::Path) -> bool {
    !p.is_absolute()
        || p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
}

/// DIR and the directories up to it made 0700 where missing; DIR itself made
/// 0700 when it is under `RUN_DIR`.  A relative DIR, or one with a `..`, is
/// refused (`unsafe_path`).
pub(crate) fn mkdir_private(dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if unsafe_path(dir) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not an absolute path without ..",
        ));
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    if dir.starts_with(RUN_DIR) {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// TEXT into PATH, which must be a regular file: a new one made (0600 when
/// PRIVATE, else under the umask), an existing one written in place, so it
/// keeps its inode, owner, mode, xattrs and hard links as restored (but
/// made 0600 when PRIVATE).  Refused with nothing written: PATH a symbolic
/// link, anything else but a regular file (a FIFO, whose open would wait
/// for a reader; a device node), or another file by the time it is opened.
pub(crate) fn write_regular(path: &str, text: &str, private: bool) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    let refused = |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, what);
    let mut new = std::fs::OpenOptions::new();
    new.write(true).create_new(true);
    if private {
        new.mode(0o600);
    }
    // O_EXCL: a symbolic link there, dangling or not, is "already there".
    let mut f = match new.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let before = std::fs::symlink_metadata(path)?;
            if before.file_type().is_symlink() {
                return Err(refused(
                    "a symbolic link, which bko-holt doesn't write through",
                ));
            }
            if !before.is_file() {
                return Err(refused("not a regular file"));
            }
            let f = std::fs::OpenOptions::new().write(true).open(path)?;
            let opened = f.metadata()?;
            if (opened.dev(), opened.ino()) != (before.dev(), before.ino()) {
                return Err(refused("changed while it was being opened"));
            }
            f
        }
        Err(e) => return Err(e),
    };
    if private {
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    f.write_all(text.as_bytes())?;
    f.set_len(text.len() as u64)
}

/// A file a step writes.  PATH must be absolute, without `..`, or it is
/// refused before anything else (`unsafe_path`), so that "under `RUN_DIR`"
/// says where the file is.  Under `RUN_DIR` (bko-holt's own: keys, LVM
/// metadata, lists) it's private, 0600 in 0700 directories.  Anywhere else
/// it's the restored system's (Proxmox's /etc/kernel/proxmox-boot-uuids):
/// an existing file written in place, keeping its mode and owner, a new
/// one and its directories made under the umask; but one the step says is
/// PRIVATE (LILO's copy of lilo.conf, which can hold password=) is 0600,
/// in directories made under the umask.  There the file, or its
/// directory, being a symbolic link is refused: bko-holt writes from
/// outside the chroot, where the link would name a rescue system's file.
/// Only those two are looked at: a link higher up (`{t}/etc` to `/etc`) is
/// followed, as the boot stage, which chroots into the restored system,
/// trusts it anyway (holt-json.md, "A hostile backup").  Anywhere, the file
/// must be a regular one (`write_regular`): a symbolic link, a FIFO or a
/// device node there is refused, nothing written.
fn write_file(path: &str, text: &str, private: bool) -> Result<(), String> {
    let p = std::path::Path::new(path);
    if unsafe_path(p) {
        return Err(format!(
            "{path}: not an absolute path without `..`, so bko-holt doesn't write it"
        ));
    }
    let ours = p.starts_with(RUN_DIR);
    if !ours {
        for q in [p, p.parent().unwrap_or(p)] {
            if std::fs::symlink_metadata(q).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(format!(
                    "{}: a symbolic link in the restored system, which bko-holt doesn't write through: from the rescue system it names another file",
                    q.display()
                ));
            }
        }
    }
    if let Some(dir) = p.parent() {
        let made = if ours {
            mkdir_private(dir)
        } else {
            std::fs::create_dir_all(dir)
        };
        made.map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    write_regular(path, text, ours || private).map_err(|e| format!("{path}: {e}"))
}

/// `settle::check` of the target OPTS names and the target disks DISKS
/// (kernel names), its file systems too unless not MOUNTS: what it did to
/// the log, and Err its failure's text.
fn settle_stage(
    sys: &Sys,
    opts: &Options,
    disks: &[String],
    mounts: bool,
    log: &mut Option<std::fs::File>,
) -> Result<(), String> {
    let t0 = Instant::now();
    let r = super::settle::check(
        sys,
        &opts.target,
        disks,
        mounts,
        super::settle::for_sys(sys),
    );
    match r {
        Ok(lines) => {
            for l in lines {
                log_line(log, &format!("# settle: {l}"));
            }
            log_line(
                log,
                &format!("# settle: done in {:.1} s", t0.elapsed().as_secs_f64()),
            );
            Ok(())
        }
        Err(e) => Err(super::settle::failed_text(&e)),
    }
}

/// A copy mark (`status::restore_started_marker`) at PATH, through SYS (the
/// host's `RUN_DIR`, or a test's tree).
pub(super) fn write_mark(sys: &Sys, path: &str, text: &str) -> Result<(), String> {
    write_file(&sys.p(path).to_string_lossy(), text, false)
}

/// Removes the mark at PATH, where it is.
pub(super) fn forget_mark(sys: &Sys, path: &str) -> Result<(), String> {
    match std::fs::remove_file(sys.p(path)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{path}: {e}")),
        _ => Ok(()),
    }
}

/// TEXT, what `kept::take` says in stage S, at once in the log and where the
/// run's text goes, whatever becomes of the stage, and a warning (WARNS) in
/// EVENTS too, for the next command's.
fn said_of_kept(
    s: Stage,
    text: String,
    warns: bool,
    log: &mut Option<std::fs::File>,
    out: &mut String,
    err: &mut String,
    events: &mut Vec<String>,
) {
    log_line(log, &text);
    if warns {
        *err += &format!("bko-holt load: {}: {text}\n", s.name());
        events.push(text);
    } else {
        *out += &format!("# {text}\n");
    }
}

/// Assemble run again over an earlier attempt of it that didn't end (QA 3):
/// what of BUILT's that one made comes down first, the last made first, as
/// nothing is made anew where it is in use, nor by pvcreate over a group's
/// physical volume.  Not what was open as that one began (WAS), nor, where
/// one won't come down or load is to stop, the rest: the command that makes
/// that anew says so.  The signal that stopped it, if one did (text mode).
fn undo_assemble(
    built: &Built,
    was: &[String],
    is_open: &dyn Fn(&str) -> bool,
    step: Step<'_>,
    sys: &Sys,
    ev: &mut Events<'_>,
    log: &mut Option<std::fs::File>,
) -> Option<i32> {
    log_line(
        log,
        "what an earlier attempt of the assemble stage left comes down first:",
    );
    let at = At {
        stage: Stage::Assemble,
        n: 0,
        part: None,
    };
    for u in built.undo.iter().rev() {
        if u.nodes.iter().any(|n| was.contains(n)) {
            continue;
        }
        let open = !u.wipe.is_empty() || u.nodes.iter().any(|n| is_open(n));
        for c in open.then_some(&u.close).into_iter().chain(&u.wipe) {
            if ev.stop_asked() {
                return None;
            }
            if let Err(e) = step(c, log, sys, ev, &at) {
                log_line(log, &format!("FAILED: {}", e.text));
                return crate::sys::term_taken();
            }
        }
    }
    None
}

/// What an earlier run that didn't end, or whose boot stage failed, may have
/// left mounted comes off before stage S goes on, the last mounted first.
/// In `RUN_DIR` (`commands::run_mounts`): the btrfs top levels, which the
/// format, restore and boot stages mount and unmount, and, for format and
/// close, format's keystore.  mkfs refuses a mounted device (audit exec-1),
/// so does the partition stage (audit r2rerun-3), and the kernel to mount a
/// file system twice at one place.  In OPTS's target: the restored system's
/// true over its os-prober (`qubes::os_prober_off`), once for each boot stage
/// that ended while it remade grub.cfg.  Under it, boot run again would give
/// true the access time of os-prober, and the archiver write os-prober's
/// contents into true.  Only load's own mount points for this layout and
/// target, whatever is mounted there, and never lazily.  Err: why one won't
/// come off.
///
/// But for format nothing comes off while a command of a killed run may
/// still write below it (`names_a_path`): umount itself sees only open files
/// and working directories.  A second load at the same time, by hand, isn't
/// noticed between two of its commands: text mode has no lock.
fn unmount_leftovers(
    s: Stage,
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    log: &mut Option<std::fs::File>,
) -> Result<(), String> {
    let mut ours = super::commands::run_mounts(layout);
    ours.push(super::qubes::os_prober_at(&opts.target));
    if !matches!(s, Stage::Format | Stage::Close) {
        let keystore = format!("{RUN_DIR}/{}", super::commands::KEYSTORE);
        ours.retain(|at| *at != keystore);
    }
    let Some(info) = sys.read("/proc/self/mountinfo") else {
        return Ok(());
    };
    let mut at: Vec<String> = crate::mounts::parse_mountinfo(&info)
        .into_iter()
        .map(|m| m.target)
        .filter(|t| ours.contains(t))
        .collect();
    at.reverse();
    if s != Stage::Format {
        for a in &at {
            let who = names_a_path(a, sys);
            if !who.is_empty() {
                return Err(format!(
                    "{a}: an earlier run left it mounted, and a process that names it still runs: {}; wait until it has ended, or end it, then run this again",
                    who.join(", ")
                ));
            }
        }
    }
    let mut left = Ok(());
    for a in at {
        let status = sys.run_code("umount", &[&a]).map(|(_, status)| status);
        let done = status == Some(0);
        log_line(
            log,
            &format!(
                "{} {a}: an earlier run left it mounted",
                if done { "unmounted" } else { "FAILED to unmount" }
            ),
        );
        if !done && left.is_ok() {
            let why = match status {
                Some(n) => format!("umount failed (exit status {n}): a program may be using it, or something is mounted below it"),
                None => "umount isn't there, or didn't end in time".into(),
            };
            left = Err(format!(
                "{a}: an earlier run left it mounted, and it can't be unmounted: {why}; put that right, then run this again"
            ));
        }
    }
    left
}

/// The tree's folders that the boot stage binds this system's own onto
/// (`logcopy::HOST_BINDS`) where something is mounted that the mount stage
/// didn't: a boot stage that failed or was killed leaves them, and a copy would go
/// into this system's /dev and /run.  Only these very places: Ubuntu Core's
/// partitions are below /run.  (No such list on another kernel, whose boot stage
/// binds nothing.)
fn over_the_tree(target: &str, mount_points: &[String], sys: &Sys) -> Vec<String> {
    let info = sys.read("/proc/self/mountinfo").unwrap_or_default();
    let all = crate::mounts::parse_mountinfo(&info);
    let places = super::logcopy::HOST_BINDS.iter().map(|d| format!("{target}/{d}"));
    let over = |at: &String| {
        let Some(seen) = crate::mounts::seen_at(&all, at) else {
            return false;
        };
        // (The backup's own file system there isn't on another at that place.)
        let on_another = || all.iter().any(|m| m.id == seen.parent && m.target == *at);
        !mount_points.contains(at) || on_another()
    };
    places.filter(over).collect()
}

/// The restore stage's refusal for the places OVER (`over_the_tree`), and what to
/// run first.  LOST: once closed, a container couldn't be opened again
/// (`status::lost_key_problems`), so the places are unmounted alone.
fn over_problem(target: &str, over: &[String], b: &Built, lost: bool) -> (Problem, String) {
    let opens = b.stage(Stage::Open).iter().any(|c| !c.is_note());
    let first = if lost {
        let places: Vec<String> = over.iter().map(|p| super::shell_quote(p)).collect();
        format!("umount --recursive {}", places.join(" "))
    } else if opens {
        "--only close, then --only open, then --only mount".into()
    } else {
        "--only close, then --only mount".into()
    };
    let way = format!("{first}, then this again");
    let text = format!(
        "something is still mounted at {}, probably this system's own folders, left there by a boot stage that failed or was stopped: the copy would write into them; run {way}",
        over.join(", ")
    );
    let x = Problem::new(ProblemCode::TreeNotTargets, text)
        .with("target", target)
        .with("path", over[0].as_str());
    (x, way)
}

/// The processes with the path AT, or one below it, in their arguments (a
/// script's text too), but load itself and what started it: `PID (PROGRAM)`.
/// None where /proc can't be read.
fn names_a_path(at: &str, sys: &Sys) -> Vec<String> {
    let mut own = vec![std::process::id()];
    // (The parent's number is the second field after the name, which is in
    // parentheses and may have any in it.)
    let parent = |pid: &u32| {
        let stat = sys.read(&format!("/proc/{pid}/stat"))?;
        stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse::<u32>().ok()
    };
    while let Some(p) = own.last().and_then(parent).filter(|p| *p != 0 && !own.contains(p)) {
        own.push(p);
    }
    let part = |c: char| c.is_alphanumeric() || "-_.+".contains(c);
    let named = |args: &str| {
        args.match_indices(at).any(|(i, _)| {
            let (before, after) = (args[..i].chars().next_back(), args[i + at.len()..].chars().next());
            !before.is_some_and(|c| part(c) || c == '/') && !after.is_some_and(part)
        })
    };
    let all = sys.list("/proc").into_iter().filter_map(|p| p.parse::<u32>().ok());
    all.filter(|p| !own.contains(p))
        .filter_map(|p| {
            let args = sys.read(&format!("/proc/{p}/cmdline")).filter(|a| named(a))?;
            let program = args.split('\0').next().unwrap_or_default();
            Some(format!("{p} ({})", program.rsplit('/').next().unwrap_or_default()))
        })
        .collect()
}

/// The marks `anew::LEFT` of P's targets are MARKS now, and none stays under
/// another name the disk had.
fn mark_left(sys: &Sys, marks: &[(String, String)], p: &plan::Planned) -> Result<(), String> {
    let had = status::disk_marked(anew::LEFT, &p.mapping, &p.system, sys);
    write_records(sys, marks)?;
    let mut old = had.iter().filter(|f| marks.iter().all(|(m, _)| m != *f));
    old.try_for_each(|f| forget_mark(sys, f))
}

/// What a run says at its end of the snapshots M; IS_BOOTED: the boot stage is
/// done; LATER: they have a stage of their own, after that, and whether the lists on the
/// btrfs's say that the system is complete.
fn missing_text(m: &Missing, is_booted: bool, later: Option<bool>) -> String {
    let what = if is_booted {
        "the system is restored and complete"
    } else {
        "the system's own files are restored"
    };
    let list = |of: &mut dyn Iterator<Item = &Lacks>| {
        let lines = of.map(|x| format!("\n  {}", x.text));
        lines.collect::<String>()
    };
    let absent = list(&mut m.absent());
    if !m.is_failure() {
        return format!("{what}, without the btrfs snapshots that aren't in the backup:{absent}");
    }
    let mut text = format!("{what}, but {}:{}", m.count(), list(&mut m.failed()));
    if m.failed().any(|x| x.kept.is_some()) {
        text += &format!("\n{}", late::HOW_KEPT);
    }
    let by_hand = |x: &Lacks| x.text.contains(snapshots::BEFORE_RESTART);
    text += if m.failed().all(by_hand) {
        // (To restore them again wouldn't help.)
        if is_booted {
            ""
        } else {
            "\nThe boot and close stages are still to come."
        }
    } else if is_booted && later == Some(true) {
        MAKE_LATER
    } else if is_booted && later == Some(false) {
        MAKE_NOW
    } else if is_booted {
        "\nThey are still in the backup.  To try them again, while this system stays on: --only open (where the disks are encrypted, or hold LVM, RAID or a pool), then this load again with --through close.  It keeps the snapshots that are whole."
    } else {
        "\nThey are still in the backup.  The boot and close stages make the system start without them; run those first."
    };
    if !absent.is_empty() {
        text += &format!("\nNot in the backup, so not made:{absent}");
    }
    text
}

/// What to do about snapshots that are missing where they have a stage of their own.
const MAKE_LATER: &str = "\nThe system can be started without them, and they are still in the backup.  To make them, now or later: in this rescue system, --only open (where the disks are encrypted, or hold LVM, RAID or a pool; a container that the restored system opens by a key file of its own needs that file then, by --key-file), then this load again with --through close.  It makes only those that are missing, and leaves the system itself as it is then.  If you have started that system, shut it down before (don't hibernate it).  A snapshot that the system mounts may be there unfinished or empty.  Change nothing in it: what you change in an unfinished one is lost when it is made, and an empty one that has files then isn't made.";

/// With --erase, as no record then says that load wrote the table.
const LATER_NO_ERASE: &str = "\nAfter a restart, leave --erase out of this load: with it, the load would begin anew and erase this system.";

/// The same where a restart would make load forget that the system is complete.
const MAKE_NOW: &str = "\nThe system can be started without them, and they are still in the backup.  But make them BEFORE you restart this rescue system: the disks don't say that the system is complete, so after a restart load would restore it again, over what was changed in it, or refuse.  To make them: --only open (where the disks are encrypted, or hold LVM, RAID or a pool; a container that the restored system opens by a key file of its own needs that file then, by --key-file), then this load again with --through close.";

/// What to do where a run could go over a system in use (`status::in_doubt`).
const IN_DOUBT: &str = ".  So nothing more was run.  Where the disks are encrypted, or hold LVM, RAID or a pool, run --only open first.  To restore over that system all the same: --only mount, --only restore, then --through close.  To start again: --only partition with --erase, then --through close";

/// M, for `status::missing_snapshots`.  A mark that can't be written ends nothing: the
/// run says it all the same.
fn write_missing(sys: &Sys, mark: &str, m: &Missing, log: &mut Option<std::fs::File>) {
    let text = format!("{mark}{}", m.mark());
    if let Err(e) = write_mark(sys, &status::snapshots_failed_marker(), &text) {
        log_line(log, &format!("note: {e}"));
    }
}

/// The UUIDs of the snapshots that this session's restore stages made exact, a
/// line for each (load/snapshots.rs).
fn whole_snapshots() -> String {
    format!("{RUN_DIR}/{}", snapshots::WHOLE)
}

/// Removes the marks of a copy begun on P's targets.
fn forget_copy(sys: &Sys, p: &plan::Planned) {
    let _ = forget_mark(sys, &status::snapshots_failed_marker());
    let _ = forget_mark(sys, &status::snapshots_done_marker());
    let _ = forget_mark(sys, &status::restore_started_marker());
    for m in status::disk_marked(status::COPIED, &p.mapping, &p.system, sys) {
        let _ = forget_mark(sys, &m);
    }
}

/// Says that the last of LATE's snapshots failed in the command at AT, in the log
/// and as an event; and the line for standard error.
fn snapshot_failed(
    late: &Run,
    log: &mut Option<std::fs::File>,
    ev: &mut Events<'_>,
    at: &At,
) -> String {
    let Some(x) = late.failed.last() else {
        return String::new();
    };
    let what = if x.is_absent {
        "a btrfs snapshot isn't made"
    } else {
        "a btrfs snapshot, load goes on without it"
    };
    let text = format!("WARNING: {what}: {}", x.text());
    log_line(log, &text);
    if x.is_absent {
        ev.emit(warning_event(at, &text));
        return format!("bko-holt load: {}: {text}\n", at.stage.name());
    }
    ev.emit(
        jsonout::event(if x.skipped {
            "snapshot_skipped"
        } else {
            "snapshot_failed"
        })
        .set("stage", at.stage.name())
        .set("n", at.n)
        .set("path", x.late.name.clone())
        .set("at", x.late.at.clone())
        .set("cause", jsonout::clipped(&x.cause, 4096))
        .set("kept_as", Value::Null)
        .set("text", jsonout::clipped(&x.text(), 4096))
        .build(),
    );
    format!("bko-holt load: {}: {text}\n", at.stage.name())
}

/// The `warning` event of the command at AT that says TEXT.
fn warning_event(at: &At, text: &str) -> Value {
    jsonout::event("warning")
        .set("stage", at.stage.name())
        .set("n", at.n)
        .set("source", "cmd")
        .set("text", jsonout::clipped(text, 4096))
        .set("item", Value::Null)
        .build()
}

/// The restore stage ended before its copy wrote anything: its MARKS name
/// the snapshot they did before, if any.
fn nothing_copied(sys: &Sys, marks: &[(String, String)], log: &mut Option<std::fs::File>) {
    log_line(log, "nothing was copied");
    let _ = write_records(sys, marks);
}

/// The partition stage's record of each table it wrote (`target::table_record`),
/// through SYS as `write_mark`.
fn write_records(sys: &Sys, records: &[(String, String)]) -> Result<(), String> {
    for (path, text) in records {
        write_file(&sys.p(path).to_string_lossy(), text, false)?;
    }
    Ok(())
}

fn st_word(s: State) -> &'static str {
    match s {
        State::Done => "done",
        State::Nothing => "nothing to do",
        State::Partly => "partly done",
        State::NotDone => "not done",
        State::Unknown => "can't tell",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The forms a plan has (tests/corpus).
    #[test]
    fn a_shells_commands_are_known() {
        let by = |a: &[&str]| by_shell(&Cmd::new(a).argv);
        for a in [
            &["sh", "-c", "a | b"][..],
            &["bash", "-c", "a | b"],
            &["chroot", "/mnt/bko-target", "sh", "-c", "a"],
            &["chroot", "/mnt/bko-target", "/bin/bash", "-c", "a"],
        ] {
            assert!(by(a), "{a:?}");
        }
        for a in [
            &["rustic-bko", "restore", "/mnt/bko-target"][..],
            &["chroot", "/mnt/bko-target", "update-grub"],
            &["cp", "/mnt/bko-target/usr/bin/sh", "/mnt/x"],
        ] {
            assert!(!by(a), "{a:?}");
        }
    }

    /// A panic while text mode's command runs ends the command, whose
    /// output then ends; the guard's usual end leaves it alone.
    #[test]
    fn a_panic_ends_the_running_command() {
        let cat = || {
            let mut c = Command::new("cat")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let (i, o) = (c.stdin.take().unwrap(), c.stdout.take().unwrap());
            let c = Running {
                child: c,
                shell: true,
            };
            (c, i, o)
        };
        // Its input stays open, so only the kill ends it.
        let (child, input, mut output) = cat();
        let r = std::thread::spawn(move || {
            let _child = child;
            panic!("the test's panic");
        })
        .join();
        assert!(r.is_err());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = tx.send(output.read_to_string(&mut s).map(|_| s));
        });
        let said = rx.recv_timeout(Duration::from_secs(60));
        assert_eq!(said.expect("cat still runs").unwrap(), "");
        drop(input);

        let (child, mut input, mut output) = cat();
        drop(child);
        input.write_all(b"still here").unwrap();
        drop(input);
        let mut s = String::new();
        output.read_to_string(&mut s).unwrap();
        assert_eq!(s, "still here");
    }

    /// A file written into the restored system (Proxmox's
    /// /etc/kernel/proxmox-boot-uuids, rewritten after proxmox-boot-tool
    /// init) keeps the mode it has; only `RUN_DIR`'s own files are made 0600.
    #[test]
    fn write_file_keeps_a_target_files_mode() {
        use std::os::unix::fs::PermissionsExt;
        let t = Tree::new("load-exec-write-mode");
        let f = t.root().join("etc/kernel/proxmox-boot-uuids");
        t.file("/etc/kernel/proxmox-boot-uuids", "OLD\n");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        let c = Cmd::write_file(&f.to_string_lossy(), "1234-ABCD\n".to_string());
        assert_eq!(run_cmd(&c, &mut None, &Sys::host()), Ok(Vec::new()));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "1234-ABCD\n");
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o7777,
            0o644
        );
        // A new one, in a directory that isn't there yet, is made too.
        let n = t.root().join("etc/new/dir/file");
        assert_eq!(
            run_cmd(
                &Cmd::write_file(&n.to_string_lossy(), "x".to_string()),
                &mut None,
                &Sys::host()
            ),
            Ok(Vec::new())
        );
        assert_eq!(std::fs::read_to_string(&n).unwrap(), "x");
        // One the step says is private (LILO's copy of lilo.conf): 0600,
        // new or not.
        let l = t.root().join("etc/lilo.conf.bko-holt");
        assert_eq!(
            run_cmd(
                &Cmd::write_file(&l.to_string_lossy(), "password=x\n".to_string()).private(),
                &mut None,
                &Sys::host()
            ),
            Ok(Vec::new())
        );
        assert_eq!(
            std::fs::metadata(&l).unwrap().permissions().mode() & 0o7777,
            0o600
        );
        std::fs::set_permissions(&l, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            run_cmd(
                &Cmd::write_file(&l.to_string_lossy(), "password=y\n".to_string()).private(),
                &mut None,
                &Sys::host()
            ),
            Ok(Vec::new())
        );
        assert_eq!(std::fs::read_to_string(&l).unwrap(), "password=y\n");
        assert_eq!(
            std::fs::metadata(&l).unwrap().permissions().mode() & 0o7777,
            0o600
        );
    }

    /// A target file that is a symbolic link, or in a directory that is
    /// one, is refused, plain or private, and nothing is written where it
    /// points: from the rescue system an absolute link names the rescue
    /// system's own file.
    #[test]
    fn write_file_refuses_a_target_symlink() {
        let t = Tree::new("load-exec-write-symlink");
        let host = t.root().join("host");
        t.file("/host/file", "HOST\n");
        std::fs::create_dir_all(t.root().join("etc")).unwrap();
        let f = t.root().join("etc/lilo.conf.bko-holt");
        std::os::unix::fs::symlink(host.join("file"), &f).unwrap();
        for c in [
            Cmd::write_file(&f.to_string_lossy(), "password=x\n".to_string()),
            Cmd::write_file(&f.to_string_lossy(), "password=x\n".to_string()).private(),
        ] {
            let e = run_cmd(&c, &mut None, &Sys::host()).unwrap_err();
            assert!(
                e.starts_with(&format!(
                    "{}: a symbolic link in the restored system",
                    f.display()
                )),
                "{e}"
            );
        }
        // The directory a link: /etc/kernel -> the host's directory.
        let k = t.root().join("etc/kernel");
        std::os::unix::fs::symlink(&host, &k).unwrap();
        let u = k.join("proxmox-boot-uuids");
        let e = run_cmd(
            &Cmd::write_file(&u.to_string_lossy(), "1234-ABCD\n".to_string()),
            &mut None,
            &Sys::host(),
        )
        .unwrap_err();
        assert!(
            e.starts_with(&format!(
                "{}: a symbolic link in the restored system",
                k.display()
            )),
            "{e}"
        );
        assert_eq!(
            std::fs::read_to_string(host.join("file")).unwrap(),
            "HOST\n"
        );
        assert!(!host.join("proxmox-boot-uuids").exists());
    }

    /// A step's file named with a `..`, or relative, is refused before
    /// anything is made or written: `RUN_DIR/lvm/../../..` is under `RUN_DIR`
    /// by its words only, and once was written as bko-holt's own, its
    /// directory made 0700 (ext-audit 001).  So too a target path with a
    /// `..` (a layout's LILO conf).
    #[test]
    fn write_file_refuses_dotdot_and_relative_paths() {
        use std::os::unix::fs::PermissionsExt;
        let t = Tree::new("load-exec-write-dotdot");
        t.dir("/etc");
        let etc = t.p("/etc");
        std::fs::set_permissions(&etc, std::fs::Permissions::from_mode(0o755)).unwrap();
        // RUN_DIR/lvm/../../.. is /: this names the tree's etc/x.vg.
        let lexical = format!("{RUN_DIR}/lvm/../../..{}", etc.join("x.vg").display());
        assert!(std::path::Path::new(&lexical).starts_with(RUN_DIR));
        let target = format!(
            "{}/etc/../../outside/lilo.conf.bko-holt",
            t.p("/t").display()
        );
        for path in [lexical.as_str(), target.as_str(), "etc/x", "x.vg"] {
            for c in [
                Cmd::write_file(path, "x\n".to_string()),
                Cmd::write_file(path, "x\n".to_string()).private(),
            ] {
                let e = run_cmd(&c, &mut None, &Sys::host()).unwrap_err();
                assert_eq!(
                    e,
                    format!(
                        "{path}: not an absolute path without `..`, so bko-holt doesn't write it"
                    )
                );
            }
        }
        assert!(!etc.join("x.vg").exists());
        assert!(!t.p("/outside").exists() && !t.p("/t").exists());
        assert_eq!(
            std::fs::metadata(&etc).unwrap().permissions().mode() & 0o7777,
            0o755
        );
        for dir in [
            format!("{RUN_DIR}/lvm/../../..{}", etc.display()),
            "rel/dir".to_string(),
        ] {
            let e = mkdir_private(std::path::Path::new(&dir)).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{dir}");
        }
        assert_eq!(
            std::fs::metadata(&etc).unwrap().permissions().mode() & 0o7777,
            0o755
        );
    }

    /// Only a regular file is written: a FIFO at the file's place is
    /// refused at once (its open would wait for a reader), a directory too,
    /// and a symbolic link, even a dangling one, is never written through
    /// nor made.  An existing file is written in place: its hard links see
    /// the new text (ext-audit 001).
    #[test]
    fn write_file_writes_regular_files_only() {
        use std::os::unix::fs::MetadataExt;
        let tree = Tree::new("load-exec-write-regular");
        tree.dir("/etc");
        let fifo = tree.p("/etc/lilo.conf.bko-holt");
        let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        let path = fifo.to_string_lossy().into_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let cmd = Cmd::write_file(&path, "password=x\n".to_string()).private();
            let _ = tx.send(run_cmd(&cmd, &mut None, &Sys::host()));
        });
        let err = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("a write to a FIFO waited for a reader")
            .unwrap_err();
        assert_eq!(err, format!("{}: not a regular file", fifo.display()));
        tree.dir("/etc/d");
        let dir = tree.p("/etc/d");
        let err = write_regular(&dir.to_string_lossy(), "x", false).unwrap_err();
        assert_eq!(err.to_string(), "not a regular file");
        // A dangling link: write_file refuses it as a link in the restored
        // system; write_regular (RUN_DIR's files too) as a link.
        let gone = tree.p("/gone");
        let link = tree.p("/etc/l");
        std::os::unix::fs::symlink(&gone, &link).unwrap();
        for private in [false, true] {
            let err = write_regular(&link.to_string_lossy(), "x", private).unwrap_err();
            assert_eq!(
                err.to_string(),
                "a symbolic link, which bko-holt doesn't write through"
            );
        }
        assert!(!gone.exists());
        // In place: the restored file's hard link sees the new text, and
        // the inode is the same.
        tree.file("/etc/kernel/proxmox-boot-uuids", "OLD-OLD-OLD\n");
        let file = tree.p("/etc/kernel/proxmox-boot-uuids");
        let hard = tree.p("/etc/kernel/hard");
        std::fs::hard_link(&file, &hard).unwrap();
        let ino = std::fs::metadata(&file).unwrap().ino();
        let cmd = Cmd::write_file(&file.to_string_lossy(), "1234-ABCD\n".to_string());
        assert_eq!(run_cmd(&cmd, &mut None, &Sys::host()), Ok(Vec::new()));
        assert_eq!(std::fs::read_to_string(&hard).unwrap(), "1234-ABCD\n");
        assert_eq!(std::fs::metadata(&file).unwrap().ino(), ino);
    }

    /// A key step runs with `BKO_HOLT` set to this bko-holt (the test
    /// binary here), so its `"${BKO_HOLT:-bko-holt}" key-path` finds it on
    /// PATH or not, in text mode (`run_cmd`) and under --json
    /// (`run_cmd_json`); a step that isn't a key step gets the
    /// environment as it is.
    #[test]
    fn a_key_step_is_given_bko_holt() {
        let t = crate::testutil::Tree::new("load-exec-bko-holt-env");
        let out = t.p("/env");
        let script = format!("printf %s \"${{BKO_HOLT-unset}}\" > {}", out.display());
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let never = || false;
        let read = || std::fs::read_to_string(&out).unwrap();
        let key = Cmd::new(&["sh", "-c", &script]).key_step();
        let mut plain = Cmd::new(&["sh", "-c", &script]);
        plain.env.push(("BKO_HOLT".into(), "untouched".into()));
        assert_eq!(run_cmd(&key, &mut None, &Sys::host()), Ok(Vec::new()));
        assert_eq!(read(), exe);
        assert_eq!(run_cmd(&plain, &mut None, &Sys::host()), Ok(Vec::new()));
        assert_eq!(read(), "untouched");
        let at = At {
            stage: Stage::Boot,
            n: 1,
            part: None,
        };
        assert!(run_cmd_json(&key, &mut None, &Sys::host(), &mut Events::none(&never), &at).is_ok());
        assert_eq!(read(), exe);
    }

    /// A command that `warns` gives back its stderr's warning lines when it
    /// succeeds; one that doesn't gives back nothing; a failure ends with
    /// its stderr's last lines.
    #[test]
    fn run_cmd_warnings() {
        let s = Sys::host();
        let script = "echo 'x: warning: one' >&2; echo other >&2; echo 'x: warning: two' >&2";
        let c = Cmd::new(&["sh", "-c", script]);
        assert_eq!(run_cmd(&c, &mut None, &s), Ok(Vec::new()));
        assert_eq!(
            run_cmd(&c.clone().warns(), &mut None, &s),
            Ok(vec![
                "x: warning: one".to_string(),
                "x: warning: two".to_string()
            ])
        );
        let e = run_cmd(
            &Cmd::new(&[
                "sh",
                "-c",
                &format!("{script}; echo 'x: 1 failed' >&2; exit 1"),
            ])
            .warns(),
            &mut None,
            &s,
        )
        .unwrap_err();
        assert!(e.ends_with("x: warning: two\n    x: 1 failed"), "{e}");
    }

    /// vgcfgrestore's failure names it where vgname.rs's script runs it, as
    /// the events do; any other script's says sh.
    #[test]
    fn a_failed_vgcfgrestore_behind_its_script() {
        use std::os::unix::process::ExitStatusExt;
        let opened = [super::super::vgname::Opened { name: "vg0".into(), uuid: None }];
        let plain = Cmd::new(&["vgcfgrestore", "--file", "/run/x.vg", "vg0"]);
        let c = super::super::vgname::restore_step(&opened, "vg0", plain.clone());
        let other = Cmd::new(&["sh", "-c", "vgcfgrestore vg0"]);
        let status = std::process::ExitStatus::from_raw(5 << 8);
        for (c, prog) in [(&c, "vgcfgrestore"), (&plain, "vgcfgrestore"), (&other, "sh")] {
            let e = failed_text(c, &c.argv[0], &status, "no", &["no"]);
            assert_eq!(e, format!("{prog} failed (exit status: 5):\n    no"));
        }
        assert_eq!(c.argv[0], "sh");
    }

    /// The archiver's failure says what its last lines leave out: ssh's
    /// reason its sftp login failed, which rustic-bko writes above its
    /// multi-line summary (the real-sftp test, case 3); the tail as before.
    /// Another command's failure: as before.
    #[test]
    fn an_archiver_failure_says_ssh_s_reason() {
        let t = Tree::new("load-exec-ssh-reason");
        t.file("/err", crate::sftp::tests::RUSTIC_REFUSED);
        let script = format!("cat {} >&2; exit 1", t.p("/err").display());
        let s = Sys::host();
        let e = run_cmd(&Cmd::new(&["sh", "-c", &script]).archiver(), &mut None, &s).unwrap_err();
        assert!(
            e.starts_with("sh failed (exit status: 1): failed to connect to the remote host: bkosftpusr@otterhost-sftp: Permission denied (publickey)\n    Unexpected (temporary) at stat, context: "),
            "{e}"
        );
        assert!(e.ends_with("    disabled backtrace (set 'RUST_BACKTRACE=\"1\"' environment variable to enable)"), "{e}");
        assert_eq!(e.lines().count(), 6, "{e}");
        let e = run_cmd(&Cmd::new(&["sh", "-c", &script]), &mut None, &s).unwrap_err();
        assert!(e.starts_with("sh failed (exit status: 1):\n    Unexpected (temporary)"), "{e}");
        // Said in the tail already: not twice.
        let e = run_cmd(
            &Cmd::new(&["sh", "-c", "echo 'subprocess ssh: Host key verification failed.' >&2; exit 1"]).archiver(),
            &mut None,
            &s,
        )
        .unwrap_err();
        assert_eq!(e, "sh failed (exit status: 1):\n    subprocess ssh: Host key verification failed.");
    }

    /// rustic-bko's exit 1 (B1): the failure names the files it could not
    /// restore (and how many), not its "Some additional details" lines, and
    /// points to `check --read-data`; more than the shown few are counted;
    /// another command's stderr with the same lines is as before.
    #[test]
    fn an_archiver_failure_names_the_files_it_could_not_restore() {
        let t = Tree::new("load-exec-lost-files");
        let err = "[ERROR] restore srv/b1/big3.bin: contents not restored: blob d212f979 from pack bcb8f0a3 not decrypted: `rustic_core` experienced an error related to `cryptographic operations`.\nerror: `rustic_core` experienced an error related to `restore`.\n\nMessage:\nThe contents of `1` files could not be restored; see the errors above.\n\nSome additional details ...\n\nBacktrace:\ndisabled backtrace (set 'RUST_BACKTRACE=\"1\"' environment variable to enable)\n";
        t.file("/err", err);
        let script = format!("cat {} >&2; exit 1", t.p("/err").display());
        let s = Sys::host();
        let e = run_cmd(&Cmd::new(&["sh", "-c", &script]).archiver(), &mut None, &s).unwrap_err();
        assert_eq!(
            e,
            "sh failed (exit status: 1): the contents of 1 file could not be restored, so it has no contents on the target:\n    srv/b1/big3.bin\n    To find what is damaged in the repository, run `rustic-bko check --read-data` on it."
        );
        assert!(!e.contains("Backtrace"), "{e}");
        // Many: the first LOST_FILES_SHOWN, then a count.
        let many: String = (0..13)
            .map(|i| format!("[ERROR] restore d/f{i}: contents not restored: blob x\n"))
            .collect();
        t.file("/err2", &many);
        let script = format!("cat {} >&2; exit 1", t.p("/err2").display());
        let e = run_cmd(&Cmd::new(&["sh", "-c", &script]).archiver(), &mut None, &s).unwrap_err();
        assert!(e.contains("the contents of 13 files could not be restored, so they have no contents"), "{e}");
        assert!(e.contains("\n    d/f9\n"), "{e}");
        assert!(!e.contains("d/f10"), "{e}");
        assert!(e.contains("... and 3 more; the log names every one"), "{e}");
        // Not the archiver: its stderr is as it was.
        let e = run_cmd(&Cmd::new(&["sh", "-c", &script]), &mut None, &s).unwrap_err();
        assert!(e.contains("[ERROR] restore d/f12"), "{e}");
        assert!(!e.contains("check --read-data"), "{e}");
    }

    /// With no ssh reason, the archiver's failure says rustic-bko's own
    /// `Message:`, which sits above its last 5 lines: a missing repository
    /// path's `No repository config file found` (the real-sftp test, case
    /// 3); not twice when the tail has it; another command's: as before.
    #[test]
    fn an_archiver_failure_says_rustic_s_message() {
        let t = Tree::new("load-exec-rustic-message");
        t.file("/err", crate::sftp::tests::RUSTIC_NO_CONFIG);
        let script = format!("cat {} >&2; exit 1", t.p("/err").display());
        let s = Sys::host();
        let e = run_cmd(&Cmd::new(&["sh", "-c", &script]).archiver(), &mut None, &s).unwrap_err();
        assert!(
            e.starts_with("sh failed (exit status: 1): No repository config file found for opendal:sftp:. Please check the repository.\n    "),
            "{e}"
        );
        assert!(e.ends_with("    disabled backtrace (set 'RUST_BACKTRACE=\"1\"' environment variable to enable)"), "{e}");
        assert_eq!(e.lines().count(), 6, "{e}");
        let e = run_cmd(&Cmd::new(&["sh", "-c", &script]), &mut None, &s).unwrap_err();
        assert!(e.starts_with("sh failed (exit status: 1):\n    "), "{e}");
        assert!(!e.contains("No repository"), "{e}");
        let e = run_cmd(
            &Cmd::new(&["sh", "-c", "printf 'Message:\\nno such repo\\n' >&2; exit 1"]).archiver(),
            &mut None,
            &s,
        )
        .unwrap_err();
        assert_eq!(e, "sh failed (exit status: 1):\n    Message:\n    no such repo");
        // A paragraph of 2 lines, both in the tail: not twice either.
        let e = run_cmd(
            &Cmd::new(&["sh", "-c", "printf 'Message:\\nno such\\nrepo\\n\\nmore\\n' >&2; exit 1"]).archiver(),
            &mut None,
            &s,
        )
        .unwrap_err();
        assert_eq!(e, "sh failed (exit status: 1):\n    Message:\n    no such\n    repo\n    \n    more");
    }

    /// Set in `text_term_child`'s process: `idle`, or the directory of its
    /// files.
    const TEXT_TERM_CHILD: &str = "BKO_HOLT_TEST_TEXT_TERM_CHILD";

    /// In a process of its own (`text_mode_sigterm_ends_the_command_first`'s),
    /// with text mode's handlers: a SIGTERM with no command running ends it
    /// at once (`idle`); one that comes while a command with an sftp
    /// repository's variables runs goes on to the command, then its ssh
    /// master's socket gets `ssh -O exit` (the fake ssh on PATH), then
    /// run_cmd fails, for the process to die of it.
    #[test]
    fn text_term_child() {
        let Some(v) = std::env::var_os(TEXT_TERM_CHILD) else {
            return;
        };
        assert!(crate::sys::catch_term_signals());
        let me = std::process::id() as i32;
        if v == "idle" {
            crate::sys::send_signal(me, crate::sys::SIGTERM);
            std::thread::sleep(Duration::from_secs(5));
            println!("TERM-CHILD-SURVIVED");
            return;
        }
        let d = std::path::PathBuf::from(v);
        let script = format!(
            "echo $$ > {0}/pid.t; mv {0}/pid.t {0}/pid; printf %s \"$XDG_STATE_HOME\" > {0}/st.t; mv {0}/st.t {0}/st; exec sleep 30",
            d.display()
        );
        let mut c = Cmd::new(&["sh", "-c", &script]);
        c.env = vec![("OPENDAL_ENDPOINT".into(), "ssh://nas:22".into())];
        let st = d.join("st");
        std::thread::spawn(move || {
            let t0 = Instant::now();
            while !st.exists() && t0.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let dir = std::path::PathBuf::from(std::fs::read_to_string(&st).unwrap());
            std::fs::create_dir_all(dir.join(".ssh-connectionT")).unwrap();
            let l = std::os::unix::net::UnixListener::bind(dir.join(".ssh-connectionT/master")).unwrap();
            std::mem::forget(l);
            crate::sys::send_signal(me, crate::sys::SIGTERM);
        });
        let mut log = Some(std::fs::File::create(d.join("log")).unwrap());
        let r = run_cmd(&c, &mut log, &Sys::host());
        assert_eq!(r, Err("stopped by SIGTERM".into()));
        crate::sys::die_of(crate::sys::term_taken().unwrap());
    }

    /// Set in `text_interrupt_child`'s process: the signal it gets.
    const TEXT_INTERRUPT_CHILD: &str = "BKO_HOLT_TEST_TEXT_INTERRUPT_CHILD";

    /// In a process of its own (`text_mode_ctrl_c_leaves_what_was_made`'s):
    /// text mode's format stage, whose mkswap runs on as a signal comes.
    #[test]
    fn text_interrupt_child() {
        let Some(sig) = std::env::var_os(TEXT_INTERRUPT_CHILD) else {
            return;
        };
        // (Ignored in a background job's children.)
        crate::sys::sigint_to_default();
        assert!(crate::sys::catch_term_signals());
        let l = layout_of(&crate::load::layout::sample::bios_mbr());
        let (t, s) = blank_rescue("load-exec-interrupt", 33_554_432);
        let parts = [
            (0, 2048, 1_953_792),
            (1, 1_955_840, 3_905_536),
            (2, 5_861_376, 27_693_056),
        ];
        t.file("/dev/vdb", own_mbr(&parts));
        println!("TREE {}", t.root().display());
        let o = opts_of(&["--map", "vda=vdb", "--only", "format", "--commit"]);
        // (This session's partition stage has run.)
        for (path, text) in crate::load::target::prepare(&l, &o, &s).mapping.records {
            t.file(&path, text);
        }
        let script = format!("kill -{} $PPID; exec sleep 30", sig.to_str().unwrap());
        let step =
            |c: &Cmd, log: &mut Option<std::fs::File>, s: &Sys, ev: &mut Events<'_>, at: &At| {
                if c.argv.first().is_some_and(|p| p == "mkswap") {
                    return run_text(&Cmd::new(&["sh", "-c", &script]), log, s, ev, at);
                }
                mkfs_leaves(&t, &l, c);
                Ok(Vec::new())
            };
        let never = || false;
        let r = run_core(
            &l,
            &o,
            &s,
            &[Stage::Format],
            &step,
            &mut Events::none(&never),
        );
        println!("INTERRUPT-CHILD-RETURNED {r:?}");
    }

    /// `text_interrupt_child`, run in new processes of this test binary: it
    /// dies of a Ctrl-C (or a SIGTERM) once the command has ended, and what
    /// format had made by then is known for load's own, so format runs again
    /// without --erase.
    #[test]
    fn text_mode_ctrl_c_leaves_what_was_made() {
        use std::os::unix::process::ExitStatusExt;
        for (sig, n) in [("INT", crate::sys::SIGINT), ("TERM", crate::sys::SIGTERM)] {
            let t0 = Instant::now();
            let out = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "load::exec::tests::text_interrupt_child",
                    "--nocapture",
                    "--test-threads",
                    "1",
                ])
                .env(TEXT_INTERRUPT_CHILD, sig)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(out.status.signal(), Some(n), "{:?}: {text}", out.status);
            assert!(
                !text.contains("RETURNED") && t0.elapsed() < Duration::from_secs(20),
                "{text}"
            );
            let root = text.split("TREE ").nth(1).unwrap().lines().next().unwrap();
            let s = Sys::new(
                std::path::Path::new(root),
                Box::new(crate::sys::FakeRunner::default()),
                true,
            );
            let l = layout_of(&crate::load::layout::sample::bios_mbr());
            let log = s.read(&format!("{RUN_DIR}/log/load.log")).unwrap();
            assert!(log.contains(&format!("STOPPED: SIG{sig}")), "{log}");
            let again = opts_of(&["--map", "vda=vdb", "--only", "format", "--commit"]);
            let anew = |s: &Sys| {
                let p = plan::check(&l, &again, s).problems;
                p.iter()
                    .filter(|x| x.text.contains("anew"))
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            };
            assert_eq!(anew(&s), Vec::<String>::new());
            // Not so without its marks.
            std::fs::remove_dir_all(s.p(&format!("{RUN_DIR}/{}", anew::LEFT))).unwrap();
            assert_eq!(anew(&s).len(), 1);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    /// `text_term_child`, run in new processes of this test binary: each
    /// dies of the SIGTERM; the command's, its master ended and its
    /// directory gone first, the log telling.
    #[test]
    fn text_mode_sigterm_ends_the_command_first() {
        use std::os::unix::process::ExitStatusExt;
        let exe = std::env::current_exe().unwrap();
        let child = |v: &std::ffi::OsStr, path: Option<String>, state: Option<&std::path::Path>| {
            let mut cmd = Command::new(&exe);
            cmd.args(["--exact", "load::exec::tests::text_term_child", "--nocapture", "--test-threads", "1"])
                .env(TEXT_TERM_CHILD, v)
                .stdin(Stdio::null());
            if let Some(p) = path {
                cmd.env("PATH", p);
            }
            if let Some(s) = state {
                cmd.env(crate::sftp::STATE_VAR, s);
            }
            cmd.output().unwrap()
        };
        let out = child("idle".as_ref(), None, None);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert_eq!(out.status.signal(), Some(crate::sys::SIGTERM), "{:?}: {text}", out.status);
        assert!(!text.contains("SURVIVED"), "{text}");
        // Short, as a socket's path must be (the test directory may not).
        let short = std::path::PathBuf::from(format!("/tmp/bkoh-tt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&short);
        let state = short.join("state");
        let bin = short.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let said = short.join("ssh-said");
        std::fs::write(bin.join("ssh"), format!("#!/bin/sh\necho \"$@\" >> {}\n", said.display())).unwrap();
        crate::testutil::executable(bin.join("ssh"));
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let out = child(short.as_os_str(), Some(path), Some(&state));
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.signal(), Some(crate::sys::SIGTERM), "{:?}: {text}", out.status);
        assert!(!text.contains("RETURNED"), "{text}");
        let dir = std::fs::read_to_string(short.join("st")).unwrap();
        assert_eq!(
            std::fs::read_to_string(&said).unwrap(),
            format!("-S {dir}/.ssh-connectionT/master -O exit bko-master\n")
        );
        assert!(!std::path::Path::new(&dir).exists(), "{dir}");
        let pid: u32 = std::fs::read_to_string(short.join("pid")).unwrap().trim().parse().unwrap();
        assert!(!crate::sys::process_alive(pid), "the command {pid} still runs");
        let log = std::fs::read_to_string(short.join("log")).unwrap();
        assert!(log.contains("STOPPED: SIGTERM"), "{log}");
        let _ = std::fs::remove_dir_all(&short);
    }

    /// Set in `repo_vars_child`'s process: the file its steps write to.
    const REPO_VARS_CHILD: &str = "BKO_HOLT_TEST_REPO_VARS_CHILD";

    /// In a process of its own (`only_the_archivers_steps_get_the_repositorys_variables`'s),
    /// which has the variables: what a step sees of them, one that runs the
    /// archiver and one that doesn't, in text mode and under --json.
    #[test]
    fn repo_vars_child() {
        let Some(to) = std::env::var_os(REPO_VARS_CHILD) else {
            return;
        };
        let t = Tree::new("load-exec-repo-vars");
        let script = "env | sed -n 's/=bko-test$//p' | sort | tr '\\n' ' ' > \"$0\"";
        let mut plain = Cmd::new(&["sh", "-c", script, to.to_str().unwrap()]);
        // A step's own variable stays, whatever its name.
        plain.env.push(("RUSTIC_OWN".into(), "bko-test".into()));
        for c in [plain.clone(), plain.archiver()] {
            let seen = || std::fs::read_to_string(&to).unwrap();
            assert_eq!(run_cmd(&c, &mut None, &Sys::host()), Ok(Vec::new()));
            println!("SEEN {} text: {}", c.archiver, seen());
            assert_eq!(stream(&t, &c, &|_| false).0, Ok(Vec::new()));
            println!("SEEN {} json: {}", c.archiver, seen());
        }
    }

    /// `repo_vars_child`, run in a new process of this test binary: a step
    /// that doesn't run the archiver (every one of the boot stage's) gets
    /// none of the repository's variables, the archiver's gets them all.
    #[test]
    fn only_the_archivers_steps_get_the_repositorys_variables() {
        let t = Tree::new("load-exec-repo-vars-out");
        // Not the repository's, though alike.
        let others = ["AWSOME", "MY_AWS_KEY", "aws_key"];
        let given = REPO_VARS.map(|v| format!("{v}X"));
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "load::exec::tests::repo_vars_child",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env(REPO_VARS_CHILD, t.p("/seen"))
            .env("LC_ALL", "C")
            .envs(others.iter().map(|v| (*v, "bko-test")))
            .envs(given.iter().map(|v| (v.as_str(), "bko-test")))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
        let mut few: Vec<&str> = others.to_vec();
        few.push("RUSTIC_OWN");
        let mut all = few.clone();
        all.extend(given.iter().map(String::as_str));
        for (archiver, want) in [(false, &mut few), (true, &mut all)] {
            want.sort_unstable();
            for mode in ["text", "json"] {
                let seen = text.split(&format!("SEEN {archiver} {mode}: ")).nth(1);
                let seen: Vec<&str> = seen.unwrap().lines().next().unwrap().split(' ').collect();
                assert_eq!(seen[..seen.len() - 1], want[..], "{archiver} {mode}");
            }
        }
    }

    /// The crypttab lines dracut's step names as lost reach the terminal
    /// through a command that `warns`, as that step's is for a source with a
    /// crypttab (the script itself, its tools sh functions).
    #[test]
    fn run_cmd_crypttab_lost() {
        let s = Sys::host();
        let t = Tree::new("load-exec-crypttab");
        t.file("/tab", "swap UUID=bko-no-such none\n");
        let script = format!(
            "lsinitrd() {{ case \"$*\" in *95resume*) ;; *-f*) [ -e \"$R/ran\" ] || cat \"$R/tab\" ;; *) echo etc/crypttab ;; esac; }}; \
             dracut() {{ : > \"$R/ran\"; }}; {}",
            super::super::commands::DRACUT_ONE_IMAGE_TAB.replace("</etc/crypttab", "<\"$R/tab\"")
        );
        let mut c = Cmd::new(&["sh", "-c", &script, "sh", "6.12.0-1", "/boot/i.img"]);
        c.env.push(("R".into(), t.root().display().to_string()));
        assert_eq!(run_cmd(&c, &mut None, &s), Ok(Vec::new()));
        std::fs::remove_file(t.root().join("ran")).unwrap();
        assert_eq!(
            run_cmd(&c.warns(), &mut None, &s),
            Ok(vec!["warning: the remade initramfs /boot/i.img lacks crypttab lines the restored one had: swap (/dev/disk/by-uuid/bko-no-such); device not found".to_string()])
        );
    }

    /// A read-back runs in-process: the device as the source's passes, and
    /// a feature the source didn't have stops it, by name.
    #[test]
    fn run_cmd_reads_back() {
        use crate::sys::FakeRunner;
        let t = Tree::new("load-exec-readback");
        let img = crate::probe::ext::sample::image(0x0004, 0x0002 | 0x0040, 0x0001, "root");
        t.file("/dev/vdb1", &img);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let src = crate::probe::probe_all(&crate::bytes::MemSource(img))
            .remove(0)
            .to_json();
        let c = Cmd::read_back("/dev/vdb1", &src);
        assert_eq!(run_cmd(&c, &mut None, &s), Ok(Vec::new()));
        t.file(
            "/dev/vdb1",
            crate::probe::ext::sample::image(0x0004 | 0x1000, 0x0002 | 0x0040, 0x0001, "root"),
        );
        assert_eq!(
            run_cmd(&c, &mut None, &s),
            Err("/dev/vdb1: made with orphan_file, which the source's ext4 didn't have: the rescue image's mkfs turned it on".to_string())
        );
    }

    /// --through on the source's own disk as found, its table the source's
    /// and named with --erase: with no record that load wrote the table the
    /// partition stage runs, and every stage after it (the mount stage too,
    /// though something is mounted where it mounts); with the record, the
    /// stages status shows done are skipped, as before.
    #[test]
    fn through_runs_the_partition_stage_on_a_table_load_did_not_write() {
        use crate::load::layout::sample;
        use crate::load::{Parsed, parse_args, target};
        use crate::sys::FakeRunner;
        use crate::testutil::Tree;
        let t = Tree::new("load-exec-through");
        let mut table = vec![0u8; 512];
        table[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
        for (slot, start, n) in [
            (0, 2048, 1_953_792),
            (1, 1_955_840, 3_905_536),
            (2, 5_861_376, 27_693_056),
        ] {
            crate::parttable::build::mbr_entry(&mut table, slot, 0, 0x83, start, n);
        }
        t.disk("vdb", "253:16", &table, 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file("/proc/self/mountinfo", "36 35 0:50 / /mnt/bko-target rw - tmpfs tmpfs rw\n37 36 0:51 / /mnt/bko-target/boot rw - tmpfs tmpfs rw\n");
        t.file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        for p in [
            "wipefs",
            "dd",
            "sfdisk",
            "udevadm",
            "mke2fs",
            "tune2fs",
            "mkswap",
            "mkfs.btrfs",
            "btrfs",
            "mkdir",
            "mount",
            "umount",
            "chroot",
            "cp",
            "sh",
            "bash",
        ] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let o = match parse_args(&[
            "l.json".into(),
            "--map".into(),
            "vda=vdb".into(),
            "--erase".into(),
            "/dev/vdb".into(),
            "--through".into(),
            "mount".into(),
        ])
        .unwrap()
        {
            Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let stages = [
            Stage::Partition,
            Stage::Assemble,
            Stage::Format,
            Stage::Mount,
        ];
        let (code, out, err) = run(&l, &o, &s, &stages);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(out.contains("# ---- partition ----\n# vda -> /dev/vdb: clear the old table and signatures\nwipefs --all /dev/vdb\n"), "{out}");
        assert!(out.contains("# ---- mount ----\n"), "{out}");
        assert!(!out.contains("done already"), "{out}");
        assert!(
            out.contains("# ---- assemble: nothing to do already\n"),
            "{out}"
        );

        // The record this session's partition stage writes.
        let p = target::prepare(&l, &o, &s);
        assert_eq!(p.mapping.records.len(), 1);
        let (path, text) = &p.mapping.records[0];
        t.file(path, text.as_str());
        let (code, out, err) = run(&l, &o, &s, &stages);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(out.contains("# ---- partition: done already\n"), "{out}");
        assert!(out.contains("# ---- format ----\n"), "{out}");
        assert!(out.contains("# ---- mount: done already\n"), "{out}");
    }

    /// The test's rescue system: every tool the stages run, and TABLE on vdb.
    fn rescue(name: &str, table: &[u8]) -> Tree {
        let t = Tree::new(name);
        t.disk("vdb", "253:16", table, 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        for p in [
            "wipefs",
            "dd",
            "sfdisk",
            "udevadm",
            "mke2fs",
            "tune2fs",
            "mkswap",
            "mkfs.btrfs",
            "btrfs",
            "mkfs.xfs",
            "xfs_admin",
            "mkdir",
            "mount",
            "umount",
            "chroot",
            "cp",
            "sh",
            "bash",
        ] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        t
    }

    /// A text run's log has a password= item's value as <password> (the
    /// copy of lilo.conf lilo runs on: its copy in the restored
    /// /var/log/bko-holt and report-bug's bundle come from the log), the
    /// file itself as it is (`RustAudit1` HD1-01).
    #[test]
    fn a_password_is_not_logged() {
        use crate::sys::FakeRunner;
        let t = Tree::new("load-exec-log-password");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let path = t
            .p("/mnt/bko-target/etc/lilo.conf.bko-holt")
            .to_string_lossy()
            .into_owned();
        let text = "boot=\"/dev/vda\"\npassword=\"s3cret\"\nimage=\"/boot/vmlinuz\"\n  password=\"my img pass\"\n";
        let log_path = t.p("/load.log");
        let mut log = Some(std::fs::File::create(&log_path).unwrap());
        run_cmd(
            &Cmd::write_file(&path, text.to_string()).private(),
            &mut log,
            &s,
        )
        .unwrap();
        run_cmd(&Cmd::note("password=s3cret"), &mut log, &s).unwrap();
        drop(log);
        let logged = std::fs::read_to_string(&log_path).unwrap();
        assert!(
            !logged.contains("s3cret") && !logged.contains("img pass"),
            "{logged}"
        );
        assert!(
            logged.contains(
                "password=\"<password>\"\nimage=\"/boot/vmlinuz\"\n  password=\"<password>\"\n"
            ),
            "{logged}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    /// load.log, which the restored system keeps as /var/log/bko-holt,
    /// hides what a bug report hides (audit P-7): a CIFS fstab line that a
    /// heredoc (`--reformat`'s rewritten fstab) carries has its options as
    /// <mount-options>; pass=, pass2=, password2=, secret= and passwd=
    /// values, a mount command's -o, and a URL's password are hidden; the
    /// rest of each line stays.
    #[test]
    fn load_log_hides_mount_secrets() {
        let t = Tree::new("load-exec-log-mount-secrets");
        let log_path = t.p("/load.log");
        let mut log = Some(std::fs::File::create(&log_path).unwrap());
        let fstab = "UUID=1 / ext4 defaults 0 1\n\
                     //nas/s1 /mnt/b cifs username=alice,pass=PwOne1,uid=1000 0 0\n\
                     mon:/ /mnt/c ceph name=a,secret=PwTwo2== 0 0 # ceph\n\
                     /srv/enc /mnt/g fuse.gocryptfs pass2=Pw'Three3,allow_other 0 0\n";
        log_line(
            &mut log,
            &Cmd::write_file("/mnt/bko-target/etc/fstab", fstab.to_string()).shell(),
        );
        log_line(
            &mut log,
            "mount -t cifs -o password2=PwFour4,uid=1 //nas/s /mnt\n",
        );
        log_line(&mut log, "ncpmount -o passwd=PwFive5 x\nsecret: PwSix6\n");
        log_line(&mut log, "davfs https://u:PwSeven7@h/d\n");
        drop(log);
        let logged = std::fs::read_to_string(&log_path).unwrap();
        for n in [
            "PwOne1", "PwTwo2", "Three3", "PwFour4", "PwFive5", "PwSix6", "PwSeven7",
        ] {
            assert!(!logged.contains(n), "{n}: {logged}");
        }
        for want in [
            "UUID=1 / ext4 defaults 0 1\n",
            "//nas/s1 /mnt/b cifs <mount-options> 0 0\n",
            "mon:/ /mnt/c ceph <mount-options> 0 0 # ceph\n",
            "/srv/enc /mnt/g fuse.gocryptfs pass2=<password>,allow_other 0 0\n",
            "mount -t cifs -o <mount-options> //nas/s /mnt\n",
            "passwd=<password> x\nsecret: <password>\n",
            "https://u:REDACTED@h/d",
        ] {
            assert!(logged.contains(want), "{want}\n{logged}");
        }
    }

    /// The password in a repository's URL never reaches the log: not in the
    /// run's header line, the archiver's command, or its stderr however
    /// often the URL is there, a password= item's still scrubbed
    /// (ext-audit 006).
    #[test]
    fn a_repository_password_is_not_logged() {
        let t = Tree::new("load-exec-log-repo-password");
        let log_path = t.p("/load.log");
        let mut log = Some(std::fs::File::create(&log_path).unwrap());
        let url = "rest:https://me:pw@nas/r";
        let args: Vec<String> = ["bko-holt", "load", "l.json", "--repo", url, "--commit"]
            .iter()
            .map(ToString::to_string)
            .collect();
        log_line(&mut log, &format!("==== bko-holt load 1.0 {args:?}"));
        // One with no `://` as well, hidden by itself (third review of QA 30).
        let mut args = args;
        args[4] = "rest:me:a pw@nas/r".into();
        let args = plan::args_shown(&args);
        assert_eq!(args[4], "rest:me:REDACTED@nas/r");
        log_line(&mut log, &format!("==== bko-holt load 1.0 {args:?}"));
        let restore = Cmd::new(&[
            "restic-bko",
            "--repository",
            url,
            "restore",
            "latest",
            "--target",
            "/mnt/bko-target",
        ])
        .archiver();
        log_line(&mut log, &restore.shell());
        log_line(
            &mut log,
            &format!("Fatal: {url}: unreachable\nretrying {url} and sftp://u:pw@h:/r\n"),
        );
        log_line(
            &mut log,
            &format!("Fatal: https://mirror.example/x tried before {url}"),
        );
        log_line(&mut log, "password=pw\n");
        drop(log);
        let logged = std::fs::read_to_string(&log_path).unwrap();
        assert!(!logged.contains("pw"), "{logged}");
        assert_eq!(
            logged.matches("rest:https://me:REDACTED@nas/r").count(),
            5,
            "{logged}"
        );
        assert!(logged.contains("sftp://u:REDACTED@h:/r\n"), "{logged}");
        assert!(
            logged.contains("https://mirror.example/x tried"),
            "{logged}"
        );
        assert!(logged.ends_with("password=<password>\n"), "{logged}");
    }

    pub(super) fn opts_of(a: &[&str]) -> Options {
        let mut v = vec!["l.json".to_string()];
        v.extend(a.iter().map(ToString::to_string));
        match crate::load::parse_args(&v).unwrap() {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        }
    }

    /// Without --erase, a dry run --through mount on a blank disk skips
    /// what it always skipped: the stages the layout needs nothing from.
    #[test]
    fn without_erase_through_skips_as_before() {
        use crate::load::layout::sample;
        use crate::sys::FakeRunner;
        let t = rescue("load-exec-plain", &[]);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let (code, out, err) = run(
            &l,
            &opts_of(&["--map", "vda=vdb", "--through", "mount"]),
            &s,
            &[
                Stage::Partition,
                Stage::Assemble,
                Stage::Format,
                Stage::Mount,
            ],
        );
        assert_eq!(code, EXIT_OK, "{out}{err}");
        let heads: Vec<&str> = out.lines().filter(|l| l.starts_with("# ---- ")).collect();
        assert_eq!(
            heads,
            vec![
                "# ---- partition ----",
                "# ---- assemble: nothing to do already",
                "# ---- format ----",
                "# ---- mount ----"
            ],
            "{out}"
        );
    }

    /// The whole-disk XFS layout onto the source's own disk, the old XFS
    /// (the layout's UUID) on it, with --erase and no record: the
    /// partition stage runs, and format with it, though status would take
    /// the old filesystem for format's.
    #[test]
    fn through_wipes_a_disk_with_no_table_load_did_not_wipe() {
        use crate::load::layout::sample;
        use crate::sys::FakeRunner;
        let t = rescue("load-exec-whole", &crate::probe::xfs::sample::image(""));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let vdx = r#"{"name": "vdx", "kind": "disk", "size_bytes": 17179869184, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null,
          "partition_table": null, "partitions": [], "boot_code": {"kind": "grub2"},
          "content": {"type": "xfs", "usage": "filesystem", "uuid": "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf", "label": null}}"#;
        let fstab = r#"{"spec": "UUID=a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf", "file": "/", "type": "xfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vdx"}"#;
        // The sample's disks, btrfs and fstab swapped for vdx's.
        let swap = |j: &str, from: &str, to: &str, with: &str| {
            let (a, rest) = j.split_at(j.find(from).unwrap());
            format!("{a}{with},\n    {}", &rest[rest.find(to).unwrap()..])
        };
        let j = swap(
            &sample::bios_mbr(),
            "\"disks\": [",
            "\"md_arrays\"",
            &format!("\"disks\": [{vdx}]"),
        );
        let j = swap(&j, "\"btrfs\": [", "\"xfs_external_logs\"", "\"btrfs\": []");
        let j = swap(
            &j,
            "\"fstab\": [",
            "\"crypttab\"",
            &format!("\"fstab\": [{fstab}]"),
        );
        let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
        let stages = [Stage::Partition, Stage::Assemble, Stage::Format];
        let heads = |a: &[&str]| {
            let (code, out, err) = run(&l, &opts_of(a), &s, &stages);
            assert_eq!(code, EXIT_OK, "{a:?}: {out}{err}");
            out.lines()
                .filter(|l| l.starts_with("# ---- "))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        // Without --erase, as before: the old XFS is taken for format's.
        // Nothing would be wiped, so text mode's erase gate (audit mut-1)
        // doesn't refuse it: it is how a resume after a reboot looks.
        assert_eq!(
            heads(&["--map", "vdx=vdb", "--through", "format"]),
            vec![
                "# ---- partition: nothing to do already",
                "# ---- assemble: nothing to do already",
                "# ---- format: done already"
            ]
        );
        // --only format would make it anew over what may be the old
        // system: that needs --erase.
        let (code, out, err) = run(
            &l,
            &opts_of(&["--map", "vdx=vdb", "--only", "format"]),
            &s,
            &[Stage::Format],
        );
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
        assert!(err.contains("give --erase /dev/vdb to wipe it"), "{err}");
        let erase = [
            "--map",
            "vdx=vdb",
            "--erase",
            "/dev/vdb",
            "--through",
            "format",
        ];
        assert_eq!(
            heads(&erase),
            vec![
                "# ---- partition ----",
                "# ---- assemble: nothing to do already",
                "# ---- format ----"
            ]
        );
        let p = crate::load::target::prepare(&l, &opts_of(&erase), &s);
        let (path, text) = &p.mapping.records[0];
        t.file(path, text.as_str());
        assert_eq!(
            heads(&erase),
            vec![
                "# ---- partition: done already",
                "# ---- assemble: nothing to do already",
                "# ---- format: done already"
            ]
        );
    }

    /// Whether C is close's unmount of the tree at /mnt/bko-target (umount
    /// --recursive, behind a mountpoint check).
    fn closes_the_tree(c: &Cmd) -> bool {
        c.argv.first().is_some_and(|a| a == "sh")
            && c.argv.last().is_some_and(|a| {
                a.starts_with("if mountpoint -q /mnt/bko-target; then umount --recursive /mnt/bko-target;")
            })
    }

    // ---- --through after a stage that did not finish ----------------------

    /// A corpus guest's dump.
    fn corpus_layout(name: &str) -> Layout {
        let file = format!(
            "{}/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(file).unwrap();
        Layout::from_json(crate::json::parse(&text).unwrap()).unwrap()
    }

    /// `rescue` with a blank vdb SECTORS long, the tools of the other
    /// layouts, and the archiver with its password file.
    fn blank_rescue(name: &str, sectors: u64) -> (Tree, Sys) {
        use crate::sys::FakeRunner;
        use std::os::unix::fs::PermissionsExt;
        let t = rescue(name, &[]);
        t.file("/sys/block/vdb/size", format!("{sectors}\n"));
        for p in [
            "mkfs.fat",
            "zpool",
            "zfs",
            "lvm",
            "pvcreate",
            "vgcreate",
            "lvcreate",
            "vgchange",
            "vgcfgrestore",
            "efibootmgr",
            "rustic-bko",
        ] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.file("/k/pw", "pw");
        std::fs::set_permissions(t.p("/k/pw"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(t.p("/k"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let s = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "/usr/sbin/rustic-bko --version",
                "rustic 0.12.0+backotter.4\n",
            )),
            true,
        );
        (t, s)
    }

    /// T's system, as `blank_rescue`'s, where the `umount AT` that load runs
    /// itself takes the mount off.
    fn umounting(t: &Tree, at: &str) -> Sys {
        let info = t.p(MOUNTS);
        let mut runner = crate::sys::FakeRunner::default()
            .with("/usr/sbin/rustic-bko --version", "rustic 0.12.0+backotter.4\n")
            .with(&format!("umount {at}"), "");
        // (No list of snapshots on its btrfs.)
        let list = snapstage::PRINT_LIST;
        runner = runner.with(&format!("unshare -m sh -c {list} sh /dev/vdb3"), "");
        runner.act = Some(std::rc::Rc::new(move |c: &str, _: &[(&str, &str)]| {
            if let Some(at) = c.strip_prefix("umount ") {
                umounted(&info, at);
            }
        }));
        Sys::new(t.root(), Box::new(runner), true)
    }

    /// SRC's GPT as the partition stage's sfdisk writes it: its protective
    /// MBR's entry is not marked active.
    fn written_gpt(l: &Layout, src: &str) -> Vec<u8> {
        use crate::parttable::build::{GptSpec, write_gpt};
        let d = l.disk(src).unwrap();
        let spec = GptSpec {
            disk_guid: d.table.as_ref().unwrap().id.as_deref().unwrap(),
            parts: d
                .parts
                .iter()
                .map(|p| {
                    let uuid = p.uuid.as_deref().unwrap();
                    let last = p.start_lba + p.sectors - 1;
                    (p.ptype.as_str(), uuid, p.start_lba, last, 0, "")
                })
                .collect(),
        };
        let mut img = vec![0u8; 1 << 20];
        write_gpt(&mut img, 512, &spec);
        img
    }

    /// `img` with UUID's 16 bytes at AT.
    pub(super) fn with_uuid(mut img: Vec<u8>, at: usize, uuid: &str) -> Vec<u8> {
        let hex: String = uuid.chars().filter(|c| *c != '-').collect();
        for i in 0..16 {
            img[at + i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
        }
        img
    }

    /// What a mkfs command leaves on its device: the filesystem, with the
    /// UUID of the source's node of the same number (vdaN's on vdxN).
    pub(super) fn mkfs_leaves(t: &Tree, l: &Layout, c: &Cmd) {
        let Some(tool) = c.argv.first() else { return };
        if !["mke2fs", "mkfs.fat", "mkswap", "mkfs.btrfs"].contains(&tool.as_str()) {
            return;
        }
        let dev = c
            .argv
            .iter()
            .rev()
            .find(|a| a.starts_with("/dev/vd"))
            .unwrap();
        let src = format!("vda{}", &dev["/dev/vdx".len()..]);
        let uuid = l
            .content(&src)
            .and_then(|v| v.get("uuid"))
            .and_then(crate::json::Value::as_str)
            .unwrap();
        let img = match tool.as_str() {
            "mke2fs" => with_uuid(
                crate::probe::ext::sample::image(0, 0, 0, ""),
                1024 + 104,
                uuid,
            ),
            "mkfs.fat" => crate::probe::fat::sample::fat32(
                131_072,
                u32::from_str_radix(&uuid.replace('-', ""), 16).unwrap(),
                "",
            ),
            "mkswap" => with_uuid(crate::probe::misc::sample::swap(16, ""), 1036, uuid),
            _ => with_uuid(crate::probe::btrfs::sample::image("", 0), 0x10020, uuid),
        };
        t.file(dev, img);
    }

    fn heads(out: &str) -> Vec<String> {
        out.lines()
            .filter(|l| l.starts_with("# ---- "))
            .map(str::to_string)
            .collect()
    }

    /// A format stage that failed after mkfs had written the filesystem's
    /// UUID isn't done: the same --through again must not skip it (audit
    /// exec-1).  tune2fs, the features' read-back and btrfs's subvolume
    /// steps all run after the UUID is there.
    #[test]
    fn through_runs_a_failed_format_stage_again() {
        use crate::load::layout::sample;
        let stages = [Stage::Partition, Stage::Assemble, Stage::Format];
        let a = opts_of(&["--map", "vda=vdb", "--through", "format", "--commit"]);
        // neon24, UEFI: a vfat ESP (vda1) and an ext4 / (vda2).
        let neon = corpus_layout("neon24");
        // The sample layout, its btrfs with a subvolume fstab doesn't name.
        let j = sample::bios_mbr().replacen(
            r#""properties": {"compression": "zstd"}}]"#,
            r#""properties": {"compression": "zstd"}}, {"id": 257, "top_level": 5, "path": "<FS_TREE>/@rootfs/var/lib/machines", "readonly": false, "properties": {}}]"#,
            1,
        );
        let nested = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
        let mbr = {
            let mut s = vec![0u8; 512];
            s[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
            for (slot, start, n) in [
                (0, 2048, 1_953_792),
                (1, 1_955_840, 3_905_536),
                (2, 5_861_376, 27_693_056),
            ] {
                crate::parttable::build::mbr_entry(&mut s, slot, 0, 0x83, start, n);
            }
            s
        };
        type Fails = fn(&Cmd) -> bool;
        let ext4_read_back: Fails = |c| c.check.as_ref().is_some_and(|k| k.0 == "/dev/vdb2");
        let subvolume: Fails = |c| c.argv.join(" ").contains("var/lib/machines");
        let mut skipped = Vec::new();
        for (what, l, table, sectors, fails) in [
            (
                "neon24, ext4 /'s read-back",
                &neon,
                written_gpt(&neon, "vda"),
                50_331_648,
                ext4_read_back,
            ),
            (
                "btrfs, the nested subvolume",
                &nested,
                mbr,
                33_554_432,
                subvolume,
            ),
        ] {
            let (t, s) = blank_rescue("load-exec-format-failed", sectors);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                if c.argv.first().is_some_and(|p| p == "sfdisk") {
                    t.file("/dev/vdb", &table);
                }
                mkfs_leaves(&t, l, c);
                if fails(c) {
                    return Err("this step failed".to_string());
                }
                Ok(Vec::new())
            };
            let (code, out, err) = run_with(l, &a, &s, &stages, &step);
            assert_eq!(code, EXIT_FAILED, "{what}: {out}{err}");
            assert!(
                err.contains("bko-holt load: format: this step failed"),
                "{what}: {err}"
            );
            // The same command again, nothing failing now.
            let fine = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                mkfs_leaves(&t, l, c);
                Ok(Vec::new())
            };
            let (code, out, _) = run_with(l, &a, &s, &stages, &fine);
            if heads(&out).contains(&"# ---- format: done already".to_string()) {
                skipped.push(format!("{what}: the rerun exits {code}: {:?}", heads(&out)));
            }
        }
        assert!(
            skipped.is_empty(),
            "a format stage that failed is taken for done: {skipped:#?}"
        );
    }

    /// Another disk's tree mounted under --target (vdb's, as `--through
    /// restore` onto it left it) is not the mount stage done for vdc (audit
    /// exec-2): the run refuses or mounts vdc's, and the archiver never
    /// writes into vdb's.
    #[test]
    fn through_does_not_take_another_disks_mounts_for_the_targets() {
        // A UEFI source: a vfat ESP (vda1) and an ext4 / (vda2).
        let l = corpus_layout("neon24");
        let mut wrong = Vec::new();
        for json in [false, true] {
            let (t, s) = blank_rescue("load-exec-other-disk", 50_331_648);
            // vdb: an earlier restore of the same layout, still mounted.
            // Its partitions are in sysfs, as the kernel shows a disk's.
            t.file("/dev/vdb", written_gpt(&l, "vda"));
            for p in &l.disk("vda").unwrap().parts {
                let b = format!("/sys/block/vdb/vdb{}", p.number);
                t.file(&format!("{b}/dev"), format!("253:{}\n", 16 + p.number))
                    .file(&format!("{b}/partition"), format!("{}\n", p.number))
                    .file(&format!("{b}/start"), format!("{}\n", p.start_lba))
                    .file(&format!("{b}/size"), format!("{}\n", p.sectors))
                    .dir(&format!("{b}/holders"));
            }
            for dev in ["/dev/vdb1", "/dev/vdb2"] {
                let tool = if dev.ends_with('1') {
                    "mkfs.fat"
                } else {
                    "mke2fs"
                };
                mkfs_leaves(&t, &l, &Cmd::new(&[tool, dev]));
            }
            t.file(
                "/proc/self/mountinfo",
                "36 35 253:18 / /mnt/bko-target rw - ext4 /dev/vdb2 rw\n37 36 253:17 / /mnt/bko-target/boot/efi rw - vfat /dev/vdb1 rw\n",
            );
            t.file("/mnt/bko-target/etc/fstab", "")
                .file("/mnt/bko-target/etc/os-release", "ID=neon\n");
            let m = crate::load::target::prepare(&l, &opts_of(&["--map", "vda=vdb"]), &s).mapping;
            t.file(
                &status::restore_started_marker(),
                status::restore_mark_text(&l, &m),
            );
            t.file(
                &status::restore_done_marker(),
                status::restore_mark_text(&l, &m),
            );
            // vdc, blank: the disk that is meant now.
            t.disk("vdc", "253:32", &[], 512)
                .file("/sys/block/vdc/size", "50331648\n");
            let mut a = vec![
                "--map",
                "vda=vdc",
                "--repo",
                "/srv/r",
                "--password-file",
                "/k/pw",
                "--through",
                "restore",
                "--commit",
            ];
            if json {
                a.push("--json");
            }
            let into_vdb = Cell::new(false);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                let tool = c.argv.first().map(String::as_str);
                if tool == Some("sfdisk") {
                    t.file("/dev/vdc", written_gpt(&l, "vda"));
                }
                mkfs_leaves(&t, &l, c);
                let mounts = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
                if tool == Some("umount") {
                    t.file("/proc/self/mountinfo", "");
                }
                // A mount goes over what is there (the kernel's stacking):
                // the archiver writes into the last one mounted at the root.
                if let ["mount", "-t", ty, "-o", _, dev, dir] =
                    c.argv.iter().map(String::as_str).collect::<Vec<_>>()[..]
                {
                    t.file(
                        "/proc/self/mountinfo",
                        format!("{mounts}90 36 0:90 / {dir} rw - {ty} {dev} rw\n"),
                    );
                }
                let top = mounts
                    .lines()
                    .rfind(|m| m.split(' ').nth(4) == Some("/mnt/bko-target"))
                    .unwrap_or_default();
                if c.archiver && top.ends_with(" - ext4 /dev/vdb2 rw") {
                    into_vdb.set(true);
                }
                Ok(Vec::new())
            };
            let o = opts_of(&a);
            let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
            // A refusal is fine, one for this test's rescue system isn't.
            assert!(!err.contains("isn't installed here"), "{err}");
            let heads = heads(&out);
            let skipped = heads.contains(&"# ---- mount: done already".to_string());
            if (code == EXIT_OK && skipped) || into_vdb.get() {
                wrong.push(format!(
                    "json={json}: exit {code}, the archiver ran into vdb's tree: {}, {heads:?}",
                    into_vdb.get()
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "vdb's mounts are taken for vdc's: {wrong:#?}"
        );
    }

    /// The ways around exec-2's fix (audit exec-2-only): vdc's tree mounted
    /// by its own mount stage, then vdb's (an earlier restore of the same
    /// layout) mounted over it ("over"); or vdb's alone, none of vdc's
    /// mounted ("alone").  vdc's `--through restore` must not take its
    /// hidden mounts for the stage done, and `--only restore` and `--only
    /// boot` must refuse: neither the archiver nor the boot stage's chroot
    /// ever runs into vdb's tree.  With vdc's own tree on top ("own"),
    /// nothing is refused.
    #[test]
    fn another_disks_tree_over_the_targets_is_not_theirs() {
        // A UEFI source: a vfat ESP (vda1) and an ext4 / (vda2).
        let l = corpus_layout("neon24");
        // DISK holds the layout's table and filesystems, its partitions in
        // sysfs as the kernel shows them (DISKN at 253:MINOR+N).
        let holds_layout = |t: &Tree, disk: &str, minor: u32| {
            t.file(&format!("/dev/{disk}"), written_gpt(&l, "vda"));
            for p in &l.disk("vda").unwrap().parts {
                let b = format!("/sys/block/{disk}/{disk}{}", p.number);
                t.file(&format!("{b}/dev"), format!("253:{}\n", minor + p.number))
                    .file(&format!("{b}/partition"), format!("{}\n", p.number))
                    .file(&format!("{b}/start"), format!("{}\n", p.start_lba))
                    .file(&format!("{b}/size"), format!("{}\n", p.sectors))
                    .dir(&format!("{b}/holders"));
            }
            for (tool, n) in [("mkfs.fat", 1), ("mke2fs", 2)] {
                mkfs_leaves(t, &l, &Cmd::new(&[tool, &format!("/dev/{disk}{n}")]));
            }
        };
        let vdc = "40 22 253:34 / /mnt/bko-target rw - ext4 /dev/vdc2 rw\n41 40 253:33 / /mnt/bko-target/boot/efi rw - vfat /dev/vdc1 rw\n";
        let vdb_on = |under: u32| {
            format!(
                "50 {under} 253:18 / /mnt/bko-target rw - ext4 /dev/vdb2 rw\n51 50 253:17 / /mnt/bko-target/boot/efi rw - vfat /dev/vdb1 rw\n"
            )
        };
        let root = "22 22 253:1 / / rw - ext4 /dev/vda1 rw\n";
        let mut wrong = Vec::new();
        for (shape, mounts) in [
            ("over", format!("{root}{vdc}{}", vdb_on(40))),
            ("alone", format!("{root}{}", vdb_on(22))),
            ("own", format!("{root}{vdc}")),
        ] {
            for (how, stage, json) in [
                ("--through", "restore", false),
                ("--through", "restore", true),
                ("--only", "restore", false),
                ("--only", "restore", true),
                ("--only", "boot", false),
                ("--only", "boot", true),
            ] {
                let what = format!("{shape}: {how} {stage}, json={json}");
                let (t, s) = blank_rescue("load-exec-tree-over", 50_331_648);
                holds_layout(&t, "vdb", 16);
                t.disk("vdc", "253:32", &[], 512)
                    .file("/sys/block/vdc/size", "50331648\n");
                holds_layout(&t, "vdc", 32);
                t.file("/proc/self/mountinfo", &mounts);
                // The tree on top is a restored one: vdb's, or vdc's own.
                t.file("/mnt/bko-target/etc/fstab", "")
                    .file("/mnt/bko-target/etc/os-release", "ID=neon\n");
                // vdb's restore, done in this session.
                let mb = crate::load::target::prepare(&l, &opts_of(&["--map", "vda=vdb"]), &s);
                t.file(
                    &status::restore_started_marker(),
                    status::restore_mark_text(&l, &mb.mapping),
                );
                t.file(
                    &status::restore_done_marker(),
                    status::restore_mark_text(&l, &mb.mapping),
                );
                // vdc's table, written in this session (--json's gate).
                let mc = crate::load::target::prepare(&l, &opts_of(&["--map", "vda=vdc"]), &s);
                let d = l.disk("vda").unwrap();
                let tc = mc.system.disk("vdc").unwrap();
                t.file(
                    &crate::load::target::table_record("vdc"),
                    crate::load::target::table_record_text(&l, d, tc, &s),
                );
                let mut a = vec![
                    "--map",
                    "vda=vdc",
                    "--repo",
                    "/srv/r",
                    "--password-file",
                    "/k/pw",
                    how,
                    stage,
                    "--commit",
                ];
                if json {
                    a.push("--json");
                }
                let into_vdb = Cell::new(Vec::<String>::new());
                let next_id = Cell::new(90u32);
                let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                    let mounts = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
                    // Where a write under the tree goes: the last mount at
                    // --target (this mock mounts in the kernel's order).
                    let top = mounts
                        .lines()
                        .rfind(|m| m.split(' ').nth(4) == Some("/mnt/bko-target"))
                        .unwrap_or_default();
                    let line = c.argv.join(" ");
                    if top.ends_with(" /dev/vdb2 rw")
                        && (c.archiver || line.contains("chroot") || line.contains("grub-install"))
                    {
                        let mut v = into_vdb.take();
                        v.push(line.clone());
                        into_vdb.set(v);
                    }
                    let argv: Vec<&str> = c.argv.iter().map(String::as_str).collect();
                    // A mount goes over what is at DIR, on the mount that
                    // holds DIR now; a fresh filesystem has no /etc.
                    if let ["mount", "-t", ty, "-o", _, dev, dir] = argv[..] {
                        let on = mounts
                            .lines()
                            .rfind(|m| {
                                m.split(' ')
                                    .nth(4)
                                    .is_some_and(|p| dir == p || dir.starts_with(&format!("{p}/")))
                            })
                            .and_then(|m| m.split(' ').next())
                            .unwrap_or("22")
                            .to_string();
                        let id = next_id.get();
                        next_id.set(id + 1);
                        t.file(
                            "/proc/self/mountinfo",
                            format!("{mounts}{id} {on} 0:{id} / {dir} rw - {ty} {dev} rw\n"),
                        );
                        if dir == "/mnt/bko-target" {
                            let _ = std::fs::remove_dir_all(t.p("/mnt/bko-target/etc"));
                        }
                    }
                    Ok(Vec::new())
                };
                let o = opts_of(&a);
                let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
                assert!(!err.contains("isn't installed here"), "{what}: {err}");
                let refused = format!("{out}{err}").contains("vdb's, which is no target: --only");
                let ran = into_vdb.take();
                let mounted = heads(&out).contains(&"# ---- mount ----".to_string());
                let bad = match shape {
                    "own" => refused,
                    _ if how == "--only" => {
                        !ran.is_empty() || !refused || code != EXIT_PLAN_PROBLEMS
                    }
                    // The mount stage runs, vdc's tree over vdb's.
                    _ => !ran.is_empty() || !mounted,
                };
                if bad {
                    wrong.push(format!(
                        "{what}: exit {code}, refused {refused}, into vdb's tree: {ran:?}, {:?}",
                        heads(&out)
                    ));
                }
            }
        }
        assert!(
            wrong.is_empty(),
            "vdc's run writes into vdb's tree: {wrong:#?}"
        );
    }

    /// What a stage does after its structure is there is the stage's too:
    /// after a run that ended in it, the same --through again must not skip
    /// it (audit exec-3).  The protective MBR's active flag is written
    /// after sfdisk, a ZFS pool's GUID set after zpool create.
    #[test]
    fn through_redoes_what_a_stage_does_after_its_structure() {
        use crate::sys::FakeRunner;
        let mut lost = Vec::new();

        // (1) rocky10-lvm: BIOS, GPT, the protective MBR's entry active.
        let l = corpus_layout("rocky10-lvm");
        let (t, s) = blank_rescue("load-exec-pmbr", 33_554_432);
        let a = opts_of(&["--map", "vda=vdb", "--through", "partition", "--commit"]);
        let fail = Cell::new(true);
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            if c.argv.first().is_some_and(|p| p == "sfdisk") {
                t.file("/dev/vdb", written_gpt(&l, "vda"));
            }
            if c.argv.join(" ").contains("seek=446") {
                if fail.get() {
                    return Err("this step failed".to_string());
                }
                let mut disk = std::fs::read(t.p("/dev/vdb")).unwrap();
                disk[446] = 0x80;
                t.file("/dev/vdb", disk);
            }
            Ok(Vec::new())
        };
        let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &step);
        assert_eq!(code, EXIT_FAILED, "{out}{err}");
        assert!(
            err.contains("bko-holt load: partition: this step failed"),
            "{err}"
        );
        fail.set(false);
        let (code, out, _) = run_with(&l, &a, &s, &[Stage::Partition], &step);
        let flag = std::fs::read(t.p("/dev/vdb")).unwrap()[446];
        if code == EXIT_OK && flag != 0x80 {
            lost.push(format!(
                "protective MBR: the rerun exits 0 with byte 446 = {flag:#04x}: {:?}",
                heads(&out)
            ));
        }

        // (2) debian13-zfs: rpool on vda3, its GUID set after zpool create.
        let l = corpus_layout("debian13-zfs");
        let d = l.disk("vda").unwrap();
        let (t, s) = blank_rescue("load-exec-reguid", d.size_bytes / 512);
        let sig = d.table.as_ref().unwrap().id.clone().unwrap();
        let sig = u32::from_str_radix(sig.trim_start_matches("0x"), 16).unwrap();
        let mut mbr = vec![0u8; 512];
        mbr[440..444].copy_from_slice(&sig.to_le_bytes());
        for (slot, p) in d.parts.iter().enumerate() {
            let (start, n) = (p.start_lba as u32, p.sectors as u32);
            crate::parttable::build::mbr_entry(&mut mbr, slot, 0, 0x83, start, n);
        }
        let a = opts_of(&["--map", "vda=vdb", "--through", "assemble", "--commit"]);
        let stages = [Stage::Partition, Stage::Assemble];
        let reguids = Cell::new(0);
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            if c.argv.first().is_some_and(|p| p == "sfdisk") {
                t.file("/dev/vdb", &mbr);
                for p in &d.parts {
                    let b = format!("/sys/block/vdb/vdb{}", p.number);
                    t.file(&format!("{b}/dev"), format!("253:{}\n", 16 + p.number))
                        .file(&format!("{b}/partition"), format!("{}\n", p.number))
                        .file(&format!("{b}/start"), format!("{}\n", p.start_lba))
                        .file(&format!("{b}/size"), format!("{}\n", p.sectors))
                        .dir(&format!("{b}/holders"))
                        .file(&format!("/dev/vdb{}", p.number), "");
                }
            }
            if c.argv.join(" ").starts_with("zpool reguid -g ") {
                reguids.set(reguids.get() + 1);
                if reguids.get() == 1 {
                    return Err("this step failed".to_string());
                }
            }
            Ok(Vec::new())
        };
        let (code, out, err) = run_with(&l, &a, &s, &stages, &step);
        assert_eq!(code, EXIT_FAILED, "{out}{err}");
        assert!(
            err.contains("bko-holt load: assemble: this step failed"),
            "{err}"
        );
        // zpool create had run: the pool is imported under --target.
        let s = Sys::new(
            t.root(),
            Box::new(
                FakeRunner::default()
                    .with("zpool list -H -o name,altroot", "rpool\t/mnt/bko-target\n")
                    .with(
                        "zpool status -P",
                        "  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME         STATE     READ WRITE CKSUM\n\trpool        ONLINE       0     0     0\n\t  /dev/vdb3  ONLINE       0     0     0\n\nerrors: No known data errors\n",
                    ),
            ),
            true,
        );
        let (code, out, _) = run_with(&l, &a, &s, &stages, &step);
        if code == EXIT_OK && reguids.get() == 1 {
            lost.push(format!(
                "zpool reguid: the rerun exits 0 and never runs it: {:?}",
                heads(&out)
            ));
        }
        assert!(
            lost.is_empty(),
            "steps after the structure are skipped for good: {lost:#?}"
        );
    }

    /// Audit exec-3's reguid way out (open-findings-A 2; VM z-H): debian13-zfs
    /// stopped in assemble after `zpool create`, rpool imported under
    /// --target.  The hint named `--only partition --erase`, which planned
    /// clean and then failed at wipefs ("Device or resource busy": the pool
    /// takes no holders and was never let go of).  Now the hint names
    /// `--only close` first, `--only partition --erase` before it is refused
    /// with nothing run, and after close has exported the pool the same run
    /// wipes and partitions the disk.
    #[test]
    fn a_stop_in_zfs_assemble_has_a_way_out_without_a_reboot() {
        use crate::sys::FakeRunner;
        let l = corpus_layout("debian13-zfs");
        let d = l.disk("vda").unwrap();
        let (t, s) = blank_rescue("load-exec-reguid-out", d.size_bytes / 512);
        let sig = d.table.as_ref().unwrap().id.clone().unwrap();
        let sig = u32::from_str_radix(sig.trim_start_matches("0x"), 16).unwrap();
        let mut mbr = vec![0u8; 512];
        mbr[440..444].copy_from_slice(&sig.to_le_bytes());
        for (slot, p) in d.parts.iter().enumerate() {
            let (start, n) = (p.start_lba as u32, p.sectors as u32);
            crate::parttable::build::mbr_entry(&mut mbr, slot, 0, 0x83, start, n);
        }
        // The pool load made, while it's imported (wipefs then can't have
        // the disk).
        let imported = Cell::new(false);
        let wiped = Cell::new(0);
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            let all = c.argv.join(" ");
            if c.argv.first().is_some_and(|p| p == "wipefs") {
                if imported.get() {
                    return Err("wipefs: error: /dev/vdb: probing initialization failed: Device or resource busy".to_string());
                }
                wiped.set(wiped.get() + 1);
            }
            if c.argv.first().is_some_and(|p| p == "sfdisk") {
                t.file("/dev/vdb", &mbr);
                for p in &d.parts {
                    let b = format!("/sys/block/vdb/vdb{}", p.number);
                    t.file(&format!("{b}/dev"), format!("253:{}\n", 16 + p.number))
                        .file(&format!("{b}/partition"), format!("{}\n", p.number))
                        .file(&format!("{b}/start"), format!("{}\n", p.start_lba))
                        .file(&format!("{b}/size"), format!("{}\n", p.sectors))
                        .dir(&format!("{b}/holders"))
                        .file(&format!("/dev/vdb{}", p.number), "");
                }
            }
            if all.starts_with("zpool create ") {
                imported.set(true);
            }
            if all.starts_with("zpool reguid -g ") {
                return Err("this step failed".to_string());
            }
            Ok(Vec::new())
        };
        let a = opts_of(&["--map", "vda=vdb", "--through", "assemble", "--commit"]);
        let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition, Stage::Assemble], &step);
        assert_eq!(code, EXIT_FAILED, "{out}{err}");
        assert!(
            err.contains("bko-holt load: assemble: run again, it first takes down what it made; to start again, run --only close, which exports the pool it made (rpool), then --only partition with --erase /dev/vdb, which wipes it\n"),
            "{err}"
        );
        assert_eq!(wiped.get(), 1);

        // rpool imported under --target, as zpool create left it.
        let with_pool = Sys::new(
            t.root(),
            Box::new(
                FakeRunner::default()
                    .with("/usr/sbin/rustic-bko --version", "rustic 0.12.0+backotter.4\n")
                    .with("zpool list -H -o name,altroot", "rpool\t/mnt/bko-target\n")
                    .with(
                        "zpool status -P",
                        "  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME         STATE     READ WRITE CKSUM\n\trpool        ONLINE       0     0     0\n\t  /dev/vdb3  ONLINE       0     0     0\n\nerrors: No known data errors\n",
                    ),
            ),
            true,
        );
        // The same stage again exports it before it makes it anew.
        let ran = RefCell::new(Vec::new());
        let note = |c: &Cmd, f: &mut Option<std::fs::File>, x: &Sys| {
            ran.borrow_mut().push(c.argv.join(" "));
            step(c, f, x)
        };
        let assemble = opts_of(&["--map", "vda=vdb", "--only", "assemble", "--commit"]);
        let (code, out, err) = run_with(&l, &assemble, &with_pool, &[Stage::Assemble], &note);
        assert_eq!(code, EXIT_FAILED, "{out}{err}");
        let nth = |what: &str| ran.borrow().iter().position(|c| c.contains(what));
        let (export, create) = (nth("zpool export rpool"), nth("zpool create "));
        assert!(export.is_some() && export < create, "{ran:?}");
        let again = opts_of(&["--map", "vda=vdb", "--only", "partition", "--erase", "/dev/vdb", "--commit"]);
        let (code, out, err) = run_with(&l, &again, &with_pool, &[Stage::Partition], &step);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
        assert!(
            format!("{out}{err}").contains("`--only close` first lets go of it"),
            "{out}{err}"
        );
        assert_eq!(wiped.get(), 1, "nothing runs: {out}{err}");

        // --only close: it exports rpool, and nothing else of load's is
        // open; format never ran, so close's "not made" is a note, exit 0
        // (bko-rescue's Start again runs it first, and stops on a failure).
        let close = opts_of(&["--map", "vda=vdb", "--only", "close", "--commit"]);
        let exported = Cell::new(false);
        let close_step = |c: &Cmd, f: &mut Option<std::fs::File>, x: &Sys| {
            if c.argv.join(" ").contains("zpool export rpool") {
                exported.set(true);
                imported.set(false);
            }
            step(c, f, x)
        };
        let (code, out, err) = run_with(&l, &close, &s, &[Stage::Close], &close_step);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(exported.get(), "{out}{err}");
        assert!(
            err.contains("bko-holt load: close: nothing of load's is open now, but the restore isn't made (not made: /dev/vdb1, /dev/vdb2, /dev/vdb3; format wasn't done as close began); to start again, run --only partition with --erase /dev/vdb\n"),
            "{err}"
        );
        // Status agrees with the note: partition next, not assemble (audit
        // review P-3).
        let (_, st, _) = status::run(&l, &opts_of(&["--map", "vda=vdb", "--only", "status"]), &s);
        assert!(st.contains("\nnext: partition\n"), "{st}");
        // The same close where a copy began (restore.started is there): a
        // failure, never the note and its advice to erase (audit review
        // P-4: a full run's real close failure).
        t.file(&status::restore_started_marker(), "layout x -\n");
        let (code, out, err) = run_with(&l, &close, &s, &[Stage::Close], &close_step);
        assert_eq!(code, EXIT_FAILED, "{out}{err}");
        assert!(
            err.contains("bko-holt load: close ran, but the disks don't show it done: not done (not made: ")
                && !err.contains("--erase"),
            "{err}"
        );
        std::fs::remove_file(s.p(&status::restore_started_marker())).unwrap();

        // After --only close: rpool exported, and the same run goes through.
        assert!(!imported.get());
        let (code, out, err) = run_with(&l, &again, &s, &[Stage::Partition], &step);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert_eq!(wiped.get(), 2);
    }

    /// Close's read-back takes "not made" as close's part done only while
    /// format's row says the making isn't done: never "still open", never
    /// where format reads done (A14's set-aside pool, r2stacks-2's NTFS).
    #[test]
    fn close_before_everything_was_made_is_close_done_only_then() {
        let nm = "not made: /dev/vdb1";
        assert!(closed_before_made(State::NotDone, nm, State::NotDone, false));
        assert!(closed_before_made(State::NotDone, nm, State::Partly, false));
        assert!(!closed_before_made(State::NotDone, nm, State::Done, false));
        assert!(!closed_before_made(State::NotDone, nm, State::Nothing, false));
        assert!(!closed_before_made(State::NotDone, nm, State::Unknown, false));
        assert!(!closed_before_made(State::NotDone, "still open", State::NotDone, false));
        // A power cut in the partition stage: no table to hold anything.
        assert!(closed_before_made(State::NotDone, "", State::NotDone, false));
        assert!(!closed_before_made(State::Partly, nm, State::NotDone, false));
        // A copy began (restore.started, audit review P-4): never.
        assert!(!closed_before_made(State::NotDone, nm, State::NotDone, true));
        assert!(!closed_before_made(State::NotDone, nm, State::Partly, true));
    }

    /// `restored`'s file systems on T's vdb, as format makes them.
    fn with_filesystems(t: &Tree) {
        let with_uuid = |mut img: Vec<u8>, at: usize, uuid: &str| {
            let hex: String = uuid.chars().filter(|c| *c != '-').collect();
            for i in 0..16 {
                img[at + i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
            }
            img
        };
        t.file(
            "/dev/vdb1",
            with_uuid(crate::probe::ext::sample::image(0, 0, 0, ""), 1024 + 104, "0b0e2c6e-1111-4222-8333-444455556666"),
        );
        t.file(
            "/dev/vdb2",
            with_uuid(crate::probe::misc::sample::swap(16, ""), 1036, "5e5e5e5e-0000-4000-8000-000000000002"),
        );
        t.file(
            "/dev/vdb3",
            with_uuid(crate::probe::btrfs::sample::image("", 0), 0x10020, "b7b7b7b7-0000-4000-8000-000000000003"),
        );
    }

    /// The neighbour in a run: a restored tree, format's file systems made
    /// as close begins; close lets go of it, and a partition then shows
    /// nothing of the source's (here: its swap signature gone).  Close's
    /// read-back still fails: format read done as close began.
    #[test]
    fn close_after_a_made_restore_still_fails_on_what_isnt_there() {
        let (t, s, l) = restored("load-exec-close-unmade", "/usr/sbin/rustic-bko");
        with_filesystems(&t);
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let o = opts_of(&["--map", "vda=vdb", "--only", "close", "--commit"]);
        assert_eq!(state_of(&lay, &o, &s, Stage::Format).0, State::Done);
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            if closes_the_tree(c) {
                t.file("/proc/self/mountinfo", "");
                t.file("/dev/vdb2", vec![0u8; 65536]);
            }
            Ok(Vec::new())
        };
        let (code, out, err) = run_with(&lay, &o, &s, &[Stage::Close], &step);
        assert_eq!(code, EXIT_FAILED, "{out}{err}");
        assert!(
            err.contains("bko-holt load: close ran, but the disks don't show it done: not done (not made: /dev/vdb2)\n"),
            "{err}"
        );
        assert!(!err.contains("nothing of load's is open now"), "{err}");
    }

    /// A LUKS container that was closed when the dump was made isn't load's to
    /// make: close ends with exit 0 and says what isn't there.  A file system
    /// that load should have made is still a failure.
    #[test]
    fn close_after_a_restore_without_a_closed_container_is_no_failure() {
        let (t, s, _) = restored("load-exec-close-closed-luks", "/usr/sbin/rustic-bko");
        let lay = Layout::from_json(
            crate::json::parse(&crate::load::layout::sample::closed_luks()).unwrap(),
        )
        .unwrap();
        let map = opts_of(&["--map", "vda=vdb"]);
        for (path, text) in crate::load::target::prepare(&lay, &map, &s).mapping.records {
            t.file(&path, text);
        }
        let o = opts_of(&["--map", "vda=vdb", "--only", "close", "--commit"]);
        let said = "bko-holt load: close: /dev/vdb2 has no LUKS container: vda2's was closed when the dump was made, so its content isn't in the backup and load didn't make it\n";
        for gone in [None, Some("/dev/vdb1")] {
            with_filesystems(&t);
            t.file("/proc/self/mountinfo", "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n");
            t.file("/dev/vdb2", vec![0u8; 65536]);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                if closes_the_tree(c) {
                    t.file("/proc/self/mountinfo", "");
                    if let Some(dev) = gone {
                        t.file(dev, vec![0u8; 65536]);
                    }
                }
                Ok(Vec::new())
            };
            let (code, out, err) = run_with(&lay, &o, &s, &[Stage::Close], &step);
            if gone.is_none() {
                assert_eq!(code, EXIT_OK, "{out}{err}");
                assert!(
                    out.contains("# close done\n") && err.contains(said),
                    "{out}{err}"
                );
                assert!(!err.contains("not done"), "{err}");
            } else {
                assert_eq!(code, EXIT_FAILED, "{out}{err}");
                assert!(
                    err.contains("bko-holt load: close ran, but the disks don't show it done: not done (not made: /dev/vdb1)\n"),
                    "{err}"
                );
            }
        }
    }

    /// The same of an old member of an array that ran without it; the array's
    /// own member, where it isn't there, is a failure.
    #[test]
    fn close_after_a_restore_without_an_old_member_is_no_failure() {
        let (t, s, _) = restored("load-exec-close-old-member", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/mdadm", "");
        let l = crate::load::layout::sample::old_member();
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let map = opts_of(&["--map", "vda=vdb"]);
        for (path, text) in crate::load::target::prepare(&lay, &map, &s).mapping.records {
            t.file(&path, text);
        }
        // (As in a full run: files were copied before close.)
        t.file(&status::restore_started_marker(), "layout x -\n");
        let o = opts_of(&["--map", "vda=vdb", "--only", "close", "--commit"]);
        let member = crate::probe::md::sample::v1(65536, 4096, "deb13:0", 1, 0, 0);
        let blank = vec![0u8; 65536];
        for is_there in [true, false] {
            with_filesystems(&t);
            t.file(
                "/proc/self/mountinfo",
                "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n",
            );
            t.file("/dev/vdb1", if is_there { &member } else { &blank });
            t.file("/dev/vdb2", &blank);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                if closes_the_tree(c) {
                    t.file("/proc/self/mountinfo", "");
                }
                Ok(Vec::new())
            };
            let (code, out, err) = run_with(&lay, &o, &s, &[Stage::Close], &step);
            if is_there {
                assert_eq!(code, EXIT_OK, "{out}{err}");
                let said = "bko-holt load: close: /dev/vdb2 is a member of no md array: vda2 held an old member of md0, ";
                assert!(err.contains(said), "{err}");
            } else {
                assert_eq!(code, EXIT_FAILED, "{out}{err}");
                assert!(err.contains("(not made: /dev/vdb1)\n"), "{err}");
            }
        }
    }

    /// A mirror with one of its two members gone: close ends with exit 0 and
    /// names it, also in its log.  With both there it says nothing, and with
    /// both gone it fails.
    #[test]
    fn close_names_a_member_that_its_array_can_run_without() {
        let (t, s, _) = restored("load-exec-close-md-member", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/mdadm", "");
        let l = crate::load::layout::sample::mirror();
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let map = opts_of(&["--map", "vda=vdb"]);
        for (path, text) in crate::load::target::prepare(&lay, &map, &s).mapping.records {
            t.file(&path, text);
        }
        t.file(&status::restore_started_marker(), "layout x -\n");
        let o = opts_of(&["--map", "vda=vdb", "--only", "close", "--commit"]);
        let member = crate::probe::md::sample::v1(65536, 4096, "deb13:0", 1, 0, 0);
        let blank = vec![0u8; 65536];
        for (one, two) in [(true, true), (true, false), (false, false)] {
            with_filesystems(&t);
            t.file(
                "/proc/self/mountinfo",
                "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n",
            );
            t.file("/dev/vdb1", if one { &member } else { &blank });
            t.file("/dev/vdb2", if two { &member } else { &blank });
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                if closes_the_tree(c) {
                    t.file("/proc/self/mountinfo", "");
                }
                Ok(Vec::new())
            };
            let (code, out, err) = run_with(&lay, &o, &s, &[Stage::Close], &step);
            let said = "/dev/vdb2 is missing from the md array md0 (deb13:0, UUID 30313233:34353637:38393a3b:3c3d3e3f): vda2 was a member of it";
            let log = std::fs::read_to_string(t.p(&format!("{RUN_DIR}/log/load.log"))).unwrap();
            if one {
                assert_eq!(code, EXIT_OK, "{out}{err}");
                let line = format!("bko-holt load: close: {said}");
                assert_eq!(err.contains(&line), !two, "{err}");
                assert_eq!(log.contains(&format!("note: {said}")), !two, "{log}");
                assert!(!err.contains("/dev/vdb1"), "{err}");
            } else {
                assert_eq!(code, EXIT_FAILED, "{out}{err}");
                assert!(err.contains("(not made: /dev/vdb1, /dev/vdb2)\n"), "{err}");
            }

            // The events have it too, for bko-rescue's last screen, and
            // nothing else that close says.
            t.file(
                "/proc/self/mountinfo",
                "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n",
            );
            let step =
                |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys, _: &mut Events<'_>, _: &At| {
                    if closes_the_tree(c) {
                        t.file("/proc/self/mountinfo", "");
                    }
                    Ok(Vec::new())
                };
            let args = ["--map", "vda=vdb", "--only", "close", "--commit", "--json"];
            let (code, evs, err) = events_with(&lay, &args, &s, &[Stage::Close], &step, &|| false);
            assert_eq!(code, if one { EXIT_OK } else { EXIT_FAILED }, "{err}");
            assert_order(&evs);
            let of = |name: &str| -> Vec<&Value> {
                evs.iter()
                    .filter(|e| e.get_str("event") == Some(name))
                    .collect()
            };
            let warnings = of("warning");
            assert_eq!(warnings.len(), usize::from(one && !two), "{evs:?}");
            for w in warnings {
                assert!(w.get_str("text").unwrap().starts_with(said), "{w:?}");
                assert_eq!(
                    (w.get_str("stage"), w.get_str("source")),
                    (Some("close"), Some("cmd"))
                );
                // Of the last command: an older reader wants it so.
                assert_eq!(w.get_u64("n"), of("cmd_done").last().unwrap().get_u64("n"));
            }
        }
    }

    /// A group that --leave-out-vg leaves out: the partition and assemble
    /// stages of one run, and those after it, end with exit 0, and close says
    /// what is missing.  What else is missing is still a failure, and without
    /// the option nothing runs.
    #[test]
    fn a_restore_without_a_group_left_out_is_no_failure() {
        let (t, s, _) = restored("load-exec-left-out-vg", "/usr/sbin/rustic-bko");
        for p in ["pvcreate", "vgcfgrestore", "vgchange", "vgs", "lvs"] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        let l = crate::load::layout::sample::exported_group();
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let a = ["--map", "vda=vdb", "--leave-out-vg", "debvg"];
        for (path, text) in crate::load::target::prepare(&lay, &opts_of(&a), &s)
            .mapping
            .records
        {
            t.file(&path, text);
        }
        let nothing = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| panic!("{c:?}");
        t.file("/proc/self/mountinfo", "");
        let stages = [Stage::Partition, Stage::Assemble];
        let o = opts_of(&["--map", "vda=vdb", "--through", "assemble", "--commit"]);
        let (code, out, err) = run_with(&lay, &o, &s, &stages, &nothing);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
        assert!(
            format!("{out}{err}")
                .contains("give load --leave-out-vg debvg to restore everything but that group"),
            "{out}{err}"
        );
        t.file("/dev/vdb2", vec![0u8; 65536]);
        let ran = RefCell::new(Vec::new());
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            ran.borrow_mut().push(c.argv.join(" "));
            Ok(Vec::new())
        };
        let o = opts_of(&[&a[..], &["--through", "assemble", "--commit"]].concat());
        // (Twice: a run again does the same.)
        for _ in 0..2 {
            let (code, out, err) = run_with(&lay, &o, &s, &stages, &step);
            assert_eq!(code, EXIT_OK, "{out}{err}");
        }
        let ran = ran.into_inner();
        assert!(!ran.iter().any(|c| c.contains("vgcfgrestore")), "{ran:#?}");

        let o = opts_of(&[&a[..], &["--only", "close", "--commit"]].concat());
        let said = "bko-holt load: close: volume group debvg (UUID bkoLVM-0000-0000-0000-0000-0000-000012, on vda2) was left out, as --leave-out-vg asked, so these are missing: its volumes debvg/swap and debvg/boot; the backup has nothing of debvg/swap and debvg/boot\n";
        for gone in [None, Some("/dev/vdb1")] {
            with_filesystems(&t);
            t.file("/proc/self/mountinfo", "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n");
            t.file("/dev/vdb2", vec![0u8; 65536]);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                if closes_the_tree(c) {
                    t.file("/proc/self/mountinfo", "");
                    if let Some(dev) = gone {
                        t.file(dev, vec![0u8; 65536]);
                    }
                }
                Ok(Vec::new())
            };
            let (code, out, err) = run_with(&lay, &o, &s, &[Stage::Close], &step);
            if gone.is_none() {
                assert_eq!(code, EXIT_OK, "{out}{err}");
                assert!(err.contains(said), "{out}{err}");
            } else {
                assert_eq!(code, EXIT_FAILED, "{out}{err}");
                assert!(err.contains("(not made: /dev/vdb1)\n"), "{err}");
            }
        }
    }

    /// A volume group none of whose volumes was active when the dump was made
    /// is the only thing assemble makes: --through runs the stage, as its plan
    /// says (it was skipped as "nothing to do already", and close then ended
    /// with exit 1: docs/design/mx.md, 2026-12-29).  The stage is done once
    /// its volumes are there, and a failure where they aren't.  Refused before
    /// anything runs: a volume of that name on a disk that is no target, which
    /// the clearing would hit.
    #[test]
    fn assemble_makes_a_group_with_no_volume_active_at_the_dump() {
        let (t, s, _) = restored("load-exec-unseen-group", "/usr/sbin/rustic-bko");
        for p in [
            "pvcreate",
            "vgcfgrestore",
            "vgchange",
            "vgs",
            "lvs",
            "lvcreate",
            "lvchange",
        ] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.file("/proc/self/mountinfo", "");
        let l = crate::load::layout::sample::second_group(false);
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let a = [
            "--map",
            "vda=vdb",
            "--accept-empty",
            "debvg/swap",
            "--accept-empty",
            "debvg/boot",
        ];
        for (path, text) in crate::load::target::prepare(&lay, &opts_of(&a), &s)
            .mapping
            .records
        {
            t.file(&path, text);
        }
        let stages = [Stage::Partition, Stage::Assemble];
        let through = |more: &[&str]| opts_of(&[&a[..], &["--through", "assemble"], more].concat());
        // The plan.
        let (code, out, err) = run(&lay, &through(&[]), &s, &stages);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(
            out.contains("# ---- assemble ----\n") && out.contains("vgcfgrestore"),
            "{out}"
        );
        let nodes = ["/dev/mapper/debvg-swap", "/dev/mapper/debvg-boot"];
        // One of the two alone comes up, then both.
        for up in [&nodes[..1], &nodes[..]] {
            let ran = RefCell::new(Vec::new());
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                ran.borrow_mut().push(c.argv.join(" "));
                if c.argv.first().is_some_and(|w| w == "vgchange")
                    && c.argv.iter().any(|w| w == "y")
                {
                    for n in up {
                        t.file(n, "");
                    }
                }
                Ok(Vec::new())
            };
            let (code, out, err) = run_with(&lay, &through(&["--commit"]), &s, &stages, &step);
            let ran = ran.into_inner();
            let nth = |what: &str| ran.iter().position(|c| c.contains(what));
            let order = [
                "pvcreate ",
                "vgcfgrestore ",
                "vgchange ",
                "wipefs --all /dev/mapper/debvg-swap",
            ];
            let at: Vec<_> = order.iter().map(|w| nth(w)).collect();
            assert!(
                at.iter().all(Option::is_some) && at.is_sorted(),
                "{at:?} {ran:#?}"
            );
            if up.len() == 2 {
                assert_eq!(code, EXIT_OK, "{out}{err}");
            } else {
                assert_eq!(code, EXIT_FAILED, "{out}{err}");
                assert!(
                    err.contains("bko-holt load: assemble ran, but the disks don't show it done: partly done (missing: /dev/mapper/debvg-boot)"),
                    "{err}"
                );
            }
            for n in nodes {
                let _ = std::fs::remove_file(s.p(n));
            }
            let _ = std::fs::remove_file(s.p(&status::unfinished_marker(Stage::Assemble)));
        }
        // Another disk's debvg/boot.
        t.disk("vdc", "253:32", &[], 512)
            .file("/sys/block/vdc/size", "33554432\n");
        t.file("/sys/block/dm-7/dev", "252:7\n")
            .file("/sys/block/dm-7/size", "2048\n")
            .file("/sys/block/dm-7/dm/name", "debvg-boot\n")
            .file("/sys/block/dm-7/dm/uuid", "LVM-x\n")
            .dir("/sys/block/dm-7/slaves/vdc")
            .dir("/sys/block/vdc/holders/dm-7");
        t.file("/dev/dm-7", "");
        std::os::unix::fs::symlink("../dm-7", s.p(nodes[1])).unwrap();
        let nothing = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| panic!("{c:?}");
        let (code, out, err) = run_with(&lay, &through(&["--commit"]), &s, &stages, &nothing);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
        assert!(
            format!("{out}{err}")
                .contains("/dev/mapper/debvg-boot (debvg/boot of the layout) is here already, as "),
            "{out}{err}"
        );
    }

    /// A volume group with no volume is all that assemble has to make: the
    /// stage runs, and fails where the group isn't on its physical volume
    /// then.  With a group of its name on a disk that is no target, nothing
    /// runs.
    #[test]
    fn assemble_makes_a_group_with_no_volume() {
        let (t, s, _) = restored("load-exec-bare-group", "/usr/sbin/rustic-bko");
        for p in ["pvcreate", "vgcfgrestore", "vgchange", "vgs", "lvs"] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.file("/proc/self/mountinfo", "");
        let l = crate::load::layout::sample::second_group(false).replace(
            "bkoLVM-0000-0000-0000-0000-0000-000011",
            "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff",
        );
        let mut v = crate::json::parse(&l).unwrap();
        let vg = v.at_mut(&["storage", "lvm", "volume_groups", "0"]).unwrap();
        vg.put("name", "vg0");
        vg.put("logical_volumes", crate::json::Value::Arr(vec![]));
        let lay = Layout::from_json(v).unwrap();
        let a = ["--map", "vda=vdb"];
        for (path, text) in crate::load::target::prepare(&lay, &opts_of(&a), &s)
            .mapping
            .records
        {
            t.file(&path, text);
        }
        let stages = [Stage::Partition, Stage::Assemble];
        let o = opts_of(&["--map", "vda=vdb", "--through", "assemble", "--commit"]);
        for works in [false, true] {
            t.file("/dev/vdb2", vec![0u8; 65536]);
            let ran = RefCell::new(Vec::new());
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                let program = c.argv.first().cloned().unwrap_or_default();
                if works && program == "vgcfgrestore" {
                    t.file("/dev/vdb2", crate::probe::lvm::sample::pv(512, 1 << 20));
                }
                ran.borrow_mut().push(program);
                Ok(Vec::new())
            };
            let (code, out, err) = run_with(&lay, &o, &s, &stages, &step);
            let ran = ran.into_inner();
            assert!(
                ran.iter().any(|c| c == "pvcreate") && ran.iter().any(|c| c == "vgcfgrestore"),
                "{ran:?} {out}{err}"
            );
            if works {
                assert_eq!(code, EXIT_OK, "{out}{err}");
            } else {
                assert_eq!(code, EXIT_FAILED, "{out}{err}");
                assert!(
                    err.contains("bko-holt load: assemble ran, but the disks don't show it done: not done (missing: volume group vg0)"),
                    "{err}"
                );
                let _ = std::fs::remove_file(s.p(&status::unfinished_marker(Stage::Assemble)));
            }
        }
        // Another disk's vg0.
        t.disk(
            "vdc",
            "253:32",
            &crate::probe::lvm::sample::pv(512, 1 << 20),
            512,
        )
        .file("/sys/block/vdc/size", "33554432\n");
        t.file("/dev/vdb2", vec![0u8; 65536]);
        let nothing = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| panic!("{c:?}");
        let (code, out, err) = run_with(&lay, &o, &s, &stages, &nothing);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
        assert!(
            format!("{out}{err}")
                .contains("a volume group named vg0 is on vdc (vdc), which isn't a target"),
            "{out}{err}"
        );
    }

    // ---- the copy marks (RT10e, J10) --------------------------------------

    /// The sample layout's source disk as load partitioned it in this
    /// session (its table and this session's record), the tree mounted with
    /// a restored Debian in it, a private password file, and SYS's archiver
    /// answering as `BackOtter`'s.
    pub(super) fn restored(name: &str, archiver: &str) -> (Tree, Sys, String) {
        use crate::load::layout::sample;
        use crate::sys::FakeRunner;
        use std::os::unix::fs::PermissionsExt;
        let mut table = vec![0u8; 512];
        table[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
        for (slot, start, n) in [
            (0, 2048, 1_953_792),
            (1, 1_955_840, 3_905_536),
            (2, 5_861_376, 27_693_056),
        ] {
            crate::parttable::build::mbr_entry(&mut table, slot, 0, 0x83, start, n);
        }
        let t = rescue(name, &table);
        t.file("/proc/self/mountinfo", "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n");
        t.file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
        t.file("/k/pw", "pw");
        std::fs::set_permissions(t.p("/k/pw"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(t.p("/k"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let s = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                &format!("{archiver} --version"),
                "rustic 0.12.0+backotter.4\n",
            )),
            true,
        );
        let l = sample::bios_mbr();
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let (path, text) = crate::load::target::prepare(&lay, &opts_of(&["--map", "vda=vdb"]), &s)
            .mapping
            .records
            .remove(0);
        t.file(&path, text);
        (t, s, l)
    }

    /// Under --json, --through skips restore only with this session's
    /// complete mark: the tree's files alone don't do; text mode skips by
    /// the files, as before.
    #[test]
    fn through_skips_restore_by_its_mark_under_json() {
        let (t, s, l) = restored("load-exec-marks", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--through",
            "restore",
        ];
        let stages = [
            Stage::Partition,
            Stage::Assemble,
            Stage::Format,
            Stage::Mount,
            Stage::Restore,
        ];
        let restore_head = |extra: &[&str]| {
            let (code, out, err) = run(&lay, &opts_of(&[&a[..], extra].concat()), &s, &stages);
            assert_eq!(code, EXIT_OK, "{extra:?}: {out}{err}");
            out.lines()
                .find(|l| l.starts_with("# ---- restore"))
                .unwrap()
                .to_string()
        };
        assert_eq!(restore_head(&[]), "# ---- restore: done already");
        assert_eq!(restore_head(&["--json"]), "# ---- restore ----");
        let m = crate::load::target::prepare(&lay, &opts_of(&["--map", "vda=vdb"]), &s).mapping;
        t.file(
            &status::restore_done_marker(),
            status::restore_mark_text(&lay, &m),
        );
        assert_eq!(restore_head(&["--json"]), "# ---- restore: done already");
        assert_eq!(restore_head(&[]), "# ---- restore: done already");
    }

    /// The restore stage writes its start mark as it begins (text mode
    /// too) and removes the complete one: a copy that fails leaves none,
    /// so under --json its row is partly and it runs again.  This one wrote
    /// nothing, so its start mark names no snapshot.
    #[test]
    fn a_failed_copy_leaves_no_complete_mark() {
        let t0 = Tree::new("load-exec-archiver");
        // The archiver: a script that fails as rustic-bko would, here at a
        // real path the run can start, and at the same path in the tree,
        // where plan looks for it.  Named as restic-bko is, which reads no
        // profile (archprofile.rs): the stage's real steps then write
        // nothing in RUN_DIR, which a test can't.
        let archiver = t0.p("/fake-restic").to_string_lossy().into_owned();
        t0.file(
            "/fake-restic",
            "#!/bin/sh\necho 'error: the repository is gone' >&2\nexit 3\n",
        );
        crate::testutil::executable(t0.p("/fake-restic"));
        let (t, s, l) = restored("load-exec-fail", &archiver);
        t.file(&archiver, "");
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let m = crate::load::target::prepare(&lay, &opts_of(&["--map", "vda=vdb"]), &s).mapping;
        let mark = status::copy_mark_text(&lay, &m, Some("latest"));
        assert_eq!(mark, "layout deb13 -\ntarget vda vdb\nsnapshot latest\n");
        let no_copy = status::copy_mark_text(&lay, &m, None);
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--archiver",
            archiver.as_str(),
            "--only",
            "restore",
            "--commit",
        ];
        for json in [false, true] {
            // A complete mark an earlier copy left.
            t.file(&status::restore_done_marker(), mark.as_str());
            let _ = std::fs::remove_file(t.p(&status::restore_started_marker()));
            let extra: &[&str] = if json { &["--json"] } else { &[] };
            let o = opts_of(&[&a[..], extra].concat());
            let (code, _, err) = run(&lay, &o, &s, &[Stage::Restore]);
            assert_eq!(code, EXIT_FAILED, "{json}: {err}");
            assert!(
                err.contains("exit status: 3") && err.contains("the repository is gone"),
                "{json}: {err}"
            );
            assert_eq!(
                std::fs::read_to_string(t.p(&status::restore_started_marker()))
                    .ok()
                    .as_deref(),
                Some(no_copy.as_str()),
                "{json}"
            );
            assert!(!t.p(&status::restore_done_marker()).exists(), "{json}");
        }
        // Under --json its row is partly: --through runs it again.
        let row = |json: bool| {
            let mut o = opts_of(&["--map", "vda=vdb"]);
            o.json = json;
            status::rows(&lay, &o, &s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Restore)
                .map(|r| r.1)
                .unwrap()
        };
        // In text mode too, since its start mark is this layout's on these
        // targets and there's no complete one (audit meta-3).
        assert_eq!((row(false), row(true)), (State::Partly, State::Partly));
        // RUN_DIR's own files are SYS's: the log is the test's tree's.
        assert!(t.p(&format!("{RUN_DIR}/log/load.log")).exists());
    }

    /// Audit meta-3 (VM M2-T2), text mode: a restore stage that failed
    /// after the archiver (the tree has its files) leaves restore.started
    /// and no restore.done, so text-mode status reads restore as partly
    /// and the same `--through` runs it again, where it said "done
    /// already" and exited 0.  Once a rerun ends, it's skipped as before;
    /// with another layout's start mark, or none, the tree decides.
    #[test]
    fn audit_meta3_text_through_runs_a_failed_restore_again() {
        let (t, s, l) = restored("load-exec-meta3-text", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let mark = status::copy_mark_text(
            &lay,
            &crate::load::target::prepare(&lay, &opts_of(&["--map", "vda=vdb"]), &s).mapping,
            Some("latest"),
        );
        let archiver = |l: &str| l.contains("rustic-bko -P ") && l.contains(" --repository /srv/r");
        // The copy ran; a step after it failed.
        let (code, err, seen) = restore_with(&t, &s, &lay, false, &|_, before| {
            before.iter().any(|b| archiver(b))
        });
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert!(seen.iter().any(|(l, _)| archiver(l)), "{seen:?}");
        assert!(!t.p(&status::restore_done_marker()).exists());
        let row = || {
            status::rows(&lay, &opts_of(&["--map", "vda=vdb"]), &s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Restore)
                .map(|r| (r.1, r.2))
                .unwrap()
        };
        let (st, why) = row();
        assert_eq!(st, State::Partly, "{why}");
        assert!(why.contains("began and didn't end"), "{why}");
        let through = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--through",
            "restore",
        ];
        let stages = [
            Stage::Partition,
            Stage::Assemble,
            Stage::Format,
            Stage::Mount,
            Stage::Restore,
        ];
        let restore_head = || {
            let (code, out, err) = run(&lay, &opts_of(&through), &s, &stages);
            assert_eq!(code, EXIT_OK, "{out}{err}");
            out.lines()
                .find(|l| l.starts_with("# ---- restore"))
                .unwrap()
                .to_string()
        };
        assert_eq!(restore_head(), "# ---- restore ----");
        // The same --through, committed (from mount: this tree's disks
        // show no format stage): restore runs again and ends.
        let fine = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
        let commit = [&through[..], &["--commit"]].concat();
        let (code, out, err) = run_with(
            &lay,
            &opts_of(&commit),
            &s,
            &[Stage::Mount, Stage::Restore],
            &fine,
        );
        assert!(
            heads(&out).contains(&"# ---- mount: done already".to_string()),
            "{out}"
        );
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(
            heads(&out).contains(&"# ---- restore ----".to_string()),
            "{out}"
        );
        assert_eq!(
            std::fs::read_to_string(t.p(&status::restore_done_marker())).ok(),
            Some(mark.clone())
        );
        assert_eq!(row().0, State::Done);
        assert_eq!(restore_head(), "# ---- restore: done already");
        // Another layout's start mark and no complete one: the tree decides.
        t.file(
            &status::restore_started_marker(),
            mark.replace("layout deb13", "layout other"),
        );
        let _ = std::fs::remove_file(t.p(&status::restore_done_marker()));
        assert_eq!(row().0, State::Done);
        assert_eq!(restore_head(), "# ---- restore: done already");
        // No marks at all: the tree decides, as before.
        let _ = std::fs::remove_file(t.p(&status::restore_started_marker()));
        assert_eq!(restore_head(), "# ---- restore: done already");
    }

    /// A restore whose writes the disk refused in the kernel's writeback
    /// (here: the kernel made the target's btrfs read-only while the
    /// archiver ran, as it does on a failed write) fails at the restore,
    /// exit 1, naming the device, with no complete mark, though every
    /// command exited 0; under --json its `failed` is `write_failed`.
    #[test]
    fn a_restore_whose_writes_failed_fails_there() {
        let (t, s, l) = restored("load-exec-settle", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let ok_info = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "restore",
            "--commit",
        ];
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            if c.shell().contains(" --repository /srv/r") {
                t.file(
                    "/proc/self/mountinfo",
                    ok_info.replace("btrfs /dev/vdb3 rw", "btrfs /dev/vdb3 ro"),
                );
            }
            Ok(Vec::new())
        };
        t.file("/proc/self/mountinfo", ok_info.as_str());
        let (code, _, err) = run_with(&lay, &opts_of(&a), &s, &[Stage::Restore], &step);
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert!(
            err.starts_with(
                "bko-holt load: restore: what the stage wrote didn't all reach the disks"
            ) && err.contains("/dev/vdb3 (btrfs at /mnt/bko-target): the kernel made it read-only"),
            "{err}"
        );
        assert!(!t.p(&status::restore_done_marker()).exists());
        // The same tree, nothing gone read-only: done.
        t.file("/proc/self/mountinfo", ok_info.as_str());
        let fine = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
        let (code, _, err) = run_with(&lay, &opts_of(&a), &s, &[Stage::Restore], &fine);
        assert_eq!(code, EXIT_OK, "{err}");
        // Under --json.
        let never = || false;
        let mut j = a.to_vec();
        j.push("--json");
        let jstep =
            |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys, _: &mut Events<'_>, _: &At| {
                step(c, &mut None, &s).map_err(StepFail::of_text)
            };
        t.file("/proc/self/mountinfo", ok_info.as_str());
        let (code, evs, _) = events_with(&lay, &j, &s, &[Stage::Restore], &jstep, &never);
        assert_eq!(code, EXIT_FAILED);
        let f = evs
            .iter()
            .find(|e| e.get_str("event") == Some("failed"))
            .unwrap();
        assert_eq!(
            (f.get_str("code"), f.get_str("stage")),
            (Some("write_failed"), Some("restore"))
        );
    }

    /// (restore.started, restore.done, boot.done).
    type Marks = (Option<String>, Option<String>, bool);

    /// The marks as a step finds them in T.
    fn marks(t: &Tree) -> Marks {
        let read = |m: String| std::fs::read_to_string(t.p(&m)).ok();
        (
            read(status::restore_started_marker()),
            read(status::restore_done_marker()),
            t.p(&status::boot_marker()).exists(),
        )
    }

    /// The restore stage run by a stand-in for `run_cmd` that records each
    /// step's command line and the marks as it ran, and fails the steps
    /// FAIL picks.  Its exit, standard error, and what it saw.
    fn restore_with(
        t: &Tree,
        s: &Sys,
        lay: &Layout,
        json: bool,
        fail: &dyn Fn(&str, &[String]) -> bool,
    ) -> (u8, String, Vec<(String, Marks)>) {
        let mut a = vec![
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "restore",
            "--commit",
        ];
        if json {
            a.push("--json");
        }
        let seen = RefCell::new(Vec::new());
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            let line = c.shell();
            let before: Vec<String> = seen
                .borrow()
                .iter()
                .map(|x: &(String, Marks)| x.0.clone())
                .collect();
            seen.borrow_mut().push((line.clone(), marks(t)));
            if fail(&line, &before) {
                Err("it failed".to_string())
            } else {
                Ok(Vec::new())
            }
        };
        let (code, _, err) = run_with(lay, &opts_of(&a), s, &[Stage::Restore], &step);
        (code, err, seen.into_inner())
    }

    /// A copy is complete only once its last command (the atimes' capture,
    /// after the archiver) has run and its read-back passed: every step
    /// runs with the start mark and no complete one, the boot mark of the
    /// tree before gone; a failed read-back or a step after the archiver
    /// failing leaves no complete mark.  Text mode the same.
    #[test]
    fn the_complete_mark_comes_last() {
        let (t, s, l) = restored("load-exec-done", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let mark = status::copy_mark_text(
            &lay,
            &crate::load::target::prepare(&lay, &opts_of(&["--map", "vda=vdb"]), &s).mapping,
            Some("latest"),
        );
        let archiver = |l: &str| l.contains("rustic-bko -P ") && l.contains(" --repository /srv/r");
        let earlier = || {
            t.file(&status::restore_done_marker(), "an earlier copy's\n")
                .file(&status::boot_marker(), "");
            let _ = std::fs::remove_file(t.p(&status::restore_started_marker()));
        };
        for json in [false, true] {
            // It runs to its end.
            earlier();
            let (code, err, seen) = restore_with(&t, &s, &lay, json, &|_, _| false);
            assert_eq!(code, EXIT_OK, "{json}: {err}");
            let lines: Vec<&str> = seen.iter().map(|(l, _)| l.as_str()).collect();
            let at = lines
                .iter()
                .position(|l| archiver(l))
                .unwrap_or_else(|| panic!("{json}: no archiver: {lines:?}"));
            assert!(
                at + 1 < lines.len() && lines.last().unwrap().contains("atime"),
                "{json}: {lines:?}"
            );
            for (l, m) in &seen {
                assert_eq!(m, &(Some(mark.clone()), None, false), "{json}: {l}");
            }
            assert_eq!(
                marks(&t),
                (Some(mark.clone()), Some(mark.clone()), false),
                "{json}"
            );
            // A step after the archiver fails.
            earlier();
            let (code, err, seen) = restore_with(&t, &s, &lay, json, &|l, before| {
                !archiver(l) && before.iter().any(|b| archiver(b))
            });
            assert_eq!(code, EXIT_FAILED, "{json}: {err}");
            assert!(
                err.contains("bko-holt load: restore: it failed"),
                "{json}: {err}"
            );
            assert!(seen.iter().any(|(l, _)| archiver(l)), "{json}");
            assert_eq!(marks(&t), (Some(mark.clone()), None, false), "{json}");
            // Every step passes, but the tree doesn't show the system.
            earlier();
            std::fs::remove_file(t.p("/mnt/bko-target/etc/fstab")).unwrap();
            let (code, err, _) = restore_with(&t, &s, &lay, json, &|_, _| false);
            assert_eq!(code, EXIT_FAILED, "{json}: {err}");
            assert!(
                err.contains("restore ran, but the disks don't show it done"),
                "{json}: {err}"
            );
            assert_eq!(marks(&t), (Some(mark.clone()), None, false), "{json}");
            t.file("/mnt/bko-target/etc/fstab", "");
        }
    }

    /// A partition stage that runs removes both copy marks (the disks are
    /// new again), and boot.done only under --json; it records its table
    /// in SYS's `RUN_DIR`.
    #[test]
    fn the_partition_stage_clears_the_copy_marks() {
        let (t, s, l) = restored("load-exec-partition", "/usr/sbin/rustic-bko");
        t.file("/proc/self/mountinfo", "");
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let (record, text) =
            crate::load::target::prepare(&lay, &opts_of(&["--map", "vda=vdb"]), &s)
                .mapping
                .records
                .remove(0);
        for json in [false, true] {
            t.file(&status::restore_started_marker(), "x\n")
                .file(&status::restore_done_marker(), "x\n")
                .file(&status::boot_marker(), "")
                .file(&status::keys_done_marker(), "");
            std::fs::remove_file(t.p(&record)).unwrap();
            let mut a = vec![
                "--map",
                "vda=vdb",
                "--erase",
                "/dev/vdb",
                "--only",
                "partition",
                "--commit",
            ];
            if json {
                a.push("--json");
            }
            let ran = Cell::new(0);
            let step = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                ran.set(ran.get() + 1);
                Ok(Vec::new())
            };
            let (code, out, err) = run_with(&lay, &opts_of(&a), &s, &[Stage::Partition], &step);
            assert_eq!(code, EXIT_OK, "{json}: {out}{err}");
            assert!(ran.get() > 0, "{json}");
            assert_eq!(marks(&t), (None, None, !json), "{json}");
            // New containers need boot's key steps again (open question 25).
            assert!(!t.p(&status::keys_done_marker()).exists(), "{json}");
            assert_eq!(
                std::fs::read_to_string(t.p(&record)).ok().as_deref(),
                Some(text.as_str()),
                "{json}"
            );
        }
    }

    // ---- the events (RT10f, RT10g) ----------------------------------------

    use crate::json::Value;
    use crate::testutil::Tree;
    use std::cell::{Cell, RefCell};

    /// `run_core` with STEP and STOP, its events read back: the exit, the
    /// events, standard error.  Each event is one line within the
    /// reader's limit.
    pub(super) fn events_with(
        lay: &Layout,
        a: &[&str],
        s: &Sys,
        stages: &[Stage],
        step: Step<'_>,
        stop: &dyn Fn() -> bool,
    ) -> (u8, Vec<Value>, String) {
        events_of(lay, a, s, stages, step, stop, || "SIGTERM", false)
    }

    /// `events_with`, the stop's signal named by SIGNAL, and with DRY the
    /// dry run's archiver run (`Events::dry_archiver`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn events_of(
        lay: &Layout,
        a: &[&str],
        s: &Sys,
        stages: &[Stage],
        step: Step<'_>,
        stop: &dyn Fn() -> bool,
        signal: fn() -> &'static str,
        dry: bool,
    ) -> (u8, Vec<Value>, String) {
        let lines = RefCell::new(Vec::new());
        let (code, err) = {
            let mut sink = |l: &str| lines.borrow_mut().push(l.to_string());
            let (code, _, err) = run_core(
                lay,
                &opts_of(a),
                s,
                stages,
                step,
                &mut Events::to(&mut sink, stop).named(signal).dry_archiver(dry),
            );
            (code, err)
        };
        let evs = lines
            .into_inner()
            .iter()
            .map(|l| {
                assert!(
                    l.ends_with('\n')
                        && l.matches('\n').count() == 1
                        && l.len() <= jsonout::EVENT_LINE_MAX,
                    "{l}"
                );
                crate::json::parse(l).unwrap_or_else(|e| panic!("{}: {l}", e.message))
            })
            .collect();
        (code, evs, err)
    }

    pub(super) fn names(evs: &[Value]) -> Vec<&str> {
        evs.iter().map(|e| e.get_str("event").unwrap()).collect()
    }

    pub(super) fn of_kind<'a>(evs: &'a [Value], kind: &str) -> Vec<&'a Value> {
        evs.iter()
            .filter(|e| e.get_str("event") == Some(kind))
            .collect()
    }

    /// A private password file at /k/pw, as bko-rescue makes them.
    fn private_pw(t: &Tree) {
        use std::os::unix::fs::PermissionsExt;
        t.file("/k/pw", "pw");
        std::fs::set_permissions(t.p("/k/pw"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(t.p("/k"), std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn layout_of(l: &str) -> Layout {
        Layout::from_json(crate::json::parse(l).unwrap()).unwrap()
    }

    /// The start event, then the stream's own order: every stage it names
    /// either skipped or run; inside a stage cmd, (progress, warning),
    /// `cmd_done`; `stage_done` or failed; end last, once.
    pub(super) fn assert_order(evs: &[Value]) {
        let n = names(evs);
        assert_eq!(n.first(), Some(&"start"), "{n:?}");
        assert_eq!(n.last(), Some(&"end"), "{n:?}");
        assert_eq!(
            n.iter().filter(|e| **e == "start" || **e == "end").count(),
            2,
            "{n:?}"
        );
        let start = &evs[0];
        assert_eq!(
            (start.get_str("format"), start.get_u64("schema")),
            (Some("bko-holt-events"), Some(1))
        );
        assert_eq!(start.get_u64("pid"), Some(u64::from(std::process::id())));
        let mut in_cmd = false;
        // A dry run's archiver runs, as `would` with no `cmd_done` (open
        // question 5): its progress is its own, and it ends at the next
        // event that isn't.
        let mut dry = false;
        for e in &evs[1..evs.len() - 1] {
            match e.get_str("event").unwrap() {
                "cmd" => {
                    assert!(!in_cmd || dry, "{n:?}");
                    dry = e.get_bool("runs_dry") == Some(true);
                    in_cmd = e.get_bool("would") != Some(true) || dry;
                }
                // Each the running command's.
                "progress" => assert!(in_cmd, "{n:?}"),
                // (Close's may come from its read-back, after its last one.)
                "warning" => assert!(in_cmd || e.get_str("stage") == Some("close"), "{n:?}"),
                "stopping" | "snapshot_failed" | "snapshot_skipped" => {}
                "cmd_done" => {
                    assert!(in_cmd && !dry, "{n:?}");
                    in_cmd = false;
                }
                "stage" | "skip" | "stage_done" | "failed" | "problems" | "restart_needed" => {
                    assert!(!in_cmd || dry, "{n:?}");
                    (in_cmd, dry) = (false, false);
                }
                // After the wipe's cmd_done (open question 25).
                "keys_done" => assert!(!in_cmd, "{n:?}"),
                other => panic!("{other}: {n:?}"),
            }
        }
    }

    /// holt-json.md's open question 25 (approved 2026-12-10 by the user): the
    /// boot stage runs its key steps first, then the wipe of RUN_DIR/keys,
    /// whose end writes keys.done and the `keys_done` event, then the rest
    /// (the chroot's binds after it).  Run again with keys.done there (a
    /// failed boot stage's Try again, Install without an entry), the key
    /// steps are skipped and the wipe runs again, with its event; a dry
    /// run writes neither.  partition, assemble and restore remove the mark.
    #[test]
    fn the_boot_stage_wipes_the_keys_after_its_key_steps() {
        let (t, s, _) = restored("load-exec-keys", "/usr/sbin/rustic-bko");
        for p in [
            "rustic-bko",
            "cryptsetup",
            "grub-install",
            "update-grub",
            "update-initramfs",
        ] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        let lay = layout_of(&crate::load::layout::sample::luks_keyfile());
        let never = || false;
        let ran = RefCell::new(Vec::<Cmd>::new());
        let run = |a: &[&str]| {
            ran.borrow_mut().clear();
            events_with(
                &lay,
                a,
                &s,
                &[Stage::Boot],
                &|c, _, _, _, _| {
                    ran.borrow_mut().push(c.clone());
                    Ok(Vec::new())
                },
                &never,
            )
        };
        let commit = [
            "--map",
            "vda=vdb",
            "--only",
            "boot",
            "--commit",
            "--json",
            "--wipe-secret",
            "/s/password",
            "--wipe-secret",
            "/s/k0",
            "--wipe-secret",
            "/s/gone",
            "--wipe-secret",
            "/s/link",
        ];
        // The plan's boot stage: key steps, the wipe, then the rest.
        let planned = plan::check(&lay, &opts_of(&commit), &s)
            .built
            .stage(Stage::Boot)
            .to_vec();
        let keys: Vec<usize> = (0..planned.len()).filter(|&i| planned[i].key_step).collect();
        let wipe = planned.iter().position(|c| c.wipes_keys).expect("the wipe");
        assert_eq!(
            planned[wipe].argv,
            ["rm", "-rf", &format!("{RUN_DIR}/keys")],
            "{planned:?}"
        );
        // The restored key file's keyslot and the temporary key's removal.
        assert_eq!(keys.len(), 2, "{planned:?}");
        assert!(keys.iter().all(|&i| i < wipe), "{planned:?}");
        assert!(
            planned[keys[0]].argv.join(" ").contains("luksAddKey")
                && planned[keys[1]].argv.join(" ").contains("luksRemoveKey"),
            "{planned:?}"
        );
        // Nothing runs from the restored system before the wipe.
        let first_chroot = planned
            .iter()
            .position(|c| {
                c.argv.first().is_some_and(|a| a == "chroot")
                    || c.argv.iter().any(|a| a == "--rbind")
            })
            .expect("a chroot");
        assert!(wipe < first_chroot, "{planned:?}");
        let mark = t.p(&status::keys_done_marker());
        let _ = std::fs::remove_file(&mark);
        let key = format!("{RUN_DIR}/keys/cryptroot");
        t.file(&key, "a temporary key");
        // The caller's own (--wipe-secret): two files, one gone already, a
        // link to a file that isn't one of them.
        t.file("/s/password", "a password").file("/s/k0", "a passphrase").file("/elsewhere", "kept");
        std::os::unix::fs::symlink(t.p("/elsewhere"), t.p("/s/link")).unwrap();
        let (code, evs, err) = run(&commit);
        assert_eq!(code, EXIT_OK, "{err}{evs:?}");
        assert_order(&evs);
        for f in ["/s/password", "/s/k0", "/s/link"] {
            assert!(std::fs::symlink_metadata(t.p(f)).is_err(), "{f}");
        }
        assert_eq!(std::fs::read_to_string(t.p("/elsewhere")).unwrap(), "kept");
        // The wipe never through the runner: it is bko-holt's own.
        let cmds = ran.borrow().clone();
        assert!(cmds.iter().all(|c| !c.wipes_keys));
        assert_eq!(cmds.iter().filter(|c| c.key_step).count(), 2);
        assert!(!t.p(&key).exists() && !t.p(&format!("{RUN_DIR}/keys")).exists());
        // The mark names this layout and its targets.
        let p = plan::check(&lay, &opts_of(&commit), &s);
        assert_eq!(
            std::fs::read_to_string(&mark).unwrap(),
            status::restore_mark_text(&lay, &p.mapping)
        );
        // keys_done: once, right after the wipe's cmd_done, with its n.
        let at = names(&evs).iter().position(|e| *e == "keys_done").expect("keys_done");
        assert_eq!(of_kind(&evs, "keys_done").len(), 1);
        assert_eq!(evs[at - 1].get_str("event"), Some("cmd_done"));
        assert_eq!(evs[at - 1].get("status"), Some(&Value::UInt(0)));
        assert_eq!(evs[at].get_str("stage"), Some("boot"));
        let n = evs[at].get_u64("n");
        assert_eq!(n, Some(wipe as u64 + 1));
        assert_eq!(evs[at - 1].get_u64("n"), n);
        // Again, keys.done there: no key step runs, the wipe and its event do.
        let (code, evs, err) = run(&commit);
        assert_eq!(code, EXIT_OK, "{err}{evs:?}");
        assert_order(&evs);
        let again = ran.borrow().clone();
        assert!(again.iter().all(|c| !c.key_step), "{again:?}");
        assert_eq!(again.len(), cmds.len() - 2);
        assert_eq!(of_kind(&evs, "keys_done").len(), 1);
        // Each cmd event is still numbered as the plan has it.
        assert!(of_kind(&evs, "cmd")
            .iter()
            .all(|c| c.get_u64("of") == Some(planned.len() as u64)));
        // A mark that isn't this restore's (another layout's or targets',
        // an older bko-holt's empty one): the key steps run again.
        for other in ["", "layout other 2026-01-01T00:00:00Z\ntarget vda vdc\n"] {
            std::fs::write(&mark, other).unwrap();
            let (code, evs, err) = run(&commit);
            assert_eq!(code, EXIT_OK, "{err}{evs:?}");
            assert_eq!(ran.borrow().iter().filter(|c| c.key_step).count(), 2, "{other:?}");
        }
        // The mark can't be written (a directory in its place): keys_done
        // comes all the same (the keys are gone), then `failed`.
        let _ = std::fs::remove_file(&mark);
        std::fs::create_dir_all(&mark).unwrap();
        let (code, evs, err) = run(&commit);
        assert_eq!(code, EXIT_FAILED, "{err}{evs:?}");
        let ns = names(&evs);
        let done_at = ns.iter().position(|e| *e == "keys_done").expect("keys_done");
        assert!(ns.iter().position(|e| *e == "failed").is_some_and(|f| done_at < f), "{ns:?}");
        std::fs::remove_dir(&mark).unwrap();
        // A dry run: no mark written, no event.
        let _ = std::fs::remove_file(&mark);
        let dry = ["--map", "vda=vdb", "--only", "boot", "--json"];
        let (code, evs, err) = events_with(
            &lay,
            &dry,
            &s,
            &[Stage::Boot],
            &|_, _, _, _, _| panic!("a dry run runs nothing"),
            &never,
        );
        assert_eq!(code, EXIT_OK, "{err}{evs:?}");
        assert!(of_kind(&evs, "keys_done").is_empty());
        assert!(!mark.exists());
        // --wipe-secret names a directory: the wipe fails, so the stage
        // stops before its chroot.
        t.file("/s/dir/x", "x");
        let e = wipe_secret_files(&s, &["/s/dir".to_string()]).unwrap_err();
        assert!(e.contains("not a regular file"), "{e}");
        assert!(t.p("/s/dir/x").exists());
    }

    /// GELI's setkey step (a FreeBSD provider keyed by a key file alone,
    /// made with a temporary key: docs/design/geli-zfs-key-link.md), its
    /// `bko-holt key-path` refusing the restored key file: exec stops at
    /// that step, so the temporary key's removal after it never runs, nor
    /// the wipe of `RUN_DIR/keys`, and no keys_done marker is written; the
    /// temporary key still opens the provider and the boot stage can run
    /// again.  The script's own texts are geli.rs's and key_path_steps.rs's.
    #[test]
    fn a_geli_key_file_key_path_refuses_keeps_the_temporary_key() {
        use crate::other::geli::tests::{put, ufs_on_geli};
        let t = rescue("load-exec-geli-keylink", &[0u8; 512]);
        for p in ["geli", "gpart", "newfs", "diskinfo", "rm"] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.file(
            "/proc/self/mountinfo",
            "36 35 253:19 / /mnt/bko-target rw,relatime - ufs /dev/vdb3.eli rw\n",
        );
        t.file("/mnt/bko-target/etc/fstab", "/dev/vtbd0p3.eli\t/\tufs\trw\t1\t1\n")
            .file("/mnt/bko-target/etc/os-release", "ID=freebsd\n");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let lay = Layout::from_json(ufs_on_geli(|r| {
            put(r, "keyed_by", Value::from("keyfile"));
            put(r, "keyfiles", Value::from(vec!["/boot/keys/root.key"]));
            put(r, "iterations", Value::from(-1i64));
        }))
        .unwrap();
        let never = || false;
        let commit = ["--map", "vtbd0=vdb", "--only", "boot", "--commit", "--json"];
        let p = plan::check(&lay, &opts_of(&commit), &s);
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        let planned: Vec<Cmd> = p
            .built
            .stage(Stage::Boot)
            .iter()
            .filter(|c| !c.is_note())
            .cloned()
            .collect();
        // The plan: setkey's step, the temporary key's removal, then the wipe.
        let tmp = format!("{RUN_DIR}/keys/vtbd0p3.key");
        let keys: Vec<usize> = (0..planned.len()).filter(|&i| planned[i].key_step).collect();
        let wipe = planned.iter().position(|c| c.wipes_keys).expect("the wipe");
        assert_eq!(keys.len(), 2, "{planned:?}");
        assert!(planned[keys[0]].argv.join(" ").contains("key-path /mnt/bko-target /boot/keys/root.key")
            && planned[keys[0]].argv.join(" ").contains("geli setkey -n 0"), "{planned:?}");
        assert_eq!(planned[keys[1]].argv, ["rm", "-f", &tmp], "{planned:?}");
        assert!(keys[1] < wipe, "{planned:?}");
        // exec: key-path refuses (the step fails); nothing after it runs.
        t.file(&tmp, "a temporary key");
        let _ = std::fs::remove_file(t.p(&status::keys_done_marker()));
        let ran = RefCell::new(Vec::<Cmd>::new());
        let (code, evs, err) = events_with(
            &lay,
            &commit,
            &s,
            &[Stage::Boot],
            &|c, _, _, _, _| {
                ran.borrow_mut().push(c.clone());
                if c.key_step && c.argv.join(" ").contains("key-path") {
                    return Err(StepFail::of_text(
                        "bko-holt key-path: /boot/keys/root.key: leads to /dev/da1".into(),
                    ));
                }
                Ok(Vec::new())
            },
            &never,
        );
        assert_eq!(code, EXIT_FAILED, "{err}{evs:?}");
        assert_order(&evs);
        let ran: Vec<Cmd> = ran.borrow().iter().filter(|c| !c.is_note()).cloned().collect();
        assert_eq!(ran.len(), 1, "{ran:?}{err}");
        assert!(ran[0].argv.join(" ").contains("geli setkey"), "{ran:?}");
        let failed = of_kind(&evs, "failed");
        assert_eq!(failed.len(), 1, "{evs:?}");
        assert_eq!(failed[0].get_str("stage"), Some("boot"));
        assert!(t.p(&tmp).exists(), "the temporary key stays");
        assert!(t.p(&format!("{RUN_DIR}/keys")).is_dir(), "no wipe");
        assert!(of_kind(&evs, "keys_done").is_empty(), "{evs:?}");
        assert!(!t.p(&status::keys_done_marker()).exists());
        // Resolved: both key steps run, then the wipe (bko-holt's own).
        let ran = RefCell::new(Vec::<Cmd>::new());
        let (code, evs, err) = events_with(
            &lay,
            &commit,
            &s,
            &[Stage::Boot],
            &|c, _, _, _, _| {
                ran.borrow_mut().push(c.clone());
                Ok(Vec::new())
            },
            &never,
        );
        assert_eq!(code, EXIT_OK, "{err}{evs:?}");
        assert_eq!(ran.borrow().iter().filter(|c| c.key_step).count(), 2);
        assert!(!t.p(&format!("{RUN_DIR}/keys")).exists());
        assert_eq!(of_kind(&evs, "keys_done").len(), 1);
    }

    /// crypttab's key file the restored system couldn't read (a link out of
    /// the restored tree, dangling: `crate::keylink`): the key step resolving
    /// it fails before any keyslot is added, saying how to go on; the
    /// temporary key's removal after it never runs, nor the wipe of
    /// `RUN_DIR/keys`, so the temporary key still opens the container and the
    /// boot stage can run again.  The step's script, run by sh with a fake
    /// bko-holt (`BKO_HOLT`, as exec gives a key step) and cryptsetup, calls
    /// no cryptsetup then; resolved, it gives cryptsetup the resolved file.
    #[test]
    fn a_key_file_the_restored_system_cant_read_keeps_the_temporary_key() {
        let (t, s, _) = restored("load-exec-keylink", "/usr/sbin/rustic-bko");
        for p in ["rustic-bko", "cryptsetup", "grub-install", "update-grub", "update-initramfs"] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        let lay = layout_of(&crate::load::layout::sample::luks_keyfile());
        let never = || false;
        let commit = ["--map", "vda=vdb", "--only", "boot", "--commit", "--json"];
        let planned = plan::check(&lay, &opts_of(&commit), &s).built.stage(Stage::Boot).to_vec();
        let keys: Vec<&Cmd> = planned.iter().filter(|c| c.key_step).collect();
        assert_eq!(keys.len(), 2, "{planned:?}");
        let script = keys[0].argv.last().unwrap().clone();
        assert!(script.starts_with("k=$(\"${BKO_HOLT:-bko-holt}\" key-path /mnt/bko-target /etc/keys/root.key) || {"), "{script}");
        // exec: the first key step fails; nothing after it runs.
        let key = format!("{RUN_DIR}/keys/cryptroot");
        t.file(&key, "a temporary key");
        let _ = std::fs::remove_file(t.p(&status::keys_done_marker()));
        let ran = RefCell::new(Vec::<Cmd>::new());
        let (code, evs, err) = events_with(
            &lay,
            &commit,
            &s,
            &[Stage::Boot],
            &|c, _, _, _, _| {
                ran.borrow_mut().push(c.clone());
                if c.key_step && c.argv.join(" ").contains("key-path") {
                    return Err(StepFail::of_text("bko-holt key-path: /etc/keys/root.key: not in the restored tree".into()));
                }
                Ok(Vec::new())
            },
            &never,
        );
        assert_eq!(code, EXIT_FAILED, "{err}{evs:?}");
        let ran: Vec<Cmd> = ran.borrow().iter().filter(|c| !c.is_note()).cloned().collect();
        assert_eq!(ran.len(), 1, "{ran:?}");
        assert!(!ran.iter().any(|c| c.argv.join(" ").contains("luksRemoveKey")), "{ran:?}");
        assert!(t.p(&key).exists(), "the temporary key stays");
        assert!(!t.p(&status::keys_done_marker()).exists());
        // The script itself, under sh: a fake bko-holt refusing, then one
        // resolving, a fake cryptsetup recording what it is given.
        let d = crate::testutil::TempDir::new("load-exec-keylink-sh");
        let log = d.path().join("log");
        let bin = d.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let fake = |name: &str, body: &str| {
            let f = bin.join(name);
            std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
            crate::testutil::executable(&f);
            f
        };
        fake("cryptsetup", &format!("echo \"cryptsetup $*\" >> {}; case \"$*\" in *--test-passphrase*) exit 2 ;; esac; exit 0", log.display()));
        let sh = |holt: &std::path::Path| {
            let _ = std::fs::remove_file(&log);
            let o = Command::new("sh")
                .args(["-c", &script])
                .env("BKO_HOLT", holt)
                .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
                .output()
                .unwrap();
            (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned(), std::fs::read_to_string(&log).unwrap_or_default())
        };
        let refuse = fake("holt-refuses", "echo 'bko-holt key-path: /etc/keys/root.key: leads to /run/keys/k' >&2; exit 4");
        let (code, err, calls) = sh(&refuse);
        assert_eq!(code, Some(4), "{err}");
        assert!(err.contains("leads to /run/keys/k") && err.contains("start again from the format stage with --key-file cryptroot=FILE"), "{err}");
        assert_eq!(calls, "", "no cryptsetup at all");
        // No link on its path (missing): fails the same, saying to put the
        // file back, never labelled a warning.
        let missing = fake("holt-missing", "echo 'bko-holt key-path: /etc/keys/root.key: not in the restored tree' >&2; exit 3");
        let (code, err, calls) = sh(&missing);
        assert_eq!(code, Some(3), "{err}");
        assert!(err.contains("not in the restored tree") && err.contains("The temporary key is kept") && err.contains("put /etc/keys/root.key back in the restored tree") && !err.contains("warning"), "{err}");
        assert_eq!(calls, "", "no cryptsetup at all");
        let resolve = fake("holt-resolves", "echo /mnt/bko-target/root/k");
        let (code, err, calls) = sh(&resolve);
        assert_eq!(code, Some(0), "{err}");
        assert!(calls.contains("--key-file=/mnt/bko-target/root/k ") && calls.contains("luksAddKey --key-file=/run/bko-holt/keys/cryptroot ") && calls.trim_end().ends_with(" /mnt/bko-target/root/k"), "{calls}");
    }

    /// Without --commit: every stage the run asks for, boot and close too
    /// (J11), nothing run, end 0, and at boot what can't be seen before the
    /// files are back.  Under --json its commands as `would`, no `cmd_done`,
    /// each stage done unchecked.
    #[test]
    fn a_dry_run_ticks_through_every_stage() {
        let t = rescue("load-exec-ev-dry", &[]);
        for p in [
            "rustic-bko",
            "grub-install",
            "update-grub",
            "update-initramfs",
            "efibootmgr",
        ] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        private_pw(&t);
        let s = Sys::new(
            t.root(),
            Box::new(crate::sys::FakeRunner::default().with(
                "/usr/sbin/rustic-bko --version",
                "rustic 0.12.0+backotter.4\n",
            )),
            true,
        );
        let lay = layout_of(&crate::load::layout::sample::bios_mbr());
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--through",
            "close",
            "--json",
        ];
        let never = || false;
        let (code, evs, err) = events_with(
            &lay,
            &a,
            &s,
            &Stage::WRITING,
            &|_, _, _, _, _| panic!("a dry run runs nothing"),
            &never,
        );
        assert_eq!(code, EXIT_OK, "{err}{evs:?}");
        assert_order(&evs);
        let start = &evs[0];
        assert_eq!(
            (start.get_bool("commit"), start.get("log")),
            (Some(false), Some(&Value::Null))
        );
        let stages: Vec<&str> = start
            .get_arr("stages")
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        // (No snapshots stage: this plan has none.)
        let all = Stage::WRITING.into_iter().filter(|s| *s != Stage::Snapshots);
        assert!(stages.iter().copied().eq(all.clone().map(Stage::name)), "{stages:?}");
        let p = plan::check(&lay, &opts_of(&a), &s);
        for st in all {
            assert_eq!(
                start.u64_at(&["stage_commands", st.name()]),
                Some(p.built.stage(st).len() as u64),
                "{st:?}"
            );
            let seen = evs.iter().any(|e| {
                matches!(e.get_str("event"), Some("stage" | "skip"))
                    && e.get_str("stage") == Some(st.name())
            });
            assert!(seen, "{st:?}: {:?}", names(&evs));
        }
        assert!(start.get_str("plan_sha256").is_some_and(|h| h.len() == 64));
        // boot ran as a dry run would.
        assert!(
            of_kind(&evs, "stage")
                .iter()
                .any(|e| e.get_str("stage") == Some("boot")),
            "{:?}",
            names(&evs)
        );
        let cmds = of_kind(&evs, "cmd");
        assert!(!cmds.is_empty() && cmds.iter().all(|c| c.get_bool("would") == Some(true)));
        assert!(cmds.iter().any(|c| c.get_str("stage") == Some("boot")));
        assert!(of_kind(&evs, "cmd_done").is_empty());
        assert!(
            of_kind(&evs, "stage_done")
                .iter()
                .all(|d| d.get_bool("checked") == Some(false))
        );
        // n of of within each stage.
        for e in &cmds {
            let st = Stage::parse(e.get_str("stage").unwrap()).unwrap();
            assert_eq!(e.get_u64("of"), Some(p.built.stage(st).len() as u64));
        }
        // The archiver's step in restore names its part.
        let arch: Vec<&&Value> = cmds
            .iter()
            .filter(|c| c.get("archiver").is_some_and(|a| !a.is_null()))
            .collect();
        assert!(!arch.is_empty() && arch.iter().all(|c| c.get_str("stage") == Some("restore")));
        assert_eq!(arch[0].u64_at(&["archiver", "part"]), Some(1));
        assert_eq!(
            arch[0].u64_at(&["archiver", "parts"]),
            Some(arch.len() as u64)
        );
        let end = evs.last().unwrap();
        assert_eq!(
            (end.get_u64("exit"), end.get_bool("stopped")),
            (Some(0), Some(false))
        );
        let unseen = "The system's files aren't in /mnt/bko-target yet, so this plan can't say what these commands will find in them.  The real run stops here if /mnt/bko-target/etc/fstab isn't there by then.";
        for e in of_kind(&evs, "stage") {
            let at_boot = e.get_str("stage") == Some("boot");
            assert_eq!(e.get_str("unseen"), at_boot.then_some(unseen), "{e:?}");
        }
        // Text mode, the same arguments but --json: the same stages to the end.
        let text = |args: &[&str]| {
            let o = opts_of(args);
            run(&lay, &o, &s, &o.stages())
        };
        let text_args = &a[..a.len() - 1];
        let (code, out, err) = text(text_args);
        assert_eq!((code, err.as_str()), (EXIT_OK, ""), "{out}");
        assert!(
            out.contains(&format!("# ---- boot ----\n# {unseen}\n")),
            "{out}"
        );
        assert!(out.contains("# ---- close ----\n"), "{out}");
        assert!(
            out.ends_with("# Nothing was written: add --commit to run these.\n"),
            "{out}"
        );
        assert_eq!(
            out.matches("aren't in /mnt/bko-target yet").count(),
            1,
            "{out}"
        );
        // As far as boot: the same.
        let with = |n: usize, last: &[&'static str]| [&text_args[..n], last].concat();
        let (code, out, err) = text(&with(6, &["--through", "boot"]));
        assert_eq!((code, err.as_str()), (EXIT_OK, ""), "{out}");
        assert!(out.contains(unseen), "{out}");
        // Boot alone needs the files: nothing in this run restores them.
        let missing = "bko-holt load: boot: /mnt/bko-target/etc/fstab isn't there; restore the system into /mnt/bko-target first\n";
        let (code, out, err) = text(&with(2, &["--only", "boot"]));
        assert_eq!((code, err.as_str()), (EXIT_FAILED, missing), "{out}");
        // A plan that is refused keeps its own exit status.
        let (code, out, err) = text(&with(
            0,
            &["--map", "vda=vdz", "--repo", "/srv/r", "--through", "close"],
        ));
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
        // With the files there, as an earlier `--only mount` and copy left
        // them, there's nothing to say.
        t.file("/mnt/bko-target/etc/fstab", "");
        let (code, out, err) = text(text_args);
        assert_eq!(code, EXIT_OK, "{err}");
        assert!(
            out.contains("# ---- boot ----\n") && !out.contains(unseen),
            "{out}"
        );
    }

    /// A real whole restore whose archiver ended well but left no system in the
    /// target still fails at boot: only its plan goes on.
    #[test]
    fn a_real_run_without_the_files_stops_at_boot() {
        let (t, s, l) = restored("load-exec-no-files", "/usr/sbin/rustic-bko");
        let lay = layout_of(&l);
        for f in ["etc/fstab", "etc/os-release"] {
            let _ = std::fs::remove_file(t.p(&format!("/mnt/bko-target/{f}")));
        }
        let missing = "boot: /mnt/bko-target/etc/fstab isn't there; restore the system into /mnt/bko-target first";
        for json in [false, true] {
            let mut a = vec!["--map", "vda=vdb", "--only", "boot", "--commit"];
            a.extend(json.then_some("--json"));
            let ran = |c: &Cmd,
                       _: &mut Option<std::fs::File>,
                       _: &Sys|
             -> Result<Vec<String>, String> { panic!("it ran {c:?}") };
            let (code, _, err) = run_with(&lay, &opts_of(&a), &s, &[Stage::Boot], &ran);
            assert_eq!(code, EXIT_FAILED, "{err}");
            assert!(err.contains(missing), "{err}");
        }
        // The stages of a whole restore, those before boot as if they had run.
        t.file("/usr/sbin/rustic-bko", "");
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "boot",
            "--commit",
        ];
        let none = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
        let (code, _, err) = run_with(
            &lay,
            &opts_of(&a),
            &s,
            &[Stage::Restore, Stage::Boot],
            &none,
        );
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert!(
            err.contains("restore ran, but the disks don't show it done"),
            "{err}"
        );
    }

    /// With --commit: each step a cmd and its `cmd_done`, the stage done and
    /// checked, end 0, the lock held while it ran and gone after.
    #[test]
    fn a_commit_run_reports_each_step() {
        let (t, s, l) = restored("load-exec-ev-ok", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "restore",
            "--commit",
            "--json",
        ];
        let never = || false;
        let locked = Cell::new(true);
        let (code, evs, err) = events_with(
            &lay,
            &a,
            &s,
            &[Stage::Restore],
            &|_, _, _, _, _| {
                locked.set(locked.get() && t.p(&lock_path()).exists());
                Ok(Vec::new())
            },
            &never,
        );
        assert_eq!(code, EXIT_OK, "{err}{evs:?}");
        assert_order(&evs);
        assert!(locked.get());
        assert!(!t.p(&lock_path()).exists());
        assert_eq!(
            evs[0].get_str("log"),
            Some(format!("{RUN_DIR}/log/load.log").as_str())
        );
        assert_eq!(evs[0].get_bool("commit"), Some(true));
        let cmds = of_kind(&evs, "cmd");
        let done = of_kind(&evs, "cmd_done");
        assert_eq!(cmds.len(), done.len());
        assert!(cmds.iter().all(|c| c.get_bool("would") == Some(false)));
        for (i, (c, d)) in cmds.iter().zip(&done).enumerate() {
            assert_eq!(
                (c.get_u64("n"), d.get_u64("n")),
                (Some(i as u64 + 1), Some(i as u64 + 1))
            );
            assert_eq!(c.get_u64("of"), Some(cmds.len() as u64));
            let want = if c.get_str("kind") == Some("run") {
                Value::UInt(0)
            } else {
                Value::Null
            };
            assert_eq!(d.get("status"), Some(&want));
        }
        let sd = of_kind(&evs, "stage_done");
        assert_eq!(sd.len(), 1);
        assert_eq!(sd[0].get_bool("checked"), Some(true));
        assert!(t.p(&status::restore_done_marker()).exists());
        // The archiver's step: kind run, its argv the --json run's.
        let arch = cmds
            .iter()
            .find(|c| c.at(&["archiver", "part"]).is_some())
            .unwrap();
        let argv: Vec<&str> = arch
            .get_arr("argv")
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(
            argv.windows(3)
                .any(|w| w == ["--json-progress", "--progress-interval", "1s"]),
            "{argv:?}"
        );
    }

    /// A `warns` command's warnings: inside it, before its `cmd_done`, and
    /// on standard error as text mode prints them.  The lock is gone by the
    /// time `end` is written.
    #[test]
    fn warnings_come_before_cmd_done() {
        let (t, s, l) = restored("load-exec-ev-warns", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "restore",
            "--commit",
            "--json",
        ];
        let never = || false;
        let first = Cell::new(true);
        let step: Step<'_> = &|_, _, _, _, _| {
            Ok(if first.replace(false) {
                vec!["x: warning: one".to_string()]
            } else {
                Vec::new()
            })
        };
        let (code, evs, err) = events_with(&lay, &a, &s, &[Stage::Restore], step, &never);
        assert_eq!(code, EXIT_OK, "{err}{evs:?}");
        assert_order(&evs);
        let n = names(&evs);
        let w = n.iter().position(|e| *e == "warning").unwrap();
        assert_eq!(&n[w - 1..=w + 1], ["cmd", "warning", "cmd_done"], "{n:?}");
        assert_eq!(
            (
                evs[w].get_str("source"),
                evs[w].get_u64("n"),
                evs[w].get_str("text")
            ),
            (Some("cmd"), Some(1), Some("x: warning: one"))
        );
        assert!(
            err.contains("bko-holt load: restore: x: warning: one\n"),
            "{err}"
        );
        // The lock, as each line is written.
        let lines = RefCell::new(Vec::new());
        let mut sink = |l: &str| {
            lines
                .borrow_mut()
                .push((l.to_string(), t.p(&lock_path()).exists()));
        };
        first.set(true);
        let (code, _, err) = run_core(
            &lay,
            &opts_of(&a),
            &s,
            &[Stage::Restore],
            step,
            &mut Events::to(&mut sink, &never),
        );
        assert_eq!(code, EXIT_OK, "{err}");
        let lines = lines.into_inner();
        assert!(lines[..lines.len() - 1].iter().all(|(_, held)| *held));
        assert!(
            lines
                .last()
                .is_some_and(|(l, held)| l.contains("\"event\":\"end\"") && !held),
            "{lines:?}"
        );
    }

    /// A step that fails: its `cmd_done`, then failed with its code, then end
    /// 1; no `stage_done`, no complete mark.  Problems: nothing runs.
    #[test]
    fn a_failure_and_problems_end_the_stream() {
        let (t, s, l) = restored("load-exec-ev-fail", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "restore",
            "--commit",
            "--json",
        ];
        let never = || false;
        let (code, evs, err) = events_with(
            &lay,
            &a,
            &s,
            &[Stage::Restore],
            &|c, _, _, _, _| {
                if c.archiver && c.argv.iter().any(|x| x == "restore") {
                    Err(StepFail {
                        text: "rustic-bko failed (exit status: 1):\n    boom".into(),
                        facts: FailFacts {
                            status: Some(1),
                            signal: None,
                            tail: vec!["boom".into()],
                        },
                        stopped: false,
                    })
                } else {
                    Ok(Vec::new())
                }
            },
            &never,
        );
        assert_eq!(code, EXIT_FAILED);
        assert_order(&evs);
        let n = names(&evs);
        assert_eq!(&n[n.len() - 3..], ["cmd_done", "failed", "end"], "{n:?}");
        assert!(of_kind(&evs, "stage_done").is_empty());
        let f = of_kind(&evs, "failed")[0];
        assert_eq!(f.get_str("code"), Some("archiver_failed"));
        assert_eq!(
            (f.get_str("stage"), f.get_str("program")),
            (Some("restore"), Some("rustic-bko"))
        );
        assert_eq!(
            f.get_str("text"),
            Some("rustic-bko failed (exit status: 1):\n    boom")
        );
        assert_eq!(f.get_u64("status"), Some(1));
        assert_eq!(f.get_arr("tail").map(Vec::len), Some(1));
        assert_eq!(
            f.get_u64("n"),
            of_kind(&evs, "cmd").last().unwrap().get_u64("n")
        );
        assert_eq!(evs.last().unwrap().get_u64("exit"), Some(1));
        assert!(
            err.contains("bko-holt load: restore: rustic-bko failed"),
            "{err}"
        );
        assert!(!t.p(&status::restore_done_marker()).exists());
        // Problems: no password file under --json.
        let a = [
            "--map", "vda=vdb", "--repo", "/srv/r", "--only", "restore", "--commit", "--json",
        ];
        let (code, evs, _) = events_with(
            &lay,
            &a,
            &s,
            &[Stage::Restore],
            &|_, _, _, _, _| panic!("nothing runs"),
            &never,
        );
        assert_eq!(code, EXIT_PLAN_PROBLEMS);
        assert_eq!(names(&evs), ["start", "problems", "end"]);
        assert!(
            evs[1]
                .get_arr("problems")
                .unwrap()
                .iter()
                .any(|p| p.get_str("code") == Some("password_needed"))
        );
        assert_eq!(
            (evs[1].get_u64("exit"), evs[2].get_u64("exit")),
            (Some(4), Some(4))
        );
        assert!(!t.p(&lock_path()).exists());
    }

    /// A text-mode run holds the lock while it writes, and only then.
    #[test]
    fn a_text_mode_run_holds_the_lock_too() {
        let (t, s, l) = restored("load-exec-text-lock", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        let seen = std::cell::Cell::new(0);
        let args = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--only", "restore", "--commit"];
        run_with(&lay, &opts_of(&args), &s, &[Stage::Restore], &|_, _, _| {
            let held = std::fs::read_to_string(t.p(&lock_path())).unwrap();
            assert!(held.contains(&format!("\"pid\":{}", std::process::id())), "{held}");
            seen.set(seen.get() + 1);
            Ok(vec![])
        });
        assert!(seen.get() > 0);
        assert!(!t.p(&lock_path()).exists());
    }

    #[test]
    fn a_repository_gone_away_is_said_as_it_happens() {
        let c = Cmd {
            archiver: true,
            ..Cmd::new(&["rustic-bko", "restore"])
        };
        let status = std::process::Command::new("false").status().unwrap();
        for (kill, killed) in [("kill -9 $$", true), ("exit 137", true), ("kill -15 $$", false), ("exit 1", false)] {
            let status = std::process::Command::new("sh").args(["-c", kill]).status().unwrap();
            assert_eq!(failed_text(&c, "rustic-bko", &status, "", &["x"]).ends_with(KILLED), killed, "{kill}");
        }
        let lost = "[ERROR] restore a: contents not restored: pack x not read: ";
        let e = format!("{lost}the repository doesn't answer any more\n");
        assert!(failed_text(&c, "rustic-bko", &status, &e, &[]).ends_with(REPO_GONE));
        let e = format!("{lost}bad sector\n");
        assert!(failed_text(&c, "rustic-bko", &status, &e, &[]).ends_with(CHECK_REPO));
        let mut seen = 0;
        let mut err = b"[WARN] pack x not read (try 1 of 3)\n[WARN] the repository doesn't".to_vec();
        assert!(outage_lines(&err, &mut seen).is_empty());
        err.extend(b" answer, waiting up to 300s for it: https://u:secret@h/r\n[INFO] the rep");
        let l = outage_lines(&err, &mut seen);
        assert_eq!(l, ["[WARN] the repository doesn't answer, waiting up to 300s for it: https://u:REDACTED@h/r"]);
        err.extend(b"ository answers again\n");
        assert_eq!(outage_lines(&err, &mut seen), ["[INFO] the repository answers again"]);
        assert!(outage_lines(&err, &mut seen).is_empty());
    }

    /// A disk pulled out while the archiver runs is said at once, once.
    #[test]
    fn a_target_disk_that_goes_away_is_said_while_the_copy_runs() {
        let t = crate::testutil::Tree::new("load-exec-watched");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        // (vdd: an earlier restore's, with a record; none of this run's.)
        for d in ["vdb", "vdc", "vdd"] {
            t.file(&super::super::target::table_record(d), "").file(&format!("/dev/{d}"), "");
        }
        let disks = ["vdb", "vdc", "gone"].map(String::from);
        let mut other = Watched::new(&s, &disks, false);
        let mut w = Watched::new(&s, &disks, true);
        assert_eq!(w.nodes.len(), 2);
        std::fs::remove_file(t.p("/dev/vdd")).unwrap();
        assert_eq!(w.gone(), None);
        std::fs::remove_file(t.p("/dev/vdc")).unwrap();
        assert!(w.gone().unwrap().starts_with("the target disk vdc isn't there any more"));
        assert_eq!(w.gone(), None);
        // Another command than the archiver may stop an array and make it again.
        assert_eq!((other.gone(), other.gone()), (None, None));
        t.file("/dev/vdc", "");
        assert_eq!(other.gone(), None);
        std::fs::remove_file(t.p("/dev/vdc")).unwrap();
        assert_eq!((other.gone(), other.gone()), (None, None));
        assert!(other.gone().unwrap().contains("vdc"));
    }

    /// The target disk fails or is pulled out in the middle of the copy:
    /// FreeBSD unmounts its UFS, and the backup isn't to blame.
    #[test]
    fn a_target_gone_in_the_middle_of_the_copy_is_named() {
        let (t, s, l) = restored("load-exec-gone", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        let args = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--only", "restore", "--commit", "--json"];
        let run = |gone: bool| {
            let (code, _, err) = events_with(&lay, &args, &s, &[Stage::Restore], &|c, _, _, _, _| {
                if !c.archiver || asks_restore_help(c) {
                    return Ok(vec![]);
                }
                if gone {
                    t.file("/proc/self/mountinfo", "");
                }
                Err(StepFail::of_text(format!("rustic-bko failed (exit status: 1): 1 file{CHECK_REPO}")))
            }, &|| false);
            assert_eq!(code, EXIT_FAILED, "{err}");
            err
        };
        let e = run(false);
        assert!(e.contains(CHECK_REPO) && !e.contains("pulled out"), "{e}");
        let e = run(true);
        assert!(
            !e.contains(CHECK_REPO)
                && e.contains("The target disk failed, or was pulled out, in the middle of the copy: its file systems aren't mounted any more."),
            "{e}"
        );
    }

    /// Ubuntu Core and Tiny Hat mount nothing at --target itself: a copy
    /// that fails there with everything mounted isn't the disk's fault.
    #[test]
    fn a_failed_copy_without_a_mount_at_the_target_is_not_the_disks() {
        for guest in ["uc24", "tinyhat64"] {
            let p = format!("{}/tests/corpus/{guest}/src.json", env!("CARGO_MANIFEST_DIR"));
            let l = Layout::from_json(crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap()).unwrap();
            let (t, s) = blank_rescue(&format!("load-exec-gone-{guest}"), 1 << 28);
            let o = opts_of(&["--map", &format!("{}=vdb", l.disks[0].name)]);
            let points = {
                let p = super::super::target::prepare(&l, &o, &s);
                super::super::commands::build(&p.layout, &o, &p.mapping).mount_points
            };
            assert!(!points.is_empty() && !points.contains(&o.target), "{guest}: {points:?}");
            let line = |i: usize, p: &String| format!("{} 1 0:{} / {p} rw - tmpfs none rw\n", 50 + i, 50 + i);
            let all: String = points.iter().enumerate().map(|(i, p)| line(i, p)).collect();
            t.file("/proc/self/mountinfo", all.as_str());
            assert_eq!(target_gone(&l, &o, &s), None, "{guest}");
            t.file("/proc/self/mountinfo", "");
            assert!(target_gone(&l, &o, &s).is_some(), "{guest}");
        }
    }

    /// A copy with the targets' file systems not mounted (the mount stage
    /// failed, or the system started again) went into the rescue system's own
    /// memory, all of it, and only then said that nothing was restored.
    #[test]
    fn no_copy_into_an_unmounted_tree() {
        let (t, s, l) = restored("load-exec-unmounted", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "")
            .file("/proc/self/mountinfo", "");
        let lay = layout_of(&l);
        let (code, evs, err) = events_with(
            &lay,
            &["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--only", "restore", "--commit", "--json"],
            &s,
            &[Stage::Restore],
            &|_, _, _, _, _| panic!("nothing runs"),
            &|| false,
        );
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{err}");
        assert_eq!(names(&evs), ["start", "stage", "problems", "end"], "{err}");
        let p = &evs[2].get_arr("problems").unwrap()[0];
        assert_eq!(p.get_str("code"), Some("tree_not_targets"));
        assert!(
            err.contains("the target's file systems aren't all mounted (not mounted: /mnt/bko-target")
                && err.ends_with("nothing was copied; run --only mount first\n"),
            "{err}"
        );
    }

    /// `restored`'s mountinfo.
    const TREE: &str = "36 35 253:19 / /mnt/bko-target rw - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw - ext4 /dev/vdb1 rw\n";

    /// What a boot stage that was killed leaves mounted on `TREE`.
    fn with_own_folders() -> String {
        let own = [
            "50 36 0:6 / /mnt/bko-target/dev rw - devtmpfs udev rw",
            "51 50 0:25 / /mnt/bko-target/dev/pts rw - devpts devpts rw",
            "52 36 0:23 / /mnt/bko-target/proc rw - proc proc rw",
            "53 36 0:22 / /mnt/bko-target/sys rw - sysfs sysfs rw",
            "54 36 0:26 / /mnt/bko-target/run rw - tmpfs tmpfs rw",
        ];
        format!("{TREE}{}\n", own.join("\n"))
    }

    /// The boot stage binds the rescue system's /dev, /proc, /sys and /run into the
    /// tree.  Where it failed or was killed they were still there, and a restore
    /// stage run again wrote the backup's files into them.
    #[test]
    fn no_copy_into_this_systems_own_folders() {
        let (t, s, l) = restored("load-exec-own-folders", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "")
            .file("/proc/self/mountinfo", with_own_folders());
        let lay = layout_of(&l);
        let m = crate::load::target::prepare(&lay, &opts_of(&["--map", "vda=vdb"]), &s).mapping;
        let done = status::copy_mark_text(&lay, &m, Some("latest"));
        let marks = [
            (status::restore_started_marker(), done.as_str()),
            (status::restore_done_marker(), &done),
            (status::boot_started_marker(), "began"),
        ];
        for (f, text) in &marks {
            t.file(f, *text);
        }
        let text = "something is still mounted at /mnt/bko-target/dev, /mnt/bko-target/proc, /mnt/bko-target/sys, /mnt/bko-target/run, probably this system's own folders, left there by a boot stage that failed or was stopped: the copy would write into them; run --only close, then --only mount, then this again";
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--only", "restore", "--commit"];
        for json in [false, true] {
            let extra: &[&str] = if json { &["--json"] } else { &[] };
            let a = [&a[..], extra].concat();
            let (code, evs, err) = events_with(
                &lay,
                &a,
                &s,
                &[Stage::Restore],
                &|_, _, _, _, _| panic!("nothing runs"),
                &|| false,
            );
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{err}");
            assert_eq!(names(&evs), ["start", "stage", "problems", "end"], "{err}");
            let p = &evs[2].get_arr("problems").unwrap()[0];
            let field = |k: &str| p.get_str(k);
            assert_eq!(field("code"), Some("tree_not_targets"));
            assert_eq!(field("text"), Some(text));
            assert_eq!(field("target"), Some("/mnt/bko-target"));
            assert_eq!(field("path"), Some("/mnt/bko-target/dev"));
            assert!(
                err.ends_with(&format!("bko-holt load: {text}\nbko-holt load: nothing was copied; run --only close, then --only mount, then this again\n")),
                "{err}"
            );
            for (f, text) in &marks {
                assert_eq!(s.read(f).as_deref(), Some(*text), "{f}");
            }
        }
        // Once close and mount have run, it begins.
        t.file("/proc/self/mountinfo", TREE);
        let ran = std::cell::Cell::new(false);
        let (_, _, err) = events_with(&lay, &a, &s, &[Stage::Restore], &|_, _, _, _, _| {
            ran.set(true);
            Err(StepFail::of_text("enough".into()))
        }, &|| false);
        assert!(ran.get() && !err.contains("still mounted"), "{err}");
    }

    /// `--through` after a failed boot stage doesn't copy again, so it isn't
    /// refused.  (Nor are bko-rescue's Go on and Try again: status's `resume`.)
    #[test]
    fn a_complete_copy_goes_on_past_this_systems_folders() {
        let (t, s, l) = restored("load-exec-own-folders-on", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "")
            .file("/proc/self/mountinfo", with_own_folders());
        let lay = layout_of(&l);
        let m = crate::load::target::prepare(&lay, &opts_of(&["--map", "vda=vdb"]), &s).mapping;
        let done = status::copy_mark_text(&lay, &m, Some("latest"));
        t.file(&status::restore_started_marker(), done.as_str())
            .file(&status::restore_done_marker(), done.as_str());
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--through", "restore", "--commit"];
        let (code, evs, err) = events_with(
            &lay,
            &a,
            &s,
            &[Stage::Mount, Stage::Restore],
            &|_, _, _, _, _| panic!("nothing runs"),
            &|| false,
        );
        assert_eq!(code, EXIT_OK, "{err}");
        assert_eq!(names(&evs), ["start", "skip", "skip", "end"], "{err}");
    }

    /// Only what is mounted at the four places, and not by the mount stage.
    #[test]
    fn what_is_mounted_over_the_tree() {
        let t = Tree::new("load-exec-over-tree");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let over = |mounts: &str, own: &[&str]| {
            t.file("/proc/self/mountinfo", mounts);
            let own: Vec<String> = own.iter().map(ToString::to_string).collect();
            let all = over_the_tree("/mnt/bko-target", &own, &s);
            all.join(" ").replace("/mnt/bko-target", "")
        };
        assert_eq!(over(&with_own_folders(), &["/mnt/bko-target"]), "/dev /proc /sys /run");
        assert_eq!(over(TREE, &["/mnt/bko-target"]), "");
        // Ubuntu Core's partitions, and another tree's folders.
        let below = "40 1 8:1 / /mnt/bko-target/run/mnt/data rw - ext4 /dev/vdb5 rw\n41 1 0:6 / /mnt/bko-target2/dev rw - devtmpfs udev rw\n";
        assert_eq!(over(below, &["/mnt/bko-target/run/mnt/data"]), "");
        // The backup's own file system at /run, alone and under this system's.
        let own = format!("{TREE}40 36 8:1 / /mnt/bko-target/run rw - ext4 /dev/vdb5 rw\n");
        let places = ["/mnt/bko-target", "/mnt/bko-target/run"];
        assert_eq!(over(&own, &places), "");
        let bound = format!("{own}54 40 0:26 / /mnt/bko-target/run rw - tmpfs tmpfs rw\n");
        assert_eq!(over(&bound, &places), "/run");
        // The same tree and /run, mounted again over themselves: nothing of this
        // system's is there, until it is bound there once more.
        let anew = format!("{own}70 36 253:19 / /mnt/bko-target rw - btrfs /dev/vdb3 rw\n71 70 8:1 / /mnt/bko-target/run rw - ext4 /dev/vdb5 rw\n");
        assert_eq!(over(&anew, &places), "");
        let bound = format!("{anew}72 71 0:26 / /mnt/bko-target/run rw - tmpfs tmpfs rw\n");
        assert_eq!(over(&bound, &places), "/run");
        // Two boot stages', one on the other.
        let twice = format!("{TREE}50 36 0:6 / /mnt/bko-target/dev rw - devtmpfs udev rw\n60 50 0:6 / /mnt/bko-target/dev rw - devtmpfs udev rw\n");
        assert_eq!(over(&twice, &["/mnt/bko-target"]), "/dev");
        // A tree mounted over all that: a copy doesn't reach them.
        let again = format!("{}70 36 253:19 / /mnt/bko-target rw - btrfs /dev/vdb3 rw\n", with_own_folders());
        assert_eq!(over(&again, &["/mnt/bko-target"]), "");
        // Another kernel has no such list.
        std::fs::remove_file(t.p("/proc/self/mountinfo")).unwrap();
        let all = over_the_tree("/mnt/bko-target", &[], &s);
        assert!(all.is_empty());
    }

    /// The commands the refusal names are those that work: a container is
    /// closed by close too, and one that couldn't be opened again stays open.
    #[test]
    fn the_way_on_past_this_systems_folders() {
        use crate::load::layout::sample;
        let way = |l: &str, lost: bool| {
            let (_t, s) = blank_rescue("load-exec-own-folders-way", 1 << 28);
            let (lay, o) = (layout_of(l), opts_of(&["--map", "vda=vdb"]));
            let p = crate::load::target::prepare(&lay, &o, &s);
            let b = super::super::commands::build(&p.layout, &o, &p.mapping);
            let over = ["/mnt/bko-target/dev", "/mnt/bko-target/run"].map(String::from);
            let (x, way) = over_problem("/mnt/bko-target", &over, &b, lost);
            assert!(x.text.ends_with(&format!("; run {way}")), "{x}");
            way
        };
        let (plain, luks) = (sample::bios_mbr(), sample::luks_keyfile());
        assert_eq!(way(&plain, false), "--only close, then --only mount, then this again");
        assert_eq!(way(&luks, false), "--only close, then --only open, then --only mount, then this again");
        let lost = "umount --recursive /mnt/bko-target/dev /mnt/bko-target/run, then this again";
        assert_eq!(way(&luks, true), lost);
    }

    /// The checks asked again as a stage's turn comes give `problems` too,
    /// inside that stage, which then runs nothing.
    #[test]
    fn problems_at_a_stages_turn() {
        let (t, s, l) = restored("load-exec-ev-turn", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        mkfs_leaves(&t, &lay, &Cmd::new(&["mke2fs", "/dev/vdb1"]));
        let a = ["--map", "vda=vdb", "--only", "mount", "--commit", "--json"];
        anew::all_older(&lay, &opts_of(&a), &s);
        let (code, evs, err) = events_with(
            &lay,
            &a,
            &s,
            &[Stage::Mount],
            &|_, _, _, _, _| panic!("nothing runs"),
            &|| false,
        );
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{err}");
        assert_order(&evs);
        assert_eq!(names(&evs), ["start", "stage", "problems", "end"]);
        let p = &evs[2].get_arr("problems").unwrap()[0];
        assert_eq!(
            (p.get_str("code"), p.get_str("text")),
            (
                Some("other"),
                Some(
                    "what is on /dev/vdb1 is older than this session's partition stage: format makes it anew"
                )
            )
        );
        assert_eq!(
            (evs[2].get_u64("exit"), evs[3].get_u64("exit")),
            (Some(4), Some(4))
        );
        assert!(
            err.ends_with("nothing was mounted; run --only format\n"),
            "{err}"
        );
        assert!(!t.p(&lock_path()).exists());
    }

    /// RT14 (haiku6): Haiku sees a new table's partitions only once
    /// restarted.  A committed partition stage writes the restart mark
    /// (this boot, and what the partitions begin with), and while it names
    /// this boot no later stage of a committed run runs, whatever the
    /// run's shape: a `--through` stops after partition's `stage_done`
    /// (`restart_needed`, `end` with exit 6, nothing of assemble's), and so
    /// do a `--through` that skips partition as done and an `--only
    /// assemble` (bko-rescue's Start again, Try again and Go on run so).
    /// `--only partition` has no later stage and ends 0.  After a restart
    /// (another boot), a dry run, and where no restart is needed, nothing
    /// stops.
    #[test]
    fn haiku_stops_after_partition_for_a_restart() {
        use std::time::{Duration, UNIX_EPOCH};
        let l = corpus_layout("debian13-zfs");
        let d = l.disk("vda").unwrap().clone();
        let (t, s) = blank_rescue("load-exec-restart", d.size_bytes / 512);
        let sig = d.table.as_ref().unwrap().id.clone().unwrap();
        let sig = u32::from_str_radix(sig.trim_start_matches("0x"), 16).unwrap();
        let mut mbr = vec![0u8; 512];
        mbr[440..444].copy_from_slice(&sig.to_le_bytes());
        for (slot, p) in d.parts.iter().enumerate() {
            let (start, n) = (p.start_lba as u32, p.sectors as u32);
            crate::parttable::build::mbr_entry(&mut mbr, slot, 0, 0x83, start, n);
        }
        let ran: RefCell<Vec<String>> = RefCell::new(Vec::new());
        // (sfdisk's table as the reguid test writes it, for partition's
        // read-back; and at Haiku's raw node, for the restart mark's heads.)
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys, _: &mut Events<'_>, _: &At| {
            ran.borrow_mut().push(c.argv.join(" "));
            if c.argv.first().is_some_and(|p| p == "sfdisk") {
                t.file("/dev/vdb", &mbr).file("/dev/disk/vdb/raw", &mbr);
                let raw = std::fs::OpenOptions::new().write(true).open(t.p("/dev/disk/vdb/raw")).unwrap();
                raw.set_len(d.size_bytes).unwrap();
                for p in &d.parts {
                    let b = format!("/sys/block/vdb/vdb{}", p.number);
                    t.file(&format!("{b}/dev"), format!("253:{}\n", 16 + p.number))
                        .file(&format!("{b}/partition"), format!("{}\n", p.number))
                        .file(&format!("{b}/start"), format!("{}\n", p.start_lba))
                        .file(&format!("{b}/size"), format!("{}\n", p.sectors))
                        .dir(&format!("{b}/holders"))
                        .file(&format!("/dev/vdb{}", p.number), "");
                }
            }
            Ok(Vec::new())
        };
        let never = || false;
        let go = |a: &[&str], stages: &[Stage], boot: Option<Result<crate::sys::BootId, String>>| {
            ran.borrow_mut().clear();
            let lines = RefCell::new(Vec::new());
            let mut sink = |l: &str| lines.borrow_mut().push(l.to_string());
            let (code, _, err) = run_core(
                &l,
                &opts_of(a),
                &s,
                stages,
                &step,
                &mut Events::to(&mut sink, &never).booted_at(boot),
            );
            let evs: Vec<Value> = lines
                .into_inner()
                .iter()
                .map(|l| crate::json::parse(l).unwrap())
                .collect();
            (code, evs, err)
        };
        let id = |c: &str| crate::sys::BootId::parse(&c.repeat(32)).unwrap();
        let (id0, id1) = (id("0"), id("1"));
        let b0 = Some(Ok(id0.clone()));
        let b1 = Some(Ok(id1.clone()));
        let restarted = |evs: &[Value], next: &str| {
            let r = &of_kind(evs, "restart_needed");
            assert_eq!(r.len(), 1, "{:?}", names(evs));
            assert_eq!((r[0].get_str("stage"), r[0].get_str("next")), (Some("partition"), Some(next)));
            assert!(r[0].get_str("why").unwrap().contains(&format!("restart it, then run the same load again; it goes on from {next}")));
            let end = evs.last().unwrap();
            assert_eq!((end.get_u64("exit"), end.get_bool("stopped")), (Some(6), Some(false)));
            assert!(!of_kind(evs, "stage").iter().any(|e| e.get_str("stage") == Some(next)), "{:?}", names(evs));
        };
        let through = ["--map", "vda=vdb", "--through", "assemble", "--commit", "--json"];
        let both = [Stage::Partition, Stage::Assemble];
        let (code, evs, err) = go(&through, &both, b0.clone());
        assert_eq!(code, EXIT_RESTART, "{err}");
        assert_order(&evs);
        let n = names(&evs);
        assert_eq!(&n[n.len() - 3..], ["stage_done", "restart_needed", "end"], "{n:?}");
        restarted(&evs, "assemble");
        assert!(!ran.borrow().iter().any(|c| c.starts_with("zpool")), "{:?}", ran.borrow());
        assert!(err.contains("bko-holt load: this system sees the new partitions only once restarted"), "{err}");
        assert!(std::fs::read_to_string(t.p(&format!("{RUN_DIR}/log/load.log"))).unwrap().contains("RESTART: this system sees"));
        // The mark: the layout's, this boot, what vdb's partitions begin with.
        let mark = std::fs::read_to_string(t.p(&status::restart_marker())).unwrap();
        let want = format!("\ntarget vda vdb\nboot_id {}\nheads vdb ", id0.as_str());
        assert!(mark.starts_with("layout ") && mark.contains(&want), "{mark}");
        // The same run again, partition skipped as done: it stops before
        // assemble all the same.
        let (code, evs, _) = go(&through, &both, b0.clone());
        assert_eq!(code, EXIT_RESTART);
        assert!(of_kind(&evs, "skip").iter().any(|e| e.get_str("stage") == Some("partition")), "{:?}", names(&evs));
        restarted(&evs, "assemble");
        // `--only assemble` in the same boot: the same.
        let only_asm = ["--map", "vda=vdb", "--only", "assemble", "--commit", "--json"];
        let (code, evs, _) = go(&only_asm, &[Stage::Assemble], b0.clone());
        assert_eq!(code, EXIT_RESTART);
        restarted(&evs, "assemble");
        assert!(ran.borrow().is_empty(), "{:?}", ran.borrow());
        // After the restart (another boot): assemble runs.
        let (code, evs, err) = go(&only_asm, &[Stage::Assemble], b1.clone());
        assert!(of_kind(&evs, "restart_needed").is_empty(), "{code} {err}");
        assert!(of_kind(&evs, "stage").iter().any(|e| e.get_str("stage") == Some("assemble")), "{:?}", names(&evs));
        // Format after the restart: format.began names this boot as it
        // begins.  (Here format's read-back fails, the stand-in steps
        // making nothing: a format that didn't end leaves the boot alone,
        // no heads, so after another restart its target is no one's.)
        let only_fmt = ["--map", "vda=vdb", "--only", "format", "--commit", "--json"];
        let began = RefCell::new(None::<String>);
        let fmt_step = |c: &Cmd, f: &mut Option<std::fs::File>, x: &Sys, e: &mut Events<'_>, a: &At| {
            began
                .borrow_mut()
                .get_or_insert_with(|| std::fs::read_to_string(t.p(&status::format_began_marker())).unwrap_or_default());
            step(c, f, x, e, a)
        };
        let lines = RefCell::new(Vec::new());
        let mut sink = |l: &str| lines.borrow_mut().push(l.to_string());
        let (code, _, err) = run_core(&l, &opts_of(&only_fmt), &s, &[Stage::Format], &fmt_step, &mut Events::to(&mut sink, &never).booted_at(b1.clone()).clock_boot(Some(UNIX_EPOCH + Duration::from_secs(1_800_000_600))));
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert!(err.contains("format ran, but the disks don't show it done"), "{err}");
        let began = began.into_inner().unwrap();
        // (With the clock's boot beside the identity, for an older
        // bko-holt, which reads only `boot SECS`.)
        assert!(began.starts_with("layout ") && began.ends_with(&format!("\ntarget vda vdb\nboot_id {}\nboot 1800000600\n", id1.as_str())), "{began}");
        assert_eq!(std::fs::read_to_string(t.p(&status::format_began_marker())).unwrap(), began);
        // The partition stage alone: nothing after it to stop before.
        let only = ["--map", "vda=vdb", "--only", "partition", "--erase", "/dev/vdb", "--commit", "--json"];
        let (code, evs, err) = go(&only, &[Stage::Partition], b0.clone());
        assert_eq!(code, EXIT_OK, "{err}");
        assert!(of_kind(&evs, "restart_needed").is_empty());
        let refused = |evs: &[Value], stage: &str| {
            let f = &of_kind(evs, "failed");
            assert_eq!(f.len(), 1, "{:?}", names(evs));
            assert_eq!((f[0].get_str("code"), f[0].get_str("stage")), (Some("commit_refused"), Some(stage)));
            assert!(of_kind(evs, "restart_needed").is_empty());
            assert!(!of_kind(evs, "stage").iter().any(|e| e.get_str("stage") == Some(stage)), "{:?}", names(evs));
        };
        // An older bko-holt's restart mark, its boot by the clock (`boot
        // SECS`): no boot tells whether a restart came since, in this boot
        // or another, so assemble writes nothing (fail safe), and the
        // partition stage, which writes the mark anew, still runs.
        let marked = std::fs::read_to_string(t.p(&status::restart_marker())).unwrap();
        let old = marked.replace(&format!("boot_id {}", id0.as_str()), "boot 1800000000");
        assert!(old.contains("\nboot 1800000000\n"), "{old}");
        t.file(&status::restart_marker(), old.as_str());
        for b in [&b0, &b1] {
            ran.borrow_mut().clear();
            let (code, evs, err) = go(&only_asm, &[Stage::Assemble], b.clone());
            assert_eq!(code, EXIT_FAILED, "{err}");
            refused(&evs, "assemble");
            assert!(err.contains("names no boot this bko-holt can tell") && err.contains("run the partition stage again"), "{err}");
            assert!(ran.borrow().is_empty(), "{:?}", ran.borrow());
        }
        let (code, _, err) = go(&only, &[Stage::Partition], b1.clone());
        assert_eq!(code, EXIT_OK, "{err}");
        assert!(std::fs::read_to_string(t.p(&status::restart_marker())).unwrap().contains(&format!("\nboot_id {}\n", id1.as_str())));
        let (code, evs, _) = go(&only_asm, &[Stage::Assemble], b1.clone());
        assert_eq!(code, EXIT_RESTART);
        restarted(&evs, "assemble");
        // A boot whose identity can't be had: no committed stage from
        // partition on writes anything, a dry run as before.
        let unknown = Some(Err("no rootfs".to_string()));
        for (a, st, name) in [(&only[..], Stage::Partition, "partition"), (&only_asm[..], Stage::Assemble, "assemble")] {
            ran.borrow_mut().clear();
            let (code, evs, err) = go(a, &[st], unknown.clone());
            assert_eq!(code, EXIT_FAILED, "{err}");
            refused(&evs, name);
            assert!(err.contains("this system's boots can't be told apart (no rootfs)"), "{err}");
            assert!(ran.borrow().is_empty(), "{:?}", ran.borrow());
        }
        let dry_only = ["--map", "vda=vdb", "--only", "assemble", "--json"];
        let (code, evs, err) = go(&dry_only, &[Stage::Assemble], unknown.clone());
        assert_eq!(code, EXIT_OK, "{err}");
        assert!(of_kind(&evs, "failed").is_empty());
        // A dry run writes nothing: nothing to restart for.
        let dry = ["--map", "vda=vdb", "--through", "assemble", "--erase", "/dev/vdb", "--json"];
        let (code, evs, err) = go(&dry, &both, b0.clone());
        assert_eq!(code, EXIT_OK, "{err}");
        assert!(of_kind(&evs, "restart_needed").is_empty());
        assert!(of_kind(&evs, "stage").iter().any(|e| e.get_str("stage") == Some("assemble")));
        // Linux and the BSDs (no restart needed): assemble runs after
        // partition, as before.
        let again = ["--map", "vda=vdb", "--through", "assemble", "--erase", "/dev/vdb", "--commit", "--json"];
        let (_, evs, _) = go(&again, &both, None);
        assert!(of_kind(&evs, "restart_needed").is_empty());
        assert!(of_kind(&evs, "stage").iter().any(|e| e.get_str("stage") == Some("assemble")), "{:?}", names(&evs));
        assert_eq!(restart_boot().is_some(), cfg!(target_os = "haiku"));
    }

    /// A stop asked for while a step runs: that step ends, then stopping,
    /// and end with stopped, exit 5; no later step, no `stage_done`, no
    /// complete mark.
    #[test]
    fn a_stop_ends_between_commands() {
        let (t, s, l) = restored("load-exec-ev-stop", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "restore",
            "--commit",
            "--json",
        ];
        let asked = Cell::new(false);
        let ran = Cell::new(0);
        let stop = || asked.get();
        let (code, evs, err) = events_with(
            &lay,
            &a,
            &s,
            &[Stage::Restore],
            &|_, _, _, _, _| {
                ran.set(ran.get() + 1);
                asked.set(true);
                Ok(Vec::new())
            },
            &stop,
        );
        assert!(
            plan::check(&lay, &opts_of(&a), &s)
                .built
                .stage(Stage::Restore)
                .len()
                > 1
        );
        assert_eq!(code, EXIT_STOPPED, "{err}");
        assert_order(&evs);
        assert_eq!(ran.get(), 1);
        let n = names(&evs);
        assert_eq!(
            &n[n.len() - 4..],
            ["cmd", "cmd_done", "stopping", "end"],
            "{n:?}"
        );
        assert_eq!(of_kind(&evs, "cmd").len(), 1);
        assert!(of_kind(&evs, "stage_done").is_empty() && of_kind(&evs, "failed").is_empty());
        let end = evs.last().unwrap();
        assert_eq!(
            (end.get_u64("exit"), end.get_bool("stopped")),
            (Some(5), Some(true))
        );
        assert_eq!(
            of_kind(&evs, "stopping")[0].get_str("signal"),
            Some("SIGTERM")
        );
        assert!(err.contains("stopped on request"), "{err}");
        assert!(!t.p(&status::restore_done_marker()).exists());
        assert!(t.p(&status::restore_started_marker()).exists());
        assert!(!t.p(&lock_path()).exists());
        let log = std::fs::read_to_string(t.p(&format!("{RUN_DIR}/log/load.log"))).unwrap();
        assert!(log.contains("STOPPED: on request"), "{log}");
        // Asked for before the first: nothing runs.
        asked.set(true);
        ran.set(0);
        let (code, evs, _) = events_with(
            &lay,
            &a,
            &s,
            &[Stage::Restore],
            &|_, _, _, _, _| panic!("nothing runs"),
            &stop,
        );
        assert_eq!(code, EXIT_STOPPED);
        assert_eq!(names(&evs), ["start", "stopping", "end"]);
    }

    /// A fake archiver at T's /fake-rustic: rustic-bko's status lines on
    /// its standard output among its text, a `[WARN] restore` line in
    /// colour on its standard error; then it ends, or with WAIT waits up to
    /// 30 s for SIGINT, which it takes as rustic-bko does (exit 130).
    fn fake_archiver(t: &Tree, wait: bool) -> String {
        let status = |i: u32| {
            format!(
                "{{\"message_type\":\"status\",\"seconds_elapsed\":{i},\"total_bytes\":300,\"bytes_done\":{},\"error_count\":0}}",
                i * 100
            )
        };
        let mut sh = String::from(
            "#!/bin/sh\ntrap 'echo interrupted >&2; exit 130' INT\necho 'Files:  3 to restore'\n",
        );
        for i in 1..=3 {
            sh += &format!("echo '{}'\n", status(i));
        }
        sh += "printf '\\033[33m[WARN]\\033[0m restore etc/x: setting extended attributes failed: nope\\n' >&2\necho 'restore done.'\n";
        sh += if wait {
            "i=0\nwhile [ $i -lt 300 ]; do sleep 0.1; i=$((i+1)); done\nexit 7\n"
        } else {
            "exit 0\n"
        };
        t.file("/fake-rustic", sh);
        crate::testutil::executable(t.p("/fake-rustic"));
        t.p("/fake-rustic").to_string_lossy().into_owned()
    }

    /// `run_cmd_json` of C with T's log, its events, STOP: the result, the
    /// events, the log.
    fn stream(
        t: &Tree,
        c: &Cmd,
        stop: &dyn Fn(&[Value]) -> bool,
    ) -> (Result<Vec<String>, StepFail>, Vec<Value>, String) {
        let path = t.p("/stream.log");
        let _ = std::fs::remove_file(&path);
        let mut log = Some(std::fs::File::create(&path).unwrap());
        let seen = RefCell::new(Vec::new());
        let r = {
            let mut sink = |l: &str| seen.borrow_mut().push(crate::json::parse(l).unwrap());
            let asked = || stop(&seen.borrow());
            let mut ev = Events::to(&mut sink, &asked);
            run_cmd_json(
                c,
                &mut log,
                &Sys::host(),
                &mut ev,
                &At {
                    stage: Stage::Restore,
                    n: 3,
                    part: Some((1, 2)),
                },
            )
        };
        drop(log);
        (
            r,
            seen.into_inner(),
            std::fs::read_to_string(&path).unwrap(),
        )
    }

    /// The archiver's status lines become progress (the first at once, the
    /// last always; part and parts the step's), its [WARN] lines warnings
    /// with their item, colour stripped; the log has its text and the last
    /// status line only.  The same inside an sh -c wrapper.
    #[test]
    fn the_archivers_progress_and_warnings() {
        let t = Tree::new("load-exec-ev-arch");
        let fake = fake_archiver(&t, false);
        for c in [
            Cmd::new(&[fake.as_str()]).archiver(),
            Cmd::new(&["sh", "-c", &format!("{fake}; echo after $? >&2")]).archiver(),
        ] {
            let (r, evs, log) = stream(&t, &c, &|_| false);
            assert_eq!(r, Ok(Vec::new()), "{log}");
            let prog = of_kind(&evs, "progress");
            assert!(prog.len() >= 2 && prog.len() <= 3, "{evs:?}");
            assert_eq!(prog[0].get_u64("bytes"), Some(100));
            let last = prog.last().unwrap();
            assert_eq!(
                (
                    last.get_u64("bytes"),
                    last.get_u64("total_bytes"),
                    last.get_u64("secs")
                ),
                (Some(300), Some(300), Some(3))
            );
            assert!(prog.iter().all(|p| p.get_str("stage") == Some("restore")
                && p.get_u64("n") == Some(3)
                && p.get_u64("part") == Some(1)
                && p.get_u64("parts") == Some(2)));
            let w = of_kind(&evs, "warning");
            assert_eq!(w.len(), 1);
            assert_eq!(
                w[0].get_str("text"),
                Some("restore etc/x: setting extended attributes failed: nope")
            );
            assert_eq!(
                (w[0].get_str("item"), w[0].get_str("source")),
                (Some("etc/x"), Some("archiver"))
            );
            assert!(
                prog.iter()
                    .all(|p| p.get_u64("errors").is_some_and(|e| e <= 1))
            );
            assert!(
                log.contains("Files:  3 to restore\n") && log.contains("restore done.\n"),
                "{log}"
            );
            assert!(
                log.contains("\"bytes_done\":300")
                    && !log.contains("\"bytes_done\":100")
                    && !log.contains("\"bytes_done\":200"),
                "{log}"
            );
            assert!(log.contains("[WARN]"), "{log}");
        }
        // A step that isn't the archiver's: its JSON lines are its output.
        let (r, evs, log) = stream(&t, &Cmd::new(&[fake.as_str()]), &|_| false);
        assert_eq!(r, Ok(Vec::new()));
        assert!(evs.is_empty(), "{evs:?}");
        assert!(log.contains("\"bytes_done\":100"), "{log}");
    }

    /// A stop while the archiver runs: SIGINT to its process group, inside
    /// an sh -c wrapper too; the step is stopped, whatever its exit.
    #[test]
    fn a_stop_interrupts_the_archiver() {
        let t = Tree::new("load-exec-ev-sigint");
        let fake = fake_archiver(&t, true);
        // Asked for once the last status has come through.
        let asked = |evs: &[Value]| {
            evs.iter()
                .any(|e| e.get_str("event") == Some("progress") && e.get_u64("bytes") == Some(300))
        };
        for c in [
            Cmd::new(&[fake.as_str()]).archiver(),
            Cmd::new(&["sh", "-c", &format!("{fake}; echo after $? >&2")]).archiver(),
        ] {
            let t0 = Instant::now();
            let (r, evs, log) = stream(&t, &c, &asked);
            let f = r.unwrap_err();
            assert!(f.stopped, "{f:?}");
            assert!(t0.elapsed() < Duration::from_secs(20), "{:?}", t0.elapsed());
            assert!(
                f.facts.status == Some(130) || f.facts.signal == Some(crate::sys::SIGINT),
                "{f:?}: {log}"
            );
            assert_eq!(of_kind(&evs, "stopping").len(), 1);
            assert!(
                log.contains("STOPPING: SIGINT to the archiver's process group"),
                "{log}"
            );
            assert!(log.contains("interrupted"), "{log}");
        }
        // A step that isn't the archiver's runs on to its end.
        let (r, evs, _) = stream(
            &t,
            &Cmd::new(&["sh", "-c", "sleep 0.3; echo done"]),
            &|_| true,
        );
        assert_eq!(r, Ok(Vec::new()));
        assert_eq!(names(&evs), ["stopping"]);
    }

    /// Under --json a step's output is read as it comes: a child that
    /// fills both pipes, and reads its input only after, runs to its end,
    /// all of it logged (in text mode too, its input written beside the
    /// reading); with no input given, standard input is /dev/null; a
    /// failure is worded as `run_cmd` words it, given input or not.
    #[test]
    fn streamed_children() {
        let t = Tree::new("load-exec-ev-pipes");
        let both = "i=0; while [ $i -lt 3000 ]; do echo oooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooo; echo eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee >&2; i=$((i+1)); done; wc -c";
        let input = "x".repeat(300_000);
        let (r, _, log) = stream(
            &t,
            &Cmd::new(&["sh", "-c", both]).input(input.clone()),
            &|_| false,
        );
        assert_eq!(r, Ok(Vec::new()));
        assert_eq!(log.matches("oooo\n").count(), 3000);
        assert_eq!(log.matches("eeee\n").count(), 3000);
        assert!(
            log.lines().any(|l| l.trim() == "300000"),
            "{}",
            &log[log.len().saturating_sub(300)..]
        );
        // Text mode the same.
        let path = t.p("/text.log");
        let mut text_log = Some(std::fs::File::create(&path).unwrap());
        assert_eq!(
            run_cmd(
                &Cmd::new(&["sh", "-c", both]).input(input.clone()),
                &mut text_log,
                &Sys::host()
            ),
            Ok(Vec::new())
        );
        drop(text_log);
        let log = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            (log.matches("oooo\n").count(), log.matches("eeee\n").count()),
            (3000, 3000)
        );
        assert!(
            log.lines().any(|l| l.trim() == "300000"),
            "{}",
            &log[log.len().saturating_sub(300)..]
        );
        // One that fails without reading its input: its exit and its
        // stderr, in both modes, not the write's broken pipe; one that
        // succeeds without reading it all: the write.
        let c =
            Cmd::new(&["sh", "-c", "echo 'bad partition line' >&2; exit 4"]).input(input.clone());
        let e = run_cmd(&c, &mut None, &Sys::host()).unwrap_err();
        assert_eq!(e, "sh failed (exit status: 4):\n    bad partition line");
        let (r, _, _) = stream(&t, &c, &|_| false);
        let f = r.unwrap_err();
        assert_eq!((f.text, f.facts.status), (e, Some(4)));
        let c = Cmd::new(&["sh", "-c", "exit 0"]).input(input);
        let e = run_cmd(&c, &mut None, &Sys::host()).unwrap_err();
        assert!(e.starts_with("sh: writing its input: "), "{e}");
        assert_eq!(stream(&t, &c, &|_| false).0.unwrap_err().text, e);
        let (r, _, log) = stream(
            &t,
            &Cmd::new(&["sh", "-c", "if read x; then echo got; else echo eof; fi"]),
            &|_| false,
        );
        assert_eq!(r, Ok(Vec::new()));
        assert!(log.contains("\neof\n"), "{log}");
        let c = Cmd::new(&["sh", "-c", "echo a >&2; echo 'b: warning: w' >&2; exit 4"]);
        let (r, _, _) = stream(&t, &c, &|_| false);
        let f = r.unwrap_err();
        assert_eq!(Err(f.text.clone()), run_cmd(&c, &mut None, &Sys::host()));
        assert_eq!(
            (f.facts.status, f.facts.signal, f.facts.tail.clone()),
            (
                Some(4),
                None,
                vec!["a".to_string(), "b: warning: w".to_string()]
            )
        );
        assert!(!f.stopped);
        let (r, _, _) = stream(
            &t,
            &Cmd::new(&["sh", "-c", "echo 'b: warning: w' >&2"]).warns(),
            &|_| false,
        );
        assert_eq!(r, Ok(vec!["b: warning: w".to_string()]));
        let (r, _, _) = stream(&t, &Cmd::new(&["/nonexistent/program"]), &|_| false);
        assert!(r.unwrap_err().text.starts_with("/nonexistent/program: "));
    }

    /// C run in both modes: its result, the log and the events (text
    /// mode's: none).
    fn both_modes(t: &Tree, c: &Cmd) -> [(Result<Vec<String>, String>, String, Vec<Value>); 2] {
        let path = t.p("/both.log");
        let mut log = Some(std::fs::File::create(&path).unwrap());
        let text = run_cmd(c, &mut log, &Sys::host());
        drop(log);
        let text_log = std::fs::read_to_string(&path).unwrap();
        let (r, evs, log) = stream(t, c, &|_| false);
        [(text, text_log, Vec::new()), (r.map_err(|f| f.text), log, evs)]
    }

    /// A-MAJ-32, R-5: a program a step leaves running, with the step's
    /// output pipes open, doesn't hold the restore.  What the step wrote is
    /// all there, an unfinished line too, and its failure is its own.
    #[test]
    fn a_program_left_running_does_not_hold_the_run() {
        let t = Tree::new("load-exec-daemon");
        let ok = Cmd::new(&["sh", "-c", "sleep 40 & echo out; echo err >&2; printf 'last words'"]);
        let bad = Cmd::new(&["sh", "-c", "sleep 40 & echo why >&2; exit 3"]);
        let t0 = Instant::now();
        for (r, log, _) in both_modes(&t, &ok) {
            assert_eq!(r, Ok(Vec::new()));
            assert!(log.contains("\nout\nlast words\nerr\n"), "{log}");
        }
        for (r, _, _) in both_modes(&t, &bad) {
            assert_eq!(r, Err("sh failed (exit status: 3):\n    why".to_string()));
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "{:?}", t0.elapsed());
    }

    /// And such a program goes on: its next write doesn't end it.
    #[test]
    fn a_program_left_running_can_write_on() {
        let t = Tree::new("load-exec-daemon-writes");
        for mode in 0..2 {
            let mark = t.p(&format!("/alive{mode}"));
            let script = format!("(sleep 5; echo late; : > {}) & exit 0", mark.display());
            let c = Cmd::new(&["sh", "-c", &script]);
            if mode == 0 {
                assert_eq!(run_cmd(&c, &mut None, &Sys::host()), Ok(Vec::new()));
            } else {
                assert_eq!(stream(&t, &c, &|_| false).0, Ok(Vec::new()));
            }
            assert!(!mark.exists());
            let t0 = Instant::now();
            while !mark.exists() && t0.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(mark.exists());
        }
    }

    /// An archiver told to stop, whose shell the same SIGINT ended, is
    /// waited for while it cleans up, however silent.
    #[test]
    fn a_stopped_archiver_is_waited_for() {
        let t = Tree::new("load-exec-stop-slow");
        let (fake, mark) = (t.p("/slow-archiver"), t.p("/cleaned-up"));
        std::fs::write(
            &fake,
            format!(
                "trap 'sleep 5; : > {}; exit 130' INT\necho up >&2\nwhile :; do sleep 0.1; done\n",
                mark.display()
            ),
        )
        .unwrap();
        let c = Cmd::new(&["sh", "-c", &format!("sh {}; echo after $?", fake.display())]).archiver();
        let t0 = Instant::now();
        let (r, _, log) = stream(&t, &c, &|_| t0.elapsed() > Duration::from_secs(1));
        assert!(r.unwrap_err().stopped, "{log}");
        assert!(mark.exists(), "{log}");
    }

    /// But not a program outside its process group that holds its pipes: one
    /// the archiver left running (`ssh`'s master) doesn't hold the stop.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_stop_is_not_held_by_a_program_left_running() {
        let t = Tree::new("load-exec-stop-daemon");
        let c = Cmd::new(&["sh", "-c", "setsid sleep 40 & while :; do sleep 0.1; done"]).archiver();
        let t0 = Instant::now();
        let (r, _, log) = stream(&t, &c, &|_| t0.elapsed() > Duration::from_secs(1));
        assert!(r.unwrap_err().stopped, "{log}");
        assert!(t0.elapsed() < Duration::from_secs(30), "{:?}", t0.elapsed());
    }

    /// R-5: a step long without output (`SILENT`, here 3 s) is said to be
    /// running, and left to run; one that writes isn't spoken of.
    #[test]
    fn a_silent_step_is_said_to_run() {
        let t = Tree::new("load-exec-silent");
        let c = Cmd::new(&["sh", "-c", "sleep 7; echo done"]).why("the big copy");
        for (r, log, evs) in both_modes(&t, &c) {
            assert_eq!(r, Ok(Vec::new()));
            assert!(
                log.contains("still running (a copy, a mkfs or a dd can be silent for hours): the big copy\n")
                    && log.contains("\ndone\n"),
                "{log}"
            );
            assert!(evs.iter().all(|e| e.get_str("event") == Some("silent")
                && e.get_str("stage") == Some("restore")
                && e.get_u64("n") == Some(3)
                && e.get_u64("secs") >= Some(3)));
        }
        let (_, evs, _) = stream(&t, &c, &|_| false);
        assert!(!evs.is_empty());
        let c = Cmd::new(&["sh", "-c", "i=0; while [ $i -lt 20 ]; do sleep 0.2; echo $i; i=$((i+1)); done"]);
        for (r, log, evs) in both_modes(&t, &c) {
            assert_eq!(r, Ok(Vec::new()));
            assert!(!log.contains("still running") && evs.is_empty(), "{log}");
        }
    }

    /// And without the password of the repository's address, a URL or not.
    #[test]
    fn a_silent_step_hides_the_repositorys_password() {
        let repo = "rest:me:pa ss@nas/r";
        let mut c = Cmd::new(&["rustic-bko", "--repository", repo, "restore"]);
        c.repo = Some(repo.into());
        let text = silent_text(&c, 300);
        assert!(text.ends_with(": rustic-bko --repository rest:me:REDACTED@nas/r restore"), "{text}");
    }

    /// Under --json a private write's text never reaches the log: its size
    /// and SHA-256 do.  Text mode logs it, as ever.
    #[test]
    fn a_private_write_is_logged_by_its_hash() {
        let t = Tree::new("load-exec-ev-private");
        let f = t
            .p("/etc/lilo.conf.bko-holt")
            .to_string_lossy()
            .into_owned();
        let c = Cmd::write_file(&f, "password=secret\n".to_string()).private();
        let (r, _, log) = stream(&t, &c, &|_| false);
        assert_eq!(r, Ok(Vec::new()));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "password=secret\n");
        assert!(!log.contains("secret"), "{log}");
        assert!(
            log.contains(&format!(
                "# (16 bytes, sha256 {}, private: not shown)",
                crate::bytes::sha256_hex(b"password=secret\n")
            )),
            "{log}"
        );
        let path = t.p("/text.log");
        let mut text_log = Some(std::fs::File::create(&path).unwrap());
        assert_eq!(run_cmd(&c, &mut text_log, &Sys::host()), Ok(Vec::new()));
        drop(text_log);
        // Text mode logs the text, but never a password (RustAudit1 HD1-01).
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("password=<password>\n") && !text.contains("secret"),
            "{text}"
        );
    }

    /// The archiver's words as text mode's failure and warning lines quote
    /// them: every repository URL's password `REDACTED`, in the tail and in
    /// the `Message:` cause above it alike (ext-audit 006).
    #[test]
    fn text_mode_failures_redact_url_passwords() {
        let s = Sys::host();
        let err = "Message:\nNo repository config file found for rest:https://zelda:s3cret@nas/r.\n\nerror: at rest:https://zelda:s3cret@nas/r/config\nline a\nline b\nwarning: sftp://u:hunter2@h/r is slow\n";
        let script = format!("printf '%s' '{err}' >&2; exit 1");
        let e = run_cmd(&Cmd::new(&["sh", "-c", &script]).archiver(), &mut None, &s).unwrap_err();
        assert!(!e.contains("s3cret") && !e.contains("hunter2"), "{e}");
        assert!(
            e.starts_with("sh failed (exit status: 1): No repository config file found for rest:https://zelda:REDACTED@nas/r.\n")
                && e.contains("\n    error: at rest:https://zelda:REDACTED@nas/r/config\n")
                && e.ends_with("\n    warning: sftp://u:REDACTED@h/r is slow"),
            "{e}"
        );
        let ok = format!("printf '%s' '{err}' >&2");
        let w = run_cmd(&Cmd::new(&["sh", "-c", &ok]).warns(), &mut None, &s).unwrap();
        assert_eq!(w, vec!["warning: sftp://u:REDACTED@h/r is slow".to_string()]);
    }

    /// --repo-file (crate::repofile): the archiver has the address in its
    /// environment, not in its arguments; the login's password, in any
    /// form, is in no log, failure, event or warning, in text mode and
    /// under --json; a file that can't be used stops the step unrun.
    #[test]
    fn a_repo_files_address_reaches_the_archiver_alone() {
        use crate::repofile::tests::{ADDRESS, PASSWORD, file};
        let d = crate::testutil::TempDir::new("load-exec-repofile");
        let at = file(&d, "url", &format!("{ADDRESS}\n"), 0o600);
        let got = d.path().join("got");
        let script = format!(
            "printf '%s|%s' \"$RUSTIC_REPOSITORY\" \"$*\" > '{}'\nfor p in {}; do echo \"opened as $p\"; echo \"[WARN] at $p\" >&2; echo \"error: login $p\" >&2; done\nexit 1",
            got.display(),
            PASSWORD.join(" "),
        );
        let mut c = Cmd::new(&["sh", "-c", script.as_str(), "sh", "restore"]).archiver();
        c.env = vec![(crate::repofile::ENV.to_string(), at.clone())];
        let clean = |text: &str| {
            assert!(!PASSWORD.iter().any(|p| text.contains(p)), "{text}");
            assert!(text.contains("login REDACTED"), "{text}");
        };
        let ran = || {
            let g = std::fs::read_to_string(&got).unwrap();
            std::fs::remove_file(&got).unwrap();
            assert_eq!(g, format!("{ADDRESS}|restore"));
        };
        // The script here says the password, and is itself logged: only
        // what it wrote is looked at.
        let log_path = d.path().join("text.log");
        let mut log = Some(std::fs::File::create(&log_path).unwrap());
        let e = run_cmd(&c, &mut log, &Sys::host()).unwrap_err();
        ran();
        clean(&e);
        let logged = std::fs::read_to_string(&log_path).unwrap();
        let wrote = logged.split_once("exit 1' sh restore\n").expect(&logged).1;
        clean(wrote);
        assert!(wrote.contains("opened as REDACTED"), "{wrote}");
        let t = Tree::new("load-exec-repofile-ev");
        let (r, evs, log) = stream(&t, &c, &|_| false);
        ran();
        clean(&r.unwrap_err().text);
        let wrote = log.split_once("exit 1' sh restore\n").expect(&log).1;
        clean(wrote);
        assert!(wrote.contains("opened as REDACTED"), "{wrote}");
        let warned = of_kind(&evs, "warning");
        assert_eq!(warned.len(), 3, "{evs:?}");
        for w in warned {
            assert_eq!(w.get_str("text"), Some("at REDACTED"));
        }
        std::fs::remove_file(&at).unwrap();
        let e = run_cmd(&c, &mut None, &Sys::host()).unwrap_err();
        assert_eq!(e, format!("--repo-file {at}: it isn't there"));
        assert!(stream(&t, &c, &|_| false).0.is_err() && !got.exists());
    }

    // ---- the repository's secrets after boot (load/reposecrets.rs) --------

    /// `restored`'s machine and what its boot stage needs.
    fn bootable(name: &str) -> (Tree, Sys, Layout) {
        let (t, s, l) = restored(name, "/usr/sbin/rustic-bko");
        for p in ["rustic-bko", "grub-install", "update-grub", "update-initramfs"] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        (t, s, layout_of(&l))
    }

    /// Boot, then a stage whose steps run the archiver, as the snapshots' stage will be
    /// (restore stands for it).  RUN runs those in the place of the archiver.  The
    /// password is 2 bytes, the sftp key 3.
    #[cfg(target_os = "linux")]
    fn boot_then_archiver(t: &Tree, s: &Sys, lay: &Layout, run: Step<'_>) -> (u8, Vec<Value>, String) {
        let a = [
            "--map", "vda=vdb", "--only", "boot", "--commit", "--json",
            "--repo", "sftp://bko@nas.local/srv/r", "--password-file", "/k/pw", "--ssh-key", "/k/key",
            "--wipe-secret", "/k/pw", "--wipe-secret", "/k/key",
        ];
        for (f, text) in [("/k/pw", "pw"), ("/k/key", "key")] {
            use std::os::unix::fs::PermissionsExt;
            t.file(f, text);
            std::fs::set_permissions(t.p(f), std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let is_wiped = || !t.p("/k/pw").exists() && !t.p("/k/key").exists();
        // The archiver's steps to come.
        let steps = plan::check(lay, &opts_of(&a), s).built.stage(Stage::Restore).to_vec();
        let left = Cell::new(steps.iter().filter(|c| c.archiver).count());
        assert!(left.get() > 0);
        let never = || false;
        events_with(lay, &a, s, &[Stage::Boot, Stage::Restore], &|c, log, sys, ev, at| {
            // Kept from the wipe to the archiver's last step.
            assert_eq!(ev.secrets.is_some(), left.get() > 0 && is_wiped(), "{c:?}");
            if !c.archiver {
                return Ok(Vec::new());
            }
            assert!(is_wiped() && at.stage == Stage::Restore, "{c:?}");
            left.set(left.get() - 1);
            run(c, log, sys, ev, at)
        }, &never)
    }

    /// The archiver's steps after boot's wipe get the password and the key from memory,
    /// in text mode and under --json; what they say names the wiped files.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_archiver_after_boot_gets_its_secrets_from_memory() {
        let (t, s, lay) = bootable("load-exec-secrets");
        let out = t.p("/got").display().to_string();
        let script = "{ cat \"$2\"; stat -L -c ' %a ' \"$2\"; cat \"$OPENDAL_KEY\"; stat -L -c ' %a' \"$OPENDAL_KEY\"; ls -l /proc/self/fd | grep -c bko-repo-secret; } > \"$3\"; echo \"[WARN] at $2 and $OPENDAL_KEY\" >&2";
        for text in [false, true] {
            crate::load::reposecrets::tests::zeroed();
            let ran = Cell::new(0);
            let (code, evs, err) = boot_then_archiver(&t, &s, &lay, &|c, log, sys, ev, at| {
                let mut fake = Cmd::new(&["sh", "-c", script, "sh", "--password-file", "/k/pw", &out]).archiver();
                fake.password_at = Some(5);
                fake.env.clone_from(&c.env);
                let step: Step<'_> = if text { &run_text } else { &run_cmd_json };
                let r = step(&fake, log, sys, ev, at);
                assert_eq!(std::fs::read_to_string(&out).unwrap(), "pw 600 \nkey 600\n0\n");
                ran.set(ran.get() + 1);
                r
            });
            assert_eq!(code, EXIT_OK, "{err}{evs:?}");
            assert!(ran.get() > 0);
            assert_eq!(crate::load::reposecrets::tests::zeroed(), [2, 3]);
            let log = std::fs::read_to_string(t.p(&format!("{RUN_DIR}/log/load.log"))).unwrap();
            assert!(log.contains("[WARN] at /k/pw (kept in memory) and /k/key (kept in memory)\n"), "{log}");
            assert!(!log.contains(&format!("/proc/{}/fd/", std::process::id())), "{log}");
            std::fs::remove_file(t.p(&format!("{RUN_DIR}/log/load.log"))).unwrap();
        }
    }

    /// They are zeroed when such a step fails, and when load panics in one.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_kept_secrets_are_zeroed_however_load_ends() {
        use crate::load::reposecrets::tests::zeroed;
        let (t, s, lay) = bootable("load-exec-secrets-end");
        zeroed();
        let fails = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys, _: &mut Events<'_>, _: &At| {
            assert_eq!(zeroed(), [0; 0]);
            Err(StepFail::of_text("no".into()))
        };
        let (code, evs, err) = boot_then_archiver(&t, &s, &lay, &fails);
        assert_eq!((code, zeroed()), (EXIT_FAILED, vec![2, 3]), "{err}{evs:?}");
        let panics = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys, _: &mut Events<'_>, _: &At| panic!("a test's");
        let run = || boot_then_archiver(&t, &s, &lay, &panics);
        assert_eq!(crate::load::caught(run).unwrap_err(), "a test's");
        assert_eq!(zeroed(), [2, 3]);
    }

    /// One that can't be read as the wipe comes is a warning: boot goes on, and nothing is
    /// kept.
    #[test]
    fn a_secret_that_cannot_be_kept_is_a_warning() {
        let (t, s, lay) = bootable("load-exec-secrets-gone");
        let a = [
            "--map", "vda=vdb", "--only", "boot", "--commit", "--json",
            "--repo", "/srv/r", "--password-file", "/k/pw", "--wipe-secret", "/k/pw",
        ];
        // (Asked for a stop first when the plan has been checked.)
        let gone = || {
            let _ = std::fs::remove_file(t.p("/k/pw"));
            false
        };
        let ran = Cell::new(false);
        let (code, evs, err) = events_with(&lay, &a, &s, &[Stage::Boot, Stage::Restore], &|c, _, _, ev, _| {
            assert!(ev.secrets.is_none());
            ran.set(ran.get() || c.archiver);
            Ok(Vec::new())
        }, &gone);
        assert_eq!(code, EXIT_OK, "{err}{evs:?}");
        assert!(ran.get());
        let warned = of_kind(&evs, "warning");
        assert_eq!(warned.len(), 1, "{evs:?}");
        let text = warned[0].get_str("text").unwrap();
        assert!(
            text.starts_with("warning: /k/pw: No such file")
                && text.ends_with("; without it the archiver can't open the repository after this stage"),
            "{text}"
        );
        assert!(err.contains(text), "{err}");
        assert_eq!(of_kind(&evs, "keys_done").len(), 1);
    }

    /// Nothing is read where no later step runs the archiver: a restore, then boot.
    #[test]
    fn no_secret_is_kept_without_a_later_archiver() {
        let (_t, s, l) = restored("load-exec-secrets-none", "/usr/sbin/rustic-bko");
        let lay = layout_of(&l);
        let o = opts_of(&["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--through", "close"]);
        let b = plan::check(&lay, &o, &s).built;
        let n = b.stage(Stage::Restore).iter().rposition(|c| c.archiver).unwrap();
        let all = Stage::WRITING;
        assert!(archiver_ahead(&b, &all, Stage::Mount, 0));
        assert!(archiver_ahead(&b, &all, Stage::Restore, n));
        assert!(!archiver_ahead(&b, &all, Stage::Restore, n + 1));
        assert!(!archiver_ahead(&b, &all, Stage::Boot, 0));
        assert!(archiver_ahead(&b, &[Stage::Boot, Stage::Restore], Stage::Boot, 0));
    }

    /// Under --json the `failed` event's text and tail and a `warning`
    /// event's text hold no repository URL's password, redacted before the
    /// warning's 4096-byte cut, which here falls inside the password (the
    /// cut text, `https://u:s3c`, has no `@` for a redaction after it).
    #[test]
    fn json_failures_and_warnings_redact_url_passwords() {
        let t = Tree::new("load-exec-ev-urlpw");
        let head = "restore etc/x: ";
        let pad = "y".repeat(4096 - head.len() - " https://u:s3c".len());
        let warn = format!("{head}{pad} https://u:s3cret@nas/r");
        assert!(jsonout::clipped(&warn, 4096).ends_with("https://u:s3c"));
        let script = format!(
            "echo '[WARN] {warn}' >&2; echo 'error: rest:https://zelda:s3cret@nas/r: 401' >&2; exit 1"
        );
        let (r, evs, _) = stream(&t, &Cmd::new(&["sh", "-c", &script]).archiver(), &|_| false);
        let f = r.unwrap_err();
        assert!(!f.text.contains("s3c") && f.text.contains("zelda:REDACTED@nas"), "{}", f.text);
        assert!(f.facts.tail.iter().all(|l| !l.contains("s3c")), "{:?}", f.facts.tail);
        assert_eq!(f.facts.tail[1], "error: rest:https://zelda:REDACTED@nas/r: 401");
        let w = evs.iter().find(|e| e.get_str("event") == Some("warning")).unwrap();
        let text = w.get_str("text").unwrap();
        assert!(!text.contains("s3c") && text.ends_with(" https://u:RED"), "{text}");
    }

    /// The codes of a failed step.
    #[test]
    fn failure_codes() {
        let t = Tree::new("load-exec-ev-codes");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let exit = |n: i32| StepFail {
            facts: FailFacts {
                status: Some(n),
                ..FailFacts::default()
            },
            ..StepFail::default()
        };
        let open = Cmd::new(&[
            "cryptsetup",
            "open",
            "--key-file",
            "/k/0",
            "/dev/vdb3",
            "cryptroot",
        ]);
        assert_eq!(
            failure_code(&open, Stage::Assemble, &exit(2), &s),
            FailureCode::WrongPassphrase
        );
        assert_eq!(
            failure_code(&open, Stage::Assemble, &exit(1), &s),
            FailureCode::CmdFailed
        );
        assert_eq!(
            failure_code(&open, Stage::Format, &exit(2), &s),
            FailureCode::CmdFailed
        );
        assert_eq!(
            failure_code(
                &Cmd::new(&["cryptsetup", "luksFormat", "/dev/vdb3"]),
                Stage::Assemble,
                &exit(2),
                &s
            ),
            FailureCode::CmdFailed
        );
        // No efivarfs in this tree, and no /sys/firmware/efi: BIOS, no
        // variables to write.  Only a step that writes them fails for
        // want of them: efibootmgr, an EFI grub-install without
        // --no-nvram.
        let code = |argv: &[&str]| failure_code(&Cmd::new(argv), Stage::Boot, &exit(1), &s);
        assert_eq!(code(&["/usr/sbin/efibootmgr", "-c"]), FailureCode::EfiVars);
        assert_eq!(
            code(&[
                "chroot",
                "/mnt/bko-target",
                "grub-install",
                "--target=x86_64-efi",
                "--efi-directory=/boot/efi"
            ]),
            FailureCode::EfiVars
        );
        assert_eq!(
            code(&[
                "chroot",
                "/mnt/bko-target",
                "grub2-install",
                "--target",
                "arm64-efi"
            ]),
            FailureCode::EfiVars
        );
        // A BIOS install (the embedding area too small, say), named or
        // GRUB's default here; an EFI one that writes no entry; BIOS
        // through GRUB_BIOS_NILFS2's wrapper: none touches NVRAM.
        assert_eq!(
            code(&[
                "chroot",
                "/mnt/bko-target",
                "grub-install",
                "--target=i386-pc",
                "/dev/vdb"
            ]),
            FailureCode::CmdFailed
        );
        assert_eq!(
            code(&["chroot", "/mnt/bko-target", "grub-install"]),
            FailureCode::CmdFailed
        );
        assert_eq!(
            code(&[
                "chroot",
                "/mnt/bko-target",
                "grub-install",
                "--target=x86_64-efi",
                "--efi-directory=/boot/efi",
                "--bootloader-id=debian",
                "--no-nvram"
            ]),
            FailureCode::CmdFailed
        );
        assert_eq!(
            code(&[
                "sh",
                "-c",
                "x",
                "sh",
                "/dev/vdb",
                "chroot",
                "/mnt/bko-target",
                "grub-install",
                "--target=i386-pc",
                "/dev/vdb"
            ]),
            FailureCode::CmdFailed
        );
        // Ubuntu's, its fallback path kept (GRUB_KEEP_FALLBACK): as the
        // bare command, with and without --no-nvram.
        let keep = |last: &str| {
            code(&[
                "chroot",
                "/mnt/bko-target",
                "sh",
                "-c",
                crate::load::commands::GRUB_KEEP_FALLBACK,
                "sh",
                "grub-install",
                "--target=x86_64-efi",
                last,
            ])
        };
        assert_eq!(keep("--no-nvram"), FailureCode::CmdFailed);
        assert_eq!(keep("--recheck"), FailureCode::EfiVars);
        assert_eq!(
            code(&["chroot", "/mnt/bko-target", "update-grub"]),
            FailureCode::CmdFailed
        );
        // The program a failed step names.
        assert_eq!(
            jsonout::program_of(&Cmd::new(&[
                "chroot",
                "/mnt/bko-target",
                "/usr/sbin/grub-install",
                "x"
            ]))
            .as_deref(),
            Some("grub-install")
        );
        assert_eq!(
            jsonout::program_of(&Cmd::new(&["env", "A=1", "B=2", "mkfs.xfs", "/dev/vdb1"]))
                .as_deref(),
            Some("mkfs.xfs")
        );
        assert_eq!(
            jsonout::program_of(&Cmd::new(&["sh", "-c", "x"])).as_deref(),
            Some("sh")
        );
        assert_eq!(jsonout::program_of(&Cmd::note("n")), None);
        // With the variables there, the same steps fail as any other.
        t.file(
            "/proc/self/mountinfo",
            "30 20 0:30 / /sys/firmware/efi/efivars rw,nosuid - efivarfs efivarfs rw\n",
        );
        assert_eq!(
            failure_code(&Cmd::new(&["efibootmgr", "-c"]), Stage::Boot, &exit(1), &s),
            FailureCode::CmdFailed
        );
        assert_eq!(
            failure_code(
                &Cmd::new(&["grub-install", "--target=x86_64-efi"]),
                Stage::Boot,
                &exit(1),
                &s
            ),
            FailureCode::CmdFailed
        );
        assert_eq!(
            failure_code(
                &Cmd::new(&["sh", "-c", "x"]).archiver(),
                Stage::Restore,
                &exit(1),
                &s
            ),
            FailureCode::ArchiverFailed
        );
        // The archiver's restore options checked (an old rustic-bko): no
        // second try passes that.
        let help = "rustic-bko restore --help > /run/bko-holt/restore.help 2>&1; grep -q -- '--exact' /run/bko-holt/restore.help || { echo no >&2; exit 1; }";
        assert_eq!(
            failure_code(
                &Cmd::new(&["sh", "-c", help]).archiver(),
                Stage::Restore,
                &exit(1),
                &s
            ),
            FailureCode::CmdFailed
        );
        // As the builder makes it (garuda's plan: the check, the copy and
        // the shared snapshots' scripts).
        let plan = crate::json::parse(
            &std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/corpus/garuda/plan.json"
            ))
            .unwrap(),
        )
        .unwrap();
        let mut checks = 0;
        for st in plan.get_arr("stages").unwrap() {
            for c in st
                .arr_at(&["commands"])
                .iter()
                .filter(|c| c.get_bool("archiver") == Some(true))
            {
                let argv: Vec<&str> = c
                    .arr_at(&["argv"])
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let help = argv.iter().any(|a| a.contains("restore --help"));
                checks += usize::from(help);
                let want = if help {
                    FailureCode::CmdFailed
                } else {
                    FailureCode::ArchiverFailed
                };
                assert_eq!(
                    failure_code(&Cmd::new(&argv).archiver(), Stage::Restore, &exit(1), &s),
                    want,
                    "{argv:?}"
                );
            }
        }
        // (The snapshots stage may run alone, so it has its own.)
        assert_eq!(checks, 2);
        assert_eq!(
            failure_code(
                &Cmd::write_file("/x", String::new()),
                Stage::Boot,
                &exit(1),
                &s
            ),
            FailureCode::WriteFailed
        );
        assert_eq!(
            failure_code(
                &Cmd::read_back("/dev/vdb1", &Value::Null),
                Stage::Format,
                &exit(1),
                &s
            ),
            FailureCode::ReadbackFailed
        );
    }

    /// Long argv elements go by size and hash; no event line is longer
    /// than a reader takes.
    #[test]
    fn long_texts_are_bounded() {
        let big = "s".repeat(20_000);
        let c = Cmd::new(&["sh", "-c", big.as_str()]);
        let v = crate::json::parse(&jsonout::event_line(jsonout::cmd_event(
            "restore", 1, 1, &c, false, None,
        )))
        .unwrap();
        assert_eq!(v.at(&["argv", "0"]).and_then(Value::as_str), Some("sh"));
        assert_eq!(v.u64_at(&["argv", "2", "bytes"]), Some(20_000));
        assert_eq!(
            v.str_at(&["argv", "2", "sha256"]).map(str::to_string),
            Some(crate::bytes::sha256_hex(big.as_bytes()))
        );
        let many: Vec<String> = (0..10)
            .map(|i| format!("{i}{}", "a".repeat(15_000)))
            .collect();
        let c = Cmd::new(&many);
        let l = jsonout::event_line(jsonout::cmd_event("restore", 1, 1, &c, false, None));
        assert!(
            l.len() <= jsonout::EVENT_LINE_MAX && crate::json::parse(&l).is_ok(),
            "{}",
            l.len()
        );
    }

    /// The lock: one holder at a time, let go when its run ends, taken over
    /// from a process that's gone; text mode's --commit refuses while a
    /// live one is held, and a --json run fails with `lock_held`.
    #[test]
    fn one_load_at_a_time() {
        let (t, s, l) = restored("load-exec-ev-lock", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let me = std::process::id();
        let a = Lock::take(&s).unwrap();
        let text = std::fs::read_to_string(t.p(&lock_path())).unwrap();
        assert_eq!(
            crate::json::parse(text.trim()).unwrap().get_u64("pid"),
            Some(u64::from(me))
        );
        assert!(matches!(Lock::take(&s), Err(LockErr::Held(Some(p))) if p == me));
        drop(a);
        assert!(!t.p(&lock_path()).exists());
        // A holder that's gone, or another process under its pid.
        let mut c = Command::new("true").spawn().unwrap();
        let gone = c.id();
        c.wait().unwrap();
        for line in [
            format!("{{\"pid\":{gone},\"start\":null}}\n"),
            format!("{{\"pid\":{me},\"start\":\"not-this-one\"}}\n"),
            "garbage".to_string(),
        ] {
            t.file(&lock_path(), line.as_str());
            if line == "garbage" {
                // Torn and young: taken as being written.
                assert!(matches!(Lock::take(&s), Err(LockErr::Held(None))));
                continue;
            }
            if line.contains("not-this-one") && crate::sys::process_start(me).is_none() {
                continue;
            }
            let l2 = Lock::take(&s).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            drop(l2);
        }
        // Held by a live load (this process, as it started, in this boot
        // where one is told: Haiku's).
        let held = Obj::new()
            .set("pid", me)
            .set("start", crate::sys::process_start(me))
            .set("boot", crate::sys::boot_id().and_then(Result::ok).as_ref().map(crate::sys::BootId::as_str))
            .build()
            .compact()
            + "\n";
        t.file(&lock_path(), held.as_str());
        let lay = layout_of(&l);
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "restore",
            "--commit",
        ];
        let (code, out, err) = run_with(&lay, &opts_of(&a), &s, &[Stage::Restore], &|_, _, _| {
            panic!("nothing runs")
        });
        assert_eq!(
            (code, out.as_str(), err),
            (
                EXIT_FAILED,
                "",
                format!("bko-holt load: another bko-holt load is running: pid {me}\n")
            )
        );
        // Without --commit text mode doesn't look.
        let (code, _, err) = run_with(
            &lay,
            &opts_of(&a[..a.len() - 1]),
            &s,
            &[Stage::Restore],
            &|_, _, _| panic!("nothing runs"),
        );
        assert_eq!(code, EXIT_OK, "{err}");
        let mut j = a.to_vec();
        j.push("--json");
        let never = || false;
        let (code, evs, err) = events_with(
            &lay,
            &j,
            &s,
            &[Stage::Restore],
            &|_, _, _, _, _| panic!("nothing runs"),
            &never,
        );
        assert_eq!(code, EXIT_FAILED);
        assert_eq!(names(&evs), ["start", "failed", "end"]);
        assert_eq!(
            (evs[1].get_str("code"), evs[1].get_u64("pid")),
            (Some("lock_held"), Some(u64::from(me)))
        );
        // No step failed: no program, no argv.
        assert_eq!(
            (evs[1].get("program"), evs[1].get("argv")),
            (Some(&Value::Null), Some(&Value::Null))
        );
        assert!(err.contains("another bko-holt load is running"), "{err}");
        // Not ours to remove.
        assert_eq!(std::fs::read_to_string(t.p(&lock_path())).unwrap(), held);
        // Where the boot is known (Haiku's), a lock of another boot is
        // stale, even with a live pid; one of this boot goes by its pid,
        // whatever its age or the clock (the clock less the uptime said
        // nothing once set).
        let at = t.p(&lock_path());
        let (this, other) = (
            crate::sys::BootId::parse(&"c".repeat(32)).unwrap(),
            crate::sys::BootId::parse(&"d".repeat(32)).unwrap(),
        );
        let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        let lock_of = |pid: u32, b: Option<&crate::sys::BootId>| {
            Obj::new().set("pid", pid).set("start", None::<String>).set("boot", b.map(crate::sys::BootId::as_str)).build().compact() + "\n"
        };
        let aged = |secs: u64| {
            std::fs::File::options()
                .write(true)
                .open(&at)
                .unwrap()
                .set_modified(std::time::SystemTime::now() - Duration::from_secs(secs))
                .unwrap();
        };
        // A live pid not ours (a child's), as an older bko-holt's would be.
        let mut kid = Command::new("sleep").arg("60").spawn().unwrap();
        let k = kid.id();
        t.file(&lock_path(), lock_of(k, Some(&other)).as_str());
        assert_eq!(holder_since(&at, Some(&this), Some(hour_ago)), Holder::Stale);
        assert_eq!(holder_since(&at, Some(&this), None), Holder::Stale);
        assert_eq!(holder_since(&at, None, None), Holder::Live(Some(k)));
        t.file(&lock_path(), lock_of(k, Some(&this)).as_str());
        aged(30 * 86400);
        assert_eq!(holder_since(&at, Some(&this), Some(hour_ago)), Holder::Live(Some(k)));
        // One with no boot (an older bko-holt's, or one written where the
        // identity couldn't be had), on Haiku (the clock's boot known):
        // stale once older than the clock's boot, as the older bko-holt
        // had it (review of 440d50a1: a power-off left it, and its pid
        // came round again), else by its pid...
        t.file(&lock_path(), lock_of(k, None).as_str());
        assert_eq!(holder_since(&at, Some(&this), Some(hour_ago)), Holder::Live(Some(k)));
        assert_eq!(holder_since(&at, None, Some(hour_ago)), Holder::Live(Some(k)));
        aged(7200);
        assert_eq!(holder_since(&at, Some(&this), Some(hour_ago)), Holder::Stale);
        assert_eq!(holder_since(&at, None, Some(hour_ago)), Holder::Stale);
        // ...and so is one of a boot unknown now, by the clock.
        t.file(&lock_path(), lock_of(k, Some(&other)).as_str());
        aged(7200);
        assert_eq!(holder_since(&at, None, Some(hour_ago)), Holder::Stale);
        // Elsewhere (no clock's boot) by its pid alone, as ever.
        assert_eq!(holder_since(&at, None, None), Holder::Live(Some(k)));
        t.file(&lock_path(), lock_of(k, None).as_str());
        aged(7200);
        assert_eq!(holder_since(&at, None, None), Holder::Live(Some(k)));
        kid.kill().unwrap();
        kid.wait().unwrap();
        // A boot-less lock that names this process, on Haiku: not this
        // run's (none is yet), its pid come round again; elsewhere by pid.
        t.file(&lock_path(), lock_of(me, None).as_str());
        assert_eq!(holder_since(&at, Some(&this), Some(hour_ago)), Holder::Stale);
        assert_eq!(holder_since(&at, None, Some(hour_ago)), Holder::Stale);
        assert_eq!(holder_since(&at, None, None), Holder::Live(Some(me)));
        t.file(&lock_path(), lock_of(me, Some(&this)).as_str());
        assert_eq!(holder_since(&at, Some(&this), Some(hour_ago)), Holder::Live(Some(me)));
        t.file(&lock_path(), held.as_str());
        // A takeover under way (its guard young): a stale lock waits for
        // it, and stays as it is.
        let stale = format!("{{\"pid\":{gone},\"start\":null}}\n");
        t.file(&lock_path(), stale.as_str());
        let guard = t.p(&format!("{}.takeover", lock_path()));
        t.file(&format!("{}.takeover", lock_path()), "");
        assert!(matches!(Lock::take(&s), Err(LockErr::Held(None))));
        assert_eq!(std::fs::read_to_string(&at).unwrap(), stale);
        // One left by a run that died taking over: gone after 10 s, and
        // the lock taken over, the guard let go.
        std::fs::File::options()
            .write(true)
            .open(&guard)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        let l3 = Lock::take(&s).unwrap();
        assert!(!guard.exists());
        assert_eq!(
            crate::json::parse(std::fs::read_to_string(&at).unwrap().trim())
                .unwrap()
                .get_u64("pid"),
            Some(u64::from(me))
        );
        drop(l3);
        assert!(!at.exists());
    }

    /// The environment variable `panic_child` runs under.
    const PANIC_CHILD: &str = "BKO_HOLT_TEST_PANIC_CHILD";

    /// In a child of its own (`a_panic_ends_the_stream`'s): armed, a run
    /// begun, then a panic of the main thread's while a command runs in a
    /// group of its own; or ("early") a panic before the run's `start`.
    #[test]
    fn panic_child() {
        let Some(mode) = std::env::var_os(PANIC_CHILD) else {
            return;
        };
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        arm();
        let t = Tree::new("load-exec-ev-panic");
        let lock = t.p("/load.lock");
        t.file(
            "/load.lock",
            format!("{{\"pid\":{}}}\n", std::process::id()),
        );
        let early = mode == "early";
        let mut child = Command::new("sleep")
            .arg("60")
            .process_group(0)
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let pgid = i32::try_from(child.id()).unwrap();
        hook::note(|h| {
            h.started = !early;
            h.commit = true;
            h.layout = Some((
                Some("lovelace".to_string()),
                Some("2026-11-22T01:00:11Z".to_string()),
            ));
            h.stage = Some("restore");
            h.n = Some(3);
            h.child = (!early).then_some(-pgid);
            h.lock = Some(lock.clone());
        });
        let r = std::thread::Builder::new()
            .name("main".into())
            .spawn(|| panic!("the test's panic"))
            .unwrap()
            .join();
        assert!(r.is_err());
        assert!(!lock.exists());
        if early {
            child.kill().unwrap();
            child.wait().unwrap();
        } else {
            // The running command died with the run.
            assert_eq!(child.wait().unwrap().signal(), Some(crate::sys::SIGKILL));
        }
        println!("PANIC-CHILD-OK");
    }

    /// A panic under --json: `failed` with `internal` and the panic's
    /// text, then `end` 101, the running command killed and the lock let
    /// go; before the run's `start`, a `start` of the hook's own, with the
    /// run's --commit and layout.
    #[test]
    fn a_panic_ends_the_stream() {
        for mode in ["started", "early"] {
            let out = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "load::exec::tests::panic_child",
                    "--nocapture",
                    "--test-threads",
                    "1",
                ])
                .env(PANIC_CHILD, mode)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            assert!(
                out.status.success() && text.contains("PANIC-CHILD-OK"),
                "{mode}: {text}{}",
                String::from_utf8_lossy(&out.stderr)
            );
            // libtest's own lines are on the same output: an event may
            // follow its "test ... " on the line.
            let mut evs: Vec<Value> = text
                .lines()
                .filter_map(|l| {
                    l.find("{\"event\"")
                        .map(|i| crate::json::parse(&l[i..]).unwrap())
                })
                .collect();
            if mode == "early" {
                assert_eq!(names(&evs).first(), Some(&"start"), "{text}");
                let start = evs.remove(0);
                assert_eq!(
                    (start.get_bool("commit"), start.get_str("log")),
                    (Some(true), Some(format!("{RUN_DIR}/log/load.log").as_str()))
                );
                assert_eq!(
                    (
                        start.str_at(&["layout", "hostname"]),
                        start.str_at(&["layout", "generated"])
                    ),
                    (Some("lovelace"), Some("2026-11-22T01:00:11Z"))
                );
            }
            assert_eq!(names(&evs), ["failed", "end"], "{text}");
            assert_eq!(
                (
                    evs[0].get_str("code"),
                    evs[0].get_str("stage"),
                    evs[0].get_u64("n")
                ),
                (Some("internal"), Some("restore"), Some(3))
            );
            assert!(
                evs[0].get_str("text").unwrap().contains("the test's panic"),
                "{text}"
            );
            assert_eq!(
                (evs[1].get_u64("exit"), evs[1].get_bool("stopped")),
                (Some(101), Some(false))
            );
        }
    }

    /// A thread the system refuses (here: a stack bigger than any address
    /// space, set for a child of the test's own) is the command's error,
    /// not a panic, and the command wasn't started.
    #[test]
    fn a_refused_thread_is_an_error() {
        const CHILD: &str = "BKO_HOLT_TEST_NO_THREADS";
        let Some(mark) = std::env::var_os(CHILD) else {
            let t = Tree::new("load-exec-no-threads");
            let mark = t.p("/started");
            let out = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "load::exec::tests::a_refused_thread_is_an_error",
                    "--nocapture",
                    "--test-threads",
                    "1",
                ])
                .env(CHILD, &mark)
                .env("RUST_MIN_STACK", (1u64 << 50).to_string())
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            assert!(
                out.status.success() && text.contains("NO-THREADS-OK"),
                "{text}{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(!mark.exists());
            return;
        };
        use crate::source::host::{Host, RealHost};
        use crate::sys::Runner;
        assert!(std::thread::Builder::new().spawn(|| ()).is_err());
        let mark = mark.to_string_lossy().into_owned();
        let argv = ["touch", mark.as_str()];
        let said = "touch: not started, no thread for it: ";
        for c in [Cmd::new(&argv), Cmd::new(&argv).input("its input".into())] {
            let e = run_cmd(&c, &mut None, &Sys::host()).unwrap_err();
            assert!(e.starts_with(said), "{e}");
            let e = json_step(&c, &Sys::host()).unwrap_err();
            assert!(e.text.starts_with(said), "{}", e.text);
        }
        let argv = argv.map(str::to_string);
        let Err(crate::luksfetch::DumpFailed::Fetch { why, .. }) =
            crate::luksfetch::run_dump(&argv, &[], 64, true, false)
        else {
            panic!("the archiver ran");
        };
        assert!(why.starts_with("touch wasn't started: no thread for it: "), "{why}");
        let host = RealHost {
            log_path: "/dev/null".into(),
        };
        let o = host.run(&["touch", &mark]);
        assert!(!o.ok() && o.stderr.starts_with(said), "{}", o.stderr);
        let r = crate::sys::RealRunner {
            timeout: Duration::from_secs(5),
        };
        assert_eq!(r.run("touch", &[&mark]), None);
        println!("NO-THREADS-OK");
    }

    /// The progress events' wait: a second for the command's first hour,
    /// then 5 s (open question 7).
    #[test]
    fn progress_slows_after_an_hour() {
        for (secs, every) in [(0, 1), (3599, 1), (3600, 5), (7200, 5)] {
            assert_eq!(
                progress_every(Duration::from_secs(secs)),
                Duration::from_secs(every),
                "{secs}"
            );
        }
    }

    /// A stop asked for by SIGHUP (open question 6): `stopping` names it,
    /// and the log and standard error too; end with stopped, exit 5.
    #[test]
    fn a_stop_by_sighup_names_it() {
        let (t, s, l) = restored("load-exec-ev-hup", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "restore",
            "--commit",
            "--json",
        ];
        let asked = Cell::new(false);
        let stop = || asked.get();
        let (code, evs, err) = events_of(
            &lay,
            &a,
            &s,
            &[Stage::Restore],
            &|_, _, _, _, _| {
                asked.set(true);
                Ok(Vec::new())
            },
            &stop,
            || "SIGHUP",
            false,
        );
        assert_eq!(code, EXIT_STOPPED, "{err}");
        assert_order(&evs);
        assert_eq!(
            of_kind(&evs, "stopping")[0].get_str("signal"),
            Some("SIGHUP")
        );
        let end = evs.last().unwrap();
        assert_eq!(
            (end.get_u64("exit"), end.get_bool("stopped")),
            (Some(5), Some(true))
        );
        assert!(err.contains("stopped on request (SIGHUP)"), "{err}");
        let log = std::fs::read_to_string(t.p(&format!("{RUN_DIR}/log/load.log"))).unwrap();
        assert!(log.contains("STOPPED: on request (SIGHUP)"), "{log}");
    }

    /// The dry run's form of the restore's archiver command: `--dry-run
    /// --no-cache` before `restore`, the destination given, a glob file the
    /// stage writes as `--glob`s, the msdosfs wrapper left out; nothing for
    /// the `restore --help` check, a shared snapshot's script or any other.
    #[test]
    fn the_dry_archivers_command() {
        let arch = "/usr/bin/rustic-bko";
        let restore = Cmd {
            argv: [
                arch,
                "--repository",
                "/srv/r",
                "--json-progress",
                "--progress-interval",
                "1s",
                "restore",
                "--numeric-id",
                "--target-metadata",
                "--glob",
                "!/a",
                "--glob-file",
                "/run/bko-holt/restore.globs",
                "latest",
                "/mnt/bko-target",
            ]
            .map(str::to_string)
            .to_vec(),
            env: vec![("RUSTIC_STRICT_EXIT".into(), "true".into())],
            archiver: true,
            repo: Some("/srv/r".into()),
            ..Cmd::default()
        };
        let globs = Cmd::write_file("/run/bko-holt/restore.globs", "!/b\n!/c/**\n".into());
        let stage = [globs.clone(), restore.clone()];
        let dc = dry_archiver_cmd(&restore, arch, &stage, "/run/bko-holt/dry-restore").unwrap();
        assert_eq!(
            dc.argv,
            [
                arch,
                "--repository",
                "/srv/r",
                "--json-progress",
                "--progress-interval",
                "1s",
                "--dry-run",
                "--no-cache",
                "restore",
                "--numeric-id",
                "--target-metadata",
                "--glob",
                "!/a",
                "--glob",
                "!/b",
                "--glob",
                "!/c/**",
                "latest",
                "/run/bko-holt/dry-restore",
            ]
        );
        assert!(dc.archiver && dc.env == restore.env && dc.repo == restore.repo);
        // The glob file not among the stage's writes: not run.
        assert!(dry_archiver_cmd(&restore, arch, &[restore.clone()], "/d").is_none());
        // Another archiver's name: not run.
        assert!(dry_archiver_cmd(&restore, "/other/rustic-bko", &stage, "/d").is_none());
        // A repository and a password file named `restore`: the flags go
        // before the subcommand, never between an option and its value.
        let mut named = restore.clone();
        named.argv[2] = "restore".into();
        named
            .argv
            .splice(3..3, ["--password-file".to_string(), "restore".into()]);
        let dn = dry_archiver_cmd(&named, arch, &[globs.clone(), named.clone()], "/d").unwrap();
        assert_eq!(
            dn.argv[..11],
            [
                arch,
                "--repository",
                "restore",
                "--password-file",
                "restore",
                "--json-progress",
                "--progress-interval",
                "1s",
                "--dry-run",
                "--no-cache",
                "restore",
            ]
        );
        // rustic-bko's empty profile (archprofile.rs): kept, before the
        // subcommand as the plan has it.
        let profile = ["-P".to_string(), "/run/bko-holt/archiver-profile.toml".into()];
        let mut with_profile = restore.clone();
        with_profile.argv.splice(1..1, profile.clone());
        let stage_p = [globs.clone(), with_profile.clone()];
        let dp = dry_archiver_cmd(&with_profile, arch, &stage_p, "/run/bko-holt/dry-restore").unwrap();
        let mut want = dc.argv.clone();
        want.splice(1..1, profile);
        assert_eq!(dp.argv, want);
        // An option load never gives before the subcommand: not run.
        let mut odd = restore.clone();
        odd.argv.insert(1, "--odd".into());
        assert!(dry_archiver_cmd(&odd, arch, &stage, "/d").is_none());
        // The msdosfs wrapper: the archiver alone.
        let mut wrapped = vec![
            "sh".to_string(),
            "-c".into(),
            "\"$@\" 2>x".into(),
            "sh".into(),
        ];
        wrapped.extend(restore.argv.iter().cloned());
        let w = Cmd {
            argv: wrapped,
            ..restore.clone()
        };
        assert_eq!(
            dry_archiver_cmd(&w, arch, &stage, "/run/bko-holt/dry-restore").map(|c| c.argv),
            Some(dc.argv.clone())
        );
        // The help check, a shared snapshot's script, an untagged command.
        let help = Cmd::new(&[
            "sh",
            "-c",
            "rustic-bko restore --help > /run/bko-holt/restore.help 2>&1",
        ])
        .archiver();
        let shared = Cmd::new(&[
            "sh",
            "-c",
            "btrfs subvolume snapshot a b && rustic-bko restore x y",
        ])
        .archiver();
        let plain = Cmd {
            archiver: false,
            ..restore.clone()
        };
        for c in [help, shared, plain, globs] {
            assert!(
                dry_archiver_cmd(&c, arch, &stage, "/d").is_none(),
                "{:?}",
                c.argv
            );
        }
    }

    /// rustic-bko's sizes in bytes, as rounded as it prints them.
    #[test]
    fn sizes_as_the_archiver_prints_them() {
        for (t, b) in [
            ("12 B", Some(12)),
            ("293.0 KiB", Some(300_032)),
            ("1.5 GiB", Some(1_610_612_736)),
            ("61.2 GiB", Some(65_712_999_628)),
            ("2.0 kB", Some(2_000)),
            ("1.2 XiB", None),
            ("-1 B", None),
            ("1.2.3 KiB", None),
            ("", None),
        ] {
            assert_eq!(size_bytes(t), b, "{t}");
        }
    }

    /// A fake rustic-bko for the dry run at T's /fake-dry: it records its
    /// argv in /dry-argv, checks its destination (the last argument) is an
    /// empty directory, prints a status line and what it would restore as
    /// rustic-bko 0.12.0+backotter.7 does, and exits EXIT.
    pub(super) fn fake_dry_archiver(t: &Tree, exit: i32) -> String {
        let rec = t.p("/dry-argv").to_string_lossy().into_owned();
        let sh = format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > {rec}\n\
             for d in \"$@\"; do :; done\n\
             [ -d \"$d\" ] && [ -z \"$(ls -A \"$d\")\" ] || {{ echo 'not an empty directory' >&2; exit 9; }}\n\
             echo '{{\"message_type\":\"status\",\"seconds_elapsed\":1,\"total_bytes\":300,\"bytes_done\":0,\"error_count\":0}}'\n\
             echo 'Files:  2 to restore, 0 unchanged, 0 verified, 0 to modify, 0 additional'\n\
             echo 'Dirs:   3 to restore, 0 to modify, 0 additional'\n\
             printf '\\033[32m[INFO]\\033[0m total restore size: 293.0 KiB\\n' >&2\n\
             exit {exit}\n"
        );
        t.file("/fake-dry", sh);
        crate::testutil::executable(t.p("/fake-dry"));
        t.p("/fake-dry").to_string_lossy().into_owned()
    }

    /// A dry run under `BKO_HOLT_NO_COMMIT` (open question 5): the
    /// restore's archiver runs with `--dry-run --no-cache` into an empty
    /// directory of load's own, its progress as a real restore's, and
    /// `stage_done` says what it would restore; nothing else runs, and the
    /// directory is gone after.  A failing one is the stage's failure.
    #[test]
    fn a_dry_run_runs_the_archiver_dry() {
        let t0 = Tree::new("load-exec-dry-arch");
        let archiver = fake_dry_archiver(&t0, 0);
        let (t, s, l) = restored("load-exec-dry", &archiver);
        t.file(&archiver, "");
        let lay = layout_of(&l);
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--archiver",
            archiver.as_str(),
            "--only",
            "restore",
            "--json",
        ];
        let never = || false;
        let nothing_else: Step<'_> = &|c, _, _, _, _| panic!("nothing else runs: {:?}", c.argv);
        let (code, evs, err) = events_of(
            &lay,
            &a,
            &s,
            &[Stage::Restore],
            nothing_else,
            &never,
            || "SIGTERM",
            true,
        );
        assert_eq!(code, EXIT_OK, "{err}{evs:?}");
        assert_order(&evs);
        let cmds = of_kind(&evs, "cmd");
        assert!(cmds.iter().all(|c| c.get_bool("would") == Some(true)));
        assert!(of_kind(&evs, "cmd_done").is_empty());
        let dry: Vec<_> = cmds
            .iter()
            .filter(|c| c.get_bool("runs_dry") == Some(true))
            .collect();
        assert_eq!(dry.len(), 1, "{cmds:?}");
        // The event's argv is the plan's.
        let planned: Vec<&str> = dry[0]
            .get_arr("argv")
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(!planned.contains(&"--dry-run") && planned.last() == Some(&"/mnt/bko-target"));
        // What ran: the archiver, --dry-run --no-cache before restore, into
        // load's empty directory.
        let ran = std::fs::read_to_string(t0.p("/dry-argv")).unwrap();
        let ran: Vec<&str> = ran.lines().collect();
        let at = ran.iter().position(|w| *w == "restore").unwrap();
        assert_eq!(&ran[at - 2..at], ["--dry-run", "--no-cache"], "{ran:?}");
        let dest = t.p(&dry_dest()).to_string_lossy().into_owned();
        assert_eq!(ran.last(), Some(&dest.as_str()));
        assert!(!t.p(&dry_dest()).exists());
        // rustic-bko's empty profile (archprofile.rs), made by exec, as no
        // step's write runs dry: in the dry run too, the machine's
        // profiles never apply.
        let profile = super::super::archprofile::path();
        assert_eq!(&ran[..2], ["-P", profile.as_str()], "{ran:?}");
        let m = std::fs::symlink_metadata(t.p(&profile)).unwrap();
        assert!(m.is_file() && m.len() == 0, "{m:?}");
        let prog = of_kind(&evs, "progress");
        assert_eq!(prog.len(), 1, "{evs:?}");
        assert_eq!(prog[0].get_u64("total_bytes"), Some(300));
        let sd = of_kind(&evs, "stage_done");
        assert_eq!(sd[0].get_bool("checked"), Some(false));
        let w = sd[0].get("would_restore").unwrap();
        assert_eq!(
            (
                w.get_u64("files"),
                w.get_u64("dirs"),
                w.get_u64("bytes"),
                w.get_str("size"),
                w.get_u64("ran"),
            ),
            (Some(2), Some(3), Some(300_032), Some("293.0 KiB"), Some(1))
        );
        // Without the lock's flag: as before, nothing runs, no summary.
        let _ = std::fs::remove_file(t0.p("/dry-argv"));
        let (code, evs, err) = events_with(&lay, &a, &s, &[Stage::Restore], nothing_else, &never);
        assert_eq!(code, EXIT_OK, "{err}");
        assert!(!t0.p("/dry-argv").exists());
        assert!(
            of_kind(&evs, "cmd")
                .iter()
                .all(|c| c.get("runs_dry").is_none())
        );
        assert!(
            of_kind(&evs, "stage_done")[0]
                .get("would_restore")
                .is_none()
        );
        // A failing one: the stage fails with its code, the directory gone.
        fake_dry_archiver(&t0, 3);
        let (code, evs, err) = events_of(
            &lay,
            &a,
            &s,
            &[Stage::Restore],
            nothing_else,
            &never,
            || "SIGTERM",
            true,
        );
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert_order(&evs);
        let f = of_kind(&evs, "failed");
        assert_eq!(
            (f[0].get_str("code"), f[0].get_u64("status")),
            (Some("archiver_failed"), Some(3)),
            "{f:?}"
        );
        assert!(of_kind(&evs, "stage_done").is_empty());
        assert!(!t.p(&dry_dest()).exists());
        assert!(err.contains("restore: "), "{err}");
    }

    /// A --commit run is unchanged by the dry run's flag: the archiver's
    /// argv is the plan's, with no --dry-run.
    #[test]
    fn a_commit_run_runs_the_archiver_as_planned() {
        let (t, s, l) = restored("load-exec-commit-arch", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "restore",
            "--commit",
            "--json",
        ];
        let o = opts_of(&a);
        let planned: Vec<Vec<String>> = plan::check(&lay, &o, &s)
            .built
            .stage(Stage::Restore)
            .iter()
            .filter(|c| c.archiver)
            .map(|c| c.argv.clone())
            .collect();
        assert!(!planned.is_empty());
        let seen = RefCell::new(Vec::new());
        let never = || false;
        let (code, evs, err) = events_of(
            &lay,
            &a,
            &s,
            &[Stage::Restore],
            &|c, _, _, _, _| {
                if c.archiver {
                    seen.borrow_mut().push(c.argv.clone());
                }
                Ok(Vec::new())
            },
            &never,
            || "SIGTERM",
            true,
        );
        assert_eq!(code, EXIT_OK, "{err}");
        assert_eq!(*seen.borrow(), planned);
        assert!(seen.borrow().iter().flatten().all(|w| w != "--dry-run"));
        // Each archiver run reads rustic-bko's empty profile
        // (archprofile.rs), which the stage writes, empty, before its
        // first archiver command.
        let profile = super::super::archprofile::path();
        let reads = |a: &Vec<String>| a.windows(2).any(|w| w[0] == "-P" && w[1] == profile);
        assert!(seen.borrow().iter().all(reads), "{:?}", seen.borrow());
        let stage = plan::check(&lay, &o, &s).built.stage(Stage::Restore).to_vec();
        let wrote = stage
            .iter()
            .position(|c| c.write.as_deref() == Some(profile.as_str()))
            .unwrap();
        assert_eq!(stage[wrote].stdin.as_deref(), Some(""));
        assert!(stage.iter().position(|c| c.archiver).unwrap() > wrote);
        // restic-bko reads no profile: none given, none written.
        let mut ar = a.to_vec();
        ar.extend(["--archiver", "/usr/sbin/restic-bko"]);
        let restic = plan::check(&lay, &opts_of(&ar), &s).built.stage(Stage::Restore).to_vec();
        assert!(restic.iter().any(|c| c.archiver));
        assert!(
            restic
                .iter()
                .all(|c| c.write.as_deref() != Some(profile.as_str()) && !c.argv.iter().any(|w| w == "-P")),
            "{restic:?}"
        );
        assert!(
            of_kind(&evs, "cmd")
                .iter()
                .all(|c| c.get("runs_dry").is_none())
        );
        assert!(
            of_kind(&evs, "stage_done")[0]
                .get("would_restore")
                .is_none()
        );
    }

    /// Audit rewrite-6: a boot stage run again that fails leaves the boot
    /// stage half applied, so the earlier run's boot.done must be gone, as
    /// restore's complete mark is: status doesn't show boot done, and
    /// --through runs it again.
    #[test]
    fn audit_rewrite6_a_failed_boot_rerun_is_not_left_done() {
        let (t, s, l) = restored("audit-rewrite6", "/usr/sbin/rustic-bko");
        for p in [
            "rustic-bko",
            "grub-install",
            "update-grub",
            "update-initramfs",
        ] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        let lay = layout_of(&l);
        let fine = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
        let only = ["--map", "vda=vdb", "--only", "boot", "--commit"];
        let row = || {
            status::rows(&lay, &opts_of(&["--map", "vda=vdb"]), &s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Boot)
                .map(|r| r.1)
                .unwrap()
        };
        let mut left = Vec::new();
        for json in [false, true] {
            let extra: &[&str] = if json { &["--json"] } else { &[] };
            // The boot stage runs to its end: done.
            let o = opts_of(&[&only[..], extra].concat());
            let (code, _, err) = run_with(&lay, &o, &s, &[Stage::Boot], &fine);
            assert_eq!(code, EXIT_OK, "{json}: {err}");
            assert!(t.p(&status::boot_marker()).exists(), "{json}");
            assert_eq!(row(), State::Done, "{json}");
            // Run again with --removable: grub-install fails.
            let fail = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                if c.shell().contains("grub-install") {
                    Err("grub-install: it failed".to_string())
                } else {
                    Ok(Vec::new())
                }
            };
            let o = opts_of(&[&only[..], &["--removable"], extra].concat());
            let (code, _, err) = run_with(&lay, &o, &s, &[Stage::Boot], &fail);
            assert_eq!(code, EXIT_FAILED, "{json}: {err}");
            assert!(err.contains("grub-install: it failed"), "{json}: {err}");
            let (marked, state) = (t.p(&status::boot_marker()).exists(), row());
            // Then --through close: boot must run, not be skipped as done.
            let ran = Cell::new(0);
            let count = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                ran.set(ran.get() + 1);
                Ok(Vec::new())
            };
            let through = [
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--password-file",
                "/k/pw",
                "--through",
                "close",
                "--commit",
            ];
            let o = opts_of(&[&through[..], extra].concat());
            let (code, out, err) = run_with(&lay, &o, &s, &[Stage::Boot], &count);
            assert_eq!(code, EXIT_OK, "{json}: {err}");
            if marked || state == State::Done || ran.get() == 0 {
                left.push(format!(
                    "json {json}: after the failed rerun boot.done there: {marked}, status: {}; --through close ran {} of boot's commands: {:?}",
                    st_word(state),
                    ran.get(),
                    out.trim_end()
                ));
            }
        }
        assert!(left.is_empty(), "{}", left.join("\n"));
    }

    /// Audit r2rerun-2: the boot stage unmounts the inactive boot
    /// environments (and the tree ESPs) before anything that can fail, and
    /// status counts them done while unmounted only once boot.done is there.
    /// After a failed boot stage the mount row then asks for the mount stage
    /// again, which can't run over what is still mounted (`zfs mount`), and
    /// rescue's Try again is refused (the keys are wiped).  TrueNAS, two
    /// inactive BEs beside the booted one, its boot stage failing at its
    /// first chroot.
    #[test]
    fn audit_r2rerun2_a_failed_boot_stage_leaves_the_mount_row_done() {
        let l = corpus_layout("truenas25");
        let (t, s) = blank_rescue("load-exec-boot-failed", 67_108_864);
        t.file("/dev/vdb", written_gpt(&l, "vda"));
        // The boot pool's compatibility= set, which the plan looks for.
        t.file(
            "/usr/share/zfs/compatibility.d/grub2",
            "async_destroy\nempty_bpobj\n",
        );
        let o = opts_of(&["--map", "vda=vdb", "--only", "boot", "--commit"]);
        // This session's partition record, as the partition stage leaves
        // it: without it the erase gate refuses the disk (audit mut-1).
        for (path, text) in crate::load::target::prepare(&l, &o, &s).mapping.records {
            t.file(&path, text);
        }
        // The tree as the mount stage leaves it, and a system restored in it.
        let built = plan::check(&l, &o, &s).built;
        let mounted = RefCell::new(built.mount_points.clone());
        let write_mounts = || {
            let text: String = mounted
                .borrow()
                .iter()
                .enumerate()
                .map(|(i, p)| format!("{} 35 0:{i} / {p} rw - zfs boot-pool rw\n", 40 + i))
                .collect();
            t.file("/proc/self/mountinfo", text);
        };
        write_mounts();
        let marker = crate::other::restored_marker(&l.v);
        t.file(&format!("/mnt/bko-target/{marker}"), "")
            .file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
        let mount_row = || {
            let (rows, _) = status::rows(&l, &o, &s);
            let r = rows.into_iter().find(|r| r.0 == Stage::Mount).unwrap();
            (r.1, r.2)
        };
        assert_eq!(mount_row(), (State::Done, String::new()), "the control");

        let bes = |m: &[String]| m.iter().filter(|p| p.contains("/run/bko-be/")).count();
        let before = bes(&mounted.borrow());
        assert!(before >= 2, "{mounted:?}");
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            if c.argv.first().is_some_and(|a| a == "chroot") {
                return Err("this step failed".to_string());
            }
            if let Some((_, p)) = c.argv.last().and_then(|a| a.split_once("|| umount ")) {
                mounted.borrow_mut().retain(|m| m != p.trim_matches('\''));
                write_mounts();
            }
            Ok(Vec::new())
        };
        let (code, out, err) = run_with(&l, &o, &s, &[Stage::Boot], &step);
        assert_eq!(code, EXIT_FAILED, "{out}{err}");
        assert!(
            err.contains("bko-holt load: boot: this step failed"),
            "{err}"
        );
        assert_eq!(bes(&mounted.borrow()), 0, "the BEs came off first");
        assert!(!t.p(&status::boot_marker()).exists());

        let (state, why) = mount_row();
        assert!(
            state == State::Done,
            "after the failed boot stage status asks for the mount stage again: mount {}: {why}",
            st_word(state)
        );
        // (Another disk's boot stage says nothing of these.)
        let began = status::boot_started_marker();
        let is = s.read(&began).unwrap();
        t.file(&began, is.replace(" vdb\n", " vdc\n"));
        assert_eq!(mount_row().0, State::Partly);
    }

    /// Audit r2rerun-3: format mounts a btrfs top level at
    /// `RUN_DIR/btrfs/UUID` and unmounts it only with its last command.  Killed
    /// between, load leaves it mounted (a stage that fails takes it off), and
    /// Start again's `partition --erase` was refused: the target is in use,
    /// mounted outside --target.  Now status says it is open, so bko-rescue
    /// runs close first, and close takes it off.  Tumbleweed, its format
    /// stage ended, failed or killed at its first `btrfs subvolume create`.
    #[test]
    fn audit_r2rerun3_start_again_after_a_failure_inside_a_btrfs_top() {
        let l = corpus_layout("tumbleweed");
        let table = {
            let mut s = vec![0u8; 512];
            s[440..444].copy_from_slice(&0xbc00_0001u32.to_le_bytes());
            for (slot, boot, kind, start, n) in [
                (0, 0x80, 0x83, 2048, 2_097_152),
                (1, 0, 0x82, 2_099_200, 4_194_304),
                (2, 0, 0x83, 6_293_504, 27_260_928),
            ] {
                crate::parttable::build::mbr_entry(&mut s, slot, boot, kind, start, n);
            }
            s
        };
        let top = format!("{RUN_DIR}/btrfs/");
        // Start again with another choice for / (--reformat): the btrfs is
        // gone from that run's layout, what was left mounted isn't.
        let as_ext4 = [("/".to_string(), "ext4".to_string())];
        let ext4 = super::super::reformat::edited(&l, &as_ext4).unwrap();
        assert!(ext4.arr(&["storage", "btrfs"]).is_empty());
        let same: (&Layout, &[&str]) = (&l, &[]);
        let other: (&Layout, &[&str]) = (&ext4, &["--reformat", "/=ext4"]);
        for (how, (again, choice)) in
            [("ended", same), ("failed", same), ("killed", same), ("killed", other)]
        {
            let (t, _) = blank_rescue("load-exec-btrfs-top", 33_554_432);
            let s = umounting(&t, &format!("{top}bc000000-0000-4000-8000-000000000004"));
            let mounted = || s.read(MOUNTS).unwrap().contains(&top);
            let stop = Cell::new(how);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                let tool = c.argv.first().map(String::as_str);
                let all = c.argv.join(" ");
                if tool == Some("sfdisk") {
                    t.file("/dev/vdb", &table);
                    for (n, start, size) in [
                        (1, 2048, 2_097_152),
                        (2, 2_099_200, 4_194_304),
                        (3, 6_293_504, 27_260_928),
                    ] {
                        let devno = format!("253:{}", 16 + n);
                        t.partition("vdb", &format!("vdb{n}"), &devno, n, start, size, &[]);
                    }
                }
                mkfs_leaves(&t, &l, c);
                // The top level mounted, and whatever takes it off again.
                if tool == Some("mount") && all.contains(&top) {
                    let at = c.argv.last().unwrap();
                    t.file(
                        MOUNTS,
                        format!("40 35 0:45 / {at} rw - btrfs /dev/vdb3 rw,subvolid=5\n"),
                    );
                } else if all.contains("umount") && all.contains(top.trim_end_matches('/')) {
                    t.file(MOUNTS, "");
                }
                if all.starts_with("btrfs subvolume create ") {
                    assert_ne!(stop.get(), "killed", "load is killed here");
                    if stop.get() == "failed" {
                        return Err("this step failed".to_string());
                    }
                }
                Ok(Vec::new())
            };
            let format = || {
                let stages = [Stage::Partition, Stage::Assemble, Stage::Format];
                let a = ["--map", "vda=vdb", "--through", "format", "--commit"];
                run_with(&l, &opts_of(&a), &s, &stages, &step)
            };
            let run_it = |a: &[&str], stages: &[Stage]| {
                let a = [&["--map", "vda=vdb", "--commit"], choice, a].concat();
                run_with(again, &opts_of(&a), &s, stages, &step)
            };
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(format));
            match (how, ran) {
                ("ended", Ok((code, out, err))) => assert_eq!(code, EXIT_OK, "{out}{err}"),
                ("failed", Ok((code, out, err))) => assert!(
                    code == EXIT_FAILED && err.contains("format: this step failed"),
                    "{out}{err}"
                ),
                ("killed", Err(_)) => {}
                (_, ran) => panic!("{how}: {ran:?}"),
            }
            assert_eq!(mounted(), how == "killed", "{how}");
            stop.set("");
            let status = || {
                let a = [&["--map", "vda=vdb", "--erase", "/dev/vdb", "--json"], choice].concat();
                let (code, doc, err) = status::json_run(again, &opts_of(&a), &s);
                assert_eq!(code, EXIT_OK, "{how}: {doc}{err}");
                crate::json::parse(&doc).unwrap()
            };
            let left = |v: &Value| v.arr_at(&["open", "mounted"]).to_vec();
            let close_row = |v: &Value| {
                let rows = v.arr_at(&["stages"]).iter();
                let mut close = rows.filter(|r| r.get_str("name") == Some("close"));
                let r = close.next().unwrap();
                (r.get_str("state").map(str::to_string), r.get_str("why").map(str::to_string))
            };
            let v = status();
            assert_eq!(left(&v).len(), usize::from(how == "killed"), "{how}: {v:?}");
            if how == "killed" {
                let (state, why) = close_row(&v);
                assert_eq!(state.as_deref(), Some("not_done"), "{v:?}");
                assert_eq!(why.as_deref(), Some("still open"), "{v:?}");
                // Without close first, the partition stage names it.
                let a = ["--only", "partition", "--erase", "/dev/vdb"];
                let (code, out, err) = run_it(&a, &[Stage::Partition]);
                assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
                assert!(err.contains("`--only close` first lets go of it") && err.contains(&top), "{err}");
            }
            // Start again, as bko-rescue runs it: close, when something is
            // open, then a new partition stage over the disk.  (Close with
            // nothing open: its own end is r2rerun-1's matter.)
            let close = || run_it(&["--only", "close", "--erase", "/dev/vdb"], &[Stage::Close]);
            if left(&v).is_empty() {
                let _ = close();
            } else {
                let (code, out, err) = close();
                assert_eq!(code, EXIT_OK, "{how}: {out}{err}");
                let v = status();
                assert_eq!(left(&v), [], "{v:?}");
                assert_ne!(close_row(&v).1.as_deref(), Some("still open"), "{v:?}");
                assert_eq!(v.get_str("next"), Some("format"), "{v:?}");
                assert_eq!(v.get_bool("all_done"), Some(false), "{v:?}");
            }
            let (code, out, err) = run_it(
                &["--only", "partition", "--erase", "/dev/vdb"],
                &[Stage::Partition],
            );
            assert_eq!(code, EXIT_OK, "format {how}; Start again: {out}{err}");
            assert!(!mounted(), "{how}: the top level is still mounted");
        }
    }

    /// The same with the btrfs in a LUKS container (`ultramarine45`): the top
    /// level comes off before the container is closed, which it holds open.
    /// Mounted elsewhere too, the disk is in use, as close alone wouldn't free
    /// it.
    #[test]
    fn start_again_takes_a_top_off_before_it_closes_the_container_under_it() {
        let l = corpus_layout("ultramarine45");
        let top = super::super::commands::btrfs_top("bc000000-0000-4000-8000-000000000008");
        let (t, _) = blank_rescue("load-exec-luks-top", 67_108_864);
        let s = umounting(&t, &top);
        t.file("/dev/vdb", written_gpt(&l, "vda"));
        let vda = l.disk("vda").unwrap();
        for p in &vda.parts {
            let n = p.number;
            t.partition("vdb", &format!("vdb{n}"), &format!("253:{}", 16 + n), n, p.start_lba, p.sectors, &[]);
        }
        let ready = super::super::target::prepare(&l, &opts_of(&["--map", "vda=vdb"]), &s);
        let m = ready.mapping;
        // The partition stage's record that load wrote this table.
        let wrote = super::super::target::table_record_text(&l, vda, ready.system.disk("vdb").unwrap(), &s);
        t.file(&super::super::target::table_record("vdb"), wrote);
        let built = super::super::commands::build(&l, &opts_of(&["--map", "vda=vdb"]), &m);
        let node = built.made.iter().map(|(_, n)| n).find(|n| n.starts_with("/dev/mapper/")).unwrap().clone();
        let name = node.rsplit('/').next().unwrap();
        let crypt = vda.parts.iter().find(|p| {
            l.content(&p.name).and_then(|c| c.get_str("type")) == Some("crypto_LUKS")
        });
        let holder = format!("/sys/block/vdb/vdb{}/holders/dm-0", crypt.unwrap().number);
        t.disk("dm-0", "252:0", &vec![0u8; 65536], 512)
            .file("/sys/block/dm-0/dm/name", format!("{name}\n"))
            .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{}-{name}\n", "0".repeat(32)))
            .file(&holder, "")
            .file(&format!("/sys/block/dm-0/slaves/vdb{}", crypt.unwrap().number), "")
            .file(&node, "");
        let mark = status::restore_mark_text(&l, &m);
        t.file(&status::unfinished_marker(Stage::Format), mark);
        let line = |at: &str| format!("40 35 0:45 / {at} rw - btrfs {node} rw,subvolid=5\n");
        let ran = RefCell::new(Vec::new());
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            let all = c.argv.join(" ");
            if all.contains("cryptsetup close") {
                assert!(!s.read(MOUNTS).unwrap().contains(&top), "{all}");
                for p in [&node, &holder] {
                    std::fs::remove_file(t.p(p)).unwrap();
                }
                std::fs::remove_dir_all(t.p("/sys/block/dm-0")).unwrap();
            }
            ran.borrow_mut().push(all);
            Ok(Vec::new())
        };
        let run_it = |stage: Stage| {
            let a = ["--map", "vda=vdb", "--erase", "/dev/vdb", "--only", stage.name(), "--commit"];
            run_with(&l, &opts_of(&a), &s, &[stage], &step)
        };
        for (mounts, says) in [
            (line(&top) + &line("/mnt/old"), format!("the target is in use (dm-0 ({name}) is mounted at /mnt/old); refused")),
            (line(&top), "`--only close` first lets go of it".to_string()),
        ] {
            t.file(MOUNTS, mounts);
            let (code, out, err) = run_it(Stage::Partition);
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
            assert!(err.contains(&says), "{says}: {err}");
        }
        let (code, out, err) = run_it(Stage::Close);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(ran.borrow().iter().any(|c| c.contains("cryptsetup close")), "{ran:?}");
        assert_eq!(s.read(MOUNTS).as_deref().map(str::trim), Some(""));
        let (code, out, err) = run_it(Stage::Partition);
        assert!(code != EXIT_PLAN_PROBLEMS && !err.contains("in use"), "{out}{err}");
    }

    /// Assemble run again takes down what an earlier attempt of it opened, the
    /// last first, but not what was open before that: another run's array, or
    /// somebody's.  A volume group's labels go, open or not.
    #[test]
    fn an_assemble_stage_run_again_leaves_open_what_was() {
        let l = corpus_layout("debian13-stack");
        let m = super::super::target::Mapping {
            pairs: vec![("vda".into(), "vdc".into()), ("vdb".into(), "vdd".into())],
            ..Default::default()
        };
        let built = super::super::commands::build(&l, &opts_of(&[]), &m);
        let undone = |was: &[&str], open: &[&str]| {
            let ran = std::cell::RefCell::new(Vec::new());
            let step =
                |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys, _: &mut Events<'_>, _: &At| {
                    let w = c.argv.join(" ");
                    let what = [
                        "--stop /dev/md/0",
                        "--stop /dev/md/1",
                        "cryptsetup close md1_crypt",
                        "--activate n host-1-vg",
                        "wipefs --all --types LVM2_member",
                    ];
                    ran.borrow_mut()
                        .push(what.into_iter().find(|x| w.contains(x)));
                    Ok(Vec::new())
                };
            let was: Vec<String> = was.iter().map(|x| (*x).to_string()).collect();
            let is_open = |n: &str| open.contains(&n);
            let never = || false;
            let ev = &mut Events::none(&never);
            undo_assemble(&built, &was, &is_open, &step, &Sys::host(), ev, &mut None);
            ran.into_inner()
                .into_iter()
                .map(Option::unwrap)
                .collect::<Vec<_>>()
        };
        let (md0, md1, crypt) = ("/dev/md/0", "/dev/md/1", "/dev/mapper/md1_crypt");
        let group = ["--activate n host-1-vg", "wipefs --all --types LVM2_member"];
        let all = [
            "cryptsetup close md1_crypt",
            "--stop /dev/md/1",
            "--stop /dev/md/0",
        ];
        assert_eq!(undone(&[], &[md0, md1, crypt]), [&group[..], &all].concat());
        assert_eq!(undone(&[], &[md1]), [&group[..], &all[1..2]].concat());
        assert_eq!(
            undone(&[md1, crypt], &[md0, md1, crypt]),
            [&group[..], &all[2..]].concat()
        );
    }

    /// Audit exec-1 as the VM re-run found it: Tumbleweed's format stage
    /// stopped just before `btrfs subvolume set-default`, its btrfs top
    /// level still mounted in RUN_DIR.  Status shows format not done, the
    /// same `--through format` runs it again, first taking off the top
    /// level that attempt left mounted (mkfs.btrfs refuses a mounted
    /// device), and ends done.  A format stage that ended is still skipped
    /// as done: a legitimate rerun is as before.
    #[test]
    fn a_format_stage_run_again_takes_off_what_it_left_mounted() {
        use crate::sys::FakeRunner;
        let l = corpus_layout("tumbleweed");
        let table = {
            let mut s = vec![0u8; 512];
            s[440..444].copy_from_slice(&0xbc00_0001u32.to_le_bytes());
            for (slot, boot, kind, start, n) in [
                (0, 0x80, 0x83, 2048, 2_097_152),
                (1, 0, 0x82, 2_099_200, 4_194_304),
                (2, 0, 0x83, 6_293_504, 27_260_928),
            ] {
                crate::parttable::build::mbr_entry(&mut s, slot, boot, kind, start, n);
            }
            s
        };
        let top = super::super::commands::btrfs_top("bc000000-0000-4000-8000-000000000004");
        let (t, _) = blank_rescue("load-exec-format-again", 33_554_432);
        let runner = FakeRunner::default();
        let calls = runner.calls.clone();
        let s = Sys::new(t.root(), Box::new(runner), true);
        let fail = Cell::new(true);
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            let tool = c.argv.first().map(String::as_str);
            let all = c.argv.join(" ");
            if tool == Some("sfdisk") {
                t.file("/dev/vdb", &table);
                for (n, start, size) in [
                    (1, 2048, 2_097_152),
                    (2, 2_099_200, 4_194_304),
                    (3, 6_293_504, 27_260_928),
                ] {
                    let devno = format!("253:{}", 16 + n);
                    t.partition("vdb", &format!("vdb{n}"), &devno, n, start, size, &[]);
                }
            }
            mkfs_leaves(&t, &l, c);
            if tool == Some("mount") && all.contains(&top) {
                t.file(
                    "/proc/self/mountinfo",
                    format!("40 35 0:45 / {top} rw - btrfs /dev/vdb3 rw,subvolid=5\n"),
                );
            } else if all == format!("umount {top}") {
                t.file("/proc/self/mountinfo", "");
            }
            if fail.get() && all.starts_with("btrfs subvolume set-default ") {
                return Err("stopped".to_string());
            }
            Ok(Vec::new())
        };
        let a = opts_of(&["--map", "vda=vdb", "--through", "format", "--commit"]);
        let stages = [Stage::Partition, Stage::Assemble, Stage::Format];
        let format_row = || {
            status::rows(&l, &opts_of(&["--map", "vda=vdb"]), &s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Format)
                .map(|r| (r.1, r.2))
                .unwrap()
        };
        let (code, out, err) = run_with(&l, &a, &s, &stages, &step);
        assert_eq!(code, EXIT_FAILED, "{out}{err}");
        let (st, why) = format_row();
        assert_eq!(st, State::Partly, "{why}");
        assert!(why.contains("stopped or failed"), "{why}");
        assert!(t.p(&status::unfinished_marker(Stage::Format)).exists());
        // The same command again: format runs, after the umount.
        fail.set(false);
        let (code, out, err) = run_with(&l, &a, &s, &stages, &step);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(heads(&out).contains(&"# ---- format ----".to_string()), "{out}");
        assert!(
            calls.borrow().iter().any(|c| *c == format!("umount {top}")),
            "{:?}",
            calls.borrow()
        );
        assert!(!t.p(&status::unfinished_marker(Stage::Format)).exists());
        assert_eq!(format_row().0, State::Done);
        // Control: once it ended, it's done, and skipped.
        let n = calls.borrow().len();
        let (code, out, err) = run_with(&l, &a, &s, &stages, &step);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(
            heads(&out).contains(&"# ---- format: done already".to_string()),
            "{out}"
        );
        assert!(
            !calls.borrow()[n..].iter().any(|c| c.starts_with("umount ")),
            "{:?}",
            calls.borrow()
        );
    }

    /// A restored tree whose layout has a read-only subvolume, so that the
    /// boot stage mounts the btrfs's top level for its flag, and the kernel's
    /// mounts: LEFT, the tops that a killed run left, over the tree's.  As the
    /// kernel does, `mount` refuses the same file system at the same place
    /// again; `umount` takes the last of them off, unless BUSY is in it.
    struct Tops {
        t: Tree,
        s: Sys,
        lay: Layout,
        calls: std::rc::Rc<RefCell<Vec<String>>>,
        ran: RefCell<Vec<String>>,
    }

    const TOP: &str = "/run/bko-holt/btrfs/b7b7b7b7-0000-4000-8000-000000000003";
    const KEYS: &str = "/run/bko-holt/keystore";
    const PROBER: &str = "/mnt/bko-target/usr/bin/os-prober";
    const MOUNTS: &str = "/proc/self/mountinfo";

    impl Tops {
        fn new(name: &str, left: &[(&str, &str)], busy: &'static str) -> Self {
            use crate::sys::FakeRunner;
            let (t, _, l) = restored(name, "/usr/sbin/rustic-bko");
            for p in ["rustic-bko", "grub-install", "update-grub", "update-initramfs"] {
                t.file(&format!("/usr/sbin/{p}"), "");
            }
            t.bko_holt();
            with_filesystems(&t);
            let ro = l.replace(r#""path": "<FS_TREE>/@rootfs", "readonly": false"#, r#""path": "<FS_TREE>/@rootfs", "readonly": true"#);
            assert_ne!(l, ro);
            let info = t.p(MOUNTS);
            let mut mounts = std::fs::read_to_string(&info).unwrap();
            for (dev, at) in left {
                mounts += &format!("40 35 0:45 / {at} rw - btrfs {dev} rw,subvolid=5\n");
            }
            t.file(MOUNTS, mounts);
            let mut runner = FakeRunner::default()
                .with("/usr/sbin/rustic-bko --version", "rustic 0.12.0+backotter.4\n");
            for (_, at) in left {
                runner = if *at == busy {
                    runner.exits(&format!("umount {at}"), 32)
                } else {
                    runner.with(&format!("umount {at}"), "")
                };
            }
            runner.act = Some(std::rc::Rc::new(move |c: &str, _: &[(&str, &str)]| {
                if let Some(at) = c.strip_prefix("umount ").filter(|at| *at != busy) {
                    umounted(&info, at);
                }
            }));
            let calls = runner.calls.clone();
            let s = Sys::new(t.root(), Box::new(runner), true);
            Self { t, s, lay: layout_of(&ro), calls, ran: RefCell::default() }
        }

        /// STAGE run by itself.
        fn run(&self, stage: Stage) -> (u8, String, String) {
            let info = self.t.p(MOUNTS);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                let at = c.argv.last().cloned().unwrap_or_default();
                self.ran.borrow_mut().push(c.argv.join(" "));
                assert!(!self.mounted().iter().any(|a| a == PROBER), "{c:?}");
                match c.argv.first().map_or("", String::as_str) {
                    "mount" if at == TOP => {
                        let mut now = std::fs::read_to_string(&info).unwrap();
                        let line = format!(" / {TOP} rw - btrfs /dev/vdb3 ");
                        if now.contains(&line) {
                            return Err(format!("mount: {TOP}: /dev/vdb3 already mounted on {TOP}."));
                        }
                        now += &format!("41 35 0:45{line}rw\n");
                        std::fs::write(&info, now).unwrap();
                    }
                    "umount" if at == TOP => umounted(&info, TOP),
                    _ if closes_the_tree(c) => {
                        // What is under a top level can't be closed before it.
                        assert!(!self.left().iter().any(|a| a == TOP || a == KEYS), "{:?}", self.left());
                        let now = std::fs::read_to_string(&info).unwrap();
                        let rest = now.lines().filter(|l| !l.contains(" /mnt/bko-target"));
                        std::fs::write(&info, rest.map(|l| format!("{l}\n")).collect::<String>()).unwrap();
                    }
                    _ => {}
                }
                Ok(Vec::new())
            };
            let mut a = vec!["--map", "vda=vdb", "--only", stage.name(), "--commit"];
            if stage == Stage::Restore {
                a.extend(["--repo", "/srv/r", "--password-file", "/k/pw"]);
            }
            run_with(&self.lay, &opts_of(&a), &self.s, &[stage], &step)
        }

        /// What is mounted under `RUN_DIR`.
        fn left(&self) -> Vec<String> {
            let mut all = self.mounted();
            all.retain(|a| a.starts_with(RUN_DIR));
            all
        }

        fn mounted(&self) -> Vec<String> {
            let now = std::fs::read_to_string(self.t.p(MOUNTS)).unwrap();
            let at = now.lines().filter_map(|l| l.split(' ').nth(4));
            at.map(str::to_string).collect()
        }

        fn umounts(&self) -> Vec<String> {
            let calls = self.calls.borrow();
            calls.iter().filter(|c| c.starts_with("umount")).cloned().collect()
        }
    }

    /// The last mount at AT gone from the mountinfo file INFO.
    fn umounted(info: &std::path::Path, at: &str) {
        let now = std::fs::read_to_string(info).unwrap();
        let mut lines: Vec<&str> = now.lines().collect();
        if let Some(i) = lines.iter().rposition(|l| l.split(' ').nth(4) == Some(at)) {
            lines.remove(i);
        }
        std::fs::write(info, lines.join("\n") + "\n").unwrap();
    }

    /// A boot stage killed while it had a btrfs top level mounted (found with
    /// microos, killed in `transactional::hc_script`): run again, it takes
    /// that off before its first command, mounted twice or from another
    /// device too, and mounts its own.  Another layout's stays, and a run
    /// with nothing left there unmounts nothing first.  So with true over
    /// os-prober, which a boot stage leaves that failed in grub-mkconfig
    /// (`HoltTest1`'s t7: true came out with os-prober's access time).
    #[test]
    fn a_boot_stage_run_again_takes_off_the_top_it_left_mounted() {
        let other = "/run/bko-holt/btrfs/bc000000-0000-4000-8000-000000000004";
        let beside = "/mnt/bko-target/usr/bin/os-prober.old";
        let own = format!("umount {TOP}");
        for (name, left, off) in [
            ("none", &[][..], &[][..]),
            ("once", &[("/dev/vdb3", TOP)][..], &[TOP][..]),
            ("twice", &[("/dev/vdc1", TOP), ("/dev/vdb3", other), ("/dev/vdb3", TOP)], &[TOP, TOP]),
            ("prober", &[("/dev/vdb3", PROBER), ("/dev/vdb3", beside)], &[PROBER]),
            ("prober-twice", &[("/dev/vdb3", PROBER), ("/dev/vdb3", TOP), ("/dev/vdb3", PROBER)], &[PROBER, TOP, PROBER]),
        ] {
            let r = Tops::new(&format!("load-exec-boot-top-{name}"), left, "");
            let (code, out, err) = r.run(Stage::Boot);
            assert_eq!(code, EXIT_OK, "{name}: {out}{err}");
            let want: Vec<String> = off.iter().map(|at| format!("umount {at}")).collect();
            assert_eq!(r.umounts(), want, "{name}");
            assert!(r.ran.borrow().contains(&own), "{name}: {:?}", r.ran);
            for at in [other, beside] {
                let is_at = |a: &&String| *a == at;
                let stays = left.iter().filter(|(_, x)| *x == at).count();
                assert_eq!(r.mounted().iter().filter(is_at).count(), stays, "{name}: {at}");
            }
            assert!(!r.mounted().iter().any(|a| a == TOP || a == PROBER), "{name}");
        }
    }

    /// The restore stage too takes off a top level that is there as it
    /// begins, and true over os-prober: the archiver would write os-prober's
    /// contents into it.  (This layout has no shared snapshots, for which it
    /// mounts a top level itself.)
    #[test]
    fn a_restore_stage_run_again_takes_off_the_top_it_left_mounted() {
        let left = [("/dev/vdb3", PROBER), ("/dev/vdb3", TOP)];
        let r = Tops::new("load-exec-restore-top", &left, "");
        let (code, out, err) = r.run(Stage::Restore);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert_eq!(r.umounts(), [format!("umount {TOP}"), format!("umount {PROBER}")]);
        assert!(r.left().is_empty());
    }

    /// So does close, before its own commands, whichever stage was killed, and
    /// format's keystore with it, the last mounted first.  With nothing left
    /// there, what it runs is the plan's commands alone; a dry run changes
    /// nothing.
    #[test]
    fn close_takes_off_what_a_killed_run_left_mounted() {
        let other = "/run/bko-holt/btrfs/bc000000-0000-4000-8000-000000000004";
        let tops = |r: &Tops| {
            let (code, doc, err) = status::json_run(&r.lay, &opts_of(&["--map", "vda=vdb", "--json"]), &r.s);
            assert_eq!(code, EXIT_OK, "{doc}{err}");
            let v = crate::json::parse(&doc).unwrap();
            let open = v.arr_at(&["open", "mounted"]).iter().filter_map(Value::as_str);
            open.filter(|a| a.starts_with(RUN_DIR)).map(str::to_string).collect::<Vec<_>>()
        };
        let mut as_ever = Vec::new();
        for (name, left, off) in [
            ("none", &[][..], &[][..]),
            ("another", &[("/dev/vdb3", other)][..], &[][..]),
            ("top", &[("/dev/vdb3", TOP)][..], &[TOP][..]),
            ("keys", &[("/dev/vdb1", KEYS)][..], &[KEYS][..]),
            ("both", &[("/dev/vdb3", TOP), ("/dev/vdb3", other), ("/dev/vdb1", KEYS), ("/dev/vdb3", TOP)][..], &[TOP, KEYS, TOP][..]),
            ("prober", &[("/dev/vdb3", PROBER)][..], &[PROBER][..]),
        ] {
            let r = Tops::new(&format!("load-exec-close-{name}"), left, "");
            let info = r.s.read(MOUNTS);
            let mut open: Vec<&str> = off.to_vec();
            open.retain(|at| *at != PROBER);
            open.sort_unstable();
            open.dedup();
            assert_eq!(tops(&r), open, "{name}");

            let dry = ["--map", "vda=vdb", "--only", "close"];
            let none: Runner<'_> = &|c, _, _| panic!("{c:?}");
            let (code, out, err) = run_with(&r.lay, &opts_of(&dry), &r.s, &[Stage::Close], none);
            assert_eq!(code, EXIT_OK, "{name}: {out}{err}");
            assert!(r.umounts().is_empty() && r.s.read(MOUNTS) == info, "{name}");

            let (code, out, err) = r.run(Stage::Close);
            assert_eq!(code, EXIT_OK, "{name}: {out}{err}");
            let want: Vec<String> = off.iter().map(|at| format!("umount {at}")).collect();
            assert_eq!(r.umounts(), want, "{name}");
            let stays = left.iter().filter(|(_, at)| *at == other).count();
            assert_eq!(r.left(), vec![other; stays], "{name}");
            assert!(tops(&r).is_empty(), "{name}");
            if name == "none" {
                as_ever.clone_from(&r.ran.borrow());
                let m = super::super::target::prepare(&r.lay, &opts_of(&dry), &r.s).mapping;
                let built = super::super::commands::build(&r.lay, &opts_of(&dry), &m);
                let plan = built.stage(Stage::Close).iter().filter(|c| !c.is_note());
                assert_eq!(as_ever, plan.map(|c| c.argv.join(" ")).collect::<Vec<_>>());
            }
            assert_eq!(*r.ran.borrow(), as_ever, "{name}");
        }
    }

    /// `umount` sees only open files and working directories: a command of the
    /// killed run that lives on, and has the top level only in its arguments,
    /// stops the stage before anything is unmounted, by its name.  Not load
    /// itself or what started it, nor one that names another path.
    #[test]
    fn a_command_of_a_killed_run_that_names_the_top_stops_the_stage() {
        let me = std::process::id();
        for (name, args, stops) in [
            ("sub", format!("/usr/bin/rustic-bko\0restore\0--exact\0ab:/s\0{TOP}/@snap\0"), true),
            ("top", format!("/usr/bin/rustic-bko\0{TOP}"), true),
            ("script", format!("sh\0-c\0btrfs property set -ts '{TOP}' ro true\0"), true),
            ("option", format!("rustic-bko\0--clone-from\0ab:/s={TOP}/@\0"), true),
            ("longer", format!("rustic-bko\0restore\0{TOP}-2/@snap\0{TOP}0\0"), false),
            ("elsewhere", format!("rustic-bko\0restore\0/srv{TOP}/@snap\0"), false),
            ("another", "rustic-bko\0restore\0/mnt/bko-target\0".into(), false),
            ("ended", String::new(), false),
        ] {
            for stage in [Stage::Boot, Stage::Restore, Stage::Close] {
                let r = Tops::new(&format!("load-exec-top-{name}-{}", stage.name()), &[("/dev/vdb3", TOP)], "");
                // Load, by a shell in a program with odd words in its name.
                r.t.file(&format!("/proc/{me}/cmdline"), format!("bko-holt\0{TOP}\0"))
                    .file(&format!("/proc/{me}/stat"), format!("{me} (bko-holt) S 77 1 1"))
                    .file("/proc/77/cmdline", format!("sh\0-c\0bko-holt load; ls {TOP}\0"))
                    .file("/proc/77/stat", "77 (a) S 1 (b) S 78 1 1")
                    .file("/proc/78/cmdline", format!("ssh\0{TOP}\0"))
                    .file("/proc/4242/cmdline", &args);
                let (code, _, err) = r.run(stage);
                if stops {
                    assert_eq!(code, EXIT_FAILED, "{name}");
                    let who = format!("4242 ({})", if name == "script" { "sh" } else { "rustic-bko" });
                    assert!(err.contains(&who) && err.matches('(').count() < 3, "{err}");
                    assert!(r.umounts().is_empty() && r.ran.borrow().is_empty());
                    assert_eq!(r.left(), [TOP]);
                } else {
                    assert_eq!(code, EXIT_OK, "{name}: {err}");
                    assert_eq!(r.umounts(), [format!("umount {TOP}")], "{name}");
                }
            }
        }
    }

    /// Under --json either is a `failed` event of no step (holt-json.md): no
    /// number, program or arguments, the reason in its text, then `end`.
    #[test]
    fn a_top_that_stays_is_a_failed_event_of_no_step() {
        let whys = [(TOP, "umount failed (exit status 32)"), ("", "4242 (rustic-bko)")];
        for ((busy, why), stage) in whys.into_iter().flat_map(|w| [(w, Stage::Boot), (w, Stage::Close)]) {
            let r = Tops::new(&format!("load-exec-top-json-{}-{}", stage.name(), busy.len()), &[("/dev/vdb3", TOP)], busy);
            if busy.is_empty() {
                r.t.file("/proc/4242/cmdline", format!("rustic-bko\0{TOP}\0"));
            }
            let a = ["--map", "vda=vdb", "--only", stage.name(), "--commit", "--json"];
            let none: Step<'_> = &|c, _, _, _, _| panic!("{c:?}");
            let (code, evs, err) = events_with(&r.lay, &a, &r.s, &[stage], none, &|| false);
            assert_eq!(code, EXIT_FAILED, "{err}");
            assert_order(&evs);
            let [f] = &of_kind(&evs, "failed")[..] else {
                panic!("{evs:?}")
            };
            for k in ["n", "program", "argv", "status", "signal"] {
                assert_eq!(f.get(k), Some(&Value::Null), "{k}: {f:?}");
            }
            assert_eq!((f.get_str("stage"), f.get_str("code")), (Some(stage.name()), Some("cmd_failed")));
            assert!(f.get_str("text").is_some_and(|t| t.contains(TOP) && t.contains(why)), "{f:?}");
        }
    }

    /// One that is in use stays, never taken off lazily: the stage says so,
    /// and has run nothing and changed no mark.
    #[test]
    fn a_top_left_mounted_and_in_use_stops_the_stage() {
        for stage in [Stage::Boot, Stage::Restore, Stage::Close] {
            let name = format!("load-exec-top-busy-{}", stage.name());
            let r = Tops::new(&name, &[("/dev/vdb3", TOP)], TOP);
            let marks = [status::boot_marker(), status::boot_started_marker(), status::restore_done_marker()];
            for m in &marks {
                r.t.file(m, "as it was");
            }
            let (code, _, err) = r.run(stage);
            assert_eq!(code, EXIT_FAILED, "{err}");
            assert!(err.contains(&format!("{}: {TOP}: an earlier run left it mounted", stage.name())) && err.contains("umount failed (exit status 32)"), "{err}");
            assert_eq!(r.umounts(), [format!("umount {TOP}")]);
            assert!(r.ran.borrow().is_empty(), "{:?}", r.ran);
            assert_eq!(r.left(), [TOP]);
            for m in &marks {
                assert_eq!(r.s.read(m).as_deref(), Some("as it was"), "{m}");
            }
        }
    }

    /// Audit exec-3, partition half, without --erase (the target was
    /// blank): the stage stopped between sfdisk and the protective MBR's
    /// active flag runs again on the same command, in text mode and under
    /// --json, and isn't refused for the table its own first attempt
    /// wrote (the erase gate let that one through).  The same command once
    /// it ended skips it, as before.
    #[test]
    fn a_partition_stage_run_again_needs_no_erase_for_its_own_table() {
        let l = corpus_layout("rocky10-lvm");
        for json in [false, true] {
            let (t, s) = blank_rescue("load-exec-pmbr-again", 33_554_432);
            let mut a = vec!["--map", "vda=vdb", "--through", "partition", "--commit"];
            if json {
                a.push("--json");
            }
            let a = opts_of(&a);
            let fail = Cell::new(true);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                if c.argv.first().is_some_and(|p| p == "sfdisk") {
                    t.file("/dev/vdb", written_gpt(&l, "vda"));
                }
                if c.argv.join(" ").contains("seek=446") {
                    if fail.get() {
                        return Err("stopped".to_string());
                    }
                    let mut disk = std::fs::read(t.p("/dev/vdb")).unwrap();
                    disk[446] = 0x80;
                    t.file("/dev/vdb", disk);
                }
                Ok(Vec::new())
            };
            let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &step);
            assert_eq!(code, EXIT_FAILED, "{json}: {out}{err}");
            fail.set(false);
            let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &step);
            assert_eq!(code, EXIT_OK, "{json}: {out}{err}");
            assert_eq!(std::fs::read(t.p("/dev/vdb")).unwrap()[446], 0x80, "{json}");
            assert!(!t.p(&status::unfinished_marker(Stage::Partition)).exists());
            let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &step);
            assert_eq!(code, EXIT_OK, "{json}: {out}{err}");
            if !json {
                assert!(
                    heads(&out).contains(&"# ---- partition: done already".to_string()),
                    "{out}"
                );
            }
        }
    }

    /// Audit exec-3, Batch 6 concern 2: the partition stage stopped part
    /// way on vdb, then within the session another, used disk came up as
    /// vdb.  The rerun without --erase writes nothing:
    /// - with a serial: a disk whose serial differs.  Carrying this
    ///   layout's table (a clone, or the source's own disk), its partition
    ///   row reads done: text mode skips it, as before batch 6 (with
    ///   --through past it, the erase gate refuses the format stage), and
    ///   --json refuses it (`erase_required`); with another table, both
    ///   refuse it;
    /// - with none: a disk that isn't blank and doesn't carry this
    ///   layout's table is refused.
    ///
    /// The same disk with its serial runs again (text and --json), as the
    /// serial-less one does in the test above.
    #[test]
    fn audit_exec3_another_disk_under_the_same_name_is_not_wiped_without_erase() {
        use crate::parttable::build::{GptSpec, write_gpt};
        let l = corpus_layout("rocky10-lvm");
        let other_gpt = {
            let mut img = vec![0u8; 1 << 20];
            let spec = GptSpec {
                disk_guid: "0b0b0b0b-0000-4000-8000-000000000001",
                parts: vec![(
                    "0fc63daf-8483-4772-8e79-3d69d8477de4",
                    "0b0b0b0b-0000-4000-8000-000000000002",
                    2048,
                    4095,
                    0,
                    "",
                )],
            };
            write_gpt(&mut img, 512, &spec);
            img
        };
        // (serial at the first attempt, serial and disk at the rerun,
        // whether the rerun runs the stage again, its exit in text mode and
        // under --json)
        let refused = (EXIT_PLAN_PROBLEMS, EXIT_PLAN_PROBLEMS);
        let cases: [(Option<&str>, Option<&str>, Vec<u8>, bool, (u8, u8)); 4] = [
            (
                Some("NEW1"),
                Some("OTHER1"),
                written_gpt(&l, "vda"),
                false,
                (EXIT_OK, EXIT_PLAN_PROBLEMS),
            ),
            (
                Some("NEW1"),
                Some("OTHER1"),
                other_gpt.clone(),
                false,
                refused,
            ),
            (None, None, other_gpt.clone(), false, refused),
            (
                Some("NEW1"),
                Some("NEW1"),
                Vec::new(),
                true,
                (EXIT_OK, EXIT_OK),
            ),
        ];
        for (i, (first, then, disk, goes_on, exits)) in cases.into_iter().enumerate() {
            for json in [false, true] {
                let exit = if json { exits.1 } else { exits.0 };
                let (t, s) = blank_rescue("load-exec-pmbr-other", 33_554_432);
                if let Some(n) = first {
                    t.file("/sys/block/vdb/device/serial", format!("{n}\n"));
                }
                let mut a = vec!["--map", "vda=vdb", "--through", "partition", "--commit"];
                if json {
                    a.push("--json");
                }
                let a = opts_of(&a);
                let fail = Cell::new(true);
                let ran = RefCell::new(Vec::new());
                let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                    ran.borrow_mut().push(c.argv.join(" "));
                    if c.argv.first().is_some_and(|p| p == "sfdisk") {
                        t.file("/dev/vdb", written_gpt(&l, "vda"));
                    }
                    if c.argv.join(" ").contains("seek=446") {
                        if fail.get() {
                            return Err("stopped".to_string());
                        }
                        let mut disk = std::fs::read(t.p("/dev/vdb")).unwrap();
                        disk[446] = 0x80;
                        t.file("/dev/vdb", disk);
                    }
                    Ok(Vec::new())
                };
                let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &step);
                assert_eq!(code, EXIT_FAILED, "{i} {json}: {out}{err}");
                assert!(t.p(&status::unfinished_marker(Stage::Partition)).exists());
                // Another disk under the same name (or, for the control,
                // the same one as the stop left it).
                if !disk.is_empty() {
                    t.file("/dev/vdb", disk.as_slice());
                }
                match then {
                    Some(n) => {
                        t.file("/sys/block/vdb/device/serial", format!("{n}\n"));
                    }
                    None => {
                        let _ = std::fs::remove_file(t.p("/sys/block/vdb/device/serial"));
                    }
                }
                fail.set(false);
                ran.borrow_mut().clear();
                let before = std::fs::read(t.p("/dev/vdb")).unwrap();
                let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &step);
                assert_eq!(code, exit, "{i} {json}: {out}{err}");
                if goes_on {
                    assert_eq!(std::fs::read(t.p("/dev/vdb")).unwrap()[446], 0x80);
                } else {
                    if exit == EXIT_PLAN_PROBLEMS {
                        assert!(
                            format!("{out}{err}").contains("--erase /dev/vdb"),
                            "{i} {json}: {out}{err}"
                        );
                    } else if !json {
                        assert!(
                            heads(&out).contains(&"# ---- partition: done already".to_string()),
                            "{i}: {out}"
                        );
                    }
                    assert!(ran.borrow().is_empty(), "{i} {json}: {:?}", ran.borrow());
                    assert_eq!(
                        std::fs::read(t.p("/dev/vdb")).unwrap(),
                        before,
                        "{i} {json}"
                    );
                }
            }
        }
    }

    /// Audit Batch 6 re-check, exec-3 X4 and X5: the same, on the virtio
    /// disks the VM has, whose serial is the block device's own
    /// (/sys/block/vdb/serial; virtio-blk has no device/serial).  Reading
    /// device/serial alone, the mark named every virtio disk `serial=
    /// wwid=`, and a disk carrying the layout's table passed the "neither
    /// a serial nor a WWID" rule: an earlier restore's disk swapped in
    /// was wiped without --erase, under --json too (origin/main refuses
    /// it: `erase_required`).  Now:
    /// - virtio serial NEW1, then OTHER1 on a disk with the layout's table
    ///   and a filesystem: text mode skips partition as done (as before
    ///   batch 6), --json refuses it; nothing runs;
    /// - no serial at all, the same disk swapped in: refused in both
    ///   modes, since it holds a filesystem (no longer only "carries the
    ///   layout's table");
    /// - the controls: virtio serial NEW1 again on the disk as the stop
    ///   left it, and no serial on the disk as the stop left it (the
    ///   layout's table and nothing on it), run again without --erase.
    #[test]
    fn audit_b6_recheck_exec3_virtio_serial_and_a_used_disk_with_the_layouts_table() {
        let l = corpus_layout("rocky10-lvm");
        let last = l
            .disk("vda")
            .unwrap()
            .parts
            .iter()
            .max_by_key(|p| p.number)
            .unwrap()
            .clone();
        // An earlier restore's disk: the layout's table, and an ext4 on
        // its last partition, which the kernel shows as vdb3.
        let used = |t: &Tree| {
            t.file("/dev/vdb", written_gpt(&l, "vda"));
            t.partition(
                "vdb",
                &format!("vdb{}", last.number),
                "253:19",
                last.number,
                last.start_lba,
                last.sectors,
                &[],
            );
            t.file(
                &format!("/dev/vdb{}", last.number),
                with_uuid(
                    crate::probe::ext::sample::image(0, 0, 0, "precious"),
                    1024 + 104,
                    "1aae4b59-0000-4000-8000-0000000000aa",
                ),
            );
        };
        // (serial at the first attempt, serial at the rerun, a used disk
        // swapped in, whether the rerun runs the stage again, its exit in
        // text mode and under --json)
        type Case = (
            Option<&'static str>,
            Option<&'static str>,
            bool,
            bool,
            (u8, u8),
        );
        let cases: [Case; 4] = [
            (
                Some("NEW1"),
                Some("OTHER1"),
                true,
                false,
                (EXIT_OK, EXIT_PLAN_PROBLEMS),
            ),
            (
                None,
                None,
                true,
                false,
                (EXIT_PLAN_PROBLEMS, EXIT_PLAN_PROBLEMS),
            ),
            (Some("NEW1"), Some("NEW1"), false, true, (EXIT_OK, EXIT_OK)),
            (None, None, false, true, (EXIT_OK, EXIT_OK)),
        ];
        for (i, (first, then, swap, goes_on, exits)) in cases.into_iter().enumerate() {
            for json in [false, true] {
                let exit = if json { exits.1 } else { exits.0 };
                let (t, s) = blank_rescue("load-exec-pmbr-virtio", 33_554_432);
                if let Some(n) = first {
                    t.file("/sys/block/vdb/serial", format!("{n}\n"));
                }
                let mut a = vec!["--map", "vda=vdb", "--through", "partition", "--commit"];
                if json {
                    a.push("--json");
                }
                let a = opts_of(&a);
                let fail = Cell::new(true);
                let ran = RefCell::new(Vec::new());
                let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                    ran.borrow_mut().push(c.argv.join(" "));
                    if c.argv.first().is_some_and(|p| p == "sfdisk") {
                        t.file("/dev/vdb", written_gpt(&l, "vda"));
                    }
                    if c.argv.join(" ").contains("seek=446") {
                        if fail.get() {
                            return Err("stopped".to_string());
                        }
                        let mut disk = std::fs::read(t.p("/dev/vdb")).unwrap();
                        disk[446] = 0x80;
                        t.file("/dev/vdb", disk);
                    }
                    Ok(Vec::new())
                };
                let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &step);
                assert_eq!(code, EXIT_FAILED, "{i} {json}: {out}{err}");
                let mark =
                    std::fs::read_to_string(t.p(&status::unfinished_marker(Stage::Partition)))
                        .unwrap();
                // The mark names the virtio serial.
                let want = format!("serial={} wwid=", first.unwrap_or(""));
                assert!(mark.contains(&want), "{i} {json}: {mark}");
                if swap {
                    used(&t);
                }
                match then {
                    Some(n) => {
                        t.file("/sys/block/vdb/serial", format!("{n}\n"));
                    }
                    None => {
                        let _ = std::fs::remove_file(t.p("/sys/block/vdb/serial"));
                    }
                }
                fail.set(false);
                ran.borrow_mut().clear();
                let before = std::fs::read(t.p("/dev/vdb")).unwrap();
                let fs_before = std::fs::read(t.p(&format!("/dev/vdb{}", last.number))).ok();
                let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &step);
                assert_eq!(code, exit, "{i} {json}: {out}{err}");
                if goes_on {
                    assert_eq!(
                        std::fs::read(t.p("/dev/vdb")).unwrap()[446],
                        0x80,
                        "{i} {json}"
                    );
                    continue;
                }
                if exit == EXIT_PLAN_PROBLEMS {
                    assert!(
                        format!("{out}{err}").contains("--erase /dev/vdb"),
                        "{i} {json}: {out}{err}"
                    );
                } else {
                    assert!(
                        heads(&out).contains(&"# ---- partition: done already".to_string()),
                        "{i}: {out}"
                    );
                }
                assert!(ran.borrow().is_empty(), "{i} {json}: {:?}", ran.borrow());
                assert_eq!(
                    std::fs::read(t.p("/dev/vdb")).unwrap(),
                    before,
                    "{i} {json}"
                );
                assert_eq!(
                    std::fs::read(t.p(&format!("/dev/vdb{}", last.number))).ok(),
                    fs_before,
                    "{i} {json}"
                );
            }
        }
    }

    /// BYTES written into the file of DEV at byte AT, the rest of it kept
    /// (a sparse file: a disk's far end without writing all of it).
    fn poke(t: &Tree, dev: &str, at: u64, bytes: &[u8]) {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .open(t.p(dev))
            .unwrap();
        f.seek(SeekFrom::Start(at)).unwrap();
        f.write_all(bytes).unwrap();
    }

    /// Bytes no probe takes for a filesystem, a container or a pool: raw
    /// data, or a plain dm-crypt's ciphertext.
    fn raw_data() -> Vec<u8> {
        b"raw data, no signature: precious "
            .iter()
            .copied()
            .cycle()
            .take(8192)
            .collect()
    }

    /// Audit open-findings-A entry 5 (exec-3's clone hole, A35's
    /// narrowing): the partition stage stopped part way on a disk with no
    /// serial or WWID, then another disk of the same size came up under its
    /// name, carrying the layout's table (a clone, an earlier restore's, the
    /// source's own) and content no probe recognises.  It passed the
    /// exemption (`as_partition_left_it`: the layout's table, no signature,
    /// nothing holding it), and the rerun wiped it without --erase, in text
    /// mode and under --json.  The stage zeroes each partition's first 4
    /// MiB and last 1 MiB before its sfdisk (`commands::zero_parts`), so a
    /// disk it left has zeros there: one with data there is refused now.
    /// Neighbours that still run again without --erase: the disk as the
    /// stop left it; data elsewhere in a partition (the old content the
    /// stage leaves); a disk with a serial (today's rule: the mark names
    /// it).
    #[test]
    fn audit_la5_exec3_a_serialless_clone_with_the_layouts_table_is_not_wiped_without_erase() {
        let l = corpus_layout("rocky10-lvm");
        let part = |n: u32| {
            l.disk("vda")
                .unwrap()
                .parts
                .iter()
                .find(|p| p.number == n)
                .unwrap()
                .clone()
        };
        let (p2, p3) = (part(2), part(3));
        let head3 = p3.start_lba * 512 + 4096;
        let tail2 = (p2.start_lba + p2.sectors) * 512 - 8192;
        let mid3 = p3.start_lba * 512 + (64 << 20);
        // (serial, data written after the stop at that byte, whether the
        // rerun runs the stage again, its exit in text mode and under --json)
        let refused = (false, (EXIT_PLAN_PROBLEMS, EXIT_PLAN_PROBLEMS));
        let again = (true, (EXIT_OK, EXIT_OK));
        type Case = (Option<&'static str>, Option<u64>, (bool, (u8, u8)));
        let cases: [Case; 5] = [
            (None, Some(head3), refused),
            (None, Some(tail2), refused),
            (None, Some(mid3), again),
            (None, None, again),
            (Some("NEW1"), Some(head3), again),
        ];
        for (i, (serial, at, (goes_on, exits))) in cases.into_iter().enumerate() {
            for json in [false, true] {
                let exit = if json { exits.1 } else { exits.0 };
                let (t, s) = blank_rescue("load-exec-la5-clone", 33_554_432);
                if let Some(n) = serial {
                    t.file("/sys/block/vdb/serial", format!("{n}\n"));
                }
                let mut a = vec!["--map", "vda=vdb", "--through", "partition", "--commit"];
                if json {
                    a.push("--json");
                }
                let a = opts_of(&a);
                let fail = Cell::new(true);
                let ran = RefCell::new(Vec::new());
                let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                    ran.borrow_mut().push(c.argv.join(" "));
                    if c.argv.first().is_some_and(|p| p == "sfdisk") {
                        t.file("/dev/vdb", written_gpt(&l, "vda"));
                    }
                    if c.argv.join(" ").contains("seek=446") {
                        if fail.get() {
                            return Err("stopped".to_string());
                        }
                        let mut disk = std::fs::read(t.p("/dev/vdb")).unwrap();
                        disk[446] = 0x80;
                        t.file("/dev/vdb", disk);
                    }
                    Ok(Vec::new())
                };
                let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &step);
                assert_eq!(code, EXIT_FAILED, "{i} {json}: {out}{err}");
                assert!(t.p(&status::unfinished_marker(Stage::Partition)).exists());
                // The clone: the layout's table, as the stop left it, and
                // data no probe takes for anything.
                if let Some(at) = at {
                    t.file("/dev/vdb", written_gpt(&l, "vda"));
                    poke(&t, "/dev/vdb", at, &raw_data());
                }
                fail.set(false);
                ran.borrow_mut().clear();
                let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &step);
                assert_eq!(code, exit, "{i} {json}: {out}{err}");
                if goes_on {
                    assert_eq!(
                        std::fs::read(t.p("/dev/vdb")).unwrap()[446],
                        0x80,
                        "{i} {json}"
                    );
                    continue;
                }
                assert!(
                    format!("{out}{err}").contains("--erase /dev/vdb"),
                    "{i} {json}: {out}{err}"
                );
                assert!(ran.borrow().is_empty(), "{i} {json}: {:?}", ran.borrow());
                let at = at.unwrap();
                let mut kept = vec![0u8; 8192];
                {
                    use std::os::unix::fs::FileExt;
                    let f = std::fs::File::open(t.p("/dev/vdb")).unwrap();
                    f.read_exact_at(&mut kept, at).unwrap();
                }
                assert_eq!(kept, raw_data(), "{i} {json}");
            }
        }
    }

    /// Audit open-findings-A entry 5 (regression fixes, residual 5): the
    /// partition stage ended on a disk with no serial or WWID, and its
    /// record names the disk by kernel name and size alone.  Another disk
    /// of the same size came up under that name, carrying this layout's
    /// identifiers (its GPT's disk GUID) but not its table, with a
    /// filesystem of its own: the record matched (`load_wrote`), the gate
    /// let it through, and `--only partition` wiped it without --erase, in
    /// text mode and under --json.  The gate now also wants the layout's
    /// table on such a disk (`partition_done`).  Neighbours: the same disk
    /// runs the stage again and passes the gate for the stages after it
    /// with no --erase, as before; a disk with a serial is told by it
    /// (today's rule).
    #[test]
    fn audit_la5_a_serialless_disk_swapped_in_after_the_partition_stage_is_not_wiped_without_erase()
    {
        use crate::parttable::build::{GptSpec, write_gpt};
        let l = corpus_layout("rocky10-lvm");
        let guid = l
            .disk("vda")
            .unwrap()
            .table
            .as_ref()
            .unwrap()
            .id
            .clone()
            .unwrap();
        // The layout's disk GUID, one partition of its own, and an ext4.
        let swapped = |t: &Tree| {
            let mut img = vec![0u8; 1 << 20];
            let spec = GptSpec {
                disk_guid: &guid,
                parts: vec![(
                    "0fc63daf-8483-4772-8e79-3d69d8477de4",
                    "0b0b0b0b-0000-4000-8000-000000000002",
                    2048,
                    2_099_199,
                    0,
                    "",
                )],
            };
            write_gpt(&mut img, 512, &spec);
            t.file("/dev/vdb", img);
            t.partition("vdb", "vdb1", "253:17", 1, 2048, 2_097_152, &[]);
            t.file(
                "/dev/vdb1",
                with_uuid(
                    crate::probe::ext::sample::image(0, 0, 0, "precious"),
                    1024 + 104,
                    "0b0b0b0b-0000-4000-8000-0000000000aa",
                ),
            );
        };
        // (serial at the first run, serial at the rerun, the disk swapped,
        // whether the rerun runs the stage)
        let cases: [(Option<&str>, Option<&str>, bool, bool); 4] = [
            (None, None, true, false),
            (None, None, false, true),
            (Some("NEW1"), Some("OTHER1"), true, false),
            (Some("NEW1"), Some("NEW1"), false, true),
        ];
        for (i, (first, then, swap, goes_on)) in cases.into_iter().enumerate() {
            for json in [false, true] {
                let (t, s) = blank_rescue("load-exec-la5-swap", 33_554_432);
                if let Some(n) = first {
                    t.file("/sys/block/vdb/serial", format!("{n}\n"));
                }
                let args = |only: bool| {
                    let mut a = vec!["--map", "vda=vdb", "--commit"];
                    a.extend(if only {
                        ["--only", "partition"]
                    } else {
                        ["--through", "partition"]
                    });
                    if json {
                        a.push("--json");
                    }
                    opts_of(&a)
                };
                let ran = RefCell::new(Vec::new());
                let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                    ran.borrow_mut().push(c.argv.join(" "));
                    if c.argv.first().is_some_and(|p| p == "sfdisk") {
                        let _ = std::fs::remove_dir_all(t.p("/sys/block/vdb/vdb1"));
                        let _ = std::fs::remove_file(t.p("/dev/vdb1"));
                        t.file("/dev/vdb", written_gpt(&l, "vda"));
                    }
                    if c.argv.join(" ").contains("seek=446") {
                        let mut disk = std::fs::read(t.p("/dev/vdb")).unwrap();
                        disk[446] = 0x80;
                        t.file("/dev/vdb", disk);
                    }
                    Ok(Vec::new())
                };
                let (code, out, err) = run_with(&l, &args(false), &s, &[Stage::Partition], &step);
                assert_eq!(code, EXIT_OK, "{i} {json}: {out}{err}");
                assert!(
                    t.p(&crate::load::target::table_record("vdb")).exists(),
                    "{i} {json}"
                );
                if swap {
                    swapped(&t);
                }
                match then {
                    Some(n) => {
                        t.file("/sys/block/vdb/serial", format!("{n}\n"));
                    }
                    None => {
                        let _ = std::fs::remove_file(t.p("/sys/block/vdb/serial"));
                    }
                }
                // The gate as the stages after partition meet it (under
                // --json, on every stage): the same disk passes.
                let o = opts_of(&["--map", "vda=vdb", "--only", "format", "--json"]);
                let p = crate::load::target::prepare(&l, &o, &s);
                let gate =
                    crate::load::target::erase_gate(&p.layout, &o, &p.system, &s, &p.mapping);
                ran.borrow_mut().clear();
                let before = std::fs::read(t.p("/dev/vdb")).unwrap();
                let fs_before = std::fs::read(t.p("/dev/vdb1")).ok();
                let (code, out, err) = run_with(&l, &args(true), &s, &[Stage::Partition], &step);
                if goes_on {
                    assert_eq!(code, EXIT_OK, "{i} {json}: {out}{err}");
                    assert!(
                        ran.borrow().iter().any(|c| c.starts_with("sfdisk ")),
                        "{i} {json}: {:?}",
                        ran.borrow()
                    );
                    assert!(gate.is_empty(), "{i} {json}: {gate:?}");
                    continue;
                }
                assert_eq!(code, EXIT_PLAN_PROBLEMS, "{i} {json}: {out}{err}");
                assert!(
                    format!("{out}{err}").contains("--erase /dev/vdb"),
                    "{i} {json}: {out}{err}"
                );
                assert!(ran.borrow().is_empty(), "{i} {json}: {:?}", ran.borrow());
                assert_eq!(
                    std::fs::read(t.p("/dev/vdb")).unwrap(),
                    before,
                    "{i} {json}"
                );
                assert_eq!(
                    std::fs::read(t.p("/dev/vdb1")).ok(),
                    fs_before,
                    "{i} {json}"
                );
                assert!(
                    gate.iter()
                        .any(|p| p.code == crate::load::codes::ProblemCode::EraseRequired),
                    "{i} {json}: {gate:?}"
                );
            }
        }
    }

    /// Review-today P-8 (LA5's residual): a source disk with no partition
    /// table, its target with no serial or WWID.  The partition stage ended
    /// and its record names the target by kernel name and size alone; the
    /// gate's table check (`partition_done`) has nothing to check for such
    /// a disk, so another disk of that size that came up under the name,
    /// carrying this layout's identifiers (another of its filesystems' UUID:
    /// the source's own system disk, an earlier restore's), passed the
    /// mapping (`is_ours`) and the gate, and `--only partition` wiped it
    /// without --erase, in text mode and under --json.  Now such a disk must
    /// hold nothing but the source disk's content (its type and UUID), or
    /// nothing.  Neighbours that go on without --erase: the disk as the
    /// stage left it, the disk with the swap format makes there; a disk
    /// with a serial is told by it (the rule before, unchanged), but not
    /// wiped where a restore may be on it (`anew::problems`).  A disk
    /// holding something of no UUID of the layout was refused before
    /// (`not_blank`), and still is.
    #[test]
    fn p8_a_serialless_tableless_disk_swapped_in_after_the_partition_stage_is_not_wiped_without_erase()
     {
        use crate::parttable::build::{GptSpec, write_gpt};
        use crate::probe::misc::sample::swap;
        const SIZE: usize = 64 << 20;
        let ours = swap(16, "");
        let swap_uuid = crate::probe::probe_all(&crate::bytes::MemSource(ours.clone()))[0]
            .uuid
            .clone()
            .unwrap();
        // rocky10-lvm, and vdb: no table, a swap on the whole disk.
        let l = {
            let file = format!(
                "{}/tests/corpus/rocky10-lvm/src.json",
                env!("CARGO_MANIFEST_DIR")
            );
            let mut v = crate::json::parse(&std::fs::read_to_string(file).unwrap()).unwrap();
            let mut vdb = v.at(&["storage", "disks", "0"]).unwrap().clone();
            for (k, x) in [
                ("name", Value::from("vdb")),
                ("path", Value::from("/dev/vdb")),
                ("devno", Value::from("252:16")),
                ("size_bytes", Value::from(SIZE as u64)),
                ("partition_table", Value::Null),
                ("partitions", Value::from(Vec::<Value>::new())),
                ("boot_code", Value::Null),
                ("links", Value::from(Vec::<Value>::new())),
            ] {
                vdb.put(k, x);
            }
            vdb.put(
                "content",
                crate::json::parse(&format!(
                    r#"{{"type": "swap", "usage": "other", "uuid": "{swap_uuid}", "label": null, "version": "1", "page_size": 4096, "last_page": 15, "size_bytes": 61440, "bad_pages": 0}}"#
                ))
                .unwrap(),
            );
            v.at_mut(&["storage", "disks"])
                .and_then(Value::as_array_mut)
                .unwrap()
                .push(vdb);
            Layout::from_json(v).unwrap()
        };
        assert!(l.disk("vdb").is_some_and(|d| d.table.is_none() && d.used));
        // An ext4 "precious" under UUID U.
        let ext = |u: &str| {
            with_uuid(
                crate::probe::ext::sample::image(0, 0, 0, "precious"),
                1024 + 104,
                u,
            )
        };
        // The layout's /boot (vda2) UUID: this layout's identifier.
        let boot = l
            .content("vda2")
            .and_then(|c| c.get_str("uuid"))
            .unwrap()
            .to_string();
        let mut other_swap = swap(16, "");
        other_swap[1036] ^= 0xff;
        // What vdc holds at the rerun: the whole disk, or a GPT with this
        // layout's disk GUID and vdc1 holding the second image.
        enum Holds {
            AsLeft,
            Disk(Vec<u8>),
            Gpt(Vec<u8>),
        }
        // What the rerun does.
        #[derive(PartialEq, Debug, Clone, Copy)]
        enum Then {
            GoesOn,
            Gate,
            NotBlank,
            MayBeRestored,
        }
        type Case = (Option<&'static str>, Option<&'static str>, Holds, Then);
        let cases: Vec<Case> = vec![
            (None, None, Holds::Disk(ext(&boot)), Then::Gate),
            (None, None, Holds::Gpt(ext(&boot)), Then::Gate),
            (None, None, Holds::AsLeft, Then::GoesOn),
            (None, None, Holds::Disk(ours), Then::GoesOn),
            (
                None,
                None,
                Holds::Disk(ext("0b0b0b0b-0000-4000-8000-0000000000aa")),
                Then::NotBlank,
            ),
            (None, None, Holds::Disk(other_swap), Then::NotBlank),
            (
                Some("NEW1"),
                Some("OTHER1"),
                Holds::Disk(ext(&boot)),
                Then::Gate,
            ),
            (
                Some("NEW1"),
                Some("NEW1"),
                Holds::Disk(ext(&boot)),
                Then::MayBeRestored,
            ),
            (Some("NEW1"), Some("NEW1"), Holds::AsLeft, Then::GoesOn),
        ];
        let guid = l
            .disk("vda")
            .unwrap()
            .table
            .as_ref()
            .unwrap()
            .id
            .clone()
            .unwrap();
        for (i, (first, then, holds, outcome)) in cases.into_iter().enumerate() {
            for json in [false, true] {
                let (t, s) = blank_rescue("load-exec-p8-swap", 33_554_432);
                t.disk("vdc", "253:32", &vec![0u8; SIZE], 512);
                if let Some(n) = first {
                    t.file("/sys/block/vdc/serial", format!("{n}\n"));
                }
                let args = |only: bool| {
                    let mut a = vec!["--map", "vda=vdb", "--map", "vdb=vdc", "--commit"];
                    a.extend(if only {
                        ["--only", "partition"]
                    } else {
                        ["--through", "partition"]
                    });
                    if json {
                        a.push("--json");
                    }
                    opts_of(&a)
                };
                let ran = RefCell::new(Vec::new());
                let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                    ran.borrow_mut().push(c.argv.join(" "));
                    if c.argv.first().is_some_and(|p| p == "sfdisk") {
                        t.file("/dev/vdb", written_gpt(&l, "vda"));
                    }
                    if c.argv.join(" ").contains("seek=446") {
                        let mut disk = std::fs::read(t.p("/dev/vdb")).unwrap();
                        disk[446] = 0x80;
                        t.file("/dev/vdb", disk);
                    }
                    Ok(Vec::new())
                };
                let (code, out, err) = run_with(&l, &args(false), &s, &[Stage::Partition], &step);
                assert_eq!(code, EXIT_OK, "{i} {json}: {out}{err}");
                let record =
                    std::fs::read_to_string(t.p(&crate::load::target::table_record("vdc")))
                        .unwrap_or_default();
                assert!(record.contains("no table: wiped"), "{i} {json}: {record}");
                match &holds {
                    Holds::AsLeft => {}
                    Holds::Disk(img) => {
                        let mut disk = vec![0u8; SIZE];
                        disk[..img.len()].copy_from_slice(img);
                        t.file("/dev/vdc", disk);
                    }
                    Holds::Gpt(img) => {
                        let mut disk = vec![0u8; SIZE];
                        let spec = GptSpec {
                            disk_guid: &guid,
                            parts: vec![(
                                "0fc63daf-8483-4772-8e79-3d69d8477de4",
                                "0b0b0b0b-0000-4000-8000-000000000002",
                                2048,
                                SIZE as u64 / 512 - 2048,
                                0,
                                "",
                            )],
                        };
                        write_gpt(&mut disk, 512, &spec);
                        disk[1 << 20..(1 << 20) + img.len()].copy_from_slice(img);
                        t.file("/dev/vdc", &disk);
                        t.partition(
                            "vdc",
                            "vdc1",
                            "253:33",
                            1,
                            2048,
                            SIZE as u64 / 512 - 4096,
                            &disk,
                        );
                    }
                }
                match then {
                    Some(n) => {
                        t.file("/sys/block/vdc/serial", format!("{n}\n"));
                    }
                    None => {
                        let _ = std::fs::remove_file(t.p("/sys/block/vdc/serial"));
                    }
                }
                // The gate as the stages after partition meet it (under
                // --json, on every stage).
                let o = opts_of(&[
                    "--map", "vda=vdb", "--map", "vdb=vdc", "--only", "format", "--json",
                ]);
                let p = crate::load::target::prepare(&l, &o, &s);
                let gate =
                    crate::load::target::erase_gate(&p.layout, &o, &p.system, &s, &p.mapping);
                let erase_required = gate.iter().any(|p| {
                    p.code == crate::load::codes::ProblemCode::EraseRequired
                        && p.str_field("target") == Some("vdc")
                });
                ran.borrow_mut().clear();
                let before = std::fs::read(t.p("/dev/vdc")).unwrap();
                let (code, out, err) = run_with(&l, &args(true), &s, &[Stage::Partition], &step);
                if outcome == Then::GoesOn {
                    assert_eq!(code, EXIT_OK, "{i} {json}: {out}{err}");
                    assert!(
                        ran.borrow().iter().any(|c| c == "wipefs --all /dev/vdc"),
                        "{i} {json}: {:?}",
                        ran.borrow()
                    );
                    assert!(gate.is_empty(), "{i} {json}: {gate:?}");
                    continue;
                }
                assert_eq!(code, EXIT_PLAN_PROBLEMS, "{i} {json}: {out}{err}");
                assert!(
                    format!("{out}{err}").contains("--erase /dev/vdc"),
                    "{i} {json}: {out}{err}"
                );
                // Refused once, and the other disk not for it.
                assert_eq!(
                    format!("{out}{err}").matches(" -> /dev/vd").count(),
                    1,
                    "{i} {json}: {out}{err}"
                );
                assert!(ran.borrow().is_empty(), "{i} {json}: {:?}", ran.borrow());
                assert_eq!(
                    std::fs::read(t.p("/dev/vdc")).unwrap(),
                    before,
                    "{i} {json}"
                );
                assert_eq!(
                    (
                        erase_required,
                        format!("{out}{err}").contains("isn't blank")
                    ),
                    (outcome == Then::Gate, outcome == Then::NotBlank),
                    "{i} {json}: {gate:?} {out}{err}"
                );
            }
        }
    }

    /// Audit Batch 6 re-check, exec-1 J1: the format stage stopped just
    /// before `btrfs subvolume set-default` (its last mkfs done), under
    /// --json and in text mode.  Nothing is open and every filesystem's
    /// UUID is on its device, so close's row reads done; status's `next`
    /// was null and `all_done` true under a `format partly` row (text:
    /// "next: nothing; every stage is done"), and bko-rescue's Try again
    /// ended Done with nothing restored.  Now `next` is format in both
    /// modes and `all_done` false.  Once the stage ended, mount (nothing
    /// restored yet: audit list A, entry 1); once the copy and boot ended
    /// too, next null, all done (close's row done).
    #[test]
    fn audit_b6_recheck_exec1_a_stop_in_format_is_next_with_close_done() {
        let l = corpus_layout("tumbleweed");
        let table = {
            let mut s = vec![0u8; 512];
            s[440..444].copy_from_slice(&0xbc00_0001u32.to_le_bytes());
            for (slot, boot, kind, start, n) in [
                (0, 0x80, 0x83, 2048, 2_097_152),
                (1, 0, 0x82, 2_099_200, 4_194_304),
                (2, 0, 0x83, 6_293_504, 27_260_928),
            ] {
                crate::parttable::build::mbr_entry(&mut s, slot, boot, kind, start, n);
            }
            s
        };
        let top = super::super::commands::btrfs_top("bc000000-0000-4000-8000-000000000004");
        for json in [false, true] {
            let (t, _) = blank_rescue("load-exec-format-next", 33_554_432);
            let s = umounting(&t, &top);
            let fail = Cell::new(true);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                let tool = c.argv.first().map(String::as_str);
                let all = c.argv.join(" ");
                if tool == Some("sfdisk") {
                    t.file("/dev/vdb", &table);
                    for (n, start, size) in [
                        (1, 2048, 2_097_152),
                        (2, 2_099_200, 4_194_304),
                        (3, 6_293_504, 27_260_928),
                    ] {
                        let devno = format!("253:{}", 16 + n);
                        t.partition("vdb", &format!("vdb{n}"), &devno, n, start, size, &[]);
                    }
                }
                mkfs_leaves(&t, &l, c);
                if tool == Some("mount") && all.contains(&top) {
                    t.file(
                        "/proc/self/mountinfo",
                        format!("40 35 0:45 / {top} rw - btrfs /dev/vdb3 rw,subvolid=5\n"),
                    );
                } else if all == format!("umount {top}") {
                    t.file("/proc/self/mountinfo", "");
                }
                if fail.get() && all.starts_with("btrfs subvolume set-default ") {
                    return Err("stopped".to_string());
                }
                Ok(Vec::new())
            };
            let mut a = vec!["--map", "vda=vdb", "--through", "format", "--commit"];
            if json {
                a.push("--json");
            }
            let a = opts_of(&a);
            let stages = [Stage::Partition, Stage::Assemble, Stage::Format];
            let (code, out, err) = run_with(&l, &a, &s, &stages, &step);
            assert_ne!(code, EXIT_OK, "{json}: {out}{err}");
            assert!(
                t.p(&status::unfinished_marker(Stage::Format)).exists(),
                "{json}"
            );
            // Status, as bko-rescue's Try again reads it, and as text.
            let st = || {
                let (code, text, err) = status::run(&l, &opts_of(&["--map", "vda=vdb"]), &s);
                assert_eq!(code, EXIT_OK, "{text}{err}");
                let (code, doc, err) =
                    status::json_run(&l, &opts_of(&["--map", "vda=vdb", "--json"]), &s);
                assert_eq!(code, EXIT_OK, "{doc}{err}");
                (text, crate::json::parse(&doc).unwrap())
            };
            let (text, v) = st();
            let row = |v: &crate::json::Value, name: &str| {
                v.arr_at(&["stages"])
                    .iter()
                    .find(|x| x.get_str("name") == Some(name))
                    .and_then(|x| x.get_str("state").map(str::to_string))
            };
            // The J1 shape: format partly, close done.
            assert_eq!(
                row(&v, "format").as_deref(),
                Some("partly"),
                "{json}: {text}"
            );
            assert_eq!(row(&v, "close").as_deref(), Some("done"), "{json}: {text}");
            assert!(text.contains("\nnext: format\n"), "{json}: {text}");
            assert_eq!(v.get_str("next"), Some("format"), "{json}: {text}");
            assert_eq!(v.get_bool("all_done"), Some(false), "{json}: {text}");
            // Run again (Try again's --only format, or the same --through):
            // the stage ends.  This session's partition stage wrote the
            // disk and nothing has been mounted, restored or booted since
            // (a lone `--through format`), so status names mount next, not
            // "nothing" (audit list A, entry 1; this test read "nothing",
            // null and true here before that fix).
            fail.set(false);
            let mut a2 = vec!["--map", "vda=vdb", "--only", "format", "--commit"];
            if json {
                a2.push("--json");
            }
            let (code, out, err) = run_with(&l, &opts_of(&a2), &s, &[Stage::Format], &step);
            assert_eq!(code, EXIT_OK, "{json}: {out}{err}");
            assert!(
                !t.p(&status::unfinished_marker(Stage::Format)).exists(),
                "{json}"
            );
            let (text, v) = st();
            assert_eq!(row(&v, "format").as_deref(), Some("done"), "{json}: {text}");
            assert!(text.contains("\nnext: mount\n"), "{json}: {text}");
            assert_eq!(v.get_str("next"), Some("mount"), "{json}: {text}");
            assert_eq!(v.get_bool("all_done"), Some(false), "{json}: {text}");
            // Once this session's copy and boot stage ended (their marks,
            // as the stages after it leave them, closed again): as before,
            // "nothing", null and all done.
            let lay_mark = status::restore_mark_text(
                &l,
                &crate::load::target::prepare(&l, &opts_of(&["--map", "vda=vdb"]), &s).mapping,
            );
            t.file(&status::restore_started_marker(), lay_mark.as_str())
                .file(&status::restore_done_marker(), lay_mark.as_str())
                .file(&status::boot_started_marker(), lay_mark.as_str())
                .file(&status::snapshots_done_marker(), lay_mark.as_str())
                .file(&status::boot_marker(), "");
            let (text, v) = st();
            assert!(
                text.contains("\nnext: nothing; every stage is done\n"),
                "{json}: {text}"
            );
            assert_eq!(
                v.get("next"),
                Some(&crate::json::Value::Null),
                "{json}: {text}"
            );
            assert_eq!(v.get_bool("all_done"), Some(true), "{json}: {text}");
            // Audit review P-1: format over the finished copy (a boot
            // stage that failed, then `--only format`).  Under --json it is
            // refused (J19's remake_after_restore) and nothing changes.
            // In text mode it runs, and the copy it made anew over is no
            // longer complete: restore.done goes, so Go on's stages hold
            // the copy again (status skips it while restore.done is there).
            std::fs::remove_file(t.p(&status::snapshots_done_marker())).unwrap();
            std::fs::remove_file(t.p(&status::boot_marker())).unwrap();
            let (code, out, err) = run_with(&l, &opts_of(&a2), &s, &[Stage::Format], &step);
            if json {
                assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
                assert!(t.p(&status::restore_done_marker()).exists());
                assert_eq!(
                    st().1.at(&["resume", "stages"]).unwrap().compact(),
                    r#"["mount","boot","snapshots","close"]"#
                );
            } else {
                assert_eq!(code, EXIT_OK, "{out}{err}");
                assert!(!t.p(&status::restore_done_marker()).exists());
                assert_eq!(
                    st().1.at(&["resume", "stages"]).unwrap().compact(),
                    r#"["mount","restore","boot","snapshots","close"]"#
                );
            }
        }
    }
    // ---- restore fidelity: what a mutation run found no test held ----------

    /// `run_cmd_json` on C against SYS, no events.
    fn json_step(c: &Cmd, sys: &Sys) -> Result<Vec<String>, StepFail> {
        let never = || false;
        let at = At {
            stage: Stage::Restore,
            n: 1,
            part: None,
        };
        run_cmd_json(c, &mut None, sys, &mut Events::none(&never), &at)
    }

    /// A stop interrupted the archiver: the step is stopped even when the
    /// archiver takes the SIGINT and exits 0, as its copy is not whole (a
    /// success here would go on to the complete mark).
    #[test]
    fn an_interrupted_archiver_that_exits_0_is_still_stopped() {
        let t = Tree::new("load-exec-sigint-exit0");
        t.file(
            "/fake-rustic",
            "#!/bin/sh\ntrap 'exit 0' INT\necho '{\"message_type\":\"status\",\"seconds_elapsed\":1,\"total_bytes\":300,\"bytes_done\":100,\"error_count\":0}'\ni=0; while [ $i -lt 300 ]; do sleep 0.1; i=$((i+1)); done\nexit 7\n",
        );
        crate::testutil::executable(t.p("/fake-rustic"));
        let fake = t.p("/fake-rustic").to_string_lossy().into_owned();
        let c = Cmd::new(&[fake.as_str()]).archiver();
        let asked = |evs: &[Value]| {
            evs.iter()
                .any(|e| e.get_str("event") == Some("progress"))
        };
        let (r, _, log) = stream(&t, &c, &asked);
        let f = r.expect_err(&log);
        assert!(f.stopped && f.facts.status == Some(0), "{f:?}: {log}");
    }

    /// Under --json too (bko-rescue's way) a read-back that finds what was
    /// made unlike the source's fails its step.
    #[test]
    fn a_failed_read_back_fails_under_json() {
        use crate::sys::FakeRunner;
        let t = Tree::new("load-exec-json-readback");
        let img = crate::probe::ext::sample::image(0x0004, 0x0002 | 0x0040, 0x0001, "root");
        t.file("/dev/vdb1", &img);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let src = crate::probe::probe_all(&crate::bytes::MemSource(img))
            .remove(0)
            .to_json();
        let c = Cmd::read_back("/dev/vdb1", &src);
        assert_eq!(json_step(&c, &s), Ok(Vec::new()));
        t.file(
            "/dev/vdb1",
            crate::probe::ext::sample::image(0x0004 | 0x1000, 0x0002 | 0x0040, 0x0001, "root"),
        );
        let f = json_step(&c, &s).expect_err("orphan_file, which the source's had not");
        assert!(f.text.contains("orphan_file"), "{f:?}");
    }

    /// Under --json too a private file a step writes into the restored
    /// system is 0600, as the source kept it.
    #[test]
    fn a_private_write_under_json_is_0600() {
        use std::os::unix::fs::PermissionsExt;
        let t = Tree::new("load-exec-json-private");
        let f = t.p("/etc/lilo.conf.bko-holt");
        let c = Cmd::write_file(&f.to_string_lossy(), "password=secret\n".to_string()).private();
        assert_eq!(json_step(&c, &Sys::host()), Ok(Vec::new()));
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o7777,
            0o600
        );
    }

    /// --commit with --sysroot is refused before any step: the checks would
    /// read the tree under --sysroot while the steps wrote the running
    /// system's disks.
    #[test]
    fn a_commit_with_a_sysroot_runs_nothing() {
        let (_t, s, l) = restored("load-exec-sysroot", "/usr/sbin/rustic-bko");
        let lay = layout_of(&l);
        let a = opts_of(&[
            "--map", "vda=vdb", "--only", "assemble", "--commit", "--sysroot", "/tmp",
        ]);
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            panic!("ran: {}", c.shell());
        };
        let (code, _, err) = run_with(&lay, &a, &s, &[Stage::Assemble], &step);
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert!(err.contains("--commit can't write with --sysroot"), "{err}");
    }

    /// A stage whose commands all passed but whose read-back shows it only
    /// partly done fails: here mount, with /boot still not mounted, which a
    /// restore after it would fill on the root filesystem instead.
    #[test]
    fn a_stage_left_partly_done_fails() {
        let (t, s, l) = restored("load-exec-partly", "/usr/sbin/rustic-bko");
        t.file(
            "/proc/self/mountinfo",
            "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n",
        );
        let lay = layout_of(&l);
        let a = opts_of(&["--map", "vda=vdb", "--only", "mount", "--commit"]);
        let fine = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
        let (code, out, err) = run_with(&lay, &a, &s, &[Stage::Mount], &fine);
        assert_eq!(code, EXIT_FAILED, "{out}{err}");
        assert!(
            err.contains("mount ran, but the disks don't show it done: partly done"),
            "{err}"
        );
    }

    /// Close syncs and checks the file systems before its first command:
    /// umount reports no writeback error, so one the kernel made read-only
    /// after a lost write stops it there, the tree still mounted.
    #[test]
    fn close_checks_the_file_systems_before_it_unmounts() {
        let (t, s, l) = restored("load-exec-close-settle", "/usr/sbin/rustic-bko");
        let info = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        t.file(
            "/proc/self/mountinfo",
            info.replace("btrfs /dev/vdb3 rw", "btrfs /dev/vdb3 ro"),
        );
        let lay = layout_of(&l);
        let a = opts_of(&["--map", "vda=vdb", "--only", "close", "--commit"]);
        let ran = Cell::new(0);
        let step = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            ran.set(ran.get() + 1);
            Ok(Vec::new())
        };
        let (code, _, err) = run_with(&lay, &a, &s, &[Stage::Close], &step);
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert!(err.contains("the kernel made it read-only"), "{err}");
        assert_eq!(ran.get(), 0, "{err}");
    }

    /// Assemble and restore forget that boot's key steps ran: new
    /// containers, or new key files in the tree, need their keyslots again,
    /// or the restored system can't unlock them.
    #[test]
    fn assemble_and_restore_forget_the_key_steps() {
        let (t, s, l) = restored("load-exec-keys-forgotten", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        let fine = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
        for (name, stage) in [("assemble", Stage::Assemble), ("restore", Stage::Restore)] {
            let m = crate::load::target::prepare(&lay, &opts_of(&["--map", "vda=vdb"]), &s).mapping;
            t.file(
                &status::keys_done_marker(),
                status::restore_mark_text(&lay, &m),
            );
            let a = opts_of(&[
                "--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--only", name,
                "--commit",
            ]);
            assert!(status::keys_done_here(&lay, &m, &s), "{name}");
            let (code, out, err) = run_with(&lay, &a, &s, &[stage], &fine);
            assert_eq!(code, EXIT_OK, "{name}: {out}{err}");
            assert!(!t.p(&status::keys_done_marker()).exists(), "{name}");
        }
    }

    /// A restore forgets the copies a boot stage that didn't end kept in
    /// RUN_DIR (LVM's devices file, audit cmds2-5): they are an earlier
    /// tree's, maybe another layout's, and the next boot stage keeps only
    /// what isn't kept.  Assemble leaves them (the tree is the same).
    #[test]
    fn restore_forgets_the_boot_stages_kept_copies() {
        let (t, s, l) = restored("load-exec-boot-copies", "/usr/sbin/rustic-bko");
        t.file("/usr/sbin/rustic-bko", "");
        let lay = layout_of(&l);
        let fine = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
        let kept: Vec<String> = kept::groups().into_iter().flat_map(|k| k.1).collect();
        let dir = format!("{RUN_DIR}/lvm-devices");
        for (name, stage, gone) in [
            ("assemble", Stage::Assemble, false),
            ("restore", Stage::Restore, true),
        ] {
            for k in &kept {
                if k.starts_with(&dir) && !k.contains(".parent") {
                    t.file(&format!("{k}/system.devices"), "IDTYPE=devname IDNAME=/dev/vdb3\n");
                } else {
                    t.file(k, "");
                }
            }
            let a = opts_of(&[
                "--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--only", name,
                "--commit",
            ]);
            let (code, out, err) = run_with(&lay, &a, &s, &[stage], &fine);
            assert_eq!(code, EXIT_OK, "{name}: {out}{err}");
            for k in &kept {
                assert_eq!(t.p(k).exists(), !gone, "{name}: {k}");
            }
        }
    }

    const KEPT_FOR: &str = "/run/bko-holt/kept.for";
    const DEVICES: &str = "/mnt/bko-target/etc/lvm/devices/system.devices";

    /// The fixture of the leftovers' tests: `restored` with what the boot
    /// stage of `sample::bios_mbr` runs, and the layouts of two restores
    /// onto the same disk, A and B.
    fn two_restores(name: &str) -> (Tree, Sys, Layout, Layout) {
        let (t, s, l) = restored(name, "/usr/sbin/rustic-bko");
        for p in ["rustic-bko", "grub-install", "update-grub", "update-initramfs"] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        let b = l.replace(r#""hostname": "deb13""#, r#""hostname": "other""#);
        assert_ne!(l, b);
        (t, s, layout_of(&l), layout_of(&b))
    }

    /// The boot stage of LAY, for real where a script is about the kept LVM
    /// devices file (T's paths for `RUN_DIR` and the target); as the chroot's
    /// binds begin, LVM there names the rescue system's disks, and AT_BIND
    /// is asked what becomes of the stage.
    fn boot_with_lvm(
        t: &Tree,
        s: &Sys,
        lay: &Layout,
        at_bind: &dyn Fn() -> Result<Vec<String>, String>,
    ) -> (u8, String, String) {
        let real = |p: &str| t.p(p).to_string_lossy().into_owned();
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            let last = c.argv.last().map_or("", String::as_str);
            if c.argv.first().is_some_and(|p| p == "mount") && last.ends_with("/dev") {
                let f = t.p("/mnt/bko-target/etc/lvm/devices/system.devices");
                if f.exists() {
                    std::fs::write(f, "the rescue system's").unwrap();
                }
                return at_bind();
            }
            if !last.contains("lvm-devices") {
                return Ok(Vec::new());
            }
            let script = last
                .replace(RUN_DIR, &real(RUN_DIR))
                .replace("/mnt/bko-target", &real("/mnt/bko-target"));
            let o = Command::new("sh").args(["-c", &script]).output().unwrap();
            if o.status.success() {
                Ok(Vec::new())
            } else {
                Err(String::from_utf8_lossy(&o.stderr).into_owned())
            }
        };
        let o = opts_of(&["--map", "vda=vdb", "--only", "boot", "--commit"]);
        run_with(lay, &o, s, &[Stage::Boot], &step)
    }

    /// A's boot stage stops with LVM's devices file kept; then, in the same
    /// rescue session, B's runs alone: B's tree keeps its own file, or its
    /// having none, and what was A's is said to be gone.
    #[test]
    fn a_boot_stage_never_puts_back_another_restores_lvm_devices_file() {
        for (name, has) in [("file", 2), ("lvm-only", 1), ("nothing", 0)] {
            let (t, s, a, b) = two_restores(&format!("load-exec-lvm-{name}"));
            let lvm = "/mnt/bko-target/etc/lvm";
            let file = format!("{lvm}/devices/system.devices");
            t.file(&file, "A's");
            let stop = || Err("stopped".to_string());
            let (code, _, err) = boot_with_lvm(&t, &s, &a, &stop);
            assert_eq!(code, EXIT_FAILED, "{err}");
            std::fs::remove_dir_all(t.p(lvm)).unwrap();
            match has {
                2 => _ = t.file(&file, "B's"),
                1 => _ = t.file(&format!("{lvm}/lvm.conf"), ""),
                _ => {}
            }
            let (code, out, err) = boot_with_lvm(&t, &s, &b, &|| Ok(Vec::new()));
            let now = s.read(&file);
            assert_eq!(
                (now.as_deref(), code),
                ((has == 2).then_some("B's"), EXIT_OK),
                "{name}: {out}{err}"
            );
            assert_eq!(t.p(&format!("{lvm}/devices")).exists(), has == 2, "{name}");
            let said = err.lines().filter(|l| l.contains("discarded")).collect::<Vec<_>>();
            assert!(
                said.len() == 1
                    && said[0].contains("layout deb13")
                    && said[0].contains("LVM's devices file"),
                "{name}: {err}"
            );
        }
    }

    /// The same restore's boot stage run again after a stop has its own.
    #[test]
    fn a_boot_stage_run_again_puts_back_its_own_lvm_devices_file() {
        let (t, s, a, _) = two_restores("load-exec-lvm-same");
        let file = "/mnt/bko-target/etc/lvm/devices/system.devices";
        t.file(file, "A's");
        for _ in 0..2 {
            let (code, _, err) = boot_with_lvm(&t, &s, &a, &|| Err("stopped".into()));
            assert_eq!(code, EXIT_FAILED, "{err}");
            assert_eq!(s.read(file).as_deref(), Some("the rescue system's"));
        }
        let (code, out, err) = boot_with_lvm(&t, &s, &a, &|| Ok(Vec::new()));
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert_eq!(s.read(file).as_deref(), Some("A's"));
        assert!(!err.contains("discarded"), "{err}");
    }

    /// Everything else kept so: after A's boot stage, whether it ended or
    /// stopped, B's finds none of it; A's own run again finds it all.
    #[test]
    fn a_boot_stage_finds_only_its_own_restores_kept_files() {
        let kept = [
            "atimes.before.gz",
            "atimes.before.dev.gz",
            "atimes.before.run.gz",
            "grub-meta",
            "no-label",
            "no-label.done",
            "easyos-wkgdir-times",
            "easyos-xloaded-times",
            "slackware-initrd",
            "slackware-initrd.new",
            "fallback-is-grub",
            "health-check.state",
            "health-check.state.new",
        ]
        .map(|f| format!("{RUN_DIR}/{f}"));
        let boot = |t: &Tree, s: &Sys, lay: &Layout, stops: bool| {
            let found = RefCell::new(None);
            let step = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                let there = || kept.iter().filter(|f| t.p(f).exists()).count();
                found.borrow_mut().get_or_insert_with(there);
                for f in &kept {
                    t.file(f, "x");
                }
                if stops { Err("stopped".into()) } else { Ok(Vec::new()) }
            };
            let o = opts_of(&["--map", "vda=vdb", "--only", "boot", "--commit"]);
            let (code, out, err) = run_with(lay, &o, s, &[Stage::Boot], &step);
            assert_eq!(code == EXIT_OK, !stops, "{out}{err}");
            found.into_inner().unwrap()
        };
        for stops in [false, true] {
            let (t, s, a, b) = two_restores(&format!("load-exec-kept-{stops}"));
            assert_eq!(boot(&t, &s, &a, stops), 0);
            assert_eq!(boot(&t, &s, &a, stops), kept.len(), "{stops}: A again");
            assert_eq!(boot(&t, &s, &b, stops), 0, "{stops}: B after A");
            assert_eq!(boot(&t, &s, &b, stops), kept.len(), "{stops}: B again");
        }
    }

    /// What the fallback loader was goes too once a stage with --removable,
    /// which writes one, has ended.
    #[test]
    fn a_boot_stage_with_removable_forgets_the_old_fallback() {
        let (t, s, a, _) = two_restores("load-exec-kept-removable");
        let is_grub = kept::fallback_is_grub();
        let boot = |extra: &[&str], stops: bool| {
            let o = [&["--map", "vda=vdb", "--only", "boot", "--commit"][..], extra].concat();
            let step = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                t.file(&is_grub, "");
                if stops { Err("stopped".into()) } else { Ok(Vec::new()) }
            };
            let (code, out, err) = run_with(&a, &opts_of(&o), &s, &[Stage::Boot], &step);
            assert_eq!(code == EXIT_OK, !stops, "{out}{err}");
            t.p(&is_grub).exists()
        };
        assert!(boot(&[], false));
        assert!(boot(&["--removable"], true));
        assert!(!boot(&["--removable"], false));
    }

    /// no-label's list without a path, which a system without `SELinux` has, or
    /// of a boot stage that ended, is no loss of a restore's, but goes with it;
    /// one with a path, of a stage that stopped, is.
    #[test]
    fn a_no_label_list_of_no_use_is_discarded_unsaid() {
        for (file, list, warns) in [
            ("no-label", "bko-holt no-label 2 0\0", false),
            ("no-label.done", "bko-holt no-label 2 1\0/boot\0", false),
            ("no-label", "bko-holt no-label 2 1\0/boot\0", true),
        ] {
            let (t, s, a, b) = two_restores("load-exec-kept-no-label");
            let file = format!("{RUN_DIR}/{file}");
            let boot = |lay: &Layout| {
                let o = opts_of(&["--map", "vda=vdb", "--only", "boot", "--commit"]);
                let fine = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
                let (code, out, err) = run_with(lay, &o, &s, &[Stage::Boot], &fine);
                assert_eq!(code, EXIT_OK, "{out}{err}");
                out + &err
            };
            boot(&a);
            t.file(&file, list);
            assert!(!boot(&a).contains("had no SELinux label"));
            assert!(t.p(&file).exists(), "its own stays");
            assert_eq!(boot(&b).contains("had no SELinux label"), warns, "{file}");
            assert!(!t.p(&file).exists(), "{file}");
        }
    }

    /// The discard under --json: one warning, of the stage's first command;
    /// atimes alone, which every boot stage leaves, are only noted.
    #[test]
    fn what_is_discarded_is_a_warning_event_where_it_matters() {
        let (t, s, a, b) = two_restores("load-exec-kept-events");
        let never = || false;
        let boot = |lay: &Layout| {
            let a = [
                "--map", "vda=vdb", "--erase", "/dev/vdb", "--only", "boot", "--commit", "--json",
            ];
            let fine: Step<'_> = &|_, _, _, _, _| Ok(Vec::new());
            let (code, evs, err) = events_with(lay, &a, &s, &[Stage::Boot], fine, &never);
            assert_eq!(code, EXIT_OK, "{err}{evs:?}");
            assert_order(&evs);
            let w = of_kind(&evs, "warning");
            w.iter().map(|w| w.get_str("text").unwrap().to_string()).collect::<Vec<_>>()
        };
        let put = |files: &[&str]| {
            for f in files {
                t.file(&format!("{RUN_DIR}/{f}"), "x");
            }
        };
        assert!(boot(&a).is_empty());
        put(&["grub-meta", "atimes.before.gz"]);
        let said = boot(&b);
        assert!(
            said.len() == 1
                && said[0].contains("another restore (layout deb13 ")
                && said[0].contains(", target vda vdb, tree /mnt/bko-target)")
                && said[0].contains("the metadata of GRUB's files, the files' atimes; if"),
            "{said:?}"
        );
        assert_eq!(boot(&a).len(), 1, "its own were discarded");
        // Slackware's half-made copy: nothing was changed yet, or all is back;
        // health-checker's: nothing was.
        put(&["atimes.before.gz", "slackware-initrd.new/etc.time", "health-check.state.new"]);
        assert!(boot(&b).is_empty());
        assert!(!t.p(&format!("{RUN_DIR}/atimes.before.gz")).exists());
        // An older bko-holt's, which say nothing.
        std::fs::remove_file(t.p(KEPT_FOR)).unwrap();
        put(&["lvm-devices.parent"]);
        let said = boot(&a);
        assert!(said.len() == 1 && said[0].contains("can't be told"), "{said:?}");
    }

    /// A committed run of STAGE of LAY, its commands run by STEP.
    fn stage_with(
        s: &Sys,
        lay: &Layout,
        stage: Stage,
        step: &dyn Fn(&Cmd, &mut Option<std::fs::File>, &Sys) -> Result<Vec<String>, String>,
    ) -> (u8, String, String) {
        let o = opts_of(&[
            "--map", "vda=vdb", "--erase", "/dev/vdb", "--repo", "/srv/r", "--password-file",
            "/k/pw", "--only", stage.name(), "--commit",
        ]);
        run_with(lay, &o, s, &[stage], &step)
    }

    /// `two_restores`, and A's boot stage stopped with LVM's devices file
    /// kept: the tree's own names the rescue system's disks.
    fn stopped_with_lvm(name: &str) -> (Tree, Sys, Layout, Layout) {
        let (t, s, a, b) = two_restores(name);
        t.file(DEVICES, "A's");
        let (code, _, err) = boot_with_lvm(&t, &s, &a, &|| Err("stopped".into()));
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert_eq!(s.read(DEVICES).as_deref(), Some("the rescue system's"));
        (t, s, a, b)
    }

    /// A's boot stage to its end: what the devices file says then, and the
    /// lines about what was kept.
    fn boot_to_its_end(t: &Tree, s: &Sys, lay: &Layout) -> (String, Vec<String>) {
        let (code, out, err) = boot_with_lvm(t, s, lay, &|| Ok(Vec::new()));
        assert_eq!(code, EXIT_OK, "{out}{err}");
        let of = |l: &&str| l.contains("warning:");
        let said = err.lines().filter(of).map(str::to_string).collect();
        (s.read(DEVICES).unwrap_or_default(), said)
    }

    /// A partition, format or restore stage that fails before it changed
    /// anything (a wrong password, a disk that is busy) costs the boot stage
    /// nothing that it had kept.
    #[test]
    fn a_stage_that_changed_nothing_loses_nothing_kept() {
        for stage in [Stage::Partition, Stage::Format, Stage::Restore] {
            let name = stage.name();
            let (t, s, a, _) = stopped_with_lvm(&format!("load-exec-kept-nothing-{name}"));
            let ran = Cell::new(false);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                if stage == Stage::Restore && !c.archiver {
                    return Ok(Vec::new());
                }
                ran.set(true);
                Err("it failed".into())
            };
            let (code, out, err) = stage_with(&s, &a, stage, &step);
            assert!(code == EXIT_FAILED && ran.get(), "{name}: {out}{err}");
            let (now, said) = boot_to_its_end(&t, &s, &a);
            assert_eq!(now, "A's", "{name}: {said:?}");
            assert_eq!(said, Vec::<String>::new(), "{name}");
        }
    }

    /// A restore that wrote part of the tree, or was killed as it did, hasn't
    /// put the devices file back for sure: the one kept is still good.
    #[test]
    fn a_restore_part_way_loses_nothing_kept() {
        let (t, s, a, _) = stopped_with_lvm("load-exec-kept-part-restore");
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            if !c.archiver {
                return Ok(Vec::new());
            }
            t.file("/mnt/bko-target/etc/hostname", "a");
            Err("the repository went away".into())
        };
        let (code, _, err) = stage_with(&s, &a, Stage::Restore, &step);
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert_eq!(boot_to_its_end(&t, &s, &a), ("A's".into(), Vec::new()));
    }

    /// A partition or format stage that changed something and failed, or was
    /// killed whatever it had done: nothing tells whose the tree is, so what
    /// was kept is used, and that is said.
    #[test]
    fn a_stage_part_way_leaves_what_was_kept_and_a_warning() {
        for (stage, killed) in [
            (Stage::Partition, false),
            (Stage::Partition, true),
            (Stage::Format, false),
            (Stage::Format, true),
        ] {
            let name = format!("{}-{killed}", stage.name());
            let (t, s, a, _) = stopped_with_lvm(&format!("load-exec-kept-part-{name}"));
            let mark = RefCell::new(None);
            let step = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                *mark.borrow_mut() = Some(s.read(KEPT_FOR).unwrap_or_default());
                if !killed {
                    // The boot partition is another file system.
                    let mut img = crate::probe::ext::sample::image(0, 0, 0, "");
                    img[1024 + 120] ^= 1;
                    t.file("/dev/vdb1", img);
                }
                Err("it failed".into())
            };
            let (code, _, err) = stage_with(&s, &a, stage, &step);
            assert_eq!(code, EXIT_FAILED, "{name}: {err}");
            if killed {
                t.file(KEPT_FOR, mark.take().unwrap());
            }
            let (now, said) = boot_to_its_end(&t, &s, &a);
            assert_eq!(now, "A's", "{name}: {said:?}");
            assert!(
                said.len() == 1
                    && said[0].contains(&format!("a {} stage began", stage.name()))
                    && said[0].contains("LVM's devices file"),
                "{name}: {said:?}"
            );
            // Its end shows that the tree is the one they were of.
            t.file(&format!("{RUN_DIR}/atimes.before.gz"), "x");
            assert!(!s.read(KEPT_FOR).unwrap().contains("since"), "{name}");
        }
    }

    /// A partition, assemble or format stage whose "unfinished" mark can't be
    /// written (a directory in its place) doesn't begin, in text mode either:
    /// half done, it could pass for finished.
    #[test]
    fn a_stage_without_its_unfinished_mark_does_not_begin() {
        for stage in [Stage::Partition, Stage::Assemble, Stage::Format] {
            for json in [false, true] {
                let name = format!("{}-{json}", stage.name());
                let (t, s, l) =
                    restored(&format!("load-exec-unmarked-{name}"), "/usr/sbin/rustic-bko");
                t.file("/usr/sbin/rustic-bko", "");
                let mark = status::unfinished_marker(stage);
                std::fs::create_dir_all(t.p(&mark).join("x")).unwrap();
                let mut a = vec![
                    "--map", "vda=vdb", "--erase", "/dev/vdb", "--only", stage.name(), "--commit",
                ];
                if json {
                    a.push("--json");
                }
                let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                    panic!("{name}: it ran {}", c.shell())
                };
                let (code, out, err) =
                    run_with(&layout_of(&l), &opts_of(&a), &s, &[stage], &step);
                assert_eq!(code, EXIT_FAILED, "{name}: {out}{err}");
                assert!(
                    err.starts_with(&format!("bko-holt load: {}: ", stage.name()))
                        && err.contains(&format!("{mark}: "))
                        && err.contains(&format!("{} wasn't started", stage.name())),
                    "{name}: {err}"
                );
                let log = s.read(&format!("{RUN_DIR}/log/load.log")).unwrap();
                assert!(
                    log.lines().any(|l| l.contains("FAILED: ") && l.contains(&mark)),
                    "{name}: {log}"
                );
            }
        }
    }

    /// Such a refused partition stage leaves what an earlier restore that
    /// didn't end left: its marks, so that it doesn't read as finished, and
    /// the record of the disk's table.
    #[test]
    fn a_refused_partition_stage_leaves_a_half_done_restore_half_done() {
        for json in [false, true] {
            let (t, s, a, _) = two_restores(&format!("load-exec-unmarked-half-{json}"));
            let stop = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Err("stopped".into());
            let (code, out, err) = stage_with(&s, &a, Stage::Restore, &stop);
            assert_eq!(code, EXIT_FAILED, "{out}{err}");
            let format = status::unfinished_marker(Stage::Format);
            t.file(&format, "an earlier format");
            std::fs::create_dir_all(t.p(&status::unfinished_marker(Stage::Partition)).join("x"))
                .unwrap();
            let mut args = vec!["--map", "vda=vdb", "--erase", "/dev/vdb", "--only", "partition"];
            args.push("--commit");
            if json {
                args.push("--json");
            }
            let o = opts_of(&args);
            let restore = || state_of(&a, &o, &s, Stage::Restore).0;
            assert_eq!(restore(), State::Partly);
            let records = super::super::target::prepare(&a, &o, &s).mapping.records;
            assert!(!records.is_empty() && records.iter().all(|(f, _)| t.p(f).exists()));

            let (code, out, err) = run_with(&a, &o, &s, &[Stage::Partition], &stop);
            assert_eq!(code, EXIT_FAILED, "{out}{err}");
            assert!(err.contains("partition wasn't started"), "{err}");
            assert_eq!(restore(), State::Partly, "json {json}");
            assert!(t.p(&status::restore_started_marker()).exists());
            assert!(t.p(&format).exists());
            assert!(records.iter().all(|(f, _)| t.p(f).exists()));
        }
    }

    /// A run that fails says its commands' earlier warnings too: at the
    /// restore's read-back, where a mark can't be written (a directory in its
    /// place), and in a stage after the one that warned.
    #[test]
    fn a_failure_keeps_the_warnings_before_it() {
        let restore = [Stage::Restore, Stage::Boot];
        let made = [Stage::Partition, Stage::Format];
        let done = status::restore_done_marker();
        for (what, stages, json, blocked, says) in [
            ("read-back", &restore[..1], false, None, "the disks don't show it done"),
            ("copy mark", &restore[..1], true, Some(done), "restore.done: "),
            ("boot mark", &restore[..], false, Some(status::boot_marker()), "boot.done: "),
            (
                "next stage",
                &made[..],
                false,
                Some(status::unfinished_marker(Stage::Format)),
                "format wasn't started",
            ),
        ] {
            let (t, s, a, _) = two_restores(&format!("load-exec-warned-{}", what.replace(' ', "-")));
            if let Some(m) = &blocked {
                std::fs::create_dir_all(t.p(m).join("x")).unwrap();
            } else {
                std::fs::remove_file(t.p("/mnt/bko-target/etc/fstab")).unwrap();
            }
            let first = stages[0];
            if first == Stage::Partition {
                t.file("/proc/self/mountinfo", "");
            }
            let mut args = vec![
                "--map", "vda=vdb", "--erase", "/dev/vdb", "--repo", "/srv/r", "--password-file",
                "/k/pw", "--only", first.name(), "--commit",
            ];
            if json {
                args.push("--json");
            }
            let step = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                Ok(vec!["warning: an earlier one".to_string()])
            };
            let (code, out, err) = run_with(&a, &opts_of(&args), &s, stages, &step);
            assert_eq!(code, EXIT_FAILED, "{what}: {out}{err}");
            let warned = format!("bko-holt load: {}: warning: an earlier one\n", first.name());
            assert!(err.starts_with(&warned), "{what}: {err}");
            assert!(err.lines().last().unwrap().contains(says), "{what}: {err}");
        }
    }

    /// The same of every other place where `run_core` fails: each returns
    /// what was said before (by `fail_with`, or `err` itself).
    #[test]
    fn every_failure_returns_what_was_said_before() {
        let core = include_str!("exec.rs").split_once("\nfn run_core(").unwrap().1;
        let core = core.split_once("\n}\n").unwrap().0;
        let words = core.split_whitespace().collect::<Vec<_>>().join(" ");
        let ends = words.split("return ").skip(1).filter_map(|r| r.split(';').next());
        let ends: Vec<&str> = ends.filter(|e| e.contains("EXIT_")).collect();
        assert!(ends.len() > 5, "{ends:?}");
        for e in ends {
            assert!(e.contains(", out, err"), "drops the earlier warnings: {e}");
        }
    }

    /// The mark of a stage that began goes too where nothing is kept any
    /// more: what is kept next is of the tree that is there.
    #[test]
    fn a_stage_that_began_counts_only_for_what_was_kept_then() {
        let (t, s, a, _) = stopped_with_lvm("load-exec-kept-since");
        let was = s.read(KEPT_FOR).unwrap();
        t.file(KEPT_FOR, was.replace("end\n", "since format\nend\n"));
        std::fs::remove_file(t.p(&format!("{RUN_DIR}/lvm-devices.parent"))).unwrap();
        std::fs::remove_dir_all(t.p(&format!("{RUN_DIR}/lvm-devices"))).unwrap();
        for _ in 0..2 {
            let (code, _, err) = boot_with_lvm(&t, &s, &a, &|| Err("stopped".into()));
            assert_eq!(code, EXIT_FAILED, "{err}");
            assert!(!err.contains("warning:"), "{err}");
        }
    }

    /// A disk that has only its name to tell it, made anew, may be another
    /// one than what was kept is of: that one's boot stage says it is gone.
    /// Not where a serial number tells, nor once the restore is made anew.
    #[test]
    fn a_disk_made_anew_by_its_name_alone_leaves_word() {
        for (serial, again, says) in [("", false, 1), ("S1", false, 0), ("", true, 0)] {
            let name = format!("{serial}-{again}");
            let (t, s, a, b) = two_restores(&format!("load-exec-kept-name-{name}"));
            t.file("/sys/block/vdb/serial", serial).file(DEVICES, "A's");
            let (code, _, err) = boot_with_lvm(&t, &s, &a, &|| Err("stopped".into()));
            assert_eq!(code, EXIT_FAILED, "{err}");
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                mkfs_leaves(&t, &b, c);
                Ok(Vec::new())
            };
            let (code, out, err) = stage_with(&s, &b, Stage::Format, &step);
            assert_eq!(code, EXIT_OK, "{name}: {out}{err}");
            let sure = out.contains("went with the tree it was of");
            assert_eq!(sure, !serial.is_empty(), "{name}: {out}");
            if again {
                let (code, out, err) = stage_with(&s, &a, Stage::Format, &step);
                assert_eq!(code, EXIT_OK, "{name}: {out}{err}");
            }
            let (_, said) = boot_to_its_end(&t, &s, &a);
            assert_eq!(said.len(), says, "{name}: {said:?}");
            assert!(said.iter().all(|l| l.contains("what may be this restore")), "{said:?}");
        }
    }

    /// What may be this restore's, its disk under another name, is said to
    /// be gone once, and never after a restore or format has made it anew.
    #[test]
    fn what_may_be_its_own_is_said_once() {
        for stage in [None, Some(Stage::Restore), Some(Stage::Format)] {
            let name = stage.map_or("boot", Stage::name);
            let (t, s, a, b) = two_restores(&format!("load-exec-kept-once-{name}"));
            t.file(DEVICES, "A's");
            let (code, _, err) = boot_with_lvm(&t, &s, &a, &|| Err("stopped".into()));
            assert_eq!(code, EXIT_FAILED, "{err}");
            // B's boot stage discards it; then A's disk has another name.
            assert_eq!(boot_to_its_end(&t, &s, &b).1.len(), 1);
            let was = s.read(KEPT_FOR).unwrap();
            let (now, lost) = was.split_once("lost ").unwrap();
            t.file(KEPT_FOR, format!("{now}lost {}", lost.replace(" vdb ", " vdc ")));
            if let Some(stage) = stage {
                let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                    mkfs_leaves(&t, &a, c);
                    Ok(Vec::new())
                };
                let (code, out, err) = stage_with(&s, &a, stage, &step);
                assert_eq!(code, EXIT_OK, "{name}: {out}{err}");
            }
            let said = boot_to_its_end(&t, &s, &a).1;
            assert_eq!(said.len(), usize::from(stage.is_none()), "{name}: {said:?}");
            assert_eq!(boot_to_its_end(&t, &s, &a).1, Vec::<String>::new(), "{name}");
        }
    }

    /// Once the format stage has ended, or the restore stage's copy, the tree
    /// what was kept is of has gone, and that goes too; the restore stage's
    /// own atimes list is its boot stage's.
    #[test]
    fn a_new_tree_has_nothing_an_earlier_one_kept() {
        for stage in [Stage::Format, Stage::Restore] {
            let name = stage.name();
            let (t, s, a, _) = stopped_with_lvm(&format!("load-exec-new-tree-{name}"));
            let list = format!("{RUN_DIR}/atimes.before.gz");
            t.file(&list, "old");
            let at_list = Cell::new(None);
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                if c.argv.last().is_some_and(|a| a.contains("atimes.before")) {
                    at_list.set(Some(t.p(&list).exists()));
                    t.file(&list, "new");
                }
                mkfs_leaves(&t, &a, c);
                Ok(Vec::new())
            };
            let (code, out, err) = stage_with(&s, &a, stage, &step);
            assert_eq!(code, EXIT_OK, "{name}: {out}{err}");
            assert!(!t.p(&format!("{RUN_DIR}/lvm-devices")).exists(), "{name}");
            let restore = stage == Stage::Restore;
            assert_eq!(at_list.get(), restore.then_some(false), "{name}");
            assert_eq!(s.read(&list).as_deref(), restore.then_some("new"), "{name}");
            t.file(DEVICES, "the new tree's");
            let (now, said) = boot_to_its_end(&t, &s, &a);
            assert_eq!((now.as_str(), said), ("the new tree's", Vec::new()), "{name}");
            assert_eq!(s.read(&list).as_deref(), restore.then_some("new"), "{name}");
        }
    }

    /// Another restore's copy needs the place: what that discards is said by
    /// that stage, and by the boot stage it was kept for.
    #[test]
    fn a_restore_says_what_it_discards_and_so_does_the_other_boot_stage() {
        let (t, s, a, b) = stopped_with_lvm("load-exec-kept-restore-b");
        let fine = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
        let (code, out, err) = stage_with(&s, &b, Stage::Restore, &fine);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(
            err.contains("another restore (layout deb13 ") && err.contains("LVM's devices file"),
            "{err}"
        );
        t.file(DEVICES, "B's");
        assert_eq!(boot_to_its_end(&t, &s, &b), ("B's".into(), Vec::new()));
        t.file(DEVICES, "the rescue system's");
        let (_, said) = boot_to_its_end(&t, &s, &a);
        assert!(
            said.len() == 1 && said[0].contains("earlier boot stage of what may be this restore"),
            "{said:?}"
        );
        // Said once: its own are kept anew.
        assert_eq!(boot_to_its_end(&t, &s, &a).1, Vec::<String>::new());
    }

    /// What was kept is a restore's onto a disk, whatever the name it has
    /// now, and wherever the tree is mounted; only the atimes' list has its
    /// paths.  Another disk under the same name is another restore's.
    #[test]
    fn a_disk_under_another_name_is_the_same_one() {
        let serial = "/sys/block/vdb/serial";
        let list = format!("{RUN_DIR}/atimes.before.gz");
        let run = |name: &str, first: &str, change: &dyn Fn(&Tree, &Sys)| {
            let (t, s, a, _) = two_restores(&format!("load-exec-kept-{name}"));
            t.file(serial, first).file(DEVICES, "A's");
            let (code, _, err) = boot_with_lvm(&t, &s, &a, &|| Err("stopped".into()));
            assert_eq!(code, EXIT_FAILED, "{err}");
            t.file(&list, "x");
            change(&t, &s);
            let (now, said) = boot_to_its_end(&t, &s, &a);
            (now, said, t.p(&list).exists())
        };
        // As it was when the disk was vdc, or the tree elsewhere.
        let mark = |t: &Tree, s: &Sys, from: &str, to: &str| {
            let was = s.read(KEPT_FOR).unwrap();
            assert!(was.contains(from), "{was}");
            t.file(KEPT_FOR, was.replace(from, to));
        };
        let renamed = |t: &Tree, s: &Sys| mark(t, s, "target vda vdb", "target vda vdc");
        let moved = |t: &Tree, s: &Sys| mark(t, s, "tree /mnt/bko-target", "tree /mnt/old");
        let swapped = |t: &Tree, _: &Sys| _ = t.file(serial, "S2");
        let (now, said, listed) = run("renamed", "S1", &renamed);
        assert_eq!((now.as_str(), said, listed), ("A's", Vec::new(), true));
        let (now, said, listed) = run("moved", "S1", &moved);
        assert_eq!((now.as_str(), said, listed), ("A's", Vec::new(), false));
        let (now, said, _) = run("swapped", "S1", &swapped);
        assert_eq!(now, "the rescue system's");
        assert!(said.len() == 1 && said[0].contains("another restore ("), "{said:?}");
        // Nothing but its name tells this disk from another.
        let (now, said, _) = run("no-serial", "", &renamed);
        assert_eq!(now, "the rescue system's");
        assert!(
            said.len() == 1 && said[0].contains("may be this very one"),
            "{said:?}"
        );
    }

    /// What a boot stage discards of another restore's is said and logged
    /// though it is stopped before its first command.
    #[test]
    fn a_stop_before_the_first_command_hides_no_discard() {
        let (_t, s, _, b) = stopped_with_lvm("load-exec-kept-stop");
        let args = [
            "--map", "vda=vdb", "--erase", "/dev/vdb", "--only", "boot", "--commit", "--json",
        ];
        let none: Step<'_> = &|c, _, _, _, _| panic!("ran: {}", c.shell());
        let stop = || s.read(KEPT_FOR).is_some_and(|m| m.starts_with("layout other "));
        let (code, _, err) = events_with(&b, &args, &s, &[Stage::Boot], none, &stop);
        assert_eq!(code, EXIT_STOPPED, "{err}");
        assert!(err.contains("LVM's devices file"), "{err}");
        let log = s.read(&format!("{RUN_DIR}/log/load.log")).unwrap();
        assert!(log.contains("LVM's devices file"), "{log}");
    }

    /// One that can't go on part way through that: the other restore's boot
    /// stage says that its own were discarded, and uses no half of them.
    #[test]
    fn a_discard_part_way_is_said_by_the_other_boot_stage() {
        use std::os::unix::fs::PermissionsExt;
        let (t, s, a, b) = stopped_with_lvm("load-exec-kept-half");
        let dir = t.p(&format!("{RUN_DIR}/lvm-devices"));
        let mode = |m| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o500);
        if std::fs::write(dir.join("root"), "").is_ok() {
            eprintln!("skipped: root may remove anything");
            return;
        }
        let (code, _, err) = boot_with_lvm(&t, &s, &b, &|| Ok(Vec::new()));
        // No part of them is left under their own name.
        assert!(!dir.exists());
        let dir = t.p(&format!("{RUN_DIR}/lvm-devices.new"));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(code, EXIT_FAILED, "{err}");
        let (_, said) = boot_to_its_end(&t, &s, &a);
        assert!(
            said.iter().any(|l| l.contains("earlier boot stage of what may be this restore")),
            "{said:?}"
        );
    }

    /// The printed commands ask nothing: run by hand for B, they would put
    /// back A's, so the plan says what to remove first.  Where the files may
    /// be this restore's own, it says that they must stay then.
    #[test]
    fn a_printed_boot_stage_says_what_another_restore_kept() {
        let (t, s, a, b) = stopped_with_lvm("load-exec-kept-printed");
        let print = |lay: &Layout| {
            let o = opts_of(&["--map", "vda=vdb", "--only", "boot"]);
            let (code, out, err) = run(lay, &o, &s, &[Stage::Boot]);
            assert_eq!(code, EXIT_OK, "{out}{err}");
            let said = out.lines().find(|l| l.contains("run by hand"));
            said.unwrap_or_default().to_string()
        };
        let own = |l: &str| l.contains("may be this restore's own") && l.contains("must stay");
        assert_eq!(print(&a), "");
        let said = print(&b);
        assert!(
            said.contains("another restore (layout deb13 ")
                && said.contains(&format!(
                    "rm -rf {RUN_DIR}/lvm-devices.parent {RUN_DIR}/lvm-devices {KEPT_FOR}"
                ))
                && !own(&said),
            "{said}"
        );
        let was = s.read(KEPT_FOR).unwrap();
        t.file(KEPT_FOR, was.replace(" vdb ", " vdc "));
        assert!(own(&print(&a)), "another name");
        t.file(KEPT_FOR, &was[..was.len() - 5]);
        assert!(own(&print(&a)), "damaged");
        std::fs::remove_file(t.p(KEPT_FOR)).unwrap();
        assert!(own(&print(&a)), "none");
    }

    /// The partition stage forgets each table's record before it writes, so
    /// a run that failed part way leaves none; one that ran records every
    /// disk, so a rerun doesn't wipe the second again.
    #[test]
    fn the_partition_stage_records_every_disk_or_none() {
        let l = corpus_layout("fedora44-raid");
        let d = l.disk("vda").unwrap();
        let (t, s) = blank_rescue("load-exec-two-records", d.size_bytes / 512);
        t.file("/usr/sbin/mdadm", "");
        t.disk("vdc", "253:32", &[], 512)
            .file("/sys/block/vdc/size", format!("{}\n", d.size_bytes / 512));
        let args = [
            "--map",
            "vda=vdb",
            "--map",
            "vdb=vdc",
            "--erase",
            "/dev/vdb",
            "--erase",
            "/dev/vdc",
            "--only",
            "partition",
            "--commit",
        ];
        let a = opts_of(&args);
        let records = crate::load::target::prepare(&l, &a, &s).mapping.records;
        assert_eq!(records.len(), 2);
        let there = || records.iter().filter(|(p, _)| t.p(p).exists()).count();
        let fine = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
        // Its commands pass (the read-back after the records doesn't, the
        // step having written nothing).
        let (_, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &fine);
        assert_eq!(there(), 2, "{out}{err}");
        let fails = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Err("it failed".to_string());
        let (code, out, err) = run_with(&l, &a, &s, &[Stage::Partition], &fails);
        assert_eq!(code, EXIT_FAILED, "{out}{err}");
        assert!(err.contains("it failed"), "{err}");
        assert_eq!(there(), 0, "{out}{err}");
    }

    /// A pool on the targets: close isn't done while it is imported (skipped,
    /// it would never be exported and the restored system would refuse it at
    /// boot).
    #[test]
    fn an_imported_pool_leaves_close_not_done() {
        use crate::sys::FakeRunner;
        let l = corpus_layout("debian13-zfs");
        let d = l.disk("vda").unwrap();
        let (t, _) = blank_rescue("load-exec-pool-open", d.size_bytes / 512);
        let sig = d.table.as_ref().unwrap().id.clone().unwrap();
        let sig = u32::from_str_radix(sig.trim_start_matches("0x"), 16).unwrap();
        let mut mbr = vec![0u8; 512];
        mbr[440..444].copy_from_slice(&sig.to_le_bytes());
        for (slot, p) in d.parts.iter().enumerate() {
            let (start, n) = (p.start_lba as u32, p.sectors as u32);
            let boot = if slot == 0 { 0x80 } else { 0 };
            crate::parttable::build::mbr_entry(&mut mbr, slot, boot, 0x83, start, n);
        }
        t.file("/dev/vdb", &mbr);
        for p in &d.parts {
            let b = format!("/sys/block/vdb/vdb{}", p.number);
            t.file(&format!("{b}/dev"), format!("253:{}\n", 16 + p.number))
                .file(&format!("{b}/partition"), format!("{}\n", p.number))
                .file(&format!("{b}/start"), format!("{}\n", p.start_lba))
                .file(&format!("{b}/size"), format!("{}\n", p.sectors))
                .dir(&format!("{b}/holders"));
        }
        let uuid = |n: &str| {
            l.content(n)
                .and_then(|v| v.get("uuid"))
                .and_then(|u| {
                    u.as_str()
                        .map(str::to_string)
                        .or_else(|| u.as_u64().map(|n| n.to_string()))
                })
                .unwrap()
        };
        t.file(
            "/dev/vdb1",
            with_uuid(
                crate::probe::ext::sample::image(0, 0, 0, ""),
                1024 + 104,
                &uuid("vda1"),
            ),
        );
        t.file(
            "/dev/vdb2",
            with_uuid(crate::probe::misc::sample::swap(16, ""), 1036, &uuid("vda2")),
        );
        let guid: u64 = uuid("vda3").parse().unwrap();
        let label = crate::json::parse(&format!(
            r#"{{"version": 5000, "name": "rpool", "state": 0, "txg": 4, "pool_guid": {guid}, "guid": 2, "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": 2, "path": "/dev/vda3"}}}}"#
        ))
        .unwrap();
        t.file(
            "/dev/vdb3",
            crate::probe::zfs::pack::vdev(4 << 20, &label),
        );
        let o = opts_of(&["--map", "vda=vdb", "--only", "status"]);
        let rows = |vdevs: &str| {
            let mut r = FakeRunner::default();
            if !vdevs.is_empty() {
                r = r
                    .with("zpool list -H -o name,altroot", "rpool\t/mnt/bko-target\n")
                    .with(
                        "zpool status -P",
                        &format!("  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME         STATE     READ WRITE CKSUM\n\trpool        ONLINE       0     0     0\n{vdevs}\nerrors: No known data errors\n"),
                    );
            }
            let s = Sys::new(t.root(), Box::new(r), true);
            let (rows, _) = status::rows(&l, &o, &s);
            let of = |st: Stage| rows.iter().find(|x| x.0 == st).unwrap().clone();
            (of(Stage::Assemble), of(Stage::Close))
        };
        // Exported: closed.
        let (_, close) = rows("");
        assert_eq!(close.1, State::Done, "{close:?}");
        // Imported on the target: assembled, and still open.
        let (assemble, close) = rows("\t  /dev/vdb3  ONLINE       0     0     0\n");
        assert_eq!(assemble.1, State::Done, "{assemble:?}");
        assert_eq!(close.1, State::NotDone, "{close:?}");
    }

    /// The source's own disk under the sample BIOS layout, with /boot, swap
    /// and / where the dump has them (PARTS: slot, start, sectors).
    fn own_mbr(parts: &[(usize, u32, u32)]) -> Vec<u8> {
        let mut table = vec![0u8; 512];
        table[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
        for &(slot, start, n) in parts {
            crate::parttable::build::mbr_entry(&mut table, slot, 0, 0x83, start, n);
        }
        table
    }

    /// Audit mut-1: text mode, no --erase.  The source's own disk, changed
    /// since the dump (/ made smaller, a fourth partition with new data),
    /// keeps the source's MBR signature, so `check_target` takes it for
    /// load's own and --through runs the partition stage over it.
    /// layload.md, "Safety" 2: a disk that isn't blank is only wiped when
    /// named with --erase.
    #[test]
    fn through_does_not_wipe_a_changed_disk_without_erase() {
        use crate::load::layout::sample;
        use crate::sys::FakeRunner;
        let table = own_mbr(&[
            (0, 2048, 1_953_792),
            (1, 1_955_840, 3_905_536),
            (2, 5_861_376, 19_972_096),
            (3, 25_833_472, 7_720_960),
        ]);
        let t = rescue("load-exec-changed-disk", &table);
        t.partition("vdb", "vdb4", "253:20", 4, 25_833_472, 7_720_960, &[]);
        t.file(
            "/dev/vdb4",
            crate::probe::ext::sample::image(0x0004, 0x0002 | 0x0040, 0x0001, "photos"),
        );
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let o = opts_of(&["--map", "vda=vdb", "--through", "format", "--commit"]);
        // The disk holds a filesystem the layout doesn't have.
        let p = crate::load::target::prepare(&l, &o, &s);
        let uuids = &p.system.disk("vdb").unwrap().uuids;
        let ours = crate::load::target::layout_uuids(&l);
        assert!(
            uuids.iter().any(|u| !ours.contains(u)),
            "the test's new data isn't seen: {uuids:?}"
        );
        let ran = RefCell::new(Vec::new());
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            ran.borrow_mut().push(c.argv.join(" "));
            Ok(Vec::new())
        };
        let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
        assert!(!err.contains("isn't installed here"), "{err}");
        let wiped: Vec<String> = ran
            .borrow()
            .iter()
            .filter(|c| c.starts_with("wipefs ") || c.starts_with("sfdisk "))
            .cloned()
            .collect();
        assert!(
            wiped.is_empty(),
            "no --erase, yet (exit {code}) the disk was wiped: {wiped:?}\n{out}{err}"
        );
    }

    /// Audit mut-10: --erase by a /dev/disk/by-id link (what bko-rescue
    /// passes, holt-json.md "by_id") isn't matched by `is_erased`.  On the
    /// source's own disk as found, text mode then takes the old system for
    /// the restore: partition, format and restore are all "done already",
    /// boot runs on the old system, and the run ends 0 with nothing
    /// restored.  By its /dev path the same run wipes and restores.
    #[test]
    fn through_takes_erase_by_id_for_the_disk_it_names() {
        use crate::load::layout::sample;
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let mut wrong = Vec::new();
        for erase in ["/dev/vdb", "/dev/disk/by-id/virtio-tgt"] {
            let (t, s) = blank_rescue("load-exec-erase-by-id", 33_554_432);
            t.symlink("/dev/disk/by-id/virtio-tgt", "../../vdb");
            t.file(
                "/dev/vdb",
                own_mbr(&[
                    (0, 2048, 1_953_792),
                    (1, 1_955_840, 3_905_536),
                    (2, 5_861_376, 27_693_056),
                ]),
            );
            // The old system: the layout's own filesystems, and its files.
            for (tool, dev) in [
                ("mke2fs", "/dev/vdb1"),
                ("mkswap", "/dev/vdb2"),
                ("mkfs.btrfs", "/dev/vdb3"),
            ] {
                mkfs_leaves(&t, &l, &Cmd::new(&[tool, dev]));
            }
            t.file("/mnt/bko-target/etc/fstab", "")
                .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
            let o = opts_of(&[
                "--map",
                "vda=vdb",
                "--erase",
                erase,
                "--repo",
                "/srv/r",
                "--password-file",
                "/k/pw",
                "--through",
                "close",
                "--commit",
            ]);
            let (wiped, archived) = (Cell::new(false), Cell::new(false));
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                let tool = c.argv.first().map(String::as_str);
                if tool == Some("wipefs") {
                    wiped.set(true);
                }
                if tool == Some("mount") {
                    t.file("/proc/self/mountinfo", "36 35 0:50 / /mnt/bko-target rw - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw - ext4 /dev/vdb1 rw\n");
                }
                // Close's, the whole tree.
                if closes_the_tree(c) {
                    t.file("/proc/self/mountinfo", "");
                }
                mkfs_leaves(&t, &l, c);
                if c.archiver {
                    archived.set(true);
                }
                Ok(Vec::new())
            };
            let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
            assert!(!err.contains("isn't installed here"), "{err}");
            // A refusal is fine; a run that ends 0 must have wiped the disk
            // and run the archiver.
            if code == EXIT_OK && !(wiped.get() && archived.get()) {
                wrong.push(format!(
                    "--erase {erase}: exit 0, wiped: {}, archiver run: {}, {:?}",
                    wiped.get(),
                    archived.get(),
                    heads(&out)
                ));
            }
        }
        assert!(wrong.is_empty(), "nothing was restored: {wrong:#?}");
    }

    /// Audit mut-1's gate in text mode, on the source's own disk as found,
    /// unchanged (its table and filesystems the layout's, the old system's
    /// /etc): a run that would wipe it, `--only partition --commit` with no
    /// --erase, is refused before any command runs.  With this session's
    /// partition record for the disk the gate lets it through, where what is
    /// in the partitions is older than that.
    #[test]
    fn only_partition_onto_the_own_disk_without_erase_is_refused_in_text_mode() {
        use crate::load::layout::sample;
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let (t, s) = blank_rescue("load-exec-own-disk-no-erase", 33_554_432);
        t.file(
            "/dev/vdb",
            own_mbr(&[
                (0, 2048, 1_953_792),
                (1, 1_955_840, 3_905_536),
                (2, 5_861_376, 27_693_056),
            ]),
        );
        for (tool, dev) in [
            ("mke2fs", "/dev/vdb1"),
            ("mkswap", "/dev/vdb2"),
            ("mkfs.btrfs", "/dev/vdb3"),
        ] {
            mkfs_leaves(&t, &l, &Cmd::new(&[tool, dev]));
        }
        t.file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
        let o = opts_of(&[
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "partition",
            "--commit",
        ]);
        let ran = RefCell::new(Vec::new());
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            ran.borrow_mut().push(c.argv.join(" "));
            Ok(Vec::new())
        };
        let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
        assert!(!err.contains("isn't installed here"), "{err}");
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
        assert!(
            err.contains("this session has no record that load wrote it; give --erase /dev/vdb to wipe it"),
            "{err}"
        );
        assert!(ran.borrow().is_empty(), "{:?}", ran.borrow());
        // This session's record: load wrote that table.  But a restore may
        // be there, until it knows the file systems too: then no gate.
        let m = crate::load::target::prepare(&l, &o, &s).mapping;
        let (path, text) = &m.records[0];
        t.file(path, text.as_str());
        let gates = || {
            let p = plan::check(&l, &o, &s).problems;
            let code = crate::load::codes::ProblemCode::EraseRequired;
            let p = p.iter().filter(|x| x.code == code);
            p.map(ToString::to_string).collect::<Vec<_>>()
        };
        assert_eq!(
            gates(),
            [
                "vda -> /dev/vdb: as far as load can tell, a restore may be in /dev/vdb1 (ext2); give --erase /dev/vdb to wipe it"
            ]
        );
        anew::all_older(&l, &o, &s);
        assert_eq!(gates(), Vec::<String>::new());
    }

    /// The VM re-check of audit mut-1's text-mode gate (recheck-erase.md,
    /// R1, R3 and the loader repair): a rescue reboot forgets this
    /// session's partition records, and text mode's `--only open` adopts
    /// no disk it can't tell from the source's own, so the gate refused
    /// every later stage of a legitimate resume ("give --erase") and
    /// `--only close` could never end 0.  The restore's disks hold the
    /// layout's table and filesystems: `--only mount`, `restore`, `boot`,
    /// `close`, an `--only open` then `--only boot` repair, and `--through
    /// close` wipe nothing and go on without --erase, as before the gate.
    /// A stage that would make something anew there (`--only partition`,
    /// `--only format`) still needs --erase.  On a disk with no serial or
    /// WWID on either side (virtio), after `--through format` (R3); on the
    /// source's own disk (its WWID the dump's), after `--through format`
    /// (R1) and after a finished restore (the repair).
    #[test]
    fn a_text_resume_after_a_reboot_needs_no_erase() {
        use crate::load::codes::ProblemCode;
        use crate::load::layout::sample;
        use crate::load::target::{self, NotResumable};
        let wwid = r#""model": null, "serial": null, "wwid": "naa.5000c500a1b2c3d4","#;
        for (own, restored) in [(false, false), (true, false), (true, true)] {
            let j = if own {
                sample::bios_mbr().replacen(r#""model": null, "serial": null, "wwid": null,"#, wwid, 1)
            } else {
                sample::bios_mbr()
            };
            let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
            let (t, s) = blank_rescue("load-exec-resume-no-erase", 33_554_432);
            if own {
                t.file("/sys/block/vdb/device/wwid", "naa.5000c500a1b2c3d4\n");
            }
            t.file(
                "/dev/vdb",
                own_mbr(&[
                    (0, 2048, 1_953_792),
                    (1, 1_955_840, 3_905_536),
                    (2, 5_861_376, 27_693_056),
                ]),
            );
            for (tool, dev) in [
                ("mke2fs", "/dev/vdb1"),
                ("mkswap", "/dev/vdb2"),
                ("mkfs.btrfs", "/dev/vdb3"),
            ] {
                mkfs_leaves(&t, &l, &Cmd::new(&[tool, dev]));
            }
            if restored {
                t.file("/mnt/bko-target/etc/fstab", "")
                    .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
            }
            let case = format!("own {own}, restored {restored}");
            let a = |extra: &[&str]| {
                let mut v = vec![
                    "--map",
                    "vda=vdb",
                    "--repo",
                    "/srv/r",
                    "--password-file",
                    "/k/pw",
                ];
                v.extend_from_slice(extra);
                opts_of(&v)
            };
            // What the VM saw: no record, and not a disk open adopts.
            let p = target::prepare(&l, &a(&[]), &s);
            let tgt = p.system.disk("vdb").unwrap();
            let src = l.disk("vda").unwrap();
            assert!(!target::load_wrote(&l, src, tgt, &s), "{case}");
            let why = if own {
                NotResumable::SameIdentity
            } else {
                NotResumable::UnknownIdentity
            };
            assert_eq!(target::resumable(&l, src, tgt), Err(why), "{case}");
            let gated = |extra: &[&str]| {
                plan::check(&l, &a(extra), &s)
                    .problems
                    .iter()
                    .any(|x| x.code == ProblemCode::EraseRequired)
            };
            for stage in ["mount", "restore", "boot", "close"] {
                assert!(!gated(&["--only", stage]), "{case}: --only {stage}");
            }
            assert!(!gated(&["--through", "close"]), "{case}: --through close");
            assert!(!gated(&[]), "{case}: the plan");
            for stage in ["partition", "format"] {
                assert!(gated(&["--only", stage]), "{case}: --only {stage}");
            }
            // The runs themselves: none refused, nothing wiped or made.
            let ran = RefCell::new(Vec::new());
            let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                ran.borrow_mut().push(c.argv.join(" "));
                Ok(Vec::new())
            };
            for stage in ["open", "mount", "boot", "close"] {
                let o = a(&["--only", stage, "--commit"]);
                let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
                assert_ne!(code, EXIT_PLAN_PROBLEMS, "{case}: --only {stage}: {out}{err}");
                assert!(!err.contains("--erase"), "{case}: --only {stage}: {err}");
            }
            let made: Vec<String> = ran
                .borrow()
                .iter()
                .filter(|c| {
                    ["wipefs", "sfdisk", "mke2fs", "mkswap", "mkfs"]
                        .iter()
                        .any(|w| c.starts_with(w))
                })
                .cloned()
                .collect();
            assert!(made.is_empty(), "{case}: {made:?}");
        }
    }

    /// Audit mut-1, residual 1 of its text-mode gate: a run that wipes
    /// nothing (`--only mount`, `restore`, `boot`, `close`, `--through`
    /// over stages read as done) goes on without --erase onto a target with
    /// no record, as a resume after a reboot must.  But when this session's
    /// records (a partition record, restore.started) put the source disk on
    /// another disk, a run with no --map lands on the source's own disk
    /// (mapped by its WWID) and would restore over the old system in place:
    /// still refused, naming the disk the records name and what to pass.
    /// With no record (a reboot cleared them), as before; under --json the
    /// gate's own text, unchanged.
    #[test]
    fn a_text_resume_onto_another_disk_than_the_records_is_refused() {
        use crate::load::codes::ProblemCode;
        use crate::load::layout::sample;
        use crate::load::target;
        let wwid = r#""model": null, "serial": null, "wwid": "naa.5000c500a1b2c3d4","#;
        let j = sample::bios_mbr().replacen(
            r#""model": null, "serial": null, "wwid": null,"#,
            wwid,
            1,
        );
        let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
        let (t, s) = blank_rescue("load-exec-resume-elsewhere", 33_554_432);
        // The source's own disk as found: the layout's table, filesystems
        // and the old system's /etc.
        t.file("/sys/block/vdb/device/wwid", "naa.5000c500a1b2c3d4\n");
        t.file(
            "/dev/vdb",
            own_mbr(&[
                (0, 2048, 1_953_792),
                (1, 1_955_840, 3_905_536),
                (2, 5_861_376, 27_693_056),
            ]),
        );
        for (tool, dev) in [
            ("mke2fs", "/dev/vdb1"),
            ("mkswap", "/dev/vdb2"),
            ("mkfs.btrfs", "/dev/vdb3"),
        ] {
            mkfs_leaves(&t, &l, &Cmd::new(&[tool, dev]));
        }
        t.file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
        // The disk this session's restore went to (--map vda=vdc).
        t.disk("vdc", "253:32", &[], 512)
            .file("/sys/block/vdc/size", "33554432\n");
        let a = |extra: &[&str]| {
            let mut v = vec!["--repo", "/srv/r", "--password-file", "/k/pw"];
            v.extend_from_slice(extra);
            opts_of(&v)
        };
        // With no --map, vda goes to its own disk, by its WWID.
        assert_eq!(
            target::prepare(&l, &a(&[]), &s).mapping.pairs,
            vec![("vda".to_string(), "vdb".to_string())]
        );
        let gate = |extra: &[&str]| -> Vec<String> {
            plan::check(&l, &a(extra), &s)
                .problems
                .iter()
                .filter(|x| x.code == ProblemCode::EraseRequired)
                .map(|x| x.text.clone())
                .collect()
        };
        let resumes: [&[&str]; 5] = [
            &["--only", "mount"],
            &["--only", "restore"],
            &["--only", "boot"],
            &["--only", "close"],
            &["--through", "close"],
        ];
        // No record (a reboot cleared them): not refused, as on origin/main.
        for r in resumes {
            assert!(gate(r).is_empty(), "{r:?}: {:?}", gate(r));
        }
        // This session's partition record of vda, on vdc.
        let other = target::prepare(&l, &a(&["--map", "vda=vdc"]), &s).mapping;
        let (path, text) = other.records[0].clone();
        assert!(path.ends_with("/partitioned/vdc"), "{path}");
        t.file(&path, text.as_str());
        for r in resumes {
            let g = gate(r);
            assert_eq!(g.len(), 1, "{r:?}: {g:?}");
            assert!(
                g[0].contains("this session's records put vda on /dev/vdc (its partition record), not on /dev/vdb"),
                "{r:?}: {}",
                g[0]
            );
            assert!(g[0].contains("give --map vda=vdc"), "{r:?}: {}", g[0]);
            assert!(g[0].contains("give --erase /dev/vdb"), "{r:?}: {}", g[0]);
            assert!(g[0].contains("with no --map"), "{r:?}: {}", g[0]);
        }
        // Given as --map vda=vdb, the same, without what no --map does.
        let g = gate(&["--map", "vda=vdb", "--only", "restore"]);
        assert_eq!(g.len(), 1, "{g:?}");
        assert!(!g[0].contains("with no --map"), "{}", g[0]);
        // The run itself: refused before any command, exit 4.
        let ran = RefCell::new(Vec::new());
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            ran.borrow_mut().push(c.argv.join(" "));
            Ok(Vec::new())
        };
        let o = a(&["--only", "restore", "--commit"]);
        let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}{err}");
        assert!(err.contains("--map vda=vdc"), "{err}");
        assert!(ran.borrow().is_empty(), "{:?}", ran.borrow());
        // What the message says to pass: the records' disk, not refused.
        assert!(gate(&["--map", "vda=vdc", "--only", "restore"]).is_empty());
        // A run that wipes is refused as it was, by the gate's own text.
        let g = gate(&["--only", "partition"]);
        assert_eq!(g.len(), 1, "{g:?}");
        assert!(g[0].contains("this session has no record that load wrote it; give --erase /dev/vdb to wipe it"), "{}", g[0]);
        // --json: unchanged, the gate's own text.
        let g = gate(&["--json", "--only", "restore"]);
        assert_eq!(g.len(), 1, "{g:?}");
        assert!(!g[0].contains("records put"), "{}", g[0]);
        // A record of another dump's: none of this layout's.
        let first = text.lines().next().unwrap();
        t.file(&path, text.replacen(first, "layout otherhost 2020-01-01T00:00:00Z", 1));
        for r in resumes {
            assert!(gate(r).is_empty(), "{r:?}: {:?}", gate(r));
        }
        std::fs::remove_file(t.p(&path)).unwrap();
        // restore.started of this layout, onto vdc.
        t.file(
            &status::restore_started_marker(),
            status::restore_mark_text(&l, &other),
        );
        for r in resumes {
            let g = gate(r);
            assert_eq!(g.len(), 1, "{r:?}: {g:?}");
            assert!(
                g[0].contains("put vda on /dev/vdc (restore.started)"),
                "{r:?}: {}",
                g[0]
            );
        }
        // restore.started onto vdb itself: this target's, not refused.
        let own = target::prepare(&l, &a(&[]), &s).mapping;
        t.file(
            &status::restore_started_marker(),
            status::restore_mark_text(&l, &own),
        );
        for r in resumes {
            assert!(gate(r).is_empty(), "{r:?}: {:?}", gate(r));
        }
    }

    /// Audit resume-no-map-in-place (the cross-reboot half of mut-1's
    /// residual 1; VM b5-resume, case Tm): a restore onto another disk
    /// (--map vda=vdc --through format), then a rescue reboot, which
    /// clears this session's records, then a resume with no --map.  The
    /// mapping takes the source's own disk by its WWID, and `--only
    /// restore` wrote the backup's older files over the old system in
    /// place, exit 0.  What tells it from a legitimate in-place resume on
    /// the own disks (VM Lm, which must still go on): another attached
    /// disk, known to be another disk (its WWID differs), carries the
    /// source disk's identifiers (its table's, or its filesystems' UUIDs).
    /// Such a run is refused, naming that disk, with --map to either disk
    /// as the way on.  None found (no such disk, one with no identity to
    /// tell it from the own disk, a second path with the own disk's WWID,
    /// a bystander, a foreign disk): as before.  A run that wipes keeps the
    /// gate's own text; --json is unchanged.
    #[test]
    fn a_text_resume_with_no_map_beside_an_earlier_restores_disk_is_refused() {
        use crate::load::codes::ProblemCode;
        use crate::load::layout::sample;
        use crate::load::target;
        let wwid = r#""model": null, "serial": null, "wwid": "naa.5000c500a1b2c3d4","#;
        let j = sample::bios_mbr().replacen(
            r#""model": null, "serial": null, "wwid": null,"#,
            wwid,
            1,
        );
        let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
        let (t, s) = blank_rescue("load-exec-resume-carried", 33_554_432);
        // The source's own disk as found (the machine as it is now).
        t.file("/sys/block/vdb/device/wwid", "naa.5000c500a1b2c3d4\n");
        let table = own_mbr(&[
            (0, 2048, 1_953_792),
            (1, 1_955_840, 3_905_536),
            (2, 5_861_376, 27_693_056),
        ]);
        t.file("/dev/vdb", table.clone());
        for (tool, dev) in [
            ("mke2fs", "/dev/vdb1"),
            ("mkswap", "/dev/vdb2"),
            ("mkfs.btrfs", "/dev/vdb3"),
        ] {
            mkfs_leaves(&t, &l, &Cmd::new(&[tool, dev]));
        }
        t.file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
        let a = |extra: &[&str]| {
            let mut v = vec!["--repo", "/srv/r", "--password-file", "/k/pw"];
            v.extend_from_slice(extra);
            opts_of(&v)
        };
        let gate = |extra: &[&str]| -> Vec<crate::load::codes::Problem> {
            plan::check(&l, &a(extra), &s)
                .problems
                .into_iter()
                .filter(|x| x.code == ProblemCode::EraseRequired)
                .collect()
        };
        let resumes: [&[&str]; 5] = [
            &["--only", "mount"],
            &["--only", "restore"],
            &["--only", "boot"],
            &["--only", "close"],
            &["--through", "close"],
        ];
        let not_gated = |case: &str| {
            for r in resumes {
                let g = gate(r);
                assert!(g.is_empty(), "{case}: {r:?}: {g:?}");
            }
        };
        // Lm: the own disk alone, no record: goes on, as on origin/main.
        assert_eq!(
            target::prepare(&l, &a(&[]), &s).mapping.pairs,
            vec![("vda".to_string(), "vdb".to_string())]
        );
        not_gated("own disk alone");
        // A blank disk beside it (a restore that never wrote it).
        t.disk("vdc", "253:32", &[], 512)
            .file("/sys/block/vdc/size", "33554432\n")
            .file("/sys/block/vdc/device/wwid", "naa.5000c500deadbeef\n");
        not_gated("blank vdc");
        // Tm: vdc, another disk by its WWID, holds the layout's table, as
        // the partition stage of a restore onto it left it.
        t.file("/dev/vdc", table.clone());
        for r in resumes {
            let g = gate(r);
            assert_eq!(g.len(), 1, "{r:?}: {g:?}");
            let x = &g[0].text;
            assert!(x.contains("vda -> /dev/vdb: with no --map"), "{r:?}: {x}");
            assert!(x.contains("/dev/vdc (16 GiB"), "{r:?}: {x}");
            assert!(x.contains("carries vda's identifiers too"), "{r:?}: {x}");
            assert!(x.contains("give --map vda=vdc"), "{r:?}: {x}");
            assert!(x.contains("or --map vda=vdb"), "{r:?}: {x}");
            assert_eq!(g[0].str_field("target"), Some("vdb"), "{r:?}");
            assert_eq!(
                g[0].field("carried_on"),
                Some(&crate::json::Value::from(vec!["vdc".to_string()])),
                "{r:?}"
            );
        }
        // The run itself: refused before any command, exit 4.
        let ran = RefCell::new(Vec::new());
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            ran.borrow_mut().push(c.argv.join(" "));
            Ok(Vec::new())
        };
        for stage in ["mount", "restore", "boot", "close"] {
            let o = a(&["--only", stage, "--commit"]);
            let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "--only {stage}: {out}{err}");
            assert!(err.contains("--map vda=vdc"), "--only {stage}: {err}");
        }
        assert!(ran.borrow().is_empty(), "{:?}", ran.borrow());
        // The ways on: --map to the earlier restore's disk, or to the own
        // disk, named by hand.  (vdc holds only the table here, so
        // --through close would format it: the gate's own refusal.)
        for m in ["vda=vdc", "vda=vdb"] {
            for r in &resumes[..4] {
                let mut v = vec!["--map", m];
                v.extend_from_slice(r);
                assert!(gate(&v).is_empty(), "--map {m} {r:?}: {:?}", gate(&v));
            }
        }
        // A run that wipes: the gate's own text, as before.
        let g = gate(&["--only", "partition"]);
        assert_eq!(g.len(), 1, "{g:?}");
        assert!(g[0].text.contains("give --erase /dev/vdb to wipe it"), "{}", g[0].text);
        assert!(!g[0].text.contains("identifiers too"), "{}", g[0].text);
        // --erase of the own disk: no gate.
        assert!(gate(&["--erase", "/dev/vdb", "--only", "restore"]).is_empty());
        // --json: the gate's own text, unchanged.
        let g = gate(&["--json", "--only", "restore"]);
        assert_eq!(g.len(), 1, "{g:?}");
        assert!(!g[0].text.contains("identifiers too"), "{}", g[0].text);
        // vdc left alone by name: the user knows of it.
        for by in [&["--exclude-disk", "vdc"][..], &["--only-disk", "vdb"][..]] {
            for r in resumes {
                let mut v = by.to_vec();
                v.extend_from_slice(r);
                assert!(gate(&v).is_empty(), "{v:?}: {:?}", gate(&v));
            }
        }
        // vdc with the own disk's WWID (a second path to it), or none (it
        // can't be told from the own disk): not another disk, as before.
        t.file("/sys/block/vdc/device/wwid", "naa.5000c500a1b2c3d4\n");
        not_gated("vdc a second path");
        std::fs::remove_file(t.p("/sys/block/vdc/device/wwid")).unwrap();
        not_gated("vdc with no WWID");
        t.file("/sys/block/vdc/device/wwid", "naa.5000c500deadbeef\n");
        // No table there, only one of vda's filesystems (its /boot's UUID),
        // as format leaves a disk the table of which was rewritten since.
        let boot = l
            .content("vda1")
            .and_then(|v| v.get("uuid"))
            .and_then(crate::json::Value::as_str)
            .unwrap()
            .to_string();
        t.file(
            "/dev/vdc",
            with_uuid(crate::probe::ext::sample::image(0, 0, 0, ""), 1024 + 104, &boot),
        );
        let g = gate(&["--only", "restore"]);
        assert_eq!(g.len(), 1, "{g:?}");
        assert!(g[0].text.contains("give --map vda=vdc"), "{}", g[0].text);
        // A foreign filesystem there: not this layout's, as before.
        t.file(
            "/dev/vdc",
            with_uuid(
                crate::probe::ext::sample::image(0, 0, 0, ""),
                1024 + 104,
                "0badc0de-0000-4000-8000-000000000001",
            ),
        );
        not_gated("a foreign disk");
        assert!(gate(&["--map", "vda=vdb", "--through", "close"]).is_empty());
    }

    /// Audit mut-1, residual 2 of its text-mode gate (mut-10b with no
    /// --erase): `--through close --commit` onto the source's own disk as
    /// found, unchanged, wipes nothing, so the gate lets it by, and it
    /// skips partition, format and restore as done already and ends 0, as
    /// on origin/main.  It now says, as a WARNING, that nothing was
    /// restored and why; the exit stays 0.  A run after this session's own
    /// restore (restore.started) says nothing of it; under --json the gate
    /// refuses the run, so it can't come about there.
    #[test]
    fn through_close_onto_the_own_disk_without_erase_says_nothing_was_restored() {
        use crate::load::codes::ProblemCode;
        use crate::load::layout::sample;
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let (t, s) = blank_rescue("load-exec-own-disk-restored-nothing", 33_554_432);
        t.file(
            "/dev/vdb",
            own_mbr(&[
                (0, 2048, 1_953_792),
                (1, 1_955_840, 3_905_536),
                (2, 5_861_376, 27_693_056),
            ]),
        );
        for (tool, dev) in [
            ("mke2fs", "/dev/vdb1"),
            ("mkswap", "/dev/vdb2"),
            ("mkfs.btrfs", "/dev/vdb3"),
        ] {
            mkfs_leaves(&t, &l, &Cmd::new(&[tool, dev]));
        }
        t.file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
        let a = |extra: &[&str]| {
            let mut v = vec![
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--password-file",
                "/k/pw",
                "--through",
                "close",
            ];
            v.extend_from_slice(extra);
            opts_of(&v)
        };
        let archived = Cell::new(false);
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            if c.argv.first().map(String::as_str) == Some("mount") {
                t.file("/proc/self/mountinfo", "36 35 0:50 / /mnt/bko-target rw - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw - ext4 /dev/vdb1 rw\n");
            }
            if closes_the_tree(c) {
                t.file("/proc/self/mountinfo", "");
            }
            if c.archiver {
                archived.set(true);
            }
            Ok(Vec::new())
        };
        let o = a(&["--commit"]);
        let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(!archived.get(), "{out}");
        let h = heads(&out);
        for st in ["partition", "format", "restore"] {
            assert!(h.contains(&format!("# ---- {st}: done already")), "{h:?}");
        }
        let warns: Vec<&str> = err.lines().filter(|l| l.contains("WARNING")).collect();
        assert_eq!(warns.len(), 1, "{err}");
        let w = warns[0];
        assert!(
            w.starts_with("bko-holt load: WARNING: nothing was restored: no stage made or restored anything, because the plan found nothing to do (partition, format, restore were skipped as done already)"),
            "{w}"
        );
        assert!(w.contains("run again with --erase /dev/vdb"), "{w}");
        assert!(
            std::fs::read_to_string(t.p(&format!("{RUN_DIR}/log/load.log")))
                .unwrap()
                .contains("WARNING: nothing was restored"),
        );
        // Without --commit, the disks mounted (by an `--only mount`): what
        // the run would do.
        t.file("/proc/self/mountinfo", "36 35 0:50 / /mnt/bko-target rw - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw - ext4 /dev/vdb1 rw\n");
        let o = a(&[]);
        let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(
            err.contains("WARNING: this run would restore nothing: "),
            "{out}{err}"
        );
        // After this session's restore onto the disk: a resume, nothing said
        // of it (that nothing names the snapshot is said: load/snapid.rs).
        let m = crate::load::target::prepare(&l, &o, &s).mapping;
        t.file(
            &status::restore_started_marker(),
            status::restore_mark_text(&l, &m),
        );
        let o = a(&["--commit"]);
        let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(!err.contains("WARNING: nothing was restored"), "{err}");
        // Under --json the gate refuses it before any stage.
        let p = plan::check(&l, &a(&["--json", "--commit"]), &s);
        assert!(
            p.problems.iter().any(|x| x.code == ProblemCode::EraseRequired),
            "{:?}",
            p.problems
        );
    }

    /// Audit b5 text-commit-notes: a text `--through close --commit` printed
    /// none of the plan's notes (stdout the stage lines alone, stderr
    /// empty), so a run straight from the plan's "To run it" line, or a
    /// rerun, never showed a WARNING that a partition won't come back.
    /// Now the notes come before the first stage, as the plan words them,
    /// and the WARNINGs again on stderr at the end; a dry run says them
    /// too.  Nothing the run does changes.  The layout: the bios_mbr
    /// sample with vda2 an NTFS at /win that fstab mounts at boot (a
    /// WARNING: format leaves it empty) and /boot's line ambiguous (a plain
    /// note); the target the source's own disk, every stage done already.
    #[test]
    fn audit_b5_text_commit_says_the_plans_notes() {
        use crate::load::layout::sample;
        let text = sample::bios_mbr()
            .replacen(
                r#"{"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                r#"{"type": "ntfs", "usage": "filesystem", "uuid": "5E5E5E5E00000002", "label": "win"}"#,
                1,
            )
            .replacen(
                r#"{"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                r#"{"spec": "UUID=5E5E5E5E00000002", "file": "/win", "type": "ntfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                1,
            )
            .replacen(
                r#""passno": 2, "resolves_to": "vda1"}"#,
                r#""passno": 2, "resolves_to": "vda1", "ambiguous": {"devices": ["vda1", "vda3"], "picked_by": "first"}}"#,
                1,
            );
        let l = Layout::from_json(crate::json::parse(&text).unwrap()).unwrap();
        let (t, s) = blank_rescue("load-exec-b5-text-notes", 33_554_432);
        t.file(
            "/dev/vdb",
            own_mbr(&[
                (0, 2048, 1_953_792),
                (1, 1_955_840, 3_905_536),
                (2, 5_861_376, 27_693_056),
            ]),
        );
        for (tool, dev) in [("mke2fs", "/dev/vdb1"), ("mkfs.btrfs", "/dev/vdb3")] {
            mkfs_leaves(&t, &l, &Cmd::new(&[tool, dev]));
        }
        t.file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
        let a = |extra: &[&str]| {
            let mut v = vec![
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--password-file",
                "/k/pw",
                "--through",
                "close",
            ];
            v.extend_from_slice(extra);
            opts_of(&v)
        };
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            if c.argv.first().map(String::as_str) == Some("mount") {
                t.file("/proc/self/mountinfo", "36 35 0:50 / /mnt/bko-target rw - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw - ext4 /dev/vdb1 rw\n");
            }
            if closes_the_tree(c) {
                t.file("/proc/self/mountinfo", "");
            }
            Ok(Vec::new())
        };
        let o = a(&["--commit"]);
        let p = plan::check(&l, &o, &s);
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        let warns: Vec<&str> = p
            .notes
            .iter()
            .map(|n| n.text.as_str())
            .filter(|n| n.contains("WARNING"))
            .collect();
        assert!(
            warns.iter().any(|n| n.contains("fstab's /win (ntfs)")),
            "{:?}",
            p.notes
        );
        assert!(
            p.notes.iter().any(|n| !n.contains("WARNING")),
            "{:?}",
            p.notes
        );
        for o in [a(&["--commit"]), a(&[])] {
            let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
            assert_eq!(code, EXIT_OK, "{out}{err}");
            // Every note, before the first stage's line.
            let first = out.find("# ---- ").expect(&out);
            let notes_at = out.find("# Notes (the plan's):\n").expect(&out);
            assert!(notes_at < first, "{out}");
            for n in &p.notes {
                let at = out.find(&format!("#   - {n}\n")).expect(&out);
                assert!(at < first, "{out}");
            }
            // The WARNINGs again on stderr, each once; no other note.
            for w in &warns {
                assert_eq!(
                    err.matches(&format!("bko-holt load: {w}\n")).count(),
                    1,
                    "{err}"
                );
            }
            for n in p.notes.iter().filter(|n| !n.contains("WARNING")) {
                assert!(!err.contains(n.text.as_str()), "{err}");
            }
        }
        assert!(
            std::fs::read_to_string(t.p(&format!("{RUN_DIR}/log/load.log")))
                .unwrap()
                .contains("note: WARNING: fstab's /win (ntfs)"),
        );
    }

    /// Audit list A 9 (A36): a fitted disk's own notes (`fit.disks[].notes`,
    /// A36's "the XFS's allocation groups are made N each" among them) were
    /// in the plan's "Fit" lines only: a text `--commit`, and load.log,
    /// said `p.notes` alone.  Now they follow the plan's notes, each named
    /// by its disk, in the output and the log; the plan's text and hash
    /// stay as they were (they are not `p.notes`).  The layout: the
    /// bios_mbr sample on a 17 GiB vda whose partitions end at 16 GiB; the
    /// target a blank 16 GiB, so `--fit-largest` changes no partition and
    /// says so.  Only the partition stage, its steps faked: the notes come
    /// before it, and nothing here looks at what it does.
    #[test]
    fn audit_la9_text_commit_says_the_fits_notes() {
        use crate::load::layout::sample;
        let text = sample::bios_mbr().replacen(
            r#""size_bytes": 17179869184, "logical_sector_size": 512"#,
            r#""size_bytes": 18253611008, "logical_sector_size": 512"#,
            1,
        );
        let l = Layout::from_json(crate::json::parse(&text).unwrap()).unwrap();
        let (t, s) = blank_rescue("load-exec-la9-fit-notes", 33_554_432);
        let a = |extra: &[&str]| {
            let mut v = vec![
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--password-file",
                "/k/pw",
                "--fit-largest",
                "10",
                "--only",
                "partition",
            ];
            v.extend_from_slice(extra);
            opts_of(&v)
        };
        let step = |_: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| Ok(Vec::new());
        let p = plan::check(&l, &a(&["--commit"]), &s);
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        let fitted: Vec<String> = p.fit.disks[0].notes.clone();
        assert!(
            fitted.iter().any(|n| n.starts_with("no partition changes: ")),
            "{fitted:?}"
        );
        // Not the plan's own notes: those, and the plan's hash, unchanged.
        assert!(
            p.notes.iter().all(|n| !fitted.contains(&n.text)),
            "{:?}",
            p.notes
        );
        for o in [a(&["--commit"]), a(&[])] {
            let (_, out, _) = run_with(&l, &o, &s, &o.stages(), &step);
            let first = out.find("# ---- ").expect(&out);
            let notes_at = out.find("# Notes (the plan's):\n").expect(&out);
            assert!(notes_at < first, "{out}");
            for n in &fitted {
                let at = out
                    .find(&format!("#   - vda -> /dev/vdb, fitted: {n}\n"))
                    .expect(&out);
                assert!(at < first, "{out}");
            }
        }
        let log = std::fs::read_to_string(t.p(&format!("{RUN_DIR}/log/load.log"))).unwrap();
        for n in &fitted {
            assert!(
                log.contains(&format!("note: vda -> /dev/vdb, fitted: {n}\n")),
                "{log}"
            );
        }
    }

    /// Audit mut-1, the multi-disk way in: nothing changed on the target of
    /// vda, the source's own disk, but the other target is blank.  The
    /// partition stage runs for the blank one and takes every mapped disk:
    /// the first is wiped too, and no --erase names it (layload.md,
    /// "Safety" 2).
    #[test]
    fn an_own_disk_is_not_wiped_without_erase_for_another_disks_sake() {
        use crate::load::layout::sample;
        let two = sample::bios_mbr().replacen(
            r#""disks": ["#,
            r#""disks": [{"name": "vdy", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null,
              "partition_table": {"type": "dos", "sector_size": 512, "disk_signature": "77aa77aa"},
              "partitions": [{"name": "vdy1", "number": 1, "start_lba": 2048, "sectors": 100000, "type": "0x83", "bootable": false,
                "content": {"type": "swap", "usage": "other", "uuid": "77777777-0000-4000-8000-000000000007", "label": null, "page_size": 4096}}],
              "content": null},"#,
            1,
        );
        let t = rescue(
            "load-exec-own-disk-and-blank",
            &own_mbr(&[
                (0, 2048, 1_953_792),
                (1, 1_955_840, 3_905_536),
                (2, 5_861_376, 27_693_056),
            ]),
        );
        t.disk("vdc", "253:32", &[], 512)
            .file("/sys/block/vdc/size", "2097152\n");
        let s = Sys::new(
            t.root(),
            Box::new(crate::sys::FakeRunner::default()),
            true,
        );
        let l = Layout::from_json(crate::json::parse(&two).unwrap()).unwrap();
        let o = opts_of(&[
            "--map",
            "vda=vdb",
            "--map",
            "vdy=vdc",
            "--through",
            "partition",
            "--commit",
        ]);
        let ran = RefCell::new(Vec::new());
        let step = |c: &Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            ran.borrow_mut().push(c.argv.join(" "));
            Ok(Vec::new())
        };
        let (code, out, err) = run_with(&l, &o, &s, &o.stages(), &step);
        assert!(
            !ran.borrow().iter().any(|c| c == "wipefs --all /dev/vdb"),
            "no --erase, yet (exit {code}) /dev/vdb was wiped:\n{out}{err}"
        );
    }
}

// A btrfs snapshot that can't be made.  (Not in `tests`: testvm/test2/t2lib/rustcode.py
// follows no file of a module written out here.  Linux alone, as `mounted_tests`.)
#[cfg(all(test, target_os = "linux"))]
#[path = "exec/tests/late_tests.rs"]
mod late_tests;
