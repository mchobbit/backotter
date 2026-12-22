//! Run step 14, forget and prune (docs/design/bko-backup.md, open
//! questions 5, 14 and 19; build step BB11).
//!
//! - The keep policy (`keep.daily`, `weekly`, `monthly` of config.json, 7,
//!   5 and 12 by default) is computed here, as rustic's `forget
//!   --keep-daily D --keep-weekly W --keep-monthly M` computes it, over the
//!   run's group's (its host, no label) checked snapshots alone: those
//!   without `bko-unchecked` (a `bko-damaged` one has it too), of this
//!   tool's (`bko-backup`; bko-stick-backup's are left alone).  An
//!   unchecked snapshot never takes a slot and is never forgotten for one;
//!   the run's own snapshot, the newest checked one, the newest checked
//!   one without `partial:N` and any tagged `bko-read-owed` are never
//!   forgotten.  The ones that fall out are forgotten by ID (`forget
//!   ID...`), never by a policy of rustic-bko's.
//! - Open question 14: an unchecked snapshot whose read-back was skipped
//!   for a failed consistency check (`inconsistent:WHAT`), not
//!   `bko-damaged` nor `bko-read-owed`, older than the group's newest
//!   checked one, is forgotten once 7 days old, the newest 3 such kept.  A
//!   read-back failure's is never forgotten.
//! - Open question 19 (changed by the user 2026-12-22): a `bko-damaged`
//!   snapshot of the group (this tool's, not `bko-read-owed`) is forgotten
//!   once a checked snapshot made after it exists: the run's own, checked
//!   in this run.  It is made after every snapshot `check --repair` tagged
//!   (the tag was there before the run began), whatever the clocks
//!   stamped; no snapshot's time decides it.  Its lost data can't be
//!   restored, and kept it makes rustic-bko's prune refuse the repository
//!   ("Blob ID ... is missing in index files") for as long as it is kept.
//!   Each one forgotten gets a line in run.log (its ID and time).  One
//!   this tool doesn't forget (another tool's, another group's) is kept,
//!   and said before a prune, which it may still make refuse.
//! - `prune` every `keep.prune_days` days (state's `pruned`), never while
//!   a read is owed (a snapshot tagged `bko-read-owed`, or state's
//!   `read-all` or `read-packs`), nor with no checked snapshot in the
//!   group; it runs inside step 14's items 1-6 (`owed::around_pack_writes`),
//!   so the packs it writes are read in full before anything relies on
//!   them.  With no `pruned` (a new machine, or one for another repository)
//!   the days are counted from this run.

use super::decide::{DAMAGED_TAG, OWN_TAG, READ_OWED, newest_checked};
use super::owed::{self, Point};
use crate::config::Keep;
use crate::exit::{Exit, Stop};
use crate::rustic::{Rustic, Snapshot, UNCHECKED};
use crate::state::{self, PRUNED};
use bko_holt::json::Obj;
use std::path::Path;

/// Open question 14: an `inconsistent:WHAT` snapshot is forgotten once
/// this old (seconds) ...
pub const INCONSISTENT_AGE: i64 = 7 * 86_400;
/// ... the newest this many of them kept.
pub const INCONSISTENT_KEPT: usize = 3;
/// Snapshot IDs per `forget` call.
const FORGET_CHUNK: usize = 50;

/// What the keep policy chose for the group's snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    /// The snapshots to forget (whole IDs), oldest first.
    pub forget: Vec<String>,
    /// Each snapshot kept, newest first, and why (rustic's words for the
    /// policy's slots: `daily`, `weekly`, `monthly`; then `newest`,
    /// `complete`, `this run`, `bko-read-owed`, `unchecked`,
    /// `inconsistent`, `bko-damaged`: one no checked snapshot made after
    /// it stands for, with no run's own checked, as in a dry run).
    pub kept: Vec<(String, Vec<&'static str>)>,
    /// Of `forget`, open question 14's unchecked `inconsistent:WHAT` ones.
    pub inconsistent: Vec<String>,
    /// Of `forget`, the `bko-damaged` ones (open question 19): the run's
    /// own snapshot, checked, made after each.
    pub damaged: Vec<String>,
}

/// A snapshot's day, week and month in its own offset, as rustic's
/// `equal_day`, `equal_week` and `equal_month` compare them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Civil {
    year: i64,
    month: u32,
    yday: u32,
    iso_week: u32,
}

/// Days since 1970-01-01 to (year, month, day) (H. Hinnant's
/// `civil_from_days`).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (
        y,
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// ISO weeks in year Y: 53 when it starts on a Thursday, or on a Wednesday
/// in a leap year.
fn iso_weeks(y: i64) -> u32 {
    let p = |y: i64| (y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)).rem_euclid(7);
    if p(y) == 4 || p(y - 1) == 3 { 53 } else { 52 }
}

/// The days of a common year before each month.
const BEFORE: [u32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];

fn civil(local_secs: i64) -> Civil {
    let days = local_secs.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let yday = BEFORE[(month - 1) as usize] + day + u32::from(month > 2 && leap(year));
    // ISO weekday, 1 Monday .. 7 Sunday (1970-01-01 a Thursday).
    let wd = u32::try_from((days + 3).rem_euclid(7) + 1).unwrap_or(1);
    let w = (i64::from(yday) - i64::from(wd) + 10).div_euclid(7);
    let iso_week = if w < 1 {
        iso_weeks(year - 1)
    } else if w > i64::from(iso_weeks(year)) {
        1
    } else {
        u32::try_from(w).unwrap_or(1)
    };
    Civil {
        year,
        month,
        yday,
        iso_week,
    }
}

/// The offset east of UTC, in seconds, that S's time was written with
/// (rustic-bko writes the system's); 0 when it can't be read.
fn offset_of(s: &Snapshot) -> i64 {
    let t = s.time.as_bytes();
    if t.last().is_some_and(|b| matches!(b, b'Z' | b'z')) {
        return 0;
    }
    if t.len() < 6 || t[t.len() - 3] != b':' {
        return 0;
    }
    let tail = &s.time[s.time.len() - 6..];
    let sign = match tail.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return 0,
    };
    match (tail[1..3].parse::<i64>(), tail[4..6].parse::<i64>()) {
        (Ok(h), Ok(m)) if h < 24 && m < 60 => sign * (h * 3600 + m * 60),
        _ => 0,
    }
}

fn civil_of(s: &Snapshot) -> Civil {
    civil(s.utc.0 + offset_of(s))
}

fn newest_first(a: &Snapshot, b: &Snapshot) -> std::cmp::Ordering {
    (b.utc, &b.id).cmp(&(a.utc, &a.id))
}

/// Whether S was saved with `partial:N` (files it couldn't read).
fn is_partial(s: &Snapshot) -> bool {
    s.tags.iter().any(|t| t.starts_with("partial:"))
}

/// The keep policy over SNAPS (the repository's snapshots): the group of
/// HOST with no label, this tool's own snapshots alone (`OWN_TAG`), OWN
/// the first ID of the run's own snapshot (None: a dry run's), KEEP's
/// counts, NOW in seconds since 1970 (open question 14's age).  Snapshots
/// of other groups, and another tool's in this one (bko-stick-backup's),
/// are neither kept nor forgotten here.
///
/// Never forgotten, besides the policy's slots: the run's own snapshot
/// (`this run`: its time may sort it below others, a clock set back),
/// the newest checked one (`newest`), the newest checked one without
/// `partial:N` (`complete`: the last full copy of files later runs
/// couldn't read), one tagged `bko-read-owed`.
///
/// A `bko-damaged` one (open question 19) is forgotten when the run's own
/// snapshot is among the group's checked ones: made in this run, after
/// every snapshot listed before it, so a checked snapshot made after the
/// damaged one whatever either's time says.  Without it (OWN None, or not
/// checked) a damaged one is kept (`bko-damaged`): another checked one's
/// later time is no proof it was made after (a clock set wrong at either
/// run).
pub fn select(
    snaps: &[Snapshot],
    host: &str,
    own: Option<&str>,
    keep: &Keep,
    now: i64,
) -> Selection {
    let is_own = |s: &Snapshot| own.is_some_and(|o| s.first_id() == o);
    let group: Vec<&Snapshot> = snaps
        .iter()
        .filter(|s| s.hostname == host && s.label.is_empty())
        .filter(|s| s.has_tag(OWN_TAG) || is_own(s))
        .collect();
    let is_checked = |s: &Snapshot| !s.has_tag(UNCHECKED) && !s.has_tag(DAMAGED_TAG);
    let mut checked: Vec<&Snapshot> = group.iter().copied().filter(|s| is_checked(s)).collect();
    checked.sort_by(|a, b| newest_first(a, b));
    let complete = checked
        .iter()
        .find(|s| !is_partial(s))
        .map(|s| s.id.clone());
    let mut sel = Selection::default();
    let mut forget: Vec<&Snapshot> = Vec::new();
    // rustic_core's `KeepOptions::matches`, its daily, weekly and monthly
    // rows: newest first, a snapshot takes a slot of a kind when it is the
    // oldest of the list or lies in another period than the snapshot just
    // before it (the next newer one), while the kind has slots left.
    let mut counts = [keep.daily, keep.weekly, keep.monthly];
    let names = ["daily", "weekly", "monthly"];
    let same: [fn(&Civil, &Civil) -> bool; 3] = [
        |a, b| a.year == b.year && a.yday == b.yday,
        |a, b| a.year == b.year && a.iso_week == b.iso_week,
        |a, b| a.year == b.year && a.month == b.month,
    ];
    let mut last: Option<Civil> = None;
    for (i, s) in checked.iter().enumerate() {
        let c = civil_of(s);
        let has_next = i + 1 < checked.len();
        let mut why: Vec<&'static str> = Vec::new();
        for k in 0..3 {
            let new_period = !has_next || last.is_none_or(|l| !same[k](&c, &l));
            if new_period && counts[k] > 0 {
                counts[k] -= 1;
                why.push(names[k]);
            }
        }
        last = Some(c);
        if i == 0 {
            why.push("newest");
        } else if complete.as_deref() == Some(s.id.as_str()) {
            why.push("complete");
        }
        if is_own(s) {
            why.push("this run");
        }
        if s.has_tag(READ_OWED) {
            why.push(READ_OWED);
        }
        if why.is_empty() {
            forget.push(s);
        } else {
            sel.kept.push((s.id.clone(), why));
        }
    }
    // Open question 19's: a checked snapshot made after every damaged one,
    // the run's own.
    let own_checked = checked.iter().any(|s| is_own(s));
    // Open question 14's: the group's inconsistent snapshots older than its
    // newest checked one.
    let newest = checked.first().map(|s| s.utc);
    let mut unchecked: Vec<&Snapshot> = group.iter().copied().filter(|s| !is_checked(s)).collect();
    unchecked.sort_by(|a, b| newest_first(a, b));
    let mut inconsistent = 0;
    for s in unchecked {
        if s.has_tag(DAMAGED_TAG) {
            if own_checked && !is_own(s) && !s.has_tag(READ_OWED) {
                forget.push(s);
                sel.damaged.push(s.id.clone());
            } else {
                let mut why = vec![DAMAGED_TAG];
                if is_own(s) {
                    why.push("this run");
                }
                if s.has_tag(READ_OWED) {
                    why.push(READ_OWED);
                }
                sel.kept.push((s.id.clone(), why));
            }
            continue;
        }
        let eligible = s.tags.iter().any(|t| t.starts_with("inconsistent:"))
            && !s.has_tag(READ_OWED)
            && !is_own(s)
            && newest.is_some_and(|n| s.utc < n);
        if !eligible {
            sel.kept.push((s.id.clone(), vec!["unchecked"]));
            continue;
        }
        inconsistent += 1;
        if inconsistent > INCONSISTENT_KEPT && now - s.utc.0 >= INCONSISTENT_AGE {
            forget.push(s);
            sel.inconsistent.push(s.id.clone());
        } else {
            sel.kept.push((s.id.clone(), vec!["inconsistent"]));
        }
    }
    forget.sort_by(|a, b| newest_first(b, a));
    sel.forget = forget.iter().map(|s| s.id.clone()).collect();
    sel.damaged
        .sort_by_key(|id| sel.forget.iter().position(|f| f == id));
    newest_kept_first(&mut sel.kept, &group);
    sel
}

/// KEPT sorted newest first by the time of each in GROUP.
fn newest_kept_first(kept: &mut [(String, Vec<&'static str>)], group: &[&Snapshot]) {
    kept.sort_by(|a, b| {
        let t = |id: &str| {
            group
                .iter()
                .find(|s| s.id == id)
                .map(|s| (s.utc, s.id.clone()))
        };
        t(&b.0).cmp(&t(&a.0))
    });
}

/// The last prune's time (seconds) the state records for `REPOSITORY_ID`;
/// None when it records none, or one for another repository.
///
/// # Errors
///
/// The file is there but isn't the tool's own, or doesn't parse.
pub fn last_prune(dir: &Path, repository_id: &str) -> Result<Option<i64>, String> {
    let Some(text) = state::read_state_file(dir, PRUNED)? else {
        return Ok(None);
    };
    let p = dir.join(PRUNED);
    let v =
        bko_holt::json::parse(&text).map_err(|e| format!("{}: not JSON: {e:?}", p.display()))?;
    if v.get_str("repository_id") != Some(repository_id) {
        return Ok(None);
    }
    let at = v
        .get("at")
        .and_then(bko_holt::json::Value::as_i64)
        .ok_or_else(|| format!("{}: no \"at\"", p.display()))?;
    Ok(Some(at))
}

/// State's `pruned` written: `REPOSITORY_ID` pruned (or tried) at AT.
///
/// # Errors
///
/// It couldn't be written.
pub fn record_prune(dir: &Path, repository_id: &str, at: i64) -> Result<(), String> {
    let doc = Obj::new()
        .set("repository_id", repository_id)
        .set("at", at)
        .set(
            "time",
            bko_holt::report::rfc3339(u64::try_from(at).unwrap_or(0)),
        )
        .build();
    state::write_file(dir, PRUNED, doc.pretty().as_bytes())
}

/// Whether a prune is due at NOW, the last at LAST, every DAYS days.  A
/// last prune in the future (a clock set back) makes one due: better a
/// prune early than none until the clock catches up.
pub fn prune_due(last: i64, now: i64, days: u64) -> bool {
    let every = i64::try_from(days)
        .unwrap_or(i64::MAX)
        .saturating_mul(86_400);
    now < last || now - last >= every
}

/// Why no prune runs this time, given what step 11 left (SNAPS, the
/// state's `read-all` and `read-packs`) and the group's newest checked
/// snapshot; None: nothing stops one.
pub fn prune_blocked(
    snaps: &[Snapshot],
    owed: &owed::OwedState,
    host: &str,
) -> Option<&'static str> {
    if snaps.iter().any(|s| s.has_tag(READ_OWED)) {
        Some("a snapshot carries bko-read-owed: the read owed comes first")
    } else if owed.read_all || owed.read_packs.is_some() {
        Some("the state's read-all or read-packs is set: the read owed comes first")
    } else if newest_checked(snaps, host, None).is_none() {
        Some("the group has no checked snapshot")
    } else {
        None
    }
}

/// What step 14 did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Done {
    pub forgotten: Vec<String>,
    /// Of `forgotten`, open question 14's unchecked inconsistent ones.
    pub forgotten_inconsistent: usize,
    /// Of `forgotten`, open question 19's `bko-damaged` ones.
    pub forgotten_damaged: usize,
    pub pruned: bool,
    /// What failed, said: a forget or prune that failed, a state file that
    /// couldn't be used.  The backup stays checked and the repository as
    /// it was (a failed prune's packs read all the same), only its room
    /// not won back.  The run's result carries each.
    pub failed: Vec<String>,
}

/// A step 14 rustic-bko call that a signal stopped (or the stop flag kept
/// from starting): the run's exit path, as at any other step.
fn interrupted(what: &str, e: &crate::rustic::Failed) -> Stop {
    Stop::new(
        Exit::Failed,
        "interrupted",
        format!("stopped by a signal: {what}: {e}"),
    )
}

/// The prune's next due time after LAST.
fn next_due(last: i64, days: u64) -> i64 {
    last.saturating_add(
        i64::try_from(days)
            .unwrap_or(i64::MAX)
            .saturating_mul(86_400),
    )
}

fn rfc(t: i64) -> String {
    bko_holt::report::rfc3339(u64::try_from(t).unwrap_or(0))
}

/// Why the snapshot S, forgotten, falls out (a `forget` line's words).
fn forgotten_why(sel: &Selection, id: &str) -> &'static str {
    if sel.inconsistent.iter().any(|i| i == id) {
        "inconsistent, over 7 days old, not among the newest 3"
    } else if sel.damaged.iter().any(|i| i == id) {
        DAMAGED_WHY
    } else {
        "checked, out of the keep policy"
    }
}

/// Why a `bko-damaged` snapshot goes (open question 19).
const DAMAGED_WHY: &str = "bko-damaged, and this run's snapshot is a checked one made after it: its lost data can't be restored, and kept it makes every prune refuse";

/// The `bko-damaged` snapshots of SNAPS this tool keeps whatever the
/// policy (open question 19 forgets only its own of the run's group, and
/// never one tagged `bko-read-owed`), each with why, oldest first.  A prune
/// refuses while one of them names a blob the index lacks.
pub fn damaged_kept<'a>(snaps: &'a [Snapshot], host: &str) -> Vec<(&'a Snapshot, &'static str)> {
    let mut out: Vec<(&Snapshot, &'static str)> = snaps
        .iter()
        .filter(|s| s.has_tag(DAMAGED_TAG))
        .map(|s| {
            let why = if !s.has_tag(OWN_TAG) {
                "another tool's (no bko-backup tag): never forgotten by this tool"
            } else if s.hostname != host || !s.label.is_empty() {
                "of another group (another host name, or a label): never forgotten by this tool's runs here"
            } else if s.has_tag(READ_OWED) {
                "tagged bko-read-owed: kept until its read is done"
            } else {
                "not forgotten this run"
            };
            (s, why)
        })
        .collect();
    out.sort_by(|a, b| newest_first(b.0, a.0));
    out
}

/// DAMAGED's IDs and times, said in one line.
fn listed(damaged: &[(&Snapshot, &'static str)]) -> String {
    damaged
        .iter()
        .map(|(s, why)| format!("{} ({}, {why})", s.id, s.time))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Run step 14 in R's repository (state DIR, `REPOSITORY_ID`), for the
/// group of HOST: the keep policy KEEP applied (forget by ID), then a
/// prune when one is due and nothing stops it, inside items 1-6.  C's
/// `want` is the run's own snapshot (its first ID), never forgotten and
/// the one tagged around the prune; C follows its ID.  AT is asked at
/// each of items 1-6's points; SAY tells each step.
///
/// A forget or a prune that fails, or a state file that can't be used, is
/// said in `Done::failed`, not an error: what the run backed up is
/// checked, and items 1-6 still read whatever a failed prune wrote.
///
/// # Errors
///
/// A signal (`interrupted`, as at any step: a rustic-bko call stopped, or
/// AT's); a read of the packs written that failed or couldn't run (exit
/// 1, the read stays owed); a damaged pack (exit 6).
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the repository, its state and the run's group, policy, clock, snapshot and hooks; step 14 one part after another"
)]
pub fn step(
    r: &Rustic,
    dir: &Path,
    repository_id: &str,
    host: &str,
    keep: &Keep,
    now: i64,
    c: &mut owed::Tracked,
    at: &mut dyn FnMut(Point) -> Result<(), Stop>,
    say: &mut dyn FnMut(&str),
) -> Result<Done, Stop> {
    fn note(done: &mut Done, say: &mut dyn FnMut(&str), text: String) {
        say(&text);
        done.failed.push(text);
    }
    let mut done = Done::default();
    let snaps = match r.snapshots() {
        Ok(s) => s,
        Err(e) if e.interrupted() => return Err(interrupted("snapshots", &e)),
        Err(e) => {
            note(
                &mut done,
                say,
                format!("no forget or prune this run: the snapshots couldn't be listed ({e})"),
            );
            return Ok(done);
        }
    };
    let sel = select(&snaps, host, c.want.as_deref(), keep, now);
    let unchecked = sel
        .kept
        .iter()
        .filter(|(_, w)| {
            w.contains(&"unchecked") || w.contains(&"inconsistent") || w.contains(&DAMAGED_TAG)
        })
        .count();
    if sel.forget.is_empty() {
        say(&format!(
            "forget: nothing falls out of the keep policy (daily {}, weekly {}, monthly {}); {} kept, {unchecked} of them unchecked",
            keep.daily,
            keep.weekly,
            keep.monthly,
            sel.kept.len()
        ));
    } else {
        for id in &sel.forget {
            let s = snaps.iter().find(|s| &s.id == id);
            say(&format!(
                "forget: snapshot {id} ({}, {})",
                s.map_or("?", |s| s.time.as_str()),
                forgotten_why(&sel, id)
            ));
        }
        for chunk in sel.forget.chunks(FORGET_CHUNK) {
            if let Err(e) = r.forget(chunk) {
                if e.interrupted() {
                    return Err(interrupted("forget", &e));
                }
                let text = format!(
                    "the forget failed ({e}): {} of {} snapshot(s) forgotten, no prune this run; the next run tries again",
                    done.forgotten.len(),
                    sel.forget.len()
                );
                note(&mut done, say, text);
                return Ok(done);
            }
            done.forgotten.extend(chunk.iter().cloned());
            done.forgotten_inconsistent += chunk
                .iter()
                .filter(|i| sel.inconsistent.contains(i))
                .count();
            // Open question 19: each damaged one's record, in run.log.
            for id in chunk.iter().filter(|i| sel.damaged.contains(i)) {
                done.forgotten_damaged += 1;
                let s = snaps.iter().find(|s| &s.id == id);
                say(&format!(
                    "forgot bko-damaged snapshot {id} ({}): a checked one made after it is this run's; this line is its record",
                    s.map_or("?", |s| s.time.as_str())
                ));
            }
        }
        say(&format!(
            "forgot {} snapshot(s); {} kept, {unchecked} of them unchecked",
            done.forgotten.len(),
            sel.kept.len()
        ));
    }
    // The prune.
    let snaps = match r.snapshots() {
        Ok(s) => s,
        Err(e) if e.interrupted() => return Err(interrupted("snapshots", &e)),
        Err(e) => {
            note(
                &mut done,
                say,
                format!("no prune this run: the snapshots couldn't be listed ({e})"),
            );
            return Ok(done);
        }
    };
    let st = match owed::load(dir) {
        Ok(st) => st,
        Err(e) => {
            note(
                &mut done,
                say,
                format!(
                    "no prune this run: the state's read-all or read-packs can't be read ({e})"
                ),
            );
            return Ok(done);
        }
    };
    if let Some(why) = prune_blocked(&snaps, &st, host) {
        say(&format!("no prune this run: {why}"));
        return Ok(done);
    }
    let last = match last_prune(dir, repository_id) {
        Ok(l) => l,
        Err(e) => {
            say(&format!(
                "the state's pruned can't be used ({e}): counted as none recorded"
            ));
            None
        }
    };
    let Some(last) = last else {
        if let Err(e) = record_prune(dir, repository_id, now) {
            note(
                &mut done,
                say,
                format!("the state's pruned couldn't be written ({e}): no prune this run"),
            );
            return Ok(done);
        }
        say(&format!(
            "no prune recorded for this repository: the first is due in {} day(s)",
            keep.prune_days
        ));
        return Ok(done);
    };
    if !prune_due(last, now, keep.prune_days) {
        say(&format!(
            "no prune this run: the last was at {}, the next is due at {}",
            rfc(last),
            rfc(next_due(last, keep.prune_days))
        ));
        return Ok(done);
    }
    // Open question 19: the damaged snapshots still kept, said; a prune
    // refuses while one names a blob the index lacks (it is tried all the
    // same: their blobs may have come back, and it refuses before it
    // writes anything).
    let kept_damaged = damaged_kept(&snaps, host);
    if !kept_damaged.is_empty() {
        say(&format!(
            "prune: {} bko-damaged snapshot(s) kept: {}; rustic-bko's prune refuses while one of them names a blob the index lacks",
            kept_damaged.len(),
            listed(&kept_damaged)
        ));
    }
    say("prune: the packs it writes are read in full after it");
    let mut said: Vec<String> = Vec::new();
    // The prune's own failure, said (None: it passed, or never ran).
    let mut prune_err: Option<String> = None;
    let mut record_err: Option<String> = None;
    let mut action = || -> Result<(), Stop> {
        let pruned = r.prune();
        // Tried to its own end: the next is due in prune_days whatever
        // came of it.  One a signal stopped, or that never started, isn't
        // recorded: it is due again once its owed read is done.
        let stopped = pruned
            .as_ref()
            .is_err_and(crate::rustic::Failed::interrupted);
        if !stopped {
            if let Err(e) = record_prune(dir, repository_id, now) {
                record_err = Some(format!(
                    "the state's pruned couldn't be written ({e}): the next run may prune again"
                ));
            }
        }
        match pruned {
            Ok(()) => Ok(()),
            Err(e) if stopped => {
                prune_err = Some(format!("the prune was stopped ({e})"));
                Err(Stop::new(
                    Exit::Failed,
                    "prune_stopped",
                    format!(
                        "the prune was stopped ({e}); the packs it may have written were read all the same, and the next run prunes again"
                    ),
                ))
            }
            Err(e) => {
                prune_err = Some(format!("the prune failed ({e})"));
                Err(Stop::new(
                    Exit::Failed,
                    "prune_failed",
                    format!(
                        "the prune failed ({e}); the packs it may have written were read all the same, and the next prune is tried in {} day(s)",
                        keep.prune_days
                    ),
                ))
            }
        }
    };
    let out = owed::around_pack_writes(r, dir, repository_id, host, c, &mut action, at, &mut |l| {
        said.push(l.to_string());
    });
    for l in &said {
        say(l);
    }
    if let Some(e) = record_err {
        note(&mut done, say, e);
    }
    match out {
        Ok(()) => {
            done.pruned = true;
            say("pruned");
        }
        // Items 4-6 passed after the prune's own failure.
        Err(e) if e.code == "prune_failed" || e.code == "prune_stopped" => {
            let lost_blobs = e.text.contains("is missing in index");
            note(&mut done, say, e.text);
            if e.code == "prune_failed" && lost_blobs && !kept_damaged.is_empty() {
                note(
                    &mut done,
                    say,
                    format!(
                        "no prune can pass while these bko-damaged snapshot(s) are kept and their lost blobs missing: {}; forgetting them is the user's call",
                        kept_damaged
                            .iter()
                            .map(|(s, _)| s.id.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
            }
        }
        Err(e) => {
            if let Some(p) = prune_err {
                say(&format!(
                    "{p}, and the read of the packs it may have written didn't happen: it stays owed to the next run's step 11"
                ));
            }
            return Err(e);
        }
    }
    Ok(done)
}

/// A dry run's step 14 (Run step 14 isn't run): what a real run would
/// forget, by the snapshots now (the run's own not among them yet), and
/// the prune's state.  Writes nothing.
pub fn preview(
    r: &Rustic,
    dir: &Path,
    repository_id: &str,
    host: &str,
    keep: &Keep,
    now: i64,
    say: &mut dyn FnMut(&str),
) {
    let snaps = match r.snapshots() {
        Ok(s) => s,
        Err(e) => {
            say(&format!(
                "would forget: not known, the snapshots couldn't be listed ({e})"
            ));
            return;
        }
    };
    let sel = select(&snaps, host, None, keep, now);
    say(&format!(
        "step 14 (computed by the snapshots now; a real run's own, once checked, takes the newest slots, so one more of today's may go): keep policy daily {}, weekly {}, monthly {}",
        keep.daily, keep.weekly, keep.monthly
    ));
    // Open question 19's, which the run's own snapshot, once checked,
    // makes go: kept by `select` with no run's own.
    let damaged: Vec<&String> = sel
        .kept
        .iter()
        .filter(|(_, w)| w.as_slice() == [DAMAGED_TAG])
        .map(|(i, _)| i)
        .collect();
    if sel.forget.is_empty() && damaged.is_empty() {
        say("would forget nothing");
    }
    for id in &sel.forget {
        let s = snaps.iter().find(|s| &s.id == id);
        say(&format!(
            "would forget snapshot {id} ({}, {})",
            s.map_or("?", |s| s.time.as_str()),
            forgotten_why(&sel, id)
        ));
    }
    let mut damaged: Vec<&Snapshot> = damaged
        .iter()
        .filter_map(|id| snaps.iter().find(|s| &s.id == *id))
        .collect();
    damaged.sort_by(|a, b| newest_first(b, a));
    for s in damaged {
        say(&format!(
            "would forget snapshot {} ({}, bko-damaged, once this run's own snapshot is checked: a checked one made after it; its lost data can't be restored, and kept it makes every prune refuse)",
            s.id, s.time
        ));
    }
    let kept_damaged: Vec<(&Snapshot, &'static str)> = damaged_kept(&snaps, host)
        .into_iter()
        .filter(|(s, _)| {
            !sel.kept
                .iter()
                .any(|(i, w)| *i == s.id && w.as_slice() == [DAMAGED_TAG])
        })
        .collect();
    if !kept_damaged.is_empty() {
        say(&format!(
            "{} bko-damaged snapshot(s) kept: {}; rustic-bko's prune refuses while one of them names a blob the index lacks",
            kept_damaged.len(),
            listed(&kept_damaged)
        ));
    }
    let other = snaps
        .iter()
        .filter(|s| s.hostname == host && s.label.is_empty() && !s.has_tag(OWN_TAG))
        .count();
    if other > 0 {
        say(&format!(
            "{other} snapshot(s) of this host another tool saved (no {OWN_TAG} tag: bko-stick-backup's): never forgotten by this tool"
        ));
    }
    let blocked = owed::load(dir)
        .map(|st| prune_blocked(&snaps, &st, host))
        .unwrap_or(Some("the state's read-all or read-packs can't be read"));
    if let Some(why) = blocked {
        say(&format!(
            "prune: blocked now ({why}); a real run's step 11 reads what is owed first"
        ));
    }
    match last_prune(dir, repository_id) {
        Err(e) => say(&format!(
            "prune: the state's pruned can't be used ({e}): a real run counts it as none, records now and prunes in {} day(s)",
            keep.prune_days
        )),
        Ok(None) => say(&format!(
            "prune: none recorded: a real run records now, the first due in {} day(s)",
            keep.prune_days
        )),
        Ok(Some(last)) if prune_due(last, now, keep.prune_days) => say(&format!(
            "prune: due (the last at {}): a real run prunes, then reads the packs it writes in full",
            rfc(last)
        )),
        Ok(Some(last)) => say(&format!(
            "prune: not due (the last at {}, the next at {})",
            rfc(last),
            rfc(next_due(last, keep.prune_days))
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: usize) -> String {
        format!("{n:064x}")
    }

    /// A snapshot of host H at the UTC time T (RFC 3339, `Z` or an
    /// offset), tagged TAGS.
    fn snap(n: usize, t: &str, h: &str, tags: &[&str]) -> Snapshot {
        Snapshot {
            id: id(n),
            original: None,
            time: t.into(),
            utc: crate::rustic::parse::utc(t).unwrap(),
            hostname: h.into(),
            label: String::new(),
            paths: vec!["/".into()],
            tags: std::iter::once(OWN_TAG)
                .chain(tags.iter().copied())
                .map(str::to_string)
                .collect(),
            error_count: 0,
        }
    }

    /// `snap`'s, saved by another tool (no `bko-backup` tag).
    fn foreign(n: usize, t: &str, h: &str, tags: &[&str]) -> Snapshot {
        let mut s = snap(n, t, h, tags);
        s.tags.retain(|t| t != OWN_TAG);
        s
    }

    fn at(s: &str) -> i64 {
        crate::rustic::parse::utc(s).unwrap().0
    }

    const POLICY: Keep = Keep {
        daily: 7,
        weekly: 5,
        monthly: 12,
        prune_days: 7,
    };

    #[test]
    fn civil_dates() {
        let c = civil(at("2026-12-22T10:00:00Z"));
        assert_eq!((c.year, c.month, c.yday, c.iso_week), (2026, 12, 356, 52));
        // 2021-01-03 is in ISO week 53 of 2020; 2024-12-30 in week 1 of
        // 2025; 2020-12-31 (a leap year's 366th day) in week 53.
        assert_eq!(civil(at("2021-01-03T12:00:00Z")).iso_week, 53);
        assert_eq!(civil(at("2024-12-30T12:00:00Z")).iso_week, 1);
        let c = civil(at("2020-12-31T12:00:00Z"));
        assert_eq!((c.yday, c.iso_week), (366, 53));
        assert_eq!(civil(at("2026-01-01T00:00:00Z")).iso_week, 1);
        assert_eq!(civil(at("2027-01-01T00:00:00Z")).iso_week, 53);
        let c = civil(at("1969-12-31T23:59:59Z"));
        assert_eq!((c.year, c.month, c.yday), (1969, 12, 365));
        assert_eq!(civil(at("2024-03-01T00:00:00Z")).yday, 61);
    }

    #[test]
    fn days_in_the_snapshot_s_own_offset() {
        // 23:30 at +02:00 on the 21st is 21:30Z: the 21st either way; 00:30
        // at +02:00 on the 22nd is 22:30Z on the 21st: the 22nd for rustic.
        let a = snap(1, "2026-12-22T00:30:00+02:00", "h", &[]);
        assert_eq!(offset_of(&a), 7200);
        assert_eq!(civil_of(&a).yday, 356);
        let b = snap(2, "2026-12-21T19:00:00-05:00", "h", &[]);
        assert_eq!(offset_of(&b), -18_000);
        assert_eq!(civil_of(&b).yday, 355, "00:00Z on the 22nd");
        assert_eq!(offset_of(&snap(3, "2026-12-21T19:00:00Z", "h", &[])), 0);
    }

    /// A month of daily runs, some failed (unchecked), some twice a day:
    /// the policy runs over the checked ones alone, an unchecked one never
    /// taking a day's slot nor being forgotten.
    #[test]
    fn a_series_of_mixed_days() {
        let mut snaps = Vec::new();
        let mut n = 0;
        let mut push = |day: u32, hour: u32, tags: &[&str]| {
            n += 1;
            let t = format!("2026-12-{day:02}T{hour:02}:00:00Z");
            snaps.push(snap(n, &t, "h", tags));
            n
        };
        // Dec 1-21, one checked run a day at 02:00, ...
        let mut by_day = std::collections::BTreeMap::new();
        for d in 1..=21 {
            by_day.insert(d, push(d, 2, &[]));
        }
        // ... a second checked one on the 20th and 21st, ...
        let second20 = push(20, 14, &[]);
        let second21 = push(21, 14, &[]);
        // ... and the 22nd's own run failed its read-back (unchecked)
        // after the 21st's two: the newest snapshot of the 21st and 22nd.
        let failed22 = push(22, 2, &["bko-unchecked"]);
        let failed18 = push(18, 20, &["bko-unchecked"]);
        let other = {
            n += 1;
            snaps.push(snap(n, "2026-12-10T05:00:00Z", "other", &[]));
            n
        };
        let sel = select(&snaps, "h", None, &POLICY, at("2026-12-22T12:00:00Z"));
        let kept: std::collections::BTreeSet<String> =
            sel.kept.iter().map(|(i, _)| i.clone()).collect();
        // Daily: the newest of each of the last 7 checked days (21 .. 15),
        // the 22nd having none checked; the 21st's and 20th's newest are
        // their second runs.
        let mut want = vec![second21, second20];
        want.extend((15..=19).map(|d| by_day[&d]));
        // Weekly (ISO weeks, Monday first): the 21st (week 52) is a daily
        // already; the newest of week 51 (Dec 14-20) is the 20th's second;
        // week 50 (Dec 7-13): the 13th; week 49 (Nov 30-Dec 6): the 6th.
        // Monthly: December's newest (the 21st's), then the oldest
        // snapshot of the list, the 1st, takes a weekly and monthly slot
        // (rustic's last-of-list rule).
        want.extend([by_day[&13], by_day[&6], by_day[&1]]);
        want.extend([failed22, failed18]);
        let want: std::collections::BTreeSet<String> = want.into_iter().map(id).collect();
        assert_eq!(kept, want, "{:#?}", sel.kept);
        assert!(!kept.contains(&id(other)), "another group isn't this one's");
        assert!(!sel.forget.contains(&id(other)));
        // The rest of the checked ones fall out, oldest first.
        let mut gone: Vec<u32> = (2..=12).filter(|d| *d != 6).collect();
        gone.push(14);
        gone.extend([20, 21]);
        let gone: Vec<String> = gone.iter().map(|d| id(by_day[d])).collect();
        assert_eq!(sel.forget, gone);
        for (i, why) in &sel.kept {
            if *i == id(failed22) || *i == id(failed18) {
                assert_eq!(why, &["unchecked"]);
            }
            if *i == id(second21) {
                assert_eq!(why, &["daily", "weekly", "monthly", "newest"]);
            }
        }
        // The order of the list doesn't matter.
        let mut shuffled = snaps.clone();
        shuffled.reverse();
        assert_eq!(
            select(&shuffled, "h", None, &POLICY, at("2026-12-22T12:00:00Z")).forget,
            sel.forget
        );
    }

    /// Over months: weekly and monthly slots, and a policy of 0s keeping
    /// the newest checked one alone.
    #[test]
    fn weeks_and_months() {
        let mut snaps = Vec::new();
        // One checked snapshot every 3 days from 2026-01-01 to 2026-12-31.
        let start = at("2026-01-01T12:00:00Z");
        let mut i = 0;
        while start + i * 3 * 86_400 <= at("2026-12-31T12:00:00Z") {
            let secs = start + i * 3 * 86_400;
            let t = bko_holt::report::rfc3339(u64::try_from(secs).unwrap());
            snaps.push(snap(usize::try_from(i).unwrap() + 1, &t, "h", &[]));
            i += 1;
        }
        let k = Keep {
            daily: 2,
            weekly: 3,
            monthly: 4,
            prune_days: 7,
        };
        let sel = select(&snaps, "h", None, &k, at("2027-01-01T00:00:00Z"));
        let kept: Vec<String> = sel
            .kept
            .iter()
            .map(|(i, _)| snaps.iter().find(|s| &s.id == i).unwrap().time[..10].to_string())
            .collect();
        // The last is Dec 30 (week 53, Dec 28 - Jan 3).  Daily: Dec 30,
        // Dec 27; weekly: Dec 30, Dec 27 (week 52), Dec 24 and 21 (52:
        // no), Dec 18 (51); monthly: Dec 30, Nov 30, Oct 31, Sep 28; the
        // oldest, Jan 1, gets no slot (none left of any kind).
        assert_eq!(
            kept,
            [
                "2026-12-30",
                "2026-12-27",
                "2026-12-18",
                "2026-11-30",
                "2026-10-31",
                "2026-09-28",
            ],
            "{:#?}",
            sel.kept
        );
        assert_eq!(sel.forget.len() + sel.kept.len(), snaps.len());
        let none = Keep {
            daily: 0,
            weekly: 0,
            monthly: 0,
            prune_days: 7,
        };
        let sel = select(&snaps, "h", None, &none, at("2027-01-01T00:00:00Z"));
        assert_eq!(sel.kept.len(), 1);
        assert_eq!(sel.kept[0].1, ["newest"]);
        assert_eq!(sel.forget.len(), snaps.len() - 1);
    }

    /// Never forgotten: unchecked, bko-read-owed, the newest checked; a
    /// bko-damaged one with no run's own checked (a dry run's); open
    /// question 14's inconsistent ones after 7 days, the newest 3 kept.
    #[test]
    fn what_is_never_forgotten() {
        let now = at("2026-12-22T12:00:00Z");
        let snaps = vec![
            // The oldest of the list: rustic's last-of-list rule gives it
            // slots, so 3 isn't the one that gets them.
            snap(14, "2026-12-01T01:00:00Z", "h", &[]),
            snap(1, "2026-12-01T02:00:00Z", "h", &["bko-unchecked"]),
            snap(
                2,
                "2026-12-01T03:00:00Z",
                "h",
                &["bko-unchecked", "bko-damaged"],
            ),
            snap(3, "2026-12-01T04:00:00Z", "h", &["bko-read-owed"]),
            snap(4, "2026-12-01T05:00:00Z", "h", &[]),
            snap(
                5,
                "2026-12-02T01:00:00Z",
                "h",
                &["bko-unchecked", "inconsistent:boot"],
            ),
            snap(
                6,
                "2026-12-02T02:00:00Z",
                "h",
                &["bko-unchecked", "inconsistent:layout"],
            ),
            snap(
                7,
                "2026-12-02T03:00:00Z",
                "h",
                &["bko-unchecked", "inconsistent:packages"],
            ),
            snap(
                8,
                "2026-12-03T01:00:00Z",
                "h",
                &["bko-unchecked", "inconsistent:boot"],
            ),
            snap(
                9,
                "2026-12-16T01:00:00Z",
                "h",
                &["bko-unchecked", "inconsistent:boot"],
            ),
            snap(
                10,
                "2026-12-16T02:00:00Z",
                "h",
                &["bko-unchecked", "inconsistent:boot", "bko-damaged"],
            ),
            snap(11, "2026-12-16T03:00:00Z", "h", &[]),
            snap(12, "2026-12-16T04:00:00Z", "h", &[]),
            // Newer than the newest checked: kept, whatever its age.
            snap(
                13,
                "2026-12-17T04:00:00Z",
                "h",
                &["bko-unchecked", "inconsistent:boot"],
            ),
        ];
        let sel = select(&snaps, "h", None, &POLICY, now);
        // 4 (Dec 1's newest checked) has its daily slot, 14 the oldest's;
        // 3, tagged bko-read-owed, falls out of the policy but is kept; 11
        // falls out (12 is the 16th's newest).  Of the inconsistent ones older than
        // 12: 9 (6 days old), 8, 7 kept (the newest 3), 6 and 5 forgotten.
        assert_eq!(sel.forget, [id(5), id(6), id(11)]);
        let why = |n: usize| {
            sel.kept
                .iter()
                .find(|(i, _)| *i == id(n))
                .unwrap()
                .1
                .clone()
        };
        assert_eq!(why(3), ["bko-read-owed"]);
        assert_eq!(why(4), ["daily", "weekly"]);
        assert_eq!(why(14), ["daily", "weekly", "monthly"]);
        assert_eq!(why(1), ["unchecked"]);
        assert_eq!(why(2), ["bko-damaged"]);
        assert_eq!(why(10), ["bko-damaged"]);
        assert!(sel.damaged.is_empty());
        assert_eq!(why(13), ["unchecked"]);
        assert_eq!(why(9), ["inconsistent"]);
        assert_eq!(why(12), ["daily", "weekly", "monthly", "newest"]);
        // No checked snapshot: nothing forgotten.
        let only: Vec<Snapshot> = snaps
            .iter()
            .filter(|s| s.has_tag(UNCHECKED))
            .cloned()
            .collect();
        assert!(select(&only, "h", None, &POLICY, now).forget.is_empty());
        // The newest checked one is tagged bko-read-owed: kept, once.
        let one = [snap(1, "2026-12-01T02:00:00Z", "h", &["bko-read-owed"])];
        let sel = select(&one, "h", None, &POLICY, now);
        assert_eq!(
            sel.kept[0].1,
            ["daily", "weekly", "monthly", "newest", "bko-read-owed"]
        );
    }

    /// The run's own snapshot, checked moments before, is never forgotten
    /// whatever its time says: stamped hours before another of the same
    /// day (a clock running fast, then set right), or years back (a dead
    /// RTC) in a repository over a year old.
    #[test]
    fn the_run_s_own_snapshot_is_kept() {
        let now = at("2026-12-22T12:00:00Z");
        let mut snaps = Vec::new();
        for d in 1..=21 {
            snaps.push(snap(d, &format!("2026-12-{d:02}T02:00:00Z"), "h", &[]));
        }
        // A run at 10:00 by a clock hours fast, then the run that NTP set
        // right, at 06:00 the same day: its snapshot sorts below.
        snaps.push(snap(30, "2026-12-22T10:00:00Z", "h", &[]));
        snaps.push(snap(31, "2026-12-22T06:00:00Z", "h", &[]));
        let before = select(&snaps, "h", None, &POLICY, now);
        assert!(before.forget.contains(&id(31)), "the bug: {before:#?}");
        let sel = select(&snaps, "h", Some(&id(31)), &POLICY, now);
        assert!(!sel.forget.contains(&id(31)), "{sel:#?}");
        let why = &sel.kept.iter().find(|(i, _)| *i == id(31)).unwrap().1;
        assert_eq!(why, &["this run"]);
        // The rest as before.
        let mut rest = before.forget.clone();
        rest.retain(|i| *i != id(31));
        assert_eq!(sel.forget, rest);
        // By its first ID: step 12's tags saved it anew.
        let mut renamed = snaps.clone();
        let last = renamed.last_mut().unwrap();
        last.original = Some(id(31));
        last.id = id(32);
        let sel = select(&renamed, "h", Some(&id(31)), &POLICY, now);
        assert!(!sel.forget.contains(&id(32)), "{sel:#?}");

        // A dead RTC: 400 daily snapshots, the run's own stamped 2000.
        let mut snaps = Vec::new();
        let start = at("2025-11-01T03:00:00Z");
        for k in 0..400 {
            let t = bko_holt::report::rfc3339(u64::try_from(start + k * 86_400).unwrap());
            snaps.push(snap(usize::try_from(k).unwrap() + 1, &t, "h", &[]));
        }
        snaps.push(snap(9999, "2000-01-01T00:05:00Z", "h", &[]));
        let before = select(&snaps, "h", None, &POLICY, now);
        assert!(before.forget.contains(&id(9999)), "the bug: no slot left");
        let sel = select(&snaps, "h", Some(&id(9999)), &POLICY, now);
        assert!(!sel.forget.contains(&id(9999)));
        assert_eq!(sel.forget.len(), before.forget.len() - 1);
    }

    /// Open question 19: a bko-damaged snapshot of this tool's, of the
    /// group, goes once the run's own snapshot is checked (made after it,
    /// whatever the clocks stamped); another checked one's later time
    /// doesn't make it go; another tool's, another group's, one tagged
    /// bko-read-owed and the run's own stay.
    #[test]
    fn damaged_ones_go_once_a_checked_one_is_made_after_them() {
        let now = at("2026-12-22T12:00:00Z");
        let mut snaps = Vec::new();
        for d in 1..=20 {
            snaps.push(snap(d, &format!("2026-12-{d:02}T02:00:00Z"), "h", &[]));
        }
        let dmg = |n, t: &str, extra: &[&str]| {
            let mut tags = vec!["bko-unchecked", "bko-damaged"];
            tags.extend_from_slice(extra);
            snap(n, t, "h", &tags)
        };
        // 40, older than most checked ones; 41, stamped in the future by a
        // clock running fast at its run (after the run's own below);
        // 42, also inconsistent:boot (damage decides); 43 tagged
        // bko-read-owed.
        snaps.push(dmg(40, "2026-12-05T03:00:00Z", &[]));
        snaps.push(dmg(41, "2027-03-01T00:00:00Z", &[]));
        snaps.push(dmg(42, "2026-12-03T03:00:00Z", &["inconsistent:boot"]));
        snaps.push(dmg(43, "2026-12-04T03:00:00Z", &["bko-read-owed"]));
        // Another tool's and another group's, damaged too.
        snaps.push(foreign(
            50,
            "2026-12-06T03:00:00Z",
            "h",
            &["bko-unchecked", "bko-damaged"],
        ));
        snaps.push(snap(
            51,
            "2026-12-06T04:00:00Z",
            "old-name",
            &["bko-unchecked", "bko-damaged"],
        ));
        // The run's own, checked, stamped before the 20th's (a clock set
        // back): made after every snapshot above all the same.
        snaps.push(snap(60, "2026-12-19T23:00:00Z", "h", &[]));
        let without: Vec<Snapshot> = snaps
            .iter()
            .filter(|s| !s.has_tag(DAMAGED_TAG))
            .cloned()
            .collect();
        let policy = select(&without, "h", Some(&id(60)), &POLICY, now);

        // No run's own (a dry run): every damaged one kept, though checked
        // ones stamped after 40 and 42 are there.
        let sel = select(&snaps, "h", None, &POLICY, now);
        assert!(sel.damaged.is_empty(), "{sel:#?}");
        for n in [40, 41, 42] {
            assert!(!sel.forget.contains(&id(n)));
            let why = &sel.kept.iter().find(|(i, _)| *i == id(n)).unwrap().1;
            assert_eq!(why, &["bko-damaged"], "{n}");
        }

        // The run's own checked: 42, 40 and 41 go, oldest first; the
        // policy's picks as without them.
        let sel = select(&snaps, "h", Some(&id(60)), &POLICY, now);
        assert_eq!(sel.damaged, [id(42), id(40), id(41)], "{sel:#?}");
        let mut want = policy.forget.clone();
        want.extend([id(42), id(40), id(41)]);
        want.sort_by_key(|i| snaps.iter().find(|s| &s.id == i).unwrap().utc);
        assert_eq!(sel.forget, want);
        assert!(sel.inconsistent.is_empty(), "42 is damaged first");
        let why = |n: usize| {
            sel.kept
                .iter()
                .find(|(i, _)| *i == id(n))
                .map(|k| k.1.clone())
        };
        assert_eq!(why(43).unwrap(), ["bko-damaged", "bko-read-owed"]);
        assert!(why(60).unwrap().contains(&"this run"));
        assert!(why(20).unwrap().contains(&"newest"));
        for n in [50, 51] {
            assert!(why(n).is_none() && !sel.forget.contains(&id(n)), "{n}");
        }
        assert_eq!(forgotten_why(&sel, &id(41)), DAMAGED_WHY);

        // The run's own not checked (it never reaches step 14 so), or
        // the run's own given as a damaged one: none goes.
        let mut unchecked_own = snaps.clone();
        unchecked_own
            .last_mut()
            .unwrap()
            .tags
            .push(UNCHECKED.into());
        let sel = select(&unchecked_own, "h", Some(&id(60)), &POLICY, now);
        assert!(sel.damaged.is_empty(), "{sel:#?}");
        let sel = select(&snaps, "h", Some(&id(41)), &POLICY, now);
        assert!(sel.damaged.is_empty() && !sel.forget.contains(&id(41)));
        let why = &sel.kept.iter().find(|(i, _)| *i == id(41)).unwrap().1;
        assert_eq!(why, &["bko-damaged", "this run"]);

        // What is kept beside the policy, and why.
        let kept = damaged_kept(&snaps, "h");
        let kept: Vec<(String, &str)> = kept.iter().map(|(s, w)| (s.id.clone(), *w)).collect();
        assert_eq!(kept.len(), 6, "{kept:#?}");
        let w = |n: usize| kept.iter().find(|(i, _)| *i == id(n)).unwrap().1;
        assert!(w(50).contains("another tool's"));
        assert!(w(51).contains("another group"));
        assert!(w(43).contains("bko-read-owed"));
        assert_eq!(kept[0].0, id(42), "oldest first");
    }

    /// Another tool's snapshots in the same group (bko-stick-backup's: the
    /// same host, no label, checked once its read-back passed, no
    /// `bko-backup` tag) are neither kept nor forgotten, nor take a slot.
    #[test]
    fn another_tool_s_snapshots_are_left_alone() {
        let now = at("2026-12-22T12:00:00Z");
        let mut snaps = Vec::new();
        for d in 1..=21 {
            snaps.push(snap(d, &format!("2026-12-{d:02}T02:00:00Z"), "h", &[]));
        }
        let own_only = select(&snaps, "h", None, &POLICY, now);
        // A stick backup on most days, a later one the same day.
        for d in 1..=21 {
            snaps.push(foreign(
                100 + d,
                &format!("2026-12-{d:02}T20:00:00Z"),
                "h",
                &[],
            ));
        }
        snaps.push(foreign(
            200,
            "2026-12-03T21:00:00Z",
            "h",
            &["bko-unchecked"],
        ));
        let sel = select(&snaps, "h", None, &POLICY, now);
        assert_eq!(sel, own_only, "the stick's take no slot, none forgotten");
        assert!(sel.forget.iter().all(|i| *i < id(100)));
    }

    /// A partial snapshot (`partial:N`) takes its slot as a checked one,
    /// but the newest complete checked one is kept beside it: the last
    /// full copy of what later runs couldn't read.
    #[test]
    fn the_newest_complete_one_is_kept() {
        let now = at("2026-12-22T12:00:00Z");
        let k = Keep {
            daily: 3,
            weekly: 0,
            monthly: 0,
            prune_days: 7,
        };
        let mut snaps = vec![snap(1, "2026-12-10T02:00:00Z", "h", &[])];
        for d in 11..=21 {
            snaps.push(snap(
                d,
                &format!("2026-12-{d:02}T02:00:00Z"),
                "h",
                &["partial:2"],
            ));
        }
        let sel = select(&snaps, "h", None, &k, now);
        assert!(!sel.forget.contains(&id(1)), "{sel:#?}");
        let why = &sel.kept.iter().find(|(i, _)| *i == id(1)).unwrap().1;
        assert_eq!(why, &["complete"]);
        assert_eq!(sel.kept.len(), 4, "3 days and the complete one");
        // A newer complete one: the older one goes.
        snaps.push(snap(40, "2026-12-15T05:00:00Z", "h", &[]));
        let sel = select(&snaps, "h", None, &k, now);
        assert!(sel.forget.contains(&id(1)));
        assert!(!sel.forget.contains(&id(40)));
    }

    #[test]
    fn prunes_due() {
        let d = 86_400;
        assert!(!prune_due(1000, 1000 + 7 * d - 1, 7));
        assert!(prune_due(1000, 1000 + 7 * d, 7));
        assert!(prune_due(1000, 999, 7), "a clock set back");
        assert!(!prune_due(0, d - 1, 1));
        assert!(prune_due(0, d, 1));
    }

    #[test]
    fn prunes_blocked() {
        let snaps = [snap(1, "2026-12-01T02:00:00Z", "h", &[])];
        let none = owed::OwedState::default();
        assert_eq!(prune_blocked(&snaps, &none, "h"), None);
        assert!(
            prune_blocked(&snaps, &none, "x")
                .unwrap()
                .contains("no checked")
        );
        let all = owed::OwedState {
            read_all: true,
            read_packs: None,
        };
        assert!(
            prune_blocked(&snaps, &all, "h")
                .unwrap()
                .contains("read-all")
        );
        let packs = owed::OwedState {
            read_all: false,
            read_packs: Some(String::new()),
        };
        assert!(prune_blocked(&snaps, &packs, "h").is_some());
        let tagged = [snap(1, "2026-12-01T02:00:00Z", "h", &["bko-read-owed"])];
        assert!(
            prune_blocked(&tagged, &none, "h")
                .unwrap()
                .contains("bko-read-owed")
        );
    }

    #[test]
    fn prune_records() {
        let t = bko_holt::testutil::TempDir::new("bkob-forget");
        let d = t.path().join("st");
        state::ensure_dir(&d).unwrap();
        assert_eq!(last_prune(&d, "r1").unwrap(), None);
        record_prune(&d, "r1", 1_797_465_599).unwrap();
        assert_eq!(last_prune(&d, "r1").unwrap(), Some(1_797_465_599));
        assert_eq!(last_prune(&d, "r2").unwrap(), None, "another repository's");
        let text = state::read_state_file(&d, PRUNED).unwrap().unwrap();
        assert!(text.contains("2026-12-16T23:59:59Z"), "{text}");
        state::write_file(&d, PRUNED, b"nope").unwrap();
        assert!(last_prune(&d, "r1").is_err());
    }
}
