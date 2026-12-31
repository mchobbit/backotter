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
//!   forgotten.  Beside each `partial:N` one a daily, weekly or monthly
//!   slot keeps, the newest one without `partial:N` of that same day, week
//!   or month is kept too, taking no slot (decided by the user
//!   2026-12-22).  The ones that fall out are forgotten by ID (`forget
//!   ID...`), never by a policy of rustic-bko's.  `bko-backup prune`
//!   (prune.rs) goes by the same `select`, with no run's own.
//! - Open question 14: an unchecked snapshot whose read-back was skipped
//!   for a failed consistency check (`inconsistent:WHAT`), not
//!   `bko-damaged` nor `bko-read-owed`, older than the group's newest
//!   checked one, is forgotten once 7 days old, the newest 3 such kept.  A
//!   read-back failure's is never forgotten.
//! - Open question 19 (changed by the user 2026-12-22): a `bko-damaged`
//!   snapshot of the group (this tool's, not `bko-read-owed`) is forgotten
//!   once a checked snapshot made after it exists, the run's own, checked
//!   in this run, and only on a run whose prune is due and not blocked,
//!   just before it, and only while a check without `--read-data` of it
//!   still finds blobs or trees missing: those are what make rustic-bko's
//!   prune refuse the repository ("Blob ID ... is missing in index
//!   files").  One whose blobs a later backup wrote again is whole and
//!   kept; so is any while the repository has a pack that the index doesn't
//!   name (index files lost), as its blobs may be there.  The run's own is
//!   made after every snapshot `check --repair` tagged (the tag was there
//!   before the run began), whatever the clocks stamped; no
//!   snapshot's time decides it.  That rests on one
//!   repository per machine (the store's layout: a folder per install
//!   ID; the run's lock, `/run/backotter/bko-backup.lock`, is the
//!   machine's) and the group being the host name with no label.  When
//!   the run's own is `partial:N`, a damaged one stamped at or after the
//!   group's newest complete checked one is kept: it may hold the newest
//!   copy of files this run couldn't read.  A forgotten one can't be
//!   restored whole while its blobs are missing; its other files could,
//!   and go with it.  Each gets a line in run.log before the forget
//!   (`forget: snapshot ID (TIME, bko-damaged, ...)`) and one once gone
//!   (`forgot bko-damaged snapshot ID (TIME): ...`), also after a forget
//!   that failed or was stopped part-way.  One this tool doesn't forget
//!   (another tool's, another group's) is kept, and said before a prune,
//!   which it may still make refuse.
//! - A copy of a snapshot left over by a tag change that was cut short (a
//!   power cut: `decide::leftovers`) is no backup of its own: it takes no
//!   slot, is counted nowhere, and is forgotten with the policy's.  The
//!   copy that stands is kept or forgotten as if it were alone.
//! - `prune` every `keep.prune_days` days (state's `pruned`), never while
//!   a read is owed (a snapshot tagged `bko-read-owed`, or state's
//!   `read-all` or `read-packs`), nor with no checked snapshot in the
//!   group; it runs inside step 14's items 1-6 (`owed::around_pack_writes`),
//!   so the packs it writes are read in full before anything relies on
//!   them.  With no `pruned` (a new machine, or one for another repository)
//!   the days are counted from this run.

use super::check::{Lost, lost};
use super::decide::{DAMAGED_TAG, OWN_TAG, READ_OWED, leftovers, newest_checked};
use super::owed::{self, Point};
use crate::config::Keep;
use crate::exit::{Exit, Stop};
use crate::rustic::{Failed, ReadData, Rustic, Snapshot, UNCHECKED};
use crate::state::{self, PRUNED};
use bko_holt::json::Obj;
use std::path::Path;

/// A snapshot's day, week and month in its own offset, as rustic's
/// `equal_day`, `equal_week` and `equal_month` compare them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Civil {
    year: i64,
    month: u32,
    yday: u32,
    iso_week: u32,
    /// The year `iso_week` belongs to (2025-12-30 is in week 1 of 2026),
    /// which rustic's `equal_week` leaves out; the slots here do as it
    /// does.
    iso_year: i64,
}

fn leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// The year, the month and the day of the year (both from 1) of the day
/// DAYS after 1970-01-01 (H. Hinnant's `civil_from_days`).
fn year_month_yday(days: i64) -> (i64, u32, u32) {
    // autorewritten
    // Counted in years that start on 1 March, so a leap day is a year's
    // last, and in eras of 400 years, after which the calendar repeats.
    // 0000-03-01 is 719,468 days before 1970-01-01.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let era_day = days.rem_euclid(146_097);
    let era_year = (era_day - era_day / 1460 + era_day / 36_524 - era_day / 146_096) / 365;
    let march_day = era_day - (365 * era_year + era_year / 4 - era_year / 100);
    let march_month = (5 * march_day + 2) / 153;
    let march_year = era * 400 + era_year;

    // January and February end the year that began the March before.
    let (year, month, yday) = if march_month < 10 {
        let before_march = 59 + i64::from(leap(march_year));
        (march_year, march_month + 3, before_march + march_day + 1)
    } else {
        (march_year + 1, march_month - 9, march_day - 305)
    };
    let small = |n: i64| u32::try_from(n).unwrap_or(1);
    (year, small(month), small(yday))
}

/// The date of `LOCAL_SECS`, seconds since 1970 with the offset added.
fn civil(local_secs: i64) -> Civil {
    // autorewritten
    let days = local_secs.div_euclid(86_400);
    let (year, month, yday) = year_month_yday(days);
    // An ISO week runs from Monday and belongs to the year its Thursday is
    // in.  1970-01-01 was a Thursday, 3 days after a Monday.
    let since_monday = (days + 3).rem_euclid(7);
    let (iso_year, _, thursday) = year_month_yday(days - since_monday + 3);
    Civil {
        year,
        month,
        yday,
        iso_week: (thursday - 1) / 7 + 1,
        iso_year,
    }
}

/// The offset east of UTC, in seconds, that S's time was written with
/// (rustic-bko writes the system's); 0 for `Z`, and when it can't be read.
fn offset_of(s: &Snapshot) -> i64 {
    seconds_east(&s.time).unwrap_or(0)
}

/// The `+HH:MM` or `-HH:MM` that TIME ends with, in seconds.
fn seconds_east(time: &str) -> Option<i64> {
    // autorewritten
    let start = time.len().checked_sub(6)?;
    if time.ends_with(['Z', 'z']) || time.as_bytes()[start + 3] != b':' {
        return None;
    }
    // Never inside a character: `parse::utc`, which every listed time has
    // passed, takes nothing but ASCII.
    let offset = &time[start..];
    let sign = match offset.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let hours: i64 = offset[1..3].parse().ok()?;
    let minutes: i64 = offset[4..6].parse().ok()?;
    (hours < 24 && minutes < 60).then_some(sign * (hours * 3600 + minutes * 60))
}

fn civil_of(s: &Snapshot) -> Civil {
    civil(s.utc.0 + offset_of(s))
}

/// Open question 14: an `inconsistent:WHAT` snapshot is forgotten once
/// this old (seconds) ...
pub const INCONSISTENT_AGE: i64 = 7 * 86_400;
/// ... the newest this many of them kept.
pub const INCONSISTENT_KEPT: usize = 3;

/// What the keep policy chose for the group's snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    /// The snapshots to forget (whole IDs), oldest first: the keep
    /// policy's and open question 14's, never a `bko-damaged` one; and
    /// `copies`'.
    pub forget: Vec<String>,
    /// Of `forget`, the copies a cut tag change left over, each with the
    /// copy of the same backup that stands.
    pub copies: Vec<(String, String)>,
    /// Each snapshot kept, newest first, and why (`damaged`'s aren't among
    /// them).  A checked one's words, in this order:
    /// - `daily`, `weekly`, `monthly`: the policy's slots, in rustic's
    ///   words;
    /// - `complete daily`, `complete weekly`, `complete monthly`: kept
    ///   beside a partial one with that slot, in the order they are found
    ///   (the newest partial one's first);
    /// - `newest`: the newest checked one; any other that is the newest
    ///   without `partial:N`: `complete`;
    /// - `this run`, `bko-read-owed`.
    ///
    /// Another's: `unchecked` or `inconsistent` alone; or `bko-damaged`,
    /// then why it may not go (`this run`, `bko-read-owed`, `this run
    /// partial`), nothing when it is only that no checked snapshot made
    /// after it stands for it: no run's own checked, as in a dry run.
    pub kept: Vec<(String, Vec<&'static str>)>,
    /// Of `forget`, open question 14's unchecked `inconsistent:WHAT` ones.
    pub inconsistent: Vec<String>,
    /// The `bko-damaged` ones open question 19 may forget (the run's own
    /// snapshot, checked, made after each), oldest first, neither in
    /// `forget` nor `kept`: step 14 forgets those a check without
    /// `--read-data` still finds missing blobs or trees, on a run whose
    /// prune is due and not blocked, and keeps the rest.
    pub damaged: Vec<String>,
}

/// `Selection::kept`'s word for a `bko-damaged` snapshot kept because the
/// run's own snapshot is `partial:N` and it is stamped at or after the
/// group's newest complete checked one.
pub const PARTIAL_RUN: &str = "this run partial";

fn newest_first(a: &Snapshot, b: &Snapshot) -> std::cmp::Ordering {
    (b.utc, &b.id).cmp(&(a.utc, &a.id))
}

/// Whether S was saved with `partial:N` (files it couldn't read).
fn is_partial(s: &Snapshot) -> bool {
    s.tags.iter().any(|t| t.starts_with("partial:"))
}

/// A kind of slot the keep policy gives.
struct Kind {
    /// `Selection::kept`'s word for a snapshot in such a slot ...
    slot: &'static str,
    /// ... and for a complete one kept beside a partial one in it.
    beside: &'static str,
    /// Whether two snapshots are of the same day, week or month, as rustic
    /// compares them.
    same: fn(&Civil, &Civil) -> bool,
}

const DAILY: Kind = Kind {
    slot: "daily",
    beside: "complete daily",
    same: |a, b| a.year == b.year && a.yday == b.yday,
};
const WEEKLY: Kind = Kind {
    slot: "weekly",
    beside: "complete weekly",
    same: |a, b| a.year == b.year && a.iso_week == b.iso_week,
};
const MONTHLY: Kind = Kind {
    slot: "monthly",
    beside: "complete monthly",
    same: |a, b| a.year == b.year && a.month == b.month,
};

/// For each of CHECKED (newest first), the words of the slots KEEP gives
/// it, then of the partial ones' slots it is kept beside.
fn slot_words(checked: &[&Snapshot], keep: &Keep) -> Vec<Vec<&'static str>> {
    // autorewritten
    let dates: Vec<Civil> = checked.iter().map(|s| civil_of(s)).collect();
    let mut words: Vec<Vec<&'static str>> = vec![Vec::new(); checked.len()];

    // rustic_core's `KeepOptions::matches`, its daily, weekly and monthly
    // rows: newest first, a snapshot takes a slot of a kind when it is the
    // oldest of the list or lies in another period than the snapshot just
    // before it (the next newer one), while the kind has slots left.
    let counts = [
        (DAILY, keep.daily),
        (WEEKLY, keep.weekly),
        (MONTHLY, keep.monthly),
    ];
    for (kind, mut left) in counts {
        for (i, date) in dates.iter().enumerate() {
            let is_oldest = i + 1 == dates.len();
            let new_period = is_oldest || i == 0 || !(kind.same)(date, &dates[i - 1]);
            if new_period && left > 0 {
                left -= 1;
                words[i].push(kind.slot);
            }
        }
    }

    for i in (0..checked.len()).filter(|&i| is_partial(checked[i])) {
        for kind in [DAILY, WEEKLY, MONTHLY] {
            if !words[i].contains(&kind.slot) {
                continue;
            }
            // The whole list is searched, not neighbours as for the slots:
            // a year's first days and its last can both be in a week 1 (or
            // 52), a year apart.
            let same_period = |date: &Civil| {
                (kind.same)(date, &dates[i])
                    && (kind.slot != WEEKLY.slot || date.iso_year == dates[i].iso_year)
            };
            // DECISION(complete-beside-partial): beside a partial backup in a slot, the newest
            // complete one of its period is kept too. Alternative: only the partial one.
            // User, 2026-12-22.
            let complete = checked
                .iter()
                .zip(&dates)
                .position(|(s, date)| !is_partial(s) && same_period(date));
            if let Some(j) = complete.filter(|&j| !words[j].contains(&kind.beside)) {
                words[j].push(kind.beside);
            }
        }
    }
    words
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
/// couldn't read), one tagged `bko-read-owed`; and, for each slot a
/// `partial:N` snapshot has, the newest checked one without `partial:N` of
/// that slot's day, week or month (`complete daily`, ...), if there is one.
/// It takes no slot of its own, so it never costs another period its place.
///
/// A `bko-damaged` one (open question 19) is in `damaged`, for step 14 to
/// forget if its blobs are still missing, when the run's own snapshot is
/// among the group's checked ones: made in this run, after every snapshot
/// listed before it, so a checked snapshot made after the damaged one
/// whatever either's time says (one repository per machine, the store's
/// layout, and the group its host name with no label).  Without it (OWN
/// None, or not checked) a damaged one is kept (`bko-damaged`): another
/// checked one's later time is no proof it was made after (a clock set
/// wrong at either run).  When the run's own is `partial:N`, one stamped
/// at or after the group's newest checked one without `partial:N` (or
/// with no such one) is kept (`this run partial`): like `complete`, it
/// may hold the newest full copy of files this run couldn't read.
///
/// A copy left over by a cut tag change (`leftovers`) is forgotten, and
/// all else is as if it weren't there; the run's own is never one.
pub fn select(
    snaps: &[Snapshot],
    host: &str,
    own: Option<&str>,
    keep: &Keep,
    now: i64,
) -> Selection {
    // autorewritten
    let is_own = |s: &Snapshot| own.is_some_and(|o| s.first_id() == o);
    let in_group = |s: &Snapshot| {
        s.hostname == host
            && s.label.is_empty()
            // DECISION(stick-backups-not-forgotten): backups made from the stick are neither counted
            // nor forgotten. Alternative: keep only the newest few. Default, not asked.
            && (s.has_tag(OWN_TAG) || is_own(s))
    };
    let mut group: Vec<&Snapshot> = snaps.iter().filter(|s| in_group(s)).collect();
    // By ID, not by entry: a forget takes the ID, however often it is listed.
    let mut copies = leftovers(snaps);
    copies.retain(|(copy, _)| !is_own(copy) && group.iter().any(|s| s.id == copy.id));
    group.retain(|s| !copies.iter().any(|(copy, _)| copy.id == s.id));
    let mut sorted = group.clone();
    sorted.sort_by(|a, b| newest_first(a, b));
    let (checked, unchecked): (Vec<&Snapshot>, Vec<&Snapshot>) = sorted
        .into_iter()
        .partition(|s| !s.has_tag(UNCHECKED) && !s.has_tag(DAMAGED_TAG));

    let newest = checked.first().copied();
    let complete = checked.iter().copied().find(|s| !is_partial(s));
    let own_checked = checked.iter().copied().find(|s| is_own(s));
    let own_or_owed = |s: &Snapshot| {
        let mut why: Vec<&'static str> = Vec::new();
        if is_own(s) {
            why.push("this run");
        }
        if s.has_tag(READ_OWED) {
            why.push(READ_OWED);
        }
        why
    };

    let mut forget: Vec<&Snapshot> = copies.iter().map(|(copy, _)| *copy).collect();
    let mut kept: Vec<(&Snapshot, Vec<&'static str>)> = Vec::new();
    let mut inconsistent: Vec<&Snapshot> = Vec::new();
    let mut damaged: Vec<&Snapshot> = Vec::new();

    let words = slot_words(&checked, keep);
    for (i, (s, mut why)) in checked.iter().copied().zip(words).enumerate() {
        // By place: the newest's ID, listed once more, isn't the newest again.
        if i == 0 {
            why.push("newest");
        } else if complete.is_some_and(|c| c.id == s.id) {
            why.push("complete");
        }
        why.extend(own_or_owed(s));
        if why.is_empty() {
            forget.push(s);
        } else {
            kept.push((s, why));
        }
    }

    let own_partial = own_checked.is_some_and(is_partial);
    let mut seen = 0;
    // Damaged or not in one pass, newest first: `kept`'s sort leaves the
    // entries of one ID in the order they come.
    for s in unchecked {
        // Open question 19's: they may go when the run's own is checked, as
        // it was made after them all; when it is partial, only those older
        // than the newest complete one.
        if s.has_tag(DAMAGED_TAG) {
            let mut why = vec![DAMAGED_TAG];
            why.extend(own_or_owed(s));
            if own_partial && !is_own(s) && complete.is_none_or(|c| s.utc >= c.utc) {
                why.push(PARTIAL_RUN);
            }
            if own_checked.is_some() && why == [DAMAGED_TAG] {
                damaged.push(s);
            } else {
                kept.push((s, why));
            }
            continue;
        }
        // Open question 14's: the group's inconsistent snapshots older than
        // its newest checked one.
        let may_go = s.tags.iter().any(|t| t.starts_with("inconsistent:"))
            && own_or_owed(s).is_empty()
            && newest.is_some_and(|n| s.utc < n.utc);
        if !may_go {
            kept.push((s, vec!["unchecked"]));
            continue;
        }
        seen += 1;
        // DECISION(inconsistent-backups-kept): backups that failed the consistency check go after 7
        // days, but the newest 3 stay. Alternative: other numbers, or keep all. User, 2026-12-14.
        if seen > INCONSISTENT_KEPT && now - s.utc.0 >= INCONSISTENT_AGE {
            forget.push(s);
            inconsistent.push(s);
        } else {
            kept.push((s, vec!["inconsistent"]));
        }
    }

    forget.sort_by(|a, b| newest_first(b, a));
    // The entries of one ID stand together, at the time of the first listed
    // (GROUP is in the order of SNAPS).
    let first_utc = |id: &str| group.iter().find(|s| s.id == id).map(|s| s.utc);
    kept.sort_by_cached_key(|(s, _)| std::cmp::Reverse((first_utc(&s.id), &s.id)));
    let ids = |of: &[&Snapshot]| of.iter().map(|s| s.id.clone()).collect::<Vec<String>>();
    damaged.reverse();
    Selection {
        forget: ids(&forget),
        copies: copies
            .iter()
            .map(|(copy, stands)| (copy.id.clone(), stands.id.clone()))
            .collect(),
        kept: kept
            .into_iter()
            .map(|(s, why)| (s.id.clone(), why))
            .collect(),
        inconsistent: ids(&inconsistent),
        damaged: ids(&damaged),
    }
}

/// Why the snapshot ID, one of SEL's `forget`, falls out (a `forget`
/// line's words).
fn forgotten_why(sel: &Selection, id: &str) -> String {
    // autorewritten
    if let Some((_, stands)) = sel.copies.iter().find(|(copy, _)| copy == id) {
        format!(
            "left over by a tag change that was cut short: snapshot {stands} is the same backup"
        )
    } else if sel.inconsistent.iter().any(|i| i == id) {
        "inconsistent, over 7 days old, not among the newest 3".into()
    } else {
        "checked, out of the keep policy".into()
    }
}

/// Each of SEL's `forget` said, WHAT (`would forget`) before it, its time
/// and why after.
pub fn each(what: &str, snaps: &[Snapshot], sel: &Selection, say: &mut dyn FnMut(&str)) {
    for id in &sel.forget {
        let snap = snaps.iter().find(|s| &s.id == id);
        let time = snap.map_or("?", |s| s.time.as_str());
        let why = forgotten_why(sel, id);
        say(&format!("{what} snapshot {id} ({time}, {why})"));
    }
}

/// Why a `bko-damaged` snapshot whose blobs and trees are all there again
/// is kept (open question 19).
pub const BLOBS_BACK: &str = "bko-damaged, its blobs back (a later backup wrote them again): kept, the prune doesn't refuse for it";

/// What a check without `--read-data` found a `bko-damaged` snapshot
/// still missing, said.
fn missing_said(c: &crate::rustic::Checked) -> String {
    match (c.findings.missing_blobs, c.findings.missing_trees) {
        (b, 0) => format!("still missing {b} blob(s)"),
        (0, t) => format!("still missing {t} tree(s)"),
        (b, t) => format!("still missing {b} blob(s) and {t} tree(s)"),
    }
}

/// The `bko-damaged` snapshots of SNAPS this tool keeps whatever the
/// policy (open question 19 forgets only its own of the run's group, never
/// one tagged `bko-read-owed`, and only those still missing blobs), each
/// with why (HERE's for those this run kept for its own reasons), oldest
/// first.  A prune refuses while one of them names a blob the index
/// lacks.
pub fn damaged_kept<'a>(
    snaps: &'a [Snapshot],
    host: &str,
    here: &[(String, String)],
) -> Vec<(&'a Snapshot, String)> {
    // autorewritten
    let why = |s: &Snapshot| {
        let this_run_s = here.iter().find(|(id, _)| *id == s.id);
        if let Some((_, why)) = this_run_s {
            why.as_str()
        } else if !s.has_tag(OWN_TAG) {
            "another tool's (no bko-backup tag): never forgotten by this tool"
        } else if s.hostname != host || !s.label.is_empty() {
            "of another group (another host name, or a label): never forgotten by this tool's runs here"
        } else if s.has_tag(READ_OWED) {
            "tagged bko-read-owed: kept until its read is done"
        } else {
            "not forgotten this run"
        }
    };
    let mut kept: Vec<(&Snapshot, String)> = snaps
        .iter()
        .filter(|s| s.has_tag(DAMAGED_TAG))
        .map(|s| (s, why(s).to_string()))
        .collect();
    kept.sort_by(|a, b| newest_first(b.0, a.0));
    kept
}

/// DAMAGED's IDs, times and why each is kept, said in one line.
fn listed(damaged: &[(&Snapshot, String)]) -> String {
    let each: Vec<String> = damaged
        .iter()
        .map(|(s, why)| format!("{} ({}, {why})", s.id, s.time))
        .collect();
    each.join("; ")
}

/// When the failed prune's TEXT says a blob is lost and snapshots of
/// DAMAGED (`damaged_kept`'s) still miss theirs: that those stop it.
pub fn refused_for(text: &str, damaged: &[(&Snapshot, String)]) -> Option<String> {
    // autorewritten
    let missing: Vec<&str> = damaged
        .iter()
        .filter(|(_, why)| why != BLOBS_BACK)
        .map(|(s, _)| s.id.as_str())
        .collect();
    if missing.is_empty() || !text.contains("is missing in index") {
        return None;
    }
    Some(format!(
        "no prune can pass while these bko-damaged snapshot(s) are kept and their lost blobs missing: {}; forgetting them is the user's call",
        missing.join(", ")
    ))
}

/// The last prune's time (seconds) the state records for `REPOSITORY_ID`;
/// None when it records none, or one for another repository.
///
/// # Errors
///
/// The file is there but isn't the tool's own, or doesn't parse.
pub fn last_prune(dir: &Path, repository_id: &str) -> Result<Option<i64>, String> {
    // autorewritten
    let Some(text) = state::read_state_file(dir, PRUNED)? else {
        return Ok(None);
    };
    let path = dir.join(PRUNED);
    let doc =
        bko_holt::json::parse(&text).map_err(|e| format!("{}: not JSON: {e:?}", path.display()))?;
    if doc.get_str("repository_id") != Some(repository_id) {
        return Ok(None);
    }
    match doc.get("at").and_then(bko_holt::json::Value::as_i64) {
        Some(at) => Ok(Some(at)),
        None => Err(format!("{}: no \"at\"", path.display())),
    }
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
        .set("time", rfc(at))
        .build();
    state::write_file(dir, PRUNED, doc.pretty().as_bytes())
}

/// DAYS in seconds, as many as an i64 holds.
fn seconds(days: u64) -> i64 {
    i64::try_from(days)
        .unwrap_or(i64::MAX)
        .saturating_mul(86_400)
}

/// Whether a prune is due at NOW, the last at LAST, every DAYS days.  A
/// last prune in the future (a clock set back) makes one due: better a
/// prune early than none until the clock catches up.
pub fn prune_due(last: i64, now: i64, days: u64) -> bool {
    now < last || now - last >= seconds(days)
}

/// The prune's next due time after LAST.
fn next_due(last: i64, days: u64) -> i64 {
    last.saturating_add(seconds(days))
}

/// T (seconds since 1970) as state files and messages write it; a time
/// before 1970 as 1970's first second.
fn rfc(t: i64) -> String {
    bko_holt::report::rfc3339(u64::try_from(t).unwrap_or(0))
}

/// Why no prune runs this time, given what step 11 left (SNAPS, the
/// state's `read-all` and `read-packs`) and the group's newest checked
/// snapshot; None: nothing stops one.
pub fn prune_blocked(
    snaps: &[Snapshot],
    owed: &owed::OwedState,
    host: &str,
) -> Option<&'static str> {
    // autorewritten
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

/// Snapshot IDs per `forget` call.
pub(super) const FORGET_CHUNK: usize = 50;

/// What step 14 did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Done {
    pub forgotten: Vec<String>,
    /// Of `forgotten`, the copies a cut tag change had left over.
    pub forgotten_copies: usize,
    /// Of `forgotten`, open question 14's unchecked inconsistent ones.
    pub forgotten_inconsistent: usize,
    /// Of `forgotten`, open question 19's `bko-damaged` ones (still
    /// missing blobs or trees, forgotten just before a due prune).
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
pub(super) fn interrupted(what: &str, e: &Failed) -> Stop {
    Stop::new(
        Exit::Failed,
        "interrupted",
        format!("stopped by a signal: {what}: {e}"),
    )
}

/// Why a `bko-damaged` snapshot still missing blobs or trees goes (open
/// question 19), said after what it is missing.
const DAMAGED_WHY: &str = "it can't be restored whole while they are missing (its other files could, and go with it), and kept it makes the prune refuse; this run's snapshot, checked, was made after it";

/// Why a `bko-damaged` snapshot is kept beside a partial run's snapshot.
const PARTIAL_WHY: &str = "bko-damaged, stamped at or after the newest complete checked snapshot, and this run's is partial:N: kept, it may hold the newest copy of files this run couldn't read";

/// The repository step 14 works on, its state, the run's group, the keep
/// policy and the clock.
#[derive(Clone, Copy)]
struct Work<'a> {
    r: &'a Rustic,
    dir: &'a Path,
    repository_id: &'a str,
    host: &'a str,
    keep: &'a Keep,
    now: i64,
}

/// Whether this run prunes.
enum Gate {
    /// It does: the snapshots, listed again.
    Prune(Vec<Snapshot>),
    /// It doesn't: why, in short (said in full already).
    Shut(&'static str),
}

/// A `bko-damaged` snapshot to forget, as run.log names it.
struct Doomed {
    id: String,
    time: String,
    /// `missing_said`'s.
    missing: String,
}

/// What the checks of the damaged snapshots decided.
struct Checks {
    go: Vec<Doomed>,
    /// This run's own reasons to keep one: ID, why.  An ID that is in `go`
    /// too goes all the same.
    stay: Vec<(String, String)>,
}

/// TEXT, something that failed, said and kept for the run's result.
fn note(done: &mut Done, say: &mut dyn FnMut(&str), text: String) {
    say(&text);
    done.failed.push(text);
}

/// Of CHUNK (snapshot IDs a forget was given), those AFTER (the snapshots
/// listed after it) no longer has.
fn gone<'a>(chunk: &'a [String], after: &[Snapshot]) -> Vec<&'a String> {
    chunk
        .iter()
        .filter(|id| !after.iter().any(|s| &s.id == *id))
        .collect()
}

/// Open question 19: the "forgot" line of the damaged snapshot ID, one of
/// DOOMED, counted in DONE.
fn record(done: &mut Done, doomed: &[Doomed], id: &str, say: &mut dyn FnMut(&str)) {
    // autorewritten
    // By ID, as the forget: of one doomed twice the first check speaks.
    let Some(d) = doomed.iter().find(|d| d.id == id) else {
        return;
    };
    done.forgotten.push(d.id.clone());
    done.forgotten_damaged += 1;
    say(&format!(
        "forgot bko-damaged snapshot {} ({}): {}, this run's checked snapshot made after it; this line and its forget line are its record",
        d.id, d.time, d.missing
    ));
}

/// Open question 19's: SEL's `bko-damaged` snapshots kept on a run that
/// doesn't prune (WHY), said.
fn hold(snaps: &[Snapshot], sel: &Selection, why: &str, say: &mut dyn FnMut(&str)) {
    // autorewritten
    if sel.damaged.is_empty() {
        return;
    }
    let with_time = |id: &String| {
        let listed = snaps.iter().find(|s| &s.id == id);
        format!("{id} ({})", listed.map_or("?", |s| s.time.as_str()))
    };
    let ids: Vec<String> = sel.damaged.iter().map(with_time).collect();
    say(&format!(
        "{} bko-damaged snapshot(s) kept until the next due prune ({why}): {}; then each is forgotten if a check still finds its blobs missing and the index names every pack in the repository",
        ids.len(),
        ids.join("; ")
    ));
}

/// Run step 14 in R's repository (state DIR, `REPOSITORY_ID`), for the
/// group of HOST: the keep policy KEEP applied (forget by ID); then, when
/// a prune is due and nothing stops it, open question 19's `bko-damaged`
/// snapshots still missing blobs forgotten and the prune run, inside
/// items 1-6.  C's `want` is the run's own snapshot (its first ID), never
/// forgotten and the one tagged around the prune; C follows its ID.  AT
/// is asked at each of items 1-6's points; SAY tells each step.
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
    reason = "the repository, its state and the run's group, policy, clock, snapshot and hooks"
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
    // autorewritten
    let work = Work {
        r,
        dir,
        repository_id,
        host,
        keep,
        now,
    };
    let mut done = Done::default();
    let snaps = match r.snapshots() {
        Ok(snaps) => snaps,
        Err(e) if e.interrupted() => return Err(interrupted("snapshots", &e)),
        Err(e) => {
            let text =
                format!("no forget or prune this run: the snapshots couldn't be listed ({e})");
            note(&mut done, say, text);
            return Ok(done);
        }
    };
    let sel = select(&snaps, host, c.want.as_deref(), keep, now);
    if !work.apply_policy(&snaps, &sel, &mut done, say)? {
        hold(&snaps, &sel, "the forget failed", say);
        return Ok(done);
    }
    let mut snaps = match work.gate(&mut done, say)? {
        Gate::Prune(listed_again) => listed_again,
        Gate::Shut(why) => {
            hold(&snaps, &sel, why, say);
            return Ok(done);
        }
    };

    // Open question 19: just before the prune they would make refuse, the
    // damaged ones the run's own checked snapshot was made after.
    let Checks { go, stay } = work.check_damaged(&snaps, &sel)?;
    if !work.forget_damaged(&go, &mut done, say)? {
        return Ok(done);
    }
    snaps.retain(|s| !go.iter().any(|d| d.id == s.id));
    let kept = damaged_kept(&snaps, host, &stay);
    say_kept(&kept, say);

    work.prune(&kept, c, at, &mut done, say)?;
    Ok(done)
}

/// The damaged snapshots still KEPT before the prune, said.  It refuses
/// while one names a blob the index lacks, and is tried all the same: it
/// refuses before it writes anything.
fn say_kept(kept: &[(&Snapshot, String)], say: &mut dyn FnMut(&str)) {
    // autorewritten
    if kept.is_empty() {
        return;
    }
    let outcome = if kept.iter().all(|(_, why)| why == BLOBS_BACK) {
        "none of them makes the prune refuse"
    } else {
        "rustic-bko's prune refuses while one of them names a blob the index lacks"
    };
    say(&format!(
        "prune: {} bko-damaged snapshot(s) kept: {}; {outcome}",
        kept.len(),
        listed(kept)
    ));
}

impl Work<'_> {
    /// SEL's `forget` forgotten, each said first.  False: a forget failed
    /// (noted), and there is no prune this run.
    fn apply_policy(
        self,
        snaps: &[Snapshot],
        sel: &Selection,
        done: &mut Done,
        say: &mut dyn FnMut(&str),
    ) -> Result<bool, Stop> {
        // autorewritten
        let is_unchecked = |why: &[&str]| {
            ["unchecked", "inconsistent", DAMAGED_TAG]
                .iter()
                .any(|word| why.contains(word))
        };
        let unchecked = sel.kept.iter().filter(|(_, why)| is_unchecked(why)).count();
        // `damaged`'s are kept as yet, and unchecked.
        let kept = format!(
            "{} kept, {} of them unchecked",
            sel.kept.len() + sel.damaged.len(),
            unchecked + sel.damaged.len()
        );
        if sel.forget.is_empty() {
            let Keep {
                daily,
                weekly,
                monthly,
                ..
            } = self.keep;
            say(&format!(
                "forget: nothing falls out of the keep policy (daily {daily}, weekly {weekly}, monthly {monthly}); {kept}"
            ));
            return Ok(true);
        }
        each("forget:", snaps, sel, say);
        for chunk in sel.forget.chunks(FORGET_CHUNK) {
            if let Err(e) = self.r.forget(chunk) {
                if e.interrupted() {
                    return Err(interrupted("forget", &e));
                }
                let text = format!(
                    "the forget failed ({e}): {} of {} snapshot(s) forgotten, no prune this run; the next run tries again",
                    done.forgotten.len(),
                    sel.forget.len()
                );
                note(done, say, text);
                return Ok(false);
            }
            for id in chunk {
                done.forgotten.push(id.clone());
                done.forgotten_copies += usize::from(sel.copies.iter().any(|(copy, _)| copy == id));
                done.forgotten_inconsistent += usize::from(sel.inconsistent.contains(id));
            }
        }
        say(&format!(
            "forgot {} snapshot(s); {kept}",
            done.forgotten.len()
        ));
        Ok(true)
    }

    /// Whether a prune is due and nothing stops it.  When not, why is said,
    /// and noted when something failed.
    fn gate(self, done: &mut Done, say: &mut dyn FnMut(&str)) -> Result<Gate, Stop> {
        // autorewritten
        let snaps = match self.r.snapshots() {
            Ok(snaps) => snaps,
            Err(e) if e.interrupted() => return Err(interrupted("snapshots", &e)),
            Err(e) => {
                let text = format!("no prune this run: the snapshots couldn't be listed ({e})");
                note(done, say, text);
                return Ok(Gate::Shut("the snapshots couldn't be listed"));
            }
        };
        let owed = match owed::load(self.dir) {
            Ok(owed) => owed,
            Err(e) => {
                let text = format!(
                    "no prune this run: the state's read-all or read-packs can't be read ({e})"
                );
                note(done, say, text);
                return Ok(Gate::Shut("the state can't be read"));
            }
        };
        if let Some(why) = prune_blocked(&snaps, &owed, self.host) {
            say(&format!("no prune this run: {why}"));
            return Ok(Gate::Shut("the prune is blocked"));
        }
        let last = last_prune(self.dir, self.repository_id).unwrap_or_else(|e| {
            say(&format!(
                "the state's pruned can't be used ({e}): counted as none recorded"
            ));
            None
        });
        let days = self.keep.prune_days;
        let Some(last) = last else {
            if let Err(e) = record_prune(self.dir, self.repository_id, self.now) {
                let text =
                    format!("the state's pruned couldn't be written ({e}): no prune this run");
                note(done, say, text);
                return Ok(Gate::Shut("the state's pruned couldn't be written"));
            }
            say(&format!(
                "no prune recorded for this repository: the first is due in {days} day(s)"
            ));
            return Ok(Gate::Shut("no prune recorded yet"));
        };
        if !prune_due(last, self.now, days) {
            say(&format!(
                "no prune this run: the last was at {}, the next is due at {}",
                rfc(last),
                rfc(next_due(last, days))
            ));
            return Ok(Gate::Shut("the prune isn't due"));
        }
        Ok(Gate::Prune(snaps))
    }

    /// Each of SEL's `damaged` still in SNAPS checked without
    /// `--read-data`: in `go` when it still misses blobs or trees and the index
    /// names every pack in the repository, else in `stay`, which has SEL's
    /// `PARTIAL_RUN` ones from the start.  An ID listed twice can come to be in
    /// both.
    fn check_damaged(self, snaps: &[Snapshot], sel: &Selection) -> Result<Checks, Stop> {
        // autorewritten
        let mut go: Vec<Doomed> = Vec::new();
        let mut stay: Vec<(String, String)> = sel
            .kept
            .iter()
            .filter(|(_, why)| why.contains(&PARTIAL_RUN))
            .map(|(id, _)| (id.clone(), PARTIAL_WHY.to_string()))
            .collect();
        // Asked once a snapshot misses something: why it stays, or None.
        let mut left: Option<Option<String>> = None;
        for id in &sel.damaged {
            let Some(s) = snaps.iter().find(|s| &s.id == id) else {
                continue;
            };
            let checked = match self.r.check(std::slice::from_ref(id), ReadData::None) {
                Ok(checked) => checked,
                Err(e) if e.interrupted() => return Err(interrupted("check", &e)),
                Err(e) => {
                    let why = format!(
                        "bko-damaged, its check without --read-data couldn't run ({e}): kept this run"
                    );
                    stay.push((id.clone(), why));
                    continue;
                }
            };
            let found = lost(&checked);
            if found == Lost::Data {
                let why = match left.take() {
                    Some(why) => why,
                    None => self.packs_left_out()?,
                };
                if let Some(why) = left.insert(why) {
                    let missing = missing_said(&checked);
                    stay.push((id.clone(), format!("bko-damaged, {missing}, {why}")));
                    continue;
                }
            }
            match found {
                // DECISION(damaged-backup-forgotten): a damaged backup goes once a later one is
                // checked and a prune is due. Alternative: keep it until the user deletes it, as
                // its other files can still be read. User, 2026-12-22.
                Lost::Data => go.push(Doomed {
                    id: id.clone(),
                    time: s.time.clone(),
                    missing: missing_said(&checked),
                }),
                // All back: it is whole.
                Lost::Nothing => stay.push((id.clone(), BLOBS_BACK.to_string())),
                Lost::Other(lines) => {
                    let why = format!(
                        "bko-damaged, its check without --read-data failed otherwise ({}): kept this run",
                        lines.join("; ")
                    );
                    stay.push((id.clone(), why));
                }
            }
        }
        Ok(Checks { go, stay })
    }

    /// Why a snapshot that misses blobs or trees stays all the same: they may be
    /// in packs that the index doesn't name (index files lost).  None: the
    /// index names every pack.
    fn packs_left_out(self) -> Result<Option<String>, Stop> {
        match self.r.unindexed_packs() {
            Ok(packs) if packs.is_empty() => Ok(None),
            Ok(packs) => Ok(Some(format!(
                "which may be in {} pack(s) that the index doesn't name: kept; `bko-backup check --repair` takes in those it can read (move one that it can't out of the repository's data folder, and keep it)",
                packs.len()
            ))),
            Err(e) if e.interrupted() => Err(interrupted("list packs", &e)),
            Err(e) => Ok(Some(format!(
                "and whether the index names every pack couldn't be told ({e}): kept this run"
            ))),
        }
    }

    /// DOOMED forgotten.  Each one's record in run.log is a line before the
    /// forget, and the "forgot" line once it is gone: also after a forget
    /// that failed or was stopped part-way, by a list made after it.  False:
    /// a forget failed (noted), and there is no prune this run.
    fn forget_damaged(
        self,
        doomed: &[Doomed],
        done: &mut Done,
        say: &mut dyn FnMut(&str),
    ) -> Result<bool, Stop> {
        // autorewritten
        for Doomed { id, time, missing } in doomed {
            say(&format!(
                "forget: snapshot {id} ({time}, bko-damaged, {missing}: {DAMAGED_WHY})"
            ));
        }
        for chunk in doomed.chunks(FORGET_CHUNK) {
            let ids: Vec<String> = chunk.iter().map(|d| d.id.clone()).collect();
            let Err(e) = self.r.forget(&ids) else {
                for id in &ids {
                    record(done, doomed, id, say);
                }
                continue;
            };
            match self.r.snapshots_after_stop() {
                Ok(after) => {
                    for id in gone(&ids, &after) {
                        record(done, doomed, id, say);
                    }
                }
                Err(unlisted) => say(&format!(
                    "the snapshots couldn't be listed after the forget stopped ({unlisted}): which of {} are gone isn't known; each one's forget line above is its record",
                    ids.join(", ")
                )),
            }
            if e.interrupted() {
                return Err(interrupted("forget", &e));
            }
            let text = format!(
                "the forget of bko-damaged snapshot(s) failed ({e}): {} of {} forgotten, no prune this run; the next due prune tries again",
                done.forgotten_damaged,
                doomed.len()
            );
            note(done, say, text);
            return Ok(false);
        }
        Ok(true)
    }

    /// The prune inside items 1-6.  Its own failure is noted when the items
    /// pass, with the KEPT damaged snapshots that make it refuse, if any.  An
    /// item's is returned, and the prune's before it only said.
    fn prune(
        self,
        kept: &[(&Snapshot, String)],
        c: &mut owed::Tracked,
        at: &mut dyn FnMut(Point) -> Result<(), Stop>,
        done: &mut Done,
        say: &mut dyn FnMut(&str),
    ) -> Result<(), Stop> {
        // autorewritten
        let Work {
            r,
            dir,
            repository_id,
            host,
            keep,
            now,
        } = self;
        say("prune: the packs it writes are read in full after it");
        // The prune's own failure and its record's, said once items 1-6 have
        // ended; None: it passed, or never ran.
        let mut failure: Option<String> = None;
        let mut not_recorded: Option<String> = None;
        let mut action = || -> Result<(), Stop> {
            let pruned = r.prune();
            let stopped = pruned.as_ref().is_err_and(Failed::interrupted);
            // Tried to its own end: the next is due in prune_days whatever
            // came of it.  One a signal stopped, or kept from starting, isn't
            // recorded: it is due again once its owed read is done.
            if !stopped {
                not_recorded = record_prune(dir, repository_id, now).err();
            }
            let Err(e) = pruned else {
                return Ok(());
            };
            let (code, what, next) = if stopped {
                (
                    "prune_stopped",
                    format!("the prune was stopped ({e})"),
                    "the next run prunes again".to_string(),
                )
            } else {
                let less_room = if e.no_room() {
                    "; `bko-backup prune` needs less room than it"
                } else {
                    ""
                };
                (
                    "prune_failed",
                    format!("the prune failed ({e})"),
                    format!(
                        "the next prune is tried in {} day(s){less_room}",
                        keep.prune_days
                    ),
                )
            };
            let text =
                format!("{what}; the packs it may have written were read all the same, and {next}");
            failure = Some(what);
            Err(Stop::new(Exit::Failed, code, text))
        };
        let mut said: Vec<String> = Vec::new();
        let ended =
            owed::around_pack_writes(r, dir, repository_id, host, c, &mut action, at, &mut |l| {
                said.push(l.to_string());
            });
        for line in &said {
            say(line);
        }
        if let Some(e) = not_recorded {
            let text = format!(
                "the state's pruned couldn't be written ({e}): the next run may prune again"
            );
            note(done, say, text);
        }
        let Err(e) = ended else {
            done.pruned = true;
            say("pruned");
            return Ok(());
        };
        // By its code: an item that failed after the prune did comes back in
        // the prune's place.
        if e.code == "prune_failed" || e.code == "prune_stopped" {
            let refused = refused_for(&e.text, kept).filter(|_| e.code == "prune_failed");
            note(done, say, e.text);
            if let Some(text) = refused {
                note(done, say, text);
            }
            return Ok(());
        }
        if let Some(what) = failure {
            say(&format!(
                "{what}, and the read of the packs it may have written didn't happen: it stays owed to the next run's step 11"
            ));
        }
        Err(e)
    }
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
    // autorewritten
    let snaps = match r.snapshots() {
        Ok(snaps) => snaps,
        Err(e) => {
            say(&format!(
                "would forget: not known, the snapshots couldn't be listed ({e})"
            ));
            return;
        }
    };
    preview_forget(&snaps, host, keep, now, say);

    let blocked = match owed::load(dir) {
        Ok(owed) => prune_blocked(&snaps, &owed, host),
        Err(_) => Some("the state's read-all or read-packs can't be read"),
    };
    if let Some(why) = blocked {
        say(&format!(
            "prune: blocked now ({why}); a real run's step 11 reads what is owed first"
        ));
    }
    let days = keep.prune_days;
    say(&match last_prune(dir, repository_id) {
        Err(e) => format!(
            "prune: the state's pruned can't be used ({e}): a real run counts it as none, records now and prunes in {days} day(s)"
        ),
        Ok(None) => {
            format!("prune: none recorded: a real run records now, the first due in {days} day(s)")
        }
        Ok(Some(last)) if prune_due(last, now, days) => format!(
            "prune: due (the last at {}): a real run prunes, then reads the packs it writes in full",
            rfc(last)
        ),
        Ok(Some(last)) => format!(
            "prune: not due (the last at {}, the next at {})",
            rfc(last),
            rfc(next_due(last, days))
        ),
    });
}

/// `preview`'s first part: which of SNAPS go, which damaged ones stay, and
/// how many another tool saved.
fn preview_forget(
    snaps: &[Snapshot],
    host: &str,
    keep: &Keep,
    now: i64,
    say: &mut dyn FnMut(&str),
) {
    // autorewritten
    let sel = select(snaps, host, None, keep, now);
    say(&format!(
        "step 14 (computed by the snapshots now; a real run's own, once checked, takes the newest slots, so one more of today's may go): keep policy daily {}, weekly {}, monthly {}",
        keep.daily, keep.weekly, keep.monthly
    ));

    // Open question 19's, which a real run may forget once its own is
    // checked: kept by `select` with no run's own.
    let may_go: Vec<&String> = sel
        .kept
        .iter()
        .filter(|(_, why)| why.as_slice() == [DAMAGED_TAG])
        .map(|(id, _)| id)
        .collect();
    // An ID's first entry tells its time, as in `each`.
    let mut damaged_going: Vec<&Snapshot> = may_go
        .iter()
        .filter_map(|id| snaps.iter().find(|s| &s.id == *id))
        .collect();
    damaged_going.sort_by(|a, b| newest_first(b, a));
    let mut damaged_staying = damaged_kept(snaps, host, &[]);
    damaged_staying.retain(|(s, _)| !sel.forget.contains(&s.id) && !may_go.contains(&&s.id));

    if sel.forget.is_empty() && damaged_going.is_empty() {
        say("would forget nothing");
    }
    each("would forget", snaps, &sel, say);
    for s in &damaged_going {
        say(&format!(
            "would forget snapshot {} ({}, bko-damaged) at the next due prune after a checked run, if a check then still finds its blobs missing and the index names every pack in the repository: it can't be restored whole while they are (its other files could, and go with it), and kept it makes the prune refuse; kept if a later backup wrote them again, or if that run is partial:N and it is stamped at or after the newest complete checked one",
            s.id, s.time
        ));
    }
    if !damaged_staying.is_empty() {
        say(&format!(
            "{} bko-damaged snapshot(s) kept: {}; rustic-bko's prune refuses while one of them names a blob the index lacks",
            damaged_staying.len(),
            listed(&damaged_staying)
        ));
    }

    let other_tools = snaps
        .iter()
        .filter(|s| s.hostname == host && s.label.is_empty() && !s.has_tag(OWN_TAG))
        .count();
    if other_tools > 0 {
        say(&format!(
            "{other_tools} snapshot(s) of this host another tool saved (no {OWN_TAG} tag: bko-stick-backup's): never forgotten by this tool"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rustic::{Cache, Checked, Repo, Rustic, parse};
    use bko_holt::testutil::{TempDir, executable};
    use std::sync::atomic::AtomicBool;

    /// The tags of a snapshot `check --repair` found damaged.
    const DAMAGED: [&str; 2] = ["bko-unchecked", "bko-damaged"];

    /// Noon of the day most tests run on.
    const NOW: &str = "2026-12-22T12:00:00Z";

    const POLICY: Keep = Keep {
        daily: 7,
        weekly: 5,
        monthly: 12,
        prune_days: 7,
    };

    fn slots(daily: u64, weekly: u64, monthly: u64) -> Keep {
        Keep {
            daily,
            weekly,
            monthly,
            prune_days: 7,
        }
    }

    fn id(n: usize) -> String {
        format!("{n:064x}")
    }

    fn ids(list: impl IntoIterator<Item = usize>) -> Vec<String> {
        list.into_iter().map(id).collect()
    }

    /// The seconds since 1970 of T (RFC 3339, `Z` or an offset).
    fn at(t: &str) -> i64 {
        parse::utc(t).unwrap().0
    }

    /// SECS since 1970 in RFC 3339, `Z`.
    fn utc(secs: i64) -> String {
        bko_holt::report::rfc3339(u64::try_from(secs).unwrap())
    }

    /// Snapshot N of host H, saved by this tool at T, tagged TAGS.
    fn snap(n: usize, t: &str, h: &str, tags: &[&str]) -> Snapshot {
        // autorewritten
        Snapshot {
            id: id(n),
            original: None,
            tree: String::new(),
            time: t.into(),
            utc: parse::utc(t).unwrap(),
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

    /// `snap`'s of host h, on DAY of December 2026 at HOUR.
    fn dec(n: usize, day: usize, hour: usize, tags: &[&str]) -> Snapshot {
        snap(n, &format!("2026-12-{day:02}T{hour:02}:00:00Z"), "h", tags)
    }

    /// S as another tool saves it (no `bko-backup` tag).
    fn foreign(mut s: Snapshot) -> Snapshot {
        s.tags.retain(|t| t != OWN_TAG);
        s
    }

    /// Why SEL keeps snapshot N; None: it doesn't.
    fn why(sel: &Selection, n: usize) -> Option<Vec<&'static str>> {
        let kept = sel.kept.iter().find(|(i, _)| *i == id(n))?;
        Some(kept.1.clone())
    }

    /// What F says.
    fn said(f: impl FnOnce(&mut dyn FnMut(&str))) -> Vec<String> {
        let mut lines = Vec::new();
        f(&mut |line| lines.push(line.to_string()));
        lines
    }

    #[test]
    fn civil_dates() {
        // autorewritten
        // The ISO year is the one the week belongs to.
        for (t, year, month, yday, iso_year, iso_week) in [
            ("2026-12-22T10:00:00Z", 2026, 12, 356, 2026, 52),
            ("2021-01-03T12:00:00Z", 2021, 1, 3, 2020, 53),
            ("2023-01-01T12:00:00Z", 2023, 1, 1, 2022, 52),
            ("2024-12-30T12:00:00Z", 2024, 12, 365, 2025, 1),
            ("2025-01-02T12:00:00Z", 2025, 1, 2, 2025, 1),
            ("2025-12-28T12:00:00Z", 2025, 12, 362, 2025, 52),
            ("2025-12-30T12:00:00Z", 2025, 12, 364, 2026, 1),
            ("2026-01-01T00:00:00Z", 2026, 1, 1, 2026, 1),
            ("2027-01-01T00:00:00Z", 2027, 1, 1, 2026, 53),
            ("2027-01-07T00:00:00Z", 2027, 1, 7, 2027, 1),
            // Around a leap day; 1900 had none, 2000 one.
            ("2020-12-31T12:00:00Z", 2020, 12, 366, 2020, 53),
            ("2005-01-02T12:00:00Z", 2005, 1, 2, 2004, 53),
            ("2024-02-29T00:00:00Z", 2024, 2, 60, 2024, 9),
            ("2024-03-01T00:00:00Z", 2024, 3, 61, 2024, 9),
            ("2000-03-01T00:00:00Z", 2000, 3, 61, 2000, 9),
            ("1900-03-01T00:00:00Z", 1900, 3, 60, 1900, 9),
            // The last second before 1970.
            ("1969-12-31T23:59:59Z", 1969, 12, 365, 1970, 1),
        ] {
            let c = civil(at(t));
            assert_eq!(
                (c.year, c.month, c.yday, c.iso_year, c.iso_week),
                (year, month, yday, iso_year, iso_week),
                "{t}"
            );
        }
    }

    #[test]
    fn days_in_the_snapshot_s_own_offset() {
        // autorewritten
        // 22:30Z on the 21st is the 22nd at +02:00, for rustic too; 00:00Z
        // on the 22nd is the 21st at -05:00.
        for (t, offset, yday) in [
            ("2026-12-22T00:30:00+02:00", 7200, 356),
            ("2026-12-21T19:00:00-05:00", -18_000, 355),
            ("2026-12-21T19:00:00+05:45", 20_700, 355),
            ("2026-12-21T19:00:00Z", 0, 355),
        ] {
            let s = snap(1, t, "h", &[]);
            assert_eq!((offset_of(&s), civil_of(&s).yday), (offset, yday), "{t}");
        }
        // No offset that can be read.
        for t in [
            "", "2:00", "00:00", "02:00z", "+24:00", "+01:60", "x02:00", "+02.00", "+0x:00",
        ] {
            let mut s = snap(1, NOW, "h", &[]);
            s.time = t.into();
            assert_eq!(offset_of(&s), 0, "{t}");
        }
    }

    /// A month of daily runs, some failed (unchecked), some twice a day:
    /// the policy runs over the checked ones alone, an unchecked one never
    /// taking a day's slot nor being forgotten.
    #[test]
    fn a_series_of_mixed_days() {
        // autorewritten
        // Dec 1-21, one checked run a day at 02:00, numbered by its day.
        let mut snaps: Vec<Snapshot> = (1..=21).map(|d| dec(d, d, 2, &[])).collect();
        snaps.extend([
            // A second checked one on the 20th and the 21st.
            dec(120, 20, 14, &[]),
            dec(121, 21, 14, &[]),
            // Failed read-backs: the newest snapshots of the 22nd and 18th.
            dec(222, 22, 2, &["bko-unchecked"]),
            dec(218, 18, 20, &["bko-unchecked"]),
            // Other groups': another host's, a labelled one.
            snap(300, "2026-12-10T05:00:00Z", "other", &[]),
            Snapshot {
                label: "x".into(),
                ..dec(301, 10, 6, &[])
            },
        ]);
        let sel = select(&snaps, "h", None, &POLICY, at(NOW));
        let kept: Vec<(String, &[&str])> = vec![
            (id(222), &["unchecked"]),
            // Daily: the newest of each of the last 7 checked days, 21 to
            // 15.
            (id(121), &["daily", "weekly", "monthly", "newest"]),
            // Weekly (ISO weeks, Monday first): the 21st is week 52, the
            // 20th the newest of week 51 (Dec 14-20), ...
            (id(120), &["daily", "weekly"]),
            (id(19), &["daily"]),
            (id(218), &["unchecked"]),
            (id(18), &["daily"]),
            (id(17), &["daily"]),
            (id(16), &["daily"]),
            (id(15), &["daily"]),
            // ... the 13th of week 50, the 6th of week 49 (Nov 30-Dec 6).
            (id(13), &["weekly"]),
            (id(6), &["weekly"]),
            // The oldest of the list takes a slot of each kind that has one
            // left (rustic's last-of-list rule).
            (id(1), &["weekly", "monthly"]),
        ];
        let sel_kept: Vec<(String, &[&str])> = sel
            .kept
            .iter()
            .map(|(i, why)| (i.clone(), why.as_slice()))
            .collect();
        assert_eq!(sel_kept, kept);
        // The rest of the checked ones fall out, oldest first; the other
        // groups' are in neither list.
        assert_eq!(
            sel.forget,
            ids([2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 14, 20, 21])
        );
        // The order of the list doesn't matter.
        snaps.reverse();
        assert_eq!(select(&snaps, "h", None, &POLICY, at(NOW)), sel);
    }

    /// Over months: weekly and monthly slots, and a policy of 0s keeping
    /// the newest checked one alone.
    #[test]
    fn weeks_and_months() {
        // autorewritten
        // One checked snapshot every 3 days from 2026-01-01 to 2026-12-30.
        let start = at("2026-01-01T12:00:00Z");
        let snaps: Vec<Snapshot> = (0..122)
            .map(|i| {
                let t = utc(start + 3 * 86_400 * i64::from(i));
                snap(usize::try_from(i).unwrap() + 1, &t, "h", &[])
            })
            .collect();
        let now = at("2027-01-01T00:00:00Z");
        let sel = select(&snaps, "h", None, &slots(2, 3, 4), now);
        let day_of = |i: &String| &snaps.iter().find(|s| s.id == *i).unwrap().time[..10];
        let kept: Vec<(&str, &[&str])> = sel
            .kept
            .iter()
            .map(|(i, why)| (day_of(i), why.as_slice()))
            .collect();
        assert_eq!(
            kept,
            [
                // Week 53 (Dec 28 - Jan 3).
                (
                    "2026-12-30",
                    ["daily", "weekly", "monthly", "newest"].as_slice()
                ),
                // Week 52, as are Dec 24 and 21.
                ("2026-12-27", &["daily", "weekly"]),
                ("2026-12-18", &["weekly"]),
                ("2026-11-30", &["monthly"]),
                ("2026-10-31", &["monthly"]),
                ("2026-09-28", &["monthly"]),
                // The oldest, Jan 1, gets none: no kind has a slot left.
            ]
        );
        assert_eq!(sel.forget.len() + sel.kept.len(), snaps.len());

        let sel = select(&snaps, "h", None, &slots(0, 0, 0), now);
        assert_eq!(sel.kept, [(id(122), vec!["newest"])]);
        assert_eq!(sel.forget, ids(1..=121));
    }

    /// A weekly slot goes by the civil year and the ISO week, as rustic's:
    /// week 53 is two over New Year, and a week 1 at both ends of a year is
    /// one when its two snapshots are neighbours.
    #[test]
    fn weekly_slots_over_new_year() {
        // autorewritten
        let weekly = |days: [&str; 3]| {
            let mut n = 10;
            let snaps = days.map(|day| {
                n -= 1;
                snap(n, &format!("{day}T02:00:00Z"), "h", &[])
            });
            let sel = select(&snaps, "h", None, &slots(0, 5, 0), at(NOW));
            [9, 8, 7].map(|n| why(&sel, n).unwrap_or_default().contains(&"weekly"))
        };
        let split = weekly(["2027-01-01", "2026-12-31", "2026-12-01"]);
        assert_eq!(split, [true, true, true]);
        let joined = weekly(["2025-12-30", "2025-01-02", "2024-12-01"]);
        assert_eq!(joined, [true, false, true]);
    }

    /// The same day, week and month of another year is another period.
    #[test]
    fn a_year_apart() {
        let snaps =
            [2026, 2025, 2024].map(|year| snap(year, &format!("{year}-12-22T02:00:00Z"), "h", &[]));
        let sel = select(&snaps, "h", None, &POLICY, at(NOW));
        assert_eq!(why(&sel, 2025).unwrap(), ["daily", "weekly", "monthly"]);
    }

    /// A snapshot is held against the next newer one alone: with offsets
    /// that change, a day can come back and takes a slot again.  Of two of
    /// one second the later nanosecond is the newer, then the greater ID.
    #[test]
    fn neighbours_and_ties() {
        // autorewritten
        let snaps = [
            snap(4, "2026-12-22T01:00:00Z", "h", &[]),
            snap(3, "2026-12-21T22:45:00Z", "h", &[]),
            // 22:30Z.
            snap(2, "2026-12-22T00:30:00+02:00", "h", &[]),
            snap(1, "2026-12-01T02:00:00Z", "h", &[]),
        ];
        let sel = select(&snaps, "h", None, &slots(3, 0, 0), at(NOW));
        assert_eq!(sel.forget, ids([1]));
        assert_eq!(why(&sel, 2).unwrap(), ["daily"]);

        let snaps = [
            snap(3, "2026-12-21T02:00:00.1Z", "h", &[]),
            snap(1, "2026-12-21T02:00:00.2Z", "h", &[]),
            snap(2, "2026-12-21T02:00:00.1Z", "h", &[]),
        ];
        let sel = select(&snaps, "h", None, &slots(0, 0, 0), at(NOW));
        assert_eq!(sel.kept, [(id(1), vec!["newest"])]);
        assert_eq!(sel.forget, ids([2, 3]));
    }

    /// Late December in week 1 of the next year has early January's year
    /// and week number: the complete one kept beside a weekly slot's
    /// partial one is of its own week, not a year away.
    #[test]
    fn a_partial_week_s_complete_one_is_of_that_week() {
        // autorewritten
        let snaps = [
            snap(6, "2025-12-30T02:00:00Z", "h", &[]),
            snap(5, "2025-06-10T02:00:00Z", "h", &[]),
            snap(4, "2025-01-03T02:00:00Z", "h", &["partial:2"]),
            snap(3, "2025-01-02T02:00:00Z", "h", &[]),
            snap(2, "2025-01-01T02:00:00Z", "h", &[]),
            snap(1, "2024-12-20T02:00:00Z", "h", &[]),
        ];
        let now = at("2025-12-31T00:00:00Z");
        let sel = select(&snaps, "h", None, &slots(0, 5, 0), now);
        let kept = [
            (id(6), vec!["weekly", "newest"]),
            (id(5), vec!["weekly"]),
            (id(4), vec!["weekly"]),
            (id(3), vec!["complete weekly"]),
            (id(1), vec!["weekly"]),
        ];
        assert_eq!(sel.kept, kept);
        assert_eq!(sel.forget, [id(2)]);
    }

    /// Never forgotten: unchecked, bko-read-owed, the newest checked; a
    /// bko-damaged one with no run's own checked (a dry run's); open
    /// question 14's inconsistent ones after 7 days, the newest 3 kept.
    #[test]
    fn what_is_never_forgotten() {
        // autorewritten
        let inconsistent = ["bko-unchecked", "inconsistent:boot"];
        let snaps = [
            // The oldest of the list: rustic's last-of-list rule gives it
            // slots, so 3 isn't the one that gets them.
            dec(14, 1, 1, &[]),
            dec(1, 1, 2, &["bko-unchecked"]),
            dec(2, 1, 3, &DAMAGED),
            // Falls out of the policy, but its read is owed.
            dec(3, 1, 4, &["bko-read-owed"]),
            dec(4, 1, 5, &[]),
            dec(5, 2, 1, &inconsistent),
            dec(6, 2, 2, &["bko-unchecked", "inconsistent:layout"]),
            // The newest 3 inconsistent ones: 7, 8 and 9, whatever their
            // age.
            dec(7, 2, 3, &["bko-unchecked", "inconsistent:packages"]),
            dec(8, 3, 1, &inconsistent),
            dec(9, 16, 1, &inconsistent),
            // Damage decides first.
            dec(
                10,
                16,
                2,
                &["bko-unchecked", "inconsistent:boot", "bko-damaged"],
            ),
            // 12 is the 16th's newest.
            dec(11, 16, 3, &[]),
            dec(12, 16, 4, &[]),
            // Not a checked one, though `bko-unchecked` is missing.
            dec(15, 17, 5, &["bko-damaged"]),
            // Newer than the newest checked: kept, whatever its age.
            dec(13, 17, 4, &inconsistent),
        ];
        let sel = select(&snaps, "h", None, &POLICY, at(NOW));
        assert_eq!(sel.forget, ids([5, 6, 11]));
        assert_eq!(sel.inconsistent, ids([6, 5]), "newest first");
        assert!(sel.damaged.is_empty() && sel.copies.is_empty());
        let kept = [
            (id(15), vec!["bko-damaged"]),
            (id(13), vec!["unchecked"]),
            (id(12), vec!["daily", "weekly", "monthly", "newest"]),
            (id(10), vec!["bko-damaged"]),
            (id(9), vec!["inconsistent"]),
            (id(8), vec!["inconsistent"]),
            (id(7), vec!["inconsistent"]),
            (id(4), vec!["daily", "weekly"]),
            (id(3), vec!["bko-read-owed"]),
            (id(2), vec!["bko-damaged"]),
            (id(1), vec!["unchecked"]),
            (id(14), vec!["daily", "weekly", "monthly"]),
        ];
        assert_eq!(sel.kept, kept);

        // No checked snapshot: nothing forgotten.
        let mut only = snaps.to_vec();
        only.retain(|s| s.has_tag(UNCHECKED) || s.has_tag(DAMAGED_TAG));
        assert!(select(&only, "h", None, &POLICY, at(NOW)).forget.is_empty());
        // The newest checked one is tagged bko-read-owed: kept, once.
        let one = [dec(1, 1, 2, &["bko-read-owed"])];
        assert_eq!(
            select(&one, "h", None, &POLICY, at(NOW)).kept,
            [(
                id(1),
                vec!["daily", "weekly", "monthly", "newest", "bko-read-owed"]
            )]
        );
    }

    /// Open question 14: at 7 days, not a second before; one whose read is
    /// owed, the run's own and one as old as the newest checked one aren't
    /// counted among the newest 3, nor forgotten.
    #[test]
    fn inconsistent_ones_go_at_seven_days() {
        // autorewritten
        let tags = ["bko-unchecked", "inconsistent:boot"];
        let snaps = [
            dec(9, 10, 2, &[]),
            dec(8, 10, 2, &tags),
            dec(
                7,
                9,
                2,
                &["bko-unchecked", "inconsistent:boot", "bko-read-owed"],
            ),
            dec(6, 8, 2, &tags),
            dec(5, 7, 2, &tags),
            dec(4, 6, 2, &tags),
            dec(3, 5, 2, &tags),
            dec(2, 4, 2, &tags),
        ];
        let go = at("2026-12-12T02:00:00Z");
        let forget = |own: Option<usize>, now| {
            select(&snaps, "h", own.map(id).as_deref(), &POLICY, now).forget
        };
        assert_eq!(forget(None, go - 1), ids([2]));
        assert_eq!(forget(None, go), ids([2, 3]));
        assert_eq!(forget(Some(2), go), ids([3]));
        assert_eq!(forget(Some(6), go), ids([2]));
        let sel = select(&snaps, "h", Some(&id(2)), &POLICY, go);
        for n in [8, 7, 2] {
            assert_eq!(why(&sel, n).unwrap(), ["unchecked"], "{n}");
        }
    }

    /// The run's own snapshot, checked moments before, is never forgotten
    /// whatever its time says: stamped hours before another of the same
    /// day (a clock running fast, then set right), or years back (a dead
    /// RTC) in a repository over a year old.
    #[test]
    fn the_run_s_own_snapshot_is_kept() {
        // autorewritten
        let mut snaps: Vec<Snapshot> = (1..=21).map(|d| dec(d, d, 2, &[])).collect();
        // A run at 10:00 by a clock hours fast, then the run that NTP set
        // right, at 06:00 the same day: its snapshot sorts below.
        snaps.push(dec(30, 22, 10, &[]));
        snaps.push(dec(31, 22, 6, &[]));
        let of = |snaps: &[Snapshot], own: Option<usize>| {
            select(snaps, "h", own.map(id).as_deref(), &POLICY, at(NOW))
        };
        let other = of(&snaps, None);
        assert!(other.forget.contains(&id(31)), "not the run's: {other:#?}");
        let sel = of(&snaps, Some(31));
        assert_eq!(why(&sel, 31).unwrap(), ["this run"]);
        // The rest as without it.
        let mut rest = other.forget;
        rest.retain(|i| *i != id(31));
        assert_eq!(sel.forget, rest);
        // By its first ID: step 12's tags saved it anew.
        snaps[22].original = Some(id(31));
        snaps[22].id = id(32);
        let sel = of(&snaps, Some(31));
        assert_eq!(why(&sel, 32).unwrap(), ["this run"]);
        assert_eq!(sel.forget, rest);

        // A dead RTC: 400 daily snapshots, the run's own stamped 2000.
        let start = at("2025-11-01T03:00:00Z");
        let mut snaps: Vec<Snapshot> = (0..400)
            .map(|day| {
                let t = utc(start + 86_400 * i64::from(day));
                snap(usize::try_from(day).unwrap() + 1, &t, "h", &[])
            })
            .collect();
        snaps.push(snap(9999, "2000-01-01T00:05:00Z", "h", &[]));
        let other = of(&snaps, None);
        assert!(other.forget.contains(&id(9999)), "no slot left");
        let sel = of(&snaps, Some(9999));
        assert!(!sel.forget.contains(&id(9999)));
        assert_eq!(sel.forget.len(), other.forget.len() - 1);
    }

    /// Copy N, tagged TAGS, of the backup first saved as FIRST (its tree
    /// goes by that number).
    fn copy(n: usize, first: usize, t: &str, tags: &[&str]) -> Snapshot {
        Snapshot {
            original: (n != first).then(|| id(first)),
            tree: id(1000 + first),
            ..snap(n, t, "h", tags)
        }
    }

    /// A tag change that a power cut stopped leaves two copies of one
    /// backup.  The copy left over goes, and all else is as if it weren't
    /// there: the slots, the counts, what is kept and why.  Whichever of
    /// the two has the greater ID or was the first.
    #[test]
    fn a_cut_tag_change_s_leftover_goes() {
        // autorewritten
        // The tags of the copy that stands, and of the one left over
        // (inconsistent:boot twice, so open question 14's rule has more
        // than the 3 it keeps).
        let cuts: [(&[&str], &[&str]); 9] = [
            (&[], &["bko-unchecked"]),
            (&["bko-unchecked", "partial:3"], &["bko-unchecked"]),
            (&["partial:3"], &["bko-unchecked", "partial:3"]),
            (&["bko-unchecked", "inconsistent:boot"], &["bko-unchecked"]),
            // Going on, or coming off: a read too many, never one too few.
            (&["bko-read-owed"], &[]),
            (&DAMAGED, &[]),
            (&DAMAGED, &["bko-unchecked"]),
            // Cut, then repaired: both damaged.
            (&["bko-unchecked", "bko-damaged", "partial:3"], &DAMAGED),
            (&["bko-unchecked", "inconsistent:boot"], &["bko-unchecked"]),
        ];
        for (stands_from, left_from) in [(500, 0), (0, 500)] {
            // Three weeks of runs, each cut so in turn, and the run's own.
            let own = copy(3001, 3000, "2026-12-22T02:00:00Z", &[]);
            let mut once = vec![own.clone()];
            let mut both = vec![own];
            let mut copies = Vec::new();
            for d in 1..=21 {
                let (stands_tags, left_tags) = cuts[d % cuts.len()];
                let (stands, left) = (d + stands_from, d + left_from);
                let t = format!("2026-12-{d:02}T02:00:00Z");
                // The first ID the one left over's, as a first cut has it,
                // or neither's.
                let first = if d % 2 == 0 { left } else { d + 2000 };
                once.push(copy(stands, first, &t, stands_tags));
                both.push(copy(stands, first, &t, stands_tags));
                both.push(copy(left, first, &t, left_tags));
                copies.push((id(left), id(stands)));
            }
            let of = |snaps: &[Snapshot]| select(snaps, "h", Some(&id(3000)), &POLICY, at(NOW));
            let (want, sel) = (of(&once), of(&both));
            assert_eq!(sel.kept, want.kept);
            assert_eq!(sel.damaged, want.damaged);
            assert_eq!(sel.inconsistent, want.inconsistent);
            assert_eq!(sel.copies, copies);
            // Copies and the policy's together, oldest first.
            let mut forget = want.forget;
            forget.extend(copies.iter().map(|(left, _)| left.clone()));
            let time_of = |i: &String| both.iter().find(|s| s.id == *i).unwrap().utc;
            forget.sort_by_key(|i| (time_of(i), i.clone()));
            assert_eq!(sel.forget, forget);
            for (left, stands) in &copies {
                assert!(forgotten_why(&sel, left).contains(stands));
            }
        }
    }

    /// Two alike that aren't one backup saved twice, or whose copy isn't
    /// this tool's to forget: none is a leftover.
    #[test]
    fn no_leftover_of_another_s() {
        // autorewritten
        let t = "2026-12-20T02:00:00Z";
        let pair = |second_tags: &[&str], change: fn(&mut Snapshot, &mut Snapshot)| {
            let mut a = copy(2, 1, t, &["bko-unchecked"]);
            let mut b = copy(3, 1, t, second_tags);
            change(&mut a, &mut b);
            [a, b]
        };
        let of = |snaps: &[Snapshot], own: Option<usize>| {
            select(snaps, "h", own.map(id).as_deref(), &POLICY, at(NOW))
        };
        // As they are, the first one goes.
        let sel = of(&pair(&[], |_, _| ()), None);
        assert_eq!((sel.forget, sel.kept.len()), (ids([2]), 1));
        for (name, snaps) in [
            ("of another tree", pair(&[], |_, b| b.tree = id(7))),
            ("a person's own tag", pair(&["rewrite"], |_, _| ())),
            (
                "of trees not known",
                pair(&[], |a, b| {
                    a.tree = String::new();
                    b.tree = String::new();
                }),
            ),
        ] {
            let sel = of(&snaps, None);
            assert!(sel.forget.is_empty(), "{name}: {sel:#?}");
            assert_eq!(sel.kept.len(), 2, "{name}");
        }
        for (name, snaps) in [
            (
                "another tool's",
                pair(&[], |a, b| {
                    a.tags.retain(|t| t != OWN_TAG);
                    b.tags.retain(|t| t != OWN_TAG);
                }),
            ),
            (
                "another host's",
                pair(&[], |a, b| {
                    a.hostname = "other".into();
                    b.hostname = "other".into();
                }),
            ),
            (
                "labelled",
                pair(&[], |a, b| {
                    a.label = "x".into();
                    b.label = "x".into();
                }),
            ),
        ] {
            assert_eq!(of(&snaps, None), Selection::default(), "{name}");
        }
        let sel = of(&pair(&[], |_, _| ()), Some(1));
        assert!(sel.forget.is_empty() && sel.copies.is_empty(), "{sel:#?}");
        assert_eq!(sel.kept.len(), 2, "the run's own, both copies");
        // Nor does a damaged copy of the run's own go for the checked one,
        // partial or not.
        for tags in [&[][..], &["partial:3"]] {
            let copies = pair(tags, |a, _| a.tags.push("bko-damaged".into()));
            let sel = of(&copies, Some(1));
            assert!(sel.forget.is_empty() && sel.damaged.is_empty(), "{sel:#?}");
            assert_eq!(why(&sel, 2).unwrap(), ["bko-damaged", "this run"]);
        }
    }

    /// Open question 19: a bko-damaged snapshot of this tool's, of the
    /// group, may go (`damaged`, never in the policy's `forget`: step 14
    /// forgets it at a due prune if its blobs are still missing) once the
    /// run's own snapshot is checked (made after it, whatever the clocks
    /// stamped); another checked one's later time doesn't make it a
    /// candidate; another tool's, another group's, one tagged
    /// bko-read-owed and the run's own stay.
    #[test]
    fn damaged_ones_go_once_a_checked_one_is_made_after_them() {
        // autorewritten
        let mut snaps: Vec<Snapshot> = (1..=20).map(|d| dec(d, d, 2, &[])).collect();
        // The run's own, stamped before the 20th's (a clock set back): made
        // after every other one all the same.
        snaps.push(dec(60, 19, 23, &[]));
        let whole = snaps.clone();
        snaps.extend([
            // Older than most checked ones.
            dec(40, 5, 3, &DAMAGED),
            // Stamped in the future, by a clock running fast at its run.
            snap(41, "2027-03-01T00:00:00Z", "h", &DAMAGED),
            // Damage decides, not inconsistent:boot.
            dec(
                42,
                3,
                3,
                &["bko-unchecked", "bko-damaged", "inconsistent:boot"],
            ),
            dec(43, 4, 3, &["bko-unchecked", "bko-damaged", "bko-read-owed"]),
            foreign(dec(50, 6, 3, &DAMAGED)),
            snap(51, "2026-12-06T04:00:00Z", "old-name", &DAMAGED),
        ]);
        let of = |snaps: &[Snapshot], own: Option<usize>| {
            select(snaps, "h", own.map(id).as_deref(), &POLICY, at(NOW))
        };

        // No run's own (a dry run): every damaged one kept, though checked
        // ones stamped after 40 and 42 are there.
        let sel = of(&snaps, None);
        assert!(sel.damaged.is_empty(), "{sel:#?}");
        for n in [40, 41, 42] {
            assert_eq!(why(&sel, n).unwrap(), ["bko-damaged"], "{n}");
            assert!(!sel.forget.contains(&id(n)), "{n}");
        }

        // The run's own checked: 42, 40 and 41 may go, oldest first, and
        // the policy's picks are as without them.
        let sel = of(&snaps, Some(60));
        assert_eq!(sel.damaged, ids([42, 40, 41]));
        assert_eq!(sel.forget, of(&whole, Some(60)).forget);
        assert!(sel.inconsistent.is_empty(), "42 is damaged first");
        for n in [40, 41, 42, 50, 51] {
            assert_eq!(why(&sel, n), None, "{n}");
            assert!(!sel.forget.contains(&id(n)), "{n}");
        }
        assert_eq!(why(&sel, 43).unwrap(), ["bko-damaged", "bko-read-owed"]);
        assert!(why(&sel, 60).unwrap().contains(&"this run"));
        assert!(why(&sel, 20).unwrap().contains(&"newest"));

        // The run's own not checked (it never reaches step 14 so), or a
        // damaged one: none goes.
        let mut unchecked_own = snaps.clone();
        unchecked_own[20].tags.push(UNCHECKED.into());
        let sel = of(&unchecked_own, Some(60));
        assert!(sel.damaged.is_empty(), "{sel:#?}");
        assert_eq!(why(&sel, 40).unwrap(), ["bko-damaged"]);
        let sel = of(&snaps, Some(41));
        assert!(sel.damaged.is_empty() && !sel.forget.contains(&id(41)));
        assert_eq!(why(&sel, 41).unwrap(), ["bko-damaged", "this run"]);
    }

    /// The run's own snapshot partial (`partial:N`): a damaged one stamped
    /// at or after the group's newest complete checked one is kept (it
    /// may hold the newest copy of files this run couldn't read); older
    /// ones may go.  With no complete checked one, none may go.
    #[test]
    fn a_partial_run_keeps_the_damaged_ones_after_the_complete_one() {
        // autorewritten
        let owed = ["bko-unchecked", "bko-damaged", "bko-read-owed"];
        let mut snaps = vec![
            dec(1, 10, 2, &[]),
            dec(2, 9, 2, &DAMAGED),
            dec(3, 11, 2, &DAMAGED),
            // Stamped with the complete one.
            dec(4, 10, 2, &DAMAGED),
            dec(5, 12, 2, &["partial:1"]),
            dec(7, 11, 3, &owed),
            dec(8, 9, 3, &owed),
            // The run's own.
            dec(6, 13, 2, &["partial:3"]),
        ];
        let of = |snaps: &[Snapshot]| select(snaps, "h", Some(&id(6)), &POLICY, at(NOW));
        let sel = of(&snaps);
        assert_eq!(sel.damaged, ids([2]));
        assert_eq!(why(&sel, 3).unwrap(), ["bko-damaged", PARTIAL_RUN]);
        assert_eq!(why(&sel, 4).unwrap(), ["bko-damaged", PARTIAL_RUN]);
        assert_eq!(
            why(&sel, 7).unwrap(),
            ["bko-damaged", "bko-read-owed", PARTIAL_RUN]
        );
        assert_eq!(why(&sel, 8).unwrap(), ["bko-damaged", "bko-read-owed"]);
        assert!(why(&sel, 1).unwrap().contains(&"complete"));

        // No complete checked one at all: none may go.
        let sel = of(&snaps[1..]);
        assert!(sel.damaged.is_empty(), "{sel:#?}");
        assert_eq!(why(&sel, 2).unwrap(), ["bko-damaged", PARTIAL_RUN]);

        // The run's own complete: every one may go.
        snaps[7].tags.retain(|t| !t.starts_with("partial:"));
        assert_eq!(of(&snaps).damaged, ids([2, 4, 3]));
    }

    /// A month's complete one is of that civil month, though its last days
    /// can be in a week of the next year.
    #[test]
    fn a_partial_month_s_complete_one() {
        let snaps = [
            snap(3, "2025-12-30T02:00:00Z", "h", &["partial:2"]),
            snap(2, "2025-12-02T02:00:00Z", "h", &[]),
            snap(1, "2025-11-30T02:00:00Z", "h", &[]),
        ];
        let sel = select(&snaps, "h", None, &slots(0, 0, 1), at(NOW));
        assert_eq!(why(&sel, 2).unwrap(), ["complete monthly", "complete"]);
    }

    /// Another tool's snapshots in the same group (bko-stick-backup's: the
    /// same host, no label, checked once its read-back passed, no
    /// `bko-backup` tag) are neither kept nor forgotten, nor take a slot.
    #[test]
    fn another_tool_s_snapshots_are_left_alone() {
        // autorewritten
        let mut snaps: Vec<Snapshot> = (1..=21).map(|d| dec(d, d, 2, &[])).collect();
        let own_only = select(&snaps, "h", None, &POLICY, at(NOW));
        // A stick backup on every day, later than the day's own.
        snaps.extend((1..=21).map(|d| foreign(dec(100 + d, d, 20, &[]))));
        snaps.push(foreign(dec(200, 3, 21, &["bko-unchecked"])));
        let sel = select(&snaps, "h", None, &POLICY, at(NOW));
        assert_eq!(sel, own_only, "the stick's take no slot, none forgotten");
        assert!(sel.forget.iter().all(|i| *i < id(100)));
        // But the run's own is, whatever its tags.
        let sel = select(&snaps, "h", Some(&id(105)), &POLICY, at(NOW));
        assert!(why(&sel, 105).unwrap().contains(&"this run"));
    }

    /// A partial snapshot (`partial:N`) takes its slot as a checked one,
    /// but the newest complete checked one is kept beside it: the last
    /// full copy of what later runs couldn't read.
    #[test]
    fn the_newest_complete_one_is_kept() {
        // autorewritten
        let mut snaps = vec![dec(1, 10, 2, &[])];
        snaps.extend((11..=21).map(|d| dec(d, d, 2, &["partial:2"])));
        let of = |snaps: &[Snapshot]| select(snaps, "h", None, &slots(3, 0, 0), at(NOW));
        let sel = of(&snaps);
        assert!(!sel.forget.contains(&id(1)));
        assert_eq!(why(&sel, 1).unwrap(), ["complete"]);
        assert_eq!(sel.kept.len(), 4, "3 days and the complete one");
        // A newer complete one: the older one goes.
        snaps.push(dec(40, 15, 5, &[]));
        let sel = of(&snaps);
        assert!(sel.forget.contains(&id(1)));
        assert_eq!(why(&sel, 40).unwrap(), ["complete"]);
    }

    /// In each slot a partial snapshot has, the newest complete one of the
    /// same day, week or month is kept beside it, taking no slot.
    #[test]
    fn a_complete_one_beside_each_partial_slot() {
        // autorewritten
        let mut snaps = [
            // The 21st: complete, the newest.
            dec(1, 21, 20, &[]),
            // The 20th: a partial one last, two complete ones before it.
            dec(2, 20, 20, &["partial:3"]),
            dec(3, 20, 14, &[]),
            dec(4, 20, 2, &[]),
            // The 19th: partial ones alone.
            dec(5, 19, 20, &["partial:1"]),
            dec(6, 19, 2, &["partial:1"]),
            // The 18th, past the 3 days: a complete one in no slot.
            dec(7, 18, 2, &[]),
            // The oldest, which has no slot left.
            dec(8, 17, 2, &[]),
            // Not candidates: unchecked, damaged, another tool's, another
            // host's, all complete and newer on the 20th than 3.
            dec(9, 20, 15, &["bko-unchecked"]),
            dec(10, 20, 16, &DAMAGED),
            foreign(dec(11, 20, 17, &[])),
            snap(12, "2026-12-20T18:00:00Z", "other", &[]),
        ];
        let of = |snaps: &[Snapshot]| select(snaps, "h", None, &slots(3, 0, 0), at(NOW));
        let sel = of(&snaps);
        assert_eq!(why(&sel, 1).unwrap(), ["daily", "newest"]);
        assert_eq!(why(&sel, 2).unwrap(), ["daily"]);
        assert_eq!(why(&sel, 3).unwrap(), ["complete daily"]);
        assert_eq!(why(&sel, 5).unwrap(), ["daily"], "3 days, not 2");
        // 6, partial, stands for nothing; 4 isn't its day's newest complete.
        assert_eq!(sel.forget, ids([8, 7, 6, 4]));

        // A slot whose own snapshot is complete keeps nothing more.
        snaps[1].tags.retain(|t| !t.starts_with("partial:"));
        assert_eq!(of(&snaps).forget, ids([8, 7, 6, 4, 3]));
    }

    /// Weekly and monthly slots alike; one complete snapshot may stand
    /// beside several slots, each said once, the newest partial one's
    /// first.
    #[test]
    fn complete_ones_beside_weekly_and_monthly_partials() {
        // autorewritten
        let day = |n, day: &str, tags: &[&str]| snap(n, &format!("{day}T02:00:00Z"), "h", tags);
        let snaps = [
            // Week 52 and December: partial since Monday the 21st.
            day(1, "2026-12-22", &["partial:2"]),
            day(2, "2026-12-21", &["partial:2"]),
            // Week 51 (Dec 14-20): partial last, complete on the 16th.
            day(3, "2026-12-20", &["partial:2"]),
            day(4, "2026-12-16", &[]),
            day(5, "2026-12-15", &[]),
            // November: partial last, complete on the 12th.
            day(6, "2026-11-30", &["partial:1"]),
            day(7, "2026-11-12", &[]),
            day(8, "2026-11-11", &[]),
            day(9, "2026-10-01", &[]),
        ];
        let sel = select(&snaps, "h", None, &slots(1, 2, 2), at(NOW));
        let kept = [
            (id(1), vec!["daily", "weekly", "monthly", "newest"]),
            (id(3), vec!["weekly"]),
            // December's newest complete one and week 51's: the same.
            (
                id(4),
                vec!["complete monthly", "complete weekly", "complete"],
            ),
            (id(6), vec!["monthly"]),
            (id(7), vec!["complete monthly"]),
        ];
        assert_eq!(sel.kept, kept);
        assert_eq!(sel.forget, ids([9, 8, 5, 2]));

        // One that has a slot itself says both; one newer than the partial
        // one stands beside it too; and beside two partial ones that both
        // have a slot of its day (2 and 1) it says so once.
        let snaps = [
            snap(5, "2026-12-22T03:00:00Z", "h", &[]),
            snap(4, "2026-12-22T01:00:00Z", "h", &["partial:1"]),
            snap(3, "2026-12-21T22:45:00Z", "h", &["partial:1"]),
            snap(2, "2026-12-22T00:30:00+02:00", "h", &["partial:1"]),
            snap(1, "2026-12-22T00:20:00+02:00", "h", &["partial:1"]),
        ];
        let sel = select(&snaps, "h", None, &slots(5, 0, 0), at(NOW));
        let kept = [
            (id(5), vec!["daily", "complete daily", "newest"]),
            (id(3), vec!["daily"]),
            (id(2), vec!["daily"]),
            (id(1), vec!["daily"]),
        ];
        assert_eq!(sel.kept, kept);
    }

    /// What `each` says of a snapshot of each kind, in `forget`'s order; `?`
    /// for the time of one not listed.
    #[test]
    fn forgotten_ones_said() {
        // autorewritten
        let sel = Selection {
            forget: ids([1, 2, 3]),
            copies: vec![(id(2), id(9))],
            // A copy is said as one, whatever else it is.
            inconsistent: ids([2, 1]),
            ..Selection::default()
        };
        assert_eq!(
            forgotten_why(&sel, &id(2)),
            format!(
                "left over by a tag change that was cut short: snapshot {} is the same backup",
                id(9)
            )
        );
        let snaps = [dec(2, 2, 2, &[]), dec(1, 1, 2, &[])];
        let lines = said(|say| each("would forget", &snaps, &sel, say));
        assert_eq!(
            lines,
            [
                format!(
                    "would forget snapshot {} (2026-12-01T02:00:00Z, inconsistent, over 7 days old, not among the newest 3)",
                    id(1)
                ),
                format!(
                    "would forget snapshot {} (2026-12-02T02:00:00Z, {})",
                    id(2),
                    forgotten_why(&sel, &id(2))
                ),
                format!(
                    "would forget snapshot {} (?, checked, out of the keep policy)",
                    id(3)
                ),
            ]
        );
    }

    #[test]
    fn what_a_damaged_one_is_still_missing() {
        // autorewritten
        let blob = "[ERROR] file \"a\" blob a189d4ee is missing in index\n";
        let other_blob = "[ERROR] file \"b\" blob b189d4ee is missing in index\n";
        let tree = "[ERROR] error checking trees : `rustic_core` experienced an error related to `internal operations`.\n\nMessage:\nTree ID `0a5a616e` not found in index\n";
        let end = "[ERROR] check found errors!";
        for (stderr, missing) in [
            ([blob, other_blob, end].concat(), "still missing 2 blob(s)"),
            (tree.to_string(), "still missing 1 tree(s)"),
            (
                [blob, other_blob, tree].concat(),
                "still missing 2 blob(s) and 1 tree(s)",
            ),
            (end.to_string(), "still missing 0 blob(s)"),
        ] {
            let lines: Vec<String> = stderr.lines().map(str::to_string).collect();
            let checked = Checked {
                passed: false,
                findings: parse::findings(&lines),
            };
            assert_eq!(missing_said(&checked), missing);
        }
    }

    /// The damaged ones kept beside the policy, oldest first, each with the
    /// first reason that holds: this run's own (its blobs back), then
    /// another tool's, another group's, a read owed.
    #[test]
    fn why_damaged_ones_are_kept() {
        // autorewritten
        let owed = ["bko-unchecked", "bko-damaged", "bko-read-owed"];
        let snaps = [
            dec(7, 9, 2, &DAMAGED),
            foreign(dec(1, 1, 2, &DAMAGED)),
            dec(8, 8, 2, &[]),
            foreign(snap(2, "2026-12-02T02:00:00Z", "other", &DAMAGED)),
            snap(3, "2026-12-03T02:00:00Z", "other", &owed),
            Snapshot {
                label: "x".into(),
                ..dec(4, 4, 2, &DAMAGED)
            },
            dec(5, 5, 2, &owed),
            foreign(dec(6, 6, 2, &DAMAGED)),
        ];
        let here = [(id(6), BLOBS_BACK.to_string())];
        let another_tool_s = "another tool's (no bko-backup tag): never forgotten by this tool";
        let another_group_s = "of another group (another host name, or a label): never forgotten by this tool's runs here";
        let want = [
            (1, another_tool_s),
            (2, another_tool_s),
            (3, another_group_s),
            (4, another_group_s),
            (5, "tagged bko-read-owed: kept until its read is done"),
            (6, BLOBS_BACK),
            (7, "not forgotten this run"),
        ]
        .map(|(n, why)| (id(n), why.to_string()));
        let kept: Vec<(String, String)> = damaged_kept(&snaps, "h", &here)
            .into_iter()
            .map(|(s, why)| (s.id.clone(), why))
            .collect();
        assert_eq!(kept, want);
    }

    /// A prune that failed for a lost blob: the damaged ones kept stop it,
    /// but not one whose blobs are back.
    #[test]
    fn a_refused_prune_names_the_damaged_ones() {
        // autorewritten
        let text = "the prune failed (Blob ID `ab` is missing in index files)";
        let (a, b, c) = (dec(1, 1, 2, &[]), dec(2, 2, 2, &[]), dec(3, 3, 2, &[]));
        let kept = [
            (&a, "why".to_string()),
            (&b, BLOBS_BACK.to_string()),
            (&c, "why".to_string()),
        ];
        let want = format!(
            "no prune can pass while these bko-damaged snapshot(s) are kept and their lost blobs missing: {}, {}; forgetting them is the user's call",
            id(1),
            id(3)
        );
        assert_eq!(refused_for(text, &kept), Some(want));
        assert_eq!(refused_for(text, &kept[1..2]), None, "its blobs are back");
        assert_eq!(refused_for("the prune failed (no route)", &kept), None);
    }

    #[test]
    fn prunes_due() {
        // autorewritten
        let day = 86_400;
        assert!(!prune_due(1000, 1000 + 7 * day - 1, 7));
        assert!(prune_due(1000, 1000 + 7 * day, 7));
        assert!(prune_due(1000, 999, 7), "a clock set back");
        assert!(!prune_due(1000, 1000, 7));
        assert!(!prune_due(0, day - 1, 1));
        assert!(prune_due(0, day, 1));
        assert_eq!(next_due(1000, 7), 1000 + 7 * day);
        // More days than an i64 holds, in seconds or at all: due at its last
        // second alone.
        for days in [u64::MAX, u64::MAX / 2, 1 << 50] {
            assert!(!prune_due(0, i64::MAX - 1, days), "{days}");
            assert_eq!(next_due(1000, days), i64::MAX, "{days}");
        }
    }

    /// The first that holds: a snapshot's tag (any host's), the state, no
    /// checked snapshot in the group (another tool's counts as one).
    #[test]
    fn prunes_blocked() {
        // autorewritten
        let state = |read_all, read_packs: Option<&str>| owed::OwedState {
            read_all,
            read_packs: read_packs.map(str::to_string),
        };
        let nothing_owed = owed::OwedState::default();
        let checked = [dec(1, 1, 2, &[])];
        assert_eq!(prune_blocked(&checked, &nothing_owed, "h"), None);
        let another_tool_s = [foreign(dec(1, 1, 2, &[]))];
        assert_eq!(prune_blocked(&another_tool_s, &nothing_owed, "h"), None);

        let none_checked = Some("the group has no checked snapshot");
        assert_eq!(prune_blocked(&checked, &nothing_owed, "x"), none_checked);
        let unchecked = [dec(1, 1, 2, &["bko-unchecked"])];
        assert_eq!(prune_blocked(&unchecked, &nothing_owed, "h"), none_checked);

        let by_state = Some("the state's read-all or read-packs is set: the read owed comes first");
        for owed in [state(true, None), state(false, Some(""))] {
            assert_eq!(prune_blocked(&checked, &owed, "h"), by_state);
            assert_eq!(prune_blocked(&checked, &owed, "x"), by_state);
        }
        let by_tag = Some("a snapshot carries bko-read-owed: the read owed comes first");
        let tagged = [dec(1, 1, 2, &["bko-read-owed"])];
        for host in ["h", "x"] {
            assert_eq!(prune_blocked(&tagged, &nothing_owed, host), by_tag);
            assert_eq!(prune_blocked(&tagged, &state(true, None), host), by_tag);
        }
    }

    #[test]
    fn prune_records() {
        // autorewritten
        let t = TempDir::new("bkob-forget");
        let d = t.path().join("st");
        state::ensure_dir(&d).unwrap();
        assert_eq!(last_prune(&d, "r1"), Ok(None));
        record_prune(&d, "r1", 1_797_465_599).unwrap();
        assert_eq!(last_prune(&d, "r1"), Ok(Some(1_797_465_599)));
        assert_eq!(last_prune(&d, "r2"), Ok(None), "another repository's");
        let written = || state::read_state_file(&d, PRUNED).unwrap().unwrap();
        assert_eq!(
            written(),
            r#"{
  "repository_id": "r1",
  "at": 1797465599,
  "time": "2026-12-16T23:59:59Z"
}
"#
        );
        // A clock before 1970.
        record_prune(&d, "r1", -5).unwrap();
        assert_eq!(last_prune(&d, "r1"), Ok(Some(-5)));
        assert!(written().contains("1970-01-01T00:00:00Z"), "{}", written());

        let file = d.join(PRUNED).display().to_string();
        let last = |text: &str| {
            state::write_file(&d, PRUNED, text.as_bytes()).unwrap();
            last_prune(&d, "r1")
        };
        let not_json = last("nope").unwrap_err();
        assert!(
            not_json.starts_with(&format!("{file}: not JSON: ")),
            "{not_json}"
        );
        // Whose it is comes before what it says.
        assert_eq!(last(r#"{"repository_id": "r2", "at": "x"}"#), Ok(None));
        assert_eq!(last(r#"{"repository_id": "r2"}"#), Ok(None));
        assert_eq!(last(r#"{"at": 5}"#), Ok(None));
        let no_at = Err(format!("{file}: no \"at\""));
        assert_eq!(last(r#"{"repository_id": "r1"}"#), no_at);
        assert_eq!(last(r#"{"repository_id": "r1", "at": "5"}"#), no_at);
        assert_eq!(last(r#"{"repository_id": "r1", "at": 5.5}"#), no_at);

        // Not a file: it can be neither read nor written over.
        state::remove_file(&d, PRUNED).unwrap();
        std::fs::create_dir(d.join(PRUNED)).unwrap();
        assert!(last_prune(&d, "r1").is_err());
        assert!(record_prune(&d, "r1", 5).is_err());
    }

    /// A forget that failed or was stopped part-way: the IDs of its chunk
    /// the list after it no longer has, for their "forgot" lines.
    #[test]
    fn gone_after_a_forget_that_stopped() {
        let after = [dec(1, 1, 2, &[]), dec(3, 3, 2, &[])];
        let chunk = [id(1), id(2), id(3), id(4)];
        assert_eq!(gone(&chunk, &after), [&id(2), &id(4)]);
        assert!(gone(&chunk[..1], &after).is_empty());
    }

    /// The damaged ones a run without a prune keeps, `?` for the time of
    /// one not listed; nothing said when there is none.
    #[test]
    fn damaged_ones_held_until_the_next_prune() {
        // autorewritten
        let snaps = [dec(1, 1, 2, &DAMAGED)];
        let mut sel = Selection {
            damaged: ids([1, 2]),
            ..Selection::default()
        };
        assert_eq!(
            said(|say| hold(&snaps, &sel, "the prune isn't due", say)),
            [format!(
                "2 bko-damaged snapshot(s) kept until the next due prune (the prune isn't due): {} (2026-12-01T02:00:00Z); {} (?); then each is forgotten if a check still finds its blobs missing and the index names every pack in the repository",
                id(1),
                id(2)
            )]
        );
        sel.damaged.clear();
        assert!(said(|say| hold(&snaps, &sel, "why", say)).is_empty());
    }

    /// A damaged snapshot that misses a blob, just before a due prune: it goes
    /// only when the index names every pack in the repository.
    #[test]
    fn a_damaged_one_stays_while_a_pack_is_in_no_index() {
        static STOP: AtomicBool = AtomicBool::new(true);
        let t = TempDir::new("bkob-forget-packs");
        // The stand-in for rustic-bko lists what `packs` and `index` have.
        let exe = t.path().join("rustic-bko");
        let script = r#"#!/bin/sh
cd "${0%/*}"
case "$*" in
*check*)
    echo '[ERROR] file "f" blob a189d4ee is missing in index' >&2
    echo '[ERROR] check found errors!' >&2
    exit 1 ;;
*"list packs") cat packs ;;
*"list indexpacks") sed 's/.*/Data & 9 x/' index ;;
esac
"#;
        std::fs::write(&exe, script).unwrap();
        executable(&exe);
        let repo = Repo::rest("rest:http://nas/r").unwrap();
        let mut r = Rustic::new(&exe, &t.path().join("run"), "/pw", repo, Cache::None).unwrap();
        let snaps = [dec(1, 1, 2, &DAMAGED), dec(2, 2, 2, &DAMAGED)];
        let sel = Selection {
            damaged: ids([1, 2]),
            ..Selection::default()
        };
        // The IDs that go; then those that stay, each with why.
        let checked = |r: &Rustic| {
            let work = Work {
                r,
                dir: t.path(),
                repository_id: "r",
                host: "h",
                keep: &POLICY,
                now: 0,
            };
            let Checks { go, stay } = work.check_damaged(&snaps, &sel)?;
            let go: Vec<String> = go.into_iter().map(|d| d.id).collect();
            Ok::<_, Stop>((go, stay))
        };
        let put = |name: &str, packs: &[&str]| {
            let lines: String = packs.iter().map(|p| p.repeat(64) + "\n").collect();
            std::fs::write(t.path().join(name), lines).unwrap();
        };

        put("packs", &["a", "b"]);
        put("index", &["a"]);
        let (go, stay) = checked(&r).unwrap();
        assert!(go.is_empty(), "{go:?}");
        assert_eq!(
            stay.iter().map(|s| s.0.clone()).collect::<Vec<_>>(),
            ids([1, 2])
        );
        let why = "bko-damaged, still missing 1 blob(s), which may be in 1 pack(s) that the index doesn't name: kept; ";
        assert!(stay.iter().all(|s| s.1.starts_with(why)), "{stay:?}");

        put("index", &["a", "b"]);
        assert_eq!(checked(&r).unwrap(), (ids([1, 2]), Vec::new()));

        // The packs can't be listed: not taken for none left out.
        std::fs::remove_file(t.path().join("packs")).unwrap();
        let (go, stay) = checked(&r).unwrap();
        assert!(go.is_empty(), "{go:?}");
        let why = "bko-damaged, still missing 1 blob(s), and whether the index names every pack couldn't be told (";
        assert_eq!(stay.len(), 2);
        assert!(stay.iter().all(|s| s.1.starts_with(why)), "{stay:?}");

        // A signal while they are listed ends the run.
        r.stop_on(&STOP);
        let work = Work {
            r: &r,
            dir: t.path(),
            repository_id: "r",
            host: "h",
            keep: &POLICY,
            now: 0,
        };
        let stop = work.packs_left_out().unwrap_err();
        assert_eq!((stop.exit, stop.code), (Exit::Failed, "interrupted"));
    }

    /// A rustic-bko that can't be started: step 14 can't list the
    /// snapshots, which is said and kept, not an error; a dry run says so
    /// too.  With the stop flag set the run ends there, nothing said.
    /// Neither writes anything.
    #[test]
    fn snapshots_that_can_t_be_listed() {
        // autorewritten
        static STOP: AtomicBool = AtomicBool::new(true);
        let t = TempDir::new("bkob-forget-list");
        let d = t.path().join("st");
        let repo = Repo::rest("rest:http://nas/r").unwrap();
        let exe = "/nonexistent/rustic-bko";
        let work_dir = t.path().join("run");
        let mut r = Rustic::new(exe, &work_dir, "/pw", repo, Cache::None).unwrap();
        let run = |r: &Rustic, say: &mut dyn FnMut(&str)| {
            let mut c = owed::Tracked::default();
            let mut at = |p: Point| -> Result<(), Stop> { panic!("no pack is written: {p:?}") };
            step(r, &d, "r", "h", &POLICY, 0, &mut c, &mut at, say)
        };

        let mut done = None;
        let lines = said(|say| done = Some(run(&r, say)));
        let failed =
            "no forget or prune this run: the snapshots couldn't be listed (rustic-bko snapshots: ";
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with(failed), "{lines:?}");
        let want = Done {
            failed: lines,
            ..Done::default()
        };
        assert_eq!(done.unwrap().unwrap(), want);

        let lines = said(|say| preview(&r, &d, "r", "h", &POLICY, 0, say));
        let unknown =
            "would forget: not known, the snapshots couldn't be listed (rustic-bko snapshots: ";
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with(unknown), "{lines:?}");

        r.stop_on(&STOP);
        let mut done = None;
        assert!(said(|say| done = Some(run(&r, say))).is_empty());
        let stop = done.unwrap().unwrap_err();
        assert_eq!((stop.exit, stop.code), (Exit::Failed, "interrupted"));
        assert!(
            stop.text.starts_with("stopped by a signal: snapshots: "),
            "{}",
            stop.text
        );
        assert!(!d.exists());
    }
}
