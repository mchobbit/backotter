//! The one question about what bko-backup left out.
//!
//! Its setup leaves a thing out as it is told, and says some that it has no
//! question for; the layout in its system.json lists them all, in words
//! (`storage.left_out`; docs/design/bko-backup.md, "system.json"; no dump
//! does).  With that list, a run that would erase something on a target that
//! isn't blank asks: a plan problem, `only_copy`, that says what isn't in the
//! backup, which `--accept-empty /dev/TARGET` answers.  Nothing works out
//! whether any of it is on that disk.  What this rescue session's load wrote
//! there isn't asked about.

use super::Options;
use super::codes::{Problem, ProblemCode};
use super::commands::{Builder, ZERO_HEAD};
use super::layout::Layout;
use super::target::{self, Mapping, System, TargetDisk};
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

/// How much of the list `said` names (Docker's datasets may be hundreds).
const NAMED: usize = 8;

/// What isn't in the backup, in a sentence; None where LAYOUT has no list.
fn said(layout: &Layout) -> Option<String> {
    let list = layout.arr(&["storage", "left_out"]).iter();
    let all: Vec<&str> = list.filter_map(Value::as_str).collect();
    let (named, more) = all.split_at(all.len().min(NAMED));
    let named = named.join(", ");
    match more.len() {
        0 => (!all.is_empty()).then_some(named),
        n => Some(format!("{named} and {n} more")),
    }
}

/// Whether T holds nothing, and that can be read (`TargetDisk::blank` is true
/// too of a disk that can't be, and of data nothing recognises).
fn blank(sys: &Sys, t: &TargetDisk) -> bool {
    t.blank()
        && sys.open_dev(&t.path()).is_some_and(|f| {
            let head = f.read_at(0, ZERO_HEAD as usize);
            head.len() as u64 == f.size().min(ZERO_HEAD) && !head.is_empty() && is_zero(&head)
        })
}

/// A plan problem for each target that isn't blank and that this run would
/// erase something on (WRITES, as `plan::would_run` has them), where LAYOUT
/// lists something as left out.
pub(super) fn problems(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
    writes: impl FnOnce() -> Vec<(String, Vec<&'static str>)>,
) -> Vec<Problem> {
    let Some(things) = said(layout) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ((src, _), (tgt, w)) in mapping.pairs.iter().zip(writes()) {
        let (Some(d), Some(t)) = (layout.disk(src), system.disk(&tgt)) else {
            continue;
        };
        let dev = t.path();
        let asks = !w.is_empty() && !opts.accept_empty.contains(&dev);
        let ours = target::load_wrote(layout, d, t, sys)
            || super::status::partition_unfinished_on(layout, src, t, sys);
        if !asks || ours || blank(sys, t) {
            continue;
        }
        let holds = match (t.signatures.is_empty(), &t.table) {
            (false, _) => t.signatures.join("; "),
            (true, Some(_)) => "a partition table".to_string(),
            (true, None) => "bko-holt can't tell what is on it".to_string(),
        };
        out.push(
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
            .with("left_out", things.as_str())
            .with("contents", t.signatures.clone()),
        );
    }
    out
}

/// Whether P asks about something on a target that ASKED (`problems`') asks
/// about as a whole, or that --accept-empty names: one question for a disk.
pub(super) fn asks_for(layout: &Layout, opts: &Options, asked: &[Problem], p: &Problem) -> bool {
    let of_target = matches!(p.code, ProblemCode::OnlyCopy | ProblemCode::ZfsStalePool);
    let Some(t) = p.str_field("target").filter(|_| of_target) else {
        return false;
    };
    let named = || said(layout).is_some() && opts.accept_empty.contains(&format!("/dev/{t}"));
    asked.iter().any(|a| a.str_field("target") == Some(t)) || named()
}

/// The plan's note of what LAYOUT lists.
pub(super) fn note(layout: &Layout) -> Option<String> {
    let things = said(layout)?;
    Some(format!(
        "not in the backup, as bko-backup left it out: {things}: it comes back empty, or not at all"
    ))
}

impl Builder<'_> {
    /// Whether --accept-empty's NAME is a target that `problems` may ask
    /// about.
    pub(super) fn accepts_left_out(&self, name: &str) -> bool {
        let mut targets = self.names.mapping.pairs.iter().map(|(_, t)| t.as_str());
        targets.any(|t| name.strip_prefix("/dev/") == Some(t)) && said(self.layout).is_some()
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
            said(&Layout::from_json(crate::json::parse(&text).unwrap()).unwrap())
        };
        let list = |n: usize| format!(r#", "left_out": {:?}"#, vec!["/data"; n]);
        assert_eq!(said(""), None);
        assert_eq!(said(&list(0)), None);
        assert_eq!(said(&list(2)).unwrap(), "/data, /data");
        let ten = said(&list(10)).unwrap();
        assert!(ten.ends_with("/data and 2 more") && ten.matches("/data").count() == 8);
    }

    /// A target that is asked about, or accepted, as a whole isn't asked
    /// about again; another target is, and so is everything without a list.
    #[test]
    fn one_question_for_a_disk() {
        let layout = |list: &str| {
            let text = format!(
                r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13"}}, "storage": {{"disks": [], "left_out": [{list}]}}}}"#
            );
            Layout::from_json(crate::json::parse(&text).unwrap()).unwrap()
        };
        let (with, without) = (layout(r#""/data""#), layout(""));
        let on = |code: ProblemCode, t: &str| Problem::new(code, "x").with("dev", "sda5").with("target", t);
        let whole = [on(ProblemCode::OnlyCopy, "vdb")];
        let none = Options::new("");
        let mut accepted = Options::new("");
        accepted.accept_empty.push("/dev/vdb".into());
        for code in [ProblemCode::OnlyCopy, ProblemCode::ZfsStalePool] {
            let (b, c) = (on(code, "vdb"), on(code, "vdc"));
            assert!(asks_for(&with, &none, &whole, &b));
            assert!(asks_for(&with, &accepted, &[], &b));
            assert!(!asks_for(&with, &none, &[], &b));
            assert!(!asks_for(&with, &accepted, &whole, &c));
            assert!(!asks_for(&without, &accepted, &[], &b));
        }
        let other = on(ProblemCode::BootAreaMissing, "vdb");
        assert!(!asks_for(&with, &accepted, &whole, &other));
    }
}
