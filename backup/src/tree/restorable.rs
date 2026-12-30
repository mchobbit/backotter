//! Whether a restore would take the layout (docs/design/bko-backup.md,
//! Setup step 3 and Run step 4): the dump's own warnings, all said, and
//! what `bko-holt load` would refuse in it.  Setup stops on the latter: the
//! machine couldn't be restored from any backup.  A run on one already set
//! up says it and saves the files all the same.
//!
//! Load itself judges: its plan of the layout, onto the disks it came from,
//! so that nothing here has to know what load can make.  The plan writes
//! nothing, and reads nothing but the LUKS2 headers the dump kept.

use super::coverage::{self, Dev};
use super::sources::labels_taken;
use super::stored::stored;
use super::{Refusals, Setup};
use crate::config::LeftOut;
use bko_holt::json::Value;
use bko_holt::load::codes::{Problem, ProblemCode};
use bko_holt::load::layout::Layout;
use bko_holt::load::target::Mapping;
use bko_holt::load::{Options, commands, sizes};
use bko_holt::report::warns_of_disks_left_out;
use std::collections::BTreeSet;

/// Load's problems that aren't the layout's: the restore asks for a key,
/// and coverage judges a pool that isn't imported (`coverage::pools`).
const ANSWERED: &[ProblemCode] = &[
    ProblemCode::KeyNeeded,
    ProblemCode::KeptHeaderKeyNeeded,
    ProblemCode::KeyFileUnrestorable,
    ProblemCode::KeyNameUnusable,
    ProblemCode::ZfsNotImported,
];

/// The code of what a restore only asks about, `--accept-empty` the answer:
/// an LV the dump couldn't activate, which setup can't leave out, and the
/// seed device of a btrfs, all of whose files are in the backup.
pub const ASKED: &str = "load_asks";

/// The way to keep the files that are on something load can't make.
const MOVE: &str = "move its files to a file system it can make";

/// What the dump warns of, but for the mounts on disks that aren't recorded:
/// `others::check` says each of those, with its disk.
pub fn warnings(layout: &Value) -> Vec<String> {
    let all = layout.arr_at(&["warnings"]).iter();
    all.filter_map(Value::as_str)
        .filter(|w| !warns_of_disks_left_out(w))
        .map(str::to_string)
        .collect()
}

/// How many problems load finds in kept layout L, but for the `ANSWERED` and
/// what it only asks about: `ASKED`'s, and, once setup has left it out, a
/// file system it doesn't recognise.
pub(super) fn refusals(l: &Value) -> usize {
    // autorewritten
    let asks_about = [
        ProblemCode::FsUnrecognised,
        ProblemCode::LvUnread,
        ProblemCode::OnlyCopy,
    ];
    problems(l)
        .iter()
        .filter(|p| !ANSWERED.contains(&p.code) && !asks_about.contains(&p.code))
        .count()
}

/// What load would refuse in LAYOUT, whose devices are DEVS, as the backup
/// keeps it (`stored`).  A mounted file system it doesn't recognise can be
/// left out by setup: the restore then asks whether it may come back empty.
/// So can a device with something on it that load can't make, and what is
/// mounted on firmware RAID, which goes with it (`coverage::left_out`).
pub fn refused(layout: &Value, devs: &[Dev], setup: &Setup<'_>) -> Refusals {
    let mut r = Refusals::default();
    let left_out = coverage::left_out(devs, setup);
    // (`coverage::pools` refuses a pool that load has no way through for.)
    let judged = labels_taken(layout).into_iter().flatten();
    let judged = judged.filter(|t| !left_out.contains(&t.dev));
    let judged: Vec<String> = judged.map(|t| t.refusal()).collect();
    for p in problems(&stored(layout, setup)) {
        if ANSWERED.contains(&p.code) || judged.contains(&p.text) {
            continue;
        }
        let dev = p.str_field("dev").unwrap_or_default();
        let unknown = devs
            .iter()
            .find(|d| p.code == ProblemCode::FsUnrecognised && d.name == dev);
        match unknown {
            Some(d) if left_out.contains(&d.name) => {}
            Some(d) => r.uncovered(
                "load_refuses",
                format!(
                    "a restore would be refused: bko-holt doesn't recognise the file system on {} ({} at {}), so it can't make it again",
                    d.name,
                    p.str_field("type").unwrap_or("?"),
                    p.str_field("mount").unwrap_or("?")
                ),
                MOVE,
                coverage::way_out(d, devs),
            ),
            None if matches!(p.code, ProblemCode::LvUnread | ProblemCode::OnlyCopy) => {
                r.add(ASKED, refused_for(&p.text));
            }
            None => {
                let on = blamed(&p.text, devs, &left_out);
                if on.is_empty() {
                    r.add("load_refuses", refused_for(&p.text));
                }
                for (d, way_out) in on {
                    let why = if p.text.starts_with(&d.name) {
                        refused_for(&p.text)
                    } else {
                        refused_for(&format!("{} is on {}", coverage::shown(d), p.text))
                    };
                    let todo = if d.mounted { MOVE } else { "" };
                    r.uncovered("load_refuses", why, todo, Ok(way_out));
                }
            }
        }
    }
    // A disk of a multipath or dmraid mapping has a table and no partitions
    // in the dump: load would stop at that.
    let bare = |d: &&Value| {
        let none = |k: &str| d.get(k).is_none_or(Value::is_null);
        !none("partition_table") && none("content") && d.arr_at(&["partitions"]).is_empty()
    };
    let disks = layout.arr_at(&["storage", "disks"]).iter().filter(bare);
    for name in disks.filter_map(|d| d.get_str("name")) {
        let mapped = devs
            .iter()
            .find(|d| d.name == name && !d.holders.is_empty());
        if mapped.is_some_and(|d| !left_out.contains(name) && empty(d, devs, &left_out)) {
            let why = format!(
                "nothing on disk {name} (in a multipath or dmraid mapping) is in the backup: leave the disk out with setup"
            );
            r.add("load_refuses", refused_for(&why));
        }
    }
    r
}

/// Whether nothing on D is in the backup: it, or all that is open on it, is
/// in `LEFT_OUT` or has nothing that bko-holt recognises.
fn empty(d: &Dev, devs: &[Dev], left_out: &BTreeSet<String>) -> bool {
    let holds = d.mounted || d.fstype.is_some() && d.holders.is_empty();
    let mut on = devs.iter().filter(|x| x.on.contains(&d.name));
    left_out.contains(&d.name) || !holds && on.all(|x| empty(x, devs, left_out))
}

fn refused_for(why: &str) -> String {
    format!("a restore would be refused: {why}")
}

/// What setup can leave out so that load doesn't refuse the layout for TEXT,
/// a problem that begins with a device: that one, with nothing open on it; of
/// firmware RAID, what is mounted there (`coverage::filesystems` refuses the
/// rest).  Nothing when the system needs one of them.
fn blamed<'a>(text: &str, devs: &'a [Dev], left_out: &BTreeSet<String>) -> Vec<(&'a Dev, LeftOut)> {
    let begins = |d: &Dev, a: &str| {
        text.strip_prefix(a)
            .and_then(|t| t.strip_prefix(d.name.as_str()))
            .is_some_and(|t| {
                // ("dm-1 (vg-swap): ")
                let mapped = t.strip_prefix(" (").and_then(|t| t.split_once(')'));
                mapped.map_or(t, |(_, t)| t).starts_with(": ")
            })
    };
    let raid = devs
        .iter()
        .find(|d| d.firmware && begins(d, "md array "))
        .map(|d| coverage::with_open(devs, d.on.iter().cloned().collect()));
    devs.iter()
        .filter(|d| match &raid {
            Some(of_it) => of_it.contains(&d.name) && d.mounted,
            None => begins(d, "") && d.holders.is_empty(),
        })
        .filter(|d| !left_out.contains(&d.name))
        .map(|d| Some((d, coverage::way_out(d, devs).ok()?)))
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// The problems of load's plan of LAYOUT, each disk its own target.
fn problems(layout: &Value) -> Vec<Problem> {
    let l = match Layout::from_json(layout.clone()) {
        Ok(l) => l,
        Err(e) => return vec![e.into()],
    };
    let mut o = Options::new("layout.json");
    // The folder of the headers the dump kept.
    o.luks_header_dir = layout
        .arr_at(&["storage", "luks_headers"])
        .iter()
        .find_map(|h| h.get_str("written_to")?.rsplit_once('/'))
        .map(|(dir, _)| dir.to_string());
    let m = Mapping {
        pairs: l
            .disks
            .iter()
            .filter(|d| d.used)
            .map(|d| (d.name.clone(), d.name.clone()))
            .collect(),
        ..Mapping::default()
    };
    // A panic there must not cost a run its backup (and nothing of these
    // three is used again after one).
    let build = || commands::build(&l, &o, &m).coded_problems().0;
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(build)) {
        // (Load looks for these as it maps the disks.)
        Ok(p) => p.into_iter().chain(sizes::problems(layout)).collect(),
        Err(_) => vec!["bko-holt load panicked on this layout".to_string().into()],
    }
}
