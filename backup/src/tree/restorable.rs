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
use std::panic::{AssertUnwindSafe, catch_unwind};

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
    // autorewritten
    let mut r = Refusals::default();
    let left_out = coverage::left_out(devs, setup);
    // `coverage::pools` refuses a pool that load has no way through for.
    let by_pools: Vec<String> = labels_taken(layout)
        .into_iter()
        .flatten()
        .filter(|t| !left_out.contains(&t.dev))
        .map(|t| t.refusal())
        .collect();
    for p in problems(&stored(layout, setup)) {
        if ANSWERED.contains(&p.code) || by_pools.contains(&p.text) {
            continue;
        }
        match p.code {
            ProblemCode::LvUnread | ProblemCode::OnlyCopy => r.add(ASKED, refused_for(&p.text)),
            ProblemCode::FsUnrecognised => unrecognised(&mut r, &p, devs, &left_out),
            _ => unmakeable(&mut r, &p.text, devs, &left_out),
        }
    }
    for disk in unusable_disks(layout, devs, &left_out) {
        let why = format!(
            "nothing on disk {disk} (in a multipath or dmraid mapping) is in the backup: leave the disk out with setup"
        );
        r.add("load_refuses", refused_for(&why));
    }
    r
}

/// P, a mounted file system that load doesn't recognise, in R, unless its
/// device is in `LEFT_OUT`.
fn unrecognised(r: &mut Refusals, p: &Problem, devs: &[Dev], left_out: &BTreeSet<String>) {
    // autorewritten
    let name = p.str_field("dev").unwrap_or_default();
    let Some(d) = devs.iter().find(|d| d.name == name) else {
        return unmakeable(r, &p.text, devs, left_out);
    };
    if left_out.contains(name) {
        return;
    }
    let why = format!(
        "bko-holt doesn't recognise the file system on {name} ({} at {}), so it can't make it again",
        p.str_field("type").unwrap_or("?"),
        p.str_field("mount").unwrap_or("?")
    );
    let way_out = coverage::way_out(d, devs);
    r.uncovered("load_refuses", refused_for(&why), MOVE, way_out);
}

/// TEXT, a problem of load's with something it can't make, in R: once for
/// each device setup can leave out for it (`blamed`), else by itself.
fn unmakeable(r: &mut Refusals, text: &str, devs: &[Dev], left_out: &BTreeSet<String>) {
    // autorewritten
    let blamed = blamed(text, devs, left_out);
    if blamed.is_empty() {
        r.add("load_refuses", refused_for(text));
    }
    for (d, way_out) in blamed {
        let why = if text.starts_with(&d.name) {
            refused_for(text)
        } else {
            refused_for(&format!("{} is on {text}", coverage::shown(d)))
        };
        let todo = if d.mounted { MOVE } else { "" };
        r.uncovered("load_refuses", why, todo, Ok(way_out));
    }
}

/// The disks of LAYOUT that load would stop at and that have nothing in the
/// backup (`empty`), but for those in `LEFT_OUT`: a disk of a multipath or
/// dmraid mapping has a table and no partitions in the dump.
fn unusable_disks<'a>(
    layout: &'a Value,
    devs: &[Dev],
    left_out: &BTreeSet<String>,
) -> Vec<&'a str> {
    // autorewritten
    let has = |disk: &Value, key: &str| disk.get(key).is_some_and(|v| !v.is_null());
    let bare = |disk: &&Value| {
        has(disk, "partition_table")
            && !has(disk, "content")
            && disk.arr_at(&["partitions"]).is_empty()
    };
    let nothing_kept = |name: &&str| {
        let mut mapped = devs.iter().filter(|d| !d.holders.is_empty());
        let disk = mapped.find(|d| d.name == *name);
        disk.is_some_and(|d| !left_out.contains(*name) && empty(d, devs, left_out))
    };
    let disks = layout.arr_at(&["storage", "disks"]).iter();
    disks
        .filter(bare)
        .filter_map(|disk| disk.get_str("name"))
        .filter(nothing_kept)
        .collect()
}

/// Whether nothing on D is in the backup: it, or all that is open on it, is
/// in `LEFT_OUT` or has nothing that bko-holt recognises.
fn empty(d: &Dev, devs: &[Dev], left_out: &BTreeSet<String>) -> bool {
    if left_out.contains(&d.name) {
        return true;
    }
    let holds_files = d.mounted || d.fstype.is_some() && d.holders.is_empty();
    let mut open_on_it = devs.iter().filter(|o| o.on.contains(&d.name));
    !holds_files && open_on_it.all(|o| empty(o, devs, left_out))
}

/// The line for WHY, a reason load has to refuse the layout.
fn refused_for(why: &str) -> String {
    format!("a restore would be refused: {why}")
}

/// What setup can leave out so that load doesn't refuse the layout for TEXT,
/// a problem that begins with a device: that one, with nothing open on it; of
/// firmware RAID, what is mounted there (`coverage::filesystems` refuses the
/// rest).  Nothing when one of them has no way out (`coverage::way_out`): the
/// system needs it, say.
fn blamed<'a>(text: &str, devs: &'a [Dev], left_out: &BTreeSet<String>) -> Vec<(&'a Dev, LeftOut)> {
    // autorewritten
    let raid = devs
        .iter()
        .find(|d| d.firmware && begins_with(text, "md array ", &d.name));
    let on_raid = raid.map(|d| coverage::with_open(devs, d.on.iter().cloned().collect()));
    let at_fault = |d: &&Dev| match &on_raid {
        Some(on_raid) => d.mounted && on_raid.contains(&d.name),
        None => d.holders.is_empty() && begins_with(text, "", &d.name),
    };
    devs.iter()
        .filter(at_fault)
        .filter(|d| !left_out.contains(&d.name))
        .map(|d| Some((d, coverage::way_out(d, devs).ok()?)))
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// Whether TEXT begins with KIND and the device NAME, whole: a colon comes
/// next, or first what it is mapped as (`dm-1 (vg-swap): `).
fn begins_with(text: &str, kind: &str, name: &str) -> bool {
    let after_name = text
        .strip_prefix(kind)
        .and_then(|rest| rest.strip_prefix(name));
    after_name.is_some_and(|rest| {
        let mapping = rest.strip_prefix(" (").and_then(|m| m.split_once(')'));
        let rest = mapping.map_or(rest, |(_, after)| after);
        rest.starts_with(": ")
    })
}

/// The problems of load's plan of LAYOUT, each disk its own target.
fn problems(layout: &Value) -> Vec<Problem> {
    // autorewritten
    let l = match Layout::from_json(layout.clone()) {
        Ok(l) => l,
        Err(e) => return vec![e.into()],
    };
    let mut options = Options::new("layout.json");
    options.luks_header_dir = header_dir(layout);
    let used = l.disks.iter().filter(|d| d.used);
    let onto_itself = Mapping {
        pairs: used.map(|d| (d.name.clone(), d.name.clone())).collect(),
        ..Mapping::default()
    };
    // A panic there must not cost a run its backup (and nothing of these
    // three is used again after one).
    let plan = || commands::build(&l, &options, &onto_itself).coded_problems();
    let Ok(mut found) = catch_unwind(AssertUnwindSafe(plan)) else {
        return vec!["bko-holt load panicked on this layout".to_string().into()];
    };
    // (Load looks for these as it maps the disks.)
    found.0.extend(sizes::problems(layout));
    found.0
}

/// The folder of the LUKS2 headers the dump of LAYOUT kept.
fn header_dir(layout: &Value) -> Option<String> {
    let headers = layout.arr_at(&["storage", "luks_headers"]).iter();
    let mut dirs = headers.filter_map(|h| h.get_str("written_to")?.rsplit_once('/'));
    dirs.next().map(|(dir, _)| dir.to_string())
}
