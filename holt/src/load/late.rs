//! The steps of the restore stage that make a btrfs's snapshots, once the live
//! system is restored (docs/design/btrfs-snapshots.md, "When a snapshot
//! fails").  One that fails doesn't end the stage: its snapshot is put aside
//! or deleted, the others are made, and the boot stage still makes the live
//! system start.  The run names each such snapshot as it fails and again at its
//! end, and ends with exit status 7 (`EXIT_SNAPSHOTS`).  A step without this
//! mark (`Cmd::late`) is the live system's: its failure ends the stage, as any
//! other's.
//!
//! Without room for one, no other is made on that btrfs: the boot stage needs
//! some, and what is there of a snapshot that lacks files is of no use.

use super::commands::Cmd;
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
    /// The restored system mounts it there.
    pub mounted: bool,
    pub kind: Kind,
    /// Run when it fails (`Kind::Makes`): puts what was made of the snapshot
    /// aside, as `kept`, or deletes it where `STATE` is set.
    pub undo: Option<Box<Cmd>>,
    pub kept: Option<String>,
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
    pub mounted: bool,
    pub kind: Kind,
    /// Not begun, for want of room or of the btrfs's top level.
    pub skipped: bool,
    pub cause: String,
    /// The name of what could be restored of it, in the top level.
    pub kept: Option<String>,
    /// Why what was made of it is still in its place.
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
            _ if self.skipped => return format!("{name}: skipped, {cause}"),
            _ => {
                let mut t = format!("{name}: failed: {cause}");
                if let Some(k) = &self.kept {
                    t += &format!("; what could be restored is in {k}");
                }
                if let Some(why) = &self.stays {
                    t += &format!(
                        "; what is there of it is NOT complete and must be deleted ({why})"
                    );
                } else if self.mounted {
                    t += &format!("; {place} is empty");
                }
                return t;
            }
        };
        format!("{name}: restored, but {lacks}: {cause}")
    }
}

/// How a run's snapshots went.
#[derive(Debug, Default)]
pub struct Run {
    pub failed: Vec<Failed>,
    /// Those the backup hasn't got.
    left_out: BTreeSet<(String, String)>,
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
        let Some(name) = &l.name else { return false };
        let mut failed = self.failed.iter();
        failed.any(|f| f.kind == Kind::Makes && f.fs == l.fs && f.name == l.name)
            || self.left_out.contains(&(l.fs.clone(), name.clone()))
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
        (l.kind == Kind::Makes && self.full.contains(&l.fs)).then_some(NO_ROOM)
    }

    /// The step L failed with the text WHY and the exit status STATUS: the
    /// value of `STATE` for undoing it.
    pub fn fail(&mut self, l: &Late, why: &str, status: Option<i32>) -> Option<&'static str> {
        let makes = l.kind == Kind::Makes;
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
                mounted: l.mounted,
                kind: l.kind,
                skipped: skipped || self.shut.contains(&l.fs),
                cause: if is_full {
                    "no room".into()
                } else {
                    cause(why)
                },
                ..Failed::default()
            });
        }
        is_full.then_some(NO_ROOM)
    }

    /// The backup hasn't got the snapshot of L.
    pub fn leave_out(&mut self, l: &Late) {
        let name = l.name.clone().unwrap_or_default();
        self.left_out.insert((l.fs.clone(), name));
    }

    /// Whether what a step made can be undone: the top level is mounted.
    pub fn can_undo(&self, l: &Late) -> bool {
        !self.shut.contains(&l.fs)
    }
}

/// WHY, a step's failure, on one line: how it ended and the last it said.
fn cause(why: &str) -> String {
    let mut lines = why.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default().trim_end_matches(':');
    match lines.next_back() {
        Some(last) => format!("{first}: {last}"),
        None => first.to_string(),
    }
}

/// What ERR, a command's standard error, says of a full filesystem or quota.
pub fn no_space(err: &str) -> Option<&'static str> {
    ["No space left on device", "Disk quota exceeded"]
        .into_iter()
        .find(|x| err.contains(x))
}

/// The snapshots that the last restore onto these targets didn't make, as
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

/// One of them: its path from the top level, where the restored tree should
/// have its files (None: they are there), the files beside it that went with
/// it, and `Failed::text`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Lacks {
    pub path: Option<String>,
    pub at: Option<String>,
    pub gone: Vec<String>,
    pub text: String,
}

impl Missing {
    pub fn of(failed: &[Failed], total: usize) -> Self {
        let one = |f: &Failed| Lacks {
            path: f.name.clone(),
            at: f.at.clone(),
            gone: f.beside.clone(),
            text: f.text(),
        };
        let all = failed.iter().map(one).collect();
        Self {
            total,
            due: false,
            all,
        }
    }

    /// The names, each once.
    pub fn names(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for n in self.all.iter().filter_map(|x| x.path.as_deref()) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }

    /// How many are missing or aren't finished.
    pub fn count(&self) -> String {
        let n = self.names().len();
        match (n, self.total.max(n)) {
            (0, _) => "a step after its btrfs snapshots failed".into(),
            (1, 1) => "its one btrfs snapshot isn't, or not wholly".into(),
            (n, m) => format!("{n} of its {m} btrfs snapshots aren't, or not wholly"),
        }
    }

    /// The same, and which.
    pub fn text(&self) -> String {
        let names = self.names().join(", ");
        format!(
            "{}{}{names}",
            self.count(),
            if names.is_empty() { "" } else { ": " }
        )
    }

    /// As the `failed` event has them.
    pub fn json(&self) -> Vec<Value> {
        let one = |x: &Lacks| {
            Obj::new()
                .set("path", x.path.clone())
                .set("at", x.at.clone())
                .set("gone", x.gone.clone())
                .set("text", x.text.clone())
                .build()
        };
        self.all.iter().map(one).collect()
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
        let bad = || Self {
            due: true,
            all: vec![Lacks {
                text: "which ones can't be read any more".into(),
                ..Lacks::default()
            }],
            ..Self::default()
        };
        let Ok(v) = crate::json::parse(text) else {
            return bad();
        };
        let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).map(str::to_string);
        let gone = |x: &Value| {
            let l = x
                .get("gone")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            l.filter_map(Value::as_str).map(str::to_string).collect()
        };
        let list = v.get("missing").and_then(Value::as_array);
        let all: Vec<_> = list
            .into_iter()
            .flatten()
            .map(|x| Lacks {
                path: s(x, "path"),
                at: s(x, "at"),
                gone: gone(x),
                text: s(x, "text").unwrap_or_default(),
            })
            .collect();
        if all.is_empty() {
            return bad();
        }
        let total = v.get("total").and_then(Value::as_u64).unwrap_or(0);
        Self {
            total: usize::try_from(total).unwrap_or(0),
            due: v.get("due").and_then(Value::as_bool) != Some(false),
            all,
        }
    }
}
