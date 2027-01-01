//! The stick's commands and the run's steps that read and write it
//! (bko-backup.md, "CLI", "Stick update", Run step 16):
//!
//! - `bko-backup stick [--stick ID] [--allow-fixed-disk /dev/X]`: this
//!   tool's last checked snapshot's own system.json (`choose`: the largest
//!   `sequence`, not the latest time), read from the repository (nothing
//!   backed up), written to the stick found (`update`), and
//!   `sticks.json` updated.  Exits 0 written (or up to date, or nothing
//!   fit and the older copies were removed: said), 4 no stick plugged in,
//!   2 several and none named (they are listed), 3 refused (in use, a
//!   fixed disk, written by a file-copying tool, repartitioned or
//!   reformatted, another machine's copy there, or a later one of this
//!   machine's repository), 1 failed.
//!   (`bko-backup stick write` does the same once its image is on the stick:
//!   `stick_started`.)
//! - `bko-backup stick repair [--stick ID]`: the same checks as a write,
//!   but of the config partition's number and size only; `fsck.vfat -a`,
//!   then `-n` to see it is clean, and the label, serial and `stick.json`
//!   checked.  The file system clean and `stick.json` alone bad: that
//!   file is written again, nothing else touched, nothing asked.  Only
//!   when more than that fails, or that file can't be written (no room, a
//!   bad sector; said why), and only after `YES` typed at the
//!   terminal, the partition is made again (`mkfs.vfat -F 16` with the
//!   recorded label and serial; `stick.json` with the `stick_id` kept when
//!   it could be read; the shipped `settings.json` and `README.txt`).
//!   It never touches the rest of the stick.
//! - Run step 8 (`copies`): each stick that passes, its copy of this
//!   machine's system.json read off the partition (nothing mounted), for
//!   `layouts_since` and `sequence`.
//! - Run step 16 (`after_pass`): the system.json just backed up and
//!   checked, written to the one stick that passes; any failure is said,
//!   as is a later backup of this repository it takes the place of, and
//!   the run's result stays as it was.

use super::find::{self, Ask, Choice, Level, Stick};
use super::{MACHINES, Media, Outcome, STICK_JSON, ToWrite, update};
use crate::exit::{Exit, Stop};
use crate::run::report::Report;
use crate::run::{Host, Start};
use crate::rustic::Snapshot;
use crate::state::{self, State};
use bko_holt::json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

fn failed(code: &'static str, why: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, why.to_string())
}

pub(super) fn no_media() -> Stop {
    failed("internal", "this host has no sticks to look for")
}

/// The one stick ASK leads to at LEVEL, or why none.  The disks that
/// couldn't be read are said first, whatever comes of it.
///
/// # Errors
///
/// None plugged in (4); several and none named, or a name that matches
/// none (2); the one found refused (3).
pub fn pick(
    m: &mut dyn Media,
    ask: &Ask,
    level: Level,
    say: &mut dyn FnMut(&str),
) -> Result<Stick, Stop> {
    // autorewritten
    let found = find::find(m, ask, level);
    for line in &found.unreadable {
        say(line);
    }
    let refused = |r: &find::Refusal| Stop::new(Exit::Refused, r.code, r.why.clone());
    match find::choose(&found, ask.stick.as_deref()) {
        Choice::One(stick) => match &stick.refused {
            None => Ok(stick.clone()),
            Some(r) => Err(refused(r)),
        },
        Choice::Several(sticks) => Err(Stop::new(
            Exit::Usage,
            "several_sticks",
            format!(
                "{} rescue sticks are plugged in: {}; choose one with --stick ID",
                sticks.len(),
                find::listed(&sticks)
            ),
        )),
        // No stick at all, whether one was named or not.
        Choice::Unnamed | Choice::None if found.sticks.is_empty() => {
            Err(no_stick(&found.unreadable))
        }
        Choice::Unnamed => Err(Stop::new(
            Exit::Usage,
            "no_such_stick",
            format!(
                "no rescue stick plugged in is {}; plugged in: {}",
                ask.stick.as_deref().unwrap_or_default(),
                find::listed(&found.sticks.iter().collect::<Vec<_>>())
            ),
        )),
        Choice::None => {
            let refusals = found.sticks.iter().filter_map(|s| s.refused.as_ref());
            match refusals.collect::<Vec<_>>().as_slice() {
                [only] => Err(refused(only)),
                several => {
                    let whys: Vec<&str> = several.iter().map(|r| r.why.as_str()).collect();
                    Err(Stop::new(Exit::Refused, "stick_refused", whys.join("; ")))
                }
            }
        }
    }
}

/// No stick found.  With UNREADABLE disks (partition 1 or its marker
/// couldn't be read) one of them may be it: refused (3), not "none plugged
/// in" (4).
fn no_stick(unreadable: &[String]) -> Stop {
    // autorewritten
    if unreadable.is_empty() {
        return Stop::new(
            Exit::Deferred,
            "no_stick",
            "no BackOtter rescue stick is plugged in",
        );
    }
    Stop::new(
        Exit::Refused,
        "unreadable",
        format!("no rescue stick could be used: {}", unreadable.join("; ")),
    )
}

/// This machine's folder on the stick: system.json's `machine.install_id`.
pub fn folder(st: &State) -> String {
    crate::system::system_id(&st.install_id)
}

/// O said, and `sticks.json` updated for it at NOW (seconds).
fn record(st: &State, o: &Outcome, now: i64, rep: &mut Report) -> Result<(), String> {
    // autorewritten
    for line in &o.lines {
        rep.note(format!("stick: {line}"));
    }
    rep.note(o.line());
    let now = bko_holt::report::rfc3339(u64::try_from(now).unwrap_or(0));
    let sticks = super::recorded(&st.sticks, o, &now);
    if sticks == st.sticks {
        return Ok(());
    }
    state::write_sticks(&st.dir, &sticks)
}

/// STICK's copy of the system.json of the machine ID, sum-checked, and
/// naming that machine (a folder can be copied or edited by hand).
fn this_machines_copy(m: &dyn Media, stick: &Stick, id: &str) -> Option<Value> {
    super::copy_of(m.sys(), stick, id).filter(|copy| {
        copy.str_at(&["machine", "install_id"])
            .is_some_and(|named| named.eq_ignore_ascii_case(id))
    })
}

/// Run step 8: the copies of this machine's system.json on the sticks
/// that pass (each sum-checked), for `layouts_since` and `sequence`.
pub fn copies(h: &mut dyn Host, st: &State) -> Vec<Value> {
    // autorewritten
    let id = folder(st);
    let Some(m) = h.stick_media() else {
        return Vec::new();
    };
    find::find(m, &Ask::default(), Level::Write)
        .sticks
        .iter()
        .filter(|stick| stick.refused.is_none())
        .filter_map(|stick| this_machines_copy(m, stick, &id))
        .collect()
}

/// A dry run's word on the stick: which it would write, or why none.
pub fn dry_run(h: &mut dyn Host, rep: &mut Report) {
    // autorewritten
    let Some(m) = h.stick_media() else {
        return;
    };
    match pick(m, &Ask::default(), Level::Write, &mut |l| rep.say(l)) {
        Ok(stick) => rep.say(&format!(
            "would write this machine's system.json to the stick {}",
            stick.words()
        )),
        Err(e) if e.code == "no_stick" => {
            rep.say("no rescue stick is plugged in: none would be written");
        }
        Err(e) => rep.say(&format!("no stick would be written: {}", e.text)),
    }
}

/// The `sequence` of the stick's copy B, when B is of the repository
/// `REPOSITORY_ID`.
fn sequence_there(b: &[u8], repository_id: Option<&str>) -> Option<u64> {
    let copy = bko_holt::json::parse(std::str::from_utf8(b).ok()?).ok()?;
    // Two that name no repository aren't of the same one.
    let same = copy.str_at(&["backup", "repository_id"])? == repository_id?;
    same.then(|| copy.get_u64("sequence")).flatten()
}

/// Run step 16, after a pass: TEXT (DOC parsed), the system.json just
/// backed up, written to the one stick that passes.  KNOWN: the largest
/// `sequence` this machine knew before the run but for the sticks' copies;
/// a copy of this repository above it on the stick isn't one of this
/// machine's as far as it can tell, and its being replaced is noted.  Never
/// changes the run's result: what went wrong is said.
pub fn after_pass(
    h: &mut dyn Host,
    st: &State,
    text: &str,
    doc: &Value,
    known: u64,
    rep: &mut Report,
) {
    // autorewritten
    let stop = h.stop_flag();
    let now = h.now();
    let Some(m) = h.stick_media() else {
        return;
    };
    let stick = match pick(m, &Ask::default(), Level::Write, &mut |l| rep.say(l)) {
        Ok(stick) => stick,
        Err(e) => return none_picked(&e, rep),
    };
    let id = folder(st);
    // Read before the write replaces it.
    let unknown = super::held(m.sys(), &stick, &id)
        .and_then(|copy| sequence_there(&copy.body, doc.str_at(&["backup", "repository_id"])))
        .filter(|n| *n > known);
    let what = ToWrite {
        text,
        doc,
        folder: &id,
    };
    let done = match update(m, &stick, &what, stop) {
        Ok(done) => done,
        Err(e) => {
            // `bko-backup stick` refuses a `stick_newer` the same: its words
            // say the way out.
            let later = if e.code == "stick_newer" {
                ""
            } else {
                "; `bko-backup stick` writes it later"
            };
            rep.note(format!(
                "the stick wasn't written ({}): {}{later}",
                e.code, e.text
            ));
            return;
        }
    };
    if let Some(n) = unknown {
        rep.note(format!(
            "stick {}: it held this machine's backup {n} of the same repository, which neither this machine's state nor its newest snapshots know (another copy of this machine wrote it, or this one was restored from an older backup): this run's took its place, the old copy kept there as {} until the next write when there was room",
            done.stick,
            super::write::PREV
        ));
    }
    rep.stick = Some(done.to_json());
    if let Err(e) = record(st, &done, now, rep) {
        rep.note(format!("the stick was written, but {}: {e}", state::STICKS));
    }
}

/// Says why (E, `pick`'s) a run writes no stick.  None plugged in is the
/// usual case, not kept in the result.
fn none_picked(e: &Stop, rep: &mut Report) {
    // autorewritten
    match e.code {
        "no_stick" => rep.say("no rescue stick is plugged in: none written"),
        // A run takes no --stick: the command that does.
        "several_sticks" => rep.note(format!(
            "no stick written: {} (`bko-backup stick --stick ID`)",
            e.text.trim_end_matches("; choose one with --stick ID")
        )),
        _ => rep.note(format!("no stick written: {}", e.text)),
    }
}

/// A snapshot's own system.json, its text and parsed; None: it has none to
/// use.
type Own = Option<(String, Value)>;

/// The snapshot whose system.json `bko-backup stick` writes.
#[derive(Debug, Clone, PartialEq)]
struct Chosen {
    id: String,
    text: String,
    doc: Value,
}

impl Chosen {
    fn sequence(&self) -> u64 {
        crate::system::sequence_of(&self.doc).unwrap_or(0)
    }
}

/// Of SNAPS' checked ones (no label, neither `bko-unchecked` nor
/// `bko-damaged`), the one to write to the stick:
///
/// - this tool's own (`bko-backup`) with the largest `sequence`.  Not the
///   latest time: a run while the clock was ahead leaves an older backup
///   stamped later, and writing that one would be refused by a stick that
///   holds the last (or put the older one on it).  The search, newest
///   first, ends at the state's sequence STATE, the last this machine
///   gave, unless the stick's copy is later still;
/// - another tool's (bko-stick-backup's) isn't written over one of this
///   tool's, whenever made: it numbers its backups by the count of
///   snapshots, which goes down when step 14 forgets some.  But when the
///   stick holds that very backup (THERE: its copy's bytes and `sequence`,
///   of this repository) and its number is above this tool's last, it is
///   the one: the stick is up to date;
/// - with none of this tool's, the newest of another tool's by time.
///
/// READ gives a snapshot's system.json, None when it has none to use
/// (which it says).  None: no checked snapshot has one.
///
/// # Errors
///
/// READ's.
fn choose(
    snaps: &[Snapshot],
    state: u64,
    there: Option<(&[u8], u64)>,
    read: &mut dyn FnMut(&Snapshot) -> Result<Own, Stop>,
) -> Result<Option<Chosen>, Stop> {
    // autoreviewed: original kept
    let mut checked: Vec<&Snapshot> = snaps
        .iter()
        .filter(|x| x.label.is_empty())
        .filter(|x| {
            !x.has_tag(crate::rustic::UNCHECKED) && !x.has_tag(crate::run::decide::DAMAGED_TAG)
        })
        .collect();
    checked.sort_by(|a, b| b.utc.cmp(&a.utc).then_with(|| b.id.cmp(&a.id)));
    let (own, others): (Vec<&Snapshot>, Vec<&Snapshot>) = checked
        .into_iter()
        .partition(|x| x.has_tag(crate::run::decide::OWN_TAG));
    let mut best: Option<Chosen> = None;
    for s in own {
        let Some((text, doc)) = read(s)? else {
            continue;
        };
        let c = Chosen {
            id: s.id.clone(),
            text,
            doc,
        };
        let n = c.sequence();
        if best.as_ref().is_none_or(|b| n > b.sequence()) {
            best = Some(c);
        }
        if n == state && there.is_none_or(|(_, t)| t <= n) {
            break;
        }
    }
    let last = best.as_ref().map(Chosen::sequence);
    let theirs = there.filter(|(_, t)| last.is_some_and(|n| *t > n));
    if last.is_some() && theirs.is_none() {
        return Ok(best);
    }
    for s in others {
        let Some((text, doc)) = read(s)? else {
            continue;
        };
        let it = match theirs {
            None => true,
            Some((b, t)) => {
                crate::system::sequence_of(&doc) == Some(t)
                    && (b == text.as_bytes() || super::write::body_of(b, &doc))
            }
        };
        if it {
            return Ok(Some(Chosen {
                id: s.id.clone(),
                text,
                doc,
            }));
        }
    }
    Ok(best)
}

/// Snapshot S's own system.json, read with R; None, said, when it has none,
/// its tree is no longer in the index, or it isn't JSON.
///
/// # Errors
///
/// The repository couldn't be read (1).
fn own_system(
    r: &crate::rustic::Rustic,
    s: &Snapshot,
    say: &mut dyn FnMut(&str),
) -> Result<Own, Stop> {
    // autoreviewed: original kept
    let why = match r.dump(
        &s.id,
        crate::run::SYSTEM_JSON_AT,
        bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX,
    ) {
        Ok(crate::rustic::Dumped::Bytes(b)) => match String::from_utf8(b)
            .map_err(|_| "isn't UTF-8".to_string())
            .and_then(|t| match bko_holt::json::parse(&t) {
                Ok(v) => Ok((t, v)),
                Err(e) => Err(format!("isn't JSON ({e:?})")),
            }) {
            Ok(got) => return Ok(Some(got)),
            Err(e) => e,
        },
        Ok(crate::rustic::Dumped::NotInTree) => "isn't there".to_string(),
        Err(e) if crate::run::parse_lost_from_index(&e) => {
            "can't be read: its tree is no longer in the index".to_string()
        }
        Err(e) => return Err(failed("snapshot_read", e)),
    };
    say(&format!(
        "snapshot {}'s system.json {why}: passed over",
        s.id
    ));
    Ok(None)
}

/// `bko-backup stick`: as the module says.
///
/// # Errors
///
/// As the module says.
pub fn stick(h: &mut dyn Host, ask: &Ask, rep: &mut Report) -> Result<(), Stop> {
    h.start(Start::Check, &mut |l| rep.say(l))?;
    stick_started(h, ask, rep)
}

/// `stick` once the lock and the namespace are held.
///
/// # Errors
///
/// As `stick`.
pub(super) fn stick_started(h: &mut dyn Host, ask: &Ask, rep: &mut Report) -> Result<(), Stop> {
    // autorewritten
    let paths = h.paths().clone();
    let st = state::load(&paths.state)?;
    let programs = h.open_bundle(&mut |l| rep.say(l))?;
    let id = folder(&st);

    // The stick first: no reason to reach the repository for none.
    let m = h.stick_media().ok_or_else(no_media)?;
    let s = pick(m, ask, Level::Write, &mut |l| rep.say(l))?;
    let held = super::held(m.sys(), &s, &id);
    rep.say(&format!("stick {}", s.words()));

    let mut machine = None;
    let look = crate::run::Opening::Look;
    let repo =
        crate::run::open_repository(h, &st, &programs, look, &mut machine, None, &mut |l| {
            rep.say(l);
        })?;
    let there = held.as_ref().and_then(|copy| {
        let n = sequence_there(&copy.body, Some(&repo.repository_id))?;
        Some((copy.body.as_slice(), n))
    });
    let chosen = choose(&repo.snaps, st.sequence, there, &mut |snapshot| {
        own_system(&repo.r, snapshot, &mut |l| rep.say(l))
    })?
    .ok_or_else(|| {
        failed(
            "no_checked_backup",
            "the repository has no checked backup with a system.json: run `bko-backup run` first",
        )
    })?;
    let Chosen {
        id: snapshot,
        text,
        doc,
    } = &chosen;

    let named = doc.str_at(&["machine", "install_id"]).unwrap_or("");
    if !named.eq_ignore_ascii_case(&id) {
        return Err(Stop::new(
            Exit::Refused,
            "install_id_mismatch",
            format!(
                "snapshot {snapshot}'s system.json is of machine {named:?}, and this one is {id}"
            ),
        ));
    }
    let sequence = doc
        .get_u64("sequence")
        .map_or_else(|| "none".to_string(), |n| n.to_string());
    rep.say(&format!(
        "writing snapshot {snapshot}'s system.json (sequence {sequence})"
    ));

    let stop = h.stop_flag();
    let now = h.now();
    let m = h.stick_media().ok_or_else(no_media)?;
    let what = ToWrite {
        text,
        doc,
        folder: &id,
    };
    let done = update(m, &s, &what, stop)?;
    rep.stick = Some(done.to_json());
    record(&st, &done, now, rep).map_err(|e| failed("state", e))
}

/// `bko-backup stick` on this machine.
///
/// # Errors
///
/// As `stick`; off Linux, refused.
pub fn stick_this_machine(ask: &Ask, rep: &mut Report) -> Result<(), Stop> {
    // autorewritten
    #[cfg(target_os = "linux")]
    {
        stick(&mut crate::run::live::System::default(), ask, rep)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (ask, rep);
        Err(Stop::new(
            Exit::Refused,
            "not_linux",
            "writes a running Linux system's stick only",
        ))
    }
}

/// `bko-backup stick repair` on this machine.
///
/// # Errors
///
/// As `repair`; off Linux, refused.
pub fn repair_this_machine(want: Option<&str>, rep: &mut Report) -> Result<(), Stop> {
    // autorewritten
    #[cfg(target_os = "linux")]
    {
        repair(&mut crate::run::live::System::default(), want, rep)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (want, rep);
        Err(Stop::new(
            Exit::Refused,
            "not_linux",
            "repairs a stick on Linux only",
        ))
    }
}

/// `bko-backup stick repair`: as the module says.
///
/// # Errors
///
/// As `pick`; not confirmed (3); fsck, mkfs or the writes failed (1).
pub fn repair(h: &mut dyn Host, want: Option<&str>, rep: &mut Report) -> Result<(), Stop> {
    h.start(Start::Check, &mut |l| rep.say(l))?;
    // This machine's folder, when it is set up: its copy's state said.
    let id = state::load(&h.paths().state).ok().map(|st| folder(&st));
    let stop = h.stop_flag();
    let m = h.stick_media().ok_or_else(no_media)?;
    repair_with(m, want, id.as_deref(), stop, rep)
}

/// What STICK's config partition, its FAT clean, holds of FOLDER's
/// system.json: a usable copy, or what to run.
fn copy_state(m: &dyn Media, stick: &Stick, folder: &str) -> String {
    // autorewritten
    let dev = &stick.config_dev;
    if let Some(copy) = this_machines_copy(m, stick, folder) {
        let sequence = copy
            .get_u64("sequence")
            .map_or_else(|| "none".to_string(), |n| n.to_string());
        format!(
            "{dev} holds this machine's system.json (sequence {sequence}), its .sha256 matching"
        )
    } else if super::has_folder(m.sys(), stick, folder) {
        format!(
            "{dev}'s copy of this machine's system.json can't be used (missing, cut off, or failing its .sha256): `bko-backup stick` writes it again"
        )
    } else {
        format!(
            "{dev} holds no copy of this machine's system.json: the next backup, or `bko-backup stick`, writes one"
        )
    }
}

/// `repair`'s work, the host started, over M.
///
/// # Errors
///
/// As `repair`.
pub fn repair_with(
    m: &mut dyn Media,
    want: Option<&str>,
    machine: Option<&str>,
    stop: Option<&AtomicBool>,
    rep: &mut Report,
) -> Result<(), Stop> {
    // autorewritten
    let ask = Ask {
        stick: want.map(str::to_string),
        allow_fixed: None,
    };
    let stick = pick(m, &ask, Level::Repair, &mut |l| rep.say(l))?;
    match check_and_mend(m, &stick, stop, rep)? {
        Checked::Good => {
            if let Some(id) = machine {
                rep.say(&copy_state(m, &stick, id));
            }
            Ok(())
        }
        Checked::Bad { tried } => make_again(m, &stick, tried.as_deref(), stop, rep),
    }
}

/// What `check_and_mend` leaves of a config partition.
enum Checked {
    /// Clean, and the image's: as it was, or mended.
    Good,
    /// Only making it again is left.  TRIED: why the lighter repair,
    /// `stick.json` alone, didn't do, when it was tried.
    Bad { tried: Option<String> },
}

/// STICK's config partition checked, and what can be mended without losing
/// a file on it mended: the FAT by fsck, `stick.json` by writing it again.
///
/// # Errors
///
/// STICK isn't there now, or in use (3); fsck couldn't run (1); as
/// `rewrite_stick_json`.
fn check_and_mend(
    m: &mut dyn Media,
    stick: &Stick,
    stop: Option<&AtomicBool>,
    rep: &mut Report,
) -> Result<Checked, Stop> {
    // autorewritten
    let dev = &stick.config_dev;
    // Free in every namespace (a desktop's mount too) before fsck.
    find::again(m, stick, Level::Repair)?;
    rep.say(&format!("stick {}: checking {dev}", stick.words()));
    let mut fsck = |fix| m.fsck(dev, fix).map_err(|e| failed("fsck_failed", e));
    let fixed = fsck(true)?;
    // -a's own status tells what it did; -n's, whether the FAT is clean.
    let left = fsck(false)?;
    match find::read_config(m.sys(), dev, &stick.marker) {
        Ok(_) if left == 0 => {
            rep.say(&if fixed == 0 {
                format!("{dev}: no errors found")
            } else {
                format!("{dev}: repaired by fsck.vfat -a (it exited {fixed})")
            });
            return Ok(Checked::Good);
        }
        Ok(_) => rep.say(&format!(
            "{dev}: fsck.vfat -a didn't leave it clean (-n exits {left})"
        )),
        Err(bad) => {
            rep.say(&format!("{dev} {}", bad.text));
            if bad.stick_json_only && left == 0 {
                return Ok(match rewrite_stick_json(m, stick, stop, rep)? {
                    Rewritten::Done => Checked::Good,
                    Rewritten::Not(why) => {
                        rep.say(&format!("{dev}: {why}"));
                        Checked::Bad { tried: Some(why) }
                    }
                });
            }
        }
    }
    Ok(Checked::Bad { tried: None })
}

/// STICK's config partition formatted and filled again, once `YES` is
/// typed.  TRIED: `Checked::Bad`'s.
///
/// # Errors
///
/// Not confirmed, or STICK isn't there now, or in use (3); stopped, or
/// mkfs, the mount or the writes failed (1).
fn make_again(
    m: &mut dyn Media,
    stick: &Stick,
    tried: Option<&str>,
    stop: Option<&AtomicBool>,
    rep: &mut Report,
) -> Result<(), Stop> {
    // autorewritten
    let dev = &stick.config_dev;
    let label = &stick.marker.label;
    let serial = &stick.marker.fat_serial;
    let id = stick.stick_id.as_deref();
    let prompt = format!(
        "{dev} of {} is made again: every file on it goes (the machines' system.json copies, their restore logs, bko-rescue's reports, settings.json, bin/), and it gets label {label}, serial {serial}, the stick ID {}. The rest of the stick isn't touched. Type YES to go on: ",
        stick.disk.words(),
        id.unwrap_or("(a new one at the next write)")
    );
    if !m.confirm(&prompt, "YES") {
        let tried = tried.map_or_else(String::new, |why| format!("{dev}: {why}; "));
        return Err(Stop::new(
            Exit::Refused,
            "not_confirmed",
            format!("{tried}{dev} wasn't made again: YES wasn't typed (at a terminal)"),
        ));
    }
    if stop.is_some_and(|f| f.load(Ordering::SeqCst)) {
        return Err(failed(
            "interrupted",
            format!("{dev} wasn't made again: stopped"),
        ));
    }
    // The person may have taken minutes: the stick looked for again, the
    // partition still its and free, right before it is formatted.
    find::again(m, stick, Level::Repair)?;
    m.mkfs(dev, label, &serial.replace('-', ""))
        .map_err(|e| failed("mkfs_failed", e))?;
    let at = m.mount(dev, true).map_err(|e| failed("mount_failed", e))?;
    // Unmounted whether it was filled or not.
    let filled = fill(&at, stick).map_err(|e| e.to_string());
    let off = m.unmount();
    filled
        .and(off)
        .map_err(|e| failed("repair_failed", format!("{dev}: {e}")))?;
    find::read_config(m.sys(), dev, &stick.marker)
        .map_err(|e| failed("repair_failed", format!("{dev}, made again, {}", e.text)))?;
    rep.say(&format!(
        "{dev} made again: {STICK_JSON} with stick_id {}; the next backup writes this machine's system.json to it (other machines' and the stick backup's bin/ are gone)",
        id.unwrap_or("null")
    ));
    Ok(())
}

/// The shipped files a repaired partition gets again
/// (stick/config-partition/).
pub const SETTINGS: &str = include_str!("../../../stick/config-partition/settings.json");
pub const README: &str = include_str!("../../../stick/config-partition/README.txt");

/// What `rewrite_stick_json` came to.
enum Rewritten {
    Done,
    /// Not written so that it reads back: why.
    Not(String),
}

/// The config partition of S, its FAT clean and its serial and label the
/// marker's, given a new `stick.json` (`put_stick_json`: a power cut leaves
/// the bad one or the new one), its `stick_id` kept when the bad one's can
/// still be read.  Every other file on it stays as it is.  `Not`: the
/// write failed, or it doesn't read back; making the partition again is
/// what is left.
///
/// # Errors
///
/// S isn't there now, or in use (3); stopped before the write, the mount or
/// the unmount failed (making it again would need them too), or the new
/// file is there but a sync of it failed (1: a second repair looks again).
fn rewrite_stick_json(
    m: &mut dyn Media,
    s: &Stick,
    stop: Option<&AtomicBool>,
    rep: &mut Report,
) -> Result<Rewritten, Stop> {
    // autorewritten
    let dev = &s.config_dev;
    // fsck may just have made it readable.
    let id = find::any_stick_id(m.sys(), dev).or_else(|| s.stick_id.clone());
    if stop.is_some_and(|f| f.load(Ordering::SeqCst)) {
        return Err(failed(
            "interrupted",
            format!("{dev}: stopped before {STICK_JSON} was written"),
        ));
    }
    find::again(m, s, Level::Repair)?;
    let at = m.mount(dev, true).map_err(|e| failed("mount_failed", e))?;
    let wrote = super::write::put_stick_json(m, &at, &stick_json(s, id.as_deref()));
    let off = m.unmount();
    let bad = |e: String| failed("repair_failed", format!("{dev}: {STICK_JSON}: {e}"));
    if let Err(off) = off {
        return Err(bad(match wrote {
            Ok(()) => format!("written, but the partition: {off}"),
            Err(e) => format!("{e}; then the partition: {off}"),
        }));
    }
    // Read back whether the write failed or not: what is there decides.
    let not = match (wrote, find::read_config(m.sys(), dev, &s.marker)) {
        (Ok(()), Ok(there)) if there == id => {
            rep.say(&format!(
                "{dev}: only {STICK_JSON} was bad: written again with stick_id {}; every other file on the partition was left as it is",
                id.as_deref()
                    .unwrap_or("null (the next write to the stick gives it a new one)")
            ));
            return Ok(Rewritten::Done);
        }
        (Err(e), Ok(there)) if there == id => {
            return Err(bad(format!(
                "the new one is there, but may not be on the stick yet ({e}): run `bko-backup stick repair` again"
            )));
        }
        (Err(e), _) => format!(
            "only {STICK_JSON} is bad, but a new one couldn't be written: {e}{}",
            how_to_make_room(&e)
        ),
        (Ok(()), Err(e)) => format!(
            "only {STICK_JSON} was bad, but the new one doesn't read back: it {}",
            e.text
        ),
        (Ok(()), Ok(_)) => format!(
            "only {STICK_JSON} was bad, but the new one doesn't read back: its stick_id isn't what was written"
        ),
    };
    Ok(Rewritten::Not(not))
}

/// What to add to E, a failed write, when all it needs is room.
fn how_to_make_room(e: &std::io::Error) -> String {
    if e.kind() != std::io::ErrorKind::StorageFull {
        return String::new();
    }
    format!(
        " (the partition is full: to keep what is on it, mount it, delete what you can spare, {MACHINES}/*/{}/ or {}/ say, and run `bko-backup stick repair` again)",
        super::write::LOGS,
        super::REPORTS
    )
}

/// A `stick.json` for S's image, its `stick_id` ID.
pub(super) fn stick_json(s: &Stick, id: Option<&str>) -> Value {
    bko_holt::json::Obj::new()
        .set("format", "backotter-stick")
        .set("schema", 1u64)
        .set("image_id", s.marker.image_id.as_str())
        .set("stick_id", id.map_or(Value::Null, Value::from))
        .build()
}

/// A partition just made, mounted at AT: `backotter/machines/`,
/// `stick.json` (image S's, its `stick_id` kept), the shipped
/// `settings.json` and `README.txt`.
fn fill(at: &std::path::Path, s: &Stick) -> std::io::Result<()> {
    // autorewritten
    use std::fs::File;
    use std::io::Write as _;

    std::fs::create_dir_all(at.join(MACHINES))?;
    let stick_json = stick_json(s, s.stick_id.as_deref()).pretty();
    for (path, text) in [
        (STICK_JSON, stick_json.as_str()),
        ("backotter/settings.json", SETTINGS),
        ("README.txt", README),
    ] {
        let mut file = File::create(at.join(path))?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    File::open(at.join(super::DIR))?.sync_all()?;
    File::open(at)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::super::write::STICK_NEW;
    use super::super::{MACHINES, STICK_JSON, StickJsonStep};
    use super::*;
    use crate::installid::InstallId;
    use crate::run::Paths;
    use crate::stick::fixture::{
        self, BadFat, Busy, Fixture, IMAGE_ID, LOVELACE, NEW_ID, STICK_B, StickKind,
    };
    use bko_holt::testutil::TempDir;
    use std::collections::BTreeMap;
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};

    /// The fixture's first and second stick, as they are said.
    const SDC: &str = "/dev/sdc (Cruzer Blade, 0.0 GB, serial AA0001)";
    const SDD: &str = "/dev/sdd (Cruzer Blade, 0.0 GB, serial BB0001)";

    fn usb_stick() -> Fixture {
        Fixture::with_stick("sdc", StickKind::Usb)
    }

    fn json(text: &str) -> Value {
        bko_holt::json::parse(text).unwrap()
    }

    /// NAME in lovelace's folder on a stick.
    fn in_folder(name: &str) -> String {
        format!("{MACHINES}/{LOVELACE}/{name}")
    }

    /// TEXT as the copy of lovelace's system.json on DISK, its sum right.
    fn put_copy(fx: &mut Fixture, disk: &str, text: &str) {
        let sum = bko_holt::stick::sample::sum(text);
        fx.put(disk, &in_folder("system.json"), text.as_bytes());
        fx.put(disk, &in_folder("system.json.sha256"), sum.as_bytes());
    }

    /// How a command that must fail did: its exit and code.
    fn stopped<T: std::fmt::Debug>(r: Result<T, Stop>) -> (Exit, &'static str) {
        let e = r.unwrap_err();
        (e.exit, e.code)
    }

    /// ACT's result, every line it said, and its report (`said` there: only
    /// the lines it noted).
    fn told<T>(act: impl FnOnce(&mut Report) -> T) -> (T, Vec<String>, Report) {
        // autorewritten
        let dir = TempDir::new("bko-backup-stick-log");
        let path = dir.path().join("run.log");
        let mut rep = Report::default();
        rep.log_to(std::fs::File::create(&path).unwrap(), dir.path().into());
        let done = act(&mut rep);
        let log = std::fs::read_to_string(&path).unwrap();
        // Each line has the time before it.
        let lines = log
            .lines()
            .map(|l| l.split_once(' ').unwrap().1.to_string());
        (done, lines.collect(), rep)
    }

    // pick

    /// `pick` at a write's level, WANT its `--stick`; and what it said.
    fn picked(fx: &mut Fixture, want: Option<&str>) -> (Result<Stick, Stop>, Vec<String>) {
        let ask = Ask {
            stick: want.map(str::to_string),
            allow_fixed: None,
        };
        let mut said = Vec::new();
        let got = pick(fx, &ask, Level::Write, &mut |l| said.push(l.to_string()));
        (got, said)
    }

    #[test]
    fn pick_says_why_none() {
        // autorewritten
        let mut fx = Fixture::with_stick("sdc", StickKind::Fixed);
        assert_eq!(
            stopped(picked(&mut fx, None).0),
            (Exit::Refused, "fixed_disk")
        );

        // Two pass: listed, without the refused one.
        fx.add_stick("sdd", StickKind::Usb, None);
        fx.add_stick("sde", StickKind::Usb, Some(STICK_B));
        let e = picked(&mut fx, None).0.unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Usage, "several_sticks"));
        assert_eq!(
            e.text,
            format!(
                "2 rescue sticks are plugged in: {SDD} [no stick ID yet]; {} [{STICK_B}]; choose one with --stick ID",
                SDD.replace("sdd", "sde")
            )
        );

        // A name chooses among all of them, the refused one too.
        assert_eq!(
            picked(&mut fx, Some("/dev/sde")).0.unwrap().disk.name,
            "sde"
        );
        assert_eq!(
            stopped(picked(&mut fx, Some("sdc")).0),
            (Exit::Refused, "fixed_disk")
        );
        let e = picked(&mut fx, Some(" nope")).0.unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Usage, "no_such_stick"));
        let start = format!("no rescue stick plugged in is  nope; plugged in: {SDC} [");
        assert!(e.text.starts_with(&start), "{}", e.text);
        assert!(e.text.contains(SDD), "{}", e.text);
    }

    #[test]
    fn pick_with_every_stick_refused() {
        // autorewritten
        let mut fx = Fixture::with_stick("sdc", StickKind::Fixed);
        fx.add_stick("sdd", StickKind::Fixed, None);
        let e = picked(&mut fx, None).0.unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "stick_refused"));
        let (first, second) = e.text.split_once("; ").unwrap();
        assert!(first.starts_with(SDC), "{}", e.text);
        assert!(second.starts_with(SDD), "{}", e.text);

        // One refused and one that can't be read: the refusal, the other
        // disk only said.
        fx.marker_text("/dev/sdd1", "{");
        let (got, said) = picked(&mut fx, None);
        assert_eq!(stopped(got), (Exit::Refused, "fixed_disk"));
        assert!(said.len() == 1 && said[0].starts_with(SDD), "{said:?}");
    }

    #[test]
    fn pick_none_plugged_in_or_unreadable() {
        // autorewritten
        // Only a loop device, which counts only when it is named to be
        // allowed.
        let mut fx = Fixture::with_stick("loop7", StickKind::Loop);
        for want in [None, Some("nope")] {
            assert_eq!(
                stopped(picked(&mut fx, want).0),
                (Exit::Deferred, "no_stick")
            );
        }
        // Only a marker that can't be read: refused, not "none plugged in".
        let mut fx = usb_stick();
        fx.marker_text("/dev/sdc1", "{\"format\": \"backotter-image\"}");
        for want in [None, Some("nope")] {
            let (got, said) = picked(&mut fx, want);
            let e = got.unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "unreadable"));
            assert_eq!(said.len(), 1);
            assert_eq!(
                e.text,
                format!("no rescue stick could be used: {}", said[0])
            );
        }
        // Said as well when another stick passes.
        fx.add_stick("sdd", StickKind::Usb, None);
        let (got, said) = picked(&mut fx, None);
        assert_eq!(got.unwrap().disk.name, "sdd");
        assert_eq!(said.len(), 1);
    }

    // The run's steps

    /// lovelace, up to the repository: its drive is never plugged in, so no
    /// test here runs rustic-bko.
    struct Machine {
        dir: TempDir,
        paths: Paths,
        stick: Option<Fixture>,
        /// Another run has the lock.
        locked: bool,
        now: i64,
    }

    impl Machine {
        fn new(stick: Option<Fixture>) -> Self {
            // autorewritten
            let dir = TempDir::new("bko-backup-stick-cmd");
            let at = |name: &str| dir.path().join(name);
            let paths = Paths {
                state: at("state"),
                logs: at("logs"),
                bundle: at("bundle"),
                cache: at("cache"),
                work: at("work"),
                pin: at("pin"),
                hooks_pending: at("hooks-pending"),
            };
            Machine {
                dir,
                paths,
                stick,
                locked: false,
                now: 1_800_000_000,
            }
        }

        /// What setup leaves in the state folder.
        fn set_up(&self) -> State {
            let dir = &self.paths.state;
            let config = crate::config::tests::minimal();
            let config = crate::config::Config::parse(&config).unwrap();
            state::write_config(dir, &config).unwrap();
            state::write_install_id(dir, &InstallId::parse(LOVELACE).unwrap()).unwrap();
            state::write_file(dir, state::PASSWORD, b"correct horse").unwrap();
            state::load(dir).unwrap()
        }

        /// A bundle whose sums are right.
        fn install_bundle(&self) {
            // autorewritten
            use std::os::unix::fs::PermissionsExt;
            let closed = |p: &Path| {
                let mode = std::fs::Permissions::from_mode(0o755);
                std::fs::set_permissions(p, mode).unwrap();
            };
            let dir = &self.paths.bundle;
            std::fs::create_dir(dir).unwrap();
            closed(self.dir.path());
            closed(dir);
            let sum = bko_holt::bytes::sha256_hex(b"x");
            let sums = format!("{sum}  rustic-bko\n{sum}  bko-holt\n");
            for (name, text) in [
                ("rustic-bko", "x"),
                ("bko-holt", "x"),
                ("SHA256SUMS", &sums),
            ] {
                std::fs::write(dir.join(name), text).unwrap();
                closed(&dir.join(name));
            }
        }

        fn sticks_json(&self) -> PathBuf {
            self.paths.state.join(state::STICKS)
        }

        /// Step 16 for the backup TEXT.
        fn after_pass(&mut self, st: &State, text: &str, known: u64) -> (Vec<String>, Report) {
            let ((), said, rep) = told(|rep| after_pass(self, st, text, &json(text), known, rep));
            (said, rep)
        }
    }

    impl Host for Machine {
        fn paths(&self) -> &Paths {
            &self.paths
        }
        fn start(&mut self, how: Start, _: &mut dyn FnMut(&str)) -> Result<(), Stop> {
            assert!(matches!(how, Start::Check));
            if self.locked {
                return Err(Stop::new(Exit::Deferred, "locked", "another run"));
            }
            Ok(())
        }
        fn stop_flag(&self) -> Option<&'static AtomicBool> {
            None
        }
        fn now(&self) -> i64 {
            self.now
        }
        fn stick_media(&mut self) -> Option<&mut dyn Media> {
            self.stick.as_mut().map(|fx| fx as &mut dyn Media)
        }
        fn mount_target(
            &mut self,
            _: &str,
            _: bool,
            _: &mut dyn FnMut(&str),
        ) -> Result<Option<PathBuf>, Stop> {
            Ok(None)
        }
        fn pin(&mut self, _: &crate::store::Machine) -> Result<PathBuf, String> {
            unreachable!()
        }
        fn busy(&mut self) -> Vec<String> {
            unreachable!()
        }
        fn hold_awake(&mut self, _: &mut dyn FnMut(&str)) {
            unreachable!()
        }
        fn dump(&mut self, _: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
            unreachable!()
        }
        fn special(&self) -> crate::special::Live {
            unreachable!()
        }
        fn others(&mut self, _: &Value, _: &crate::tree::Setup<'_>) -> Result<Vec<String>, Stop> {
            unreachable!()
        }
        fn root_meta(&self) -> Result<Value, String> {
            unreachable!()
        }
        fn build_tree(
            &mut self,
            _: &crate::tree::Plan,
            _: &mut dyn FnMut(&str),
        ) -> Result<PathBuf, Stop> {
            unreachable!()
        }
        fn release_tree(&mut self) -> Vec<String> {
            unreachable!()
        }
    }

    #[test]
    fn the_folder_is_the_uuid_system_json_names() {
        let mut st = Machine::new(None).set_up();
        assert_eq!(folder(&st), LOVELACE);
        let id = format!("root-{}", LOVELACE.to_uppercase());
        st.install_id = InstallId::parse(&id).unwrap();
        assert_eq!(folder(&st), LOVELACE);
    }

    /// Step 8 takes a copy only from a stick that passes, its sum right and
    /// this machine's.
    #[test]
    fn copies_of_this_machine_alone() {
        // autorewritten
        let mut h = Machine::new(None);
        let st = h.set_up();
        assert!(copies(&mut h, &st).is_empty());

        let mut fx = usb_stick();
        fx.add_stick("sdd", StickKind::Usb, None);
        fx.add_stick("sde", StickKind::Fixed, None);
        let upper = fixture::system(3, "").replace(LOVELACE, &LOVELACE.to_uppercase());
        put_copy(&mut fx, "sdc", &upper);
        let babbage = fixture::system(4, "").replace(LOVELACE, fixture::BABBAGE);
        put_copy(&mut fx, "sdd", &babbage);
        put_copy(&mut fx, "sde", &fixture::system(5, ""));
        h.stick = Some(fx);
        assert_eq!(copies(&mut h, &st), [json(&upper)]);

        let cut_off = &upper.as_bytes()[..20];
        let fx = h.stick.as_mut().unwrap();
        fx.put("sdc", &in_folder("system.json"), cut_off);
        assert!(copies(&mut h, &st).is_empty());
    }

    /// What a dry run says, and step 16 when it writes none.
    #[test]
    fn why_a_run_writes_no_stick() {
        // autorewritten
        // No media, nothing to say.
        let mut h = Machine::new(None);
        let st = h.set_up();
        let ((), dry, _) = told(|rep| dry_run(&mut h, rep));
        let (said, _) = h.after_pass(&st, &fixture::system(5, ""), 4);
        assert!(dry.is_empty() && said.is_empty());

        let loop_only = Fixture::with_stick("loop7", StickKind::Loop);
        let mut two = usb_stick();
        two.add_stick("sdd", StickKind::Usb, None);
        let listed = format!(
            "2 rescue sticks are plugged in: {SDC} [no stick ID yet]; {SDD} [no stick ID yet]"
        );
        let fixed = Fixture::with_stick("sdc", StickKind::Fixed);
        let not_removable = format!(
            "{SDC} is neither removable nor on USB: to write it, name it, `bko-backup stick --allow-fixed-disk /dev/sdc`"
        );
        for (fx, dry_says, says, kept) in [
            (
                loop_only,
                "no rescue stick is plugged in: none would be written".to_string(),
                "no rescue stick is plugged in: none written".to_string(),
                false,
            ),
            (
                two,
                format!("no stick would be written: {listed}; choose one with --stick ID"),
                format!("no stick written: {listed} (`bko-backup stick --stick ID`)"),
                true,
            ),
            (
                fixed,
                format!("no stick would be written: {not_removable}"),
                format!("no stick written: {not_removable}"),
                true,
            ),
        ] {
            h.stick = Some(fx);
            let ((), dry, rep) = told(|rep| dry_run(&mut h, rep));
            assert_eq!(dry, [dry_says]);
            assert!(rep.said.is_empty());
            let (said, rep) = h.after_pass(&st, &fixture::system(5, ""), 4);
            assert_eq!(said, [says]);
            assert_eq!(rep.said.len(), usize::from(kept), "{said:?}");
            assert_eq!(rep.stick, None);
        }
    }

    /// A stick is there, but its write fails: `bko-backup stick` is the way
    /// out, unless it would refuse the same.
    #[test]
    fn a_run_says_why_the_stick_wasn_t_written() {
        // autorewritten
        let mut fx = usb_stick();
        put_copy(&mut fx, "sdc", &fixture::system(9, ""));
        let mut h = Machine::new(Some(fx));
        let st = h.set_up();
        let ((), dry, rep) = told(|rep| dry_run(&mut h, rep));
        assert_eq!(
            dry,
            [format!(
                "would write this machine's system.json to the stick {SDC}"
            )]
        );
        assert!(rep.said.is_empty());

        // The stick's 9 is above KNOWN, but stays: not said to be replaced.
        let (said, rep) = h.after_pass(&st, &fixture::system(5, ""), 4);
        assert_eq!(said.len(), 1, "{said:?}");
        let newer =
            "the stick wasn't written (stick_newer): the stick holds this machine's backup 9 ";
        assert!(said[0].starts_with(newer), "{said:?}");
        assert!(!said[0].contains("writes it later"), "{said:?}");
        assert_eq!((rep.said, rep.stick), (said, None));

        h.stick.as_mut().unwrap().busy("sdc", Busy::Claimed);
        let (said, rep) = h.after_pass(&st, &fixture::system(10, ""), 4);
        assert_eq!(said.len(), 1, "{said:?}");
        let in_use = format!("the stick wasn't written (in_use): {SDC}: /dev/sdc3 is in use");
        assert!(said[0].starts_with(&in_use), "{said:?}");
        assert!(
            said[0].ends_with("; `bko-backup stick` writes it later"),
            "{said:?}"
        );
        assert_eq!((rep.said, rep.stick), (said, None));
        assert!(!h.sticks_json().exists());
    }

    #[test]
    fn a_run_writes_the_stick_and_records_it() {
        // autorewritten
        let mut fx = usb_stick();
        put_copy(&mut fx, "sdc", &fixture::system(4, ""));
        let mut h = Machine::new(Some(fx));
        h.now = -1;
        h.set_up();
        let load = |h: &Machine| state::load(&h.paths.state).unwrap();
        let copy =
            |h: &Machine| h.stick.as_ref().unwrap().files("sdc")[&in_folder("system.json")].clone();

        // It holds the last backup known: nothing to remark on.
        let five = fixture::system(5, "");
        let st = load(&h);
        let (said, rep) = h.after_pass(&st, &five, 4);
        assert_eq!(copy(&h), five.as_bytes());
        assert_eq!(
            said.last().unwrap(),
            &format!("stick {SDC}: system.json written (sequence 5)")
        );
        assert!(!said.iter().any(|l| l.contains("it held")), "{said:?}");
        assert_eq!(rep.said, said);
        let written = rep.stick.unwrap();
        assert_eq!(written.get_str("answer"), Some("whole"));
        assert_eq!(written.get_str("stick_id"), Some(NEW_ID));
        // A clock before 1970 counts as 1970.
        let recorded = load(&h).sticks;
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].stick_id, NEW_ID);
        assert_eq!(recorded[0].written, "1970-01-01T00:00:00Z");
        assert_eq!(recorded[0].sequence, 5);

        // The same again changes nothing in the list: no file written.
        let st = load(&h);
        std::fs::remove_file(h.sticks_json()).unwrap();
        let (said, rep) = h.after_pass(&st, &five, 4);
        let words = format!("{SDC}, stick {NEW_ID}");
        assert_eq!(
            said.last().unwrap(),
            &format!("stick {words}: it holds this backup's system.json already (sequence 5)")
        );
        assert_eq!(rep.stick.unwrap().get_str("answer"), Some("up_to_date"));
        assert!(!h.sticks_json().exists());

        // One above KNOWN there, its .sha256 wrong: replaced, and noted
        // first.  The record fails, the write still counts.
        let sum = in_folder("system.json.sha256");
        h.stick.as_mut().unwrap().put("sdc", &sum, b"x");
        let mut st = load(&h);
        st.dir = PathBuf::from("/dev/null/state");
        let (said, rep) = h.after_pass(&st, &fixture::system(6, ""), 4);
        let held = format!(
            "stick {words}: it held this machine's backup 5 of the same repository, which neither this machine's state nor its newest snapshots know "
        );
        assert!(said[0].starts_with(&held), "{said:?}");
        assert!(
            said[0].contains(" kept there as system.prev.json "),
            "{said:?}"
        );
        let last = said.last().unwrap();
        assert!(
            last.starts_with("the stick was written, but sticks.json: "),
            "{last}"
        );
        assert_eq!(rep.said, said);
        assert_eq!(rep.stick.unwrap().get_u64("sequence"), Some(6));
    }

    #[test]
    fn the_sequence_of_a_copy_of_this_repository() {
        // autorewritten
        let copy = fixture::system(7, "");
        let there = |b: &[u8]| sequence_there(b, Some("a3f9"));
        assert_eq!(there(copy.as_bytes()), Some(7));
        assert_eq!(sequence_there(copy.as_bytes(), Some("b7c1")), None);
        assert_eq!(sequence_there(copy.as_bytes(), None), None);
        // A copy without a repository is of none, not of an unknown one.
        assert_eq!(sequence_there(b"{\"sequence\": 7}", None), None);
        assert_eq!(there(&copy.as_bytes()[..90]), None);
        assert_eq!(there(b"\xff"), None);
    }

    // choose

    const OWN: &[&str] = &["bko-backup"];

    /// A checked snapshot N stamped at second T, tagged TAGS.
    fn snap(n: u64, t: i64, tags: &[&str]) -> Snapshot {
        // autorewritten
        Snapshot {
            id: format!("{n:064x}"),
            original: None,
            tree: String::new(),
            time: bko_holt::report::rfc3339(u64::try_from(t).unwrap()),
            utc: (t, 0),
            hostname: "h".into(),
            label: String::new(),
            paths: vec!["/".into()],
            tags: tags.iter().map(ToString::to_string).collect(),
            error_count: 0,
        }
    }

    fn number(id: &str) -> u64 {
        u64::from_str_radix(id, 16).unwrap()
    }

    /// Snapshot N's system.json, its `sequence` SEQ.
    fn system_of(seq: u64, n: u64) -> String {
        fixture::system(seq, &format!(", \"n\": {n}"))
    }

    /// `choose` over SNAPS, each with its own `sequence` (0: no
    /// system.json), the stick holding THERE: the snapshot's number, and
    /// those read.
    fn chosen(
        snaps: &[(Snapshot, u64)],
        state: u64,
        there: Option<&str>,
    ) -> (Option<u64>, Vec<u64>) {
        // autorewritten
        let list: Vec<Snapshot> = snaps.iter().map(|s| s.0.clone()).collect();
        let there = there.and_then(|text| {
            let n = sequence_there(text.as_bytes(), Some("a3f9"))?;
            Some((text.as_bytes(), n))
        });
        let mut read = Vec::new();
        let got = choose(&list, state, there, &mut |s| {
            read.push(number(&s.id));
            let seq = snaps.iter().find(|x| x.0.id == s.id).unwrap().1;
            Ok((seq > 0).then(|| {
                let text = system_of(seq, number(&s.id));
                let doc = json(&text);
                (text, doc)
            }))
        });
        let got = got.unwrap().map(|c| {
            let n = number(&c.id);
            // Its own document goes with it.
            assert_eq!(c.doc.get_u64("n"), Some(n));
            assert_eq!(json(&c.text), c.doc);
            n
        });
        (got, read)
    }

    #[test]
    fn the_last_backup_by_sequence_is_chosen() {
        // autorewritten
        // As it should be: the newest alone read.
        let mut s = vec![
            (snap(1, 100, OWN), 8),
            (snap(2, 200, OWN), 9),
            (snap(3, 300, OWN), 10),
        ];
        assert_eq!(chosen(&s, 10, None), (Some(3), vec![3]));
        // 9 made while the clock ran ahead, 10 after it was set right.
        s[1].0 = snap(2, 900, OWN);
        assert_eq!(chosen(&s, 10, None), (Some(3), vec![2, 3]));
        assert_eq!(chosen(&s, 10, Some(&system_of(7, 0))).0, Some(3));
        assert_eq!(
            chosen(&s, 10, Some(&system_of(10, 3))),
            (Some(3), vec![2, 3])
        );
        // The state's number names a backup never checked: all read.
        s.push((snap(4, 950, &["bko-backup", "bko-unchecked"]), 11));
        s.push((snap(5, 960, &["bko-backup", "bko-damaged"]), 12));
        assert_eq!(chosen(&s, 12, None), (Some(3), vec![2, 3, 1]));
        // A state from before the last backups (this machine restored), and
        // a stick later than the one it names: the search goes on.
        assert_eq!(chosen(&s, 9, None), (Some(2), vec![2]));
        assert_eq!(chosen(&s, 8, None), (Some(3), vec![2, 3, 1]));
        assert_eq!(chosen(&s, 9, Some(&system_of(10, 3))).0, Some(3));
        // One with no system.json is passed over.
        s[2].1 = 0;
        assert_eq!(chosen(&s, 10, None).0, Some(2));
        // A label, no checked one, nothing at all.
        let mut l = snap(1, 100, OWN);
        l.label = "x".into();
        assert_eq!(chosen(&[(l, 5)], 5, None).0, None);
        assert_eq!(chosen(&[], 0, None).0, None);
    }

    #[test]
    fn of_equal_numbers_the_newest_is_chosen() {
        let s = [
            (snap(1, 300, OWN), 5),
            (snap(3, 200, OWN), 5),
            (snap(2, 300, OWN), 5),
        ];
        // The same second: the larger ID first.
        assert_eq!(chosen(&s, 9, None), (Some(2), vec![2, 1, 3]));
    }

    #[test]
    fn a_document_without_a_number_is_better_than_none() {
        let snaps = [snap(1, 100, OWN), snap(2, 200, &[])];
        let got = choose(&snaps, 5, None, &mut |_| {
            Ok(Some(("{}".to_string(), json("{}"))))
        });
        assert_eq!(number(&got.unwrap().unwrap().id), 1);
    }

    /// The repository can't be read: no older backup passes for the last.
    #[test]
    fn a_failed_read_ends_the_search() {
        // autorewritten
        let snaps = [snap(1, 100, OWN), snap(2, 200, OWN), snap(3, 300, OWN)];
        let mut reads = 0;
        let got = choose(&snaps, 9, None, &mut |s| {
            reads += 1;
            if number(&s.id) == 2 {
                return Err(Stop::new(Exit::Failed, "snapshot_read", "gone"));
            }
            let text = system_of(5, 3);
            let doc = json(&text);
            Ok(Some((text, doc)))
        });
        assert_eq!(stopped(got), (Exit::Failed, "snapshot_read"));
        assert_eq!(reads, 2);
    }

    #[test]
    fn another_tools_backup_isn_t_written_over_this_tools() {
        // autorewritten
        // bko-stick-backup's, the latest, numbered 25 (24 snapshots left
        // and one) when this tool is at 300.
        let s = vec![
            (snap(1, 100, OWN), 299),
            (snap(2, 200, OWN), 300),
            (snap(3, 300, &[]), 25),
        ];
        assert_eq!(chosen(&s, 300, None), (Some(2), vec![2]));
        assert_eq!(chosen(&s, 300, Some(&system_of(300, 2))).0, Some(2));
        assert_eq!(chosen(&s, 300, Some(&system_of(25, 3))).0, Some(2));
        // Its number above this tool's, and the stick holding that very
        // backup, whole or without its layout: that one (up to date).
        let s = vec![
            (snap(1, 100, OWN), 5),
            (snap(2, 200, &[]), 40),
            (snap(3, 300, &[]), 41),
        ];
        assert_eq!(chosen(&s, 5, None).0, Some(1));
        assert_eq!(
            chosen(&s, 5, Some(&system_of(40, 2))),
            (Some(2), vec![1, 3, 2])
        );
        let doc = json(&system_of(41, 3));
        let body = bko_holt::stick::without_layout(&doc, "stick_full", 9).pretty();
        assert_eq!(chosen(&s, 5, Some(&body)).0, Some(3));
        // The same number, another copy of the machine's: this tool's, for
        // `stick_newer` to refuse.
        assert_eq!(chosen(&s, 5, Some(&system_of(41, 9))).0, Some(1));
        // Not above this tool's: another tool's isn't even read.
        let same = [(snap(1, 100, OWN), 5), (snap(2, 200, &[]), 5)];
        let held = system_of(5, 2);
        assert_eq!(chosen(&same, 5, Some(&held)), (Some(1), vec![1]));
        // Another repository's number says nothing.
        let other = system_of(41, 3).replace("\"a3f9\"", "\"b7c1\"");
        assert_eq!(chosen(&s, 5, Some(&other)).0, Some(1));
        // Only another tool's there: its newest.
        assert_eq!(chosen(&s[1..], 0, None), (Some(3), vec![3]));
    }

    // The commands, up to the repository

    #[test]
    fn stick_looks_for_the_stick_before_the_repository() {
        // autorewritten
        let mut h = Machine::new(None);
        let ask = Ask::default();
        let run = |h: &mut Machine| {
            let (done, said, rep) = told(|rep| stick(h, &ask, rep));
            assert_eq!(rep.stick, None);
            (done.unwrap_err(), said)
        };
        h.locked = true;
        assert_eq!(run(&mut h).0.code, "locked");
        h.locked = false;
        let no_state = state::load(&h.paths.state).unwrap_err();
        assert_eq!(run(&mut h).0, no_state);
        h.set_up();
        assert_eq!(run(&mut h).0.code, "bundle");
        h.install_bundle();
        let e = run(&mut h).0;
        assert_eq!((e.exit, e.code), (Exit::Failed, "internal"));
        h.stick = Some(Fixture::with_stick("loop7", StickKind::Loop));
        assert_eq!(run(&mut h).0.code, "no_stick");
        h.stick = Some(usb_stick());
        let (e, said) = run(&mut h);
        assert_eq!(e.code, "target_absent");
        assert_eq!(said, [format!("stick {SDC}")]);
        assert!(h.stick.unwrap().mounts().is_empty());
    }

    /// `repair` works on a machine never set up; one that is hears of its
    /// own copy.
    #[test]
    fn repair_needs_no_setup() {
        // autorewritten
        let mut h = Machine::new(None);
        let run = |h: &mut Machine| {
            let (done, said, _) = told(|rep| repair(h, Some("sdc"), rep));
            (done, said)
        };
        h.locked = true;
        assert_eq!(run(&mut h).0.unwrap_err().code, "locked");
        h.locked = false;
        assert_eq!(stopped(run(&mut h).0), (Exit::Failed, "internal"));
        h.stick = Some(usb_stick());
        let checked = [
            format!("stick {SDC}: checking /dev/sdc3"),
            "/dev/sdc3: no errors found".to_string(),
        ];
        let (done, said) = run(&mut h);
        done.unwrap();
        assert_eq!(said, checked);
        h.set_up();
        let (done, said) = run(&mut h);
        done.unwrap();
        assert_eq!(said[..2], checked);
        assert_eq!(
            said[2..],
            [
                "/dev/sdc3 holds no copy of this machine's system.json: the next backup, or `bko-backup stick`, writes one"
            ]
        );
    }

    // repair

    fn repair_on(fx: &mut Fixture) -> Result<(), Stop> {
        repair_with(fx, None, None, None, &mut Report::default())
    }

    /// What repairing FX, which must work, says after "checking".
    fn repair_says(fx: &mut Fixture) -> Vec<String> {
        let (done, mut said, _) = told(|rep| repair_with(fx, None, None, None, rep));
        done.unwrap_or_else(|e| panic!("{e:?} {said:?}"));
        assert!(said[0].contains(": checking /dev/"), "{said:?}");
        said.split_off(1)
    }

    /// FX's `backotter/stick.json`, parsed.
    fn stick_json_on(fx: &Fixture, disk: &str) -> Value {
        json(std::str::from_utf8(&fx.files(disk)[STICK_JSON]).unwrap())
    }

    /// A stick that must be made again: its label isn't the image's, and
    /// fsck.vfat -a leaves errors.
    fn mislabelled() -> Fixture {
        let mut fx = usb_stick();
        fx.bad_fat("sdc", BadFat::Label);
        fx.fsck = (1, 1);
        fx.yes = true;
        fx
    }

    #[test]
    fn repair_clean_or_fixed_by_fsck() {
        // autorewritten
        let mut fx = usb_stick();
        assert_eq!(repair_says(&mut fx), ["/dev/sdc3: no errors found"]);
        assert_eq!(fx.fsck_log, ["-a /dev/sdc3", "-n /dev/sdc3"]);
        fx.fsck = (1, 0);
        assert_eq!(
            repair_says(&mut fx),
            ["/dev/sdc3: repaired by fsck.vfat -a (it exited 1)"]
        );
        assert!(fx.mkfs_log.is_empty() && fx.asked.is_empty());
        assert!(fx.mounts().is_empty());
    }

    #[test]
    fn repair_says_this_machines_copy() {
        // autorewritten
        let mut fx = usb_stick();
        let s = fx.the_stick_at(Level::Repair);
        let state = |fx: &Fixture| copy_state(fx, &s, LOVELACE);
        let unusable = "/dev/sdc3's copy of this machine's system.json can't be used (missing, cut off, or failing its .sha256): `bko-backup stick` writes it again";
        let one = fixture::system(1, "");
        assert!(state(&fx).contains("holds no copy"));
        // The folder there, a write cut off in it.
        fx.put("sdc", &in_folder("system.json.new"), one.as_bytes());
        assert_eq!(state(&fx), unusable);
        put_copy(&mut fx, "sdc", &one);
        assert_eq!(
            state(&fx),
            "/dev/sdc3 holds this machine's system.json (sequence 1), its .sha256 matching"
        );
        put_copy(&mut fx, "sdc", &one.replace("\"sequence\": 1", "\"n\": 1"));
        assert!(state(&fx).contains("(sequence none)"));
        // Another machine's, its sum right all the same.
        put_copy(&mut fx, "sdc", &one.replace(LOVELACE, fixture::BABBAGE));
        assert_eq!(state(&fx), unusable);
        put_copy(&mut fx, "sdc", &one);
        fx.put("sdc", &in_folder("system.json"), b"");
        assert_eq!(state(&fx), unusable);
    }

    #[test]
    fn repair_looks_again_before_formatting() {
        // autorewritten
        // Pulled at the prompt, another disk given its name: not formatted.
        let mut fx = mislabelled();
        fx.at_confirm = Some(Box::new(|fx| fx.set_serial("sdc", "ZZ9999")));
        assert_eq!(
            stopped(repair_on(&mut fx)),
            (Exit::Refused, "stick_changed")
        );
        assert!(fx.mkfs_log.is_empty());
        // Mounted by the desktop while the prompt waited.
        let mut fx = mislabelled();
        fx.at_confirm = Some(Box::new(|fx| fx.busy("sdc", Busy::Claimed)));
        assert_eq!(stopped(repair_on(&mut fx)), (Exit::Refused, "in_use"));
        assert!(fx.mkfs_log.is_empty());
        // Ctrl-C at the prompt with YES typed: not formatted.
        let mut fx = mislabelled();
        let stop = AtomicBool::new(true);
        let e = repair_with(&mut fx, None, None, Some(&stop), &mut Report::default()).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "interrupted"));
        assert_eq!(e.text, "/dev/sdc3 wasn't made again: stopped");
        assert!(fx.asked.len() == 1 && fx.mkfs_log.is_empty());
        // Claimed before fsck: fsck never runs.
        let mut fx = usb_stick();
        fx.busy("sdc", Busy::Claimed);
        assert_eq!(repair_on(&mut fx).unwrap_err().code, "in_use");
        assert!(fx.fsck_log.is_empty());
        // A repartitioned one is never formatted.
        let mut fx = usb_stick();
        fx.resize_config_partition("sdc", 100);
        fx.yes = true;
        assert_eq!(repair_on(&mut fx).unwrap_err().code, "repartitioned");
        assert!(fx.fsck_log.is_empty() && fx.mkfs_log.is_empty());
    }

    #[test]
    fn repair_reformats_only_when_confirmed() {
        // autorewritten
        let mut fx = usb_stick();
        fx.add_stick("sdd", StickKind::Usb, Some(STICK_B));
        fx.busy("sdc", Busy::Mounted);
        fx.bad_fat("sdd", BadFat::Label);
        fx.put("sdd", "backotter/machines/x/system.json", b"{}");
        fx.fsck = (1, 1);
        let e = repair_on(&mut fx).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "not_confirmed"));
        assert_eq!(
            e.text,
            "/dev/sdd3 wasn't made again: YES wasn't typed (at a terminal)"
        );
        assert_eq!(
            fx.asked,
            [format!(
                "/dev/sdd3 of {SDD} is made again: every file on it goes (the machines' system.json copies, their restore logs, bko-rescue's reports, settings.json, bin/), and it gets label BACKOTTER, serial 3F2A-9C71, the stick ID {STICK_B}. The rest of the stick isn't touched. Type YES to go on: "
            )]
        );
        assert!(fx.mkfs_log.is_empty());

        fx.yes = true;
        let said = repair_says(&mut fx);
        let done = format!("/dev/sdd3 made again: {STICK_JSON} with stick_id {STICK_B}; ");
        assert!(said.last().unwrap().starts_with(&done), "{said:?}");
        assert_eq!(fx.mkfs_log, ["/dev/sdd3 BACKOTTER 3F2A9C71"]);
        assert_eq!(fx.mounted(), None);
        // These files, and no other.
        let stick_json = format!(
            "{{\n  \"format\": \"backotter-stick\",\n  \"schema\": 1,\n  \"image_id\": \"{IMAGE_ID}\",\n  \"stick_id\": \"{STICK_B}\"\n}}\n"
        );
        let want = [
            ("README.txt", README),
            ("backotter/settings.json", SETTINGS),
            (STICK_JSON, &stick_json),
        ];
        let want = want.map(|(path, text)| (path.to_string(), text.as_bytes().to_vec()));
        assert_eq!(fx.files("sdd"), BTreeMap::from(want));
        // And it passes a write's checks again.
        assert_eq!(fx.the_stick().disk.name, "sdd");
    }

    #[test]
    fn repair_of_an_unreadable_one_gets_a_null_id() {
        let mut fx = usb_stick();
        fx.bad_fat("sdc", BadFat::NotFat);
        fx.fsck = (4, 4);
        fx.yes = true;
        repair_on(&mut fx).unwrap();
        assert!(fx.asked[0].contains("the stick ID (a new one at the next write)."));
        let id = stick_json_on(&fx, "sdc").get("stick_id").cloned();
        assert_eq!(id, Some(Value::Null));
    }

    /// Made again, but the unmount fails, or it doesn't read back.
    #[test]
    fn a_partition_made_again_is_checked() {
        // autorewritten
        let mut busy = mislabelled();
        busy.unmount_fails = true;
        let mut lost = mislabelled();
        lost.after_unmount = Some(Box::new(|fx| fx.put("sdc", STICK_JSON, b"\0")));
        for (fx, start) in [
            (&mut busy, "/dev/sdc3: umount: target is busy"),
            (
                &mut lost,
                "/dev/sdc3, made again, has a backotter/stick.json that",
            ),
        ] {
            let e = repair_on(fx).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Failed, "repair_failed"));
            assert!(e.text.starts_with(start), "{}", e.text);
            assert_eq!(fx.mkfs_log.len(), 1);
        }
    }

    // repair, `stick.json` alone bad

    type Damage = fn(&mut Fixture);

    /// A stick holding this machine's backup 1 and other files, its
    /// `stick.json` cut off.
    fn cut_off_stick_json() -> Fixture {
        let mut fx = usb_stick();
        let one = fixture::system(1, "");
        fx.put("sdc", &in_folder("system.json"), one.as_bytes());
        fx.put("sdc", "backotter/settings.json", b"{\"edited\": true}");
        fx.put("sdc", STICK_JSON, b"{\"format\": \"backotter-st");
        fx
    }

    /// The FAT clean and only `stick.json` bad (missing, cut off, another
    /// image's): that file alone is written again, nothing asked.
    #[test]
    fn repair_writes_only_a_bad_stick_json_again() {
        // autorewritten
        let others = |fx: &Fixture| {
            let mut files = fx.files("sdc");
            files.remove(STICK_JSON);
            files.remove(STICK_NEW);
            files
        };
        let cases: [(&str, Damage, Option<&str>); 5] = [
            ("cut off", |_| {}, None),
            ("empty", |fx| fx.put("sdc", STICK_JSON, b""), None),
            ("missing", |fx| fx.bad_fat("sdc", BadFat::NoStickJson), None),
            (
                "missing, a write of it cut off before its rename",
                |fx| {
                    fx.bad_fat("sdc", BadFat::NoStickJson);
                    fx.put("sdc", STICK_NEW, b"{\"form");
                },
                None,
            ),
            (
                "another image's, its stick_id still read: kept",
                |fx| {
                    let whole = bko_holt::stick::sample::stick_json();
                    let other = whole.replace(IMAGE_ID, fixture::BABBAGE);
                    fx.put("sdc", STICK_JSON, other.as_bytes());
                },
                Some("9d8c7b6a-0000-4000-8000-000000000001"),
            ),
        ];
        for (what, damage, id) in cases {
            let mut fx = cut_off_stick_json();
            let sum = bko_holt::stick::sample::sum(&fixture::system(1, ""));
            fx.put("sdc", &in_folder("system.json.sha256"), sum.as_bytes());
            fx.put("sdc", "bin/bko-stick-backup", b"theirs");
            damage(&mut fx);
            let before = others(&fx);
            // A write refuses it, naming the way out.
            let e = picked(&mut fx, None).0.unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "reformatted"), "{what}");
            assert!(e.text.contains("`bko-backup stick repair`"), "{}", e.text);

            let (done, said, _) = told(|rep| repair_with(&mut fx, None, Some(LOVELACE), None, rep));
            done.unwrap_or_else(|e| panic!("{what}: {e:?}"));
            let id_words = id.unwrap_or("null (the next write to the stick gives it a new one)");
            assert_eq!(
                said[2..],
                [
                    format!(
                        "/dev/sdc3: only {STICK_JSON} was bad: written again with stick_id {id_words}; every other file on the partition was left as it is"
                    ),
                    "/dev/sdc3 holds this machine's system.json (sequence 1), its .sha256 matching"
                        .to_string()
                ],
                "{what}"
            );
            assert!(fx.asked.is_empty() && fx.mkfs_log.is_empty(), "{what}");
            assert_eq!(fx.mounts(), ["/dev/sdc3 rw"], "{what}");
            assert_eq!(fx.mounted(), None);
            assert_eq!(others(&fx), before, "{what}");
            let files = fx.files("sdc");
            assert!(!files.contains_key(STICK_NEW), "{what}");
            let sj = stick_json_on(&fx, "sdc");
            assert_eq!(sj.get_str("image_id"), Some(IMAGE_ID));
            assert_eq!(sj.get_str("stick_id"), id, "{what}");

            // It passes a write's checks, and a second repair does nothing.
            assert_eq!(fx.the_stick().stick_id.as_deref(), id);
            repair_on(&mut fx).unwrap();
            assert_eq!(fx.files("sdc"), files);
            assert_eq!(fx.mounts().len(), 1);
        }
    }

    #[test]
    fn a_bad_stick_json_and_more_needs_yes() {
        // autorewritten
        let cases: [(&str, Damage); 4] = [
            ("fsck -a leaves errors", |fx| {
                fx.put("sdc", STICK_JSON, b"");
                fx.fsck = (1, 1);
            }),
            ("the label wrong too", |fx| {
                fx.put("sdc", STICK_JSON, b"");
                fx.bad_fat("sdc", BadFat::Label);
            }),
            ("backotter/ gone", |fx| fx.remove("sdc", "backotter")),
            ("a folder in its place", |fx| {
                fx.remove("sdc", STICK_JSON);
                fx.put("sdc", &format!("{STICK_JSON}/x"), b"");
            }),
        ];
        for (what, damage) in cases {
            let mut fx = usb_stick();
            damage(&mut fx);
            let before = fx.files("sdc");
            assert_eq!(
                stopped(repair_on(&mut fx)),
                (Exit::Refused, "not_confirmed"),
                "{what}"
            );
            assert_eq!(fx.files("sdc"), before, "{what}");
            assert!(fx.mounts().is_empty() && fx.mkfs_log.is_empty(), "{what}");
        }
        // Only fsck finds errors: that is said, and YES needed as well.
        let mut fx = usb_stick();
        fx.fsck = (1, 4);
        let (done, said, _) = told(|rep| repair_with(&mut fx, None, None, None, rep));
        assert_eq!(stopped(done), (Exit::Refused, "not_confirmed"));
        assert_eq!(
            said[1..],
            ["/dev/sdc3: fsck.vfat -a didn't leave it clean (-n exits 4)"]
        );
    }

    #[test]
    fn a_stopped_repair_writes_no_stick_json() {
        // autorewritten
        let mut fx = cut_off_stick_json();
        let before = fx.files("sdc");
        let stop = AtomicBool::new(true);
        let e = repair_with(&mut fx, None, None, Some(&stop), &mut Report::default()).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "interrupted"));
        assert_eq!(
            e.text,
            "/dev/sdc3: stopped before backotter/stick.json was written"
        );
        assert_eq!(fx.files("sdc"), before);
        assert!(fx.mounts().is_empty());
    }

    /// A power cut before any step of `stick.json`'s write, half of its
    /// `.new` written, or the rename done and the file's size not (vfat):
    /// the stick has the bad file or the whole new one, all else as it
    /// was, and a second repair completes it.
    #[test]
    fn a_cut_off_stick_json_write_is_repaired_again() {
        // autorewritten
        let mut fx = cut_off_stick_json();
        let was = fx.files("sdc");
        repair_on(&mut fx).unwrap();
        let done = fx.files("sdc");
        let (steps, mut cuts): (Vec<_>, Vec<_>) = fx.stick_json_steps.iter().cloned().unzip();
        assert_eq!(
            steps,
            [
                StickJsonStep::New,
                StickJsonStep::Rename,
                StickJsonStep::SyncDir
            ]
        );
        assert_eq!(cuts[0], was);
        assert_eq!(cuts[1][STICK_JSON], was[STICK_JSON]);
        assert_eq!(cuts[1][STICK_NEW], done[STICK_JSON]);
        assert_eq!(cuts[2], done);
        let mut half = cuts[1].clone();
        half.insert(STICK_NEW.into(), done[STICK_JSON][..9].to_vec());
        let mut empty = done.clone();
        empty.insert(STICK_JSON.into(), Vec::new());
        cuts.extend([half, empty]);
        for (n, cut) in cuts.iter().enumerate() {
            let mut fx = usb_stick();
            fx.set_files("sdc", cut);
            assert_eq!(&fx.files("sdc"), cut, "{n}");
            repair_on(&mut fx).unwrap_or_else(|e| panic!("{n}: {e:?}"));
            assert_eq!(fx.files("sdc"), done, "{n}");
            assert!(fx.asked.is_empty() && fx.mkfs_log.is_empty(), "{n}");
            fx.the_stick();
        }
    }

    /// No room for `stick.json`: the files as they were, no `.new` left,
    /// the way out said; room made, the lighter repair does it.
    #[test]
    fn a_full_partition_can_be_repaired_once_there_is_room() {
        // autorewritten
        let mut fx = cut_off_stick_json();
        let was = fx.files("sdc");
        fx.stick_json_fails = Some((StickJsonStep::New, ErrorKind::StorageFull));
        let (done, said, _) = told(|rep| repair_with(&mut fx, None, None, None, rep));
        let e = done.unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "not_confirmed"));
        let start =
            "/dev/sdc3: only backotter/stick.json is bad, but a new one couldn't be written: ";
        assert!(e.text.starts_with(start), "{}", e.text);
        assert!(
            e.text
                .contains("backotter/machines/*/restore-logs/ or backotter/reports/ say"),
            "{}",
            e.text
        );
        // Why is said before the question, and again in the refusal.
        let refusal = "; /dev/sdc3 wasn't made again: YES wasn't typed (at a terminal)";
        assert_eq!(e.text, format!("{}{refusal}", said.last().unwrap()));
        assert_eq!(fx.asked.len(), 1);
        assert_eq!(fx.files("sdc"), was);
        assert_eq!(fx.mounted(), None);

        fx.stick_json_fails = None;
        repair_on(&mut fx).unwrap();
        assert!(fx.mkfs_log.is_empty() && fx.asked.len() == 1);
    }

    /// `stick.json`'s write fails (a bad sector), or it doesn't read back:
    /// why is said, and making the partition again is offered as for
    /// anything worse.
    #[test]
    fn a_failed_stick_json_write_offers_the_reformat() {
        // autorewritten
        let mut unwritten = cut_off_stick_json();
        unwritten.stick_json_fails = Some((StickJsonStep::Rename, ErrorKind::Other));
        let was = unwritten.files("sdc");
        let mut lost = cut_off_stick_json();
        lost.after_unmount = Some(Box::new(|fx| fx.put("sdc", STICK_JSON, b"\0\0\0\0")));
        let mut another = cut_off_stick_json();
        another.after_unmount = Some(Box::new(|fx| fx.set_stick_id("sdc", Some(STICK_B))));
        for (fx, why) in [
            (
                &mut unwritten,
                "is bad, but a new one couldn't be written: ",
            ),
            (
                &mut lost,
                "was bad, but the new one doesn't read back: it has a ",
            ),
            (
                &mut another,
                "was bad, but the new one doesn't read back: its stick_id isn't what was written; ",
            ),
        ] {
            let e = repair_on(fx).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "not_confirmed"));
            let start = format!("/dev/sdc3: only {STICK_JSON} {why}");
            assert!(e.text.starts_with(&start), "{}", e.text);
            // Room isn't what is missing.
            assert!(!e.text.contains("restore-logs/"), "{}", e.text);
            assert_eq!(fx.asked.len(), 1);
            assert!(fx.mkfs_log.is_empty());
        }
        // Not confirmed: every file as it was, the bad one too, no `.new`, nothing mounted.
        assert!(!unwritten.files("sdc").contains_key(STICK_NEW));
        assert_eq!(unwritten.files("sdc"), was);
        assert_eq!(unwritten.mounted(), None);
        unwritten.yes = true;
        repair_on(&mut unwritten).unwrap();
        assert_eq!(unwritten.mkfs_log.len(), 1);
        unwritten.the_stick();
    }

    /// Nothing is formatted when the new file is there but its folder's
    /// sync failed, nor when the unmount failed: exit 1, and a second
    /// repair finds it whole.
    #[test]
    fn a_stick_json_written_but_not_synced_is_not_reformatted() {
        // autorewritten
        let mut unsynced = cut_off_stick_json();
        unsynced.stick_json_fails = Some((StickJsonStep::SyncDir, ErrorKind::Other));
        let mut busy = cut_off_stick_json();
        busy.unmount_fails = true;
        let mut both = cut_off_stick_json();
        both.stick_json_fails = unsynced.stick_json_fails;
        both.unmount_fails = true;
        for (fx, words) in [
            (
                &mut unsynced,
                "the new one is there, but may not be on the stick yet (other error): run `bko-backup stick repair` again",
            ),
            (&mut busy, "written, but the partition: umount: "),
            (&mut both, "; then the partition: umount: "),
        ] {
            fx.yes = true;
            let e = repair_on(fx).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Failed, "repair_failed"));
            assert!(e.text.contains(words), "{}", e.text);
            fx.stick_json_fails = None;
            fx.unmount_fails = false;
            repair_on(fx).unwrap();
            assert!(fx.asked.is_empty() && fx.mkfs_log.is_empty());
            assert_eq!(fx.mounts().len(), 1);
        }
    }

    #[test]
    fn shipped_files() {
        assert_eq!(json(SETTINGS).get_str("format"), Some("backotter-settings"));
        assert!(README.len() > 1000);
    }
}
