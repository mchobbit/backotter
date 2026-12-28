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
use super::{Media, Outcome, ToWrite, update};
use crate::exit::{Exit, Stop};
use crate::run::report::Report;
use crate::run::{Host, Start};
use crate::rustic::Snapshot;
use crate::state::{self, State};
use bko_holt::json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

/// The shipped files a repaired partition gets again
/// (stick/config-partition/).
pub const SETTINGS: &str = include_str!("../../../stick/config-partition/settings.json");
pub const README: &str = include_str!("../../../stick/config-partition/README.txt");

fn failed(code: &'static str, why: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, why.to_string())
}

fn no_media() -> Stop {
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
    // autorewritten
    h.start(Start::Check, &mut |l| rep.say(l))?;
    let paths = h.paths().clone();
    let st = state::load(&paths.state)?;
    crate::run::bundle::verify(&paths.bundle)?;
    let id = folder(&st);

    // The stick first: no reason to reach the repository for none.
    let m = h.stick_media().ok_or_else(no_media)?;
    let s = pick(m, ask, Level::Write, &mut |l| rep.say(l))?;
    let held = super::held(m.sys(), &s, &id);
    rep.say(&format!("stick {}", s.words()));

    let mut machine = None;
    let look = crate::run::Opening::Look;
    let repo = crate::run::open_repository(h, &st, look, &mut machine, None, &mut |l| rep.say(l))?;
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
    #[cfg(target_os = "linux")]
    {
        let mut h = crate::run::live::System::default();
        repair(&mut h, want, rep)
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
    let id = state::load(&h.paths().state.clone())
        .ok()
        .map(|st| folder(&st));
    let stop = h.stop_flag();
    let m = h.stick_media().ok_or_else(no_media)?;
    repair_with(m, want, id.as_deref(), stop, rep)
}

/// What the partition of S, its FAT clean, holds of FOLDER's system.json:
/// a usable copy, or what to run.
fn copy_state(m: &dyn Media, s: &Stick, folder: &str) -> String {
    let dev = &s.config_dev;
    match super::copy_of(m.sys(), s, folder) {
        Some(v)
            if v.str_at(&["machine", "install_id"])
                .is_some_and(|x| x.eq_ignore_ascii_case(folder)) =>
        {
            format!(
                "{dev} holds this machine's system.json (sequence {}), its .sha256 matching",
                v.get_u64("sequence")
                    .map_or_else(|| "none".to_string(), |n| n.to_string())
            )
        }
        _ if !super::has_folder(m.sys(), s, folder) => format!(
            "{dev} holds no copy of this machine's system.json: the next backup, or `bko-backup stick`, writes one"
        ),
        _ => format!(
            "{dev}'s copy of this machine's system.json can't be used (missing, cut off, or failing its .sha256): `bko-backup stick` writes it again"
        ),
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
    let ask = Ask {
        stick: want.map(str::to_string),
        allow_fixed: None,
    };
    let s = pick(m, &ask, Level::Repair, &mut |l| rep.say(l))?;
    let dev = s.config_dev.clone();
    // Free in every namespace (a desktop's mount too) before fsck.
    find::again(m, &s, Level::Repair)?;
    rep.say(&format!("stick {}: checking {dev}", s.words()));
    let fixed = m.fsck(&dev, true).map_err(|e| failed("fsck_failed", e))?;
    let clean = m.fsck(&dev, false).map_err(|e| failed("fsck_failed", e))?;
    let ours = find::read_config(m.sys(), &dev, &s.marker);
    // Why the lighter repair, stick.json alone, didn't do.
    let mut tried: Option<String> = None;
    match (&ours, clean) {
        (Ok(_), 0) => {
            rep.say(&if fixed == 0 {
                format!("{dev}: no errors found")
            } else {
                format!("{dev}: repaired by fsck.vfat -a (it exited {fixed})")
            });
            if let Some(id) = machine {
                rep.say(&copy_state(m, &s, id));
            }
            return Ok(());
        }
        (Ok(_), n) => rep.say(&format!(
            "{dev}: fsck.vfat -a didn't leave it clean (-n exits {n})"
        )),
        (Err(bad), n) => {
            rep.say(&format!("{dev} {}", bad.text));
            if bad.stick_json_only && n == 0 {
                match rewrite_stick_json(m, &s, stop, rep)? {
                    Rewritten::Done => {
                        if let Some(id) = machine {
                            rep.say(&copy_state(m, &s, id));
                        }
                        return Ok(());
                    }
                    Rewritten::Not(why) => {
                        rep.say(&format!("{dev}: {why}"));
                        tried = Some(why);
                    }
                }
            }
        }
    }
    let label = s.marker.label.clone();
    let serial: String = s.marker.fat_serial.chars().filter(|c| *c != '-').collect();
    let prompt = format!(
        "{dev} of {} is made again: every file on it goes (the machines' system.json copies, their restore logs, bko-rescue's reports, settings.json, bin/), and it gets label {label}, serial {}, the stick ID {}. The rest of the stick isn't touched. Type YES to go on: ",
        s.disk.words(),
        s.marker.fat_serial,
        s.stick_id
            .as_deref()
            .unwrap_or("(a new one at the next write)")
    );
    if !m.confirm(&prompt) {
        return Err(Stop::new(
            Exit::Refused,
            "not_confirmed",
            format!(
                "{}{dev} wasn't made again: YES wasn't typed (at a terminal)",
                tried.map_or_else(String::new, |w| format!("{dev}: {w}; "))
            ),
        ));
    }
    if stop.is_some_and(|f| f.load(Ordering::SeqCst)) {
        return Err(Stop::new(
            Exit::Failed,
            "interrupted",
            format!("{dev} wasn't made again: stopped"),
        ));
    }
    // The person may have taken minutes: the stick looked for again, the
    // partition still its and free, right before it is formatted.
    find::again(m, &s, Level::Repair)?;
    m.mkfs(&dev, &label, &serial)
        .map_err(|e| failed("mkfs_failed", e))?;
    let at = m.mount(&dev, true).map_err(|e| failed("mount_failed", e))?;
    let wrote = fill(&at, &s);
    let off = m.unmount();
    wrote.map_err(|e| failed("repair_failed", format!("{dev}: {e}")))?;
    off.map_err(|e| failed("repair_failed", format!("{dev}: {e}")))?;
    find::read_config(m.sys(), &dev, &s.marker)
        .map_err(|e| failed("repair_failed", format!("{dev}, made again, {}", e.text)))?;
    rep.say(&format!(
        "{dev} made again: {} with stick_id {}; the next backup writes this machine's system.json to it (other machines' and the stick backup's bin/ are gone)",
        super::STICK_JSON,
        s.stick_id.as_deref().unwrap_or("null")
    ));
    Ok(())
}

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
    let dev = &s.config_dev;
    // fsck may just have made it readable.
    let id = find::any_stick_id(m.sys(), dev).or_else(|| s.stick_id.clone());
    if stop.is_some_and(|f| f.load(Ordering::SeqCst)) {
        return Err(Stop::new(
            Exit::Failed,
            "interrupted",
            format!("{dev}: stopped before {} was written", super::STICK_JSON),
        ));
    }
    find::again(m, s, Level::Repair)?;
    let at = m.mount(dev, true).map_err(|e| failed("mount_failed", e))?;
    let wrote = super::write::put_stick_json(m, &at, &stick_json(s, id.as_deref()));
    let off = m.unmount();
    let sj = super::STICK_JSON;
    let bad = |e: String| failed("repair_failed", format!("{dev}: {sj}: {e}"));
    match (&wrote, off) {
        (_, Ok(())) => {}
        (Ok(()), Err(e)) => {
            return Err(bad(format!("written, but the partition: {e}")));
        }
        (Err(w), Err(e)) => return Err(bad(format!("{w}; then the partition: {e}"))),
    }
    let now = find::read_config(m.sys(), dev, &s.marker);
    match (wrote, now) {
        (Ok(()), Ok(now)) if now == id => {}
        (Err(e), Ok(now)) if now == id => {
            return Err(bad(format!(
                "the new one is there, but may not be on the stick yet ({e}): run `bko-backup stick repair` again"
            )));
        }
        (Err(e), _) => {
            let room = if e.kind() == std::io::ErrorKind::StorageFull {
                format!(
                    " (the partition is full: to keep what is on it, mount it, delete what you can spare, {}/*/{}/ or {}/ say, and run `bko-backup stick repair` again)",
                    super::MACHINES,
                    super::write::LOGS,
                    super::REPORTS
                )
            } else {
                String::new()
            };
            return Ok(Rewritten::Not(format!(
                "only {sj} is bad, but a new one couldn't be written: {e}{room}"
            )));
        }
        (Ok(()), Err(e)) => {
            return Ok(Rewritten::Not(format!(
                "only {sj} was bad, but the new one doesn't read back: it {}",
                e.text
            )));
        }
        (Ok(()), Ok(_)) => {
            return Ok(Rewritten::Not(format!(
                "only {sj} was bad, but the new one doesn't read back: its stick_id isn't what was written"
            )));
        }
    }
    rep.say(&format!(
        "{dev}: only {} was bad: written again with stick_id {}; every other file on the partition was left as it is",
        super::STICK_JSON,
        id.as_deref()
            .unwrap_or("null (the next write to the stick gives it a new one)")
    ));
    Ok(Rewritten::Done)
}

/// A `stick.json` for S's image, its `stick_id` ID.
fn stick_json(s: &Stick, id: Option<&str>) -> Value {
    bko_holt::json::Obj::new()
        .set("format", "backotter-stick")
        .set("schema", 1u64)
        .set("image_id", s.marker.image_id.as_str())
        .set("stick_id", id.map_or(Value::Null, |i| Value::Str(i.into())))
        .build()
}

/// A partition just made, mounted at AT: `backotter/machines/`,
/// `stick.json` (image S's, its `stick_id` kept), the shipped
/// `settings.json` and `README.txt`.
fn fill(at: &std::path::Path, s: &Stick) -> std::io::Result<()> {
    let sj = stick_json(s, s.stick_id.as_deref());
    std::fs::create_dir_all(at.join(super::MACHINES))?;
    for (p, b) in [
        (super::STICK_JSON, sj.pretty()),
        ("backotter/settings.json", SETTINGS.to_string()),
        ("README.txt", README.to_string()),
    ] {
        let mut f = std::fs::File::create(at.join(p))?;
        std::io::Write::write_all(&mut f, b.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::File::open(at.join(super::DIR))?.sync_all()?;
    std::fs::File::open(at)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stick::fixture::{self, BadFat, Fixture, StickKind};

    fn say() -> impl FnMut(&str) {
        |_: &str| {}
    }

    #[test]
    fn pick_says_why_none() {
        let mut fx = Fixture::with_stick("sdc", StickKind::Fixed);
        let e = pick(&mut fx, &Ask::default(), Level::Write, &mut say()).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "fixed_disk"));
        fx.add_stick("sdd", StickKind::Usb, None);
        fx.add_stick("sde", StickKind::Usb, None);
        let e = pick(&mut fx, &Ask::default(), Level::Write, &mut say()).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Usage, "several_sticks"));
        assert!(
            e.text.contains("/dev/sdd")
                && e.text.contains("/dev/sde")
                && !e.text.contains("/dev/sdc "),
            "{}",
            e.text
        );
        let e = pick(
            &mut fx,
            &Ask {
                stick: Some("nope".into()),
                allow_fixed: None,
            },
            Level::Write,
            &mut say(),
        )
        .unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Usage, "no_such_stick"));
        let s = pick(
            &mut fx,
            &Ask {
                stick: Some("/dev/sde".into()),
                allow_fixed: None,
            },
            Level::Write,
            &mut say(),
        )
        .unwrap();
        assert_eq!(s.disk.name, "sde");

        let mut fx = Fixture::with_stick("loop7", StickKind::Loop);
        let e = pick(&mut fx, &Ask::default(), Level::Write, &mut say()).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Deferred, "no_stick"));
    }

    #[test]
    fn pick_none_plugged_in_or_unreadable() {
        let named = Ask {
            stick: Some("nope".into()),
            allow_fixed: None,
        };
        // Nothing plugged in (only a loop device, not named): named or not,
        // none plugged in.
        let mut fx = Fixture::with_stick("loop7", StickKind::Loop);
        let e = pick(&mut fx, &named, Level::Write, &mut say()).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Deferred, "no_stick"));
        // Only a marker that can't be read: refused, not "none plugged in".
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        fx.marker_text("/dev/sdc1", "{\"format\": \"backotter-image\"}");
        for ask in [Ask::default(), named] {
            let mut said = Vec::new();
            let e = pick(&mut fx, &ask, Level::Write, &mut |l| {
                said.push(l.to_string());
            })
            .unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "unreadable"), "{ask:?}");
            assert_eq!(said.len(), 1);
        }
    }

    #[test]
    fn repair_looks_again_before_formatting() {
        // Pulled at the prompt, another disk given its name: not formatted.
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        fx.bad_fat("sdc", BadFat::Label);
        fx.fsck = (1, 1);
        fx.yes = true;
        fx.at_confirm = Some(Box::new(|fx: &mut Fixture| fx.set_serial("sdc", "ZZ9999")));
        let e = repair_on(&mut fx).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "stick_changed"));
        assert!(fx.mkfs_log.is_empty());
        // Mounted by the desktop while the prompt waited.
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        fx.bad_fat("sdc", BadFat::Label);
        fx.fsck = (1, 1);
        fx.yes = true;
        fx.at_confirm = Some(Box::new(|fx: &mut Fixture| {
            fx.busy("sdc", fixture::Busy::Claimed);
        }));
        assert_eq!(repair_on(&mut fx).unwrap_err().code, "in_use");
        assert!(fx.mkfs_log.is_empty());
        // Claimed before fsck: fsck never runs.
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        fx.busy("sdc", fixture::Busy::Claimed);
        assert_eq!(repair_on(&mut fx).unwrap_err().code, "in_use");
        assert!(fx.fsck_log.is_empty());
        // Ctrl-C at the prompt with YES typed: not formatted.
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        fx.bad_fat("sdc", BadFat::Label);
        fx.fsck = (1, 1);
        fx.yes = true;
        let stop = AtomicBool::new(true);
        let e = repair_with(&mut fx, None, None, Some(&stop), &mut Report::default()).unwrap_err();
        assert_eq!(e.code, "interrupted");
        assert!(fx.mkfs_log.is_empty());
    }

    #[test]
    fn repair_says_this_machines_copy() {
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        let s = fx.the_stick_at(Level::Repair);
        let id = fixture::LOVELACE;
        assert!(copy_state(&fx, &s, id).contains("no copy"));
        let d = format!("{}/{id}", super::super::MACHINES);
        let one = fixture::system(1, "");
        fx.put("sdc", &format!("{d}/system.json.new"), one.as_bytes());
        let t = copy_state(&fx, &s, id);
        assert!(t.contains("`bko-backup stick` writes it again"), "{t}");
        fx.put("sdc", &format!("{d}/system.json"), one.as_bytes());
        fx.put(
            "sdc",
            &format!("{d}/system.json.sha256"),
            bko_holt::stick::sample::sum(&one).as_bytes(),
        );
        let t = copy_state(&fx, &s, id);
        assert!(t.contains("(sequence 1)"), "{t}");
        fx.put("sdc", &format!("{d}/system.json"), b"");
        assert!(copy_state(&fx, &s, id).contains("can't be used"));
    }

    fn repair_on(fx: &mut Fixture) -> Result<(), Stop> {
        repair_with(fx, None, None, None, &mut Report::default())
    }

    #[test]
    fn repair_clean_or_fixed_by_fsck() {
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        repair_on(&mut fx).unwrap();
        assert_eq!(fx.fsck_log, ["-a /dev/sdc3", "-n /dev/sdc3"]);
        assert!(fx.mkfs_log.is_empty() && fx.asked.is_empty());
        fx.fsck = (1, 0);
        repair_on(&mut fx).unwrap();
        assert!(fx.mkfs_log.is_empty());
    }

    #[test]
    fn repair_reformats_only_when_confirmed() {
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        fx.add_stick("sdd", StickKind::Usb, Some(fixture::STICK_B));
        fx.busy("sdc", fixture::Busy::Mounted);
        fx.bad_fat("sdd", BadFat::Label);
        fx.put("sdd", "backotter/machines/x/system.json", b"{}");
        fx.fsck = (1, 1);
        let e = repair_on(&mut fx).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "not_confirmed"));
        assert_eq!(fx.asked.len(), 1);
        assert!(fx.asked[0].contains("Type YES"), "{}", fx.asked[0]);
        assert!(fx.mkfs_log.is_empty());
        fx.yes = true;
        repair_on(&mut fx).unwrap();
        assert_eq!(fx.mkfs_log, ["/dev/sdd3 BACKOTTER 3F2A9C71"]);
        let f = fx.files("sdd");
        let sj = bko_holt::json::parse(std::str::from_utf8(&f["backotter/stick.json"]).unwrap())
            .unwrap();
        assert_eq!(sj.get_str("stick_id"), Some(fixture::STICK_B));
        assert_eq!(sj.get_str("image_id"), Some(fixture::IMAGE_ID));
        assert_eq!(f["backotter/settings.json"], SETTINGS.as_bytes());
        assert_eq!(f["README.txt"], README.as_bytes());
        assert!(!f.contains_key("backotter/machines/x/system.json"));
        // And it passes a write's checks again.
        assert_eq!(fx.the_stick().disk.name, "sdd");
    }

    /// The FAT clean and only `stick.json` bad (missing, cut off, another
    /// image's): that file alone is written again, nothing asked.
    #[test]
    fn repair_writes_only_a_bad_stick_json_again() {
        use super::super::{STICK_JSON, write::STICK_NEW};
        type Break = fn(&mut Fixture);
        let kept = |f: &std::collections::BTreeMap<String, Vec<u8>>| {
            let mut f = f.clone();
            f.remove(STICK_JSON);
            f.remove(STICK_NEW);
            f
        };
        let cases: [(&str, Break, Option<&str>); 5] = [
            (
                "missing",
                |fx: &mut Fixture| fx.bad_fat("sdc", BadFat::NoStickJson),
                None,
            ),
            (
                "empty",
                |fx: &mut Fixture| fx.put("sdc", STICK_JSON, b""),
                None,
            ),
            (
                "cut off",
                |fx: &mut Fixture| fx.put("sdc", STICK_JSON, b"{\"format\": \"backotter-st"),
                None,
            ),
            // Its stick_id can still be read: kept.
            (
                "another image's",
                |fx: &mut Fixture| fx.bad_fat("sdc", BadFat::OtherImage),
                Some(fixture::STICK_B),
            ),
            // A write of it cut off before its rename.
            (
                "missing, a .new left",
                |fx: &mut Fixture| {
                    fx.bad_fat("sdc", BadFat::NoStickJson);
                    fx.put("sdc", STICK_NEW, b"{\"form");
                },
                None,
            ),
        ];
        let d = format!("{}/{}", super::super::MACHINES, fixture::LOVELACE);
        let one = fixture::system(1, "");
        for (what, damage, id) in cases {
            let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
            fx.set_stick_id("sdc", Some(fixture::STICK_B));
            fx.put("sdc", &format!("{d}/system.json"), one.as_bytes());
            fx.put(
                "sdc",
                &format!("{d}/system.json.sha256"),
                bko_holt::stick::sample::sum(&one).as_bytes(),
            );
            fx.put("sdc", "backotter/settings.json", b"{\"edited\": true}");
            fx.put("sdc", "bin/bko-stick-backup", b"theirs");
            damage(&mut fx);
            let before = fx.files("sdc");
            // A write refuses it, naming the way out.
            let e = pick(&mut fx, &Ask::default(), Level::Write, &mut say()).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "reformatted"), "{what}");
            assert!(e.text.contains("`bko-backup stick repair`"), "{}", e.text);
            repair_on(&mut fx).unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert!(fx.asked.is_empty() && fx.mkfs_log.is_empty(), "{what}");
            assert_eq!(fx.mounts(), ["/dev/sdc3 rw"], "{what}");
            assert_eq!(fx.mounted(), None);
            let f = fx.files("sdc");
            assert_eq!(kept(&f), kept(&before), "{what}");
            assert!(!f.contains_key(STICK_NEW), "{what}");
            let sj = bko_holt::json::parse(std::str::from_utf8(&f[STICK_JSON]).unwrap()).unwrap();
            assert_eq!(sj.get_str("image_id"), Some(fixture::IMAGE_ID));
            assert_eq!(sj.get_str("stick_id"), id, "{what}");
            // It passes a write's checks, and a second repair does nothing.
            assert_eq!(fx.the_stick().stick_id.as_deref(), id);
            repair_on(&mut fx).unwrap();
            assert_eq!(fx.files("sdc"), f);
            assert_eq!(fx.mounts().len(), 1);
        }
    }

    #[test]
    fn a_bad_stick_json_and_more_needs_yes() {
        use super::super::STICK_JSON;
        // The FAT isn't clean after fsck -a.
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        fx.put("sdc", STICK_JSON, b"");
        fx.fsck = (1, 1);
        // Its label is wrong too.
        let mut label = Fixture::with_stick("sdc", StickKind::Usb);
        label.put("sdc", STICK_JSON, b"");
        label.bad_fat("sdc", BadFat::Label);
        // The whole backotter/ is gone.
        let mut folder = Fixture::with_stick("sdc", StickKind::Usb);
        folder.remove("sdc", "backotter");
        // A folder in stick.json's place.
        let mut dir = Fixture::with_stick("sdc", StickKind::Usb);
        dir.remove("sdc", STICK_JSON);
        dir.put("sdc", &format!("{STICK_JSON}/x"), b"");
        for (n, fx) in [&mut fx, &mut label, &mut folder, &mut dir]
            .into_iter()
            .enumerate()
        {
            let before = fx.files("sdc");
            let e = repair_on(fx).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "not_confirmed"), "{n}");
            assert_eq!(fx.files("sdc"), before, "{n}");
            assert!(fx.mounts().is_empty() && fx.mkfs_log.is_empty(), "{n}");
        }
        // Stopped before the write: nothing written.
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        fx.put("sdc", STICK_JSON, b"");
        let before = fx.files("sdc");
        let stop = AtomicBool::new(true);
        let e = repair_with(&mut fx, None, None, Some(&stop), &mut Report::default()).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "interrupted"));
        assert_eq!(fx.files("sdc"), before);
        assert!(fx.mounts().is_empty());
    }

    /// A stick holding this machine's backup 1 and other files, its
    /// `stick.json` cut off, and the files it then has.
    fn cut_off_stick_json() -> Fixture {
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        let d = format!("{}/{}", super::super::MACHINES, fixture::LOVELACE);
        let one = fixture::system(1, "");
        fx.put("sdc", &format!("{d}/system.json"), one.as_bytes());
        fx.put("sdc", "backotter/settings.json", b"{\"edited\": true}");
        fx.put(
            "sdc",
            super::super::STICK_JSON,
            b"{\"format\": \"backotter-st",
        );
        fx
    }

    /// A power cut before any step of `stick.json`'s write, half of its
    /// `.new` written, or the rename done and the file's size not (vfat):
    /// the stick has the bad file or the whole new one, all else as it
    /// was, and a second repair completes it.
    #[test]
    fn a_cut_off_stick_json_write_is_repaired_again() {
        use super::super::{STICK_JSON, StickJsonStep, write::STICK_NEW};
        let mut fx = cut_off_stick_json();
        let was = fx.files("sdc");
        repair_on(&mut fx).unwrap();
        let done = fx.files("sdc");
        let steps: Vec<StickJsonStep> = fx.stick_json_steps.iter().map(|s| s.0).collect();
        assert_eq!(
            steps,
            [
                StickJsonStep::New,
                StickJsonStep::Rename,
                StickJsonStep::SyncDir
            ]
        );
        let mut cuts: Vec<_> = fx.stick_json_steps.iter().map(|s| s.1.clone()).collect();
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
            let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
            fx.set_files("sdc", cut);
            assert_eq!(&fx.files("sdc"), cut, "{n}");
            repair_on(&mut fx).unwrap_or_else(|e| panic!("{n}: {e:?}"));
            assert_eq!(fx.files("sdc"), done, "{n}");
            assert!(fx.asked.is_empty() && fx.mkfs_log.is_empty(), "{n}");
            fx.the_stick();
        }
    }

    /// `stick.json` alone bad, and its write fails (no room, a bad
    /// sector), or it doesn't read back: why is said, and making the
    /// partition again is offered as for anything worse.
    #[test]
    fn a_failed_stick_json_write_offers_the_reformat() {
        use super::super::{STICK_JSON, StickJsonStep, write::STICK_NEW};
        use std::io::ErrorKind;
        for (step, kind) in [
            (StickJsonStep::New, ErrorKind::StorageFull),
            (StickJsonStep::Rename, ErrorKind::Other),
        ] {
            let mut fx = cut_off_stick_json();
            let was = fx.files("sdc");
            fx.stick_json_fails = Some((step, kind));
            // Not confirmed: the files as they were, no .new left, the way
            // out said when it is only room.
            let e = repair_on(&mut fx).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "not_confirmed"));
            assert!(e.text.contains("couldn't be written"), "{}", e.text);
            assert_eq!(
                e.text.contains("restore-logs/"),
                kind == ErrorKind::StorageFull,
                "{}",
                e.text
            );
            assert_eq!(fx.asked.len(), 1);
            assert_eq!(fx.files("sdc"), was);
            assert!(!fx.files("sdc").contains_key(STICK_NEW));
            assert_eq!(fx.mounted(), None);
            // Room made: the lighter repair does it.
            if kind == ErrorKind::StorageFull {
                fx.stick_json_fails = None;
                repair_on(&mut fx).unwrap();
                assert!(fx.mkfs_log.is_empty() && fx.asked.len() == 1);
                continue;
            }
            fx.yes = true;
            repair_on(&mut fx).unwrap();
            assert_eq!(fx.mkfs_log.len(), 1);
            fx.the_stick();
        }
        // Written, but the sector doesn't keep it.
        let mut fx = cut_off_stick_json();
        fx.after_unmount = Some(Box::new(|fx: &mut Fixture| {
            fx.put("sdc", STICK_JSON, b"\0\0\0\0");
        }));
        let e = repair_on(&mut fx).unwrap_err();
        assert_eq!(e.code, "not_confirmed");
        assert!(e.text.contains("doesn't read back"), "{}", e.text);
        assert_eq!(fx.asked.len(), 1);
    }

    /// Nothing is formatted when the new file is there but its folder's
    /// sync failed, nor when the unmount failed: exit 1, and a second
    /// repair finds it whole.
    #[test]
    fn a_stick_json_written_but_not_synced_is_not_reformatted() {
        use super::super::StickJsonStep;
        let mut synced = cut_off_stick_json();
        synced.stick_json_fails = Some((StickJsonStep::SyncDir, std::io::ErrorKind::Other));
        let mut busy = cut_off_stick_json();
        busy.unmount_fails = true;
        for (fx, words) in [
            (&mut synced, "`bko-backup stick repair` again"),
            (&mut busy, "umount"),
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

    /// A checked snapshot N stamped at second T, tagged TAGS.
    fn snap(n: u64, t: i64, tags: &[&str]) -> Snapshot {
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

    /// `choose` over SNAPS, each with its own `sequence` (0: no
    /// system.json): the snapshot's number, and those read.
    fn chosen(
        snaps: &[(Snapshot, u64)],
        state: u64,
        there: Option<&str>,
    ) -> (Option<u64>, Vec<u64>) {
        let list: Vec<Snapshot> = snaps.iter().map(|s| s.0.clone()).collect();
        let number = |id: &str| u64::from_str_radix(id, 16).unwrap();
        let mut read = Vec::new();
        let there = there.map(|b| (b.as_bytes(), sequence_there(b.as_bytes(), Some("a3f9"))));
        let got = choose(
            &list,
            state,
            there.and_then(|(b, n)| n.map(|n| (b, n))),
            &mut |s| {
                read.push(number(&s.id));
                let seq = snaps.iter().find(|x| x.0.id == s.id).unwrap().1;
                Ok((seq > 0).then(|| {
                    let text = fixture::system(seq, &format!(", \"n\": {}", number(&s.id)));
                    let doc = bko_holt::json::parse(&text).unwrap();
                    (text, doc)
                }))
            },
        )
        .unwrap();
        (got.map(|c| number(&c.id)), read)
    }

    #[test]
    fn the_last_backup_by_sequence_is_chosen() {
        const OWN: &[&str] = &["bko-backup"];
        let copy = |seq: u64, n: u64| fixture::system(seq, &format!(", \"n\": {n}"));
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
        assert_eq!(chosen(&s, 10, Some(&copy(7, 0))).0, Some(3));
        assert_eq!(chosen(&s, 10, Some(&copy(10, 3))).0, Some(3));
        // The state's number names a backup never checked: all read.
        s.push((snap(4, 950, &["bko-backup", "bko-unchecked"]), 11));
        s.push((snap(5, 960, &["bko-backup", "bko-damaged"]), 12));
        assert_eq!(chosen(&s, 12, None), (Some(3), vec![2, 3, 1]));
        // A state from before the last backups (this machine restored), and
        // a stick later than the one it names: the search goes on.
        s[1].0 = snap(2, 900, OWN);
        assert_eq!(chosen(&s, 9, Some(&copy(10, 3))).0, Some(3));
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
    fn another_tools_backup_isn_t_written_over_this_tools() {
        const OWN: &[&str] = &["bko-backup"];
        let copy = |seq: u64, n: u64| fixture::system(seq, &format!(", \"n\": {n}"));
        // bko-stick-backup's, the latest, numbered 25 (24 snapshots left
        // and one) when this tool is at 300.
        let s = vec![
            (snap(1, 100, OWN), 299),
            (snap(2, 200, OWN), 300),
            (snap(3, 300, &[]), 25),
        ];
        assert_eq!(chosen(&s, 300, None), (Some(2), vec![2]));
        assert_eq!(chosen(&s, 300, Some(&copy(300, 2))).0, Some(2));
        assert_eq!(chosen(&s, 300, Some(&copy(25, 3))).0, Some(2));
        // Its number above this tool's, and the stick holding that very
        // backup, whole or without its layout: that one (up to date).
        let s = vec![
            (snap(1, 100, OWN), 5),
            (snap(2, 200, &[]), 40),
            (snap(3, 300, &[]), 41),
        ];
        assert_eq!(chosen(&s, 5, None).0, Some(1));
        assert_eq!(chosen(&s, 5, Some(&copy(40, 2))).0, Some(2));
        let doc = bko_holt::json::parse(&copy(41, 3)).unwrap();
        let body = bko_holt::stick::without_layout(&doc, "stick_full", 9).pretty();
        assert_eq!(chosen(&s, 5, Some(&body)).0, Some(3));
        // The same number, another copy of the machine's: this tool's, for
        // `stick_newer` to refuse.
        assert_eq!(chosen(&s, 5, Some(&copy(41, 9))).0, Some(1));
        // Another repository's number says nothing.
        let other = copy(41, 3).replace("\"a3f9\"", "\"b7c1\"");
        assert_eq!(chosen(&s, 5, Some(&other)).0, Some(1));
        // Only another tool's there: its newest.
        assert_eq!(chosen(&s[1..], 0, None), (Some(3), vec![3]));
    }

    #[test]
    fn repair_of_an_unreadable_one_gets_a_null_id() {
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        fx.bad_fat("sdc", BadFat::NotFat);
        fx.fsck = (4, 4);
        fx.yes = true;
        repair_on(&mut fx).unwrap();
        let f = fx.files("sdc");
        let sj = bko_holt::json::parse(std::str::from_utf8(&f["backotter/stick.json"]).unwrap())
            .unwrap();
        assert!(sj.get("stick_id").unwrap().is_null());
        // A repartitioned one is never formatted.
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        fx.resize_config_partition("sdc", 100);
        fx.yes = true;
        let e = repair_on(&mut fx).unwrap_err();
        assert_eq!(e.code, "repartitioned");
        assert!(fx.fsck_log.is_empty() && fx.mkfs_log.is_empty());
    }

    #[test]
    fn shipped_files() {
        assert!(SETTINGS.contains("\"backotter-settings\""));
        assert!(README.len() > 1000);
    }
}
