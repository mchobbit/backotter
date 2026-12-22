//! The stick's commands and the run's steps that read and write it
//! (bko-backup.md, "CLI", "Stick update", Run step 16):
//!
//! - `bko-backup stick [--stick ID] [--allow-fixed-disk /dev/X]`: the
//!   newest checked snapshot's own system.json, read from the repository
//!   (nothing backed up), written to the stick found (`update`), and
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
//!   when more than that fails, and only after `YES` typed at the
//!   terminal, the partition is made again (`mkfs.vfat -F 16` with the
//!   recorded label and serial; `stick.json` with the `stick_id` kept when
//!   it could be read; the shipped `settings.json` and `README.txt`).
//!   It never touches the rest of the stick.
//! - Run step 8 (`copies`): each stick that passes, its copy of this
//!   machine's system.json read off the partition (nothing mounted), for
//!   `layouts_since` and `sequence`.
//! - Run step 16 (`after_pass`): the system.json just backed up and
//!   checked, written to the one stick that passes; any failure is said,
//!   and the run's result stays as it was.

use super::find::{self, Ask, Choice, Level, Stick};
use super::{Media, Outcome, ToWrite, update};
use crate::exit::{Exit, Stop};
use crate::run::report::Report;
use crate::run::{Host, Start};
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

/// The one stick ASK leads to at LEVEL, or why none.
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
    let f = find::find(m, ask, level);
    for l in &f.unreadable {
        say(l);
    }
    match find::choose(&f, ask.stick.as_deref()) {
        Choice::One(s) => match &s.refused {
            None => Ok(s.clone()),
            Some(r) => Err(Stop::new(Exit::Refused, r.code, r.why.clone())),
        },
        Choice::Several(v) => Err(Stop::new(
            Exit::Usage,
            "several_sticks",
            format!(
                "{} rescue sticks are plugged in: {}; choose one with --stick ID",
                v.len(),
                find::listed(&v)
            ),
        )),
        Choice::Unnamed if f.sticks.is_empty() && f.unreadable.is_empty() => Err(Stop::new(
            Exit::Deferred,
            "no_stick",
            "no BackOtter rescue stick is plugged in",
        )),
        Choice::Unnamed if f.sticks.is_empty() => Err(unreadable(&f)),
        Choice::Unnamed => Err(Stop::new(
            Exit::Usage,
            "no_such_stick",
            format!(
                "no rescue stick plugged in is {}; plugged in: {}",
                ask.stick.as_deref().unwrap_or(""),
                if f.sticks.is_empty() {
                    "none".to_string()
                } else {
                    find::listed(&f.sticks.iter().collect::<Vec<_>>())
                }
            ),
        )),
        Choice::None => match f.sticks.as_slice() {
            [] if !f.unreadable.is_empty() => Err(unreadable(&f)),
            [] => Err(Stop::new(
                Exit::Deferred,
                "no_stick",
                "no BackOtter rescue stick is plugged in",
            )),
            [s] => {
                let r = s.refused.clone().unwrap_or_else(|| find::Refusal {
                    code: "internal",
                    why: String::new(),
                });
                Err(Stop::new(Exit::Refused, r.code, r.why))
            }
            many => Err(Stop::new(
                Exit::Refused,
                "stick_refused",
                many.iter()
                    .filter_map(|s| s.refused.as_ref().map(|r| r.why.clone()))
                    .collect::<Vec<_>>()
                    .join("; "),
            )),
        },
    }
}

/// No stick passes, and some disk's partition 1 or marker couldn't be
/// read (each said already): exit 3, not "none plugged in".
fn unreadable(f: &find::Finding) -> Stop {
    Stop::new(
        Exit::Refused,
        "unreadable",
        format!("no rescue stick could be used: {}", f.unreadable.join("; ")),
    )
}

/// This machine's folder on the stick: system.json's `machine.install_id`.
pub fn folder(st: &State) -> String {
    crate::system::system_id(&st.install_id)
}

/// O said, and `sticks.json` updated for it at NOW (seconds).
fn record(st: &State, o: &Outcome, now: i64, rep: &mut Report) -> Result<(), String> {
    for l in &o.lines {
        rep.note(format!("stick: {l}"));
    }
    rep.note(o.line());
    let now = bko_holt::report::rfc3339(u64::try_from(now).unwrap_or(0));
    let list = super::recorded(&st.sticks, o, &now);
    if list != st.sticks {
        state::write_sticks(&st.dir, &list)?;
    }
    Ok(())
}

/// Run step 8: the copies of this machine's system.json on the sticks
/// that pass (each sum-checked), for `layouts_since` and `sequence`.
pub fn copies(h: &mut dyn Host, st: &State) -> Vec<Value> {
    let id = folder(st);
    let Some(m) = h.stick_media() else {
        return Vec::new();
    };
    let f = find::find(m, &Ask::default(), Level::Write);
    f.sticks
        .iter()
        .filter(|s| s.refused.is_none())
        .filter_map(|s| super::copy_of(m.sys(), s, &id))
        .filter(|v| {
            v.str_at(&["machine", "install_id"])
                .is_some_and(|x| x.eq_ignore_ascii_case(&id))
        })
        .collect()
}

/// A dry run's word on the stick: which it would write, or why none.
pub fn dry_run(h: &mut dyn Host, rep: &mut Report) {
    let Some(m) = h.stick_media() else {
        return;
    };
    match pick(m, &Ask::default(), Level::Write, &mut |l| rep.say(l)) {
        Ok(s) => rep.say(&format!(
            "would write this machine's system.json to the stick {}",
            s.words()
        )),
        Err(e) if e.code == "no_stick" => {
            rep.say("no rescue stick is plugged in: none would be written");
        }
        Err(e) => rep.say(&format!("no stick would be written: {}", e.text)),
    }
}

/// Run step 16, after a pass: TEXT (DOC parsed), the system.json just
/// backed up, written to the one stick that passes.  Never changes the
/// run's result: what went wrong is said.
pub fn after_pass(h: &mut dyn Host, st: &State, text: &str, doc: &Value, rep: &mut Report) {
    let stop = h.stop_flag();
    let now = h.now();
    let Some(media) = h.stick_media() else {
        return;
    };
    let mut say = |line: &str| rep.say(line);
    let found = match pick(media, &Ask::default(), Level::Write, &mut say) {
        Ok(found) => found,
        Err(e) if e.code == "no_stick" => {
            rep.say("no rescue stick is plugged in: none written");
            return;
        }
        Err(e) if e.code == "several_sticks" => {
            rep.note(format!(
                "no stick written: {} (`bko-backup stick --stick ID`)",
                e.text.trim_end_matches("; choose one with --stick ID")
            ));
            return;
        }
        Err(e) => {
            rep.note(format!("no stick written: {}", e.text));
            return;
        }
    };
    let id = folder(st);
    let what = ToWrite {
        text,
        doc,
        folder: &id,
    };
    match update(media, &found, &what, stop) {
        Ok(done) => {
            rep.stick = Some(done.to_json());
            if let Err(e) = record(st, &done, now, rep) {
                rep.note(format!("the stick was written, but {}: {e}", state::STICKS));
            }
        }
        // `bko-backup stick` refuses the same: its words say the way out.
        Err(e) if e.code == "stick_newer" => {
            rep.note(format!("the stick wasn't written ({}): {}", e.code, e.text));
        }
        Err(e) => rep.note(format!(
            "the stick wasn't written ({}): {}; `bko-backup stick` writes it later",
            e.code, e.text
        )),
    }
}

/// `bko-backup stick`: as the module says.
///
/// # Errors
///
/// As the module says.
pub fn stick(h: &mut dyn Host, ask: &Ask, rep: &mut Report) -> Result<(), Stop> {
    h.start(Start::Check, &mut |l| rep.say(l))?;
    let paths = h.paths().clone();
    let st = state::load(&paths.state)?;
    crate::run::not_built(&st)?;
    crate::run::bundle::verify(&paths.bundle)?;
    let id = folder(&st);
    // The stick first: no reason to reach the repository for none.
    let s = {
        let m = h.stick_media().ok_or_else(no_media)?;
        pick(m, ask, Level::Write, &mut |l| rep.say(l))?
    };
    rep.say(&format!("stick {}", s.words()));
    let mut machine = None;
    let o = crate::run::open_repository(h, &st, true, &mut machine, None, &mut |l| rep.say(l))?;
    let newest = o
        .snaps
        .iter()
        .filter(|x| x.label.is_empty())
        .filter(|x| {
            !x.has_tag(crate::rustic::UNCHECKED) && !x.has_tag(crate::run::decide::DAMAGED_TAG)
        })
        .max_by(|a, b| a.utc.cmp(&b.utc).then_with(|| a.id.cmp(&b.id)))
        .ok_or_else(|| {
            failed(
                "no_checked_backup",
                "the repository has no checked backup: run `bko-backup run` first",
            )
        })?;
    let text = match o.r.dump(
        &newest.id,
        crate::run::SYSTEM_JSON_AT,
        bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX,
    ) {
        Ok(crate::rustic::Dumped::Bytes(b)) => String::from_utf8(b).map_err(|_| {
            failed(
                "snapshot_read",
                format!("snapshot {}'s system.json isn't UTF-8", newest.id),
            )
        })?,
        Ok(crate::rustic::Dumped::NotInTree) => {
            return Err(failed(
                "no_system_json",
                format!("snapshot {} holds no system.json", newest.id),
            ));
        }
        Err(e) => return Err(failed("snapshot_read", e)),
    };
    let doc = bko_holt::json::parse(&text).map_err(|e| {
        failed(
            "snapshot_read",
            format!("snapshot {}'s system.json: {e:?}", newest.id),
        )
    })?;
    let named = doc.str_at(&["machine", "install_id"]).unwrap_or("");
    if !named.eq_ignore_ascii_case(&id) {
        return Err(Stop::new(
            Exit::Refused,
            "install_id_mismatch",
            format!(
                "snapshot {}'s system.json is of machine {named:?}, and this one is {id}",
                newest.id
            ),
        ));
    }
    rep.say(&format!(
        "writing snapshot {}'s system.json (sequence {})",
        newest.id,
        doc.get_u64("sequence")
            .map_or_else(|| "none".to_string(), |n| n.to_string())
    ));
    let stop = h.stop_flag();
    let now = h.now();
    let m = h.stick_media().ok_or_else(no_media)?;
    let out = update(
        m,
        &s,
        &ToWrite {
            text: &text,
            doc: &doc,
            folder: &id,
        },
        stop,
    )?;
    rep.stick = Some(out.to_json());
    record(&st, &out, now, rep).map_err(|e| failed("state", e))
}

/// `bko-backup stick` on this machine.
///
/// # Errors
///
/// As `stick`; off Linux, refused.
pub fn stick_this_machine(ask: &Ask, rep: &mut Report) -> Result<(), Stop> {
    #[cfg(target_os = "linux")]
    {
        let mut h = crate::run::live::System::default();
        stick(&mut h, ask, rep)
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
                rewrite_stick_json(m, &s, stop, rep)?;
                if let Some(id) = machine {
                    rep.say(&copy_state(m, &s, id));
                }
                return Ok(());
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
            format!("{dev} wasn't made again: YES wasn't typed (at a terminal)"),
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

/// The config partition of S, its FAT clean and its serial and label the
/// marker's, given a new `stick.json` (`put_stick_json`: a power cut leaves
/// the bad one or the new one), its `stick_id` kept when the bad one's can
/// still be read.  Every other file on it stays as it is.
///
/// # Errors
///
/// S isn't there now, or in use (3); stopped before the write, a mount or
/// the write failed, or it doesn't read back (1).
fn rewrite_stick_json(
    m: &mut dyn Media,
    s: &Stick,
    stop: Option<&AtomicBool>,
    rep: &mut Report,
) -> Result<(), Stop> {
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
    let wrote = super::write::put_stick_json(&at, &stick_json(s, id.as_deref()));
    let off = m.unmount();
    let bad = |e: &str| {
        failed(
            "repair_failed",
            format!("{dev}: {}: {e}", super::STICK_JSON),
        )
    };
    wrote.map_err(|e| bad(&e.to_string()))?;
    off.map_err(|e| bad(&e))?;
    let now = find::read_config(m.sys(), dev, &s.marker).map_err(|e| bad(&e.text))?;
    if now != id {
        return Err(bad("its stick_id isn't what was written"));
    }
    rep.say(&format!(
        "{dev}: only {} was bad: written again with stick_id {}; every other file on the partition was left as it is",
        super::STICK_JSON,
        id.as_deref()
            .unwrap_or("null (the next write to the stick gives it a new one)")
    ));
    Ok(())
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
