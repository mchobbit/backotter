//! Writing one machine's system.json to a mounted config partition
//! (stick-config.md, "How it writes", "Room on the partition"): `write`
//! measures the partition's `Room`, asks bko-holt's `stick_write` what fits
//! and carries out its `write_steps` in order; `check` reads back what was
//! written, once the partition is mounted again read-only.
//!
//! What `write` does before the steps, in this order:
//!
//! - `stick.json` must be the stick's own (the marker's `image_id`, the
//!   `stick_id` found), or the stick is refused.
//! - A system.json in the machine's folder that names another machine
//!   (`machine.install_id`) refuses the stick.  So does a later one of the
//!   same repository (a higher `sequence`), but in practice for `bko-backup
//!   stick` alone (decided by the user 2026-12-22): a run numbers its backup
//!   after a copy whose `.sha256` matches, so it writes over that one and
//!   notes it (`other_machine`; open question 23 in
//!   docs/design/bko-backup.md).
//! - A leftover `system.json.new` or `stick.json.new` (a write cut off) is
//!   removed.
//! - `stick.json`'s `stick_id`, null until the first write, is set (`.new`,
//!   fsynced, renamed).
//!
//! A stick that already holds the very bytes, or this backup without its
//! layout when the whole one doesn't fit, is left as it is.  Every rename
//! fsyncs the renamed file (`moved` says why vfat needs it).
//!
//! `settings.json`, `README.txt`, `bin/`, the reports and every other
//! machine's folder are never written; the machine's `restore-logs/` are
//! never touched.

use super::find::Stick;
use super::{
    Answer, MACHINES, Media, Outcome, REPORTS, STICK_JSON, StickJsonStep, ToWrite, failed, refused,
};
use crate::exit::{Exit, Stop};
use bko_holt::json::Value;
use bko_holt::stick::{Room, StickWrite, WriteStep};
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

// A machine's files, in its folder under `MACHINES`.

/// Its newest backup's system.json.
pub const SYSTEM: &str = "system.json";
/// `sha256sum`'s line for `SYSTEM`.
pub const SUM: &str = "system.json.sha256";
/// The system.json before that one.
pub const PREV: &str = "system.prev.json";
/// `sha256sum`'s line for `PREV`.
pub const PREV_SUM: &str = "system.prev.json.sha256";
/// system.json's new copy until it is whole and renamed.
pub const NEW: &str = "system.json.new";
/// `stick.json`'s new copy while its `stick_id` is written.
pub const STICK_NEW: &str = "backotter/stick.json.new";
/// The folder of bko-rescue's restore logs, in the machine's.
pub const LOGS: &str = "restore-logs";

/// What the stick should hold once written: this file, or no system.json.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    File(Vec<u8>),
    Gone,
}

/// The size of the file P; None for anything else there (a folder, a
/// symlink) or nothing.
fn size(p: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(p).ok()?;
    meta.is_file().then_some(meta.len())
}

/// Whether NAME is one of bko-rescue's bug reports: `bko-report-`, a
/// `YYYYMMDD-HHMMSS` stamp, then `.txt` or `-UNREDACTED.txt` (its
/// `report_stamp` rule).
pub fn is_report(name: &str) -> bool {
    // autorewritten
    let is_stamp = |s: &str| {
        s.bytes().enumerate().all(|(i, c)| match i {
            8 => c == b'-',
            _ => c.is_ascii_digit(),
        })
    };
    name.strip_prefix("bko-report-")
        .and_then(|rest| rest.split_at_checked("YYYYMMDD-HHMMSS".len()))
        .is_some_and(|(stamp, tail)| is_stamp(stamp) && matches!(tail, ".txt" | "-UNREDACTED.txt"))
}

/// What the folder P holds: nothing when it can't be read.
fn listed(p: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(p).into_iter().flatten().flatten()
}

/// The partition mounted at AT's `Room` for FOLDER, its statvfs FREE
/// bytes and CLUSTER.
pub fn room(at: &Path, folder: &str, free: u64, cluster: u64) -> Room {
    // autorewritten
    let machines = at.join(MACHINES);
    let dir = machines.join(folder);
    let logs = dir.join(LOGS);
    // vfat takes a name in any case: FOLDER in another one is still ours.
    let is_ours = |e: &fs::DirEntry| e.file_name().to_string_lossy().eq_ignore_ascii_case(folder);
    Room {
        free,
        cluster,
        folder: dir.is_dir(),
        current: size(&dir.join(SYSTEM)),
        prev: size(&dir.join(PREV)),
        prev_sum: dir.join(PREV_SUM).exists(),
        logs: logs
            .is_dir()
            .then(|| listed(&logs).filter_map(|e| size(&e.path())).collect()),
        others: listed(&machines).any(|e| e.path().is_dir() && !is_ours(&e)),
        reports: listed(&at.join(REPORTS))
            .filter(|e| is_report(&e.file_name().to_string_lossy()))
            .filter_map(|e| size(&e.path()))
            .collect(),
    }
}

/// The file P made to hold B, and fsynced.
fn put(p: &Path, b: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(p)?;
    f.write_all(b)?;
    f.sync_all()
}

/// The folder P fsynced: the names made, renamed and removed in it.
fn sync_dir(p: &Path) -> std::io::Result<()> {
    fs::File::open(p)?.sync_all()
}

/// The file P removed, if it is there.
fn gone(p: &Path) -> std::io::Result<()> {
    match fs::remove_file(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// P renamed to TO, and TO's own directory entry made durable: on Linux's
/// vfat a rename gives the new entry its start cluster and size only when
/// the moved file's inode is written back.  Fsyncing the directory doesn't
/// do that; fsyncing the moved file does.
fn moved(p: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(p, to)?;
    fs::File::open(to)?.sync_all()
}

/// `stick.json` at AT, read before anything is written: a
/// `backotter-stick` document of S's image (the marker's `image_id`) with
/// S's `stick_id` (none while it has none).  The document, and that id.
///
/// # Errors
///
/// `stick_changed` (3): it isn't S's (another stick took its place);
/// `stick_write_failed` (1): it can't be read.
fn stick_json(at: &Path, s: &Stick) -> Result<(Value, Option<String>), Stop> {
    // autorewritten
    let text = fs::read_to_string(at.join(STICK_JSON)).map_err(|e| {
        failed(
            "stick_write_failed",
            format!("{}: {STICK_JSON}: {e}", s.words()),
        )
    })?;
    let image = s.marker.image_id.as_str();
    bko_holt::json::parse(&text)
        .ok()
        .filter(|v| {
            v.get_str("format") == Some("backotter-stick") && v.get_str("image_id") == Some(image)
        })
        .and_then(|v| {
            let id = v
                .get_str("stick_id")
                .filter(|id| crate::installid::is_uuid(id))
                .map(str::to_ascii_lowercase);
            (id == s.stick_id).then_some((v, id))
        })
        .ok_or_else(|| {
            refused(
                "stick_changed",
                format!(
                    "{}: the partition mounted holds a {STICK_JSON} that isn't this stick's (image {image}, stick {}): another disk took its place; nothing was written",
                    s.words(),
                    s.stick_id.as_deref().unwrap_or("with no ID yet")
                ),
            )
        })
}

/// The stick's `stick_id`: HAVE (`stick.json` V's at AT), or, none there
/// (its first write), a new one written into it first.
///
/// # Errors
///
/// It wasn't written.
fn stick_id(
    m: &mut dyn Media,
    at: &Path,
    mut v: Value,
    have: Option<String>,
) -> Result<String, String> {
    // autorewritten
    if let Some(id) = have {
        return Ok(id);
    }
    let id = m.new_uuid()?;
    v.put("stick_id", id.as_str());
    put_stick_json(m, at, &v)
        .map_err(|e| format!("{STICK_JSON}'s stick_id couldn't be written: {e}"))?;
    Ok(id)
}

/// `stick.json` at AT made V, so that a power cut leaves the old one or the
/// new one, never half of one: `stick.json.new` written and fsynced (one a
/// cut-off write left goes first), renamed over it, the renamed file and
/// the folder fsynced.  M is told before each step.
///
/// # Errors
///
/// A step failed; `stick.json.new` is removed again, if it can be.
pub(super) fn put_stick_json(m: &mut dyn Media, at: &Path, v: &Value) -> std::io::Result<()> {
    // autorewritten
    let new = at.join(STICK_NEW);
    gone(&new)?;
    let mut replace = || {
        m.stick_json_step(StickJsonStep::New)?;
        put(&new, v.pretty().as_bytes())?;
        m.stick_json_step(StickJsonStep::Rename)?;
        moved(&new, &at.join(STICK_JSON))?;
        m.stick_json_step(StickJsonStep::SyncDir)?;
        sync_dir(&at.join(super::DIR))
    };
    replace().inspect_err(|_| {
        // No room, say: nothing of it is left behind.  An error of this
        // removal isn't told; the write's own is.
        let _ = gone(&new);
    })
}

/// Why the system.json now in the machine's folder D refuses (3) this write
/// of DOC: it names another machine (`stick_other_machine`), or it is a later
/// backup of the same repository (`stick_newer`), its `.sha256` matching or
/// not.  One that can't be read, or isn't JSON, refuses nothing.
///
/// A run seldom meets the second: its step 8 takes the `sequence` of a
/// copy whose `.sha256` matches, so what it writes is later still, and
/// goes over that copy (`cmd::after_pass` notes it).  The refusal says so:
/// any run does it, a timer's too.
fn other_machine(d: &Path, folder: &str, doc: &Value) -> Result<(), Stop> {
    // autorewritten
    let Some(there) = fs::read_to_string(d.join(SYSTEM))
        .ok()
        .and_then(|text| bko_holt::json::parse(&text).ok())
    else {
        return Ok(());
    };
    if let Some(id) = there.str_at(&["machine", "install_id"])
        && !id.eq_ignore_ascii_case(folder)
    {
        return Err(refused(
            "stick_other_machine",
            format!(
                "the stick's folder {MACHINES}/{folder}/ holds the system.json of another machine (install ID {id}): it was copied or edited by hand; nothing was written (remove that folder from the stick to write this machine's)"
            ),
        ));
    }
    let repository = ["backup", "repository_id"];
    let same = there
        .str_at(&repository)
        .is_some_and(|id| doc.str_at(&repository) == Some(id));
    match (there.get_u64("sequence"), doc.get_u64("sequence")) {
        // DECISION(later-backup-on-stick): `bko-backup stick` refuses to replace a later copy on
        // the stick; a run writes over it, and says so. Alternative: a run refuses too (open
        // question 23). User, 2026-12-22.
        (Some(a), Some(b)) if same && a > b => Err(refused(
            "stick_newer",
            format!(
                "the stick holds this machine's backup {a} of the same repository, later than this one ({b}): another copy of this machine wrote it, or it is a backup that is no longer checked; nothing was written.  To keep it, unplug the stick: the next `bko-backup run` with it plugged in, a timer's too, makes a later backup and writes it over this copy, when the copy matches its .sha256; when it doesn't, remove {MACHINES}/{folder}/{SYSTEM} from the stick to have this machine's written"
            ),
        )),
        _ => Ok(()),
    }
}

/// Carries out STEPS for the machine's folder D: NEW the bytes for
/// `system.json.new`.  It stops at the first that fails.
fn steps(d: &Path, steps: &[WriteStep], new: &[u8]) -> std::io::Result<()> {
    // autorewritten
    let [system, sum, prev, prev_sum, system_new] =
        [SYSTEM, SUM, PREV, PREV_SUM, NEW].map(|name| d.join(name));
    let mut folder_removed = false;
    for step in steps {
        match step {
            WriteStep::RemovePrev => {
                gone(&prev)?;
                gone(&prev_sum)?;
            }
            WriteStep::RemoveOld => {
                for p in [&system, &sum, &prev, &prev_sum, &system_new] {
                    gone(p)?;
                }
            }
            WriteStep::RemoveFolder => {
                // Only an empty folder goes: its restore-logs/ keep it.
                folder_removed = d.is_dir() && fs::remove_dir(d).is_ok();
            }
            WriteStep::WriteNew => {
                fs::create_dir_all(d)?;
                put(&system_new, new)?;
            }
            WriteStep::PrevAside => {
                if system.exists() {
                    moved(&system, &prev)?;
                    if sum.exists() {
                        moved(&sum, &prev_sum)?;
                    } else {
                        // The sum goes with its file: an older one's never stays.
                        gone(&prev_sum)?;
                    }
                }
            }
            WriteStep::NewInPlace => moved(&system_new, &system)?,
            WriteStep::WriteSum => {
                let hex = bko_holt::bytes::sha256_hex(new);
                put(&sum, format!("{hex}  {SYSTEM}\n").as_bytes())?;
            }
            WriteStep::SyncDir => {
                if folder_removed {
                    sync_dir(d.parent().unwrap_or(d))?;
                } else if d.is_dir() {
                    sync_dir(d)?;
                }
            }
        }
    }
    Ok(())
}

/// The answer's warnings, as bko-holt and good.rs give them: codes and
/// words.  The room's come first, then those about the file W writes (DOC,
/// or its body without the layout).
fn warnings(s: &Stick, w: &StickWrite, doc: &Value) -> Vec<(&'static str, String)> {
    // autorewritten
    use std::borrow::Cow;
    let (room, written) = match w {
        StickWrite::Whole { warnings, .. } => (warnings, Some(Cow::Borrowed(doc))),
        StickWrite::WithoutLayout { body, warnings, .. } => {
            (warnings, bko_holt::json::parse(body).ok().map(Cow::Owned))
        }
        StickWrite::RemoveOld { .. } => return Vec::new(),
    };
    let mut out: Vec<_> = room.iter().map(|x| (x.code, x.text.clone())).collect();
    if let Some(v) = written {
        let schema = bko_holt::stick::schema_warnings(&s.marker, &v);
        out.extend(schema.into_iter().map(|x| (x.code, x.text)));
        out.extend(super::good::warnings(&s.marker_doc, &v));
    }
    out
}

/// Whether B, a system.json on the stick, is DOC without its layout, as
/// `stick_write` makes it (`without_layout` with B's own
/// `layout_left_out`, printed as bko-holt prints `body`).
pub(super) fn body_of(b: &[u8], doc: &Value) -> bool {
    // autorewritten
    let left_out = || {
        let v = bko_holt::json::parse(std::str::from_utf8(b).ok()?).ok()?;
        let why = v.get(bko_holt::stick::LAYOUT_LEFT_OUT_KEY)?;
        Some((why.get_str("code")?.to_string(), why.get_u64("bytes")?))
    };
    left_out().is_some_and(|(code, bytes)| {
        let body = bko_holt::stick::without_layout(doc, &code, bytes).pretty();
        body.as_bytes() == b
    })
}

/// The bytes of the system.json in the machine's folder D, when W needn't be
/// written: its `.sha256` matches, and it is W's very file or, when the
/// whole one doesn't fit now (FITS), W's without its layout.  `body_of`
/// knows any such body, the one this write would make too.
fn already_there(d: &Path, w: &ToWrite<'_>, fits: &StickWrite) -> Option<Vec<u8>> {
    let b = fs::read(d.join(SYSTEM)).ok()?;
    let sum = fs::read(d.join(SUM)).ok()?;
    let whole_fits = matches!(fits, StickWrite::Whole { .. });
    let same = b == w.text.as_bytes() || (!whole_fits && body_of(&b, w.doc));
    (same && bko_holt::stick::checksum_ok(&sum, &b) == Ok(true)).then_some(b)
}

/// Writes W to the partition mounted at AT of stick S, as the module
/// says; the outcome, and what `check` should then find.
///
/// # Errors
///
/// Refused (3): the partition isn't S's, another machine's folder, or a
/// later backup there.  Failed (1): stopped before writing; a read or
/// write failed.
pub fn write(
    m: &mut dyn Media,
    at: &Path,
    s: &Stick,
    w: &ToWrite<'_>,
    stop: Option<&AtomicBool>,
) -> Result<(Outcome, Expect), Stop> {
    // autorewritten
    let words = s.words();
    let write_failed =
        |why: &dyn std::fmt::Display| failed("stick_write_failed", format!("{words}: {why}"));
    let dir = at.join(MACHINES).join(w.folder);

    // The stick's own document first: nothing is written to another's.
    let (stick_doc, have) = stick_json(at, s)?;
    other_machine(&dir, w.folder, w.doc)?;

    // A write cut off leaves system.json.new (or stick.json.new): "Room"
    // is measured without them.
    for leftover in [dir.join(NEW), at.join(STICK_NEW)] {
        gone(&leftover).map_err(|e| write_failed(&e))?;
    }
    let (Some(free), Some(cluster)) = (m.free(at), super::cluster(m.sys(), &s.config_dev)) else {
        return Err(write_failed(
            &"the config partition's free space or cluster size can't be read",
        ));
    };
    let fits = bko_holt::stick::stick_write(
        &s.marker,
        w.doc,
        w.text.len() as u64,
        &room(at, w.folder, free, cluster),
    );
    // Up to date, whatever FITS would remove: nothing is removed to write
    // the same backup again.
    let there = already_there(&dir, w, &fits);

    // The last moment to stop: once the steps begin they run to their end.
    if stop.is_some_and(|f| f.load(Ordering::SeqCst)) {
        return Err(Stop::new(
            Exit::Failed,
            "interrupted",
            format!("{words}: stopped before the stick was written: nothing was written"),
        ));
    }
    let stick_id = stick_id(m, at, stick_doc, have).map_err(|e| write_failed(&e))?;

    let (answer, expect, said) = if let Some(b) = there {
        (Answer::UpToDate, Expect::File(b), None)
    } else {
        let (answer, new, text) = match &fits {
            StickWrite::Whole { text, .. } => (Answer::Whole, Some(w.text), text),
            StickWrite::WithoutLayout { body, text, .. } => {
                (Answer::WithoutLayout, Some(body.as_str()), text)
            }
            StickWrite::RemoveOld { text, .. } => (Answer::RemoveOld, None, text),
        };
        // None: RemoveOld's steps write no file, so no bytes are used.
        let bytes = new.unwrap_or_default().as_bytes();
        steps(&dir, bko_holt::stick::write_steps(&fits), bytes).map_err(|e| write_failed(&e))?;
        let expect = new.map_or(Expect::Gone, |text| Expect::File(text.into()));
        // TEXT is empty when nothing had to give way.
        let said = Some(text.clone()).filter(|t| !t.is_empty());
        (answer, expect, said)
    };
    let (codes, texts): (Vec<_>, Vec<_>) = warnings(s, &fits, w.doc)
        .into_iter()
        .map(|(code, text)| (code.to_string(), text))
        .unzip();
    let outcome = Outcome {
        stick: words,
        stick_id,
        answer,
        sequence: w.doc.get_u64("sequence"),
        lines: said.into_iter().chain(texts).collect(),
        warnings: codes,
    };
    Ok((outcome, expect))
}

/// What the partition mounted (read-only) at AT holds for FOLDER is what
/// was written: EXPECT's bytes and a `.sha256` that matches them, or no
/// system.json; and `stick.json`'s `stick_id` is ID.
///
/// # Errors
///
/// What differs, in words.
pub fn check(at: &Path, folder: &str, expect: &Expect, id: &str) -> Result<(), String> {
    // autorewritten
    let stick =
        fs::read_to_string(at.join(STICK_JSON)).map_err(|e| format!("{STICK_JSON}: {e}"))?;
    let got = bko_holt::json::parse(&stick)
        .ok()
        .and_then(|v| v.get_str("stick_id").map(str::to_ascii_lowercase));
    if got.as_deref() != Some(id) {
        return Err(format!("{STICK_JSON}'s stick_id isn't {id}"));
    }
    let d = at.join(MACHINES).join(folder);
    let written = match expect {
        Expect::File(b) => b,
        Expect::Gone if d.join(SYSTEM).exists() => {
            return Err(format!("{MACHINES}/{folder}/{SYSTEM} is still there"));
        }
        Expect::Gone => return Ok(()),
    };
    let read = |name: &str| fs::read(d.join(name)).map_err(|e| format!("{name}: {e}"));
    let body = read(SYSTEM)?;
    if body != *written {
        return Err(format!(
            "{MACHINES}/{folder}/{SYSTEM} isn't what was written"
        ));
    }
    match bko_holt::stick::checksum_ok(&read(SUM)?, &body) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("{SUM} doesn't match {SYSTEM}")),
        Err(e) => Err(format!("{SUM} {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stick::fixture::{self, Fixture};
    use bko_holt::json::parse;

    #[test]
    fn report_names() {
        assert!(is_report("bko-report-20261221-101500.txt"));
        assert!(is_report("bko-report-20261221-101500-UNREDACTED.txt"));
        for no in [
            "bko-report-2026122-101500.txt",
            "bko-report-20261221_101500.txt",
            "bko-report-20261221-101500.log",
            "report-20261221-101500.txt",
            "bko-report-20261221-1015000.txt",
            "bko-report-20261221-101500",
            "bko-report-2026.txt",
            "bko-report-",
            // The stamp's end inside a letter.
            "bko-report-компьютер.txt",
            "bko-report-20261221-10150é.txt",
        ] {
            assert!(!is_report(no), "{no}");
        }
    }

    fn dir_with(files: &[(&str, &str)]) -> bko_holt::testutil::TempDir {
        let t = bko_holt::testutil::TempDir::new("bko-backup-room");
        for (p, b) in files {
            let p = t.path().join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b).unwrap();
        }
        t
    }

    #[test]
    fn room_is_measured() {
        let id = fixture::LOVELACE;
        let t = dir_with(&[
            (&format!("{MACHINES}/{id}/system.json"), "12345"),
            (&format!("{MACHINES}/{id}/system.prev.json"), "123"),
            (
                &format!("{MACHINES}/{id}/restore-logs/20261201T000000Z.log.gz"),
                "1234567",
            ),
            (&format!("{REPORTS}/bko-report-20261221-101500.txt"), "12"),
            (
                &format!("{REPORTS}/bko-report-20261221-101500-UNREDACTED.txt"),
                "1234",
            ),
            (&format!("{REPORTS}/notes.txt"), "123456789"),
            (&format!("{REPORTS}/bko-report-компьютер.txt"), "123"),
            (STICK_JSON, "{}"),
        ]);
        let r = room(t.path(), id, 1000, 2048);
        assert_eq!(
            r,
            Room {
                free: 1000,
                cluster: 2048,
                folder: true,
                current: Some(5),
                prev: Some(3),
                prev_sum: false,
                logs: Some(vec![7]),
                others: false,
                reports: {
                    let mut v = r.reports.clone();
                    v.sort_unstable();
                    assert_eq!(v, [2, 4]);
                    r.reports.clone()
                },
            }
        );
        fs::create_dir_all(t.path().join(MACHINES).join(fixture::BABBAGE)).unwrap();
        // The folder named in another case is this machine's own.
        fs::create_dir_all(t.path().join(MACHINES).join(id.to_uppercase())).unwrap();
        let r2 = room(t.path(), id, 1000, 2048);
        assert!(r2.others);
        let r3 = room(t.path(), fixture::BABBAGE, 1, 1);
        assert!(r3.folder && r3.current.is_none() && r3.logs.is_none() && r3.others);
    }

    /// A machine's folder after the fixture's write of BODY with sequence
    /// SEQ, and the outcome.
    fn write_one(fx: &mut Fixture, text: &str) -> Result<Outcome, Stop> {
        let doc = parse(text).unwrap();
        let s = fx.the_stick();
        let w = ToWrite {
            text,
            doc: &doc,
            folder: fixture::LOVELACE,
        };
        crate::stick::update(fx, &s, &w, None)
    }

    #[test]
    fn first_write_then_up_to_date_then_prev() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let one = fixture::system(1, "");
        let o = write_one(&mut fx, &one).unwrap();
        assert_eq!(o.answer, Answer::Whole);
        assert_eq!(o.sequence, Some(1));
        assert_eq!(o.stick_id, fixture::NEW_ID);
        let f = fx.files("sdc");
        let d = format!("{MACHINES}/{}", fixture::LOVELACE);
        assert_eq!(f.get(&format!("{d}/system.json")).unwrap(), one.as_bytes());
        assert_eq!(
            bko_holt::stick::checksum_ok(
                f.get(&format!("{d}/system.json.sha256")).unwrap(),
                one.as_bytes()
            ),
            Ok(true)
        );
        assert!(!f.contains_key(&format!("{d}/system.prev.json")));
        let sj = parse(std::str::from_utf8(f.get(STICK_JSON).unwrap()).unwrap()).unwrap();
        assert_eq!(sj.get_str("stick_id"), Some(fixture::NEW_ID));
        assert_eq!(sj.get_str("image_id"), Some(fixture::IMAGE_ID));
        // settings.json and README.txt as shipped.
        assert_eq!(
            f.get("backotter/settings.json").unwrap(),
            bko_holt::stick::sample::SETTINGS_SHIPPED.as_bytes()
        );
        assert!(f.contains_key("README.txt"));
        // Mounted rw then ro, each unmounted.
        assert_eq!(fx.mounts(), ["/dev/sdc3 rw", "/dev/sdc3 ro"]);
        assert_eq!(fx.mounted(), None);

        // The same again: nothing written, and the id kept.
        let o = write_one(&mut fx, &one).unwrap();
        assert_eq!(o.answer, Answer::UpToDate);
        assert_eq!(o.stick_id, fixture::NEW_ID);
        assert_eq!(fx.uuids_made(), 1);

        // The next: the old one becomes system.prev.json with its sum.
        let two = fixture::system(2, "");
        let o = write_one(&mut fx, &two).unwrap();
        assert_eq!(o.answer, Answer::Whole);
        let f = fx.files("sdc");
        assert_eq!(f.get(&format!("{d}/system.json")).unwrap(), two.as_bytes());
        assert_eq!(
            f.get(&format!("{d}/system.prev.json")).unwrap(),
            one.as_bytes()
        );
        assert_eq!(
            bko_holt::stick::checksum_ok(
                f.get(&format!("{d}/system.prev.json.sha256")).unwrap(),
                one.as_bytes()
            ),
            Ok(true)
        );
        assert!(!f.contains_key(&format!("{d}/system.json.new")));
    }

    #[test]
    fn a_leftover_new_is_removed_and_logs_kept() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let d = format!("{MACHINES}/{}", fixture::LOVELACE);
        fx.put("sdc", &format!("{d}/system.json.new"), b"half a file");
        fx.put(
            "sdc",
            &format!("{d}/restore-logs/20261201T000000Z.log.gz"),
            b"log",
        );
        fx.put(
            "sdc",
            &format!("{MACHINES}/{}/system.json", fixture::BABBAGE),
            b"theirs",
        );
        fx.put(
            "sdc",
            &format!("{REPORTS}/bko-report-20261221-101500.txt"),
            b"report",
        );
        let one = fixture::system(1, "");
        write_one(&mut fx, &one).unwrap();
        let f = fx.files("sdc");
        assert!(!f.contains_key(&format!("{d}/system.json.new")));
        assert_eq!(
            f.get(&format!("{d}/restore-logs/20261201T000000Z.log.gz"))
                .unwrap(),
            b"log"
        );
        assert_eq!(
            f.get(&format!("{MACHINES}/{}/system.json", fixture::BABBAGE))
                .unwrap(),
            b"theirs"
        );
        assert_eq!(
            f.get(&format!("{REPORTS}/bko-report-20261221-101500.txt"))
                .unwrap(),
            b"report"
        );
    }

    #[test]
    fn another_machines_or_a_later_copy_refused() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let d = format!("{MACHINES}/{}", fixture::LOVELACE);
        let theirs = fixture::system(5, "").replace(fixture::LOVELACE, fixture::BABBAGE);
        fx.put("sdc", &format!("{d}/system.json"), theirs.as_bytes());
        let e = write_one(&mut fx, &fixture::system(6, "")).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "stick_other_machine"));
        assert_eq!(
            fx.files("sdc").get(&format!("{d}/system.json")).unwrap(),
            theirs.as_bytes()
        );
        assert_eq!(fx.uuids_made(), 0, "nothing written, stick.json neither");
        assert_eq!(fx.mounted(), None);

        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        write_one(&mut fx, &fixture::system(9, "")).unwrap();
        let e = write_one(&mut fx, &fixture::system(8, "")).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "stick_newer"));
        // Another repository's (the machine set up again): written.
        let other = fixture::system(3, "").replace("\"a3f9\"", "\"b7c1\"");
        assert_eq!(write_one(&mut fx, &other).unwrap().answer, Answer::Whole);
    }

    #[test]
    fn a_later_copy_is_refused_and_left_as_it_was() {
        // Backup 9 is no longer checked, or another copy of the machine
        // wrote it: 8 isn't written over it, and nothing changes.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let d = format!("{MACHINES}/{}", fixture::LOVELACE);
        write_one(&mut fx, &fixture::system(8, "")).unwrap();
        write_one(&mut fx, &fixture::system(9, "")).unwrap();
        fx.put("sdc", &format!("{d}/system.json.new"), b"cut off");
        let before = fx.files("sdc");
        let e = write_one(&mut fx, &fixture::system(8, "")).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "stick_newer"));
        for words in [
            "backup 9",
            "this one (8)",
            "no longer checked",
            "nothing was written",
            "`bko-backup run`",
            &format!("remove {d}/system.json from the stick"),
        ] {
            assert!(e.text.contains(words), "{words}: {}", e.text);
        }
        assert_eq!(fx.files("sdc"), before);
        assert_eq!(fx.mounted(), None);
        // Its .sha256 missing or wrong (a run's step 8 skips it): refused
        // too, the copy left for the person to look at.
        fx.put("sdc", &format!("{d}/system.json.sha256"), b"");
        let before = fx.files("sdc");
        let e = write_one(&mut fx, &fixture::system(8, "")).unwrap_err();
        assert_eq!(e.code, "stick_newer");
        assert_eq!(fx.files("sdc"), before);
        // The same sequence isn't later; a later backup goes on the stick.
        assert_eq!(
            write_one(&mut fx, &fixture::system(9, "")).unwrap().answer,
            Answer::Whole
        );
        assert_eq!(
            write_one(&mut fx, &fixture::system(10, "")).unwrap().answer,
            Answer::Whole
        );
    }

    #[test]
    fn up_to_date_whatever_the_room_answer_removes() {
        // Whole first; then the room shrinks (others' copies, restore logs):
        // the answer would now be without the layout, or remove the old
        // copies first.  The stick holds this very file: left as it is.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let d = format!("{MACHINES}/{}", fixture::LOVELACE);
        let big = fixture::system(1, &fixture::layout_of(200_000));
        assert_eq!(write_one(&mut fx, &big).unwrap().answer, Answer::Whole);
        let before = fx.files("sdc");
        for free in [120_000, 0] {
            fx.free = free;
            let o = write_one(&mut fx, &big).unwrap();
            assert_eq!(o.answer, Answer::UpToDate, "free {free}");
            assert_eq!(fx.files("sdc"), before, "free {free}");
        }
        // Written without its layout; then no room even for that: the
        // body there is this backup's, so it stays (not removed).
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.free = 120_000;
        assert_eq!(
            write_one(&mut fx, &big).unwrap().answer,
            Answer::WithoutLayout
        );
        let before = fx.files("sdc");
        fx.free = 0;
        assert_eq!(write_one(&mut fx, &big).unwrap().answer, Answer::UpToDate);
        assert_eq!(fx.files("sdc"), before);
        assert!(before.contains_key(&format!("{d}/system.json")));
        // Room for the whole one again: written whole over the body.
        fx.free = 200 << 20;
        assert_eq!(write_one(&mut fx, &big).unwrap().answer, Answer::Whole);
        assert_eq!(fx.files("sdc")[&format!("{d}/system.json")], big.as_bytes());
    }

    #[test]
    fn another_sticks_partition_is_never_written() {
        // Mounted, the partition holds another stick's stick.json (taken
        // its place after the last look): nothing written.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let s = fx.the_stick();
        fx.set_stick_id("sdc", Some(fixture::STICK_B));
        let one = fixture::system(1, "");
        let doc = parse(&one).unwrap();
        let w = ToWrite {
            text: &one,
            doc: &doc,
            folder: fixture::LOVELACE,
        };
        let at = fx.mount("/dev/sdc3", true).unwrap();
        let e = write(&mut fx, &at, &s, &w, None).unwrap_err();
        fx.unmount().unwrap();
        assert_eq!((e.exit, e.code), (Exit::Refused, "stick_changed"));
        assert!(
            !fx.files("sdc")
                .contains_key(&format!("{MACHINES}/{}/system.json", fixture::LOVELACE))
        );
        // Another image's too.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let s = fx.the_stick();
        fx.bad_fat("sdc", fixture::BadFat::OtherImage);
        let at = fx.mount("/dev/sdc3", true).unwrap();
        let e = write(&mut fx, &at, &s, &w, None).unwrap_err();
        fx.unmount().unwrap();
        assert_eq!(e.code, "stick_changed");
        assert_eq!(fx.uuids_made(), 0);
        // Through update: looked for again first, nothing mounted.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let s = fx.the_stick();
        fx.set_serial("sdc", "ZZ9999");
        let e = crate::stick::update(&mut fx, &s, &w, None).unwrap_err();
        assert_eq!(e.code, "stick_changed");
        assert!(fx.mounts().is_empty());
    }

    #[test]
    fn a_leftover_stick_json_new_is_removed() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.put("sdc", STICK_NEW, b"{\"format\": \"backotter-st");
        write_one(&mut fx, &fixture::system(1, "")).unwrap();
        assert!(!fx.files("sdc").contains_key(STICK_NEW));
    }

    #[test]
    fn stopped_before_writing_writes_nothing() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let one = fixture::system(1, "");
        let doc = parse(&one).unwrap();
        let s = fx.the_stick();
        let w = ToWrite {
            text: &one,
            doc: &doc,
            folder: fixture::LOVELACE,
        };
        let stop = AtomicBool::new(true);
        let e = crate::stick::update(&mut fx, &s, &w, Some(&stop)).unwrap_err();
        assert_eq!(e.code, "interrupted");
        assert!(
            !fx.files("sdc")
                .contains_key(&format!("{MACHINES}/{}/system.json", fixture::LOVELACE))
        );
        assert_eq!(fx.uuids_made(), 0);
        assert_eq!(fx.mounted(), None);
    }

    #[test]
    fn room_answers_without_layout_and_remove_old() {
        // A layout too big for the room left: written without it.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let big = fixture::system(1, &fixture::layout_of(200_000));
        fx.free = 120_000;
        let o = write_one(&mut fx, &big).unwrap();
        assert_eq!(o.answer, Answer::WithoutLayout);
        assert!(!o.lines.is_empty());
        let f = fx.files("sdc");
        let d = format!("{MACHINES}/{}", fixture::LOVELACE);
        let body = parse(std::str::from_utf8(f.get(&format!("{d}/system.json")).unwrap()).unwrap())
            .unwrap();
        assert!(body.get("layout").is_none());
        assert_eq!(
            body.str_at(&["layout_left_out", "code"]),
            Some("stick_full")
        );
        assert_eq!(
            bko_holt::stick::checksum_ok(
                f.get(&format!("{d}/system.json.sha256")).unwrap(),
                f.get(&format!("{d}/system.json")).unwrap()
            ),
            Ok(true)
        );
        // No room even for that: the older copies go, nothing written.
        fx.free = 0;
        let o = write_one(&mut fx, &fixture::system(2, &fixture::layout_of(200_000))).unwrap();
        assert_eq!(o.answer, Answer::RemoveOld);
        let f = fx.files("sdc");
        assert!(!f.contains_key(&format!("{d}/system.json")));
        assert!(!f.contains_key(&format!("{d}/system.json.sha256")));
    }

    #[test]
    fn warnings_are_said_and_it_still_writes() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let one = fixture::system(
            1,
            ", \"requirements\": {\"zfs_features\": [\"raidz_expansion\"]}",
        )
        .replace("\"os\": {", "\"os\": {\"kernel\": \"7.9.0-1-amd64\", ");
        let o = write_one(&mut fx, &one).unwrap();
        assert_eq!(o.answer, Answer::Whole);
        assert!(
            o.warnings.contains(&"zfs_features_unknown".to_string()),
            "{:?}",
            o.warnings
        );
        assert!(
            o.warnings.contains(&"kernel_newer".to_string()),
            "{:?}",
            o.warnings
        );
        assert_eq!(o.lines.len(), o.warnings.len());
    }

    #[test]
    fn steps_in_isolation() {
        use WriteStep::{
            NewInPlace, PrevAside, RemoveFolder, RemoveOld, RemovePrev, SyncDir, WriteNew, WriteSum,
        };
        let t = dir_with(&[
            ("m/system.json", "old"),
            ("m/system.json.sha256", "oldsum"),
            ("m/system.prev.json", "older"),
            ("m/system.prev.json.sha256", "oldersum"),
        ]);
        let d = t.path().join("m");
        steps(
            &d,
            &[WriteNew, PrevAside, NewInPlace, WriteSum, SyncDir],
            b"new",
        )
        .unwrap();
        assert_eq!(fs::read(d.join(SYSTEM)).unwrap(), b"new");
        assert_eq!(fs::read(d.join(PREV)).unwrap(), b"old");
        assert_eq!(fs::read(d.join(PREV_SUM)).unwrap(), b"oldsum");
        // An old system.json with no .sha256: the older prev's sum goes.
        fs::remove_file(d.join(SUM)).unwrap();
        fs::write(d.join(PREV_SUM), "stale").unwrap();
        steps(&d, &[WriteNew, PrevAside, NewInPlace], b"newer").unwrap();
        assert_eq!(fs::read(d.join(PREV)).unwrap(), b"new");
        assert!(!d.join(PREV_SUM).exists());
        steps(&d, &[RemovePrev, SyncDir], b"").unwrap();
        assert!(!d.join(PREV).exists() && d.join(SYSTEM).exists());
        // Remove the folder: only when nothing else is in it.
        fs::create_dir_all(d.join(LOGS)).unwrap();
        steps(&d, &[RemoveOld, RemoveFolder, SyncDir], b"").unwrap();
        assert!(d.is_dir() && !d.join(SYSTEM).exists());
        fs::remove_dir(d.join(LOGS)).unwrap();
        steps(&d, &[RemoveOld, RemoveFolder, SyncDir], b"").unwrap();
        assert!(!d.exists());
    }

    #[test]
    fn check_reads_back() {
        let id = fixture::NEW_ID;
        let body = "{}";
        let sum = bko_holt::stick::sample::sum(body);
        let t = dir_with(&[
            (
                STICK_JSON,
                &format!("{{\"format\": \"backotter-stick\", \"stick_id\": \"{id}\"}}"),
            ),
            ("backotter/machines/m/system.json", body),
            ("backotter/machines/m/system.json.sha256", &sum),
        ]);
        check(t.path(), "m", &Expect::File(body.into()), id).unwrap();
        assert!(check(t.path(), "m", &Expect::File(b"[]".to_vec()), id).is_err());
        assert!(check(t.path(), "m", &Expect::Gone, id).is_err());
        assert!(check(t.path(), "m", &Expect::File(body.into()), fixture::STICK_B).is_err());
        fs::write(
            t.path().join("backotter/machines/m/system.json.sha256"),
            "0".repeat(64) + "  system.json\n",
        )
        .unwrap();
        assert!(check(t.path(), "m", &Expect::File(body.into()), id).is_err());
        check(t.path(), "n", &Expect::Gone, id).unwrap();
    }
}
