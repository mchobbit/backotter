//! Database hooks (docs/design/bko-backup.md, "Hooks", build step BB9):
//! config.json's `hooks`, each `{"name", "pre", "post", "covers",
//! "timeout_s", "on_fail"}`, run around the snapshots (exec.rs), and the
//! warning for a database no hook covers (db.rs).
//!
//! A run (run/mod.rs) starts by running the `post`s a killed run left in
//! `hooks-pending` (pending.rs), before its sweep, its state or anything
//! else.  Step 5 runs the `pre`s in config.json's order, each `post`
//! recorded in `hooks-pending` before its `pre` starts; a `pre` that fails
//! fails the run (exit 1, nothing saved) unless its hook says `on_fail:
//! warn`, and stops the ones after it.  Step 7 runs the `post`s in reverse
//! order, each struck from `hooks-pending` as it ends: right after the
//! snapshots when nothing is read live but a boot file system (which must
//! come out unchanged, or the run fails), else after the backup; and on
//! every way out of the run that started a `pre`: an error, a signal, a
//! panic, the early exits.  A `post`'s failure is said; the run goes on.
//!
//! What a hook covers: the units its `covers` names (db.rs's `covers`),
//! once its `pre` passed (a hook with none: always).  A database (db.rs)
//! whose data a run reads live and no such hook covers is said in the
//! run's result, and at setup.

pub mod db;
pub mod exec;
pub mod pending;

use crate::config::{Hook, LeftOut, OnFail};
use crate::exit::{Exit, Stop};
use crate::run::report::Report;
use crate::rustic::redact::Redactor;
use crate::system::{Capture, How};
use bko_holt::json::{Obj, Value};
use exec::{Cmd, End, Group, Stage};
use pending::Entry;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Where a run keeps the `post`s it owes.
pub const PENDING: &str = "/run/backotter/hooks-pending";

/// Where setup's examples dump a database: a folder that is backed up.
pub const DUMP_DIR: &str = "/var/backups/bko-backup";

/// One hook command's end, as the result tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub name: String,
    pub stage: Stage,
    /// A `post` a killed run left.
    pub pending: bool,
    pub end: End,
    pub secs: u64,
    /// Its last lines of output.
    pub tail: Vec<String>,
}

impl Ran {
    /// `hook pg pre exited 1 (3 s): LAST LINES`, those only when it failed.
    pub fn line(&self) -> String {
        // autorewritten
        let left = if self.pending {
            " (left by a killed run)"
        } else {
            ""
        };
        let mut line = format!(
            "hook {} {}{left} {} ({} s)",
            self.name,
            self.stage.as_str(),
            self.end,
            self.secs
        );
        if !self.end.ok() && !self.tail.is_empty() {
            line.push_str(": ");
            line.push_str(&self.tail.join(" / "));
        }
        line
    }

    pub fn to_json(&self) -> Value {
        Obj::new()
            .set("name", self.name.as_str())
            .set("stage", self.stage.as_str())
            .set("pending", self.pending)
            .set("ok", self.end.ok())
            .set("end", self.end.to_string())
            .set("seconds", self.secs)
            .build()
    }
}

/// What a run's hooks hold for it: where its `post`s are recorded, those
/// still owed, and what the `pre`s covered.
pub struct Session {
    pub file: PathBuf,
    pub stamp: String,
    stop: Option<&'static AtomicBool>,
    redactor: Arc<Redactor>,
    log: Option<std::fs::File>,
    /// The `post`s still to run, in the order their `pre`s started.
    pub owed: Vec<Entry>,
    /// The units of the hooks whose `pre` passed (or that have none).
    pub covered: Vec<String>,
    /// The hooks whose `pre` failed, with their `covers`.
    pub failed: Vec<(String, Vec<String>)>,
    /// A `pre` was started.
    pub ran_pre: bool,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (file, owed) = (self.file.display(), self.owed.len());
        write!(f, "Session({file}, {owed} owed)")
    }
}

/// The filter for what hooks write: the repository's password (from the
/// state folder STATE) and bko-holt's scrubs.
pub fn redactor(state: &Path) -> Arc<Redactor> {
    let mut r = Redactor::new();
    if let Ok(Some(mut pw)) = crate::state::read_own(state, crate::state::PASSWORD, 4096) {
        let first = pw.lines().next().unwrap_or("").to_string();
        r.learn_password(&first);
        let mut first = first;
        bko_holt::recovery::zeroize_string(&mut first);
        bko_holt::recovery::zeroize_string(&mut pw);
    }
    Arc::new(r)
}

impl Session {
    /// FILE the `post`s are recorded in, STAMP the run's, STOP its stop
    /// flag (for the `pre`s), LOG its run.log.
    pub fn new(
        file: PathBuf,
        stamp: String,
        stop: Option<&'static AtomicBool>,
        redactor: Arc<Redactor>,
        log: Option<std::fs::File>,
    ) -> Self {
        // autorewritten
        Session {
            file,
            stamp,
            stop,
            redactor,
            log,
            owed: Vec::new(),
            covered: Vec::new(),
            failed: Vec::new(),
            ran_pre: false,
        }
    }

    /// Runs hook NAME's STAGE command, ARGV, to its end.  Only a `pre` is
    /// stopped by the stop flag: a `post` runs on the way out of a stopped
    /// run too.
    fn call(
        &self,
        name: &str,
        stage: Stage,
        argv: &[String],
        timeout_s: u64,
        stamp: &str,
        spawned: Option<&dyn Fn(Group)>,
    ) -> exec::Outcome {
        // autorewritten
        exec::run(&Cmd {
            name,
            stage,
            argv,
            timeout_s,
            stamp,
            stop: self.stop.filter(|_| stage == Stage::Pre),
            log: self.log.as_ref(),
            redactor: &self.redactor,
            spawned,
        })
    }

    /// Run step 1, first of all: what a killed run's `pre`s left running
    /// ended (their process groups, as recorded), then the `post`s it left,
    /// in reverse order, each struck from the file as it ends (one that
    /// fails is said and struck all the same: it would fail every run
    /// after).
    ///
    /// # Errors
    ///
    /// The file isn't the run's own, doesn't parse, or can't be rewritten:
    /// exit 1, nothing run past that point.
    pub fn run_pending(&self, rep: &mut Report) -> Result<(), Stop> {
        // autorewritten
        let bad = |e: String| {
            Stop::new(
                Exit::Failed,
                "hooks_pending",
                format!(
                    "{e}: post hooks a killed run left can't be run from it; run them by hand, remove {}, and run again",
                    self.file.display()
                ),
            )
        };
        let Some(mut left) = pending::read(&self.file).map_err(bad)? else {
            return Ok(());
        };
        for e in &left {
            Self::end_left_pre(e, rep);
        }

        // An entry with no post was there for its pre's group alone.
        let read = left.len();
        left.retain(|e| e.post.is_some());
        if left.is_empty() || left.len() < read {
            pending::write(&self.file, &left).map_err(bad)?;
        }
        if left.is_empty() {
            return Ok(());
        }

        let whose: Vec<String> = left
            .iter()
            .map(|e| format!("{}, of run {}", e.name, e.run))
            .collect();
        rep.note(format!(
            "{} post hook(s) a killed run left ({}): run first",
            left.len(),
            whose.join("; ")
        ));
        while let Some(e) = left.pop() {
            Self::tell_post(self.run_post(&e, true), rep);
            pending::write(&self.file, &left).map_err(bad)?;
        }
        Ok(())
    }

    /// Kills what the `pre` of E, an entry a killed run left, still has
    /// running.
    fn end_left_pre(e: &Entry, rep: &mut Report) {
        // autorewritten
        let Some(group) = e.group else { return };
        let (killed, still) = exec::end_group(group);
        let list = |pids: &[i32]| {
            let pids: Vec<String> = pids.iter().map(ToString::to_string).collect();
            pids.join(" ")
        };
        if !killed.is_empty() {
            rep.note(format!(
                "hook {}'s pre was still running when run {} was killed: what it left (process group {}: {}) killed before anything else",
                e.name,
                e.run,
                group.pgid,
                list(&killed)
            ));
        }
        if !still.is_empty() {
            rep.note(format!(
                "hook {}'s pre of run {}: process(es) {} of its group still there after SIGKILL",
                e.name,
                e.run,
                list(&still)
            ));
        }
    }

    /// Run step 7, and every way out: the `post`s owed, in reverse order,
    /// each struck (from the list, then the file) once it ended, so one
    /// whose call never returned (a panic) is still owed; none stopped by
    /// the stop flag (only by its timeout).  A failure is said; the run
    /// goes on.
    pub fn posts(&mut self, rep: &mut Report) {
        // autorewritten
        while let Some(e) = self.owed.last().cloned() {
            if e.post.is_none() {
                self.owed.pop();
                continue;
            }
            let ran = self.run_post(&e, false);
            self.owed.pop();
            Self::tell_post(ran, rep);
            if let Err(why) = pending::write(&self.file, &self.owed) {
                rep.note(format!(
                    "{} couldn't be rewritten ({why}): the next run runs hook {}'s post again",
                    self.file.display(),
                    e.name
                ));
            }
        }
    }

    /// Runs E's `post`, with the stamp of the run that started its `pre`.
    fn run_post(&self, e: &Entry, pending: bool) -> Ran {
        // autorewritten
        let argv = e.post.as_deref().unwrap_or_default();
        let o = self.call(&e.name, Stage::Post, argv, e.timeout_s, &e.run, None);
        Ran {
            name: e.name.clone(),
            stage: Stage::Post,
            pending,
            end: o.end,
            secs: o.secs,
            tail: o.tail,
        }
    }

    /// Tells how a `post` ended: a failure is kept for the result too.
    fn tell_post(ran: Ran, rep: &mut Report) {
        // autorewritten
        let line = ran.line();
        if ran.end.ok() {
            rep.say(&line);
        } else if ran.pending {
            rep.note(format!("{line} (struck all the same)"));
        } else {
            rep.note(line);
        }
        rep.hooks.push(ran);
    }

    /// Run step 5: HOOKS' `pre`s in order, each `post` recorded first, the
    /// `pre`'s process group with it while the `pre` runs.
    ///
    /// # Errors
    ///
    /// Exit 1: a hook's command others could change (`refused`, before any
    /// `pre`: `hook_failed`), a `pre` failed whose hook says `on_fail:
    /// fail` (`hook_failed`), the stop flag (`interrupted`), or a `post`
    /// couldn't be recorded (`hooks_pending`, that `pre` not started).  The
    /// `post`s owed then run on the way out (`posts`).
    pub fn pres(&mut self, hooks: &[Hook], rep: &mut Report) -> Result<(), Stop> {
        // autorewritten
        if let Some(why) = refused(hooks).first() {
            return Err(Stop::new(
                Exit::Failed,
                "hook_failed",
                format!("{why}: nothing saved"),
            ));
        }
        for h in hooks {
            if self
                .stop
                .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::SeqCst))
            {
                return Err(Stop::new(
                    Exit::Failed,
                    "interrupted",
                    "stopped by a signal before the hooks were done: nothing saved",
                ));
            }
            if h.post.is_some() {
                self.owe_post(h)?;
            }
            if let Some(pre) = &h.pre {
                self.ran_pre = true;
                let ran = self.run_pre(h, pre, rep);
                self.judge_pre(h, ran, rep)?;
            } else {
                rep.say(&format!(
                    "hook {} has no pre: its post runs after the snapshots",
                    h.name
                ));
                self.covered.extend_from_slice(&h.covers);
            }
        }
        Ok(())
    }

    /// H as the file of owed `post`s holds it, no process group in it.
    fn entry_of(&self, h: &Hook) -> Entry {
        Entry {
            name: h.name.clone(),
            post: h.post.clone(),
            timeout_s: h.timeout_s,
            run: self.stamp.clone(),
            group: None,
        }
    }

    /// H's `post` owed from here on, and recorded in the file.
    fn owe_post(&mut self, h: &Hook) -> Result<(), Stop> {
        // autorewritten
        self.owed.push(self.entry_of(h));
        let Err(why) = pending::write(&self.file, &self.owed) else {
            return Ok(());
        };
        self.owed.pop();
        // The rename may be done when the error came (the folder's sync):
        // the file put back as it was, so no run runs a post whose pre
        // never started.
        let _ = pending::write(&self.file, &self.owed);
        Err(Stop::new(
            Exit::Failed,
            "hooks_pending",
            format!(
                "hook {}'s post couldn't be recorded ({why}), so its pre wasn't run: nothing saved",
                h.name
            ),
        ))
    }

    /// Runs H's `pre`, PRE, its process group in the file while it runs:
    /// should this run be killed, the next ends what it left before its
    /// `post`.
    fn run_pre(&self, h: &Hook, pre: &[String], rep: &mut Report) -> Ran {
        // autorewritten
        // What became of recording the group; None: never started.
        let recorded = std::cell::Cell::new(None);
        let record = |group: Group| {
            let mut entries = self.owed.clone();
            if h.post.is_none() {
                // Nothing is owed for H: an entry of its own, for the group.
                entries.push(self.entry_of(h));
            }
            if let Some(last) = entries.last_mut() {
                last.group = Some(group);
            }
            recorded.set(Some(pending::write(&self.file, &entries)));
        };
        let done = self.call(
            &h.name,
            Stage::Pre,
            pre,
            h.timeout_s,
            &self.stamp,
            Some(&record),
        );
        match recorded.take() {
            Some(Ok(())) => {
                if let Err(why) = pending::write(&self.file, &self.owed) {
                    rep.note(format!(
                        "{} couldn't be rewritten once hook {}'s pre ended ({why}): should this run be killed, the next ends what that pre left",
                        self.file.display(),
                        h.name
                    ));
                }
            }
            Some(Err(why)) => rep.note(format!(
                "hook {}'s process group couldn't be recorded in {} ({why})",
                h.name,
                self.file.display()
            )),
            None => {}
        }
        Ran {
            name: h.name.clone(),
            stage: Stage::Pre,
            pending: false,
            end: done.end,
            secs: done.secs,
            tail: done.tail,
        }
    }

    /// Tells RAN, H's `pre`, and what it leads to (`pre_verdict`): H's units
    /// covered or not, the run going on or stopped.
    fn judge_pre(&mut self, h: &Hook, ran: Ran, rep: &mut Report) -> Result<(), Stop> {
        // autorewritten
        let line = ran.line();
        let verdict = pre_verdict(&ran.end, h.on_fail);
        rep.hooks.push(ran);
        if matches!(verdict, PreVerdict::Warn | PreVerdict::Fail) {
            self.failed.push((h.name.clone(), h.covers.clone()));
        }
        match verdict {
            PreVerdict::Go => {
                rep.say(&line);
                self.covered.extend_from_slice(&h.covers);
                Ok(())
            }
            PreVerdict::Warn => {
                let uncovered = if h.covers.is_empty() {
                    String::new()
                } else {
                    format!(", {} not covered by it", h.covers.join(", "))
                };
                rep.note(format!(
                    "{line}; its hook says on_fail warn: the run goes on{uncovered}"
                ));
                Ok(())
            }
            PreVerdict::Stopped => {
                rep.say(&line);
                Err(Stop::new(
                    Exit::Failed,
                    "interrupted",
                    format!(
                        "stopped by a signal during hook {}'s pre: nothing saved",
                        h.name
                    ),
                ))
            }
            PreVerdict::Fail => {
                rep.say(&line);
                Err(Stop::new(
                    Exit::Failed,
                    "hook_failed",
                    format!("{line}: nothing saved (its hook says on_fail fail)"),
                ))
            }
        }
    }
}

/// The hooks among HOOKS whose `pre` or `post` command others than root
/// could change (`exec::unsafe_command`), a line for each command: a run
/// refuses them before any `pre` runs, as each would run as root.
pub fn refused(hooks: &[Hook]) -> Vec<String> {
    // autorewritten
    let mut out = Vec::new();
    for h in hooks {
        for (stage, argv) in [("pre", &h.pre), ("post", &h.post)] {
            let Some(exe) = argv.as_ref().and_then(|a| a.first()) else {
                continue;
            };
            if let Some(why) = exec::unsafe_command(exe) {
                out.push(format!(
                    "hook {}'s {stage} command {exe} is refused, as it would run as root: {why}",
                    h.name
                ));
            }
        }
    }
    out
}

/// What the end of a `pre` leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreVerdict {
    /// It passed.
    Go,
    /// It failed and its hook says `on_fail: warn`: said, the run goes on.
    Warn,
    /// The run's stop flag stopped it: the run stops, whatever `on_fail`.
    Stopped,
    /// It failed (an exit status, a signal, its timeout, not started): the
    /// run fails, nothing saved.
    Fail,
}

/// Run step 5's rule for a `pre` that ended END.
pub fn pre_verdict(end: &End, on_fail: OnFail) -> PreVerdict {
    match (end, on_fail) {
        _ if end.ok() => PreVerdict::Go,
        (End::Stopped, _) => PreVerdict::Stopped,
        (_, OnFail::Warn) => PreVerdict::Warn,
        (_, OnFail::Fail) => PreVerdict::Fail,
    }
}

/// Run step 7's rule: the `post`s run right after the snapshots (`true`)
/// when nothing is read live that needs a lock, else after the backup, so
/// one holds while live file systems are read.
///
/// CAPTURE is the plan's, as step 6 made it (a boot file system read live
/// still `live-unchanged`): every row must be `snapshot` or `quiescent`, and
/// none of the system's read-only mounts found read-write (REMOUNTED).  The
/// boot file systems (BOOT) may be read live: they must come out unchanged
/// at step 10 or the run fails, so no lock is needed for them.
pub fn posts_after_snapshots(
    capture: &[Capture],
    boot: &[String],
    remounted: &std::collections::BTreeSet<String>,
) -> bool {
    // autorewritten
    capture.iter().all(|row| {
        let needs_no_lock = match row.how {
            How::Snapshot | How::Quiescent => true,
            How::LiveUnchanged => boot.contains(&row.path),
            How::Live => false,
        };
        needs_no_lock && !remounted.contains(&row.path)
    })
}

/// Whether PATH is at or under folder DIR, component by component.
pub(crate) fn under(path: &str, dir: &str) -> bool {
    // `/` is left empty, and holds everything.
    let dir = dir.trim_end_matches('/');
    dir.is_empty()
        || path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// CAPTURE's row for PATH: the deepest whose path holds it.
pub fn row_of<'a>(capture: &'a [Capture], path: &str) -> Option<&'a Capture> {
    capture
        .iter()
        .filter(|row| under(path, &row.path))
        .max_by_key(|row| row.path.trim_end_matches('/').len())
}

/// Whether PATH is backed up at all: in a row of CAPTURE, not under an
/// exclude (its contents left out) or a file system setup left out (one
/// whose path is `/` leaves nothing out).
pub fn backed_up(
    path: &str,
    capture: &[Capture],
    excludes: &[String],
    left_out: &[LeftOut],
) -> bool {
    // autorewritten
    let excluded = || excludes.iter().any(|dir| under(path, dir));
    let on_left_out = || {
        left_out
            .iter()
            .filter_map(|l| l.path.as_deref())
            .any(|dir| dir != "/" && under(path, dir))
    };
    row_of(capture, path).is_some() && !excluded() && !on_left_out()
}

/// Whether a hook among COVERED (units) covers UNIT.
pub fn covered(covered: &[String], unit: &str) -> bool {
    covered.iter().any(|c| db::covers(c, unit))
}

/// The databases' warning (Consistency model, Databases): each of DBS
/// whose data is backed up and read live (a file system CAPTURE has
/// `live`: its data folder's, or that of any other file its server holds
/// open, PostgreSQL's WAL and tablespaces, `InnoDB`'s logs) and that no unit
/// of COVERED covers; FAILED names the hooks whose `pre` failed (their
/// units not covered by them).  A server in a container (another mount
/// namespace: where its files are on this system isn't known) is warned
/// of when anything backed up is read live.
pub fn warnings(
    dbs: &[db::Db],
    capture: &[Capture],
    covered_units: &[String],
    failed: &[(String, Vec<String>)],
    excludes: &[String],
    left_out: &[LeftOut],
) -> Vec<String> {
    // autorewritten
    let mut out = Vec::new();
    for d in dbs.iter().filter(|d| !covered(covered_units, &d.unit)) {
        if d.contained {
            if capture.iter().any(|row| row.how == How::Live) {
                out.push(format!(
                    "database: {} ({}) runs in a container (another mount namespace): where its files are on this system isn't known, nor whether they are read live; {}",
                    d.unit,
                    d.kind.as_str(),
                    remedy(d, failed)
                ));
            }
        } else if let Some((file, row)) = live_file(d, capture, excludes, left_out) {
            let what = if d.kind == db::Kind::Sqlite {
                format!("the SQLite database {} that {} holds open", d.path, d.unit)
            } else {
                format!("{} ({}, its data in {})", d.unit, d.kind.as_str(), d.path)
            };
            let place = if file == d.path {
                " is on".to_string()
            } else {
                format!(": its files in {file} are on")
            };
            out.push(format!(
                "database: {what}{place} {} ({}), read live: its files were copied while it wrote them, so a restore may not start it cleanly; {}",
                row.path,
                row.fstype,
                remedy(d, failed)
            ));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The first place of D's files that is backed up and read live, and its
/// row of CAPTURE.  None, too, when D's data itself is left out: the rest of
/// its files are no restore.
fn live_file<'a>(
    d: &'a db::Db,
    capture: &'a [Capture],
    excludes: &[String],
    left_out: &[LeftOut],
) -> Option<(&'a str, &'a Capture)> {
    // autorewritten
    let saved = |file: &str| backed_up(file, capture, excludes, left_out);
    if !saved(&d.path) {
        return None;
    }
    std::iter::once(&d.path)
        .chain(&d.extra)
        .filter(|file| saved(file))
        .filter_map(|file| Some((file.as_str(), row_of(capture, file)?)))
        .find(|(_, row)| row.how == How::Live)
}

/// What D's warning says to do: look at the hooks of FAILED that name it,
/// else write the hook that ends the warning.
fn remedy(d: &db::Db, failed: &[(String, Vec<String>)]) -> String {
    // autorewritten
    let hooks: Vec<&str> = failed
        .iter()
        .filter(|(_, units)| covered(units, &d.unit))
        .map(|(name, _)| name.as_str())
        .collect();
    if !hooks.is_empty() {
        return format!("hook {} names it, but its pre failed", hooks.join(", "));
    }
    let saves_it = match d.kind {
        _ if d.contained => "dumps it (in its container)",
        db::Kind::PostgreSql => "dumps it (setup offers pg_dumpall)",
        db::Kind::MySql | db::Kind::MariaDb => "dumps it (setup offers mysqldump)",
        db::Kind::Sqlite => "copies it (sqlite3's .backup) or stops its service",
    };
    format!(
        "a hook that {saves_it} before the backup and names {} in its covers ends this warning",
        d.unit
    )
}

/// What setup's examples rest on, read from the system.
pub struct ExampleEnv<'a> {
    /// Whether a command is in the hooks' `PATH`.
    pub have: &'a dyn Fn(&str) -> bool,
    /// A PostgreSQL data folder's `postmaster.pid`.
    pub postmaster_pid: &'a dyn Fn(&str) -> Option<String>,
}

/// PostgreSQL's port and socket folder, from its `postmaster.pid` TEXT
/// (its 4th and 5th lines; the folder only when it is a plain path).
pub fn pg_target(text: &str) -> Option<(u16, Option<String>)> {
    let l: Vec<&str> = text.lines().collect();
    let port = l.get(3)?.trim().parse::<u16>().ok().filter(|p| *p > 0)?;
    let dir = l
        .get(4)
        .map(|d| d.trim())
        .filter(|d| {
            d.starts_with('/')
                && d.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        })
        .map(str::to_string);
    Some((port, dir))
}

/// Which servers share a client's default (MySQL and MariaDB do).
fn family(k: db::Kind) -> u8 {
    match k {
        db::Kind::PostgreSql => 0,
        db::Kind::MySql | db::Kind::MariaDb => 1,
        db::Kind::Sqlite => 2,
    }
}

/// Setup's example hook for D, a server it found (PostgreSQL's
/// `pg_dumpall`, MySQL's and MariaDB's dump), into `DUMP_DIR`, a file named
/// after its unit: written to a new file, then renamed over the last, so a
/// failed dump never leaves a torn one in place.  ALONE: no other server of
/// its family runs here (else a PostgreSQL's is aimed at its own port, as
/// its `postmaster.pid` says, and a MySQL's or MariaDB's isn't offered:
/// each would dump the default server).  None: SQLite (one `.backup` per
/// database file, or the service stopped: the person's call), a server in
/// a container.
///
/// # Errors
///
/// Why this server gets no example (a tool missing from the hooks' `PATH`,
/// its instance not known).
pub fn example(
    d: &db::Db,
    taken: &[String],
    env: &ExampleEnv<'_>,
    alone: bool,
) -> Result<Option<Hook>, String> {
    if d.contained || d.kind == db::Kind::Sqlite {
        return Ok(None);
    }
    let missing = |t: &str| format!("{t} isn't in the hooks' PATH ({})", exec::PATH);
    let (base, dump) = match d.kind {
        db::Kind::PostgreSql => {
            if !(env.have)("pg_dumpall") {
                return Err(missing("pg_dumpall"));
            }
            let args = match (
                (env.postmaster_pid)(&d.path).as_deref().and_then(pg_target),
                alone,
            ) {
                (Some((port, dir)), _) => format!(
                    " -p {port}{}",
                    dir.map(|d| format!(" -h {d}")).unwrap_or_default()
                ),
                (None, true) => String::new(),
                (None, false) => {
                    return Err(
                        "more than one PostgreSQL runs here and its port isn't known (no postmaster.pid in its data folder): it needs a hook of its own (pg_dumpall -p PORT)".into(),
                    );
                }
            };
            let pg = format!("pg_dumpall --clean --if-exists{args}");
            let dump = if (env.have)("runuser") {
                format!("runuser -u postgres -- {pg}")
            } else if (env.have)("su") {
                format!("su -s /bin/sh postgres -c '{pg}'")
            } else {
                return Err(missing("runuser (or su)"));
            };
            ("postgresql", dump)
        }
        db::Kind::MySql | db::Kind::MariaDb => {
            if !alone {
                return Err(
                    "more than one MySQL or MariaDB server runs here: each needs a hook of its own, naming its socket (--socket) and its unit".into(),
                );
            }
            let tool = if d.kind == db::Kind::MariaDb && (env.have)("mariadb-dump") {
                "mariadb-dump"
            } else if (env.have)("mysqldump") {
                "mysqldump"
            } else {
                return Err(missing(if d.kind == db::Kind::MariaDb {
                    "mariadb-dump (or mysqldump)"
                } else {
                    "mysqldump"
                }));
            };
            (
                if d.kind == db::Kind::MariaDb {
                    "mariadb"
                } else {
                    "mysql"
                },
                format!(
                    "{tool} --all-databases --single-transaction --routines --events --triggers"
                ),
            )
        }
        db::Kind::Sqlite => return Ok(None),
    };
    let mut name = base.to_string();
    let mut n = 1;
    while taken.contains(&name) {
        n += 1;
        name = format!("{base}-{n}");
    }
    let to = format!(
        "{DUMP_DIR}/{}.sql",
        d.unit.strip_suffix(".service").unwrap_or(&d.unit)
    );
    Ok(Some(Hook {
        name,
        pre: Some(vec![
            "sh".into(),
            "-c".into(),
            format!("umask 077 && mkdir -p {DUMP_DIR} && {dump} > {to}.new && mv -f {to}.new {to}"),
        ]),
        post: None,
        covers: vec![d.unit.clone()],
        timeout_s: crate::config::HOOK_TIMEOUT_DEFAULT,
        on_fail: OnFail::Fail,
    }))
}

/// One example setup offers: the database and its hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub db: db::Db,
    pub hook: Hook,
}

/// Setup's offers (Hooks: "it writes none by itself"): one example for
/// each server of DBS that none of HOOKS covers, one per unit; and why a
/// server gets none (to be said).
pub fn offers(dbs: &[db::Db], hooks: &[Hook], env: &ExampleEnv<'_>) -> (Vec<Offer>, Vec<String>) {
    let mut out: Vec<Offer> = Vec::new();
    let mut notes = Vec::new();
    let mut taken: Vec<String> = hooks.iter().map(|h| h.name.clone()).collect();
    for d in dbs {
        if hooks.iter().any(|h| covered(&h.covers, &d.unit))
            || out.iter().any(|o| o.db.unit == d.unit)
        {
            continue;
        }
        let mut kin: Vec<&str> = dbs
            .iter()
            .filter(|x| !x.contained && family(x.kind) == family(d.kind))
            .map(|x| x.unit.as_str())
            .collect();
        kin.sort_unstable();
        kin.dedup();
        match example(d, &taken, env, kin.len() <= 1) {
            Ok(Some(h)) => {
                taken.push(h.name.clone());
                out.push(Offer {
                    db: d.clone(),
                    hook: h,
                });
            }
            Ok(None) => {}
            Err(why) => notes.push(format!(
                "no example hook for {} ({}): {why}",
                d.unit,
                d.kind.as_str()
            )),
        }
    }
    notes.sort();
    notes.dedup();
    (out, notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn row(p: &str, how: How) -> Capture {
        Capture {
            path: p.into(),
            fstype: "ext4".into(),
            how,
        }
    }

    #[test]
    fn pre_rules() {
        assert_eq!(pre_verdict(&End::Exit(0), OnFail::Fail), PreVerdict::Go);
        assert_eq!(pre_verdict(&End::Exit(1), OnFail::Fail), PreVerdict::Fail);
        assert_eq!(pre_verdict(&End::Exit(1), OnFail::Warn), PreVerdict::Warn);
        assert_eq!(
            pre_verdict(&End::TimedOut(5), OnFail::Warn),
            PreVerdict::Warn
        );
        assert_eq!(
            pre_verdict(&End::TimedOut(5), OnFail::Fail),
            PreVerdict::Fail
        );
        assert_eq!(
            pre_verdict(&End::NotStarted("x".into()), OnFail::Fail),
            PreVerdict::Fail
        );
        assert_eq!(pre_verdict(&End::Signal(9), OnFail::Fail), PreVerdict::Fail);
        assert_eq!(
            pre_verdict(&End::Stopped, OnFail::Warn),
            PreVerdict::Stopped
        );
    }

    #[test]
    fn when_the_posts_run() {
        let none = BTreeSet::new();
        let boot = vec!["/boot/efi".to_string()];
        let all = [row("/", How::Snapshot), row("/srv", How::Quiescent)];
        assert!(posts_after_snapshots(&all, &boot, &none));
        // A boot file system read live: it must come out unchanged.
        let esp = [
            row("/", How::Snapshot),
            row("/boot/efi", How::LiveUnchanged),
        ];
        assert!(posts_after_snapshots(&esp, &boot, &none));
        // A small file system read live isn't one.
        let small = [row("/", How::Snapshot), row("/data", How::LiveUnchanged)];
        assert!(!posts_after_snapshots(&small, &boot, &none));
        let live = [row("/", How::Snapshot), row("/home", How::Live)];
        assert!(!posts_after_snapshots(&live, &boot, &none));
        let mut re = BTreeSet::new();
        re.insert("/srv".to_string());
        assert!(!posts_after_snapshots(&all, &boot, &re));
        assert!(posts_after_snapshots(&[], &boot, &none));
    }

    #[test]
    fn rows_and_what_is_backed_up() {
        let c = [
            row("/", How::Live),
            row("/var", How::Snapshot),
            row("/var/lib/db", How::Live),
        ];
        assert_eq!(row_of(&c, "/var/lib/x").unwrap().path, "/var");
        assert_eq!(row_of(&c, "/var/lib/db/a").unwrap().path, "/var/lib/db");
        assert_eq!(row_of(&c, "/var/lib/dbx").unwrap().path, "/var");
        assert_eq!(row_of(&c, "/etc").unwrap().path, "/");
        assert!(row_of(&[row("/srv", How::Live)], "/etc").is_none());
        let lo = [LeftOut {
            id: crate::config::LeftOutId::Uuid("u".into()),
            path: Some("/srv".into()),
        }];
        assert!(backed_up("/var/lib/db", &c, &[], &lo));
        assert!(!backed_up("/srv/pg", &c, &[], &lo));
        assert!(!backed_up(
            "/var/tmp/big/x",
            &c,
            &["/var/tmp/big".into()],
            &[]
        ));
        assert!(backed_up(
            "/var/tmp/bigger",
            &c,
            &["/var/tmp/big".into()],
            &[]
        ));
    }

    fn pg() -> db::Db {
        db::Db::new(
            db::Kind::PostgreSql,
            "postgresql@16-main.service",
            "/var/lib/postgresql/16/main",
        )
    }

    #[test]
    fn the_database_warning() {
        let live = [row("/", How::Live)];
        let snap = [row("/", How::Snapshot)];
        let w = warnings(&[pg()], &live, &[], &[], &[], &[]);
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("postgresql@16-main.service (PostgreSQL, its data in /var/lib/postgresql/16/main) is on / (ext4), read live"), "{w:?}");
        assert!(w[0].contains("pg_dumpall"));
        // Covered by a hook whose pre passed; crash-consistent on a snapshot.
        assert!(
            warnings(
                &[pg()],
                &live,
                &["postgresql.service".into()],
                &[],
                &[],
                &[]
            )
            .is_empty()
        );
        assert!(warnings(&[pg()], &snap, &[], &[], &[], &[]).is_empty());
        assert!(warnings(&[pg()], &[row("/", How::LiveUnchanged)], &[], &[], &[], &[]).is_empty());
        // Its hook's pre failed (on_fail warn).
        let w = warnings(
            &[pg()],
            &live,
            &[],
            &[("pg".into(), vec!["postgresql".into()])],
            &[],
            &[],
        );
        assert!(
            w[0].contains("hook pg names it, but its pre failed"),
            "{w:?}"
        );
        // Not backed up at all: nothing to warn of.
        assert!(
            warnings(
                &[pg()],
                &live,
                &[],
                &[],
                &["/var/lib/postgresql".into()],
                &[]
            )
            .is_empty()
        );
        let lite = db::Db::new(db::Kind::Sqlite, "gitea.service", "/var/lib/gitea/gitea.db");
        let w = warnings(&[lite], &live, &[], &[], &[], &[]);
        assert!(w[0].starts_with("database: the SQLite database /var/lib/gitea/gitea.db that gitea.service holds open is on /"), "{w:?}");
    }

    #[test]
    fn files_elsewhere_and_containers() {
        // Its WAL on a file system read live, its data snapshotted.
        let mut d = pg();
        d.extra = vec!["/srv/wal/pg_wal".into()];
        let c = [row("/", How::Snapshot), row("/srv", How::Live)];
        let w = warnings(&[d.clone()], &c, &[], &[], &[], &[]);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].contains("its data in /var/lib/postgresql/16/main): its files in /srv/wal/pg_wal are on /srv (ext4), read live"),
            "{w:?}"
        );
        // The WAL's file system excluded, or its data left out: none.
        assert!(warnings(&[d.clone()], &c, &[], &[], &["/srv/wal".into()], &[]).is_empty());
        assert!(warnings(&[d], &c, &[], &[], &["/var/lib/postgresql".into()], &[]).is_empty());
        // In a container: its place unknown, said while anything is live.
        let mut box_ = db::Db::new(db::Kind::MySql, "mysqld", "/var/lib/mysql");
        box_.contained = true;
        let w = warnings(&[box_.clone()], &c, &[], &[], &[], &[]);
        assert!(w[0].contains("mysqld (MySQL) runs in a container"), "{w:?}");
        assert!(w[0].contains("dumps it (in its container)"), "{w:?}");
        assert!(
            warnings(
                &[box_.clone()],
                &[row("/", How::Snapshot)],
                &[],
                &[],
                &[],
                &[]
            )
            .is_empty()
        );
        assert!(warnings(&[box_.clone()], &c, &["mysqld".into()], &[], &[], &[]).is_empty());
        // No example for it.
        let (o, notes) = offers(&[box_], &[], &env_all());
        assert!(o.is_empty() && notes.is_empty());
    }

    fn env_all() -> ExampleEnv<'static> {
        ExampleEnv {
            have: &|_| true,
            postmaster_pid: &|_| None,
        }
    }

    #[test]
    fn setup_s_offers() {
        let maria = db::Db::new(db::Kind::MariaDb, "mariadb.service", "/var/lib/mysql");
        let lite = db::Db::new(db::Kind::Sqlite, "gitea.service", "/var/lib/gitea/gitea.db");
        let (o, notes) = offers(&[pg(), pg(), maria.clone(), lite], &[], &env_all());
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(o.len(), 2);
        let h = &o[0].hook;
        assert_eq!(h.name, "postgresql");
        assert_eq!(h.covers, ["postgresql@16-main.service"]);
        assert_eq!(h.post, None);
        assert_eq!(h.on_fail, OnFail::Fail);
        let cmd = &h.pre.as_ref().unwrap()[2];
        assert_eq!(
            cmd,
            &format!(
                "umask 077 && mkdir -p {DUMP_DIR} && runuser -u postgres -- pg_dumpall --clean --if-exists > {DUMP_DIR}/postgresql@16-main.sql.new && mv -f {DUMP_DIR}/postgresql@16-main.sql.new {DUMP_DIR}/postgresql@16-main.sql"
            )
        );
        assert_eq!(o[1].hook.name, "mariadb");
        assert!(o[1].hook.pre.as_ref().unwrap()[2].contains(" mariadb-dump --all-databases "));
        assert!(o[1].hook.pre.as_ref().unwrap()[2].contains("/mariadb.sql.new"));
        // Read back as config.json reads it.
        let v = h.to_json();
        assert_eq!(&crate::config::hook(&v, "h").unwrap(), h);
        // A hook covers it already; a name taken.
        let mut mine = h.clone();
        mine.covers = vec!["postgresql.service".into()];
        mine.name = "mariadb".into();
        let (o, _) = offers(&[pg(), maria.clone()], &[mine], &env_all());
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].hook.name, "mariadb-2");
        // No runuser (Alpine's busybox): su; no mariadb-dump: mysqldump.
        let some = ExampleEnv {
            have: &|t| !matches!(t, "runuser" | "mariadb-dump"),
            postmaster_pid: &|_| None,
        };
        let (o, _) = offers(&[pg(), maria.clone()], &[], &some);
        assert!(
            o[0].hook.pre.as_ref().unwrap()[2]
                .contains("&& su -s /bin/sh postgres -c 'pg_dumpall --clean --if-exists' > "),
            "{o:?}"
        );
        assert!(o[1].hook.pre.as_ref().unwrap()[2].contains("&& mysqldump --all-databases "));
        // Its dump tool missing: none, said.
        let none = ExampleEnv {
            have: &|t| t != "pg_dumpall",
            postmaster_pid: &|_| None,
        };
        let (o, notes) = offers(&[pg()], &[], &none);
        assert!(o.is_empty());
        assert!(
            notes[0].contains("pg_dumpall isn't in the hooks' PATH"),
            "{notes:?}"
        );
    }

    #[test]
    fn two_servers_of_a_kind() {
        let mut old = pg();
        old.unit = "postgresql@15-main.service".into();
        old.path = "/var/lib/postgresql/15/main".into();
        let pid = |d: &str| {
            Some(if d.contains("/15/") {
                "811\n/var/lib/postgresql/15/main\n1766300000\n5432\n/var/run/postgresql\n*\n"
                    .to_string()
            } else {
                "812\n/var/lib/postgresql/16/main\n1766300000\n5433\n/var/run/postgresql\n*\n"
                    .to_string()
            })
        };
        let env = ExampleEnv {
            have: &|_| true,
            postmaster_pid: &pid,
        };
        let (o, notes) = offers(&[old.clone(), pg()], &[], &env);
        assert!(notes.is_empty(), "{notes:?}");
        let cmds: Vec<&str> = o
            .iter()
            .map(|x| x.hook.pre.as_ref().unwrap()[2].as_str())
            .collect();
        assert!(cmds[0].contains("pg_dumpall --clean --if-exists -p 5432 -h /var/run/postgresql > /var/backups/bko-backup/postgresql@15-main.sql.new"), "{cmds:?}");
        assert!(cmds[1].contains("-p 5433 -h /var/run/postgresql > /var/backups/bko-backup/postgresql@16-main.sql.new"), "{cmds:?}");
        assert_eq!(o[1].hook.name, "postgresql-2");
        // Without postmaster.pid: neither is offered, each said.
        let (o, notes) = offers(&[old, pg()], &[], &env_all());
        assert!(o.is_empty());
        assert_eq!(notes.len(), 2);
        assert!(notes[0].contains("its port isn't known"), "{notes:?}");
        // Two MySQL-family servers: none, said.
        let a = db::Db::new(db::Kind::MySql, "mysqld@a.service", "/srv/a");
        let b = db::Db::new(db::Kind::MariaDb, "mariadb@b.service", "/srv/b");
        let (o, notes) = offers(&[a, b], &[], &env_all());
        assert!(o.is_empty());
        assert!(
            notes[0].contains("naming its socket (--socket)"),
            "{notes:?}"
        );
        // The port and folder read; a folder that isn't plain left out.
        assert_eq!(
            pg_target("1\n/d\n0\n5432\n/tmp\n"),
            Some((5432, Some("/tmp".into())))
        );
        assert_eq!(pg_target("1\n/d\n0\n5432\n/a b'\n"), Some((5432, None)));
        assert_eq!(pg_target("1\n/d\n0\n5432\n"), Some((5432, None)));
        assert_eq!(pg_target("1\n/d\n0\nx\n"), None);
    }

    #[test]
    fn lines() {
        let r = Ran {
            name: "pg".into(),
            stage: Stage::Pre,
            pending: false,
            end: End::Exit(1),
            secs: 3,
            tail: vec!["no space".into()],
        };
        assert_eq!(r.line(), "hook pg pre exited 1 (3 s): no space");
        let r = Ran {
            stage: Stage::Post,
            pending: true,
            end: End::Exit(0),
            ..r
        };
        assert_eq!(
            r.line(),
            "hook pg post (left by a killed run) exited 0 (3 s)"
        );
        assert_eq!(r.to_json().get_str("stage"), Some("post"));
    }
}
