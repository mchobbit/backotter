//! The steps of the restore stage that make a btrfs's snapshots, once the live
//! system is restored (docs/design/btrfs-snapshots.md, "When a snapshot
//! fails").  One that fails doesn't end the stage: what was made of its
//! snapshot is taken away, the others are made, and the boot stage still makes
//! the live system start.  The run names each such snapshot as it fails and
//! again at its end, and ends with exit status 1.  A step without this mark
//! (`Cmd::late`) is the live system's: its failure ends the stage, as any
//! other's.
//!
//! Without room for one, no other is made: the boot stage needs some, and what
//! is there of a snapshot that lacks files is of no use.

use super::commands::Cmd;
use std::collections::BTreeSet;

/// Whose a step after the live system's restore is, of the btrfs's with the
/// UUID `fs`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Late {
    pub fs: String,
    /// The snapshot's path from the top level; None: the step is for all of
    /// them.
    pub name: Option<String>,
    /// Where the restored system mounts it.
    pub at: Option<String>,
    /// It makes the snapshot, or fills it: not one that sets something of a
    /// snapshot that is made already.
    pub makes: bool,
    /// None of the btrfs's snapshots can be made without it.
    pub opens: bool,
    /// Run when it fails: what takes away what was made of the snapshot.
    pub undo: Option<Box<Cmd>>,
}

/// A snapshot that a run didn't make, or something of all of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Failed {
    pub fs: String,
    pub name: Option<String>,
    pub at: Option<String>,
    pub why: String,
    /// What was made of it couldn't be taken away.
    pub is_there: bool,
}

impl Failed {
    /// On one line, for the end of the run.
    pub fn text(&self) -> String {
        let why = self
            .why
            .lines()
            .next()
            .unwrap_or_default()
            .trim_end_matches(':');
        match (&self.name, &self.at) {
            (Some(n), _) if self.is_there => format!(
                "the btrfs snapshot {n} is NOT restored, and what is there of it is NOT complete and must be deleted: {why}"
            ),
            (Some(n), Some(at)) => {
                format!("the btrfs snapshot {n} is NOT restored, and {at} is empty: {why}")
            }
            (Some(n), None) => format!("the btrfs snapshot {n} is NOT restored: {why}"),
            (None, _) => format!("the snapshots of the btrfs {}: {why}", self.fs),
        }
    }
}

/// How a run's snapshots went.
#[derive(Debug, Default)]
pub struct Run {
    pub failed: Vec<Failed>,
    /// One found no room.
    no_space: bool,
    /// The btrfs's whose top level isn't mounted.
    shut: BTreeSet<String>,
}

/// What becomes of a step.
#[derive(Debug, PartialEq)]
pub enum Turn {
    Run,
    /// Its snapshot failed before.
    Skip,
    /// Its snapshot isn't made, for this reason.
    Fail(String),
}

impl Run {
    fn is_failed(&self, l: &Late) -> bool {
        l.name.is_some() && self.failed.iter().any(|f| f.fs == l.fs && f.name == l.name)
    }

    pub fn turn(&self, l: &Late) -> Turn {
        if self.is_failed(l) {
            Turn::Skip
        } else if self.shut.contains(&l.fs) {
            match l.name {
                Some(_) => Turn::Fail("its btrfs's top level couldn't be mounted".into()),
                None => Turn::Skip,
            }
        } else if self.no_space && l.makes {
            Turn::Fail("not made, as there was no room for one before it".into())
        } else {
            Turn::Run
        }
    }

    /// The step L failed with the text WHY; the command that then takes away
    /// what was made of its snapshot.
    pub fn fail<'a>(&mut self, l: &'a Late, why: &str) -> Option<&'a Cmd> {
        self.no_space |= is_no_space(why);
        if l.opens {
            self.shut.insert(l.fs.clone());
        } else {
            self.failed.push(Failed {
                fs: l.fs.clone(),
                name: l.name.clone(),
                at: l.at.clone(),
                why: why.to_string(),
                is_there: false,
            });
        }
        let undo = l.undo.as_deref();
        undo.filter(|_| !self.shut.contains(&l.fs))
    }

    /// What was made of the last one couldn't be taken away: WHY.
    pub fn not_taken_away(&mut self, why: &str) {
        if let Some(f) = self.failed.last_mut() {
            f.is_there = true;
            f.why = format!("{} ({})", f.why.lines().next().unwrap_or_default(), why);
        }
    }

    /// The mark's text: a line for each.
    pub fn mark(&self) -> String {
        self.failed.iter().map(|f| f.text() + "\n").collect()
    }
}

/// What ERR, a command's standard error, says of a full filesystem or quota.
pub fn no_space(err: &str) -> Option<&'static str> {
    ["No space left on device", "Disk quota exceeded"]
        .into_iter()
        .find(|x| err.contains(x))
}

fn is_no_space(why: &str) -> bool {
    no_space(why).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn late(name: Option<&str>, makes: bool) -> Late {
        Late {
            fs: "f".into(),
            name: name.map(str::to_string),
            makes,
            undo: name.map(|n| Box::new(Cmd::new(&["gone", n]))),
            ..Late::default()
        }
    }

    /// A snapshot's later steps aren't run once one failed; another's are.
    #[test]
    fn one_that_failed_is_left() {
        let mut r = Run::default();
        let a = late(Some("a"), true);
        assert_eq!(r.turn(&a), Turn::Run);
        assert_eq!(r.fail(&a, "sh failed").unwrap().argv, ["gone", "a"]);
        assert_eq!(r.turn(&late(Some("a"), false)), Turn::Skip);
        assert_eq!(r.turn(&late(Some("b"), true)), Turn::Run);
        assert_eq!(r.turn(&late(None, false)), Turn::Run);
        assert_eq!(
            r.mark(),
            "the btrfs snapshot a is NOT restored: sh failed\n"
        );
    }

    /// Without room no other is made, but what is made is finished.
    #[test]
    fn no_other_without_room() {
        let mut r = Run::default();
        let why = "sh failed (exit status: 1):\n    a: No space left on device (os error 28)";
        r.fail(&late(Some("a"), true), why);
        assert!(matches!(r.turn(&late(Some("b"), true)), Turn::Fail(x) if x.contains("no room")));
        assert_eq!(r.turn(&late(Some("made"), false)), Turn::Run);
        assert_eq!(r.turn(&late(None, false)), Turn::Run);
    }

    /// Without the top level there is nothing to do, nor to take away.
    #[test]
    fn none_without_the_top_level() {
        let mut r = Run::default();
        let opens = Late {
            opens: true,
            ..late(None, false)
        };
        assert_eq!(r.fail(&opens, "mount failed"), None);
        assert_eq!(r.turn(&late(None, false)), Turn::Skip);
        let b = late(Some("b"), true);
        assert!(matches!(r.turn(&b), Turn::Fail(x) if x.contains("top level")));
        assert_eq!(r.fail(&b, "x"), None);
        assert_eq!(r.failed.len(), 1);
        let other = Late {
            fs: "g".into(),
            ..late(Some("b"), true)
        };
        assert_eq!(r.turn(&other), Turn::Run);
    }

    #[test]
    fn what_is_mounted_is_said() {
        let mut r = Run::default();
        let at = Late {
            at: Some("/mnt/old".into()),
            ..late(Some("t/@"), true)
        };
        r.fail(&at, "rustic-bko failed (exit status: 1):\n    gone");
        assert_eq!(
            r.failed[0].text(),
            "the btrfs snapshot t/@ is NOT restored, and /mnt/old is empty: rustic-bko failed (exit status: 1)"
        );
    }
}
