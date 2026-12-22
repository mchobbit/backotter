//! Run step 14, forget and prune (docs/design/bko-backup.md, open
//! questions 5 and 14; build step BB11).
//!
//! - The keep policy (`keep.daily`, `weekly`, `monthly` of config.json, 7,
//!   5 and 12 by default) is computed here, as rustic's `forget
//!   --keep-daily D --keep-weekly W --keep-monthly M` computes it, over the
//!   run's group's (its host, no label) checked snapshots alone: those
//!   without `bko-unchecked` (a `bko-damaged` one has it too).  An
//!   unchecked snapshot never takes a slot and is never forgotten for one;
//!   the newest checked snapshot and any tagged `bko-read-owed` are never
//!   forgotten.  The ones that fall out are forgotten by ID (`forget
//!   ID...`), never by a policy of rustic-bko's.
//! - Open question 14: an unchecked snapshot whose read-back was skipped
//!   for a failed consistency check (`inconsistent:WHAT`), not
//!   `bko-damaged` nor `bko-read-owed`, older than the group's newest
//!   checked one, is forgotten once 7 days old, the newest 3 such kept.  A
//!   read-back failure's is never forgotten.
//! - `prune` every `keep.prune_days` days (state's `pruned`), never while
//!   a read is owed (a snapshot tagged `bko-read-owed`, or state's
//!   `read-all` or `read-packs`), nor with no checked snapshot in the
//!   group; it runs inside step 14's items 1-6 (`owed::around_pack_writes`),
//!   so the packs it writes are read in full before anything relies on
//!   them.  With no `pruned` (a new machine, or one for another repository)
//!   the days are counted from this run.

use super::decide::{DAMAGED_TAG, READ_OWED, newest_checked};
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
    /// `bko-read-owed`, `unchecked`, `inconsistent`).
    pub kept: Vec<(String, Vec<&'static str>)>,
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

/// The keep policy over SNAPS (the repository's snapshots): the group of
/// HOST with no label, KEEP's counts, NOW in seconds since 1970 (open
/// question 14's age).  Snapshots of other groups are neither kept nor
/// forgotten here.
pub fn select(snaps: &[Snapshot], host: &str, keep: &Keep, now: i64) -> Selection {
    let group: Vec<&Snapshot> = snaps
        .iter()
        .filter(|s| s.hostname == host && s.label.is_empty())
        .collect();
    let is_checked = |s: &Snapshot| !s.has_tag(UNCHECKED) && !s.has_tag(DAMAGED_TAG);
    let mut checked: Vec<&Snapshot> = group.iter().copied().filter(|s| is_checked(s)).collect();
    checked.sort_by(|a, b| newest_first(a, b));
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
    // Open question 14's: the group's inconsistent snapshots older than its
    // newest checked one.
    let newest = checked.first().map(|s| s.utc);
    let mut unchecked: Vec<&Snapshot> = group.iter().copied().filter(|s| !is_checked(s)).collect();
    unchecked.sort_by(|a, b| newest_first(a, b));
    let mut inconsistent = 0;
    for s in unchecked {
        let eligible = s.tags.iter().any(|t| t.starts_with("inconsistent:"))
            && !s.has_tag(DAMAGED_TAG)
            && !s.has_tag(READ_OWED)
            && newest.is_some_and(|n| s.utc < n);
        if !eligible {
            sel.kept.push((s.id.clone(), vec!["unchecked"]));
            continue;
        }
        inconsistent += 1;
        if inconsistent > INCONSISTENT_KEPT && now - s.utc.0 >= INCONSISTENT_AGE {
            forget.push(s);
        } else {
            sel.kept.push((s.id.clone(), vec!["inconsistent"]));
        }
    }
    forget.sort_by(|a, b| newest_first(b, a));
    sel.forget = forget.iter().map(|s| s.id.clone()).collect();
    sel.kept.sort_by(|a, b| {
        let t = |id: &str| {
            group
                .iter()
                .find(|s| s.id == id)
                .map(|s| (s.utc, s.id.clone()))
        };
        t(&b.0).cmp(&t(&a.0))
    });
    sel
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
    pub pruned: bool,
    /// A forget or prune that failed, said: the backup stays checked and
    /// the repository as it was (a failed prune's packs read all the
    /// same), only its room not won back.  The run's result carries it.
    pub failed: Option<String>,
}

fn failed(code: &'static str, e: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, e.to_string())
}

/// Run step 14 in R's repository (state DIR, `REPOSITORY_ID`), for the
/// group of HOST: the keep policy KEEP applied (forget by ID), then a
/// prune when one is due and nothing stops it, inside items 1-6.  AT is
/// asked at each of their points; SAY tells each step.
///
/// A forget or a prune that fails is `Done::failed`, not an error: what
/// the run backed up is checked, and items 1-6 still read whatever a
/// failed prune wrote.
///
/// # Errors
///
/// The snapshots or the state couldn't be read; a read of the packs
/// written that failed or couldn't run (exit 1, the read stays owed); a
/// damaged pack (exit 6); AT's.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the repository, its state and the run's group, policy, clock and hooks; step 14 one part after another"
)]
pub fn step(
    r: &Rustic,
    dir: &Path,
    repository_id: &str,
    host: &str,
    keep: &Keep,
    now: i64,
    at: &mut dyn FnMut(Point) -> Result<(), Stop>,
    say: &mut dyn FnMut(&str),
) -> Result<Done, Stop> {
    let mut done = Done::default();
    let snaps = r.snapshots().map_err(|e| failed("snapshots", e))?;
    let sel = select(&snaps, host, keep, now);
    let unchecked = sel
        .kept
        .iter()
        .filter(|(_, w)| w.contains(&"unchecked") || w.contains(&"inconsistent"))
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
                "forget: snapshot {id} ({}{})",
                s.map_or("?", |s| s.time.as_str()),
                if s.is_some_and(|s| s.has_tag(UNCHECKED)) {
                    ", inconsistent, over 7 days old"
                } else {
                    ""
                }
            ));
        }
        for chunk in sel.forget.chunks(FORGET_CHUNK) {
            if let Err(e) = r.forget(chunk) {
                let text = format!(
                    "the forget failed ({e}): {} of {} snapshot(s) forgotten, no prune this run; the next run tries again",
                    done.forgotten.len(),
                    sel.forget.len()
                );
                say(&text);
                done.failed = Some(text);
                return Ok(done);
            }
            done.forgotten.extend(chunk.iter().cloned());
        }
        say(&format!(
            "forgot {} snapshot(s); {} kept, {unchecked} of them unchecked",
            done.forgotten.len(),
            sel.kept.len()
        ));
    }
    // The prune.
    let snaps = r.snapshots().map_err(|e| failed("snapshots", e))?;
    let st = owed::load(dir).map_err(|e| failed("state", e))?;
    if let Some(why) = prune_blocked(&snaps, &st, host) {
        say(&format!("no prune this run: {why}"));
        return Ok(done);
    }
    let last = last_prune(dir, repository_id).map_err(|e| failed("state", e))?;
    let Some(last) = last else {
        record_prune(dir, repository_id, now).map_err(|e| failed("state", e))?;
        say(&format!(
            "no prune recorded for this repository: the first is due in {} day(s)",
            keep.prune_days
        ));
        return Ok(done);
    };
    if !prune_due(last, now, keep.prune_days) {
        let next = last.saturating_add(
            i64::try_from(keep.prune_days)
                .unwrap_or(i64::MAX)
                .saturating_mul(86_400),
        );
        say(&format!(
            "no prune this run: the last was at {}, the next is due at {}",
            bko_holt::report::rfc3339(u64::try_from(last).unwrap_or(0)),
            bko_holt::report::rfc3339(u64::try_from(next).unwrap_or(0))
        ));
        return Ok(done);
    }
    say("prune: the packs it writes are read in full after it");
    let mut said: Vec<String> = Vec::new();
    let mut prune_err: Option<String> = None;
    let mut action = || -> Result<(), Stop> {
        let pruned = r.prune();
        // Tried: the next is due in prune_days whatever came of it.
        let recorded = record_prune(dir, repository_id, now);
        if let Err(e) = pruned {
            let text = format!(
                "the prune failed ({e}); the packs it may have written were read all the same, and the next prune is tried in {} day(s)",
                keep.prune_days
            );
            prune_err = Some(text.clone());
            return Err(failed("prune_failed", text));
        }
        recorded.map_err(|e| failed("state", e))
    };
    let out = owed::around_pack_writes(r, dir, repository_id, host, &mut action, at, &mut |l| {
        said.push(l.to_string());
    });
    for l in &said {
        say(l);
    }
    match out {
        Ok(()) => {
            done.pruned = true;
            say("pruned");
        }
        Err(e) if e.code == "prune_failed" => {
            say(&e.text);
            done.failed = prune_err.or(Some(e.text));
        }
        Err(e) => {
            if let Some(p) = prune_err {
                say(&p);
            }
            return Err(e);
        }
    }
    Ok(done)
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
            tags: tags.iter().map(|s| (*s).to_string()).collect(),
            error_count: 0,
        }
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
        let sel = select(&snaps, "h", &POLICY, at("2026-12-22T12:00:00Z"));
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
            select(&shuffled, "h", &POLICY, at("2026-12-22T12:00:00Z")).forget,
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
        let sel = select(&snaps, "h", &k, at("2027-01-01T00:00:00Z"));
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
        let sel = select(&snaps, "h", &none, at("2027-01-01T00:00:00Z"));
        assert_eq!(sel.kept.len(), 1);
        assert_eq!(sel.kept[0].1, ["newest"]);
        assert_eq!(sel.forget.len(), snaps.len() - 1);
    }

    /// Never forgotten: unchecked, bko-damaged, bko-read-owed, the newest
    /// checked; open question 14's inconsistent ones after 7 days, the
    /// newest 3 kept.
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
        let sel = select(&snaps, "h", &POLICY, now);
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
        assert_eq!(why(2), ["unchecked"]);
        assert_eq!(why(10), ["unchecked"]);
        assert_eq!(why(13), ["unchecked"]);
        assert_eq!(why(9), ["inconsistent"]);
        assert_eq!(why(12), ["daily", "weekly", "monthly", "newest"]);
        // No checked snapshot: nothing forgotten.
        let only: Vec<Snapshot> = snaps
            .iter()
            .filter(|s| s.has_tag(UNCHECKED))
            .cloned()
            .collect();
        assert!(select(&only, "h", &POLICY, now).forget.is_empty());
        // The newest checked one is tagged bko-read-owed: kept, once.
        let one = [snap(1, "2026-12-01T02:00:00Z", "h", &["bko-read-owed"])];
        let sel = select(&one, "h", &POLICY, now);
        assert_eq!(
            sel.kept[0].1,
            ["daily", "weekly", "monthly", "newest", "bko-read-owed"]
        );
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
