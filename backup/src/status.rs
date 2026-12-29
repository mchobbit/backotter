//! `bko-backup status [--json]` (docs/design/bko-backup.md, "CLI", build
//! step BB7).  It tells:
//!
//! - the last runs' results, and what runs now;
//! - the newest checked backup, and the newest complete one when that one
//!   lacks files;
//! - how many `bko-unchecked` snapshots are kept, and why;
//! - whether the repository is marked damaged;
//! - what setup is to be run again for;
//! - each stick written, against the newest checked backup;
//! - the next timer.
//!
//! It takes no lock (a run going on is no reason not to tell), only asks
//! who holds it, and writes nothing: the repository is opened as a dry run
//! opens it (the drive mounted read-only in its own namespace, no cache).
//! A repository it can't open is said, its code with it, and status still
//! tells the rest: its exit is 0 whenever it could tell, 2 when this
//! machine isn't set up.

use crate::api;
use crate::cli::{self, Command};
use crate::config::Target;
use crate::exit::Stop;
use crate::run::{self, Start, decide};
use crate::rustic::{Dumped, Snapshot, UNCHECKED};
use crate::setup::SetupHost;
use crate::state::{self, State};
use crate::store;
use bko_holt::json::{self, Obj, Value};
use std::fmt::Write as _;
use std::path::Path;

/// How many of the last runs status lists.
pub const RUNS_SHOWN: usize = 5;

/// One run's result, from its log folder's result.json.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    pub name: String,
    /// None: no result.json (a run going on, or killed before its end, or
    /// one that couldn't write it: `last_runs` tells the first), or one
    /// that can't be read.
    pub exit: Option<u64>,
    pub code: String,
    pub text: String,
    pub dry_run: bool,
    pub snapshot: Option<String>,
    /// The capture table's last line (how its file systems were read).
    pub capture_line: Option<String>,
}

/// RUNS (`Logs::runs`), the newest `RUNS_SHOWN`, newest first.
pub fn run_results(runs: &[store::RunFolder]) -> Vec<RunResult> {
    runs.iter().rev().take(RUNS_SHOWN).map(run_result).collect()
}

/// What the result.json of one run's folder says, or why it says nothing.
fn run_result((name, file): &store::RunFolder) -> RunResult {
    // autorewritten
    let without = |code: &str, text: String| RunResult {
        name: name.clone(),
        exit: None,
        code: code.into(),
        text,
        dry_run: false,
        snapshot: None,
        capture_line: None,
    };
    let unread = |why: &str| without("result_unread", format!("its result can't be read: {why}"));
    let bytes = match file {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return without(
                "no_result",
                "no result.json: the run was stopped before its end, or couldn't write its result"
                    .into(),
            );
        }
        Err(e) => return unread(e),
    };
    let Some(doc) = result_doc(bytes) else {
        return unread("result.json is damaged or cut short");
    };
    let string = |key: &str| doc.get_str(key).map(str::to_string);
    RunResult {
        name: name.clone(),
        exit: doc.get_u64("exit"),
        code: string("code").unwrap_or_default(),
        text: string("text").unwrap_or_default(),
        dry_run: doc.get_bool("dry_run") == Some(true),
        snapshot: string("snapshot"),
        // "0 of 0 file systems ...": the run stopped before it read any.
        capture_line: string("capture_line")
            .filter(|line| !line.is_empty() && !line.starts_with("0 of 0 ")),
    }
}

/// BYTES as a run's result; None: they aren't one, or not a whole one.
fn result_doc(bytes: &[u8]) -> Option<Value> {
    let doc = json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    (doc.get_str("format") == Some("bko-backup-run")).then_some(doc)
}

/// The code of a run that is going on.
pub const RUNNING: &str = "running";

/// What holds the run lock now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    /// The command, as `command_of` names it; None: not known.
    pub command: Option<&'static str>,
    /// The log folder of the run it makes; None: it makes none (a dry
    /// run, `check`, `prune`, `setup`, `install`, `stick`), or hasn't its
    /// folder yet.
    pub run: Option<String>,
}

/// The command LINE (`/proc/PID/cmdline`: each argument with a NUL after
/// it) names, of those that take the run lock.
fn command_of(line: &[u8]) -> Option<&'static str> {
    // autoreviewed: original kept
    let args: Vec<String> = line
        .strip_suffix(b"\0")?
        .split(|b| *b == 0)
        .skip(1)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    match cli::parse(&args).ok()? {
        Command::Run { dry_run: true, .. } => Some("run --dry-run"),
        Command::Run { .. } => Some("run"),
        Command::Check { repair: true, .. } => Some("check --repair"),
        Command::Check { .. } => Some("check"),
        Command::Prune { dry_run: true } => Some("prune --dry-run"),
        Command::Prune { .. } => Some("prune"),
        Command::Setup { .. } => Some("setup"),
        Command::Install { .. } => Some("install"),
        Command::Stick { .. } => Some("stick"),
        Command::StickRepair { .. } => Some("stick repair"),
        // These take no lock.
        Command::Help
        | Command::Version { .. }
        | Command::Status { .. }
        | Command::VerifyRelease { .. } => None,
    }
}

/// What process PID, the run lock's holder, does.  None: it has ended.
fn running(pid: i64) -> Option<Running> {
    let proc = Path::new("/proc").join(pid.to_string());
    let line = std::fs::read(proc.join("cmdline")).ok()?;
    Some(Running {
        command: command_of(&line),
        run: run_logged(&proc.join("fd")),
    })
}

/// The run whose `run.log` is among a process's open files, FDS
/// (`/proc/PID/fd`): a run keeps its own open to its end.
fn run_logged(fds: &Path) -> Option<String> {
    std::fs::read_dir(fds).ok()?.flatten().find_map(|fd| {
        let file = std::fs::read_link(fd.path()).ok()?;
        let folder = file.parent()?.file_name()?.to_str()?;
        (file.file_name()? == "run.log" && store::is_log_name(folder)).then(|| folder.to_string())
    })
}

/// The runs' folders in LOGS; none when it isn't there.
fn folders(logs: &Path) -> Result<Vec<store::RunFolder>, String> {
    match logs.symlink_metadata() {
        Ok(_) => store::Logs::open(logs)?.runs(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", logs.display())),
    }
}

/// The last runs' results (LOGS their folders; or why those can't be
/// read), and what the run lock's holder does (HOLDER asks for its pid).
///
/// The folders first, then the lock: a run writes its result before it
/// lets go of the lock, so one with neither was stopped.  But it may have
/// ended between the two, or its log may not have been open yet: both are
/// looked at once more before a run is called stopped.
pub fn last_runs(
    logs: &Path,
    holder: &dyn Fn() -> Option<i64>,
) -> (Result<Vec<RunResult>, String>, Option<Running>) {
    // autoreviewed: original kept
    let look = || {
        let mut runs = folders(logs).map(|f| run_results(&f));
        let now = holder().and_then(running);
        let going = now.as_ref().and_then(|n| n.run.as_ref());
        for r in runs.iter_mut().flatten() {
            if r.exit.is_none() && going == Some(&r.name) {
                r.code = RUNNING.into();
                r.text.clear();
            }
        }
        (runs, now)
    };
    let (runs, now) = look();
    let stopped = |r: &RunResult| r.exit.is_none() && r.code != RUNNING;
    if runs.iter().flatten().any(stopped) {
        look()
    } else {
        (runs, now)
    }
}

/// What the repository says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Backups {
    /// Where it is (`shown`).
    pub repository: String,
    /// How many backups it has, each counted once (`decide::leftovers`).
    pub snapshots: usize,
    /// The newest checked snapshot: id, time, its system.json's sequence.
    pub checked: Option<(String, String, Option<u64>)>,
    /// How many files it lacks (`files_missing`).
    pub missing: u64,
    /// The newest checked one that is complete: id, time.
    pub complete: Option<(String, String)>,
    /// The `bko-unchecked` ones kept, newest first: id, time.
    pub unchecked: Vec<(String, String)>,
    /// How many are tagged `bko-damaged`.
    pub damaged_tagged: usize,
}

/// Where the repository is, as status shows it.  A local target's
/// repository is opened through the run's own mount of the drive
/// (OPENED, a path under /run/bko-backup that is gone once status
/// ends), so it is shown by the drive's file system UUID and the path
/// on it instead; a REST target as OPENED shows it.
pub fn shown(target: &Target, install_id: &str, opened: &str) -> String {
    // autoreviewed: original kept
    match target {
        Target::Local { uuid } => format!(
            "{}/{}/{install_id}/{} on the backup drive (file system UUID {uuid})",
            store::STORE,
            store::MACHINES,
            store::REPO
        ),
        Target::Rest { .. } => opened.to_string(),
    }
}

/// How many files S lacks: its `partial:N` tag's N (they couldn't be
/// read; 1 when N isn't a number); 0: it is complete.
fn files_missing(s: &Snapshot) -> u64 {
    s.tags
        .iter()
        .find_map(|t| t.strip_prefix("partial:"))
        .map_or(0, |n| n.parse().unwrap_or(1))
}

/// When S was made, to put snapshots in order by: the greater is the
/// newer; the id settles a tie.
fn made(s: &Snapshot) -> ((i64, u32), &str) {
    (s.utc, &s.id)
}

/// The newest checked snapshot of SNAPS (no label, no `bko-unchecked` or
/// `bko-damaged` tag) that WANTED takes, each backup once
/// (`decide::leftovers`).
fn newest_checked(snaps: &[Snapshot], wanted: fn(&Snapshot) -> bool) -> Option<&Snapshot> {
    let checked = |s: &Snapshot| {
        s.label.is_empty() && !s.has_tag(UNCHECKED) && !s.has_tag(decide::DAMAGED_TAG)
    };
    decide::each_once(snaps)
        .into_iter()
        .filter(|s| checked(s) && wanted(s))
        .max_by_key(|s| made(s))
}

/// The newest checked snapshot of SNAPS, the unchecked ones, newest first,
/// and how many are tagged `bko-damaged`; each backup once
/// (`decide::leftovers`).
pub fn sort_out(snaps: &[Snapshot]) -> (Option<&Snapshot>, Vec<&Snapshot>, usize) {
    // autorewritten
    let once = decide::each_once(snaps);
    let damaged = once
        .iter()
        .filter(|s| s.has_tag(decide::DAMAGED_TAG))
        .count();
    let mut unchecked = once;
    unchecked.retain(|s| s.has_tag(UNCHECKED));
    unchecked.sort_by(|a, b| made(b).cmp(&made(a)));
    (newest_checked(snaps, |_| true), unchecked, damaged)
}

/// Each stick written, and whether it is behind the newest checked
/// backup's SEQUENCE (None, not known: none is said to be).
pub fn sticks_behind(st: &State, sequence: Option<u64>) -> Vec<(state::StickWrite, bool)> {
    st.sticks
        .iter()
        .map(|s| (s.clone(), sequence.is_some_and(|n| s.sequence < n)))
        .collect()
}

/// Everything status tells.
#[derive(Debug, Clone)]
pub struct Status {
    pub install_id: String,
    pub repository_id: String,
    /// The last ones, or why their folders can't be read.
    pub runs: Result<Vec<RunResult>, String>,
    pub running: Option<Running>,
    /// What the repository says, or why it can't be opened.
    pub backups: Result<Backups, Stop>,
    /// Whether it is marked damaged, so that runs stop (`damaged`).
    pub damaged_mark: bool,
    /// Each stick written, and whether it is behind (`sticks_behind`).
    pub sticks: Vec<(state::StickWrite, bool)>,
    pub next_run: Option<String>,
    /// The thin LVs read live until setup (state's `lvm-live`).
    pub lvm_live: Vec<state::HeldLv>,
}

/// Gathers the status over H.
///
/// # Errors
///
/// Not root (exit 3), not set up or a wrong state (exit 2).
pub fn gather(h: &mut dyn SetupHost) -> Result<Status, Stop> {
    // autorewritten
    h.start(Start::Status, &mut |_| {})?;
    let paths = h.paths().clone();
    let st = state::load(&paths.state)?;
    let (runs, running) = last_runs(&paths.logs, &|| h.lock_holder());
    // A repository that can't be opened stops nothing: the rest is told.
    let backups = ask_repository(h, &st);
    let newest = backups.as_ref().ok().and_then(|b| b.checked.as_ref());
    let sequence = newest.and_then(|(_, _, sequence)| *sequence);
    let sticks = sticks_behind(&st, sequence);
    let damaged_mark = damaged(&st.dir, &st.config.repository_id);
    Ok(Status {
        install_id: st.install_id.to_string(),
        repository_id: st.config.repository_id,
        runs,
        running,
        backups,
        damaged_mark,
        sticks,
        next_run: h.next_run(),
        lvm_live: st.lvm_live,
    })
}

/// Opens the repository over H, only to look, and asks what it has.
fn ask_repository(h: &mut dyn SetupHost, st: &State) -> Result<Backups, Stop> {
    // autorewritten
    let programs = h.open_bundle(&mut |_| {})?;
    // The machine's folder, which status has no use for: only looking never
    // fills it.
    let mut machine = None;
    let opened = run::open_repository(
        h.host(),
        st,
        &programs,
        run::Opening::Look,
        &mut machine,
        None,
        &mut |_| {},
    )?;
    let id_time = |s: &Snapshot| (s.id.clone(), s.time.clone());
    let (checked, unchecked, damaged_tagged) = sort_out(&opened.snaps);
    Ok(Backups {
        repository: shown(
            &st.config.target,
            st.install_id.as_str(),
            &opened.r.repo().shown(),
        ),
        snapshots: decide::each_once(&opened.snaps).len(),
        checked: checked.map(|s| (s.id.clone(), s.time.clone(), sequence_in(&opened, &s.id))),
        missing: checked.map_or(0, files_missing),
        complete: newest_checked(&opened.snaps, |s| files_missing(s) == 0).map(id_time),
        unchecked: unchecked.into_iter().map(id_time).collect(),
        damaged_tagged,
    })
}

/// The sequence in snapshot ID's system.json; None when that can't be read.
fn sequence_in(opened: &run::Opened, id: &str) -> Option<u64> {
    let max = bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX;
    let Ok(Dumped::Bytes(bytes)) = opened.r.dump(id, run::SYSTEM_JSON_AT, max) else {
        return None;
    };
    let system = json::parse(std::str::from_utf8(&bytes).ok()?).ok()?;
    crate::system::sequence_of(&system)
}

/// Whether the damage the state in DIR records stops the runs into the
/// repository `REPOSITORY_ID`, read as a run reads it: an earlier
/// repository's doesn't, a record that can't be read does.
fn damaged(dir: &Path, repository_id: &str) -> bool {
    !matches!(run::owed::damage(dir, repository_id), Ok(None))
}

/// `bko-backup status` on this machine.
///
/// # Errors
///
/// As `gather`; off Linux, refused.
pub fn on_this_machine() -> Result<Status, Stop> {
    // autoreviewed: original kept
    #[cfg(target_os = "linux")]
    {
        gather(&mut run::live::System::default())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(Stop::new(
            crate::exit::Exit::Refused,
            "not_linux",
            "tells of a running Linux system's backups only",
        ))
    }
}

/// S as lines for a person.
pub fn human(s: &Status) -> String {
    // autorewritten
    let mut lines = vec![format!(
        "machine {}, repository {}",
        s.install_id, s.repository_id
    )];
    lines.extend(holder_line(s));
    lines.push(match &s.runs {
        Err(e) => format!("the last runs' results can't be read: {e}"),
        Ok(runs) if runs.is_empty() => "no run yet".into(),
        Ok(_) => "last runs, newest first:".into(),
    });
    for r in s.runs.iter().flatten() {
        lines.push(run_line(r));
        lines.extend(r.capture_line.iter().map(|c| format!("    {c}")));
    }
    match &s.backups {
        Ok(b) => lines.extend(backups_lines(b)),
        Err(e) => lines.push(unopened_line(e)),
    }
    if s.damaged_mark {
        lines.push(
            "the repository is marked damaged: runs stop until `bko-backup check --repair`".into(),
        );
    }
    lines.extend(s.lvm_live.iter().map(|l| {
        format!(
            "LVM {} ({}) is read live since run {} stopped at its thin pool {}'s ceiling ({}): `bko-backup setup` again once the pool has room",
            l.lv, l.path, l.run, l.pool, l.why
        )
    }));
    if s.sticks.is_empty() {
        lines.push("no stick written yet: a run writes a plugged-in rescue stick after each pass, `bko-backup stick` at any time".into());
    }
    lines.extend(s.sticks.iter().map(|(w, behind)| {
        let behind = if *behind {
            ", behind the newest checked backup: `bko-backup stick`"
        } else {
            ""
        };
        format!(
            "stick {}: written {} (sequence {}){behind}",
            w.stick_id, w.written, w.sequence
        )
    }));
    lines.push(match &s.next_run {
        Some(n) => format!("next run: {n}"),
        None => "next run: not known (no timer or cron file seen: run `bko-backup setup`)".into(),
    });
    lines.join("\n") + "\n"
}

/// What holds the run lock; None: nothing, or a run whose own line says it.
fn holder_line(s: &Status) -> Option<String> {
    // autorewritten
    let now = s.running.as_ref()?;
    let mut listed = s.runs.iter().flatten().map(|r| &r.name);
    if listed.any(|name| now.run.as_ref() == Some(name)) {
        return None;
    }
    Some(match now.command {
        Some(c) => format!("running now: `bko-backup {c}`"),
        None => "running now: another program, which holds the run lock".into(),
    })
}

/// One of the last runs, with the first line of its text when it didn't pass.
fn run_line(r: &RunResult) -> String {
    // autorewritten
    let dry = if r.dry_run { " (dry run)" } else { "" };
    let how = match r.exit {
        Some(0) => "checked".to_string(),
        Some(e) => format!("exit {e}, {}", r.code),
        None if r.code == RUNNING => "running now".into(),
        None => r.code.clone(),
    };
    let mut line = format!("  {}{dry}: {how}", r.name);
    if let Some(id) = &r.snapshot {
        let _ = write!(line, ", snapshot {id}");
    }
    if r.exit != Some(0)
        && let Some(why) = r.text.lines().next()
    {
        let _ = write!(line, ": {why}");
    }
    line
}

/// B as lines: how many backups there are and where; the newest checked one
/// and, when that lacks files, the newest complete one; then the unchecked
/// and the damaged ones, if there are any.
fn backups_lines(b: &Backups) -> Vec<String> {
    // autorewritten
    let mut lines = vec![format!("{} snapshot(s) in {}", b.snapshots, b.repository)];
    match &b.checked {
        None => lines.push("no checked backup yet".into()),
        Some((id, time, _)) if b.missing == 0 => {
            lines.push(format!("newest checked backup: {id} ({time})"));
        }
        Some((id, time, _)) => {
            let files = if b.missing == 1 { "file" } else { "files" };
            lines.push(format!(
                "newest checked backup: {id} ({time}), partial: {} {files} missing",
                b.missing
            ));
            lines.push(match &b.complete {
                Some((id, time)) => format!("newest complete backup: {id} ({time})"),
                None => "no complete backup yet".into(),
            });
        }
    }
    if let Some((id, time)) = b.unchecked.first() {
        lines.push(format!(
            "{} bko-unchecked snapshot(s) kept (a read-back failed or didn't finish; bko-rescue offers them last), newest {id} ({time})",
            b.unchecked.len()
        ));
    }
    if b.damaged_tagged > 0 {
        lines.push(format!(
            "{} snapshot(s) tagged bko-damaged by `check --repair` (\
             each can't be restored whole while its blobs are missing, its other files can; \
             a later backup may write them again; \
             the first due prune after a checked backup forgets this tool's of this host still missing blobs, their other files with them; \
             while one missing blobs is kept a prune refuses)",
            b.damaged_tagged
        ));
    }
    lines
}

/// Why the repository couldn't be opened.
fn unopened_line(e: &Stop) -> String {
    let what = match e.code {
        // Not the repository's fault: nothing asked it.
        "bundle" | "upgraded" | "two_bundles" => {
            "the repository wasn't read, as BackOtter's own programs can't be used now"
        }
        _ => "the repository can't be read now",
    };
    format!("{what} ({}): {}", e.code, e.text)
}

/// S as `bko-backup-status`.
#[allow(clippy::too_many_lines, reason = "the JSON, key by key")]
pub fn doc(s: &Status) -> Value {
    let opt = |v: &Option<String>| v.clone().map_or(Value::Null, Value::Str);
    let runs: Vec<Value> = s
        .runs
        .iter()
        .flatten()
        .map(|r| {
            Obj::new()
                .set("name", r.name.as_str())
                .set("exit", r.exit.map_or(Value::Null, Value::from))
                .set("code", r.code.as_str())
                .set("text", r.text.as_str())
                .set("dry_run", r.dry_run)
                .set("snapshot", opt(&r.snapshot))
                .set("capture_line", opt(&r.capture_line))
                .build()
        })
        .collect();
    let running = s.running.as_ref().map_or(Value::Null, |n| {
        Obj::new()
            .set("command", n.command.map_or(Value::Null, Value::from))
            .set("run", opt(&n.run))
            .build()
    });
    let repo = match &s.backups {
        Ok(b) => Obj::new()
            .set("readable", true)
            .set("shown", b.repository.as_str())
            .set("snapshots", u64::try_from(b.snapshots).unwrap_or(u64::MAX))
            .set(
                "newest_checked",
                b.checked.as_ref().map_or(Value::Null, |(id, t, seq)| {
                    Obj::new()
                        .set("id", id.as_str())
                        .set("time", t.as_str())
                        .set("sequence", seq.map_or(Value::Null, Value::from))
                        .set("partial", b.missing)
                        .build()
                }),
            )
            .set(
                "newest_complete",
                b.complete.as_ref().map_or(Value::Null, |(id, t)| {
                    Obj::new()
                        .set("id", id.as_str())
                        .set("time", t.as_str())
                        .build()
                }),
            )
            .set(
                "unchecked",
                Value::Arr(
                    b.unchecked
                        .iter()
                        .map(|(id, t)| {
                            Obj::new()
                                .set("id", id.as_str())
                                .set("time", t.as_str())
                                .build()
                        })
                        .collect(),
                ),
            )
            .set(
                "damaged_tagged",
                u64::try_from(b.damaged_tagged).unwrap_or(u64::MAX),
            )
            .build(),
        Err(e) => Obj::new()
            .set("readable", false)
            .set("code", e.code)
            .set("text", e.text.as_str())
            .build(),
    };
    let lvm_live: Vec<Value> = s
        .lvm_live
        .iter()
        .map(|l| {
            Obj::new()
                .set("lv", l.lv.as_str())
                .set("path", l.path.as_str())
                .set("pool", l.pool.as_str())
                .set("run", l.run.as_str())
                .set("why", l.why.as_str())
                .build()
        })
        .collect();
    let sticks: Vec<Value> = s
        .sticks
        .iter()
        .map(|(w, behind)| {
            Obj::new()
                .set("stick_id", w.stick_id.as_str())
                .set("written", w.written.as_str())
                .set("sequence", w.sequence)
                .set("behind", *behind)
                .build()
        })
        .collect();
    api::header("bko-backup-status")
        .set("install_id", s.install_id.as_str())
        .set("repository_id", s.repository_id.as_str())
        .set("runs", Value::Arr(runs))
        .set("runs_error", opt(&s.runs.as_ref().err().cloned()))
        .set("running", running)
        .set("repository", repo)
        .set("damaged", s.damaged_mark)
        .set("sticks", Value::Arr(sticks))
        .set("lvm_live", Value::Arr(lvm_live))
        .set("next_run", opt(&s.next_run))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_read() {
        let ok = br#"{"format": "bko-backup-run", "exit": 0, "code": "checked", "text": "", "dry_run": false, "snapshot": "abc", "capture_line": "2 of 3 file systems captured at one moment; /boot was read live and did not change"}"#;
        let bad = br#"{"format": "bko-backup-run", "exit": 4, "code": "target_absent", "text": "the backup drive isn't plugged in\nmore", "dry_run": true, "snapshot": null}"#;
        let runs: Vec<store::RunFolder> = (1..=7)
            .map(|i| {
                let doc = match i {
                    7 => Ok(None),
                    6 => Ok(Some(bad.to_vec())),
                    5 => Ok(Some(b"not json".to_vec())),
                    4 => Err("result.json: no right to read it".into()),
                    _ => Ok(Some(ok.to_vec())),
                };
                (format!("2026122{i}T000000Z"), doc)
            })
            .collect();
        let r = run_results(&runs);
        assert_eq!(r.len(), RUNS_SHOWN);
        assert_eq!(r[0].name, "20261227T000000Z");
        assert_eq!((r[0].exit, r[0].code.as_str()), (None, "no_result"));
        assert_eq!((r[1].exit, r[1].dry_run), (Some(4), true));
        assert_eq!(
            r[0].text,
            "no result.json: the run was stopped before its end, or couldn't write its result"
        );
        assert_eq!(r[2].code, "result_unread");
        assert_eq!((r[3].exit, r[3].code.as_str()), (None, "result_unread"));
        assert!(r[3].text.contains("no right to read it"), "{}", r[3].text);
        assert_eq!(r[4].snapshot.as_deref(), Some("abc"));
        assert!(
            r[4].capture_line
                .as_deref()
                .is_some_and(|c| c.starts_with("2 of 3 "))
        );
        assert_eq!(r[1].capture_line, None);
        let s = Status {
            install_id: "i".into(),
            repository_id: "r".into(),
            runs: Ok(r),
            running: None,
            backups: Err(Stop::new(
                crate::exit::Exit::Deferred,
                "target_absent",
                "not plugged in",
            )),
            damaged_mark: true,
            sticks: Vec::new(),
            next_run: None,
            lvm_live: vec![state::HeldLv {
                lv: "vg/srv".into(),
                path: "/srv".into(),
                pool: "vg/pool".into(),
                run: "20261221-101500".into(),
                why: "its data is 90.12% full".into(),
            }],
        };
        let h = human(&s);
        assert!(
            h.contains("(dry run): exit 4, target_absent: the backup drive isn't plugged in\n"),
            "{h}"
        );
        assert!(h.contains("can't be read now (target_absent)"), "{h}");
        // The bundle's fault isn't called the repository's.
        let mut s = s;
        for code in ["bundle", "upgraded", "two_bundles"] {
            s.backups = Err(Stop::new(crate::exit::Exit::Failed, code, "why"));
            let h = human(&s);
            assert!(
                h.contains(&format!("programs can't be used now ({code}): why\n")),
                "{h}"
            );
            assert!(!h.contains("repository can't be read"), "{h}");
        }
        assert!(h.contains("check --repair"), "{h}");
        assert!(h.contains("no stick written yet"), "{h}");
        assert!(
            h.contains("LVM vg/srv (/srv) is read live since run 20261221-101500"),
            "{h}"
        );
        let d = doc(&s);
        assert_eq!(d.str_at(&["lvm_live", "0", "lv"]), Some("vg/srv"));
        assert_eq!(d.get_str("format"), Some("bko-backup-status"));
        assert_eq!(d.get("damaged"), Some(&Value::Bool(true)));
        assert_eq!(d.get("running"), Some(&Value::Null));
        // The newest goes on.
        let newest = &mut s.runs.as_mut().unwrap()[0];
        newest.code = RUNNING.into();
        newest.text = String::new();
        s.running = Some(Running {
            command: Some("run"),
            run: Some(newest.name.clone()),
        });
        let h = human(&s);
        assert!(
            h.contains("\nlast runs, newest first:\n  20261227T000000Z: running now\n"),
            "{h}"
        );
        assert_eq!(h.matches("running now").count(), 1, "{h}");
        let d = doc(&s);
        assert_eq!(d.str_at(&["running", "run"]), Some("20261227T000000Z"));
        assert_eq!(d.str_at(&["runs", "0", "code"]), Some("running"));
        // One that is no run holds the lock.
        s.running = Some(Running {
            command: Some("check --repair"),
            run: None,
        });
        let h = human(&s);
        assert!(
            h.contains("\nrunning now: `bko-backup check --repair`\n"),
            "{h}"
        );
        let d = doc(&s);
        assert_eq!(d.str_at(&["running", "command"]), Some("check --repair"));
        assert_eq!(d.at(&["running", "run"]), Some(&Value::Null));
        assert_eq!(d.get("runs_error"), Some(&Value::Null));
        // The runs' folders can't be read: not "no run yet".
        let t = bko_holt::testutil::TempDir::new("bkob-status-logs");
        let logs = t.path().join("logs");
        assert_eq!(last_runs(&logs, &|| None).0, Ok(Vec::new()));
        std::fs::write(&logs, b"").unwrap();
        s.runs = last_runs(&logs, &|| None).0;
        let h = human(&s);
        assert!(
            h.contains("\nthe last runs' results can't be read: ") && !h.contains("no run yet"),
            "{h}"
        );
        assert!(doc(&s).get_str("runs_error").is_some());
    }

    #[test]
    fn commands_named() {
        for (line, name) in [
            ("/usr/local/lib/backotter/bko-backup run", Some("run")),
            ("/usr/libexec/backotter/bko-backup run", Some("run")),
            ("bko-backup run --json --dry-run", Some("run --dry-run")),
            ("bko-backup check --full", Some("check")),
            ("bko-backup check --full --repair", Some("check --repair")),
            ("bko-backup prune", Some("prune")),
            ("bko-backup prune --dry-run", Some("prune --dry-run")),
            ("bko-backup setup --answers /root/a.json", Some("setup")),
            ("bko-backup install --switch", Some("install")),
            ("bko-backup stick --stick ab", Some("stick")),
            ("bko-backup stick repair", Some("stick repair")),
            ("flock /run/backotter/bko-backup.lock sleep 9", None),
            ("bko-backup", None),
        ] {
            let args = line.replace(' ', "\0") + "\0";
            assert_eq!(command_of(args.as_bytes()), name, "{line}");
        }
        assert_eq!(command_of(b""), None, "a process that ended");
    }

    /// A run that goes on is told from one that was killed by who holds
    /// the run lock: the process that has that run's log open.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_run_going_on() {
        use crate::lock;
        let t = bko_holt::testutil::TempDir::new("bkob-status-run");
        let folders = t.path().join("logs");
        let logs = store::Logs::open(&folders).unwrap();
        let locks = t.path().join("backotter");
        let holder = || run::busy::flock_holder(&locks.join(lock::LOCK_FILE));
        let codes = |s: &(Result<Vec<RunResult>, String>, Option<Running>)| {
            s.0.iter()
                .flatten()
                .map(|r| r.code.clone())
                .collect::<Vec<_>>()
        };
        // Killed: its folder has no result, and no one holds the lock.
        let killed = logs.new_run("20261222-020000").unwrap();
        std::fs::write(logs.run_path(&killed).join("run.log"), b"").unwrap();
        let s = last_runs(&folders, &holder);
        assert_eq!((codes(&s), &s.1), (vec!["no_result".to_string()], &None));
        // The lock is held, but not by that run (`check --repair`, say).
        let held = lock::take(&locks, lock::LOCK_FILE).unwrap().unwrap();
        let s = last_runs(&folders, &holder);
        assert_eq!(codes(&s), ["no_result"]);
        assert_eq!(s.1.unwrap().run, None);
        // A run goes on.
        let name = logs.new_run("20261223-020000").unwrap();
        let dir = logs.run_path(&name);
        let log = std::fs::File::create(dir.join("run.log")).unwrap();
        let s = last_runs(&folders, &holder);
        assert_eq!(codes(&s), [RUNNING, "no_result"]);
        assert_eq!(s.1.unwrap().run, Some(name));
        // It ends once its folder was read, before the lock is asked about.
        let done = br#"{"format": "bko-backup-run", "exit": 0, "code": "checked"}"#;
        let ended = || {
            std::fs::write(dir.join("result.json"), done).unwrap();
            None
        };
        assert_eq!(
            codes(&last_runs(&folders, &ended)),
            ["checked", "no_result"]
        );
        // Asking took nothing: the next run gets the lock.
        drop((held, log));
        assert!(lock::soon(|| holder().is_none()));
        let next = || lock::take(&locks, lock::LOCK_FILE).unwrap();
        assert!(lock::soon(|| next().is_some()));
    }

    /// Only the damage of the repository set up now stops the runs: a
    /// record of an earlier one's doesn't count, one that can't be read
    /// does.
    #[test]
    fn damage_of_this_repository() {
        let t = bko_holt::testutil::TempDir::new("bkob-status");
        let d = t.path().join("st");
        state::ensure_dir(&d).unwrap();
        assert!(!damaged(&d, "r1"));
        let doc = r#"{"repository_id": "r1", "packs": ["p1"], "found": "2026-12-16T00:00:00Z"}"#;
        state::write_file(&d, state::DAMAGED, doc.as_bytes()).unwrap();
        assert!(damaged(&d, "r1"));
        assert!(!damaged(&d, "r2"), "setup moved to another repository");
        state::write_file(&d, state::DAMAGED, b"nope").unwrap();
        assert!(damaged(&d, "r2"), "it may be this one's");
    }

    fn snap(id: &str, t: &str, tags: &[&str], label: &str) -> Snapshot {
        let utc = crate::rustic::parse::utc(t).unwrap();
        Snapshot {
            id: id.into(),
            original: None,
            tree: String::new(),
            time: t.into(),
            utc,
            hostname: "h".into(),
            label: label.into(),
            paths: vec!["/".into()],
            tags: tags.iter().map(|x| (*x).to_string()).collect(),
            error_count: 0,
        }
    }

    #[test]
    fn a_local_repository_shown_by_its_drive() {
        let local = crate::config::Target::Local {
            uuid: "0b7c1d2e-aaaa-bbbb-cccc-0123456789ab".into(),
        };
        let s = shown(
            &local,
            "39e05763-96da-479f-b133-3254079cb995",
            "/run/bko-backup/machine/repo",
        );
        assert_eq!(
            s,
            "backotter/machines/39e05763-96da-479f-b133-3254079cb995/repo on the backup drive (file system UUID 0b7c1d2e-aaaa-bbbb-cccc-0123456789ab)"
        );
        assert!(!s.contains("/run/"), "{s}");
        let rest = crate::config::Target::Rest {
            url: "rest:https://host:8000/m/".into(),
        };
        assert_eq!(
            shown(&rest, "x", "rest:https://host:8000/m/"),
            "rest:https://host:8000/m/"
        );
    }

    #[test]
    fn snapshots_sorted_out() {
        let snaps = [
            snap("a", "2026-12-01T00:00:00Z", &[], ""),
            snap("b", "2026-12-02T00:00:00Z", &[crate::rustic::UNCHECKED], ""),
            snap("c", "2026-12-03T00:00:00Z", &[], "other"),
            snap("d", "2026-12-04T00:00:00Z", &[decide::DAMAGED_TAG], ""),
            snap("e", "2026-12-05T00:00:00Z", &[crate::rustic::UNCHECKED], ""),
        ];
        let (c, u, d) = sort_out(&snaps);
        assert_eq!(c.map(|s| s.id.as_str()), Some("a"));
        assert_eq!(
            u.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["e", "b"]
        );
        assert_eq!(d, 1);
        // The copies a cut tag change left: each backup counted once, a
        // damaged one never the newest checked by its older copy.
        let copy = |id: &str, day: u32, tags: &[&str]| Snapshot {
            original: Some(format!("first{day}")),
            tree: format!("tree{day}"),
            ..snap(id, &format!("2026-12-{day:02}T00:00:00Z"), tags, "")
        };
        let snaps = [
            copy("a", 1, &[crate::rustic::UNCHECKED]),
            copy("b", 1, &[]),
            copy("c", 2, &[]),
            copy("d", 2, &[crate::rustic::UNCHECKED, decide::DAMAGED_TAG]),
            copy("e", 2, &[crate::rustic::UNCHECKED, decide::DAMAGED_TAG]),
        ];
        let (c, u, d) = sort_out(&snaps);
        assert_eq!(c.map(|s| s.id.as_str()), Some("b"));
        assert_eq!(u.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["e"]);
        assert_eq!(d, 1);
        // Nor the newest complete one.
        let c = newest_checked(&snaps, |s| files_missing(s) == 0);
        assert_eq!(c.map(|s| s.id.as_str()), Some("b"));
    }

    /// The newest checked backup lacks files: said, with the newest
    /// complete one.
    #[test]
    fn a_partial_backup_said() {
        let snaps = [
            snap("a", "2026-12-01T00:00:00Z", &["bko-backup"], ""),
            snap("b", "2026-12-02T00:00:00Z", &["partial:1"], ""),
            snap("c", "2026-12-03T00:00:00Z", &[], "other"),
            snap("d", "2026-12-04T00:00:00Z", &["partial:3"], ""),
            snap("e", "2026-12-05T00:00:00Z", &[crate::rustic::UNCHECKED], ""),
        ];
        let of = |snaps: &[Snapshot]| {
            let checked = sort_out(snaps).0;
            Status {
                install_id: "i".into(),
                repository_id: "r".into(),
                runs: Ok(Vec::new()),
                running: None,
                backups: Ok(Backups {
                    checked: checked.map(|s| (s.id.clone(), s.time.clone(), None)),
                    missing: checked.map_or(0, files_missing),
                    complete: newest_checked(snaps, |s| files_missing(s) == 0)
                        .map(|s| (s.id.clone(), s.time.clone())),
                    ..Backups::default()
                }),
                damaged_mark: false,
                sticks: Vec::new(),
                next_run: None,
                lvm_live: Vec::new(),
            }
        };
        let json = |s: &Status, k: &[&str]| doc(s).at(k).cloned();
        let s = of(&snaps);
        let h = human(&s);
        assert!(
            h.contains(
                "\nnewest checked backup: d (2026-12-04T00:00:00Z), partial: 3 files missing\n\
                 newest complete backup: a (2026-12-01T00:00:00Z)\n"
            ),
            "{h}"
        );
        let checked = ["repository", "newest_checked", "partial"];
        let complete = ["repository", "newest_complete", "id"];
        assert_eq!(json(&s, &checked), Some(Value::from(3u64)));
        assert_eq!(json(&s, &complete), Some(Value::from("a")));
        // None is complete.
        let s = of(&snaps[1..2]);
        let h = human(&s);
        assert!(
            h.contains("), partial: 1 file missing\nno complete backup yet\n"),
            "{h}"
        );
        assert_eq!(json(&s, &complete[..2]), Some(Value::Null));
        // The newest is complete: nothing more said.
        let s = of(&snaps[..1]);
        let h = human(&s);
        assert!(
            h.contains("\nnewest checked backup: a (2026-12-01T00:00:00Z)\n"),
            "{h}"
        );
        assert!(!h.contains("complete backup"), "{h}");
        assert_eq!(json(&s, &checked), Some(Value::from(0u64)));
        assert_eq!(json(&s, &complete), Some(Value::from("a")));
    }
}
