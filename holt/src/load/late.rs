//! The steps that make a btrfs's snapshots, once the live system is restored: its own
//! in the restore stage, the others after boot, in the snapshots stage
//! (docs/design/btrfs-snapshots.md, "When a snapshot fails").  One that fails doesn't
//! end the stage: the others are made, then what is there of it is put aside or
//! deleted.  The run names each such snapshot as it fails and again at its
//! end, and ends with exit status 7 (`EXIT_SNAPSHOTS`).  Where the snapshot is a
//! part of the live system (`Late::is_live`), or the step has no such mark
//! (`Cmd::late`), its failure ends the stage, as any other's.  Not so where the
//! backup hasn't got the snapshot: that is said, and a live one is left empty (only
//! if that fails does the stage end).  Nor where its ID isn't the one that a line of
//! fstab goes by (`Kind::Id`).
//!
//! One that finds no room is deleted at once: the system needs some, and what is there of
//! a snapshot that lacks files is of no use.  Then the next is tried, which may be
//! smaller.  The live system's are made before all others, so none of those takes their
//! room.
//!
//! Until all are made, nothing else that takes an ID is: no copy of what failed,
//! no empty subvolume in its place (`Run::owed`).  It would take the ID of the next
//! one, which a line of fstab may go by.

use super::commands::Cmd;
use super::shared::timeshift_name;
use super::snapshots::rest::{LACKS, OWN, STAYS};
use super::snapshots::{HIDDEN, Left};
use super::state::State as List;
use super::toprow;
use crate::json::{Obj, Value};
use std::collections::{BTreeMap, BTreeSet};

/// What a step does for its snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// None of the btrfs's snapshots can be made without it; with no btrfs named, none of
    /// any.
    Opens,
    /// It makes the snapshot, fills it, or puts it in its place.
    Makes,
    ReadOnly,
    Quota,
    Mounts,
    /// It looks whether the snapshot has the ID that a line of fstab goes by.
    Id,
    /// It restores the files beside a snapshot of the live system's, which starts without
    /// them.  The snapshots stage does it again.
    Beside,
    /// It restores all of `Late::rest`, in one run.
    Rest,
    #[default]
    Other,
}

/// What a step after the live system's restore is for: a snapshot of the btrfs with
/// the UUID `fs`, or all of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Late {
    pub fs: String,
    /// The snapshot's path from the top level; None: the step is for all of
    /// them.
    pub name: Option<String>,
    /// Its ID on the source, and the one it gets here.
    pub ids: (u64, u64),
    /// A line of fstab goes by its ID.
    pub is_by_id: bool,
    /// The format stage made it, and it is filled in its place.
    pub in_place: bool,
    /// Its place in the restored tree, as in the backup, for a step that puts
    /// its files there.
    pub at: Option<String>,
    /// The files beside it that go when it fails, by their places in the backup.
    pub beside: Vec<String>,
    /// Where the restored tree shows what is kept of it when it fails, if it does.
    pub kept_at: Option<String>,
    /// The restored system mounts it there.
    pub mounted: bool,
    /// It is a part of the live system.
    pub is_live: bool,
    /// The subvolume, this one or one nested in it, that a line of fstab without
    /// `nofail` or `noauto` mounts, and that line's place.
    pub line: Option<(String, String)>,
    pub kind: Kind,
    /// It is no snapshot, but of what no mount of the btrfs showed when the backup was made
    /// (load/snapshots/rest.rs): a subvolume, or as `TOP` the top level's own files.
    pub is_rest: bool,
    /// What a step of `Kind::Rest` restores.
    pub rest: Vec<Late>,
    /// Run when it failed (`Kind::Makes`), once all are made: puts what is there of
    /// the snapshot aside, or deletes it where `STATE` is set (load/snapshots.rs).
    /// With `DROP`, run at once: it only gives the room back.
    pub undo: Option<Box<Cmd>>,
}

/// The name of the top level's own files, as of a subvolume there.
pub const TOP: &str = "/";

/// What a person is told of the subvolume NAME.
pub fn label(name: &str) -> &str {
    if name == TOP { OWN } else { name }
}

impl Late {
    /// Whether LIST, the one on its btrfs, says that it is there and whole.
    pub fn is_whole(&self, list: &List) -> bool {
        match self.name.as_deref() {
            Some(TOP) => list.top,
            name => list.whole.values().any(|p| Some(p.as_str()) == name),
        }
    }

    /// The step without what LIST has as restored: what is left failed.
    pub fn without_restored(&self, list: &List) -> Self {
        let mut out = self.clone();
        // (If all of it is there, something else went wrong, and nobody knows with which.)
        if !self.rest.iter().all(|l| l.is_whole(list)) {
            out.rest.retain(|l| !l.is_whole(list));
        }
        out
    }

    /// Whether the stage goes on where the step ends with the exit status STATUS.
    pub fn may_fail(&self, status: Option<i32>) -> bool {
        let is_absent = self.kind == Kind::Makes && status == Some(EXIT_NOT_THERE);
        // DECISION(failed-snapshot-goes-on): a btrfs snapshot that isn't part of the live system
        // and fails doesn't stop the restore, which ends with 7. Alternative: stop.
        // User, 2026-12-25.
        !self.is_live || is_absent || matches!(self.kind, Kind::Id | Kind::Beside)
    }

    /// Whether the step makes the snapshot NAME of the btrfs FS.
    fn is_of(&self, fs: &str, name: &str) -> bool {
        self.kind == Kind::Makes && self.fs == fs && self.name.as_deref() == Some(name)
    }

    /// Whether the step, which ended with the exit status STATUS and said WHY, found
    /// no room for its snapshot.
    pub fn is_full(&self, why: &str, status: Option<i32>) -> bool {
        let writes = matches!(self.kind, Kind::Makes | Kind::Rest);
        writes && (status == Some(EXIT_LOW) || no_space(why).is_some())
    }

    /// What the live system lacks where the step's failure ends the stage; None: the
    /// step isn't for a snapshot that is a part of it.
    pub fn lacks(&self) -> Option<String> {
        // autorewritten
        let name = self.name.as_ref().filter(|_| self.is_live)?;
        let how = if self.kind == Kind::Makes {
            "couldn't be restored"
        } else {
            "isn't as it was"
        };
        let line = match &self.line {
            Some((sub, at)) => {
                let what = if sub == name { "it" } else { sub };
                format!(", as fstab mounts {what} at {at} without nofail or noauto")
            }
            None => String::new(),
        };
        Some(format!(
            "the btrfs snapshot {name} {how}, and is a part of the live system{line}"
        ))
    }
}

/// The variable that tells the undoing how things stand: one of the values below.
pub const STATE: &str = "BKO_HOLT_SNAPSHOT";
/// There is no room.
pub const NO_ROOM: &str = "no-room";
/// The backup hasn't got the snapshot.
pub const NOT_THERE: &str = "not-there";
/// Only the snapshot's room is wanted now, if it isn't whole.
pub const DROP: &str = "drop";

/// The exit status of a step that was stopped while it filled its snapshot: only what
/// stays free for the system is left.
pub const EXIT_LOW: i32 = 29;
/// Of a step that found that the backup hasn't got the snapshot.
pub const EXIT_NOT_THERE: i32 = 44;

/// A snapshot that a run didn't make, or didn't finish; without a name, something of all of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Failed {
    /// Of the step that failed.
    pub late: Late,
    /// The value of `STATE` for the undoing.
    state: Option<&'static str>,
    /// The undoing is still to come.
    is_owed: bool,
    /// Not begun, for want of the btrfs's top level.
    pub skipped: bool,
    /// The backup hasn't got it: no failure, if what was made of it is gone.
    pub is_absent: bool,
    /// The step left out just this one of the rest, and said why.
    is_left_out: bool,
    pub cause: String,
    /// What is there of it, as the undoing left it.
    pub left: Option<Left>,
    /// Why the undoing failed.
    pub stays: Option<String>,
}

impl Failed {
    /// On one line, for the end of the run.
    pub fn text(&self) -> String {
        // autorewritten
        let Self { late, cause, .. } = self;
        let Some(name) = &late.name else {
            return format!("the btrfs {}, after its snapshots: {cause}", late.fs);
        };
        let but = |lacks: &str| format!("{name}: restored, but {lacks}: {cause}");
        match late.kind {
            Kind::Id => format!("{name}: {cause}"),
            Kind::ReadOnly => but("it isn't read-only"),
            Kind::Quota => but("its quota isn't as it was"),
            Kind::Beside if timeshift_name(name).is_some() => {
                but("not info.json beside it, and Timeshift deletes a snapshot that lacks that")
            }
            Kind::Beside => but("not all files beside it, by which snapper lists it"),
            Kind::Mounts => {
                let place = late.at.as_deref().unwrap_or_default();
                but(&format!("it isn't mounted at {place}"))
            }
            Kind::Rest => self.rest_text(label(name)),
            Kind::Opens | Kind::Makes | Kind::Other => {
                let how = if self.is_absent {
                    "the backup hasn't got it".to_string()
                } else if self.skipped {
                    format!("skipped, {cause}")
                } else {
                    format!("failed: {cause}")
                };
                let mut all = vec![format!("{name}: {how}")];
                all.extend(self.what_is_left());
                all.join("; ")
            }
        }
    }

    /// The same for NAME, one of the rest.
    fn rest_text(&self, name: &str) -> String {
        let (cause, at) = (&self.cause, self.late.at.as_deref().unwrap_or_default());
        if self.is_left_out {
            format!("{name}{LACKS}{cause}")
        } else if self.skipped {
            format!("{name}: skipped, {cause}; the backup has its files at {at}")
        } else {
            format!(
                "{name}: failed: {cause}; what is there of it stays, but may not be complete; the backup has its files at {at}"
            )
        }
    }

    /// What the undoing left, or couldn't do, a sentence for each.
    fn what_is_left(&self) -> Vec<String> {
        // autorewritten
        let mut out = Vec::new();
        if let Some(why) = &self.stays {
            out.push(format!(
                "what was made of it may still be there, and is NOT complete ({why})"
            ));
        }
        let Some(left) = &self.left else { return out };
        if let Some(kept) = &left.kept {
            out.push(if left.is_whole {
                format!("it is complete, but could only be left as {kept}")
            } else {
                format!("what could be restored is in {kept}")
            });
        }
        if left.is_old {
            out.push(
                "what an earlier restore left there is still in its place, and may not be complete"
                    .into(),
            );
        }
        if left.is_empty {
            out.push(match &self.late.at {
                Some(place) if self.late.mounted => format!("{place} is empty"),
                _ => "an empty subvolume is in its place".into(),
            });
        }
        if let Some(first) = left.gone.first() {
            let gone = self.gone().join(", ");
            let how = if left.is_hidden {
                format!("renamed ({HIDDEN}...)")
            } else {
                "deleted".into()
            };
            let tool = if first == "info.json" {
                "Timeshift"
            } else {
                "snapper"
            };
            out.push(format!(
                "{how} beside it, so that {tool} doesn't list it: {gone}"
            ));
        }
        if left.is_listed {
            out.push("Timeshift still lists that snapshot, for its other subvolume".into());
        }
        if !left.held.is_empty() {
            out.push(format!(
                "{} is there, but stays read-only until a later try makes this one too, so that Timeshift can't delete it (each time that Timeshift runs, it reports that)",
                left.held.join(", ")
            ));
        }
        out.extend_from_slice(&left.wrong);
        out
    }

    /// The files beside it that were deleted or renamed: by their places in the backup, where
    /// `Late::beside` has them and a mount showed them, or else by their names.
    fn gone(&self) -> Vec<String> {
        let place = |name: &String| {
            let mut beside = self.late.beside.iter();
            let its = beside.find(|b| b.rsplit('/').next() == Some(name));
            let its = its.filter(|b| !b.starts_with(toprow::DIR));
            its.unwrap_or(name).clone()
        };
        let names = self.left.iter().flat_map(|l| &l.gone);
        names.map(place).collect()
    }
}

/// How a run's snapshots went.
#[derive(Debug, Default)]
pub struct Run {
    pub failed: Vec<Failed>,
    /// The btrfs's whose snapshots can't be made, "" for all of them, and why.
    shut: BTreeMap<String, String>,
}

/// What becomes of a step.
#[derive(Debug, PartialEq)]
pub enum Turn {
    Run,
    /// Its snapshot isn't there.
    Skip,
    /// Its snapshot isn't made, for this reason.
    Fail(String),
}

impl Run {
    /// Whether a step that makes the snapshot NAME of the btrfs FS failed, or nothing was
    /// tried for the subvolume NAME.
    fn is_missing(&self, fs: &str, name: &str) -> bool {
        let is_skipped = |f: &Failed| {
            f.skipped && f.late.is_rest && f.late.fs == fs && f.late.name.as_deref() == Some(name)
        };
        let mut all = self.failed.iter();
        all.any(|f| f.late.is_of(fs, name) || is_skipped(f))
    }

    pub fn turn(&self, l: &Late) -> Turn {
        // autorewritten
        // (An ID is looked for all the same: an empty subvolume may have it.)
        let name = l.name.as_ref().filter(|_| l.kind != Kind::Id);
        let (its, all) = (self.shut.get(&l.fs), self.shut.get(""));
        match (name, its.or(all)) {
            (Some(n), _) if self.is_missing(&l.fs, n) => Turn::Skip,
            (Some(_), Some(why)) => Turn::Fail(why.clone()),
            (None, Some(why)) if l.kind == Kind::Rest => Turn::Fail(why.clone()),
            // (A top level that is mounted is unmounted again.)
            (None, Some(_)) if its.is_some() || l.kind != Kind::Other => Turn::Skip,
            _ => Turn::Run,
        }
    }

    /// The step L failed with the text WHY and the exit status STATUS.
    pub fn fail(&mut self, l: &Late, why: &str, status: Option<i32>) {
        // autorewritten
        if l.kind == Kind::Opens {
            let why = match l.fs.as_str() {
                "" => cause(why),
                _ => "its btrfs's top level couldn't be mounted".into(),
            };
            self.shut.insert(l.fs.clone(), why);
            return;
        }
        if l.kind == Kind::Rest {
            self.fail_rest(l, why, status);
        } else {
            self.fail_one(l, why, status);
        }
    }

    /// `fail` for L's `rest`, each with the line of its own in WHY, if it has one.
    fn fail_rest(&mut self, l: &Late, why: &str, status: Option<i32>) {
        let is_own = |line: &&str| line.contains(LACKS) || line.trim().starts_with(STAYS);
        let of_all: Vec<&str> = why.lines().filter(|l| !is_own(l)).collect();
        let of_all = of_all.join("\n");
        for x in &l.rest {
            let start = format!("{}{LACKS}", x.name.as_deref().unwrap_or_default());
            let its = why
                .lines()
                .find_map(|line| line.trim().strip_prefix(&start));
            let one = Late {
                kind: Kind::Rest,
                ..x.clone()
            };
            self.fail_one(&one, &of_all, status);
            if let Some((f, its)) = self.failed.last_mut().zip(its) {
                (f.cause, f.is_left_out) = (its.to_string(), true);
            }
        }
    }

    /// `fail` for a step that is for one snapshot, one subvolume, or all.
    fn fail_one(&mut self, l: &Late, why: &str, status: Option<i32>) {
        let is_absent = l.kind == Kind::Makes && status == Some(EXIT_NOT_THERE);
        let is_full = l.is_full(why, status);
        let is_shut = [&l.fs, ""].iter().any(|fs| self.shut.contains_key(*fs));
        self.failed.push(Failed {
            late: l.clone(),
            state: if is_absent {
                Some(NOT_THERE)
            } else {
                is_full.then_some(NO_ROOM)
            },
            is_owed: l.undo.is_some() && !is_shut,
            skipped: is_shut,
            is_absent,
            is_left_out: false,
            cause: if is_full && status == Some(EXIT_LOW) {
                "no room, but for what stays free for the system".into()
            } else if is_full {
                "no room".into()
            } else {
                cause(why)
            },
            left: None,
            stays: None,
        });
    }

    /// What is still to undo, now that all are made: which of `failed`, and the step
    /// with its `STATE`.  First those whose ID a line of fstab goes by, in the order of
    /// the IDs they get here: they may take one.
    pub fn owed(&mut self) -> Vec<(usize, Cmd)> {
        // autorewritten
        let all = self.failed.iter_mut().enumerate();
        let mut owed: Vec<_> = all.filter(|(_, f)| f.is_owed).collect();
        owed.sort_by_key(|(_, f)| (!f.late.is_by_id, f.late.ids.1));
        let mut steps = Vec::new();
        for (n, f) in owed {
            f.is_owed = false;
            if let Some(undo) = &f.late.undo {
                steps.push((n, in_state(undo, f.state)));
            }
        }
        steps
    }

    /// The undoing for the Nth of `failed`: what it LEFT, and why it failed itself.
    /// What the backup hasn't got is a failure, if that is; and of the live system's,
    /// what that lacks then.
    pub fn undone(&mut self, n: usize, left: Option<Left>, why: Option<&str>) -> Option<String> {
        // autorewritten
        let f = self.failed.get_mut(n)?;
        f.left = left;
        f.stays = why.map(cause);
        let is_clean = f.stays.is_none() && f.left.as_ref().is_some_and(|l| l.wrong.is_empty());
        if !f.is_absent || is_clean {
            return None;
        }
        f.is_absent = false;
        f.cause = "the backup hasn't got it".into();
        Some(format!("{}: {}\n    {AGAIN}", f.late.lacks()?, f.text()))
    }

    /// What to do where the live system lacks the snapshot of FULL, whose step ended with
    /// STATUS and said WHY.  LATER: the snapshots stage.
    pub fn advice(full: &Late, why: &str, status: Option<i32>, later: &[Cmd]) -> String {
        // autorewritten
        if !full.is_full(why, status) {
            return AGAIN.into();
        }
        // (Only those that the next run makes again as they were.)
        let mut old = Vec::new();
        for l in later.iter().filter_map(|c| c.late.as_ref()) {
            let name = l.name.as_deref().filter(|n| !old.contains(n));
            let comes_back = !l.is_live && !l.in_place && !l.is_by_id;
            if l.kind == Kind::Makes && comes_back && l.fs == full.fs {
                old.extend(name);
            }
        }
        if old.is_empty() {
            return "it doesn't fit: use a bigger disk".into();
        }
        format!(
            "it doesn't fit: use a bigger disk; or, if an earlier run made any of the other snapshots ({}), delete some of those by hand, and run the restore stage again",
            old.join(", ")
        )
    }
}

const AGAIN: &str =
    "run the restore stage again: it goes on from there, and keeps the snapshots that are whole";

/// C with `STATE` set to STATE, if there is one.
pub fn in_state(c: &Cmd, state: Option<&str>) -> Cmd {
    let mut c = c.clone();
    c.env.extend(state.map(|s| (STATE.into(), s.into())));
    c
}

/// Of what `Lacks::kept` names.
pub const HOW_KEPT: &str = "A name that starts with .bko-holt-unfinished is in the top level of the btrfs: if the system doesn't show that, mount the btrfs with -o subvolid=5.  It takes up space.  You may delete it, with btrfs subvolume delete.";

/// WHY, a step's failure, on one line: what its first line says after the exit status,
/// and its last line, if it has more than one; if there is neither, the first line.
fn cause(why: &str) -> String {
    // autorewritten
    let mut lines = why.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default().trim_end_matches(':');
    let last = lines.next_back();
    // (`PROGRAM failed (exit status: 1): ` says nothing to who reads it.)
    let said = first
        .split_once("): ")
        .filter(|(how, _)| how.contains(" failed ("));
    match (said, last) {
        (Some((_, said)), Some(last)) => format!("{said}: {last}"),
        (Some((_, said)), None) => said.to_string(),
        (None, _) => last.unwrap_or(first).to_string(),
    }
}

/// What ERR, a command's standard error, says of a full filesystem or quota.
pub fn no_space(err: &str) -> Option<&'static str> {
    let all = ["No space left on device", "Disk quota exceeded"];
    all.into_iter().find(|x| err.contains(x))
}

/// The snapshots that the last restore onto these targets didn't make, or not
/// wholly, and those that its backup hasn't got, as
/// `RUN_DIR/snapshots.failed` keeps them after the text that names the backup
/// and the targets (`status::restore_mark_text`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Missing {
    /// Of how many, without the live system's, though `all` may have one of those; 0 also
    /// where `read` can't tell.
    pub total: usize,
    /// Not all of those are snapshots (`Late::is_rest`).
    pub has_rest: bool,
    pub all: Vec<Lacks>,
}

/// What one of them lacks.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Files, or all of it.
    #[default]
    Incomplete,
    /// Only its read-only flag, its quota, its mount, its ID or the files beside it.
    Inexact,
    /// The backup hasn't got it: nothing to try again.
    NotInBackup,
    /// Its stage, which comes after boot, is still to make it (load/snapstage.rs).
    NotMadeYet,
}

/// Their words in JSON.
const STATES: [(State, &str); 4] = [
    (State::Incomplete, "incomplete"),
    (State::Inexact, "inexact"),
    (State::NotInBackup, "not-in-backup"),
    (State::NotMadeYet, "not-made-yet"),
];

/// One of them: its path from the top level, where the restored tree should
/// have its files (None: they are there), the files beside it that went with
/// it, the name of what could be restored of it, where that tree shows that, and
/// `Failed::text`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Lacks {
    pub path: Option<String>,
    pub state: State,
    pub at: Option<String>,
    pub gone: Vec<String>,
    pub kept: Option<String>,
    pub kept_at: Option<String>,
    pub text: String,
    /// The snapshots stage said it, or is still to make it: the next run of that stage
    /// says it anew.  (Only the mark has it, not what the events and status print.)
    pub is_late: bool,
    /// `Late::is_rest`.
    pub is_rest: bool,
}

impl Missing {
    /// FAILED, of LATE, `commands::Built::late`.
    pub fn of(failed: &[Failed], late: &[Late]) -> Self {
        Self {
            total: late.len(),
            has_rest: late.iter().any(|l| l.is_rest),
            all: failed.iter().map(Lacks::of).collect(),
        }
    }

    /// Those that a restore again may still make as they were.
    pub fn failed(&self) -> impl Iterator<Item = &Lacks> {
        self.all.iter().filter(|x| x.state != State::NotInBackup)
    }

    /// Those that the backup hasn't got.
    pub fn absent(&self) -> impl Iterator<Item = &Lacks> {
        self.all.iter().filter(|x| x.state == State::NotInBackup)
    }

    pub fn is_failure(&self) -> bool {
        self.failed().next().is_some()
    }

    /// The names of those that failed, each once.
    pub fn names(&self) -> Vec<&str> {
        let mut seen = BTreeSet::new();
        // (Each btrfs has its own `TOP`.)
        let at = |x: &Lacks| x.at.clone().filter(|_| x.path.as_deref() == Some(TOP));
        let all = self
            .failed()
            .filter_map(|x| Some((x.path.as_deref()?, at(x))));
        let all = all.filter(|x| seen.insert(x.clone()));
        all.map(|(name, _)| label(name)).collect()
    }

    /// How many failed.
    pub fn count(&self) -> String {
        let n = self.names().len();
        if self.has_rest && n > 0 {
            let m = self.total.max(n);
            let was = if n == 1 { "wasn't" } else { "weren't" };
            return format!(
                "{n} of the {m} btrfs subvolumes that load restores last {was} restored completely"
            );
        }
        match (n, self.total.max(n)) {
            (0, _) => "a step after its btrfs snapshots failed".into(),
            (1, 1) => "its only btrfs snapshot wasn't restored completely".into(),
            (1, m) => format!("1 of {m} btrfs snapshots wasn't restored completely"),
            (n, m) => format!("{n} of {m} btrfs snapshots weren't restored completely"),
        }
    }

    /// The same, and which; and which the backup hasn't got.
    pub fn text(&self) -> String {
        // autorewritten
        let mut out = Vec::new();
        if self.is_failure() {
            let names = self.names().join(", ");
            let colon = if names.is_empty() { "" } else { ": " };
            out.push(format!("{}{colon}{names}", self.count()));
        }
        let absent: Vec<&str> = self.absent().filter_map(|x| x.path.as_deref()).collect();
        if !absent.is_empty() {
            let s = if absent.len() == 1 { "" } else { "s" };
            let names = absent.join(", ");
            out.push(format!(
                "the backup hasn't got the btrfs snapshot{s} {names}"
            ));
        }
        out.join("; ")
    }

    /// As the `failed` event has them.
    pub fn json(&self) -> Vec<Value> {
        self.all.iter().map(Lacks::json).collect()
    }

    /// The line for `RUN_DIR/snapshots.failed`.
    pub fn mark(&self) -> String {
        let mut all = self.json();
        for (v, x) in all.iter_mut().zip(&self.all) {
            if x.is_late {
                v.put("late", true);
            }
        }
        let doc = Obj::new().set("total", self.total);
        let doc = doc.set_some("has_rest", self.has_rest.then_some(true));
        let doc = doc.set("missing", all);
        format!("{}\n", doc.build().compact())
    }

    /// What `mark` wrote.  What can't be read is one that is missing, so that
    /// nothing takes the restore for whole.
    pub fn read(text: &str) -> Self {
        // autorewritten
        let doc = crate::json::parse(text).unwrap_or(Value::Null);
        let all = doc.get_arr("missing").into_iter().flatten();
        let all: Vec<_> = all.map(Lacks::read).collect();
        if all.is_empty() {
            let unknown = Lacks {
                text: "which ones can't be read any more".into(),
                ..Lacks::default()
            };
            return Self {
                all: vec![unknown],
                ..Self::default()
            };
        }
        let total = doc.get_u64("total").and_then(|n| n.try_into().ok());
        Self {
            total: total.unwrap_or_default(),
            has_rest: doc.get_bool("has_rest") == Some(true),
            all,
        }
    }
}

impl Lacks {
    /// LATE, one of `commands::Built::late`, that no stage has failed on.
    pub fn not_made_yet(late: &Late) -> Self {
        let name = label(late.name.as_deref().unwrap_or_default());
        let how = if late.is_rest { "restored" } else { "made" };
        Self {
            path: late.name.clone(),
            state: State::NotMadeYet,
            at: late.at.clone(),
            text: format!("{name}: not {how} yet"),
            is_late: true,
            is_rest: late.is_rest,
            ..Self::default()
        }
    }

    fn of(f: &Failed) -> Self {
        // autorewritten
        let kept = f.left.as_ref().and_then(|l| l.kept.clone());
        Self {
            path: f.late.name.clone(),
            state: match f.late.kind {
                _ if f.is_absent => State::NotInBackup,
                Kind::Opens | Kind::Makes | Kind::Rest | Kind::Other => State::Incomplete,
                Kind::ReadOnly | Kind::Quota | Kind::Mounts | Kind::Id | Kind::Beside => {
                    State::Inexact
                }
            },
            at: f.late.at.clone(),
            gone: f.gone(),
            kept_at: f.late.kept_at.clone().filter(|_| kept.is_some()),
            kept,
            text: f.text(),
            is_late: f.late.kind == Kind::Beside,
            is_rest: f.late.is_rest,
        }
    }

    fn json(&self) -> Value {
        // autorewritten
        let state = STATES.iter().find(|(s, _)| *s == self.state);
        Obj::new()
            .set("path", self.path.clone())
            .set("state", state.map(|(_, word)| *word))
            .set("at", self.at.clone())
            .set("gone", self.gone.clone())
            .set("kept_as", self.kept.clone())
            .set("kept_at", self.kept_at.clone())
            .set("text", self.text.clone())
            .set_some("rest", self.is_rest.then_some(true))
            .build()
    }

    /// What `json` made; what isn't there or can't be read is as in the default.
    fn read(x: &Value) -> Self {
        // autorewritten
        let text = |key| x.get_str(key).map(String::from);
        let state = STATES.iter().find(|(_, w)| x.get_str("state") == Some(w));
        let gone = x.get_arr("gone").into_iter().flatten();
        Self {
            path: text("path"),
            state: state.map(|(s, _)| *s).unwrap_or_default(),
            at: text("at"),
            gone: gone.filter_map(Value::as_str).map(String::from).collect(),
            kept: text("kept_as"),
            kept_at: text("kept_at"),
            text: text("text").unwrap_or_default(),
            is_late: x.get_bool("late") == Some(true),
            is_rest: x.get_bool("rest") == Some(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Kind::{Id, Makes, Mounts, Opens, Other, Quota, ReadOnly};

    fn with<T>(mut x: T, set: impl FnOnce(&mut T)) -> T {
        set(&mut x);
        x
    }

    /// A step for all snapshots of the btrfs FS.
    fn all_of(fs: &str, kind: Kind) -> Late {
        with(Late::default(), |l| (l.fs, l.kind) = (fs.into(), kind))
    }

    /// A step for the snapshot NAME of the btrfs "u".
    fn of(name: &str, kind: Kind) -> Late {
        with(all_of("u", kind), |l| l.name = Some(name.into()))
    }

    /// One that makes it, with an undoing; IDS as in `Late`.
    fn makes(name: &str, ids: (u64, u64)) -> Late {
        let mut undo = Cmd::new(&[name]);
        undo.env.push(("A".into(), "b".into()));
        let undo = Some(Box::new(undo));
        with(of(name, Makes), |l| (l.ids, l.undo) = (ids, undo))
    }

    fn live(l: Late) -> Late {
        with(l, |l| l.is_live = true)
    }

    fn on_v(l: Late) -> Late {
        with(l, |l| l.fs = "v".into())
    }

    fn failed(l: &Late, status: i32) -> Failed {
        let mut r = Run::default();
        r.fail(l, "sh:\n why", Some(status));
        r.failed.remove(0)
    }

    #[test]
    fn what_the_live_system_lacks() {
        // autorewritten
        let line = Some(("a/b".to_string(), "/m".to_string()));
        let l = with(live(of("a", Quota)), |l| l.line = line);
        let text = "the btrfs snapshot a isn't as it was, and is a part of the live system, as fstab mounts a/b at /m without nofail or noauto";
        assert_eq!(l.lacks().unwrap(), text);
        let l = with(l, |l| (l.name, l.kind) = (Some("a/b".into()), Makes));
        let text = "the btrfs snapshot a/b couldn't be restored, and is a part of the live system, as fstab mounts it at /m without nofail or noauto";
        assert_eq!(l.lacks().unwrap(), text);
        assert_eq!(with(l, |l| l.is_live = false).lacks(), None);
        assert_eq!(live(all_of("u", Makes)).lacks(), None);
    }

    /// The step for what no mount showed: each of it fails on its own line, the left-out
    /// ones by their own causes; the mark keeps which those are.
    #[test]
    fn what_no_mount_showed() {
        let at = |p: &str| format!("/.bko-holt/btrfs/u{p}");
        let one = |name: &str, p: &str| {
            with(of(name, Other), |l| (l.is_rest, l.at) = (true, Some(at(p))))
        };
        let all = vec![one(TOP, ""), one("@a", "/@a"), one("@b", "/@b")];
        let step = with(all_of("u", Kind::Rest), |l| l.rest = all.clone());
        let mut r = Run::default();
        let why = "x failed (exit status: 1):\n    error: lost\n    @b: not restored: it is in use\n    what is there stays, but may not be complete: the top level's own files, @a";
        r.fail(&step, why, Some(1));
        let said: Vec<String> = r.failed.iter().map(Failed::text).collect();
        let stays = |name: &str, p: &str| {
            format!(
                "{name}: failed: error: lost; what is there of it stays, but may not be complete; the backup has its files at {}",
                at(p)
            )
        };
        let want = [
            stays(OWN, ""),
            stays("@a", "/@a"),
            "@b: not restored: it is in use".into(),
        ];
        assert_eq!(said, want);

        let m = Missing::of(&r.failed, &[all.clone(), vec![of("s", Makes)]].concat());
        assert_eq!(
            m.count(),
            "3 of the 4 btrfs subvolumes that load restores last weren't restored completely"
        );
        assert_eq!(m.names(), [OWN, "@a", "@b"]);
        assert_eq!(Missing::read(&m.mark()), m);
        assert_eq!(m.mark().matches(r#""rest":true"#).count(), 3);

        let mut list = List::default();
        assert!(all.iter().all(|l| !l.is_whole(&list)));
        list.top = true;
        list.whole.insert("x".into(), "@a".into());
        assert_eq!(step.without_restored(&list).rest, [one("@b", "/@b")]);

        // Two btrfs's: each has files of its own.
        let other = with(one(TOP, ""), |l| {
            (l.fs, l.at) = ("v".into(), Some("/v".into()))
        });
        let step = with(step, |l| l.rest = vec![all[0].clone(), other]);
        let mut r = Run::default();
        r.fail(&step, "no luck", Some(EXIT_LOW));
        assert_eq!(Missing::of(&r.failed, &step.rest).names(), [OWN, OWN]);
        let said = r.failed[0].text();
        assert!(
            said.contains("no room, but for what stays free for the system"),
            "{said}"
        );
    }

    /// The line for each failure, and what is left in its order.
    #[test]
    fn what_is_said_of_one() {
        // autorewritten
        let at = |l| with(l, |l: &mut Late| l.at = Some("/s/a".into()));
        for (kind, text) in [
            (Id, "a: why"),
            (ReadOnly, "a: restored, but it isn't read-only: why"),
            (Quota, "a: restored, but its quota isn't as it was: why"),
            (Mounts, "a: restored, but it isn't mounted at /s/a: why"),
            (Other, "a: failed: why"),
        ] {
            assert_eq!(failed(&at(of("a", kind)), 1).text(), text);
        }
        let of_all = failed(&all_of("u", Makes), 1).text();
        assert_eq!(of_all, "the btrfs u, after its snapshots: why");
        let mut f = failed(&at(of("a", Makes)), 1);
        (f.late.mounted, f.stays) = (true, Some("no".into()));
        let beside = ["/s/xinfo.xml", "/s/info.xml", "/t/info.xml"];
        f.late.beside = beside.map(String::from).into();
        let left = f.left.insert(Left::default());
        (left.is_empty, left.is_old, left.is_listed) = (true, true, true);
        (left.kept, left.gone) = (Some("k".into()), vec!["info.xml".into(), "g.cfg".into()]);
        left.wrong = vec!["w1".into(), "w2".into()];
        let text = "a: failed: why; what was made of it may still be there, and is NOT complete (no); what could be restored is in k; what an earlier restore left there is still in its place, and may not be complete; /s/a is empty; deleted beside it, so that snapper doesn't list it: /s/info.xml, g.cfg; Timeshift still lists that snapshot, for its other subvolume; w1; w2";
        assert_eq!(f.text(), text);
        (f.skipped, f.stays, f.late.mounted) = (true, None, false);
        let left = f.left.insert(Left::default());
        (left.is_empty, left.is_whole) = (true, true);
        (left.kept, left.gone) = (Some("k".into()), vec!["info.json".into(), "x".into()]);
        let text = "a: skipped, why; it is complete, but could only be left as k; an empty subvolume is in its place; deleted beside it, so that Timeshift doesn't list it: info.json, x";
        assert_eq!(f.text(), text);
        (f.is_absent, f.left, f.stays) = (true, None, Some("no".into()));
        let text = "a: the backup hasn't got it; what was made of it may still be there, and is NOT complete (no)";
        assert_eq!(f.text(), text);
    }

    #[test]
    fn whose_turn_it_is() {
        // autorewritten
        let mut r = Run::default();
        // Its flag only: it is there.
        r.fail(&of("a", ReadOnly), "x", Some(1));
        assert_eq!(r.turn(&of("a", Makes)), Turn::Run);
        r.fail(&all_of("v", Opens), "x", Some(32));
        r.fail(&of("a", Makes), "x", Some(1));
        r.fail(&all_of("u", Other), "x", Some(1));
        let shut = || Turn::Fail("its btrfs's top level couldn't be mounted".into());
        let turns = [Makes, Quota, Id].map(|kind| r.turn(&of("a", kind)));
        assert_eq!(turns, [Turn::Skip, Turn::Skip, Turn::Run]);
        let turns = [Makes, Mounts, Id].map(|kind| r.turn(&on_v(of("a", kind))));
        assert_eq!(turns, [shut(), shut(), Turn::Skip]);
        let turns = [of("b", Makes), all_of("u", Other), all_of("v", Other)].map(|l| r.turn(&l));
        assert_eq!(turns, [Turn::Run, Turn::Run, Turn::Skip]);
        r.fail(&on_v(makes("b", (1, 1))), "x", None);
        assert_eq!(r.turn(&on_v(of("b", Makes))), Turn::Skip, "it is said once");
        let skipped = r.failed.iter().map(|f| f.skipped);
        assert!(skipped.eq([false, false, false, true]), "{r:?}");
        assert!(r.owed().is_empty(), "{r:?}");
    }

    /// Whether there is no room, and the backup hasn't got it; and the `STATE` for its
    /// undoing.  The next one is tried all the same.
    #[test]
    fn what_a_failure_means() {
        // autorewritten
        let (no, yes) = (false, true);
        let (full, quota) = ("x: No space left on device (28)", "Disk quota exceeded");
        for (kind, why, status, is, state) in [
            (Makes, "a quota", 1, [no, no], None),
            (Makes, full, 1, [yes, no], Some("no-room")),
            (Makes, quota, 1, [yes, no], Some("no-room")),
            (Makes, "x", 29, [yes, no], Some("no-room")),
            (Makes, "x", 44, [no, yes], Some("not-there")),
            (Quota, full, 29, [no, no], None),
            (ReadOnly, "x", 44, [no, no], None),
        ] {
            let case = format!("{kind:?}, {why}, {status}");
            let (l, status) = (with(makes("a", (1, 1)), |l| l.kind = kind), Some(status));
            let mut r = Run::default();
            r.fail(&l, why, status);
            let f = &r.failed[0];
            assert_eq!([l.is_full(why, status), f.is_absent], is, "{case}");
            assert!(!f.skipped, "{case}");
            let cause = match status {
                Some(29) if is[0] => "no room, but for what stays free for the system",
                _ if is[0] => "no room",
                _ => why,
            };
            assert_eq!(f.cause, cause, "{case}");
            let is_missing = r.turn(&of("a", Mounts)) == Turn::Skip;
            assert_eq!(is_missing, kind == Makes, "{case}");
            assert!(l.may_fail(status), "{case}");
            assert_eq!(live(l).may_fail(status), is[1], "a live one: {case}");
            assert_eq!(r.turn(&of("b", Makes)), Turn::Run, "{case}");
            let mut env = vec![("A".to_string(), "b".to_string())];
            env.extend(state.map(|s| ("BKO_HOLT_SNAPSHOT".into(), s.into())));
            assert_eq!(r.owed()[0].1.env, env, "{case}");
        }
        assert!(live(of("a", Id)).may_fail(Some(1)));
        assert_eq!(cause("\n sh ended:"), "sh ended");
        assert_eq!(cause("sh ended:\n\n one \n two \n"), "two");
        assert_eq!(cause("sh failed (exit status: 1): full: "), "full");
        assert_eq!(cause("sh failed (1): full:\none\ntwo"), "full: two");
        assert_eq!(cause("sh (1): full\none"), "one");
    }

    /// What to do without room for a live one: which others of its btrfs an earlier run may
    /// have made, each once.
    #[test]
    fn what_to_do_without_room() {
        let steps = |all: Vec<Late>| -> Vec<Cmd> {
            let step = |l| with(Cmd::default(), |c| c.late = Some(l));
            all.into_iter().map(step).collect()
        };
        let l = live(of("l", Makes));
        let a = of("a", Makes);
        let rest = [l.clone(), a.clone(), a, of("b", Makes), of("c", ReadOnly)];
        let rest = steps([&rest[..], &[on_v(of("d", Makes))]].concat());
        let advice = |l: &Late, status| Run::advice(l, "x", Some(status), &rest);
        let text = "it doesn't fit: use a bigger disk; or, if an earlier run made any of the other snapshots (a, b), delete some of those by hand, and run the restore stage again";
        assert_eq!(advice(&l, 29), text);
        let other = with(l.clone(), |l| l.fs = "w".into());
        assert_eq!(advice(&other, 29), "it doesn't fit: use a bigger disk");
        assert_eq!(advice(&l, 1), AGAIN);
    }

    /// Each is undone once, those with an ID of fstab's first.
    #[test]
    fn in_which_order_they_are_undone() {
        let mut r = Run::default();
        for (name, id) in [("a", 5), ("b", 4), ("c", 3), ("d", 2)] {
            r.fail(&makes(name, (1, id)), "why", Some(1));
        }
        r.fail(&of("flag", ReadOnly), "why", Some(1));
        (0..2).for_each(|n| r.failed[n].late.is_by_id = true);
        let owed: Vec<_> = r.owed().into_iter().map(|(n, _)| n).collect();
        assert_eq!(owed, [1, 0, 3, 2]);
        assert!(r.owed().is_empty());
    }

    /// What the backup hasn't got is a failure where what was made of it stays.
    #[test]
    fn what_the_undoing_left() {
        // autorewritten
        let wrong = with(Left::default(), |l| l.wrong = vec!["w".into()]);
        let start = "the btrfs snapshot a couldn't be restored, and is a part of the live system";
        let (clean, absent) = (Some(Left::default()), "the backup hasn't got it");
        for (status, left, why, cause) in [
            (44, clean.clone(), None, "why"),
            (44, None, None, absent),
            (44, Some(wrong), None, absent),
            (44, clean.clone(), Some("sh:\nno"), absent),
            (1, clean, Some("no"), "why"),
        ] {
            let mut r = Run::default();
            for name in ["first", "a", "last"] {
                r.fail(&live(of(name, Makes)), "why", Some(status));
            }
            let lacks = r.undone(1, left.clone(), why);
            let (f, is_wrong) = (&r.failed[1], cause == absent);
            let case = format!("{status}, {why:?}: {f:?}");
            let text = format!("{start}: {}\n    {AGAIN}", f.text());
            assert_eq!(lacks, is_wrong.then_some(text), "{case}");
            assert_eq!(f.is_absent, status == 44 && !is_wrong, "{case}");
            assert_eq!((&*f.cause, &f.left), (cause, &left), "{case}");
            assert_eq!(f.stays.as_deref(), why.map(|_| "no"), "{case}");
            r.failed[2].late.is_live = false;
            assert_eq!(r.undone(2, None, None), None, "not a live one: {case}");
        }
    }

    /// The mark, which read back is what was written; one that can't be read hides nothing.
    #[test]
    fn the_mark_of_the_missing() {
        // autorewritten
        let a = of("a \"b\"\n", Makes);
        let mut all =
            [(a, 1), (of("c", Quota), 1), (of("d", Makes), 44)].map(|(l, s)| failed(&l, s));
        all[1].late.kept_at = Some("/k".into());
        let a = &mut all[0];
        (a.late.at, a.late.kept_at) = (Some("/s/a".into()), Some("/k".into()));
        a.late.beside = vec!["/s/x".into(), "/s/info.xml".into()];
        let left = a.left.insert(Left::default());
        (left.kept, left.gone) = (Some("k".into()), vec!["info.xml".into()]);
        let m = Missing::of(&all, &vec![Late::default(); 5]);
        let mark = r#"{"total":5,"missing":[{"path":"a \"b\"\n","state":"incomplete","at":"/s/a","gone":["/s/info.xml"],"kept_as":"k","kept_at":"/k","text":"a \"b\"\n: failed: why; what could be restored is in k; deleted beside it, so that snapper doesn't list it: /s/info.xml"},{"path":"c","state":"inexact","at":null,"gone":[],"kept_as":null,"kept_at":null,"text":"c: restored, but its quota isn't as it was: why"},{"path":"d","state":"not-in-backup","at":null,"gone":[],"kept_as":null,"kept_at":null,"text":"d: the backup hasn't got it"}]}"#;
        assert_eq!(m.mark(), format!("{mark}\n"));
        assert_eq!(Missing::read(&m.mark()), m);
        for bad in ["", "{", "[]", r#"{"total": 5, "missing": []}"#] {
            let m = Missing::read(bad);
            assert!(m.is_failure() && m.total == 0, "{bad}: {m:?}");
            assert_eq!(m.text(), "a step after its btrfs snapshots failed", "{bad}");
            assert_eq!(m.all[0].text, "which ones can't be read any more", "{bad}");
        }
        let odd = Missing::read(r#"{"missing":[7,{"path":"a","state":"?","gone":[7,"x"]}]}"#);
        let a = |x: &mut Lacks| (x.path, x.gone) = (Some("a".into()), vec!["x".into()]);
        let all = [Lacks::default(), with(Lacks::default(), a)];
        assert_eq!((odd.total, &*odd.all), (0, &all[..]));
        assert_eq!(odd.all[1].state, State::Incomplete);
    }

    #[test]
    fn how_many_are_missing() {
        // autorewritten
        // The backup hasn't got "c" and "d".
        let missing = |names: &str, total| {
            let status = |n| if n < 'c' { 1 } else { 44 };
            let kind = |n| if n == 'b' { Quota } else { Makes };
            let one = |n: char| failed(&of(&n.to_string(), kind(n)), status(n));
            let late = vec![Late::default(); total];
            Missing::of(&names.chars().map(one).collect::<Vec<_>>(), &late)
        };
        let all = [("a", 0), ("ca", 3), ("bab", 3), ("dc", 3)].map(|(n, m)| missing(n, m));
        let expected = [
            "its only btrfs snapshot wasn't restored completely: a",
            "1 of 3 btrfs snapshots wasn't restored completely: a; the backup hasn't got the btrfs snapshot c",
            "2 of 3 btrfs snapshots weren't restored completely: b, a",
            "the backup hasn't got the btrfs snapshots d, c",
        ];
        assert_eq!(all.each_ref().map(Missing::text), expected);
        assert!(!all[3].is_failure());
        let state = |kind| Missing::of(&[failed(&of("a", kind), 1)], &[]).all[0].state;
        assert_eq!([Makes, Other].map(state), [State::Incomplete; 2]);
        let states = [ReadOnly, Quota, Mounts, Id].map(state);
        assert_eq!(states, [State::Inexact; 4]);
    }
}
