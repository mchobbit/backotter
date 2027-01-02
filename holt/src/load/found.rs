//! Whether the system on the targets is complete while snapshots of their own stage
//! (snapstage.rs) are still to come, may be, or can't be.  This is the one place that
//! decides it, from the facts below.  What status names as the next stage, its warnings,
//! Go on, and what a run says at its end all follow from it (docs/design/holt-json.md,
//! `next` and `doubt`).
//!
//! Two rules (user, 2027-01-02): a system that is complete, while its snapshots are
//! still to come, is never sent to a stage that erases it; and where load can't tell
//! whether the system there is complete, and in use since, status says so before it
//! names restore or boot.

use super::snapstage::Seen;

/// What is known of the targets and of this session.
#[derive(Debug)]
pub(crate) struct Facts<'a> {
    /// What the lists on the btrfs's say, with this session's marks; None: the plan has
    /// no such snapshots.
    pub seen: Option<&'a Seen>,
    pub is_root: bool,
    /// Something that a restore makes is on a target: a file system, or a container,
    /// with the layout's identifier.  On a disk that is blank, or has only its
    /// partitions, there is nothing.
    pub is_any_made: bool,
    /// This session's restore didn't make what is there, as far as its records tell.
    pub is_earlier: bool,
    /// This session's boot stage ran to its end.
    pub has_booted: bool,
    /// So it did, on files that this session's restore didn't copy, as no mark tells.
    pub has_booted_alone: bool,
    /// Whether the system's files are in the tree; None: it isn't mounted.
    pub has_files: Option<bool>,
    /// --erase names each target that has something of what a restore makes, and each of
    /// them may be the source machine's own disk, as it was.
    pub may_be_source: bool,
}

/// What load knows of the system there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    /// It isn't complete, or no snapshot is still to come, or there is none: the rows
    /// alone decide what is next.
    Plain,
    /// It is complete, by this session's marks or by the lists.
    Complete,
    /// This session's boot stage ran on it, and nothing says who copied it.
    Booted,
    /// It may be complete; and why load can't tell.
    MayBe(String),
    /// The same, or it is the source machine's own, which is to be restored in place:
    /// both look the same, as what could tell is closed.
    MayBeSource(String),
    /// It may be complete, but no snapshot is still to come.
    MayBeEnded(String),
}

impl Found {
    pub fn of(f: &Facts<'_>) -> Self {
        let Some(seen) = f.seen.filter(|s| !s.is_done) else {
            return Self::Plain;
        };
        if seen.is_due {
            return Self::Complete;
        }
        if f.has_booted_alone && seen.may_be_to_come() {
            return Self::Booted;
        }
        if !f.is_earlier {
            return Self::Plain;
        }
        match seen.doubt() {
            // (Not root, load can't even see whether the disk is blank.)
            Some(_) if f.is_root && !f.is_any_made => Self::Plain,
            Some(why) if f.may_be_source && seen.is_only_closed() => Self::MayBeSource(why),
            Some(why) => Self::MayBe(why),
            None if seen.has_none() && !f.has_booted && f.has_files != Some(false) => {
                Self::MayBeEnded(seen.no_list())
            }
            None => Self::Plain,
        }
    }

    /// Whether the system is complete for all that this session knows, and its snapshots
    /// are still to come.
    pub fn is_complete(&self) -> bool {
        matches!(self, Self::Complete | Self::Booted)
    }

    /// Whether no stage that erases it may be named: it is complete, or may be.
    pub fn is_kept(&self) -> bool {
        self.is_complete() || matches!(self, Self::MayBe(_))
    }
}
