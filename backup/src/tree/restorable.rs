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
use super::stored::stored;
use super::{Refusals, Setup};
use bko_holt::json::Value;
use bko_holt::load::codes::{Problem, ProblemCode};
use bko_holt::load::layout::Layout;
use bko_holt::load::target::Mapping;
use bko_holt::load::{Options, commands};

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
/// an LV the dump couldn't activate, which setup can't leave out.
pub const ASKED: &str = "load_asks";

/// What the dump warns of.
pub fn warnings(layout: &Value) -> Vec<String> {
    layout
        .arr_at(&["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// What load would refuse in LAYOUT, whose devices are DEVS, as the backup
/// keeps it (`stored`).  A mounted file system it doesn't recognise can be
/// left out by setup: the restore then asks whether it may come back empty.
pub fn refused(layout: &Value, devs: &[Dev], setup: &Setup<'_>) -> Refusals {
    let mut r = Refusals::default();
    let left_out = coverage::left_out(devs, setup);
    for p in problems(&stored(layout, setup)) {
        if ANSWERED.contains(&p.code) {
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
                "move its files to a file system it can make",
                coverage::way_out(d, devs),
            ),
            None => r.add(
                if p.code == ProblemCode::LvUnread {
                    ASKED
                } else {
                    "load_refuses"
                },
                format!("a restore would be refused: {}", p.text),
            ),
        }
    }
    r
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
    // A panic there must not cost a run its backup.
    match std::panic::catch_unwind(|| commands::build(&l, &o, &m).coded_problems().0) {
        Ok(p) => p,
        Err(_) => vec!["bko-holt load panicked on this layout".to_string().into()],
    }
}
