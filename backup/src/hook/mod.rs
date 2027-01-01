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
use std::collections::BTreeSet;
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
    // autoreviewed: original kept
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
        // What became of recording the group; None: never told of one (the
        // pre didn't start, had no thread to read its output, or its group
        // couldn't be read).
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
/// refuses them before any `pre` runs, as each would run as root.  Each is
/// looked at again right before it starts (exec.rs).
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
    remounted: &BTreeSet<String>,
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

/// Whether a hook among COVERED (units) covers D.
pub fn covered(covered: &[String], d: &db::Db) -> bool {
    covered.iter().any(|c| d.covered_by(c))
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
    for d in dbs.iter().filter(|d| !covered(covered_units, d)) {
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
        .filter(|(_, units)| covered(units, d))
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
/// (its 4th and 5th lines; the folder only when it is a plain path: it goes
/// unquoted into the example's `sh -c`).
pub fn pg_target(text: &str) -> Option<(u16, Option<String>)> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/._-".contains(&b);
    let mut lines = text.lines().skip(3).map(str::trim);
    let port = lines.next()?.parse().ok().filter(|port| *port > 0)?;
    let dir = lines
        .next()
        .filter(|dir| dir.starts_with('/') && dir.bytes().all(plain));
    Some((port, dir.map(str::to_string)))
}

/// Whether a client's default server may be of kind A as well as B (MySQL
/// and MariaDB share theirs).
fn same_family(a: db::Kind, b: db::Kind) -> bool {
    let mysql = |kind| matches!(kind, db::Kind::MySql | db::Kind::MariaDb);
    a == b || (mysql(a) && mysql(b))
}

/// Setup's example hook for D, a server it found (PostgreSQL's
/// `pg_dumpall`, MySQL's and MariaDB's dump), into `DUMP_DIR`, a file named
/// after its unit: written to a new file, then renamed over the last, so a
/// failed dump never leaves a torn one in place.  Its name is one not among
/// TAKEN.  ALONE: no other server of its family runs here.  None: SQLite
/// (one `.backup` per database file, or the service stopped: the person's
/// call), a server in a container.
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
    // autorewritten
    if d.contained {
        return Ok(None);
    }
    let (base, dump) = match d.kind {
        db::Kind::PostgreSql => ("postgresql", postgres_dump(d, env, alone)?),
        db::Kind::MySql => ("mysql", mysql_dump(d, env, alone)?),
        db::Kind::MariaDb => ("mariadb", mysql_dump(d, env, alone)?),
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

/// The shell command that dumps D, a PostgreSQL server, as its user
/// `postgres`: aimed at its own port, as its `postmaster.pid` says; with
/// none known, at the default server, which is D only when it is ALONE.
fn postgres_dump(d: &db::Db, env: &ExampleEnv<'_>, alone: bool) -> Result<String, String> {
    // autorewritten
    if !(env.have)("pg_dumpall") {
        return Err(not_in_path("pg_dumpall"));
    }
    let pid_file = (env.postmaster_pid)(&d.path);
    let target = match pid_file.as_deref().and_then(pg_target) {
        Some((port, Some(dir))) => format!(" -p {port} -h {dir}"),
        Some((port, None)) => format!(" -p {port}"),
        None if alone => String::new(),
        None => {
            return Err("more than one PostgreSQL runs here and its port isn't known (no postmaster.pid in its data folder): it needs a hook of its own (pg_dumpall -p PORT)".into());
        }
    };
    let dump = format!("pg_dumpall --clean --if-exists{target}");
    if (env.have)("runuser") {
        Ok(format!("runuser -u postgres -- {dump}"))
    } else if (env.have)("su") {
        Ok(format!("su -s /bin/sh postgres -c '{dump}'"))
    } else {
        Err(not_in_path("runuser (or su)"))
    }
}

/// The shell command that dumps D, a MySQL or MariaDB server: always the
/// default server, so only when D is ALONE.
fn mysql_dump(d: &db::Db, env: &ExampleEnv<'_>, alone: bool) -> Result<String, String> {
    // autorewritten
    if !alone {
        return Err("more than one MySQL or MariaDB server runs here: each needs a hook of its own, naming its socket (--socket) and its unit".into());
    }
    let mariadb = d.kind == db::Kind::MariaDb;
    let tool = if mariadb && (env.have)("mariadb-dump") {
        "mariadb-dump"
    } else if (env.have)("mysqldump") {
        "mysqldump"
    } else if mariadb {
        return Err(not_in_path("mariadb-dump (or mysqldump)"));
    } else {
        return Err(not_in_path("mysqldump"));
    };
    Ok(format!(
        "{tool} --all-databases --single-transaction --routines --events --triggers"
    ))
}

/// Why there is no example without TOOL.
fn not_in_path(tool: &str) -> String {
    format!("{tool} isn't in the hooks' PATH ({})", exec::PATH)
}

/// One example setup offers: the database and its hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub db: db::Db,
    pub hook: Hook,
}

/// Setup's offers (Hooks: "it writes none by itself"): one example for
/// each server of DBS that none of HOOKS covers, none for a unit that runs
/// more than one database; and why a server gets none (to be said).
pub fn offers(dbs: &[db::Db], hooks: &[Hook], env: &ExampleEnv<'_>) -> (Vec<Offer>, Vec<String>) {
    // autorewritten
    let mut out: Vec<Offer> = Vec::new();
    let mut notes = Vec::new();
    let mut taken: Vec<String> = hooks.iter().map(|h| h.name.clone()).collect();
    for d in dbs {
        let hooked = hooks.iter().any(|h| covered(&h.covers, d));
        if hooked || out.iter().any(|o| o.db.unit == d.unit) {
            continue;
        }
        // A hook names a unit, not which of its databases it saves (an
        // SQLite one counts: the hook would end its warning too).
        let paths: BTreeSet<&str> = dbs
            .iter()
            .filter(|x| x.unit == d.unit)
            .map(|x| x.path.as_str())
            .collect();
        let several = paths.len() > 1 && d.kind != db::Kind::Sqlite && !d.contained;
        let alone = !dbs
            .iter()
            .any(|x| !x.contained && x.unit != d.unit && same_family(x.kind, d.kind));
        let offer = if several {
            Err(format!(
                "it runs more than one database ({}), and a hook that names it counts for all of them: it needs a hook of yours that saves each",
                Vec::from_iter(paths).join(", ")
            ))
        } else {
            example(d, &taken, env, alone)
        };
        match offer {
            Ok(Some(hook)) => {
                taken.push(hook.name.clone());
                out.push(Offer {
                    db: d.clone(),
                    hook,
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
    use super::exec::{End, Group, Stage};
    use super::pending::Entry;
    use super::*;
    use crate::config::{Hook, LeftOut, LeftOutId, OnFail};
    use crate::exit::{Exit, Stop};
    use crate::run::report::Report;
    use crate::rustic::redact::Redactor;
    use crate::system::{Capture, How};
    use bko_holt::testutil::TempDir;
    use std::collections::BTreeSet;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    // ---- how a command ended

    #[test]
    fn a_line_shows_the_output_of_a_failure_only() {
        // autorewritten
        let failed = Ran {
            name: "pg".into(),
            stage: Stage::Pre,
            pending: false,
            end: End::Exit(1),
            secs: 3,
            tail: strings(&["no space", "giving up"]),
        };
        assert_eq!(
            failed.line(),
            "hook pg pre exited 1 (3 s): no space / giving up"
        );
        let silent = Ran {
            tail: Vec::new(),
            ..failed.clone()
        };
        assert_eq!(silent.line(), "hook pg pre exited 1 (3 s)");
        let passed = Ran {
            stage: Stage::Post,
            pending: true,
            end: End::Exit(0),
            ..failed.clone()
        };
        assert_eq!(
            passed.line(),
            "hook pg post (left by a killed run) exited 0 (3 s)"
        );

        let json = |ran: &Ran| {
            ran.to_json()
                .pretty()
                .split_whitespace()
                .collect::<String>()
        };
        assert_eq!(
            json(&failed),
            r#"{"name":"pg","stage":"pre","pending":false,"ok":false,"end":"exited1","seconds":3}"#
        );
        assert_eq!(
            json(&passed),
            r#"{"name":"pg","stage":"post","pending":true,"ok":true,"end":"exited0","seconds":3}"#
        );
    }

    #[test]
    fn what_a_pre_s_end_leads_to() {
        // autorewritten
        use PreVerdict::{Fail, Go, Stopped, Warn};
        // (its end, under on_fail fail, under on_fail warn)
        for (end, fail, warn) in [
            (End::Exit(0), Go, Go),
            (End::Exit(1), Fail, Warn),
            (End::Signal(9), Fail, Warn),
            (End::TimedOut(5), Fail, Warn),
            (End::NotStarted("x".into()), Fail, Warn),
            (End::Stopped, Stopped, Stopped),
        ] {
            assert_eq!(pre_verdict(&end, OnFail::Fail), fail, "{end}");
            assert_eq!(pre_verdict(&end, OnFail::Warn), warn, "{end}");
        }
    }

    // ---- a run's session, its commands none that can be started

    /// A name in no folder of the hooks' `PATH`: its call ends at once.
    const NOWHERE: &str = "bko-no-such-command";

    /// A folder as `/run/backotter` is: open to nobody else.
    fn closed_dir() -> TempDir {
        let dir = TempDir::new("bkob-hooks");
        chmod(dir.path(), 0o700);
        dir
    }

    /// 0755 makes every read and write of the pending file fail.
    fn chmod(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn session(dir: &TempDir, stop: Option<&'static AtomicBool>) -> Session {
        let file = dir.path().join("hooks-pending");
        Session::new(file, "now".into(), stop, Arc::new(Redactor::new()), None)
    }

    fn hook(name: &str, pre: Option<&str>, post: Option<&str>, on_fail: OnFail) -> Hook {
        Hook {
            name: name.into(),
            pre: pre.map(|exe| strings(&[exe])),
            post: post.map(|exe| strings(&[exe])),
            covers: vec![format!("{name}.service")],
            timeout_s: 5,
            on_fail,
        }
    }

    fn owed(name: &str, run: &str) -> Entry {
        Entry {
            name: name.into(),
            post: Some(strings(&[NOWHERE])),
            timeout_s: 5,
            run: run.into(),
            group: None,
        }
    }

    /// The commands REP tells of, in the order they ran.
    fn ran(rep: &Report) -> Vec<(&str, Stage, bool)> {
        rep.hooks
            .iter()
            .map(|r| (r.name.as_str(), r.stage, r.pending))
            .collect()
    }

    fn assert_stop(done: Result<(), Stop>, code: &str, text: &str) {
        let stop = done.unwrap_err();
        assert_eq!((stop.exit, stop.code), (Exit::Failed, code), "{stop:?}");
        assert!(stop.text.contains(text), "{stop:?}");
    }

    #[test]
    fn a_failed_pre_warns_or_ends_the_run() {
        // autorewritten
        let dir = closed_dir();
        let mut s = session(&dir, None);
        let mut rep = Report::default();
        let hooks = [
            hook("bare", None, Some(NOWHERE), OnFail::Fail),
            hook("warns", Some(NOWHERE), None, OnFail::Warn),
            hook("fails", Some(NOWHERE), Some(NOWHERE), OnFail::Fail),
            hook("never", Some(NOWHERE), Some(NOWHERE), OnFail::Fail),
        ];
        assert_stop(
            s.pres(&hooks, &mut rep),
            "hook_failed",
            "nothing saved (its hook says on_fail fail)",
        );
        assert!(s.ran_pre);
        assert_eq!(
            ran(&rep),
            [("warns", Stage::Pre, false), ("fails", Stage::Pre, false)]
        );
        assert_eq!(s.covered, ["bare.service"]);
        assert_eq!(
            s.failed,
            [
                ("warns".to_string(), strings(&["warns.service"])),
                ("fails".to_string(), strings(&["fails.service"])),
            ]
        );
        // Kept for the result: the warning, not what the error says already.
        assert_eq!(rep.said.len(), 1, "{:?}", rep.said);
        assert!(
            rep.said[0].ends_with(
                "; its hook says on_fail warn: the run goes on, warns.service not covered by it"
            ),
            "{:?}",
            rep.said
        );
        // The post of the pre that failed is owed too, on disk as in memory.
        assert_eq!(s.owed, [owed("bare", "now"), owed("fails", "now")]);
        assert_eq!(pending::read(&s.file).unwrap().unwrap(), s.owed);
        assert_eq!(
            format!("{s:?}"),
            format!("Session({}, 2 owed)", s.file.display())
        );
    }

    #[test]
    fn a_warning_names_no_units_when_the_hook_covers_none() {
        // autorewritten
        let dir = closed_dir();
        let mut rep = Report::default();
        let mut h = hook("lock", Some(NOWHERE), None, OnFail::Warn);
        h.covers.clear();
        session(&dir, None).pres(&[h], &mut rep).unwrap();
        assert!(
            rep.said[0].ends_with("on_fail warn: the run goes on"),
            "{:?}",
            rep.said
        );
    }

    #[test]
    fn a_pre_doesn_t_run_when_its_post_can_t_be_recorded() {
        // autorewritten
        let dir = closed_dir();
        let mut s = session(&dir, None);
        let mut rep = Report::default();
        chmod(dir.path(), 0o755);
        let hooks = [hook("pg", Some(NOWHERE), Some(NOWHERE), OnFail::Warn)];
        assert_stop(
            s.pres(&hooks, &mut rep),
            "hooks_pending",
            "so its pre wasn't run: nothing saved",
        );
        assert!(!s.ran_pre && s.owed.is_empty() && s.failed.is_empty() && rep.hooks.is_empty());
    }

    #[test]
    fn the_stop_flag_stops_the_pres_never_the_posts() {
        // autorewritten
        static STOP: AtomicBool = AtomicBool::new(true);
        let dir = closed_dir();
        let mut s = session(&dir, Some(&STOP));
        let mut rep = Report::default();
        s.pres(&[], &mut rep).unwrap();
        let hooks = [hook("pg", Some(NOWHERE), Some(NOWHERE), OnFail::Warn)];
        assert_stop(
            s.pres(&hooks, &mut rep),
            "interrupted",
            "before the hooks were done: nothing saved",
        );
        assert!(!s.ran_pre && s.owed.is_empty() && rep.hooks.is_empty());

        s.owed = vec![owed("pg", "now")];
        s.posts(&mut rep);
        assert!(matches!(rep.hooks[0].end, End::NotStarted(_)), "{rep:?}");
    }

    #[test]
    fn posts_run_last_to_first_whatever_fails() {
        // autorewritten
        let dir = closed_dir();
        let mut s = session(&dir, None);
        let no_post = Entry {
            post: None,
            ..owed("no-post", "now")
        };
        s.owed = vec![owed("a", "now"), no_post, owed("b", "now")];
        pending::write(&s.file, &s.owed).unwrap();
        let mut rep = Report::default();
        s.posts(&mut rep);
        assert_eq!(
            ran(&rep),
            [("b", Stage::Post, false), ("a", Stage::Post, false)]
        );
        assert_eq!(rep.said, [rep.hooks[0].line(), rep.hooks[1].line()]);
        assert!(s.owed.is_empty() && !s.file.exists());

        // The file can't be rewritten: said, and the rest run all the same.
        s.owed = vec![owed("a", "now"), owed("b", "now")];
        chmod(dir.path(), 0o755);
        let mut rep = Report::default();
        s.posts(&mut rep);
        assert_eq!(rep.hooks.len(), 2);
        assert!(s.owed.is_empty());
        assert!(
            rep.said[1].ends_with("the next run runs hook b's post again")
                && rep.said[3].ends_with("the next run runs hook a's post again"),
            "{:?}",
            rep.said
        );
    }

    #[test]
    fn what_a_killed_run_left_runs_first() {
        // autorewritten
        let dir = closed_dir();
        let s = session(&dir, None);
        let mut rep = Report::default();
        s.run_pending(&mut rep).unwrap();
        assert!(rep.said.is_empty() && !s.file.exists());

        // A process group nobody has: nothing to kill, nothing to say.
        let gone = Some(Group {
            pgid: i32::MAX,
            start: 1,
        });
        let only_a_pre = Entry {
            post: None,
            group: gone,
            ..owed("c", "r3")
        };
        let mut a = owed("a", "r1");
        a.group = gone;
        pending::write(&s.file, &[a, owed("b", "r2"), only_a_pre.clone()]).unwrap();
        s.run_pending(&mut rep).unwrap();
        assert_eq!(
            ran(&rep),
            [("b", Stage::Post, true), ("a", Stage::Post, true)]
        );
        assert_eq!(
            rep.said,
            [
                "2 post hook(s) a killed run left (a, of run r1; b, of run r2): run first"
                    .to_string(),
                format!("{} (struck all the same)", rep.hooks[0].line()),
                format!("{} (struck all the same)", rep.hooks[1].line()),
            ]
        );
        assert!(!s.file.exists());

        // No post among them: the file goes, with nothing more to say.
        pending::write(&s.file, &[only_a_pre]).unwrap();
        let mut rep = Report::default();
        s.run_pending(&mut rep).unwrap();
        assert!(rep.said.is_empty() && rep.hooks.is_empty() && !s.file.exists());
    }

    /// A script that is sound as the run starts, and is open to others once
    /// the hook `opens` ran.
    struct Opened {
        script: String,
        /// What it writes when it is started.
        mark: PathBuf,
        opens: Hook,
        why: String,
    }

    fn opened(dir: &TempDir) -> Opened {
        // autorewritten
        let path = dir.path().join("cmd");
        let mark = dir.path().join("mark");
        std::fs::write(&path, format!("#!/bin/sh\n: > {}\n", mark.display())).unwrap();
        chmod(&path, 0o755);
        let script = path.to_str().unwrap().to_string();
        let mut opens = hook("opens", None, None, OnFail::Fail);
        opens.pre = Some(strings(&["chmod", "0777", &script]));
        let why = format!(
            "couldn't be started ({script} is refused, as it would run as root: {script} can be written by others than its owner (mode 0777)) (0 s)"
        );
        Opened {
            script,
            mark,
            opens,
            why,
        }
    }

    #[test]
    fn a_pre_others_can_change_by_now_isnt_started() {
        // autorewritten
        for on_fail in [OnFail::Fail, OnFail::Warn] {
            let dir = closed_dir();
            let o = opened(&dir);
            let hooks = [
                o.opens.clone(),
                hook("late", Some(&o.script), Some(NOWHERE), on_fail),
            ];
            let mut s = session(&dir, None);
            let mut rep = Report::default();
            let done = s.pres(&hooks, &mut rep);
            let told = format!("hook late pre {}", o.why);
            assert_eq!(rep.hooks[1].line(), told);
            if on_fail == OnFail::Fail {
                assert_stop(done, "hook_failed", &format!("{told}: nothing saved"));
            } else {
                done.unwrap();
                assert!(rep.said[0].starts_with(&told), "{:?}", rep.said);
            }
            // As after any pre that couldn't be started.
            assert_eq!(s.owed, [owed("late", "now")]);
            assert_eq!(s.covered, ["opens.service"]);
            assert!(!o.mark.exists());
        }
    }

    /// Said and struck, a killed run's too: it is in no later run's way.
    #[test]
    fn a_post_others_can_change_by_now_isnt_started() {
        // autorewritten
        let dir = closed_dir();
        let mut o = opened(&dir);
        o.opens.post = Some(vec![o.script.clone()]);
        let mut s = session(&dir, None);
        let mut rep = Report::default();
        s.pres(&[o.opens], &mut rep).unwrap();
        let left = s.owed.clone();
        s.posts(&mut rep);
        assert_eq!(rep.said, [format!("hook opens post {}", o.why)]);
        assert!(s.owed.is_empty() && !s.file.exists() && !o.mark.exists());

        pending::write(&s.file, &left).unwrap();
        let mut rep = Report::default();
        s.run_pending(&mut rep).unwrap();
        let told = format!("hook opens post (left by a killed run) {}", o.why);
        assert_eq!(rep.said[1..], [format!("{told} (struck all the same)")]);
        assert!(!s.file.exists() && !o.mark.exists());
    }

    #[test]
    fn a_bad_pending_file_is_never_run() {
        // autorewritten
        let dir = closed_dir();
        let s = session(&dir, None);
        let mut rep = Report::default();
        std::fs::write(&s.file, "junk").unwrap();
        chmod(&s.file, 0o600);
        let way_out = format!(
            ": post hooks a killed run left can't be run from it; run them by hand, remove {}, and run again",
            s.file.display()
        );
        assert_stop(s.run_pending(&mut rep), "hooks_pending", &way_out);
        // Sound, but in a folder others can look into.
        pending::write(&s.file, &[owed("a", "r1")]).unwrap();
        chmod(dir.path(), 0o755);
        assert_stop(s.run_pending(&mut rep), "hooks_pending", &way_out);
        assert!(rep.said.is_empty() && rep.hooks.is_empty() && s.file.exists());
    }

    #[test]
    fn the_filter_knows_the_password_s_first_line() {
        // autorewritten
        let dir = closed_dir();
        let write = |text: &str| {
            let file: PathBuf = dir.path().join(crate::state::PASSWORD);
            std::fs::write(&file, text).unwrap();
            chmod(&file, 0o600);
        };
        assert!(redactor(dir.path()).is_empty());
        write(" otter pup \nraft\n");
        assert_eq!(
            redactor(dir.path()).line("[ otter pup ] raft"),
            "[***] raft"
        );
        // Too long for a password: passed over.
        write(&"x".repeat(4097));
        assert!(redactor(dir.path()).is_empty());
    }

    #[test]
    fn commands_others_could_change_are_refused() {
        // autorewritten
        static STOP: AtomicBool = AtomicBool::new(true);
        let dir = closed_dir();
        let open = dir.path().join("open.sh");
        std::fs::write(&open, "").unwrap();
        chmod(&open, 0o777);
        let open = open.to_str().unwrap();
        let mut empty = hook("empty", None, None, OnFail::Fail);
        empty.pre = Some(Vec::new());
        let hooks = [
            hook("fine", Some(NOWHERE), None, OnFail::Fail),
            empty,
            hook("a", Some(open), Some(open), OnFail::Fail),
            hook("b", None, Some(open), OnFail::Fail),
        ];
        let lines = refused(&hooks);
        let starts = ["a's pre", "a's post", "b's post"].map(|which| {
            format!("hook {which} command {open} is refused, as it would run as root: ")
        });
        assert_eq!(lines.len(), starts.len(), "{lines:?}");
        for (line, start) in lines.iter().zip(&starts) {
            assert!(line.starts_with(start), "{line}");
        }

        // The run ends on the first, before any hook, the stop flag set too.
        let mut s = session(&dir, Some(&STOP));
        let mut rep = Report::default();
        let first = format!("{}: nothing saved", lines[0]);
        assert_stop(s.pres(&hooks, &mut rep), "hook_failed", &first);
        assert!(!s.ran_pre && rep.hooks.is_empty());
    }

    // ---- what is read live, what is backed up

    fn row(path: &str, how: How) -> Capture {
        Capture {
            path: path.into(),
            fstype: "ext4".into(),
            how,
        }
    }

    #[test]
    fn when_the_posts_run() {
        // autorewritten
        let boot = strings(&["/boot/efi"]);
        let none = BTreeSet::new();
        let early = |rows: &[Capture]| posts_after_snapshots(rows, &boot, &none);
        let root = || row("/", How::Snapshot);
        assert!(early(&[]));
        assert!(early(&[root(), row("/srv", How::Quiescent)]));
        // A boot file system read live: it must come out unchanged.
        assert!(early(&[root(), row("/boot/efi", How::LiveUnchanged)]));
        assert!(!early(&[root(), row("/boot/efi", How::Live)]));
        // A small file system read live isn't one.
        assert!(!early(&[root(), row("/data", How::LiveUnchanged)]));
        assert!(!early(&[root(), row("/home", How::Live)]));

        // Found read-write, a mount needs the lock whatever its row says.
        let remounted = BTreeSet::from(["/srv".to_string(), "/boot/efi".to_string()]);
        for found in [
            row("/srv", How::Quiescent),
            row("/boot/efi", How::LiveUnchanged),
        ] {
            assert!(!posts_after_snapshots(&[root(), found], &boot, &remounted));
        }
    }

    #[test]
    fn under_goes_by_components() {
        // autorewritten
        for (path, dir) in [
            ("/a", "/a"),
            ("/a/b", "/a"),
            ("/a/b", "/a//"),
            ("/a", "/a/"),
            ("/a/", "/a"),
            ("/a", "/"),
            ("/a", ""),
            ("a", "/"),
        ] {
            assert!(under(path, dir), "{path} is under {dir}");
        }
        for (path, dir) in [("/ab", "/a"), ("/a", "/a/b"), ("/", "/a"), ("/b/a", "/a")] {
            assert!(!under(path, dir), "{path} isn't under {dir}");
        }
    }

    #[test]
    fn the_deepest_row_holds_a_path() {
        // autorewritten
        let rows = [
            row("/var/lib/db", How::Live),
            row("/", How::Live),
            row("/var", How::Snapshot),
        ];
        for (path, holder) in [
            ("/var/lib/db/a", "/var/lib/db"),
            ("/var/lib/dbx", "/var"),
            ("/var/lib/x", "/var"),
            ("/etc", "/"),
        ] {
            assert_eq!(row_of(&rows, path).unwrap().path, holder, "{path}");
        }
        assert!(row_of(&rows[..1], "/etc").is_none());
        // Two mounts on one folder: the later one is on top.
        let stacked = [row("/srv/", How::Snapshot), row("/srv", How::Live)];
        assert_eq!(row_of(&stacked, "/srv/x"), Some(&stacked[1]));
    }

    #[test]
    fn what_is_backed_up() {
        // autorewritten
        let rows = [row("/srv", How::Live), row("/var", How::Snapshot)];
        let left_out = |path: Option<&str>| {
            [LeftOut {
                id: LeftOutId::Uuid("u".into()),
                path: path.map(str::to_string),
            }]
        };
        assert!(!backed_up("/etc", &rows, &[], &[]));
        let excludes = strings(&["/var/tmp/big"]);
        assert!(!backed_up("/var/tmp/big/x", &rows, &excludes, &[]));
        assert!(backed_up("/var/tmp/bigger", &rows, &excludes, &[]));
        assert!(!backed_up("/srv/pg", &rows, &[], &left_out(Some("/srv"))));
        assert!(backed_up("/var/lib", &rows, &[], &left_out(Some("/srv"))));
        // Setup never leaves out `/`, nor anything by an entry with no path.
        assert!(backed_up("/srv/pg", &rows, &[], &left_out(Some("/"))));
        assert!(backed_up("/srv/pg", &rows, &[], &left_out(None)));
    }

    // ---- the databases' warning

    fn postgres(version: u32) -> db::Db {
        db::Db::new(
            db::Kind::PostgreSql,
            format!("postgresql@{version}-main.service"),
            format!("/var/lib/postgresql/{version}/main"),
        )
    }

    fn mariadb() -> db::Db {
        db::Db::new(db::Kind::MariaDb, "mariadb.service", "/var/lib/mysql")
    }

    fn sqlite() -> db::Db {
        db::Db::new(db::Kind::Sqlite, "gitea.service", "/var/lib/gitea/gitea.db")
    }

    /// The warnings for D, no hook set up and nothing left out.
    fn warnings_for(d: &db::Db, capture: &[Capture]) -> Vec<String> {
        warnings(std::slice::from_ref(d), capture, &[], &[], &[], &[])
    }

    #[test]
    fn a_database_read_live_is_warned_of() {
        // autorewritten
        let live = [row("/", How::Live)];
        assert_eq!(
            warnings_for(&postgres(16), &live),
            [
                "database: postgresql@16-main.service (PostgreSQL, its data in /var/lib/postgresql/16/main) is on / (ext4), read live: its files were copied while it wrote them, so a restore may not start it cleanly; a hook that dumps it (setup offers pg_dumpall) before the backup and names postgresql@16-main.service in its covers ends this warning"
            ]
        );
        let lite = &warnings_for(&sqlite(), &live)[0];
        assert!(lite.starts_with("database: the SQLite database /var/lib/gitea/gitea.db that gitea.service holds open is on / (ext4), read live"), "{lite}");
        assert!(
            lite.contains("copies it (sqlite3's .backup) or stops its service before"),
            "{lite}"
        );
        assert!(warnings_for(&mariadb(), &live)[0].contains("(setup offers mysqldump)"));
        // Crash-consistent on a snapshot, or checked to be unchanged.
        for how in [How::Snapshot, How::LiveUnchanged] {
            assert!(warnings_for(&postgres(16), &[row("/", how)]).is_empty());
        }
        // Sorted, each once.
        let both = [postgres(16), mariadb(), postgres(16)];
        let lines = warnings(&both, &live, &[], &[], &[], &[]);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("mariadb.service"), "{lines:?}");
    }

    #[test]
    fn hooks_and_what_is_left_out_end_the_warning() {
        // autorewritten
        let live = [row("/", How::Live)];
        let of = |covered: &[&str], failed: &[&str], excludes: &[&str]| {
            let failed: Vec<_> = failed
                .iter()
                .map(|name| ((*name).to_string(), strings(&["postgresql"])))
                .collect();
            let (covered, excludes) = (strings(covered), strings(excludes));
            warnings(&[postgres(16)], &live, &covered, &failed, &excludes, &[])
        };
        assert!(of(&["postgresql.service"], &["pg"], &[]).is_empty());
        assert!(of(&[], &[], &["/var/lib/postgresql"]).is_empty());
        assert_eq!(of(&["mariadb.service"], &[], &[]).len(), 1);
        // The hooks that would have covered it, had their pre passed, are named.
        let lines = of(&[], &["pg", "lock"], &[]);
        assert!(
            lines[0].ends_with("; hook pg, lock names it, but its pre failed"),
            "{lines:?}"
        );
        // A failed hook for another unit isn't.
        let other = [("pg".to_string(), strings(&["postgresql"]))];
        let lines = warnings(&[mariadb()], &live, &[], &other, &[], &[]);
        assert!(lines[0].contains("ends this warning"), "{lines:?}");
    }

    #[test]
    fn files_elsewhere_are_looked_at_too() {
        // autorewritten
        let rows = [
            row("/", How::Snapshot),
            row("/fast", How::Snapshot),
            row("/srv", How::Live),
        ];
        // The first place read live, past those that aren't.
        let mut d = postgres(16);
        d.extra = strings(&["/fast/space", "/srv/wal/pg_wal", "/srv/space"]);
        let lines = warnings_for(&d, &rows);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("its data in /var/lib/postgresql/16/main): its files in /srv/wal/pg_wal are on /srv (ext4), read live"), "{lines:?}");
        // One place excluded: the next is named.  All of them, or its data
        // (the rest of its files are no restore): none.
        let without = |dir: &str| {
            let d = std::slice::from_ref(&d);
            warnings(d, &rows, &[], &[], &strings(&[dir]), &[])
        };
        assert!(without("/srv/wal")[0].contains("its files in /srv/space are on /srv"));
        assert!(without("/srv").is_empty());
        assert!(without("/var/lib/postgresql").is_empty());
    }

    #[test]
    fn a_container_s_place_is_unknown() {
        // autorewritten
        let mut d = db::Db::new(db::Kind::MySql, "mysqld", "/var/lib/mysql");
        d.contained = true;
        // Said while anything at all is read live.
        let rows = [row("/", How::Snapshot), row("/srv", How::Live)];
        let lines = warnings_for(&d, &rows);
        assert_eq!(
            lines,
            [
                "database: mysqld (MySQL) runs in a container (another mount namespace): where its files are on this system isn't known, nor whether they are read live; a hook that dumps it (in its container) before the backup and names mysqld in its covers ends this warning"
            ]
        );
        assert!(warnings_for(&d, &rows[..1]).is_empty());
        assert!(warnings_for(&d, &[row("/", How::LiveUnchanged)]).is_empty());
        let covered = strings(&["mysqld"]);
        assert!(warnings(&[d.clone()], &rows, &covered, &[], &[], &[]).is_empty());
        // No example for it, and it doesn't count against its kind.
        let (found, notes) = offers(&[d, mariadb()], &[], &has_all());
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(names(&found), ["mariadb"]);
    }

    // ---- setup's examples

    /// Every tool there, no `postmaster.pid`.
    fn has_all() -> ExampleEnv<'static> {
        ExampleEnv {
            have: &|_| true,
            postmaster_pid: &|_| None,
        }
    }

    fn names(offers: &[Offer]) -> Vec<&str> {
        offers.iter().map(|o| o.hook.name.as_str()).collect()
    }

    /// The shell line of HOOK's `pre`.
    fn script(hook: &Hook) -> &str {
        match hook.pre.as_deref().unwrap() {
            [sh, c, script] if sh == "sh" && c == "-c" => script,
            other => panic!("{other:?}"),
        }
    }

    /// The shell line of the example for D, alone of its kind, with only
    /// TOOLS there; or why there is none.
    fn with_tools(d: &db::Db, tools: &[&str]) -> Result<String, String> {
        let env = ExampleEnv {
            have: &|tool| tools.contains(&tool),
            postmaster_pid: &|_| None,
        };
        example(d, &[], &env, true).map(|hook| script(&hook.unwrap()).to_string())
    }

    #[test]
    fn an_example_s_hook() {
        // autorewritten
        let hook = example(&postgres(16), &[], &has_all(), true)
            .unwrap()
            .unwrap();
        assert_eq!(hook.name, "postgresql");
        assert_eq!(hook.covers, ["postgresql@16-main.service"]);
        assert_eq!(hook.post, None);
        assert_eq!(hook.on_fail, OnFail::Fail);
        assert_eq!(hook.timeout_s, crate::config::HOOK_TIMEOUT_DEFAULT);
        assert_eq!(
            script(&hook),
            "umask 077 && mkdir -p /var/backups/bko-backup && runuser -u postgres -- pg_dumpall --clean --if-exists > /var/backups/bko-backup/postgresql@16-main.sql.new && mv -f /var/backups/bko-backup/postgresql@16-main.sql.new /var/backups/bko-backup/postgresql@16-main.sql"
        );
        // Read back as config.json reads it.
        assert_eq!(crate::config::hook(&hook.to_json(), "h").unwrap(), hook);
        assert_eq!(example(&sqlite(), &[], &has_all(), true), Ok(None));
    }

    #[test]
    fn an_example_s_tools() {
        // autorewritten
        let missing = |tool: &str| Err(format!("{tool} isn't in the hooks' PATH ({})", exec::PATH));
        let pg = postgres(16);
        // No runuser (Alpine's busybox): su.
        let su = with_tools(&pg, &["pg_dumpall", "su"]).unwrap();
        assert!(
            su.contains(
                "&& su -s /bin/sh postgres -c 'pg_dumpall --clean --if-exists' > /var/backups/"
            ),
            "{su}"
        );
        assert_eq!(with_tools(&pg, &["runuser", "su"]), missing("pg_dumpall"));
        assert_eq!(with_tools(&pg, &["pg_dumpall"]), missing("runuser (or su)"));

        let maria = with_tools(&mariadb(), &["mariadb-dump", "mysqldump"]).unwrap();
        assert!(maria.contains("&& mariadb-dump --all-databases --single-transaction --routines --events --triggers > /var/backups/bko-backup/mariadb.sql.new"), "{maria}");
        let older = with_tools(&mariadb(), &["mysqldump"]).unwrap();
        assert!(older.contains("&& mysqldump --all-databases "), "{older}");
        assert_eq!(
            with_tools(&mariadb(), &[]),
            missing("mariadb-dump (or mysqldump)")
        );
        let mysql = db::Db::new(db::Kind::MySql, "mysql.service", "/var/lib/mysql");
        assert_eq!(with_tools(&mysql, &["mariadb-dump"]), missing("mysqldump"));
        // MySQL and MariaDB: two of a kind come before a missing tool.
        // PostgreSQL: a missing pg_dumpall comes first.
        let env = ExampleEnv {
            have: &|_| false,
            postmaster_pid: &|_| None,
        };
        let why = example(&mysql, &[], &env, false).unwrap_err();
        assert!(why.contains("naming its socket (--socket)"), "{why}");
        let why = example(&pg, &[], &env, false).unwrap_err();
        assert!(why.starts_with("pg_dumpall isn't in"), "{why}");
    }

    #[test]
    fn setup_s_offers() {
        // autorewritten
        // One per unit, in the order found, none for SQLite.
        let (found, notes) = offers(
            &[postgres(16), postgres(16), mariadb(), sqlite()],
            &[],
            &has_all(),
        );
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(names(&found), ["postgresql", "mariadb"]);
        assert_eq!(found[0].db, postgres(16));

        // One covered by a hook already, the other's name taken twice.
        let hooks = [
            hook("mariadb", Some(NOWHERE), None, OnFail::Fail),
            hook("mariadb-2", Some(NOWHERE), None, OnFail::Fail),
        ]
        .map(|h| Hook {
            covers: strings(&["postgresql.service"]),
            ..h
        });
        let (found, _) = offers(&[postgres(16), mariadb()], &hooks, &has_all());
        assert_eq!(names(&found), ["mariadb-3"]);

        // Why there is none is said, once for each server.
        let env = ExampleEnv {
            have: &|tool| tool != "pg_dumpall",
            postmaster_pid: &|_| None,
        };
        let (found, notes) = offers(&[postgres(16), postgres(16)], &[], &env);
        assert!(found.is_empty());
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].starts_with("no example hook for postgresql@16-main.service (PostgreSQL): pg_dumpall isn't in the hooks' PATH"), "{notes:?}");
    }

    #[test]
    fn two_servers_of_a_kind() {
        // autorewritten
        // Each PostgreSQL is dumped by its own port.
        let two = [postgres(15), postgres(16)];
        let pid_file = |dir: &str| {
            let port = if dir.contains("/15/") { 5432 } else { 5433 };
            Some(format!(
                "811\n{dir}\n1766300000\n{port}\n/var/run/postgresql\n*\n"
            ))
        };
        let env = ExampleEnv {
            have: &|_| true,
            postmaster_pid: &pid_file,
        };
        let (found, notes) = offers(&two, &[], &env);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(names(&found), ["postgresql", "postgresql-2"]);
        for (offer, dump) in found.iter().zip([
            "pg_dumpall --clean --if-exists -p 5432 -h /var/run/postgresql > /var/backups/bko-backup/postgresql@15-main.sql.new",
            "pg_dumpall --clean --if-exists -p 5433 -h /var/run/postgresql > /var/backups/bko-backup/postgresql@16-main.sql.new",
        ]) {
            assert!(script(&offer.hook).contains(dump), "{offer:?}");
        }
        // Without postmaster.pid: neither is offered, each said.
        let (found, notes) = offers(&two, &[], &has_all());
        assert!(found.is_empty());
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[0].contains("its port isn't known"), "{notes:?}");
        // One that a hook covers still makes two.
        let mut mine = hook("mine", Some(NOWHERE), None, OnFail::Fail);
        mine.covers = strings(&["postgresql@15-main"]);
        assert!(offers(&two, &[mine], &has_all()).0.is_empty());
        // Two under one unit: a hook that names it would count for both.
        let mut second = postgres(16);
        second.path = "/srv/16/pg".into();
        let (found, notes) = offers(&[postgres(16), second], &[], &env);
        assert!(found.is_empty());
        assert_eq!(
            notes,
            [
                "no example hook for postgresql@16-main.service (PostgreSQL): it runs more than one database (/srv/16/pg, /var/lib/postgresql/16/main), and a hook that names it counts for all of them: it needs a hook of yours that saves each"
            ]
        );
        // Its SQLite database counts as well.
        let mut file = sqlite();
        file.unit = postgres(16).unit;
        let (found, notes) = offers(&[postgres(16), file.clone()], &[], &env);
        assert!(found.is_empty());
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains(&file.path), "{notes:?}");

        // MySQL and MariaDB share a default: neither is offered.
        let mysql = db::Db::new(db::Kind::MySql, "mysqld@a.service", "/srv/a");
        let (found, notes) = offers(&[mysql, mariadb()], &[], &has_all());
        assert!(found.is_empty());
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(
            notes[0].contains("naming its socket (--socket)"),
            "{notes:?}"
        );
    }

    /// Two servers of PROGRAM without a unit, as on Devuan, with their data
    /// in `/srv/15` and `/srv/17`.
    fn two_without_a_unit(program: &str) -> Vec<db::Db> {
        let procs = ["/srv/15", "/srv/17"].map(|data| db::Proc {
            comm: program.into(),
            cgroup: "0::/\n".into(),
            cwd: Some(data.into()),
            ..db::Proc::default()
        });
        db::found(&procs)
    }

    #[test]
    fn two_servers_without_a_unit() {
        let live = [row("/", How::Live)];
        let warned =
            |dbs: &[db::Db], covers: &[&str]| warnings(dbs, &live, &strings(covers), &[], &[], &[]);
        let env = ExampleEnv {
            have: &|_| true,
            postmaster_pid: &|data| Some(format!("811\n{data}\n1\n54{}\n/tmp\n", &data[5..])),
        };
        // Each PostgreSQL has its example, dumped by its own port to a file
        // of its own.
        let two = two_without_a_unit("postgres");
        let (found, notes) = offers(&two, &[], &env);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(names(&found), ["postgresql", "postgresql-2"]);
        for (offer, n) in found.iter().zip(["15", "17"]) {
            let name = format!("postgres:srv-{n}");
            assert_eq!(offer.hook.covers, [name.as_str()]);
            let dump = format!(" -p 54{n} -h /tmp > {DUMP_DIR}/{name}.sql.new ");
            assert!(script(&offer.hook).contains(&dump), "{offer:?}");
            let json = offer.hook.to_json();
            assert_eq!(crate::config::hook(&json, "h").unwrap(), offer.hook);
        }
        // One accepted: the other is still warned of, and offered.
        let first = std::slice::from_ref(&found[0].hook);
        let lines = warned(&two, &["postgres:srv-15"]);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("postgres:srv-17 (PostgreSQL, its data in /srv/17)"));
        let (rest, _) = offers(&two, first, &env);
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].db, two[1]);
        // The program's name alone covers neither.
        assert_eq!(warned(&two, &["postgres"]).len(), 2);

        // A server keeps its hook while the other one is stopped.
        let alone = |path| [db::Db::new(db::Kind::PostgreSql, "postgres", path)];
        assert!(warned(&alone("/srv/15"), &["postgres:srv-15"]).is_empty());
        assert!(offers(&alone("/srv/15"), first, &env).0.is_empty());
        assert_eq!(warned(&alone("/srv/17"), &["postgres:srv-15"]).len(), 1);
        assert!(warned(&alone("/srv/17"), &["postgres"]).is_empty());

        // No port known, or MySQL: neither has one, each said.
        let mysql = two_without_a_unit("mysqld");
        for (dbs, why) in [(&two, "its port isn't known"), (&mysql, "--socket")] {
            let (found, notes) = offers(dbs, &[], &has_all());
            assert!(found.is_empty());
            assert_eq!(notes.len(), 2, "{notes:?}");
            assert!(notes.iter().all(|n| n.contains(why)), "{notes:?}");
        }
    }

    #[test]
    fn a_postmaster_pid_s_port_and_folder() {
        // autorewritten
        let target = |end: &str| pg_target(&format!("811\n/data\n1766300000\n{end}"));
        for (end, dir) in [
            ("5432\n/tmp\n", Some("/tmp")),
            (" 5432 \r\n /run/pg_1.a-b \r\n*\n", Some("/run/pg_1.a-b")),
            ("5432\n", None),
            ("5432\n\n", None),
            // A folder that isn't plain would be read by the shell.
            ("5432\n/a b\n", None),
            ("5432\n/a'b\n", None),
            ("5432\n/a$b\n", None),
            ("5432\nrun\n", None),
        ] {
            assert_eq!(
                target(end),
                Some((5432, dir.map(str::to_string))),
                "{end:?}"
            );
        }
        for end in ["", "\n/tmp\n", "x\n", "0\n/tmp\n", "65536\n/tmp\n"] {
            assert_eq!(target(end), None, "{end:?}");
        }
    }
}
