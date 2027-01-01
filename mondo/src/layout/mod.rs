//! `bko-mondo layout`: from a Mondo backup's records to a layout for
//! `bko-holt load`.  The design: docs/design/mondo-layout.md.
//!
//! Two halves meet here.  `facts` reads the backup and knows nothing of
//! layouts; `make` decides and knows nothing of bytes; `verify` looks at the
//! finished layout and knows nothing of either.  This file and the types that
//! `Facts` is made of are shared: a change to them is agreed on first.

// The backup: records, log and files, and every parser.
pub mod conf;
pub mod facts;
pub mod fdisk;
pub mod gather;
pub mod grubcfg;
pub mod logfile;
pub mod lvm;
pub mod mountlist;
pub mod names;
pub mod parttypes;
pub mod tables;
pub(crate) mod twice;

// The layout: deciding, checking, showing, accepting.
pub mod accept;
pub mod assemble;
pub mod boot;
pub mod btrfs;
pub mod disks;
pub mod file;
pub mod flow;
pub mod fs;
pub mod grade;
pub mod homes;
pub mod left;
pub mod make;
pub mod mkfs;
pub mod nolog;
pub mod refs;
pub mod refuse;
pub mod room;
pub mod run;
pub mod show;
pub mod signs;
pub mod system;
pub mod unknown;
pub mod verify;
pub mod volumes;

// For the tests alone: what they share, and those that need more than one module.
#[cfg(test)]
mod breaks;
#[cfg(test)]
mod chance;
#[cfg(test)]
pub(crate) mod judge;
#[cfg(test)]
mod levels;
#[cfg(test)]
#[path = "../../tests/model.rs"]
mod model;
#[cfg(test)]
mod silent;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod whole;

pub use facts::Facts;
pub use names::Names;

use crate::entry::show as shown;
use crate::json::Value;
use crate::report::Refusal;
use std::collections::BTreeMap;

/// A small file of the backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Small {
    Bytes(Vec<u8>),
    /// In no file list.
    Absent,
    /// Listed, but damaged, too long, or not a regular file: why.
    Unreadable(String),
}

/// A line some parser can't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotUnderstood {
    /// `/etc/fstab`, `the log's fdisk section`.
    pub what: String,
    /// From 1; 0 for the whole.
    pub line: u32,
    pub text: String,
}

/// One source of the backup.  Reading never refuses: whoever needs a value
/// decides what it means that its source is bad.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Found<T> {
    Here(T),
    #[default]
    Absent,
    Bad(Bad),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bad {
    NotUnderstood(NotUnderstood),
    /// Damaged, too long, cut off, or there twice and different.
    Unreadable {
        what: String,
        why: String,
    },
}

impl<T> Found<T> {
    /// What was read; `None` also for a bad source.
    pub fn here(&self) -> Option<&T> {
        match self {
            Self::Here(v) => Some(v),
            Self::Absent | Self::Bad(_) => None,
        }
    }

    /// For a source that can't be done without if it is there: `None` is
    /// only for one that isn't.
    ///
    /// # Errors
    ///
    /// It is there and bad: `not_understood` or `unreadable`.
    pub fn needed(&self) -> Result<Option<&T>, Refusal> {
        match self {
            Self::Here(v) => Ok(Some(v)),
            Self::Absent => Ok(None),
            Self::Bad(b) => Err(b.clone().into()),
        }
    }
}

/// Something the user is told and needn't accept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub code: &'static str,
    pub text: String,
}

/// Where a value of the layout is from, the most trusted first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whence {
    Record,
    File,
    Log,
    Derived,
    Default,
    User,
}

/// Where the value at `path` is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// A JSON pointer, as every `path` here.
    pub path: String,
    pub from: Whence,
    pub source: String,
    pub checked_by: Vec<&'static str>,
}

/// Why a point is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    Guess,
    LeftOut,
    /// A `--set` against what the backup says.
    Answer,
    /// Nobody has restored this system from a Mondo backup yet.
    Unproven,
    /// No value of the layout's: something that may go wrong with the right ones.
    Possible,
}

/// What a wrong guess leads to, the worst first: `Ord` goes by this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// The restore can stop, with the disks already erased.
    Stop,
    /// The restored system may not start.
    Start,
    /// Something is gone or unprotected.
    Loss,
    Differs,
}

impl Level {
    /// The worst first, as the page has them.
    pub const ALL: [Self; 4] = [Self::Stop, Self::Start, Self::Loss, Self::Differs];

    /// The layout's word for it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Start => "start",
            Self::Loss => "loss",
            Self::Differs => "differs",
        }
    }

    /// The line above its open points on the page.
    pub const fn heading(self) -> &'static str {
        // autorewritten
        match self {
            Self::Stop => {
                "If one of these is wrong, the restore can stop halfway, with the disks already \
                 erased:"
            }
            Self::Start => "If one of these is wrong, the restored system may not start:",
            Self::Loss => "These will be gone or unprotected after the restore:",
            Self::Differs => "These may differ from the old machine:",
        }
    }
}

/// Something the user has to accept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub code: &'static str,
    pub level: Level,
    pub kind: OpenKind,
    pub paths: Vec<String>,
    pub from: Whence,
    pub source: String,
    pub what: String,
    pub why: String,
    pub risk: String,
    /// `NAME=VALUE` for `--set`: the value that was used, or of two the other.
    pub change: Vec<String>,
}

/// `--set NAME=VALUE`, checked for form alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answers(pub BTreeMap<String, String>);

/// A value that isn't as the backup gives it.  `None`: not there.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub path: String,
    /// In the layout made from the backup.
    pub made: Option<Value>,
    /// In the user's file.
    pub file: Option<Value>,
}

/// Why there is no layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub why: Refusal,
    /// With `needs_answer`.
    pub needs: Vec<Need>,
    /// With `self_check` and `layout_bad`.
    pub faults: Vec<Fault>,
}

impl From<Refusal> for Stop {
    fn from(why: Refusal) -> Self {
        Self {
            why,
            needs: Vec::new(),
            faults: Vec::new(),
        }
    }
}

/// A value only the user can give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    /// For `--set`.
    pub name: String,
    pub why: String,
    pub offer: Option<String>,
}

/// What is wrong with a layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub path: String,
    pub text: String,
}

impl From<NotUnderstood> for Refusal {
    fn from(n: NotUnderstood) -> Self {
        let (what, text) = (n.what, shown(n.text.as_bytes()));
        let text = match n.line {
            0 => format!("{what} isn't understood: {text}"),
            line => format!("{what}, line {line} isn't understood: {text}"),
        };
        Self::new("not_understood", text)
    }
}

impl From<Bad> for Refusal {
    fn from(b: Bad) -> Self {
        match b {
            Bad::NotUnderstood(n) => n.into(),
            Bad::Unreadable { what, why } => Self::new(
                "unreadable",
                format!("{what} is in the backup but can't be read: {why}"),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Bad, Found, Level, NotUnderstood, Stop};
    use crate::report::Refusal;

    fn not_understood(line: u32, text: &str) -> Bad {
        Bad::NotUnderstood(NotUnderstood {
            what: "/etc/fstab".into(),
            line,
            text: text.into(),
        })
    }

    fn unreadable() -> Bad {
        Bad::Unreadable {
            what: "/etc/crypttab".into(),
            why: "set 3 is damaged".into(),
        }
    }

    #[test]
    fn a_bad_source_is_never_taken_for_one_that_is_not_there() {
        // autorewritten
        let here = Found::Here(1);
        assert_eq!(here.here(), Some(&1));
        assert_eq!(here.needed(), Ok(Some(&1)));

        let absent = Found::<u8>::default();
        assert_eq!(absent, Found::Absent);
        assert_eq!(absent.here(), None);
        assert_eq!(absent.needed(), Ok(None));

        for bad in [not_understood(3, "x"), unreadable()] {
            let found = Found::<u8>::Bad(bad.clone());
            assert_eq!(found.here(), None);
            assert_eq!(found.needed(), Err(bad.into()));
        }
    }

    #[test]
    fn a_refusal_names_the_source_and_what_is_wrong_with_it() {
        // autorewritten
        let is = |bad: Bad, code: &'static str, text: &str| {
            assert_eq!(Refusal::from(bad), Refusal::new(code, text));
        };
        is(
            not_understood(3, "a b"),
            "not_understood",
            "/etc/fstab, line 3 isn't understood: a b",
        );
        // Line 0 is the whole source.
        is(
            not_understood(0, "a b"),
            "not_understood",
            "/etc/fstab isn't understood: a b",
        );
        // The backup's text can't reach the terminal as an escape sequence.
        is(
            not_understood(1, "a\x1b[2J\\b"),
            "not_understood",
            r"/etc/fstab, line 1 isn't understood: a\033[2J\\b",
        );
        is(
            unreadable(),
            "unreadable",
            "/etc/crypttab is in the backup but can't be read: set 3 is damaged",
        );
    }

    #[test]
    fn the_levels_go_from_the_worst_to_the_least() {
        // autorewritten
        assert!(Level::ALL.is_sorted_by(|a, b| a < b));
        assert_eq!(
            Level::ALL.map(|l| (l, l.name(), l.heading())),
            [
                (
                    Level::Stop,
                    "stop",
                    "If one of these is wrong, the restore can stop halfway, with the disks \
                     already erased:",
                ),
                (
                    Level::Start,
                    "start",
                    "If one of these is wrong, the restored system may not start:",
                ),
                (
                    Level::Loss,
                    "loss",
                    "These will be gone or unprotected after the restore:",
                ),
                (
                    Level::Differs,
                    "differs",
                    "These may differ from the old machine:",
                ),
            ]
        );
    }

    #[test]
    fn a_refusal_alone_stops_with_no_needs_and_no_faults() {
        let why = Refusal::new("arch", "the system isn't x86-64");
        let stop = Stop {
            why: why.clone(),
            needs: vec![],
            faults: vec![],
        };
        assert_eq!(Stop::from(why), stop);
    }
}
