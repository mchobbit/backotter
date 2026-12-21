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
use exec::{Cmd, End, Stage};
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
    /// `hook pg pre exited 1 (3 s): LAST LINES`.
    pub fn line(&self) -> String {
        let tail = if self.end.ok() || self.tail.is_empty() {
            String::new()
        } else {
            format!(": {}", self.tail.join(" / "))
        };
        format!(
            "hook {} {}{} {} ({} s){tail}",
            self.name,
            self.stage.as_str(),
            if self.pending {
                " (left by a killed run)"
            } else {
                ""
            },
            self.end,
            self.secs
        )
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
/// still owed (in the order their `pre`s started), and what the `pre`s
/// covered.
pub struct Session {
    pub file: PathBuf,
    pub stamp: String,
    stop: Option<&'static AtomicBool>,
    redactor: Arc<Redactor>,
    log: Option<std::fs::File>,
    pub owed: Vec<Entry>,
    /// The units of the hooks whose `pre` passed (or that have none).
    pub covered: Vec<String>,
    /// The hooks whose `pre` failed, with their `covers`.
    pub failed: Vec<(String, Vec<String>)>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Session({}, {} owed)",
            self.file.display(),
            self.owed.len()
        )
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
        Session {
            file,
            stamp,
            stop,
            redactor,
            log,
            owed: Vec::new(),
            covered: Vec::new(),
            failed: Vec::new(),
        }
    }

    fn call(
        &self,
        name: &str,
        stage: Stage,
        argv: &[String],
        timeout_s: u64,
        stamp: &str,
    ) -> exec::Outcome {
        exec::run(&Cmd {
            name,
            stage,
            argv,
            timeout_s,
            stamp,
            stop: if stage == Stage::Pre { self.stop } else { None },
            log: self.log.as_ref(),
            redactor: &self.redactor,
        })
    }

    /// Run step 1, first of all: the `post`s a killed run left, in reverse
    /// order, each struck from the file as it ends (one that fails is said
    /// and struck all the same: it would fail every run after).
    ///
    /// # Errors
    ///
    /// The file isn't the run's own, doesn't parse, or can't be rewritten:
    /// exit 1, nothing run past that point.
    pub fn run_pending(&self, rep: &mut Report) -> Result<(), Stop> {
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
        if left.is_empty() {
            pending::write(&self.file, &left).map_err(bad)?;
            return Ok(());
        }
        rep.note(format!(
            "{} post hook(s) a killed run left ({}): run first",
            left.len(),
            left.iter()
                .map(|e| format!("{}, of run {}", e.name, e.run))
                .collect::<Vec<_>>()
                .join("; ")
        ));
        while let Some(e) = left.pop() {
            let o = self.call(&e.name, Stage::Post, &e.post, e.timeout_s, &e.run);
            let r = Ran {
                name: e.name.clone(),
                stage: Stage::Post,
                pending: true,
                end: o.end,
                secs: o.secs,
                tail: o.tail,
            };
            if r.end.ok() {
                rep.say(&r.line());
            } else {
                rep.note(format!("{} (struck all the same)", r.line()));
            }
            rep.hooks.push(r);
            pending::write(&self.file, &left).map_err(bad)?;
        }
        Ok(())
    }

    /// Run step 5: HOOKS' `pre`s in order, each `post` recorded first.
    ///
    /// # Errors
    ///
    /// Exit 1: a `pre` failed whose hook says `on_fail: fail` (`hook_failed`),
    /// the stop flag (`interrupted`), or a `post` couldn't be recorded
    /// (`hooks_pending`, that `pre` not started).  The `post`s owed then run
    /// on the way out (`posts`).
    pub fn pres(&mut self, hooks: &[Hook], rep: &mut Report) -> Result<(), Stop> {
        for h in hooks {
            if self
                .stop
                .is_some_and(|s| s.load(std::sync::atomic::Ordering::SeqCst))
            {
                return Err(Stop::new(
                    Exit::Failed,
                    "interrupted",
                    "stopped by a signal before the hooks were done: nothing saved",
                ));
            }
            if let Some(post) = &h.post {
                self.owed.push(Entry {
                    name: h.name.clone(),
                    post: post.clone(),
                    timeout_s: h.timeout_s,
                    run: self.stamp.clone(),
                });
                if let Err(e) = pending::write(&self.file, &self.owed) {
                    self.owed.pop();
                    return Err(Stop::new(
                        Exit::Failed,
                        "hooks_pending",
                        format!(
                            "hook {}'s post couldn't be recorded ({e}), so its pre wasn't run: nothing saved",
                            h.name
                        ),
                    ));
                }
            }
            let Some(pre) = &h.pre else {
                rep.say(&format!(
                    "hook {} has no pre: its post runs after the snapshots",
                    h.name
                ));
                self.covered.extend(h.covers.iter().cloned());
                continue;
            };
            let o = self.call(&h.name, Stage::Pre, pre, h.timeout_s, &self.stamp);
            let r = Ran {
                name: h.name.clone(),
                stage: Stage::Pre,
                pending: false,
                end: o.end,
                secs: o.secs,
                tail: o.tail,
            };
            let line = r.line();
            let end = r.end.clone();
            rep.hooks.push(r);
            if end.ok() {
                rep.say(&line);
                self.covered.extend(h.covers.iter().cloned());
                continue;
            }
            self.failed.push((h.name.clone(), h.covers.clone()));
            match pre_verdict(&end, h.on_fail) {
                PreVerdict::Go => {}
                PreVerdict::Warn => rep.note(format!(
                    "{line}; its hook says on_fail warn: the run goes on{}",
                    if h.covers.is_empty() {
                        String::new()
                    } else {
                        format!(", {} not covered by it", h.covers.join(", "))
                    }
                )),
                PreVerdict::Stopped => {
                    rep.say(&line);
                    return Err(Stop::new(
                        Exit::Failed,
                        "interrupted",
                        format!(
                            "stopped by a signal during hook {}'s pre: nothing saved",
                            h.name
                        ),
                    ));
                }
                PreVerdict::Fail => {
                    rep.say(&line);
                    return Err(Stop::new(
                        Exit::Failed,
                        "hook_failed",
                        format!("{line}: nothing saved (its hook says on_fail fail)"),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Run step 7, and every way out: the `post`s owed, in reverse order,
    /// each struck from the file once it ended; none stopped by the stop
    /// flag (only by its timeout).  A failure is said; the run goes on.
    pub fn posts(&mut self, rep: &mut Report) {
        while let Some(e) = self.owed.pop() {
            let o = self.call(&e.name, Stage::Post, &e.post, e.timeout_s, &e.run);
            let r = Ran {
                name: e.name.clone(),
                stage: Stage::Post,
                pending: false,
                end: o.end,
                secs: o.secs,
                tail: o.tail,
            };
            if r.end.ok() {
                rep.say(&r.line());
            } else {
                rep.note(r.line());
            }
            rep.hooks.push(r);
            if let Err(why) = pending::write(&self.file, &self.owed) {
                rep.note(format!(
                    "{} couldn't be rewritten ({why}): the next run runs hook {}'s post again",
                    self.file.display(),
                    e.name
                ));
            }
        }
    }
}

/// What a `pre` that didn't pass leads to.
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
        (e, _) if e.ok() => PreVerdict::Go,
        (End::Stopped, _) => PreVerdict::Stopped,
        (_, OnFail::Warn) => PreVerdict::Warn,
        (_, OnFail::Fail) => PreVerdict::Fail,
    }
}

/// Run step 7's rule: the `post`s run right after the snapshots (`true`)
/// when every row of CAPTURE (the plan's, as step 6 made it: a boot file
/// system read live still `live-unchanged`) is `snapshot` or `quiescent`
/// and none of the system's read-only mounts was found read-write
/// (REMOUNTED), but for the boot file systems read live (BOOT): those must
/// come out unchanged at step 10 or the run fails, so no lock is needed
/// for them.  Otherwise after the backup, so a lock holds while live file
/// systems are read.
pub fn posts_after_snapshots(
    capture: &[Capture],
    boot: &[String],
    remounted: &std::collections::BTreeSet<String>,
) -> bool {
    capture.iter().all(|c| {
        !remounted.contains(&c.path)
            && match c.how {
                How::Snapshot | How::Quiescent => true,
                How::LiveUnchanged => boot.contains(&c.path),
                How::Live => false,
            }
    })
}

/// Whether PATH is at or under folder DIR, component by component.
fn under(path: &str, dir: &str) -> bool {
    let d = dir.trim_end_matches('/');
    d.is_empty() || path == d || path.strip_prefix(d).is_some_and(|r| r.starts_with('/'))
}

/// CAPTURE's row for PATH: the deepest whose path holds it.
pub fn row_of<'a>(capture: &'a [Capture], path: &str) -> Option<&'a Capture> {
    capture
        .iter()
        .filter(|c| under(path, &c.path))
        .max_by_key(|c| c.path.trim_end_matches('/').len())
}

/// Whether PATH is backed up at all: in a row of CAPTURE, not under an
/// exclude (its contents left out) or a file system setup left out.
pub fn backed_up(
    path: &str,
    capture: &[Capture],
    excludes: &[String],
    left_out: &[LeftOut],
) -> bool {
    row_of(capture, path).is_some()
        && !excludes.iter().any(|e| under(path, e))
        && !left_out
            .iter()
            .filter_map(|l| l.path.as_deref())
            .any(|p| p != "/" && under(path, p))
}

/// Whether a hook among COVERED (units) covers UNIT.
pub fn covered(covered: &[String], unit: &str) -> bool {
    covered.iter().any(|c| db::covers(c, unit))
}

/// The databases' warning (Consistency model, Databases): each of DBS
/// whose data is backed up from a file system CAPTURE has `live` (read
/// live, not unchanged) and that no unit of COVERED covers; FAILED names
/// the hooks whose `pre` failed (their units not covered by them).
pub fn warnings(
    dbs: &[db::Db],
    capture: &[Capture],
    covered_units: &[String],
    failed: &[(String, Vec<String>)],
    excludes: &[String],
    left_out: &[LeftOut],
) -> Vec<String> {
    let mut out = Vec::new();
    for d in dbs {
        if !backed_up(&d.path, capture, excludes, left_out) {
            continue;
        }
        let Some(row) = row_of(capture, &d.path) else {
            continue;
        };
        if row.how != How::Live || covered(covered_units, &d.unit) {
            continue;
        }
        let what = match d.kind {
            db::Kind::Sqlite => {
                format!("the SQLite database {} that {} holds open", d.path, d.unit)
            }
            k => format!("{} ({}, its data in {})", d.unit, k.as_str(), d.path),
        };
        let hooked: Vec<&str> = failed
            .iter()
            .filter(|(_, c)| covered(c, &d.unit))
            .map(|(n, _)| n.as_str())
            .collect();
        let why = if hooked.is_empty() {
            format!(
                "a hook that {} before the backup and names {} in its covers ends this warning",
                match d.kind {
                    db::Kind::PostgreSql => "dumps it (setup offers pg_dumpall)",
                    db::Kind::MySql | db::Kind::MariaDb => "dumps it (setup offers mysqldump)",
                    db::Kind::Sqlite => "copies it (sqlite3's .backup) or stops its service",
                },
                d.unit
            )
        } else {
            format!("hook {} names it, but its pre failed", hooked.join(", "))
        };
        out.push(format!(
            "database: {what} is on {} ({}), read live: its files were copied while it wrote them, so a restore may not start it cleanly; {why}",
            row.path, row.fstype
        ));
    }
    out.sort();
    out.dedup();
    out
}

/// Setup's example hook for a database it found (PostgreSQL's
/// `pg_dumpall`, MySQL's and MariaDB's dump), into `DUMP_DIR`: written to a
/// new file, then renamed over the last, so a failed dump never leaves a
/// torn one in place.  None for SQLite (one `.backup` per database file,
/// or the service stopped: the person's call).
pub fn example(d: &db::Db, taken: &[String]) -> Option<Hook> {
    let (base, file, dump) = match d.kind {
        db::Kind::PostgreSql => (
            "postgresql",
            "postgresql.sql",
            "runuser -u postgres -- pg_dumpall --clean --if-exists",
        ),
        db::Kind::MySql => (
            "mysql",
            "mysql.sql",
            "mysqldump --all-databases --single-transaction --routines --events --triggers",
        ),
        db::Kind::MariaDb => (
            "mariadb",
            "mariadb.sql",
            "mariadb-dump --all-databases --single-transaction --routines --events --triggers",
        ),
        db::Kind::Sqlite => return None,
    };
    let mut name = base.to_string();
    let mut n = 1;
    while taken.contains(&name) {
        n += 1;
        name = format!("{base}-{n}");
    }
    let to = format!("{DUMP_DIR}/{file}");
    Some(Hook {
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
    })
}

/// One example setup offers: the database and its hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub db: db::Db,
    pub hook: Hook,
}

/// Setup's offers (Hooks: "it writes none by itself"): one example for
/// each server of DBS that none of HOOKS covers, one per unit.
pub fn offers(dbs: &[db::Db], hooks: &[Hook]) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
    let mut taken: Vec<String> = hooks.iter().map(|h| h.name.clone()).collect();
    for d in dbs {
        if hooks.iter().any(|h| covered(&h.covers, &d.unit))
            || out.iter().any(|o| o.db.unit == d.unit)
        {
            continue;
        }
        if let Some(h) = example(d, &taken) {
            taken.push(h.name.clone());
            out.push(Offer {
                db: d.clone(),
                hook: h,
            });
        }
    }
    out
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
        db::Db {
            kind: db::Kind::PostgreSql,
            unit: "postgresql@16-main.service".into(),
            path: "/var/lib/postgresql/16/main".into(),
        }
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
        let lite = db::Db {
            kind: db::Kind::Sqlite,
            unit: "gitea.service".into(),
            path: "/var/lib/gitea/gitea.db".into(),
        };
        let w = warnings(&[lite], &live, &[], &[], &[], &[]);
        assert!(w[0].starts_with("database: the SQLite database /var/lib/gitea/gitea.db that gitea.service holds open is on /"), "{w:?}");
    }

    #[test]
    fn setup_s_offers() {
        let maria = db::Db {
            kind: db::Kind::MariaDb,
            unit: "mariadb.service".into(),
            path: "/var/lib/mysql".into(),
        };
        let lite = db::Db {
            kind: db::Kind::Sqlite,
            unit: "gitea.service".into(),
            path: "/var/lib/gitea/gitea.db".into(),
        };
        let o = offers(&[pg(), pg(), maria.clone(), lite], &[]);
        assert_eq!(o.len(), 2);
        let h = &o[0].hook;
        assert_eq!(h.name, "postgresql");
        assert_eq!(h.covers, ["postgresql@16-main.service"]);
        assert_eq!(h.post, None);
        assert_eq!(h.on_fail, OnFail::Fail);
        let cmd = &h.pre.as_ref().unwrap()[2];
        assert!(
            cmd.contains("pg_dumpall") && cmd.contains(&format!("{DUMP_DIR}/postgresql.sql.new"))
        );
        assert!(cmd.starts_with("umask 077 && "));
        assert_eq!(o[1].hook.name, "mariadb");
        // Read back as config.json reads it.
        let v = h.to_json();
        assert_eq!(&crate::config::hook(&v, "h").unwrap(), h);
        // A hook covers it already; a name taken.
        let mut mine = h.clone();
        mine.covers = vec!["postgresql.service".into()];
        mine.name = "mariadb".into();
        let o = offers(&[pg(), maria], &[mine]);
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].hook.name, "mariadb-2");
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
