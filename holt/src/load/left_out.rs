//! The one question about what bko-backup left out.
//!
//! bko-backup leaves out what its setup is told to, and some things that
//! setup has no question for, which it only says.  The layout in its
//! system.json lists them all, in words (`storage.left_out`;
//! docs/design/bko-backup.md, "system.json"); no dump does.
//!
//! With that list, a run that would erase something on a target that isn't
//! blank asks: a plan problem, `only_copy`, says what isn't in the backup,
//! and `--accept-empty /dev/TARGET` answers it.  Nothing works out whether
//! any of it is on that disk.  What this rescue session's load wrote there
//! isn't asked about.
//!
//! What the list hasn't (an old pool of an imported one's name, a file
//! system nothing mounted), this question doesn't name.  Such a thing keeps
//! a question of its own (load/unbacked.rs), which --accept-empty with the
//! target doesn't answer.
//! What the list has is marked at its device too, and `is` tells it.

use super::codes::{Problem, ProblemCode};
use super::commands::{Builder, ZERO_HEAD};
use super::layout::Layout;
use super::target::{self, Mapping, System, TargetDisk};
use super::{Options, status};
use crate::bytes::{ByteSource, is_zero};
use crate::json::Value;
use crate::sys::Sys;

/// Whether source device DEV is marked as left out: the list has it, so the
/// other notes and questions about what comes back empty pass it by.
pub(super) fn is(layout: &Layout, dev: &str) -> bool {
    layout
        .device(dev)
        .is_some_and(|d| d.get("left_out").is_some())
}

/// How much of the list is named (Docker's datasets may be hundreds).
const NAMED: usize = 8;

/// The list in words, cut after `NAMED`; None where LAYOUT has none.
fn listed(layout: &Layout) -> Option<String> {
    // autorewritten
    let list = layout.arr(&["storage", "left_out"]).iter();
    let things: Vec<&str> = list.filter_map(Value::as_str).collect();
    match things.len() {
        0 => None,
        n if n <= NAMED => Some(things.join(", ")),
        n => {
            let named = things[..NAMED].join(", ");
            Some(format!("{named} and {} more", n - NAMED))
        }
    }
}

/// Whether T holds nothing, and that can be read: its first `ZERO_HEAD`
/// bytes, or all of a smaller one, are there and zero.  (`TargetDisk::blank`
/// is true too of a disk that can't be read, and of data nothing
/// recognises.)
pub(super) fn blank(sys: &Sys, t: &TargetDisk) -> bool {
    t.blank()
        && sys.open_dev(&t.path()).is_some_and(|disk| {
            let head = disk.read_at(0, ZERO_HEAD as usize);
            let whole = head.len() as u64 == disk.size().min(ZERO_HEAD);
            whole && !head.is_empty() && is_zero(&head)
        })
}

/// A plan problem for each target that isn't blank and that this run would
/// erase something on, where LAYOUT lists something as left out.  WRITES, as
/// `plan::would_run` has them: per pair of MAPPING, in its order, the target
/// and the stages that make something anew on it.
pub(super) fn problems(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
    writes: impl FnOnce() -> Vec<(String, Vec<&'static str>)>,
) -> Vec<Problem> {
    // autorewritten
    let Some(things) = listed(layout) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ((src, _), (tgt, stages)) in mapping.pairs.iter().zip(writes()) {
        let (Some(d), Some(t)) = (layout.disk(src), system.disk(&tgt)) else {
            continue;
        };
        let ours = target::load_wrote(layout, d, t, sys)
            || status::partition_unfinished_on(layout, src, t, sys);
        let answered = opts.accept_empty.contains(&t.path());
        // DECISION(left-out-ask-every-disk): where bko-backup left something out, load asks about
        // every target that isn't blank. Alternative: work out which disk holds it, and ask about
        // that one alone. User, 2026-12-24.
        if stages.is_empty() || ours || answered || blank(sys, t) {
            continue;
        }
        out.push(only_copy(t, &things));
    }
    out
}

/// The question about target T, where THINGS aren't in the backup.
fn only_copy(t: &TargetDisk, things: &str) -> Problem {
    // autorewritten
    let dev = t.path();
    let holds = if !t.signatures.is_empty() {
        t.signatures.join("; ")
    } else if t.table.is_some() {
        "a partition table".to_string()
    } else {
        "bko-holt can't tell what is on it".to_string()
    };
    Problem::new(
        ProblemCode::OnlyCopy,
        format!(
            "{dev}: it isn't blank ({holds}), and the restore would erase everything on it; not in the backup, as bko-backup left it out: {things}; copy off what you still need, or give --accept-empty {dev} to restore all the same"
        ),
    )
    .with("dev", dev.as_str())
    .with("target", t.b.name.as_str())
    .with("type", "")
    .with("mount", "")
    .with("left_out", things)
    .with("contents", t.signatures.clone())
}

/// The plan's note of what LAYOUT lists.
pub(super) fn note(layout: &Layout) -> Option<String> {
    let things = listed(layout)?;
    Some(format!(
        "not in the backup, as bko-backup left it out: {things}: it comes back empty, or not at all"
    ))
}

impl Builder<'_> {
    /// Whether --accept-empty's NAME is a target that `problems` may ask
    /// about.
    pub(super) fn accepts_left_out(&self, name: &str) -> bool {
        let Some(disk) = name.strip_prefix("/dev/") else {
            return false;
        };
        let mut pairs = self.names.mapping.pairs.iter();
        pairs.any(|(_, tgt)| tgt == disk) && listed(self.layout).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list in a sentence, a long one cut; nothing where there is none.
    #[test]
    fn what_is_said() {
        let said = |storage: &str| {
            let text = format!(
                r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13"}}, "storage": {{"disks": []{storage}}}}}"#
            );
            listed(&Layout::from_json(crate::json::parse(&text).unwrap()).unwrap())
        };
        let list = |n: usize| format!(r#", "left_out": {:?}"#, vec!["/data"; n]);
        assert_eq!(said(""), None);
        assert_eq!(said(&list(0)), None);
        assert_eq!(said(&list(2)).unwrap(), "/data, /data");
        let ten = said(&list(10)).unwrap();
        assert!(ten.ends_with("/data and 2 more") && ten.matches("/data").count() == 8);
    }
}
