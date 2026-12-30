//! The steps of the restore stage that make a btrfs's snapshots, once the live
//! system is restored (docs/design/btrfs-snapshots.md, "When a snapshot
//! fails").  One that fails doesn't end the stage: the others are made, then what
//! is there of it is put aside or deleted, and the boot stage still makes the live
//! system start.  The run names each such snapshot as it fails and again at its
//! end, and ends with exit status 7 (`EXIT_SNAPSHOTS`).  Where the snapshot is a
//! part of the live system (`Late::is_live`), or the step has no such mark
//! (`Cmd::late`), its failure ends the stage, as any other's.  Not so where the
//! backup hasn't got the snapshot: that is said, and a live one is left empty (only
//! if that fails does the stage end).  Nor where its ID isn't the one that a line of
//! fstab goes by (`Kind::Id`).
//!
//! Without room for one, no other is made on that btrfs: the boot stage needs
//! some, and what is there of a snapshot that lacks files is of no use.  Without
//! room for one of the live system's, the others that this run made go again, the
//! oldest first, until it fits (`Run::oldest`).
//!
//! Until all are made, nothing else that takes an ID is: no copy of what failed,
//! no empty subvolume in its place (`Run::owed`).  It would take the ID of the next
//! one, which a line of fstab may go by.

use super::commands::Cmd;
use super::snapshots::Left;
use crate::json::{Obj, Value};
use std::collections::BTreeSet;

/// What a step does for its snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// None of the btrfs's snapshots can be made without it.
    Opens,
    /// It makes the snapshot, fills it, or puts it in its place.
    Makes,
    ReadOnly,
    Quota,
    Mounts,
    /// It looks whether the snapshot has the ID that a line of fstab goes by.
    Id,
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
    /// What it may be made from: the first of these that is there.
    pub bases: Vec<String>,
    /// The subvolume that it may clone from.
    pub clones: Option<String>,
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
    /// Run when it failed (`Kind::Makes`), once all are made: puts what is there of
    /// the snapshot aside, or deletes it where `STATE` is set (load/snapshots.rs).
    /// With `DROP` or `FREE`, run at once: it only gives the room back.
    pub undo: Option<Box<Cmd>>,
}

impl Late {
    /// Whether the stage goes on where the step ends with the exit status STATUS.
    pub fn may_fail(&self, status: Option<i32>) -> bool {
        let is_absent = self.kind == Kind::Makes && status == Some(EXIT_NOT_THERE);
        // DECISION(failed-snapshot-goes-on): a btrfs snapshot that isn't part of the live system
        // and fails doesn't stop the restore, which ends with 7. Alternative: stop.
        // User, 2026-12-25.
        !self.is_live || is_absent || self.kind == Kind::Id
    }

    /// Whether the step makes the snapshot NAME of the btrfs FS.
    fn is_of(&self, fs: &str, name: &str) -> bool {
        self.kind == Kind::Makes && self.fs == fs && self.name.as_deref() == Some(name)
    }

    /// Whether the step, which ended with the exit status STATUS and said WHY, found
    /// no room for its snapshot.
    pub fn is_full(&self, why: &str, status: Option<i32>) -> bool {
        self.kind == Kind::Makes && (status == Some(EXIT_NO_ROOM) || no_space(why).is_some())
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

/// The variable that tells a snapshot's steps and the undoing how things stand: one
/// of the four values below.
pub const STATE: &str = "BKO_HOLT_SNAPSHOT";
/// For a step that makes its snapshot, and for the undoing: there is no room.
pub const NO_ROOM: &str = "no-room";
/// For the undoing: the backup hasn't got the snapshot.
pub const NOT_THERE: &str = "not-there";
/// For the undoing: only the snapshot's room is wanted now, if it isn't whole.
pub const DROP: &str = "drop";
/// The same, even if it is whole.
pub const FREE: &str = "free";

/// The exit status of a step that `NO_ROOM` kept from making its snapshot.
pub const EXIT_NO_ROOM: i32 = 28;
/// Of a step that found that the backup hasn't got the snapshot.
pub const EXIT_NOT_THERE: i32 = 44;
/// Of the undoing with `DROP` or `FREE` where the snapshot stays, as it is whole, or
/// as this run didn't make it.
pub const EXIT_STAYS: i32 = 45;

/// A snapshot that a run didn't make, or didn't finish, or deleted again; without a
/// name, something of all of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Failed {
    /// Of the step that failed.
    pub late: Late,
    /// The value of `STATE` for the undoing.
    state: Option<&'static str>,
    /// The undoing is still to come.
    is_owed: bool,
    /// What is there of it may go, for one that the live system needs.
    may_go: bool,
    /// Not begun, for want of room or of the btrfs's top level; or deleted again, where
    /// nothing of it had failed.
    pub skipped: bool,
    /// The backup hasn't got it: no failure, if what was made of it is gone.
    pub is_absent: bool,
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
            Kind::Mounts => {
                let place = late.at.as_deref().unwrap_or_default();
                but(&format!("it isn't mounted at {place}"))
            }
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
            out.push(if first == "info.json" {
                format!("deleted beside it, so that Timeshift doesn't list it: {gone}")
            } else {
                format!("deleted beside it, so that snapper doesn't list it: {gone}")
            });
        }
        if left.is_listed {
            out.push("Timeshift still lists that snapshot, for its other subvolume".into());
        }
        out.extend_from_slice(&left.wrong);
        out
    }

    /// The files beside it that were deleted: by their places in the backup, where
    /// `Late::beside` has them, or else by their names.
    fn gone(&self) -> Vec<String> {
        let place = |name: &String| {
            let mut beside = self.late.beside.iter();
            let its = beside.find(|b| b.rsplit('/').next() == Some(name));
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
    /// Those that this run made, but the live system's.
    made: Vec<Late>,
    /// Those that were to go, but that this run didn't make.
    stayed: Vec<Late>,
    /// The btrfs's where one found no room.
    full: BTreeSet<String>,
    /// The btrfs's whose top level isn't mounted.
    shut: BTreeSet<String>,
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

/// Whether the steps A and B are for the same snapshot.
fn is_same(a: &Late, b: &Late) -> bool {
    a.fs == b.fs && a.name == b.name
}

impl Run {
    /// Whether the snapshot NAME of the btrfs FS isn't there: a step that makes it
    /// failed, or it was deleted again.
    fn is_missing(&self, fs: &str, name: &str) -> bool {
        self.failed.iter().any(|f| f.late.is_of(fs, name))
    }

    pub fn turn(&self, l: &Late) -> Turn {
        // autorewritten
        // (An ID is looked for all the same: an empty subvolume may have it.)
        let name = l.name.as_ref().filter(|_| l.kind != Kind::Id);
        let is_shut = self.shut.contains(&l.fs);
        match name {
            Some(n) if self.is_missing(&l.fs, n) => Turn::Skip,
            Some(_) if is_shut => Turn::Fail("its btrfs's top level couldn't be mounted".into()),
            None if is_shut => Turn::Skip,
            _ => Turn::Run,
        }
    }

    /// Of the btrfs FS, what the live system's snapshots that REST makes, the steps from
    /// the one on whose turn it is, are made from and clone from.  (Load makes no
    /// snapshot that has another nested in it: shared.rs.)
    fn needed<'a>(&self, fs: &str, rest: &'a [Cmd]) -> BTreeSet<&'a String> {
        let mut needed = BTreeSet::new();
        for l in rest.iter().filter_map(|c| c.late.as_ref()) {
            if l.kind == Kind::Makes && l.fs == fs && l.is_live {
                needed.extend(l.bases.iter().find(|b| !self.is_missing(fs, b)));
                needed.extend(&l.clones);
            }
        }
        needed
    }

    /// Whether the live system needs the snapshot of L, the first step of REST.
    pub fn is_needed(&self, l: &Late, rest: &[Cmd]) -> bool {
        let is_base = |name| self.needed(&l.fs, rest).contains(name);
        l.is_live || l.name.as_ref().is_some_and(is_base)
    }

    /// The value of `STATE` for the step L, the first of REST, that makes its
    /// snapshot, where the btrfs has no room for another: what is whole already
    /// stays, and the rest ends with `EXIT_NO_ROOM`.  (The reserve that boot needs
    /// goes in here, docs/design/backup-all-snapshots.md, "The reserve": a btrfs
    /// below it is full before an archiver says so.)
    pub fn state(&self, l: &Late, rest: &[Cmd]) -> Option<&'static str> {
        let is_full = l.kind == Kind::Makes && self.full.contains(&l.fs);
        (is_full && !self.is_needed(l, rest)).then_some(NO_ROOM)
    }

    /// The step L ended well.
    pub fn done(&mut self, l: &Late) {
        if l.kind == Kind::Makes && !l.is_live {
            self.made.retain(|m| !is_same(m, l));
            self.made.push(l.clone());
        }
    }

    /// The oldest on the source of the snapshots that can make room for that of the
    /// first of REST, on the btrfs FS: one that this run made or tried, not the live
    /// system's, nor what that needs.
    pub fn oldest(&self, fs: &str, rest: &[Cmd]) -> Option<Late> {
        // autorewritten
        let needed = self.needed(fs, rest);
        // (A step that makes one can fail after another ended well: then it is among the tried.)
        let is_there = |l: &&Late| l.name.as_ref().is_some_and(|n| !self.is_missing(fs, n));
        let made = self.made.iter().filter(is_there);
        let tried = self.failed.iter().filter(|f| f.may_go).map(|f| &f.late);
        let tried = tried.filter(|l| l.kind == Kind::Makes);
        let is_free = |l: &&Late| {
            let name = l.name.as_ref();
            l.fs == fs && !l.is_live && name.is_some_and(|n| !needed.contains(n))
        };
        // DECISION(oldest-snapshots-go-first): snapshots are made in the source's order, and the
        // oldest go again if a live one has no room. Alternative: make the live ones first, which
        // can take three times the room. User, 2026-12-26.
        let all = made.chain(tried).filter(is_free);
        all.min_by_key(|l| (l.ids.0, &l.name)).cloned()
    }

    /// OLD (`oldest`) was to go, for NEEDS, and that ended with the exit status STATUS
    /// (None: well).  Whether anything of it went.
    pub fn gone(&mut self, old: &Late, status: Option<i32>, needs: &Late) -> bool {
        // autorewritten
        self.full.insert(old.fs.clone());
        self.made.retain(|m| !is_same(m, old));
        let tried = self.failed.iter_mut().find(|f| is_same(&f.late, old));
        if status == Some(EXIT_STAYS) {
            if let Some(f) = tried {
                f.may_go = false;
            }
            self.stayed.push(old.clone());
            return false;
        }
        let (how, but) = match status {
            None => ("deleted again", ""),
            Some(_) => ("to be deleted again", ", but that failed"),
        };
        let name = needs.name.as_deref().unwrap_or_default();
        let why = format!("{how}, as {name}, which the live system needs, had no room{but}");
        let mut f = tried.cloned().unwrap_or_default();
        if f.cause.is_empty() {
            f.skipped = true;
            f.cause = format!("no room: {why}");
        } else {
            f.cause = format!("{}; {why}", f.cause);
        }
        // (The caller tells of the last that failed.)
        self.failed.retain(|f| !is_same(&f.late, old));
        self.failed.push(Failed {
            late: old.clone(),
            state: Some(NO_ROOM),
            is_owed: true,
            may_go: false,
            ..f
        });
        true
    }

    /// What there was of the last that failed is deleted.
    pub fn dropped(&mut self) {
        if let Some(f) = self.failed.last_mut() {
            f.may_go = false;
        }
    }

    /// The step L failed with the text WHY and the exit status STATUS.
    pub fn fail(&mut self, l: &Late, why: &str, status: Option<i32>) {
        // autorewritten
        if l.kind == Kind::Opens {
            self.shut.insert(l.fs.clone());
            return;
        }
        let is_absent = l.kind == Kind::Makes && status == Some(EXIT_NOT_THERE);
        let is_full = l.is_full(why, status);
        if is_full {
            self.full.insert(l.fs.clone());
        }
        let is_shut = self.shut.contains(&l.fs);
        let skipped = is_shut || is_full && status == Some(EXIT_NO_ROOM);
        self.failed.push(Failed {
            late: l.clone(),
            state: if is_absent {
                Some(NOT_THERE)
            } else {
                is_full.then_some(NO_ROOM)
            },
            is_owed: l.undo.is_some() && !is_shut,
            may_go: !is_absent && !skipped,
            skipped,
            is_absent,
            cause: if is_full {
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

    /// What to do where the live system lacks the snapshot of L, whose step ended with
    /// STATUS and said WHY.
    pub fn advice(&self, l: &Late, why: &str, status: Option<i32>) -> String {
        // autorewritten
        if !l.is_full(why, status) {
            return AGAIN.into();
        }
        let gone = self.failed.iter().filter(|f| f.state == Some(NO_ROOM));
        let gone = names_on(&l.fs, gone.map(|f| &f.late));
        let without = if gone.is_empty() {
            String::new()
        } else {
            format!(", not even without the snapshots {}", gone.join(", "))
        };
        let stayed = names_on(&l.fs, self.stayed.iter());
        let what = if stayed.is_empty() {
            "use a bigger disk".to_string()
        } else {
            format!(
                "delete some of the old snapshots that this run didn't make, by hand ({}), and run the restore stage again, or use a bigger disk",
                stayed.join(", ")
            )
        };
        format!("it doesn't fit{without}: {what}")
    }
}

/// The names of those of ALL that are on the btrfs FS.
fn names_on<'a>(fs: &str, all: impl Iterator<Item = &'a Late>) -> Vec<&'a str> {
    let its = all.filter(|l| l.fs == fs);
    its.filter_map(|l| l.name.as_deref()).collect()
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
    /// The boot stage and close have ended since: `--through` runs the restore
    /// again for them.  Till then it goes on, so that the live system comes
    /// first.
    pub due: bool,
    pub all: Vec<Lacks>,
}

/// What one of them lacks.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Files, or all of it.
    #[default]
    Incomplete,
    /// Only its read-only flag, its quota, its mount or its ID.
    Inexact,
    /// The backup hasn't got it: nothing to try again.
    NotInBackup,
}

/// Their words in JSON.
const STATES: [(State, &str); 3] = [
    (State::Incomplete, "incomplete"),
    (State::Inexact, "inexact"),
    (State::NotInBackup, "not-in-backup"),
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
}

impl Missing {
    pub fn of(failed: &[Failed], total: usize) -> Self {
        Self {
            total,
            due: false,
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
        let all = self.failed().filter_map(|x| x.path.as_deref());
        all.filter(|n| seen.insert(*n)).collect()
    }

    /// How many failed.
    pub fn count(&self) -> String {
        let n = self.names().len();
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
        let doc = Obj::new()
            .set("total", self.total)
            .set("due", self.due)
            .set("missing", self.json());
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
                total: 0,
                due: true,
                all: vec![unknown],
            };
        }
        let total = doc.get_u64("total").and_then(|n| n.try_into().ok());
        Self {
            total: total.unwrap_or_default(),
            due: doc.get_bool("due") != Some(false),
            all,
        }
    }
}

impl Lacks {
    fn of(f: &Failed) -> Self {
        // autorewritten
        let kept = f.left.as_ref().and_then(|l| l.kept.clone());
        Self {
            path: f.late.name.clone(),
            state: match f.late.kind {
                _ if f.is_absent => State::NotInBackup,
                Kind::Opens | Kind::Makes | Kind::Other => State::Incomplete,
                Kind::ReadOnly | Kind::Quota | Kind::Mounts | Kind::Id => State::Inexact,
            },
            at: f.late.at.clone(),
            gone: f.gone(),
            kept_at: f.late.kept_at.clone().filter(|_| kept.is_some()),
            kept,
            text: f.text(),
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

    /// Whether there is no room, it is skipped, the backup hasn't got it, and what is there
    /// of it may go; and the `STATE` for its undoing.
    #[test]
    fn what_a_failure_means() {
        // autorewritten
        let (no, yes) = (false, true);
        let (full, quota) = ("x: No space left on device (28)", "Disk quota exceeded");
        for (kind, why, status, is, state) in [
            (Makes, "a quota", 1, [no, no, no, yes], None),
            (Makes, full, 1, [yes, no, no, yes], Some("no-room")),
            (Makes, quota, 1, [yes, no, no, yes], Some("no-room")),
            (Makes, "x", 28, [yes, yes, no, no], Some("no-room")),
            (Makes, "x", 44, [no, no, yes, no], Some("not-there")),
            (Quota, full, 28, [no, no, no, yes], None),
            (ReadOnly, "x", 44, [no, no, no, yes], None),
        ] {
            let case = format!("{kind:?}, {why}, {status}");
            let (l, status) = (with(makes("a", (1, 1)), |l| l.kind = kind), Some(status));
            let mut r = Run::default();
            r.fail(&l, why, status);
            let f = &r.failed[0];
            let was = [l.is_full(why, status), f.skipped, f.is_absent, f.may_go];
            assert_eq!(was, is, "{case}");
            assert_eq!(f.cause, if is[0] { "no room" } else { why }, "{case}");
            let is_missing = r.turn(&of("a", Mounts)) == Turn::Skip;
            assert_eq!(is_missing, kind == Makes, "{case}");
            assert!(l.may_fail(status), "{case}");
            assert_eq!(live(l).may_fail(status), is[2], "a live one: {case}");
            let next = of("b", Makes);
            let next = [of("b", Quota), live(next.clone()), on_v(next.clone()), next];
            let states = next.map(|l| r.state(&l, &[]));
            let last = is[0].then_some("no-room");
            assert_eq!(states, [None, None, None, last], "{case}");
            let mut env = vec![("A".to_string(), "b".to_string())];
            env.extend(state.map(|s| ("BKO_HOLT_SNAPSHOT".into(), s.into())));
            assert_eq!(r.owed()[0].1.env, env, "{case}");
        }
        assert!(live(of("a", Id)).may_fail(Some(1)));
        assert_eq!(FREE, "free", "as btrfs-snapshots.md tells the user");
        assert_eq!(cause("\n sh ended:"), "sh ended");
        assert_eq!(cause("sh ended:\n\n one \n two \n"), "two");
        assert_eq!(cause("sh failed (exit status: 1): full: "), "full");
        assert_eq!(cause("sh failed (1): full:\none\ntwo"), "full: two");
        assert_eq!(cause("sh (1): full\none"), "one");
    }

    /// Without room for a live one, L, the others go, the oldest first; but not what L is
    /// made from ("base", as "lost" isn't there) or clones from.
    #[test]
    fn what_goes_for_the_live_system() {
        // autorewritten
        let l = with(live(of("l", Makes)), |l| {
            l.bases = ["lost", "base", "base2"].map(String::from).into();
            l.clones = Some("clone".into());
        });
        // (Those that are made from "b" aren't the live system's, or not made here.)
        let b = with(l.clone(), |l| l.bases = vec!["b".into()]);
        let flag = with(b.clone(), |l| l.kind = ReadOnly);
        let old = with(b.clone(), |l| l.is_live = false);
        // (The first step to come counts, and the last.)
        let first = with(l.clone(), |l| l.clones = None);
        let last = with(l.clone(), |l| l.bases = vec!["other".into()]);
        let rest = [first, flag, old, on_v(b), last];
        let rest = rest.map(|l| with(Cmd::default(), |c| c.late = Some(l)));
        let mut r = Run::default();
        r.done(&live(makes("root", (0, 0))));
        r.done(&of("flag", ReadOnly));
        r.done(&on_v(makes("a", (0, 0))));
        let made = [("clone", 1), ("base", 2), ("base2", 7), ("whole", 4)];
        let more = [("b", 6), ("a", 6), ("dropped", 0)];
        for (name, id) in made.into_iter().chain(more) {
            r.done(&makes(name, (id, 9 - id)));
        }
        r.fail(&live(makes("root", (0, 0))), "why", Some(1));
        r.fail(&of("flag", ReadOnly), "why", Some(1));
        r.fail(&makes("absent", (0, 0)), "why", Some(44));
        r.fail(&makes("kept", (8, 8)), "why", Some(1));
        r.fail(&makes("dropped", (0, 0)), "why", Some(1));
        r.dropped();
        r.fail(&makes("lost", (3, 6)), "why", Some(1));
        let mut went = Vec::new();
        while let Some(old) = r.oldest("u", &rest).filter(|_| went.len() < 9) {
            let name = old.name.clone().unwrap();
            let ends = [("whole", 45), ("a", 1), ("kept", 45)];
            let status = ends.iter().find(|(n, _)| *n == name).map(|(_, s)| *s);
            assert_eq!(r.gone(&old, status, &l), status != Some(45), "{name}");
            went.push(name);
        }
        let left = r.oldest("v", &[]).and_then(|l| l.name);
        assert_eq!(left.as_deref(), Some("a"), "that of the other btrfs");
        assert_eq!(went, ["lost", "whole", "a", "b", "base2", "kept"]);
        let texts: Vec<_> = r.failed.iter().skip(5).map(Failed::text).collect();
        let why = "deleted again, as l, which the live system needs, had no room";
        let all = format!(
            "lost: failed: why; {why}\na: skipped, no room: to be {why}, but that failed\nb: skipped, no room: {why}\nbase2: skipped, no room: {why}"
        );
        assert_eq!(texts.join("\n"), all);
        let states = ["new", "base", "clone"].map(|n| r.state(&of(n, Makes), &rest));
        assert_eq!(states, [Some(NO_ROOM), None, None]);
        let advice = "it doesn't fit, not even without the snapshots lost, a, b, base2: delete some of the old snapshots that this run didn't make, by hand (whole, kept), and run the restore stage again, or use a bigger disk";
        assert_eq!(r.advice(&l, "x", Some(28)), advice);
        let other = r.advice(&on_v(l.clone()), "x", Some(28));
        assert_eq!(other, "it doesn't fit: use a bigger disk");
        assert_eq!(r.advice(&l, "x", Some(1)), AGAIN);
        // The undoing, once: those with an ID of fstab's first.
        (6..8).for_each(|n| r.failed[n].late.is_by_id = true);
        let owed: Vec<_> = r.owed().into_iter().map(|(n, _)| n).collect();
        assert_eq!(owed, [6, 7, 0, 2, 4, 8, 5, 3]);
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
        let m = Missing::of(&all, 5);
        let mark = r#"{"total":5,"due":false,"missing":[{"path":"a \"b\"\n","state":"incomplete","at":"/s/a","gone":["/s/info.xml"],"kept_as":"k","kept_at":"/k","text":"a \"b\"\n: failed: why; what could be restored is in k; deleted beside it, so that snapper doesn't list it: /s/info.xml"},{"path":"c","state":"inexact","at":null,"gone":[],"kept_as":null,"kept_at":null,"text":"c: restored, but its quota isn't as it was: why"},{"path":"d","state":"not-in-backup","at":null,"gone":[],"kept_as":null,"kept_at":null,"text":"d: the backup hasn't got it"}]}"#;
        assert_eq!(m.mark(), format!("{mark}\n"));
        assert_eq!(Missing::read(&m.mark()), m);
        let due = with(m, |m| m.due = true);
        assert_eq!(Missing::read(&due.mark()), due);
        for bad in ["", "{", "[]", r#"{"total": 5, "missing": []}"#] {
            let m = Missing::read(bad);
            assert!(m.due && m.total == 0, "{bad}: {m:?}");
            assert_eq!(m.text(), "a step after its btrfs snapshots failed", "{bad}");
            assert_eq!(m.all[0].text, "which ones can't be read any more", "{bad}");
        }
        let odd = Missing::read(r#"{"missing":[7,{"path":"a","state":"?","gone":[7,"x"]}]}"#);
        let a = |x: &mut Lacks| (x.path, x.gone) = (Some("a".into()), vec!["x".into()]);
        let all = [Lacks::default(), with(Lacks::default(), a)];
        assert_eq!((odd.total, odd.due, &*odd.all), (0, true, &all[..]));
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
            Missing::of(&names.chars().map(one).collect::<Vec<_>>(), total)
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
        let state = |kind| Missing::of(&[failed(&of("a", kind), 1)], 1).all[0].state;
        assert_eq!([Makes, Other].map(state), [State::Incomplete; 2]);
        let states = [ReadOnly, Quota, Mounts, Id].map(state);
        assert_eq!(states, [State::Inexact; 4]);
    }
}
