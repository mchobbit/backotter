//! The steps of the restore stage that make a btrfs's snapshots, once the live
//! system is restored (docs/design/btrfs-snapshots.md, "When a snapshot
//! fails").  One that fails doesn't end the stage: its snapshot is put aside
//! or deleted, the others are made, and the boot stage still makes the live
//! system start.  The run names each such snapshot as it fails and again at its
//! end, and ends with exit status 7 (`EXIT_SNAPSHOTS`).  Where the snapshot is a
//! part of the live system (`Late::is_live`), or the step has no such mark
//! (`Cmd::late`), its failure ends the stage, as any other's.  Only that the
//! backup hasn't got the snapshot never does: that is said, and a live one is left
//! empty.
//!
//! Without room for one, no other is made on that btrfs: the boot stage needs
//! some, and what is there of a snapshot that lacks files is of no use.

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
    #[default]
    Other,
}

/// Whose a step after the live system's restore is, of the btrfs's with the
/// UUID `fs`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Late {
    pub fs: String,
    /// The snapshot's path from the top level; None: the step is for all of
    /// them.
    pub name: Option<String>,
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
    /// Run when it fails (`Kind::Makes`): puts what was made of the snapshot
    /// aside, or deletes it where `STATE` is set (load/snapshots.rs).
    pub undo: Option<Box<Cmd>>,
}

impl Late {
    /// Whether the stage goes on where the step ends with the exit status STATUS.
    pub fn may_fail(&self, status: Option<i32>) -> bool {
        !self.is_live || self.kind == Kind::Makes && status == Some(EXIT_NOT_THERE)
    }

    /// What failed with the step, where that ends the stage: what the live system
    /// lacks then.
    pub fn lacks(&self) -> Option<String> {
        let name = self.name.as_ref().filter(|_| self.is_live)?;
        let line = self.line.as_ref().map(|(sub, at)| {
            let what = if sub == name { "it" } else { sub };
            format!(", as fstab mounts {what} at {at} without nofail or noauto")
        });
        let how = if self.kind == Kind::Makes {
            "couldn't be restored"
        } else {
            "isn't as it was"
        };
        Some(format!(
            "the btrfs snapshot {name} {how}, and is a part of the live system{}",
            line.unwrap_or_default()
        ))
    }
}

/// The variable that tells a snapshot's steps, and the undoing, that there is no
/// room (`NO_ROOM`) or that the backup hasn't got the snapshot (`NOT_THERE`).
pub const STATE: &str = "BKO_HOLT_SNAPSHOT";
pub const NO_ROOM: &str = "no-room";
pub const NOT_THERE: &str = "not-there";

/// The exit status of a step that `NO_ROOM` kept from making its snapshot, and
/// of one that found that the backup hasn't got it.
pub const EXIT_NO_ROOM: i32 = 28;
pub const EXIT_NOT_THERE: i32 = 44;

/// A snapshot that a run didn't make, or didn't finish; without a name,
/// something of all of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Failed {
    pub fs: String,
    pub name: Option<String>,
    /// As `Late` has them.
    pub at: Option<String>,
    pub beside: Vec<String>,
    pub kept_at: Option<String>,
    pub mounted: bool,
    pub kind: Kind,
    /// Not begun, for want of room or of the btrfs's top level.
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
        let Self { cause, .. } = self;
        let Some(name) = &self.name else {
            return format!("the btrfs {}, after its snapshots: {cause}", self.fs);
        };
        let place = self.at.as_deref().unwrap_or_default();
        let lacks = match self.kind {
            Kind::ReadOnly => "it isn't read-only".to_string(),
            Kind::Quota => "its quota isn't as it was".into(),
            Kind::Mounts => format!("it isn't mounted at {place}"),
            _ => {
                let how = if self.is_absent {
                    "the backup hasn't got it".to_string()
                } else if self.skipped {
                    format!("skipped, {cause}")
                } else {
                    format!("failed: {cause}")
                };
                let mut all = vec![format!("{name}: {how}")];
                all.extend(self.what_is_left());
                return all.join("; ");
            }
        };
        format!("{name}: restored, but {lacks}: {cause}")
    }

    fn what_is_left(&self) -> Vec<String> {
        let why = self.stays.iter();
        let mut out: Vec<String> = why
            .map(|w| format!("what was made of it may still be there, and is NOT complete ({w})"))
            .collect();
        let Some(l) = &self.left else { return out };
        if let Some(k) = &l.kept {
            out.push(if l.is_whole {
                format!("it is complete, but could only be left as {k}")
            } else {
                format!("what could be restored is in {k}")
            });
        }
        if l.is_old {
            out.push(
                "what an earlier restore left there is still in its place, and may not be complete"
                    .into(),
            );
        }
        if l.is_empty {
            out.push(match &self.at {
                Some(place) if self.mounted => format!("{place} is empty"),
                _ => "an empty subvolume is in its place".into(),
            });
        }
        if !l.gone.is_empty() {
            let gone = self.gone().join(", ");
            out.push(if l.gone[0] == "info.json" {
                format!("deleted beside it, so that Timeshift doesn't list it: {gone}")
            } else {
                format!("deleted beside it, so that snapper doesn't list it: {gone}")
            });
        }
        if l.is_listed {
            out.push("Timeshift still lists that snapshot, for its other subvolume".into());
        }
        out.extend(l.wrong.iter().cloned());
        out
    }

    /// The files beside it that were deleted: by their places in the restored
    /// tree, where that shows them.
    fn gone(&self) -> Vec<String> {
        let names = self.left.iter().flat_map(|l| &l.gone);
        let place = |n: &String| {
            let mut all = self.beside.iter();
            all.find(|b| b.rsplit('/').next() == Some(n))
                .unwrap_or(n)
                .clone()
        };
        names.map(place).collect()
    }
}

/// How a run's snapshots went.
#[derive(Debug, Default)]
pub struct Run {
    pub failed: Vec<Failed>,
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

impl Run {
    fn is_missing(&self, l: &Late) -> bool {
        let mut failed = self.failed.iter();
        l.name.is_some()
            && failed.any(|f| f.kind == Kind::Makes && f.fs == l.fs && f.name == l.name)
    }

    pub fn turn(&self, l: &Late) -> Turn {
        if self.is_missing(l) {
            Turn::Skip
        } else if self.shut.contains(&l.fs) {
            match l.name {
                Some(_) => Turn::Fail("its btrfs's top level couldn't be mounted".into()),
                None => Turn::Skip,
            }
        } else {
            Turn::Run
        }
    }

    /// The value of `STATE` for a step of L that makes its snapshot, where the
    /// btrfs has no room for another: what is whole already stays, and the rest
    /// ends with `EXIT_NO_ROOM`.  (The reserve that boot needs goes in here,
    /// docs/design/backup-all-snapshots.md, "The reserve": a btrfs below it is
    /// full before an archiver says so.)
    pub fn state(&self, l: &Late) -> Option<&'static str> {
        let is_late = l.kind == Kind::Makes && !l.is_live;
        (is_late && self.full.contains(&l.fs)).then_some(NO_ROOM)
    }

    /// The step L failed with the text WHY and the exit status STATUS: the
    /// value of `STATE` for undoing it.
    pub fn fail(&mut self, l: &Late, why: &str, status: Option<i32>) -> Option<&'static str> {
        let makes = l.kind == Kind::Makes;
        let is_absent = makes && status == Some(EXIT_NOT_THERE);
        let skipped = makes && status == Some(EXIT_NO_ROOM);
        let is_full = makes && (skipped || no_space(why).is_some());
        if is_full {
            self.full.insert(l.fs.clone());
        }
        if l.kind == Kind::Opens {
            self.shut.insert(l.fs.clone());
        } else {
            self.failed.push(Failed {
                fs: l.fs.clone(),
                name: l.name.clone(),
                at: l.at.clone(),
                beside: l.beside.clone(),
                kept_at: l.kept_at.clone(),
                mounted: l.mounted,
                kind: l.kind,
                is_absent,
                skipped: skipped || self.shut.contains(&l.fs),
                cause: if is_full {
                    "no room".into()
                } else {
                    cause(why)
                },
                ..Failed::default()
            });
        }
        is_absent
            .then_some(NOT_THERE)
            .or(is_full.then_some(NO_ROOM))
    }

    /// Whether what a step made can be undone: the top level is mounted.
    pub fn can_undo(&self, l: &Late) -> bool {
        !self.shut.contains(&l.fs)
    }

    /// The undoing for the last that failed: what it LEFT, and why it failed
    /// itself.  What the backup hasn't got is a failure, if that is.  Whether the
    /// step it was for is none.
    pub fn undone(&mut self, left: Option<Left>, why: Option<&str>) -> bool {
        let Some(f) = self.failed.last_mut() else {
            return false;
        };
        f.stays = why.map(cause);
        f.left = left;
        let is_wrong = f.left.as_ref().is_none_or(|l| !l.wrong.is_empty());
        if f.is_absent && (is_wrong || f.stays.is_some()) {
            f.is_absent = false;
            f.cause = "the backup hasn't got it".into();
        }
        f.is_absent
    }
}

/// Of what `Lacks::kept` names.
pub const HOW_KEPT: &str = "A name that starts with .bko-holt-unfinished is in the top level of the btrfs: if the system doesn't show that, mount the btrfs with -o subvolid=5.  It takes up space.  You may delete it, with btrfs subvolume delete.";

/// WHY, a step's failure, on one line: the last it said; how it ended, if it
/// said nothing.
fn cause(why: &str) -> String {
    let mut lines = why.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default().trim_end_matches(':');
    // (`PROGRAM failed (exit status: 1): ` says nothing to who reads it.)
    let said = first
        .split_once("): ")
        .filter(|(a, _)| a.contains(" failed ("));
    match (said, lines.next_back()) {
        (Some((_, said)), Some(last)) => format!("{said}: {last}"),
        (Some((_, said)), None) => said.to_string(),
        (None, Some(last)) => last.to_string(),
        (None, None) => first.to_string(),
    }
}

/// What ERR, a command's standard error, says of a full filesystem or quota.
pub fn no_space(err: &str) -> Option<&'static str> {
    ["No space left on device", "Disk quota exceeded"]
        .into_iter()
        .find(|x| err.contains(x))
}

/// The snapshots that the last restore onto these targets didn't make, or not
/// wholly, and those that its backup hasn't got, as
/// `RUN_DIR/snapshots.failed` keeps them after the text that names the backup
/// and the targets (`status::restore_mark_text`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Missing {
    /// Of how many.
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
    /// Only its read-only flag, its quota or its mount.
    Inexact,
    /// The backup hasn't got it: nothing to try again.
    NotInBackup,
}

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
        let kept = |f: &Failed| f.left.as_ref().and_then(|l| l.kept.clone());
        let one = |f: &Failed| Lacks {
            path: f.name.clone(),
            state: match f.kind {
                _ if f.is_absent => State::NotInBackup,
                Kind::Opens | Kind::Makes | Kind::Other => State::Incomplete,
                Kind::ReadOnly | Kind::Quota | Kind::Mounts => State::Inexact,
            },
            at: f.at.clone(),
            gone: f.gone(),
            kept: kept(f),
            kept_at: kept(f).and(f.kept_at.clone()),
            text: f.text(),
        };
        let all = failed.iter().map(one).collect();
        Self {
            total,
            due: false,
            all,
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
        let mut out: Vec<&str> = Vec::new();
        for n in self.failed().filter_map(|x| x.path.as_deref()) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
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
        let names = self.names().join(", ");
        let mut out = Vec::new();
        if self.is_failure() {
            let colon = if names.is_empty() { "" } else { ": " };
            out.push(format!("{}{colon}{names}", self.count()));
        }
        let absent: Vec<&str> = self.absent().filter_map(|x| x.path.as_deref()).collect();
        if !absent.is_empty() {
            let s = if absent.len() == 1 { "" } else { "s" };
            out.push(format!(
                "the backup hasn't got the btrfs snapshot{s} {}",
                absent.join(", ")
            ));
        }
        out.join("; ")
    }

    /// As the `failed` event has them.
    pub fn json(&self) -> Vec<Value> {
        self.all.iter().map(Lacks::json).collect()
    }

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
        let v = crate::json::parse(text).ok();
        let list = v
            .as_ref()
            .and_then(|v| v.get("missing"))
            .and_then(Value::as_array);
        let all: Vec<_> = list.into_iter().flatten().map(Lacks::read).collect();
        let Some(v) = v.filter(|_| !all.is_empty()) else {
            return Self {
                due: true,
                all: vec![Lacks {
                    text: "which ones can't be read any more".into(),
                    ..Lacks::default()
                }],
                ..Self::default()
            };
        };
        let total = v.get("total").and_then(Value::as_u64).unwrap_or(0);
        Self {
            total: usize::try_from(total).unwrap_or(0),
            due: v.get("due").and_then(Value::as_bool) != Some(false),
            all,
        }
    }
}

impl Lacks {
    fn json(&self) -> Value {
        let state = STATES.iter().find(|(s, _)| *s == self.state);
        Obj::new()
            .set("path", self.path.clone())
            .set("state", state.map(|(_, w)| *w))
            .set("at", self.at.clone())
            .set("gone", self.gone.clone())
            .set("kept_as", self.kept.clone())
            .set("kept_at", self.kept_at.clone())
            .set("text", self.text.clone())
            .build()
    }

    fn read(x: &Value) -> Self {
        let s = |k: &str| x.get_str(k).map(str::to_string);
        let state = STATES.iter().find(|(_, w)| x.get_str("state") == Some(w));
        let gone = x
            .get("gone")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        Self {
            path: s("path"),
            state: state.map(|(s, _)| *s).unwrap_or_default(),
            at: s("at"),
            gone: gone.filter_map(Value::as_str).map(str::to_string).collect(),
            kept: s("kept_as"),
            kept_at: s("kept_at"),
            text: s("text").unwrap_or_default(),
        }
    }
}
