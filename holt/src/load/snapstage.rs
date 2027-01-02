//! What status knows of the snapshots stage, which makes the snapshots that the system
//! starts without (docs/design/live-first.md, 3.4): which are still to be made, and
//! whether the live system is complete.  The lists on the btrfs's tell it (state.rs),
//! after a restart too.

use super::codes::Problem;
use super::commands::Built;
use super::late::{self, Lacks, Late, Missing};
use super::layout::Layout;
use super::snapid::{self, Same};
use super::state::State as List;
use super::status::{self, State};
use super::{Options, Stage};
use crate::sys::Sys;
use std::collections::BTreeSet;

/// Prints the list in the top level of the btrfs on DEV, "" if there is none, and an
/// empty line for anything else of that name.
///
/// DEV may be mounted, or not be since a power cut: nothing is written, not even its
/// journal's end.  The mount is this shell's own, so no stage meets it, and it goes with
/// the shell (hence /run, which is always there).
pub(crate) const PRINT_LIST: &str = r#"mount -n -t btrfs -o ro,subvolid=5,noatime,rescue=nologreplay "$1" /run || exit
f=/run/.bko-holt-state
if [ -L "$f" ]; then echo; elif [ -f "$f" ]; then cat "$f"; elif [ -e "$f" ]; then echo; fi"#;

/// The list on DEV; else why it can't be read, and whether there is one.
fn list_on(dev: &str, sys: &Sys) -> Result<Option<List>, (String, bool)> {
    let said = sys.run_code("unshare", &["-m", "sh", "-c", PRINT_LIST, "sh", dev]);
    match said {
        Some((text, 0)) if text.is_empty() => Ok(None),
        Some((text, 0)) => List::parse(&text).map(Some).ok_or_else(|| {
            let why = format!("{dev}: what is in {} can't be read", super::state::NAME);
            (why, true)
        }),
        _ => Err((format!("{dev}: it can't be mounted to look"), false)),
    }
}

/// What is known of the stage's snapshots.
#[derive(Debug, Default)]
pub(crate) struct Seen {
    total: usize,
    /// This session's stage made them all.
    pub is_done: bool,
    /// The live system is complete, and only the snapshots are still to be made.
    pub is_due: bool,
    /// The same, by the lists alone: the system may have been used since.
    pub is_booted: bool,
    /// Those that a list there doesn't have as whole.
    missing: Vec<Lacks>,
    is_listed: bool,
    /// A list there says so of its own backup's system, this one or another.
    may_be_used: bool,
    /// Why one of the lists can't be read, or that they don't agree.
    pub unseen: Option<String>,
    /// The backup that a list there is of, where that is another one.
    pub other: Option<String>,
    /// What a btrfs of them is in isn't open, or isn't there.
    pub is_closed: bool,
    /// One of them is there, and can't be looked into.
    pub is_unread: bool,
    /// A list is there, of whatever backup, readable or not.
    pub has_list: bool,
    /// Why it isn't known whether it is another one.
    unsure: Option<String>,
}

impl Seen {
    /// None: BUILT's plan has no such stage.  `IS_THERE`: whether a node has the file
    /// system that load makes on it.  `IS_DONE`: this session made all snapshots;
    /// `IS_LIVE`: its restore and boot stages ended; `HAD_NONE`: as its boot stage
    /// ended, it saw that there is no list (`has_none`), and there is none since.
    pub fn of(
        built: &Built,
        is_there: &dyn Fn(&str) -> bool,
        (is_done, is_live, had_none): (bool, bool, bool),
        opts: &Options,
        sys: &Sys,
    ) -> Option<Self> {
        if built.late.is_empty() {
            return None;
        }
        let mut out = Self {
            total: built.late.len(),
            is_done,
            ..Self::default()
        };
        let mut booted = Vec::new();
        let all: BTreeSet<&str> = built.late.iter().map(|l| l.fs.as_str()).collect();
        for fs in all {
            let mut nodes = built.filesystems.iter().filter(|(node, ty, uuid)| {
                let is_it = uuid.as_ref().is_some_and(|u| u.eq_ignore_ascii_case(fs));
                ty == "btrfs" && is_it && is_there(node)
            });
            let closed = || match sys.privileged {
                true => format!("the btrfs {fs} isn't there, or not open"),
                false => "not root, so this can't be seen".into(),
            };
            let node = nodes.next().ok_or_else(|| (closed(), false));
            if node.is_err() && had_none && sys.privileged {
                continue;
            }
            let mut its = built
                .filesystems
                .iter()
                .filter(|x| x.2.as_deref() == Some(fs));
            let is_gone = node.is_err();
            let is_closed =
                is_gone && its.any(|x| !sys.exists(&crate::other::node_path(sys, &x.0)));
            let list = match node.and_then(|(node, ..)| list_on(node, sys)) {
                Ok(Some(list)) => list,
                Ok(None) => continue,
                Err((why, is_list)) => {
                    out.is_closed |= is_closed;
                    out.is_unread |= !is_gone;
                    out.has_list |= is_list;
                    out.unseen = Some(why);
                    continue;
                }
            };
            out.has_list = true;
            // (Without --repo, OPTS name no backup: `status::other_onto`.)
            let is_same = match &opts.repo {
                Some(_) => snapid::same(&list.backup, opts, sys),
                None => Same::Unknown("no --repo to ask".into()),
            };
            match is_same {
                Same::Yes => {}
                Same::No => out.other = Some(list.backup.clone()),
                Same::Unknown(why) => out.unsure = Some(why),
            }
            booted.push(list.booted);
            let is_whole = |l: &Late| list.whole.values().any(|p| Some(p) == l.name.as_ref());
            let missing = built.late.iter().filter(|l| l.fs == fs && !is_whole(l));
            out.missing.extend(missing.map(Lacks::not_made_yet));
        }
        if is_done || out.other.is_some() {
            out.missing.clear();
        }
        out.is_listed = !booted.is_empty();
        out.may_be_used = booted.contains(&true);
        // (One without a list is finished: close deletes them one by one, and restore
        // takes the word out of each before it writes.)
        if out.may_be_used && booted.contains(&false) {
            let why =
                "of the lists on its btrfs's, some say that the system is complete and some don't";
            out.unseen.get_or_insert(why.into());
        }
        let is_told = out.unseen.is_none() && out.other.is_none();
        out.is_booted = is_told && out.may_be_used;
        let is_open = out.other.is_none() && (out.is_listed || out.unseen.is_some());
        out.is_due = !is_done && (out.is_booted || is_live && is_open);
        Some(out)
    }

    /// Whether snapshots may be still to come: a list there isn't ended, or isn't seen.
    pub fn may_be_to_come(&self) -> bool {
        !self.is_done && self.other.is_none() && (self.is_listed || self.unseen.is_some())
    }

    /// Whether a list is there, of the backup asked for as far as can be told.
    pub fn is_listed(&self) -> bool {
        self.is_listed && self.other.is_none()
    }

    /// Whether all was looked into, and there is no list: no snapshot is to come.
    pub fn has_none(&self) -> bool {
        !self.is_listed && self.unseen.is_none()
    }

    /// Whether the lists were all read, are of the backup asked for, and don't say that
    /// the system is complete.
    pub fn is_unsaid(&self) -> bool {
        self.is_listed() && !self.may_be_used && self.unseen.is_none()
    }

    /// What the lists say is older than what this session's load made there.
    pub fn forget(&mut self) {
        self.is_due = false;
        self.is_booted = false;
    }

    /// Why a restore or a boot stage could go over a system that is complete, and in use
    /// since.
    pub fn doubt(&self) -> Option<String> {
        if let Some(of) = &self.other {
            return Some(Self::of_another(of));
        }
        self.unseen.as_ref().map(|why| Self::cant_tell(why))
    }

    /// That the restore there is of OF, another backup than the one asked for.
    pub fn of_another(of: &str) -> String {
        let of = status::short_snapshot(of);
        format!("the restore on these disks is of another backup ({of}), and isn't finished")
    }

    fn cant_tell(why: &str) -> String {
        format!("whether the system there is complete, and in use since, can't be seen: {why}")
    }

    /// Why that can't be told from lists that don't say it (`is_unsaid`): boot's start
    /// takes the word out, and only the snapshots stage writes it.  `IS_BOOT_CUT`: this
    /// session's boot stage did so and didn't end.
    pub fn unsaid(is_boot_cut: bool) -> String {
        Self::cant_tell(if is_boot_cut {
            "this session's boot stage began on it, and didn't end"
        } else {
            "the list of snapshots still to be made doesn't say that it is, as after a copy that was cut short, or after a boot stage with a restart before the snapshots stage"
        })
    }

    /// The same where all was looked into and there is no list: load deletes them once all
    /// snapshots are made.
    pub fn no_list(&self) -> String {
        Self::cant_tell(
            "no list of snapshots still to be made is there, as after a restore that ended, or before a copy began",
        )
    }

    /// What to say while the system is complete and not all its snapshots are made.
    /// HOW: the stages that make them.  `IS_TOLD`: the lists say that it is complete.
    pub fn to_come(&self, how: &str, is_told: bool) -> Option<String> {
        // (Before the stage begins no list says that the system is complete.)
        let until = if is_told {
            ""
        } else {
            "  Do that before you restart this rescue system: after a restart load may not know that the system is complete, and restore it again."
        };
        self.is_due.then(|| {
            format!("The system is complete and can start, but not all its btrfs snapshots are made yet.  To make them: {how}.  Until then quotas may be off, and a read-only subvolume that one of them belongs in may be writable.{until}")
        })
    }

    /// Those that FAILED, by this session's marks, and those still to be made.
    pub fn missing(&self, failed: Option<Missing>) -> Option<Missing> {
        let mut m = failed.unwrap_or_default();
        m.total = self.total;
        let is_new = |x: &&Lacks| m.all.iter().all(|f| f.path != x.path);
        let more: Vec<_> = self.missing.iter().filter(is_new).cloned().collect();
        m.all.extend(more);
        (!m.all.is_empty()).then_some(m)
    }

    /// The stage's row.  MISSING: as `missing` has them; `IS_RESTORED`: the system's
    /// files are in the tree.
    pub fn row(&self, missing: Option<&Missing>, is_restored: bool) -> (State, String) {
        // (A live one that the restore stage named isn't this stage's.)
        let its = missing.map(|m| Missing {
            all: m.all.iter().filter(|x| x.is_late).cloned().collect(),
            ..*m
        });
        let missing = its.as_ref();
        let names = missing.map(Missing::names).unwrap_or_default();
        let is_new = |x: &Lacks| x.state == late::State::NotMadeYet;
        let none_made =
            names.len() == self.total && missing.is_some_and(|m| m.failed().all(is_new));
        let (state, mut why) = if self.is_done {
            return (State::Done, String::new());
        } else if let Some(other) = &self.other {
            let why = format!("those there are of the restore of another backup, {other}");
            (State::NotDone, why)
        } else if none_made {
            (
                State::NotDone,
                format!("not made yet: {}", names.join(", ")),
            )
        } else if !names.is_empty() {
            let (n, m) = (names.len(), self.total);
            let why = format!("{n} of {m} missing or not complete: {}", names.join(", "));
            (State::Partly, why)
        } else if let Some(why) = &self.unseen {
            return (State::Unknown, why.clone());
        } else if self.is_listed {
            (
                State::Partly,
                "all are there, but the stage didn't end".into(),
            )
        } else if is_restored {
            return (State::Done, "nothing there says that one is missing".into());
        } else {
            return (State::NotDone, String::new());
        };
        if let Some(unsure) = &self.unsure {
            why += &format!("; whether they are of this backup isn't known: {unsure}");
        }
        (state, why)
    }
}

/// Why the restored system's file systems can't be mounted: it was started since, and
/// hibernates.  It goes on with what it had in memory, and what load writes meanwhile
/// would destroy them.  (A swap file isn't looked into.)
pub(crate) fn hibernated(layout: &Layout, opts: &Options, sys: &Sys) -> Option<Problem> {
    let r = status::read(layout, opts, sys);
    r.snapshots
        .filter(|s| s.may_be_used || s.unseen.is_some())?;
    let swaps = r.built.filesystems.iter().filter(|(_, ty, _)| ty == "swap");
    let mut nodes = swaps.map(|(node, ..)| node);
    let node = nodes.find(|node| {
        let area = sys.open_dev(node);
        let area = area.and_then(|src| crate::probe::misc::swap(&src));
        area.is_some_and(|a| a.to_json().get("hibernation_image").is_some())
    })?;
    let text = format!(
        "the restored system hibernates (its memory is in {node}), and a change to its file systems now would destroy them: start that system and shut it down, then go on"
    );
    Some(text.into())
}

/// Whether load's stage S is one that only a plan with late snapshots has, and BUILT's
/// has none.
pub(crate) fn is_absent(s: Stage, built: &Built) -> bool {
    s == Stage::Snapshots && built.late.is_empty()
}
