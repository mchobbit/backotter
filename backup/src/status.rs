//! `bko-backup status [--json]` (docs/design/bko-backup.md, "CLI", build
//! step BB7): the last runs' results, the newest checked backup (and the
//! newest complete one when that lacks files), how many
//! `bko-unchecked` snapshots are kept and why, whether the repository is
//! marked damaged, the stick last written against the newest checked
//! backup, and the next timer.  It takes no lock (a run going on is no
//! reason not to tell) and writes nothing: the repository is opened as a
//! dry run opens it (the drive mounted read-only in its own namespace, no
//! cache).  A repository it can't open is said, its code with it, and
//! status still tells the rest: its exit is 0 whenever it could tell, 2
//! when this machine isn't set up.

use crate::api;
use crate::exit::Stop;
use crate::run::{self, Start, decide};
use crate::rustic::{Dumped, Snapshot};
use crate::setup::SetupHost;
use crate::state::{self, State};
use crate::store;
use bko_holt::json::{Obj, Value};
use std::fmt::Write as _;
use std::path::Path;

/// How many of the last runs status lists.
pub const RUNS_SHOWN: usize = 5;

/// One run's result, from its log folder's result.json.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    pub name: String,
    /// None: no result.json, or one that doesn't parse (a run killed
    /// before its end).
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
    runs.iter()
        .rev()
        .take(RUNS_SHOWN)
        .map(|(name, doc)| {
            let v = doc
                .as_ref()
                .and_then(|b| std::str::from_utf8(b).ok())
                .and_then(|t| bko_holt::json::parse(t).ok())
                .filter(|v| v.get_str("format") == Some("bko-backup-run"));
            match v {
                Some(v) => RunResult {
                    name: name.clone(),
                    exit: v.get_u64("exit"),
                    code: v.get_str("code").unwrap_or("").to_string(),
                    text: v.get_str("text").unwrap_or("").to_string(),
                    dry_run: v.get("dry_run") == Some(&Value::Bool(true)),
                    snapshot: v.get_str("snapshot").map(str::to_string),
                    capture_line: v
                        .get_str("capture_line")
                        .filter(|l| !l.is_empty() && !l.starts_with("0 of 0 "))
                        .map(str::to_string),
                },
                None => RunResult {
                    name: name.clone(),
                    exit: None,
                    code: "no_result".into(),
                    text: "no result.json: the run was stopped before its end".into(),
                    dry_run: false,
                    snapshot: None,
                    capture_line: None,
                },
            }
        })
        .collect()
}

/// What the repository says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Backups {
    pub repository: String,
    pub snapshots: usize,
    /// The newest checked snapshot: id, time, its system.json's sequence.
    pub checked: Option<(String, String, Option<u64>)>,
    /// How many files it lacks (`files_missing`).
    pub missing: u64,
    /// The newest checked one that is complete: id, time.
    pub complete: Option<(String, String)>,
    /// The `bko-unchecked` ones kept, newest first: id, time.
    pub unchecked: Vec<(String, String)>,
    pub damaged_tagged: usize,
}

/// Where the repository is, as status shows it.  A local target's
/// repository is opened through the run's own mount of the drive
/// (OPENED, a path under /run/bko-backup that is gone once status
/// ends), so it is shown by the drive's file system UUID and the path
/// on it instead; a REST target as OPENED shows it.
pub fn shown(target: &crate::config::Target, install_id: &str, opened: &str) -> String {
    match target {
        crate::config::Target::Local { uuid } => format!(
            "{}/{}/{install_id}/{} on the backup drive (file system UUID {uuid})",
            store::STORE,
            store::MACHINES,
            store::REPO
        ),
        crate::config::Target::Rest { .. } => opened.to_string(),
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

/// The newest checked snapshot of SNAPS (no label, no `bko-unchecked` or
/// `bko-damaged` tag) that WANTED takes.
fn newest_checked(snaps: &[Snapshot], wanted: fn(&Snapshot) -> bool) -> Option<&Snapshot> {
    snaps
        .iter()
        .filter(|s| s.label.is_empty())
        .filter(|s| !s.has_tag(crate::rustic::UNCHECKED) && !s.has_tag(decide::DAMAGED_TAG))
        .filter(|s| wanted(s))
        .max_by(|a, b| a.utc.cmp(&b.utc).then_with(|| a.id.cmp(&b.id)))
}

/// The newest checked snapshot of SNAPS and the unchecked ones, newest
/// first.
pub fn sort_out(snaps: &[Snapshot]) -> (Option<&Snapshot>, Vec<&Snapshot>, usize) {
    let checked = newest_checked(snaps, |_| true);
    let mut unchecked: Vec<&Snapshot> = snaps
        .iter()
        .filter(|s| s.has_tag(crate::rustic::UNCHECKED))
        .collect();
    unchecked.sort_by(|a, b| b.utc.cmp(&a.utc).then_with(|| b.id.cmp(&a.id)));
    let damaged = snaps
        .iter()
        .filter(|s| s.has_tag(decide::DAMAGED_TAG))
        .count();
    (checked, unchecked, damaged)
}

/// Each stick written, and whether it is behind the newest checked
/// backup's SEQUENCE.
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
    pub runs: Vec<RunResult>,
    pub backups: Result<Backups, Stop>,
    pub damaged_mark: bool,
    pub sticks: Vec<(state::StickWrite, bool)>,
    pub next_run: Option<String>,
    /// The thin LVs read live until setup (state's `lvm-live`).
    pub lvm_live: Vec<state::HeldLv>,
}

/// Whether the damage the state in DIR records stops the runs into the
/// repository `REPOSITORY_ID`, read as a run reads it: an earlier
/// repository's doesn't, a record that can't be read does.
fn damaged(dir: &Path, repository_id: &str) -> bool {
    !matches!(run::owed::damage(dir, repository_id), Ok(None))
}

/// Gathers the status over H.
///
/// # Errors
///
/// Not root (exit 3), not set up or a wrong state (exit 2).
pub fn gather(h: &mut dyn SetupHost) -> Result<Status, Stop> {
    h.start(Start::Status, &mut |_| {})?;
    let paths = h.paths().clone();
    let st = state::load(&paths.state)?;
    let runs = if paths.logs.is_dir() {
        store::Logs::open(&paths.logs)
            .and_then(|l| l.runs())
            .map(|r| run_results(&r))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut machine = None;
    let look = run::Opening::Look;
    let backups =
        run::open_repository(h.host(), &st, look, &mut machine, None, &mut |_| {}).map(|o| {
            let (checked, unchecked, damaged_tagged) = sort_out(&o.snaps);
            let missing = checked.map_or(0, files_missing);
            let checked = checked.map(|s| {
                let seq = match o.r.dump(
                    &s.id,
                    run::SYSTEM_JSON_AT,
                    bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX,
                ) {
                    Ok(Dumped::Bytes(b)) => String::from_utf8(b)
                        .ok()
                        .and_then(|t| bko_holt::json::parse(&t).ok())
                        .as_ref()
                        .and_then(crate::system::sequence_of),
                    _ => None,
                };
                (s.id.clone(), s.time.clone(), seq)
            });
            Backups {
                repository: shown(
                    &st.config.target,
                    st.install_id.as_str(),
                    &o.r.repo().shown(),
                ),
                snapshots: o.snaps.len(),
                checked,
                missing,
                complete: newest_checked(&o.snaps, |s| files_missing(s) == 0)
                    .map(|s| (s.id.clone(), s.time.clone())),
                unchecked: unchecked
                    .iter()
                    .map(|s| (s.id.clone(), s.time.clone()))
                    .collect(),
                damaged_tagged,
            }
        });
    let damaged_mark = damaged(&st.dir, &st.config.repository_id);
    let seq = backups
        .as_ref()
        .ok()
        .and_then(|b| b.checked.as_ref())
        .and_then(|c| c.2);
    Ok(Status {
        install_id: st.install_id.to_string(),
        repository_id: st.config.repository_id.clone(),
        runs,
        backups,
        damaged_mark,
        sticks: sticks_behind(&st, seq),
        next_run: h.next_run(),
        lvm_live: st.lvm_live.clone(),
    })
}

/// S as lines for a person.
#[allow(clippy::too_many_lines, reason = "the text, line by line")]
pub fn human(s: &Status) -> String {
    let mut o = Vec::new();
    o.push(format!(
        "machine {}, repository {}",
        s.install_id, s.repository_id
    ));
    if s.runs.is_empty() {
        o.push("no run yet".into());
    } else {
        o.push("last runs, newest first:".into());
        for r in &s.runs {
            let what = match r.exit {
                Some(0) => "checked".to_string(),
                Some(e) => format!("exit {e}, {}", r.code),
                None => r.code.clone(),
            };
            let mut l = format!(
                "  {}{}: {what}",
                r.name,
                if r.dry_run { " (dry run)" } else { "" }
            );
            if let Some(id) = &r.snapshot {
                let _ = write!(l, ", snapshot {id}");
            }
            if !r.text.is_empty() && r.exit != Some(0) {
                let _ = write!(l, ": {}", r.text.lines().next().unwrap_or(""));
            }
            o.push(l);
            if let Some(c) = &r.capture_line {
                o.push(format!("    {c}"));
            }
        }
    }
    match &s.backups {
        Ok(b) => {
            o.push(format!("{} snapshot(s) in {}", b.snapshots, b.repository));
            match &b.checked {
                Some((id, t, _)) if b.missing > 0 => {
                    o.push(format!(
                        "newest checked backup: {id} ({t}), partial: {} file{} missing",
                        b.missing,
                        if b.missing == 1 { "" } else { "s" }
                    ));
                    o.push(match &b.complete {
                        Some((id, t)) => format!("newest complete backup: {id} ({t})"),
                        None => "no complete backup yet".into(),
                    });
                }
                Some((id, t, _)) => o.push(format!("newest checked backup: {id} ({t})")),
                None => o.push("no checked backup yet".into()),
            }
            if !b.unchecked.is_empty() {
                o.push(format!(
                    "{} bko-unchecked snapshot(s) kept (a read-back failed or didn't finish; bko-rescue offers them last), newest {} ({})",
                    b.unchecked.len(),
                    b.unchecked[0].0,
                    b.unchecked[0].1
                ));
            }
            if b.damaged_tagged > 0 {
                o.push(format!(
                    "{} snapshot(s) tagged bko-damaged by `check --repair` (each can't be restored whole while its blobs are missing, its other files can; a later backup may write them again; the first due prune after a checked backup forgets this tool's of this host still missing blobs, their other files with them; while one missing blobs is kept a prune refuses)",
                    b.damaged_tagged
                ));
            }
        }
        Err(e) => o.push(format!(
            "the repository can't be read now ({}): {}",
            e.code, e.text
        )),
    }
    if s.damaged_mark {
        o.push(
            "the repository is marked damaged: runs stop until `bko-backup check --repair`".into(),
        );
    }
    for l in &s.lvm_live {
        o.push(format!(
            "LVM {} ({}) is read live since run {} stopped at its thin pool {}'s ceiling ({}): `bko-backup setup` again once the pool has room",
            l.lv, l.path, l.run, l.pool, l.why
        ));
    }
    if s.sticks.is_empty() {
        o.push("no stick written yet: a run writes a plugged-in rescue stick after each pass, `bko-backup stick` at any time".into());
    }
    for (w, behind) in &s.sticks {
        o.push(format!(
            "stick {}: written {} (sequence {}){}",
            w.stick_id,
            w.written,
            w.sequence,
            if *behind {
                ", behind the newest checked backup: `bko-backup stick`"
            } else {
                ""
            }
        ));
    }
    o.push(match &s.next_run {
        Some(n) => format!("next run: {n}"),
        None => "next run: not known (no timer or cron file seen: run `bko-backup setup`)".into(),
    });
    o.join("\n") + "\n"
}

/// S as `bko-backup-status`.
#[allow(clippy::too_many_lines, reason = "the JSON, key by key")]
pub fn doc(s: &Status) -> Value {
    let opt = |v: &Option<String>| v.clone().map_or(Value::Null, Value::Str);
    let runs: Vec<Value> = s
        .runs
        .iter()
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
        .set("repository", repo)
        .set("damaged", s.damaged_mark)
        .set("sticks", Value::Arr(sticks))
        .set("lvm_live", Value::Arr(lvm_live))
        .set("next_run", opt(&s.next_run))
        .build()
}

/// `bko-backup status` on this machine.
///
/// # Errors
///
/// As `gather`; off Linux, refused.
pub fn on_this_machine() -> Result<Status, Stop> {
    #[cfg(target_os = "linux")]
    {
        let mut h = run::live::System::default();
        gather(&mut h)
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
                    7 => None,
                    6 => Some(bad.to_vec()),
                    5 => Some(b"not json".to_vec()),
                    _ => Some(ok.to_vec()),
                };
                (format!("2026122{i}T000000Z"), doc)
            })
            .collect();
        let r = run_results(&runs);
        assert_eq!(r.len(), RUNS_SHOWN);
        assert_eq!(r[0].name, "20261227T000000Z");
        assert_eq!((r[0].exit, r[0].code.as_str()), (None, "no_result"));
        assert_eq!((r[1].exit, r[1].dry_run), (Some(4), true));
        assert_eq!(r[2].code, "no_result");
        assert_eq!(r[3].snapshot.as_deref(), Some("abc"));
        assert!(
            r[3].capture_line
                .as_deref()
                .is_some_and(|c| c.starts_with("2 of 3 "))
        );
        assert_eq!(r[1].capture_line, None);
        let s = Status {
            install_id: "i".into(),
            repository_id: "r".into(),
            runs: r,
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
        assert!(h.contains("check --repair"), "{h}");
        assert!(h.contains("no stick written yet"), "{h}");
        assert!(
            h.contains("LVM vg/srv (/srv) is read live since run 20261221-101500"),
            "{h}"
        );
        assert_eq!(
            doc(&s).at(&["lvm_live", "0", "lv"]).and_then(Value::as_str),
            Some("vg/srv")
        );
        let d = doc(&s);
        assert_eq!(d.get_str("format"), Some("bko-backup-status"));
        assert_eq!(d.get("damaged"), Some(&Value::Bool(true)));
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
                runs: Vec::new(),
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
