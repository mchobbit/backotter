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
        Command::StickWrite { .. } => Some("stick write"),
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
             the first due prune after a checked backup forgets this tool's of this host still missing blobs, their other files with them, unless the repository has a pack that the index doesn't name; \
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

/// S as `bko-backup-status`.  What isn't known, or isn't there, is null, its
/// key kept; but `repository` has other keys when it can't be read (its
/// `readable` tells).
pub fn doc(s: &Status) -> Value {
    // autorewritten
    let runs: Vec<Obj> = s.runs.iter().flatten().map(run_doc).collect();
    let running = s.running.as_ref().map(|n| {
        Obj::new()
            .set("command", n.command)
            .set("run", n.run.as_deref())
    });
    let sticks: Vec<Obj> = s.sticks.iter().map(stick_doc).collect();
    let lvm_live: Vec<Obj> = s.lvm_live.iter().map(lvm_doc).collect();
    api::header("bko-backup-status")
        .set("install_id", s.install_id.as_str())
        .set("repository_id", s.repository_id.as_str())
        .set("runs", runs)
        .set("runs_error", s.runs.as_ref().err())
        .set("running", running)
        .set("repository", repository_doc(&s.backups))
        .set("damaged", s.damaged_mark)
        .set("sticks", sticks)
        .set("lvm_live", lvm_live)
        .set("next_run", s.next_run.as_deref())
        .build()
}

fn run_doc(r: &RunResult) -> Obj {
    Obj::new()
        .set("name", r.name.as_str())
        .set("exit", r.exit)
        .set("code", r.code.as_str())
        .set("text", r.text.as_str())
        .set("dry_run", r.dry_run)
        .set("snapshot", r.snapshot.as_deref())
        .set("capture_line", r.capture_line.as_deref())
}

/// What the repository says, or why it can't be read: `readable` tells which.
fn repository_doc(backups: &Result<Backups, Stop>) -> Obj {
    // autorewritten
    let b = match backups {
        Ok(b) => b,
        Err(e) => {
            return Obj::new()
                .set("readable", false)
                .set("code", e.code)
                .set("text", e.text.as_str());
        }
    };
    let snapshot = |id: &str, time: &str| Obj::new().set("id", id).set("time", time);
    let checked = b.checked.as_ref().map(|(id, time, sequence)| {
        snapshot(id, time)
            .set("sequence", *sequence)
            .set("partial", b.missing)
    });
    let complete = b.complete.as_ref().map(|(id, time)| snapshot(id, time));
    let unchecked: Vec<Obj> = b
        .unchecked
        .iter()
        .map(|(id, time)| snapshot(id, time))
        .collect();
    Obj::new()
        .set("readable", true)
        .set("shown", b.repository.as_str())
        .set("snapshots", b.snapshots)
        .set("newest_checked", checked)
        .set("newest_complete", complete)
        .set("unchecked", unchecked)
        .set("damaged_tagged", b.damaged_tagged)
}

fn stick_doc((w, behind): &(state::StickWrite, bool)) -> Obj {
    Obj::new()
        .set("stick_id", w.stick_id.as_str())
        .set("written", w.written.as_str())
        .set("sequence", w.sequence)
        .set("behind", *behind)
}

fn lvm_doc(l: &state::HeldLv) -> Obj {
    Obj::new()
        .set("lv", l.lv.as_str())
        .set("path", l.path.as_str())
        .set("pool", l.pool.as_str())
        .set("run", l.run.as_str())
        .set("why", l.why.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Target};
    use crate::exit::Exit;
    use crate::rustic::UNCHECKED;
    use bko_holt::json;
    use bko_holt::testutil::TempDir;
    use std::cell::Cell;

    // ---- the last runs' results ---------------------------------------------

    /// A run that passed, with nothing more to tell.
    fn passed(name: &str) -> RunResult {
        // autorewritten
        RunResult {
            name: name.into(),
            exit: Some(0),
            code: "checked".into(),
            text: String::new(),
            dry_run: false,
            snapshot: None,
            capture_line: None,
        }
    }

    /// What is told of a run whose result.json holds FILE.
    fn result_of(file: &[u8]) -> RunResult {
        run_results(&[("20261221-020000".into(), Ok(Some(file.to_vec())))]).remove(0)
    }

    #[test]
    fn the_newest_runs_first() {
        let runs: Vec<store::RunFolder> = (1..=7).map(|i| (format!("run{i}"), Ok(None))).collect();
        let names =
            |runs| -> Vec<String> { run_results(runs).into_iter().map(|r| r.name).collect() };
        assert_eq!(names(&runs), ["run7", "run6", "run5", "run4", "run3"]);
        assert_eq!(names(&runs[..2]), ["run2", "run1"]);
        assert!(names(&[]).is_empty());
    }

    #[test]
    fn a_result_read() {
        // autorewritten
        let whole = br#"{"format": "bko-backup-run", "exit": 4, "code": "target_absent",
            "text": "not plugged in\nmore\n", "dry_run": true, "snapshot": "abc",
            "capture_line": "2 of 3 file systems captured at one moment"}"#;
        assert_eq!(
            result_of(whole),
            RunResult {
                name: "20261221-020000".into(),
                exit: Some(4),
                code: "target_absent".into(),
                text: "not plugged in\nmore\n".into(),
                dry_run: true,
                snapshot: Some("abc".into()),
                capture_line: Some("2 of 3 file systems captured at one moment".into()),
            }
        );
        let least =
            br#"{"format": "bko-backup-run", "exit": 0, "code": "checked", "snapshot": ""}"#;
        let empty_id = RunResult {
            snapshot: Some(String::new()),
            ..passed("20261221-020000")
        };
        assert_eq!(result_of(least), empty_id);
    }

    #[test]
    fn a_result_with_nothing_but_its_format() {
        // autorewritten
        let nothing = RunResult {
            exit: None,
            code: String::new(),
            ..passed("20261221-020000")
        };
        let wrong_types = r#"{"format": "bko-backup-run", "exit": "0", "code": null, "text": 1,
            "dry_run": "yes", "snapshot": null, "capture_line": 2}"#;
        for file in [r#"{"format": "bko-backup-run"}"#, wrong_types] {
            assert_eq!(result_of(file.as_bytes()), nothing, "{file}");
        }
    }

    #[test]
    fn a_capture_line_that_says_nothing_left_out() {
        // autorewritten
        for (line, told) in [
            ("", false),
            ("0 of 0 file systems captured", false),
            ("0 of 0", true),
            ("0 of 1 file systems captured", true),
            ("10 of 0 ", true),
        ] {
            let file = format!(r#"{{"format": "bko-backup-run", "capture_line": "{line}"}}"#);
            let r = result_of(file.as_bytes());
            assert_eq!(r.capture_line.as_deref(), told.then_some(line), "{line:?}");
        }
    }

    #[test]
    fn a_run_without_a_result_says_why() {
        // autorewritten
        let damaged = "its result can't be read: result.json is damaged or cut short";
        let file = |bytes: &[u8]| Ok(Some(bytes.to_vec()));
        for (file, code, text) in [
            (
                Ok(None),
                "no_result",
                "no result.json: the run was stopped before its end, or couldn't write its result",
            ),
            (
                Err("result.json: no right to read it".into()),
                "result_unread",
                "its result can't be read: result.json: no right to read it",
            ),
            (file(b""), "result_unread", damaged),
            (
                file(br#"{"format": "bko-backup-run", "ex"#),
                "result_unread",
                damaged,
            ),
            (
                file(b"{\"format\": \"bko-backup-run\", \"code\": \"\xff\"}"),
                "result_unread",
                damaged,
            ),
            (
                file(br#"{"format": "bko-backup-runs", "exit": 0}"#),
                "result_unread",
                damaged,
            ),
            (file(br#"{"exit": 0}"#), "result_unread", damaged),
        ] {
            let expected = RunResult {
                exit: None,
                code: code.into(),
                text: text.into(),
                ..passed("a")
            };
            let runs = [("a".into(), file)];
            assert_eq!(run_results(&runs), [expected], "{runs:?}");
        }
    }

    // ---- what runs now ------------------------------------------------------

    #[test]
    fn commands_named() {
        // autorewritten
        for (line, name) in [
            ("/usr/local/lib/backotter/bko-backup run", Some("run")),
            ("/usr/libexec/backotter/bko-backup run --json", Some("run")),
            ("bko-backup run --json --dry-run", Some("run --dry-run")),
            ("bko-backup check --full", Some("check")),
            ("bko-backup check --full --repair", Some("check --repair")),
            ("bko-backup prune", Some("prune")),
            ("bko-backup prune --dry-run", Some("prune --dry-run")),
            ("bko-backup setup --answers /root/a.json", Some("setup")),
            ("bko-backup setup --new-id", Some("setup")),
            ("bko-backup install --switch", Some("install")),
            ("bko-backup stick --stick ab", Some("stick")),
            ("bko-backup stick repair", Some("stick repair")),
            ("bko-backup stick write a.img", Some("stick write")),
            // These take no lock.
            ("bko-backup status", None),
            ("bko-backup --help", None),
            ("bko-backup --version", None),
            ("bko-backup verify-release latest.json", None),
            // Not bko-backup's.
            ("flock /run/backotter/bko-backup.lock sleep 9", None),
            ("bko-backup", None),
            // An empty argument is one.
            ("bko-backup run ", None),
        ] {
            let args = line.replace(' ', "\0") + "\0";
            assert_eq!(command_of(args.as_bytes()), name, "{line}");
        }
        assert_eq!(command_of(b""), None, "a process that ended");
        assert_eq!(command_of(b"bko-backup\0run"), None, "cut short");
        assert_eq!(
            command_of(b"bko-backup\0setup\0--answers\0/\xff\0"),
            Some("setup"),
            "a path that isn't UTF-8"
        );
    }

    /// `last_runs`, with how often it asked for the lock's holder.
    fn looked(
        logs: &Path,
        holder: impl Fn() -> Option<i64>,
    ) -> (Result<Vec<RunResult>, String>, Option<Running>, u32) {
        // autorewritten
        let asked = Cell::new(0);
        let (runs, now) = last_runs(logs, &|| {
            asked.set(asked.get() + 1);
            holder()
        });
        (runs, now, asked.get())
    }

    fn codes(runs: &Result<Vec<RunResult>, String>) -> Vec<&str> {
        let runs = runs.as_ref().unwrap();
        runs.iter().map(|r| r.code.as_str()).collect()
    }

    const DONE: &[u8] = br#"{"format": "bko-backup-run", "exit": 0, "code": "checked"}"#;

    #[test]
    fn no_logs_folder_is_no_run() {
        let t = TempDir::new("bkob-status-none");
        let logs = t.path().join("logs");
        assert_eq!(looked(&logs, || None), (Ok(Vec::new()), None, 1));
        assert!(!logs.exists(), "status makes nothing");
    }

    #[test]
    fn a_logs_folder_that_cannot_be_read_is_an_error() {
        // autorewritten
        let t = TempDir::new("bkob-status-bad");
        let file = t.path().join("file");
        std::fs::write(&file, b"").unwrap();
        assert!(last_runs(&file, &|| None).0.is_err());
        let (runs, _) = last_runs(&file.join("logs"), &|| None);
        let why = runs.unwrap_err();
        assert!(
            why.starts_with(&format!("{}/logs: ", file.display())),
            "{why}"
        );
        let link = t.path().join("link");
        std::os::unix::fs::symlink("nowhere", &link).unwrap();
        assert!(last_runs(&link, &|| None).0.is_err());
    }

    #[test]
    fn a_stopped_run_is_looked_at_twice() {
        // autorewritten
        let t = TempDir::new("bkob-status-stopped");
        let logs = store::Logs::open(&t.path().join("logs")).unwrap();
        let result = logs
            .run_path(&logs.new_run("20261222-020000").unwrap())
            .join("result.json");
        let (runs, now, asked) = looked(logs.path(), || None);
        assert_eq!((codes(&runs), now, asked), (vec!["no_result"], None, 2));
        // It ends after its folder was read, before the lock is asked about.
        let (runs, _, asked) = looked(logs.path(), || {
            std::fs::write(&result, DONE).unwrap();
            None
        });
        assert_eq!((codes(&runs), asked), (vec!["checked"], 2));
        // Nothing looks stopped any more: once is enough.
        assert_eq!(looked(logs.path(), || None).2, 1);
        std::fs::write(&result, b"{").unwrap();
        let (runs, _, asked) = looked(logs.path(), || None);
        assert_eq!((codes(&runs), asked), (vec!["result_unread"], 2));
    }

    /// What a real process that holds the lock is seen to do.
    #[cfg(target_os = "linux")]
    mod the_last_runs {
        use super::*;
        use crate::lock;
        use std::io::Read as _;
        use std::path::PathBuf;
        use std::process::{Child, Command, Stdio};

        /// A process in the lock holder's place, that has a log open.  It
        /// is `sh`, which waits in a script named as the command, so that
        /// its command line reads as bko-backup's does.
        struct Holder(Child);

        impl Holder {
            /// COMMAND, run in the folder AT, with LOG open.
            fn start(at: &Path, command: &str, log: &Path) -> Self {
                // autorewritten
                let args: Vec<&str> = command.split(' ').collect();
                std::fs::write(at.join(args[0]), "echo ready\nread -r _\n").unwrap();
                std::fs::create_dir_all(log.parent().unwrap()).unwrap();
                let child = Command::new("sh")
                    .args(args)
                    .current_dir(at)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(std::fs::File::create(log).unwrap())
                    .spawn()
                    .unwrap();
                let mut holder = Self(child);
                // Just started, it may not have its command line yet.
                let out = holder.0.stdout.as_mut().unwrap();
                out.read_exact(&mut [0; 6]).unwrap();
                holder
            }

            fn pid(&self) -> i64 {
                self.0.id().into()
            }
        }

        impl Drop for Holder {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        /// A run that goes on: NAME, made by HOLDER, which has its log open.
        struct Going {
            holder: Holder,
            name: String,
            logs: store::Logs,
            /// Deleted last, once the holder has ended.
            _dir: TempDir,
        }

        impl Going {
            fn start() -> Self {
                // autorewritten
                let dir = TempDir::new("bkob-status-run");
                let logs = store::Logs::open(&dir.path().join("logs")).unwrap();
                let name = logs.new_run("20261223-020000").unwrap();
                let log = logs.run_path(&name).join("run.log");
                Self {
                    holder: Holder::start(dir.path(), "run", &log),
                    name,
                    logs,
                    _dir: dir,
                }
            }

            fn result(&self) -> PathBuf {
                self.logs.run_path(&self.name).join("result.json")
            }

            /// What is told of its holder.
            fn told(&self) -> Running {
                Running {
                    command: Some("run"),
                    run: Some(self.name.clone()),
                }
            }
        }

        /// A run that goes on is told from one that was killed by the log
        /// the lock's holder has open.
        #[test]
        fn a_run_going_on() {
            // autorewritten
            let going = Going::start();
            let holder = || Some(going.holder.pid());
            let told = RunResult {
                exit: None,
                code: RUNNING.into(),
                ..passed(&going.name)
            };
            let seen = looked(going.logs.path(), holder);
            assert_eq!(seen, (Ok(vec![told]), Some(going.told()), 1));
            // An earlier one was killed.
            going.logs.new_run("20261222-020000").unwrap();
            let (runs, now, asked) = looked(going.logs.path(), holder);
            assert_eq!(codes(&runs), [RUNNING, "no_result"]);
            assert_eq!((now, asked), (Some(going.told()), 2));
        }

        /// Its log wasn't open yet when the lock was first asked about.
        #[test]
        fn a_run_whose_log_opens_late() {
            let going = Going::start();
            let first = Cell::new(true);
            let (runs, now, asked) = looked(going.logs.path(), || {
                (!first.take()).then(|| going.holder.pid())
            });
            assert_eq!(codes(&runs), [RUNNING]);
            assert_eq!((now, asked), (Some(going.told()), 2));
        }

        /// A run writes its result before it lets go of the lock.
        #[test]
        fn a_run_that_ended_and_still_holds_the_lock() {
            let going = Going::start();
            std::fs::write(going.result(), DONE).unwrap();
            let (runs, now, asked) = looked(going.logs.path(), || Some(going.holder.pid()));
            assert_eq!(codes(&runs), ["checked"]);
            assert_eq!((now, asked), (Some(going.told()), 1));
        }

        /// Only a `run.log` in a run's folder names a run.
        #[test]
        fn a_holder_that_makes_no_run() {
            // autorewritten
            let t = TempDir::new("bkob-status-holder");
            let logs = t.path().join("logs");
            for (command, name, log) in [
                (
                    "check --full --repair",
                    Some("check --repair"),
                    "20261222-020000/run.log.old",
                ),
                ("flock", None, "elsewhere/run.log"),
            ] {
                let holder = Holder::start(t.path(), command, &t.path().join(log));
                let (_, now) = last_runs(&logs, &|| Some(holder.pid()));
                let expected = Running {
                    command: name,
                    run: None,
                };
                assert_eq!(now, Some(expected), "{command}");
            }
            // It ended once it was asked for: no process has this pid.
            let (_, now) = last_runs(&logs, &|| Some(i64::MAX));
            assert_eq!(now, None);
        }

        /// The real lock's holder is found, and asking takes nothing from it
        /// or the next.  Which run it makes isn't looked at: the holder is
        /// this process, where another test may have a run's log open.
        #[test]
        fn the_lock_is_only_asked_about() {
            // autorewritten
            let t = TempDir::new("bkob-status-lock");
            let locks = t.path().join("backotter");
            let now = || {
                let holder = || run::busy::flock_holder(&locks.join(lock::LOCK_FILE));
                last_runs(&t.path().join("logs"), &holder).1
            };
            let take = || lock::take(&locks, lock::LOCK_FILE).unwrap();
            let held = take().unwrap();
            assert!(now().is_some());
            drop(held);
            assert!(lock::soon(|| now().is_none()));
            assert!(lock::soon(|| take().is_some()));
        }
    }

    // ---- the backups --------------------------------------------------------

    /// A snapshot made at TIME, each of its own backup.
    fn snap(id: &str, time: &str, tags: &[&str]) -> Snapshot {
        // autorewritten
        Snapshot {
            id: id.into(),
            original: None,
            tree: String::new(),
            time: time.into(),
            utc: crate::rustic::parse::utc(time).unwrap(),
            hostname: "h".into(),
            label: String::new(),
            paths: vec!["/".into()],
            tags: tags.iter().map(|t| (*t).to_string()).collect(),
            error_count: 0,
        }
    }

    /// `snap` on DAY of December.
    fn on(day: u32, id: &str, tags: &[&str]) -> Snapshot {
        snap(id, &format!("2026-12-{day:02}T00:00:00Z"), tags)
    }

    /// A copy of DAY's backup, as a tag change that was cut short leaves
    /// them.
    fn copy(day: u32, id: &str, tags: &[&str]) -> Snapshot {
        Snapshot {
            original: Some(format!("first{day}")),
            tree: format!("tree{day}"),
            ..on(day, id, tags)
        }
    }

    /// `sort_out`, by id.
    fn sorted(snaps: &[Snapshot]) -> (Option<&str>, Vec<&str>, usize) {
        let (checked, unchecked, damaged) = sort_out(snaps);
        let unchecked = unchecked.iter().map(|s| s.id.as_str()).collect();
        (checked.map(|s| s.id.as_str()), unchecked, damaged)
    }

    fn newest_complete(snaps: &[Snapshot]) -> Option<&str> {
        newest_checked(snaps, |s| files_missing(s) == 0).map(|s| s.id.as_str())
    }

    #[test]
    fn a_local_repository_shown_by_its_drive() {
        let local = Target::Local {
            uuid: "0b7c1d2e-aaaa".into(),
        };
        assert_eq!(
            shown(&local, "39e05763-96da", "/run/bko-backup/machine/repo"),
            "backotter/machines/39e05763-96da/repo on the backup drive (file system UUID 0b7c1d2e-aaaa)"
        );
    }

    /// As opened, never by the config's URL.
    #[test]
    fn a_rest_repository_shown_as_opened() {
        let rest = Target::Rest {
            url: "rest:https://m@host:8000/m/".into(),
        };
        let opened = "rest:https://host:8000/m/";
        assert_eq!(shown(&rest, "39e05763-96da", opened), opened);
    }

    #[test]
    fn missing_files_counted_by_the_tag() {
        // autorewritten
        for (tags, missing) in [
            (&[][..], 0),
            (&["bko-backup", "partially"], 0),
            (&["bko-backup", "partial:3"], 3),
            (&["partial:0"], 0),
            (&["partial:many"], 1),
            (&["partial:"], 1),
            (&["partial: 3"], 1),
            (&["partial:2", "partial:5"], 2),
        ] {
            assert_eq!(files_missing(&on(1, "a", tags)), missing, "{tags:?}");
        }
    }

    #[test]
    fn snapshots_sorted_out() {
        // autorewritten
        let labelled = |s| Snapshot {
            label: " ".into(),
            ..s
        };
        let snaps = [
            on(2, "b", &[UNCHECKED]),
            on(1, "a", &[]),
            on(3, "c", &["bko-backup", "bko-daily"]),
            on(4, "d", &[decide::DAMAGED_TAG]),
            on(5, "e", &[UNCHECKED]),
            labelled(on(6, "f", &[])),
            labelled(on(7, "g", &[UNCHECKED])),
        ];
        assert_eq!(sorted(&snaps), (Some("c"), vec!["g", "e", "b"], 1));
        assert_eq!(sorted(&snaps[3..]), (None, vec!["g", "e"], 1));
        assert_eq!(sorted(&[]), (None, vec![], 0));
    }

    /// By the moment, whatever its offset; by the id at the same one.
    #[test]
    fn the_newest_by_utc_then_id() {
        // autorewritten
        let early = "2026-12-01T23:00:00+14:00";
        let late = "2026-12-01T12:00:00.5Z";
        let checked = [
            snap("e", early, &[]),
            snap("d", "2026-12-01T12:00:00Z", &[]),
            snap("a", late, &[]),
            snap("c", late, &[]),
            snap("b", late, &[]),
        ];
        assert_eq!(sorted(&checked).0, Some("c"));
        let unchecked = checked.map(|s| Snapshot {
            tags: vec![UNCHECKED.into()],
            // Backups of their own, though made at one moment.
            tree: s.id.clone(),
            ..s
        });
        assert_eq!(sorted(&unchecked).1, ["c", "b", "a", "d", "e"]);
    }

    /// Each backup is counted once, and one that is damaged, or lacks files,
    /// isn't taken for a good one by its older copy.
    #[test]
    fn copies_of_a_backup_counted_once() {
        // autorewritten
        let snaps = [
            copy(1, "a", &[UNCHECKED]),
            copy(1, "b", &[]),
            copy(2, "c", &[]),
            copy(2, "d", &[UNCHECKED, decide::DAMAGED_TAG]),
            copy(2, "e", &[UNCHECKED, decide::DAMAGED_TAG]),
        ];
        assert_eq!(sorted(&snaps), (Some("b"), vec!["e"], 1));
        assert_eq!(newest_complete(&snaps), Some("b"));
        let snaps = [
            copy(1, "a", &[]),
            copy(2, "b", &[]),
            copy(2, "c", &["partial:2"]),
        ];
        assert_eq!(sorted(&snaps).0, Some("c"));
        assert_eq!(newest_complete(&snaps), Some("a"));
    }

    #[test]
    fn the_newest_complete_backup() {
        let snaps = [
            on(1, "a", &[]),
            on(2, "b", &["partial:3"]),
            on(3, "c", &[UNCHECKED]),
        ];
        assert_eq!(sorted(&snaps).0, Some("b"));
        assert_eq!(newest_complete(&snaps), Some("a"));
        assert_eq!(newest_complete(&snaps[1..]), None);
    }

    fn stick(id: &str, sequence: u64) -> state::StickWrite {
        state::StickWrite {
            stick_id: id.into(),
            written: "2026-12-20T03:00:00Z".into(),
            sequence,
        }
    }

    #[test]
    fn a_stick_with_an_older_sequence_is_behind() {
        // autorewritten
        let config = r#"{"format": "bko-backup-config", "schema": 1,
            "target": {"kind": "local", "uuid": "1b2c3d4e-0000-4000-8000-000000000001"},
            "repository_id": "58e6d50e46218b9aa5f58b62ee74ac5c2198bea560ccca33c48aa8ba4e1d7a01",
            "disks": ["S1"]}"#;
        let st = State {
            dir: "/nowhere".into(),
            install_id: crate::installid::InstallId::parse("i").unwrap(),
            config: Config::parse(config).unwrap(),
            sequence: 9,
            layouts_since: None,
            sticks: vec![stick("a", 4), stick("b", 5), stick("c", 6)],
            rest_login: false,
            lvm_live: Vec::new(),
        };
        let told = |a, b, c| vec![(stick("a", 4), a), (stick("b", 5), b), (stick("c", 6), c)];
        assert_eq!(sticks_behind(&st, Some(5)), told(true, false, false));
        assert_eq!(sticks_behind(&st, None), told(false, false, false));
    }

    /// Only the damage of the repository set up now stops the runs: a
    /// record of an earlier one's doesn't count, one that can't be read
    /// does.
    #[test]
    fn damage_of_this_repository() {
        // autoreviewed: original kept
        let t = TempDir::new("bkob-status");
        let d = t.path().join("st");
        state::ensure_dir(&d).unwrap();
        assert!(!damaged(&d, "r1"));
        let record =
            br#"{"repository_id": "r1", "packs": ["p1"], "found": "2026-12-16T00:00:00Z"}"#;
        state::write_file(&d, state::DAMAGED, record).unwrap();
        assert!(damaged(&d, "r1"));
        assert!(!damaged(&d, "r2"), "setup moved to another repository");
        state::write_file(&d, state::DAMAGED, b"nope").unwrap();
        assert!(damaged(&d, "r2"), "it may be this one's");
    }

    // ---- the text and the JSON ----------------------------------------------

    /// A machine set up, before its first run.
    fn fresh() -> Status {
        // autorewritten
        Status {
            install_id: "machine1".into(),
            repository_id: "repo1".into(),
            runs: Ok(Vec::new()),
            running: None,
            backups: Ok(Backups {
                repository: "the drive".into(),
                ..Backups::default()
            }),
            damaged_mark: false,
            sticks: Vec::new(),
            next_run: None,
            lvm_live: Vec::new(),
        }
    }

    /// One with something of everything to tell.
    fn full() -> Status {
        // autorewritten
        Status {
            runs: Ok(vec![
                RunResult {
                    snapshot: Some("s3".into()),
                    capture_line: Some("2 of 3 captured".into()),
                    ..passed("run2")
                },
                RunResult {
                    exit: Some(4),
                    code: "target_absent".into(),
                    text: "not plugged in\r\nmore".into(),
                    dry_run: true,
                    ..passed("run1")
                },
            ]),
            running: Some(Running {
                command: Some("check"),
                run: None,
            }),
            backups: Ok(Backups {
                repository: "the drive".into(),
                snapshots: 6,
                checked: Some(("s3".into(), "day3".into(), Some(7))),
                missing: 2,
                complete: Some(("s1".into(), "day1".into())),
                unchecked: vec![("u2".into(), "day2".into()), ("u1".into(), "day1".into())],
                damaged_tagged: 1,
            }),
            damaged_mark: true,
            sticks: vec![(stick("ab", 6), true), (stick("cd", 7), false)],
            next_run: Some("tomorrow".into()),
            lvm_live: vec![state::HeldLv {
                lv: "vg/srv".into(),
                path: "/srv".into(),
                pool: "vg/pool".into(),
                run: "20261221-101500".into(),
                why: "its data is 90.12% full".into(),
            }],
            ..fresh()
        }
    }

    /// The lines that CHANGE to a fresh machine's status takes out of its
    /// text (`- `), then those it puts in (`+ `).
    fn text_change(change: impl FnOnce(&mut Status)) -> Vec<String> {
        // autorewritten
        let mut s = fresh();
        let before = human(&s);
        change(&mut s);
        let after = human(&s);
        let only = |sign: &str, a: &str, b: &str| -> Vec<String> {
            let new = a.lines().filter(|l| !b.lines().any(|o| o == *l));
            new.map(|l| format!("{sign} {l}")).collect()
        };
        [only("-", &before, &after), only("+", &after, &before)].concat()
    }

    #[test]
    fn the_text_of_a_fresh_machine() {
        // autorewritten
        assert_eq!(
            human(&fresh()),
            "machine machine1, repository repo1\n\
             no run yet\n\
             0 snapshot(s) in the drive\n\
             no checked backup yet\n\
             no stick written yet: a run writes a plugged-in rescue stick after each pass, `bko-backup stick` at any time\n\
             next run: not known (no timer or cron file seen: run `bko-backup setup`)\n"
        );
    }

    #[test]
    fn the_text_with_everything_in_it() {
        // autorewritten
        let text = "\
machine machine1, repository repo1
running now: `bko-backup check`
last runs, newest first:
  run2: checked, snapshot s3
    2 of 3 captured
  run1 (dry run): exit 4, target_absent: not plugged in
6 snapshot(s) in the drive
newest checked backup: s3 (day3), partial: 2 files missing
newest complete backup: s1 (day1)
2 bko-unchecked snapshot(s) kept (a read-back failed or didn't finish; bko-rescue offers them last), newest u2 (day2)
1 snapshot(s) tagged bko-damaged by `check --repair` (each can't be restored whole while its blobs are missing, its other files can; a later backup may write them again; the first due prune after a checked backup forgets this tool's of this host still missing blobs, their other files with them, unless the repository has a pack that the index doesn't name; while one missing blobs is kept a prune refuses)
the repository is marked damaged: runs stop until `bko-backup check --repair`
LVM vg/srv (/srv) is read live since run 20261221-101500 stopped at its thin pool vg/pool's ceiling (its data is 90.12% full): `bko-backup setup` again once the pool has room
stick ab: written 2026-12-20T03:00:00Z (sequence 6), behind the newest checked backup: `bko-backup stick`
stick cd: written 2026-12-20T03:00:00Z (sequence 7)
next run: tomorrow
";
        assert_eq!(human(&full()), text);
    }

    #[test]
    fn each_run_on_its_line() {
        // autorewritten
        let run = |exit, code: &str, text: &str| RunResult {
            exit,
            code: code.into(),
            text: text.into(),
            ..passed("a")
        };
        let saved = |id: &str, r| RunResult {
            snapshot: Some(id.into()),
            ..r
        };
        let dry = |r| RunResult { dry_run: true, ..r };
        for (r, line) in [
            (run(Some(0), "", "not said"), "a: checked"),
            (run(Some(1), "failed", ""), "a: exit 1, failed"),
            (
                run(Some(1), "failed", "why\nmore"),
                "a: exit 1, failed: why",
            ),
            (run(Some(1), "failed", "\nmore"), "a: exit 1, failed: "),
            (run(None, "no_result", "why"), "a: no_result: why"),
            (run(None, RUNNING, ""), "a: running now"),
            (
                dry(run(None, "no_result", "why")),
                "a (dry run): no_result: why",
            ),
            (
                saved("s1", run(Some(5), "partial", "why")),
                "a: exit 5, partial, snapshot s1: why",
            ),
            (saved("", passed("a")), "a: checked, snapshot "),
        ] {
            assert_eq!(
                text_change(|s| s.runs = Ok(vec![r])),
                [
                    "- no run yet",
                    "+ last runs, newest first:",
                    &format!("+   {line}")
                ],
                "{line}"
            );
        }
    }

    #[test]
    fn unread_runs_are_not_called_none() {
        assert_eq!(
            text_change(|s| s.runs = Err("logs: why".into())),
            [
                "- no run yet",
                "+ the last runs' results can't be read: logs: why"
            ]
        );
    }

    /// The lock's holder is said by itself, unless it makes a run whose
    /// line says it.
    #[test]
    fn the_lock_holder_said_once() {
        // autorewritten
        let said = |command, run: Option<&str>| {
            let mut s = full();
            s.running = Some(Running {
                command,
                run: run.map(str::to_string),
            });
            let line = human(&s).lines().nth(1).unwrap().to_string();
            line.strip_prefix("running now: ").map(str::to_string)
        };
        assert_eq!(said(Some("run"), Some("run1")), None);
        assert_eq!(
            said(Some("run"), Some("run0")).as_deref(),
            Some("`bko-backup run`")
        );
        assert_eq!(
            said(Some("prune"), None).as_deref(),
            Some("`bko-backup prune`")
        );
        assert_eq!(
            said(None, None).as_deref(),
            Some("another program, which holds the run lock")
        );
    }

    /// The newest checked backup, and the newest complete one only when
    /// that lacks files.
    #[test]
    fn a_partial_backup_said() {
        // autorewritten
        let said = |missing, complete: Option<&str>| {
            text_change(|s| {
                let b = s.backups.as_mut().unwrap();
                b.checked = Some(("d".into(), "day4".into(), None));
                b.missing = missing;
                b.complete = complete.map(|id| (id.into(), "day1".into()));
            })
        };
        let none = "- no checked backup yet";
        assert_eq!(
            said(0, Some("d")),
            [none, "+ newest checked backup: d (day4)"]
        );
        assert_eq!(
            said(1, None),
            [
                none,
                "+ newest checked backup: d (day4), partial: 1 file missing",
                "+ no complete backup yet"
            ]
        );
        assert_eq!(
            said(3, Some("a")),
            [
                none,
                "+ newest checked backup: d (day4), partial: 3 files missing",
                "+ newest complete backup: a (day1)"
            ]
        );
    }

    #[test]
    fn one_unchecked_backup_said() {
        // autorewritten
        let said = text_change(|s| {
            s.backups.as_mut().unwrap().unchecked = vec![("u1".into(), "day1".into())];
        });
        assert_eq!(
            said,
            [
                "+ 1 bko-unchecked snapshot(s) kept (a read-back failed or didn't finish; bko-rescue offers them last), newest u1 (day1)"
            ]
        );
    }

    /// The bundle's fault isn't called the repository's.
    #[test]
    fn an_unopened_repository_said_with_its_code() {
        // autorewritten
        let programs = "the repository wasn't read, as BackOtter's own programs can't be used now";
        let repository = "the repository can't be read now";
        for (code, what) in [
            ("bundle", programs),
            ("upgraded", programs),
            ("two_bundles", programs),
            ("target_absent", repository),
            ("rustic_version", repository),
            ("bundle_other", repository),
        ] {
            assert_eq!(
                text_change(|s| s.backups = Err(Stop::new(Exit::Failed, code, "why"))),
                [
                    "- 0 snapshot(s) in the drive",
                    "- no checked backup yet",
                    &format!("+ {what} ({code}): why")
                ],
                "{code}"
            );
        }
    }

    /// The state says the damage, so it is told with the drive unplugged too.
    #[test]
    fn a_damage_mark_said_without_the_repository() {
        // autorewritten
        assert_eq!(
            text_change(|s| {
                s.backups = Err(Stop::new(Exit::Deferred, "target_absent", "why"));
                s.damaged_mark = true;
            }),
            [
                "- 0 snapshot(s) in the drive",
                "- no checked backup yet",
                "+ the repository can't be read now (target_absent): why",
                "+ the repository is marked damaged: runs stop until `bko-backup check --repair`"
            ]
        );
    }

    /// `doc`'s fields after the header every document has, as JSON.
    fn fields(s: &Status) -> String {
        let Value::Obj(all) = doc(s) else {
            panic!("no object");
        };
        let (header, own) = all.split_at(4);
        let names: Vec<&str> = header.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["format", "schema", "version", "generated"]);
        assert_eq!(header[0].1, Value::from("bko-backup-status"));
        Value::Obj(own.to_vec()).compact()
    }

    /// EXPECTED is JSON, laid out for reading; the order of its keys counts.
    fn assert_fields(s: &Status, expected: &str) {
        let expected = json::parse(expected).unwrap();
        assert_eq!(fields(s), expected.compact());
    }

    #[test]
    fn the_json_of_a_fresh_machine() {
        // autorewritten
        assert_fields(
            &fresh(),
            r#"{
                "install_id": "machine1", "repository_id": "repo1",
                "runs": [], "runs_error": null, "running": null,
                "repository": {
                    "readable": true, "shown": "the drive", "snapshots": 0,
                    "newest_checked": null, "newest_complete": null,
                    "unchecked": [], "damaged_tagged": 0
                },
                "damaged": false, "sticks": [], "lvm_live": [], "next_run": null
            }"#,
        );
    }

    #[test]
    fn the_json_with_everything_in_it() {
        // autorewritten
        assert_fields(
            &full(),
            r#"{
                "install_id": "machine1", "repository_id": "repo1",
                "runs": [
                    {"name": "run2", "exit": 0, "code": "checked", "text": "", "dry_run": false,
                     "snapshot": "s3", "capture_line": "2 of 3 captured"},
                    {"name": "run1", "exit": 4, "code": "target_absent", "text": "not plugged in\r\nmore",
                     "dry_run": true, "snapshot": null, "capture_line": null}
                ],
                "runs_error": null,
                "running": {"command": "check", "run": null},
                "repository": {
                    "readable": true, "shown": "the drive", "snapshots": 6,
                    "newest_checked": {"id": "s3", "time": "day3", "sequence": 7, "partial": 2},
                    "newest_complete": {"id": "s1", "time": "day1"},
                    "unchecked": [{"id": "u2", "time": "day2"}, {"id": "u1", "time": "day1"}],
                    "damaged_tagged": 1
                },
                "damaged": true,
                "sticks": [
                    {"stick_id": "ab", "written": "2026-12-20T03:00:00Z", "sequence": 6, "behind": true},
                    {"stick_id": "cd", "written": "2026-12-20T03:00:00Z", "sequence": 7, "behind": false}
                ],
                "lvm_live": [{"lv": "vg/srv", "path": "/srv", "pool": "vg/pool",
                              "run": "20261221-101500", "why": "its data is 90.12% full"}],
                "next_run": "tomorrow"
            }"#,
        );
    }

    #[test]
    fn the_json_of_what_is_not_known() {
        // autorewritten
        let s = Status {
            runs: Err("logs: why".into()),
            running: Some(Running {
                command: None,
                run: Some("run3".into()),
            }),
            backups: Err(Stop::new(Exit::Deferred, "target_absent", "not plugged in")),
            ..fresh()
        };
        assert_fields(
            &s,
            r#"{
                "install_id": "machine1", "repository_id": "repo1",
                "runs": [], "runs_error": "logs: why",
                "running": {"command": null, "run": "run3"},
                "repository": {"readable": false, "code": "target_absent", "text": "not plugged in"},
                "damaged": false, "sticks": [], "lvm_live": [], "next_run": null
            }"#,
        );
        // A run going on has no exit, a system.json that can't be read no
        // sequence.
        let mut s = full();
        let newest = &mut s.runs.as_mut().unwrap()[0];
        (newest.exit, newest.code) = (None, RUNNING.into());
        s.backups.as_mut().unwrap().checked = Some(("s3".into(), "day3".into(), None));
        let d = doc(&s);
        assert_eq!(d.at(&["runs", "0", "exit"]), Some(&Value::Null));
        assert_eq!(d.str_at(&["runs", "0", "code"]), Some("running"));
        let sequence = ["repository", "newest_checked", "sequence"];
        assert_eq!(d.at(&sequence), Some(&Value::Null));
    }

    #[test]
    fn the_largest_numbers_told_whole() {
        let mut s = full();
        s.runs.as_mut().unwrap()[0].exit = Some(u64::MAX);
        s.backups.as_mut().unwrap().snapshots = usize::MAX;
        let d = doc(&s);
        let told = |at: &[&str]| d.at(at).cloned();
        assert_eq!(told(&["runs", "0", "exit"]), Some(u64::MAX.into()));
        assert_eq!(told(&["repository", "snapshots"]), Some(usize::MAX.into()));
    }
}
