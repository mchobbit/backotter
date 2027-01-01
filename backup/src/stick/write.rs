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
//!   docs/design/bko-backup.md).  One that is there and can't be read may be
//!   either, so it stops the write.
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
pub(super) fn put(p: &Path, b: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(p)?;
    f.write_all(b)?;
    f.sync_all()
}

/// The folder P fsynced: the names made, renamed and removed in it.
pub(super) fn sync_dir(p: &Path) -> std::io::Result<()> {
    fs::File::open(p)?.sync_all()
}

/// The file P removed, if it is there.
pub(super) fn gone(p: &Path) -> std::io::Result<()> {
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
/// not.  One that isn't text or JSON refuses nothing, nor does one that isn't
/// there.  Any other error reading it stops the write (`stick_write_failed`,
/// 1): it may be either of the two.
///
/// A run seldom meets the second: its step 8 takes the `sequence` of a
/// copy whose `.sha256` matches, so what it writes is later still, and
/// goes over that copy (`cmd::after_pass` notes it).  The refusal says so:
/// any run does it, a timer's too.
fn other_machine(d: &Path, folder: &str, doc: &Value) -> Result<(), Stop> {
    // autorewritten
    // (Not `read_to_string`, whose error for what isn't UTF-8 is no read
    // error.)
    let bytes = match fs::read(d.join(SYSTEM)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(failed(
                "stick_write_failed",
                format!(
                    "the stick's {MACHINES}/{folder}/{SYSTEM} can't be read ({e}), so it may be another machine's or a later backup; nothing was written.  If it stays unreadable, remove it from the stick to have this machine's written"
                ),
            ));
        }
    };
    let text = std::str::from_utf8(&bytes).ok();
    let Some(there) = text.and_then(|text| bko_holt::json::parse(text).ok()) else {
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
/// later backup there.  Failed (1): stopped before writing; a read (of the
/// machine's system.json there too) or write failed.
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
    use crate::stick::fixture::{self, BABBAGE, Fixture, IMAGE_ID, LOVELACE, NEW_ID, STICK_B};
    use bko_holt::json::parse;
    use bko_holt::stick::sample;
    use bko_holt::sys::Sys;
    use bko_holt::testutil::TempDir;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::PathBuf;

    // ---- What the tests share

    /// A folder of the test's own holding FILES (path, bytes); a path that
    /// ends in `/` is an empty folder.
    fn dir_with(files: &[(&str, &str)]) -> TempDir {
        // autorewritten
        let t = TempDir::new("bko-backup-write");
        for (path, body) in files {
            let p = t.path().join(path);
            if path.ends_with('/') {
                fs::create_dir_all(p).unwrap();
            } else {
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, body).unwrap();
            }
        }
        t
    }

    /// What the folder P holds, sorted: `NAME=TEXT` for a file, `NAME/` for
    /// a folder.
    fn holds(p: &Path) -> Vec<String> {
        // autorewritten
        let mut v: Vec<String> = fs::read_dir(p)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                let name = e.file_name().into_string().unwrap();
                if e.path().is_dir() {
                    format!("{name}/")
                } else {
                    format!("{name}={}", fs::read_to_string(e.path()).unwrap())
                }
            })
            .collect();
        v.sort();
        v
    }

    /// P made a link to /dev/null, which takes a write and refuses an fsync
    /// (root's too): what fsyncs P fails, and nothing else does.  A file or
    /// folder there goes aside, to P's name ending in `.aside`.
    fn refuse_fsync(p: &Path) {
        let _ = fs::rename(p, p.with_extension("aside"));
        symlink("/dev/null", p).unwrap();
    }

    /// What F gives while the folder P can't be opened, and so not fsynced
    /// (its files can still be made, renamed and removed).  None as root,
    /// whom a mode doesn't stop: said, since the test then proves less.
    fn while_unopenable<T>(p: &Path, f: impl FnOnce() -> T) -> Option<T> {
        // autorewritten
        set_mode(p, 0o300).unwrap();
        let stopped = fs::File::open(p).is_err();
        let got = f();
        // F may have removed it.
        let _ = set_mode(p, 0o755);
        if !stopped {
            eprintln!("skipped: {} opens whatever its mode (root)", p.display());
        }
        stopped.then_some(got)
    }

    fn set_mode(p: &Path, mode: u32) -> std::io::Result<()> {
        fs::set_permissions(p, fs::Permissions::from_mode(mode))
    }

    /// lovelace's folder on the config partition, and a file in it.
    fn home() -> String {
        format!("{MACHINES}/{LOVELACE}")
    }
    fn ours(name: &str) -> String {
        format!("{MACHINES}/{LOVELACE}/{name}")
    }

    fn usb() -> Fixture {
        Fixture::with_stick("sdc", fixture::StickKind::Usb)
    }

    /// A USB stick whose folder for lovelace holds TEXT and its sum.
    fn usb_holding(text: &str) -> Fixture {
        let mut fx = usb();
        fx.put("sdc", &ours(SYSTEM), text.as_bytes());
        fx.put("sdc", &ours(SUM), sample::sum(text).as_bytes());
        fx
    }

    /// `update` with lovelace's system.json TEXT.
    fn update(fx: &mut Fixture, text: &str) -> Result<Outcome, Stop> {
        let doc = parse(text).unwrap();
        let s = fx.the_stick();
        let w = ToWrite {
            text,
            doc: &doc,
            folder: LOVELACE,
        };
        crate::stick::update(fx, &s, &w, None)
    }

    /// `write` alone, with lovelace's system.json TEXT, to the stick S whose
    /// partition is mounted at AT.
    fn write_at(
        m: &mut dyn Media,
        at: &Path,
        s: &Stick,
        text: &str,
        stop: Option<&AtomicBool>,
    ) -> Result<(Outcome, Expect), Stop> {
        // autorewritten
        let doc = parse(text).unwrap();
        let w = ToWrite {
            text,
            doc: &doc,
            folder: LOVELACE,
        };
        write(m, at, s, &w, stop)
    }

    /// The machine as `write` alone may use it: its calls written down in
    /// order, and what it can be made to fail.
    struct Watched {
        fx: Fixture,
        calls: RefCell<Vec<String>>,
        free_unknown: bool,
        no_uuid: bool,
        /// `refuse_fsync` of this path, right before this step.
        no_fsync: Option<(StickJsonStep, PathBuf)>,
    }

    impl Watched {
        fn new(fx: Fixture) -> Self {
            Watched {
                fx,
                calls: RefCell::default(),
                free_unknown: false,
                no_uuid: false,
                no_fsync: None,
            }
        }
    }

    impl Media for Watched {
        fn sys(&self) -> &Sys {
            self.fx.sys()
        }
        fn free(&self, at: &Path) -> Option<u64> {
            // Measured once the leftovers of a write cut off are gone.
            let left = [ours(NEW), STICK_NEW.to_string()]
                .iter()
                .filter(|p| at.join(p).exists())
                .count();
            self.calls
                .borrow_mut()
                .push(format!("free, {left} leftovers"));
            if self.free_unknown {
                return None;
            }
            self.fx.free(at)
        }
        fn new_uuid(&mut self) -> Result<String, String> {
            self.calls.borrow_mut().push("new_uuid".into());
            if self.no_uuid {
                return Err("no random source".into());
            }
            self.fx.new_uuid()
        }
        fn stick_json_step(&mut self, step: StickJsonStep) -> std::io::Result<()> {
            self.calls.borrow_mut().push(format!("{step:?}"));
            self.fx.stick_json_step(step)?;
            if let Some((_, p)) = self.no_fsync.take_if(|(at, _)| *at == step) {
                refuse_fsync(&p);
            }
            Ok(())
        }
        fn marker(&mut self, _: &str) -> Result<Option<String>, String> {
            unreachable!("not write's")
        }
        fn mount(&mut self, _: &str, _: bool) -> Result<PathBuf, String> {
            unreachable!("not write's")
        }
        fn unmount(&mut self) -> Result<(), String> {
            unreachable!("not write's")
        }
        fn fsck(&mut self, _: &str, _: bool) -> Result<i32, String> {
            unreachable!("not write's")
        }
        fn mkfs(&mut self, _: &str, _: &str, _: &str) -> Result<(), String> {
            unreachable!("not write's")
        }
        fn confirm(&mut self, _: &str, _: &str) -> bool {
            unreachable!("not write's")
        }
        fn claim(&mut self, _: &str, _: &str) -> Result<(), String> {
            unreachable!("not write's")
        }
    }

    // ---- Measuring the room

    #[test]
    fn report_names() {
        // autorewritten
        for yes in [
            "bko-report-20261221-101500.txt",
            "bko-report-20261221-101500-UNREDACTED.txt",
            "bko-report-00000000-999999.txt",
        ] {
            assert!(is_report(yes), "{yes}");
        }
        for no in [
            "",
            "bko-report-",
            "bko-report-2026.txt",
            "report-20261221-101500.txt",
            "BKO-report-20261221-101500.txt",
            "xbko-report-20261221-101500.txt",
            // The stamp: a digit short, one too many, a wrong separator, one
            // in the wrong place, the characters on each side of the digits.
            "bko-report-2026122-101500.txt",
            "bko-report-20261221-1015000.txt",
            "bko-report-20261221_101500.txt",
            "bko-report-202612210101500.txt",
            "bko-report-2026122-1101500.txt",
            "bko-report-2026-221-101500.txt",
            "bko-report-20261221-10150/.txt",
            "bko-report-:0261221-101500.txt",
            "bko-report-20261221-10150a.txt",
            // The tail.
            "bko-report-20261221-101500",
            "bko-report-20261221-101500.log",
            "bko-report-20261221-101500.TXT",
            "bko-report-20261221-101500.txt.new",
            "bko-report-20261221-101500-UNREDACTED",
            "bko-report-20261221-101500-REDACTED.txt",
            "bko-report-20261221-101500-UNREDACTED.txt~",
            // The stamp's end inside a letter.
            "bko-report-компьютер.txt",
            "bko-report-20261221-10150é.txt",
        ] {
            assert!(!is_report(no), "{no}");
        }
    }

    #[test]
    fn the_room_of_a_stick_never_written() {
        // autorewritten
        let nothing = Room {
            free: 7,
            cluster: 512,
            folder: false,
            current: None,
            prev: None,
            prev_sum: false,
            logs: None,
            others: false,
            reports: vec![],
        };
        // No folder at all, and the image's empty one.
        for files in [&[][..], &[("backotter/machines/", "")]] {
            let t = dir_with(files);
            assert_eq!(room(t.path(), LOVELACE, 7, 512), nothing);
        }
    }

    #[test]
    fn the_room_of_a_full_folder() {
        // autorewritten
        let t = dir_with(&[
            (&ours(SYSTEM), "12345"),
            (&ours(SUM), "123456789012"),
            (&ours(PREV), "123"),
            (&ours("restore-logs/20261201T000000Z.log.gz"), "1234567"),
            (&ours("restore-logs/20261202T000000Z.log.gz"), "1"),
            // A folder is no log.
            (&ours("restore-logs/sub/x.log.gz"), "1234"),
            // Reports by their names only.
            (&format!("{REPORTS}/bko-report-20261221-101500.txt"), "12"),
            (
                &format!("{REPORTS}/bko-report-20261221-101500-UNREDACTED.txt"),
                "1234",
            ),
            (&format!("{REPORTS}/notes.txt"), "123456789"),
            (&format!("{REPORTS}/bko-report-компьютер.txt"), "123"),
            (&format!("{REPORTS}/bko-report-20261222-101500.txt/"), ""),
        ]);
        let mut r = room(t.path(), LOVELACE, 1000, 2048);
        r.logs.as_mut().unwrap().sort_unstable();
        r.reports.sort_unstable();
        let full = Room {
            free: 1000,
            cluster: 2048,
            folder: true,
            current: Some(5),
            prev: Some(3),
            prev_sum: false,
            logs: Some(vec![1, 7]),
            others: false,
            reports: vec![2, 4],
        };
        assert_eq!(r, full);
        fs::write(t.path().join(ours(PREV_SUM)), "").unwrap();
        assert!(room(t.path(), LOVELACE, 1000, 2048).prev_sum);
        // Another machine's room on the same stick.
        let r = room(t.path(), BABBAGE, 1, 1);
        assert_eq!((r.folder, r.current, r.prev), (false, None, None));
        assert_eq!((r.logs, r.others), (None, true));
    }

    #[test]
    fn the_room_counts_files_only() {
        // autorewritten
        // An empty restore-logs/ is there, with nothing in it.
        let t = dir_with(&[
            (&ours("system.json/"), ""),
            (&ours("restore-logs/"), ""),
            ("elsewhere", "1234"),
        ]);
        symlink(t.path().join("elsewhere"), t.path().join(ours(PREV))).unwrap();
        let r = room(t.path(), LOVELACE, 1, 1);
        assert_eq!((r.folder, r.current, r.prev), (true, None, None));
        assert_eq!(r.logs, Some(vec![]));
        // A restore-logs that is a file is no folder of logs.
        let t = dir_with(&[(&ours("restore-logs"), "x")]);
        assert_eq!(room(t.path(), LOVELACE, 1, 1).logs, None);
        // Nor a machine's folder that is a file.
        let t = dir_with(&[(&home(), "x")]);
        assert!(!room(t.path(), LOVELACE, 1, 1).folder);
    }

    #[test]
    fn the_room_knows_other_machines_folders() {
        let t = dir_with(&[(&ours(SYSTEM), "1"), ("backotter/machines/a-file", "1")]);
        let others = || room(t.path(), LOVELACE, 1, 1).others;
        assert!(!others(), "a file is no machine's");
        let machines = t.path().join(MACHINES);
        fs::create_dir_all(machines.join(LOVELACE.to_uppercase())).unwrap();
        assert!(!others(), "its own, named in another case");
        fs::create_dir(machines.join(BABBAGE)).unwrap();
        assert!(others());
    }

    // ---- Durable file steps

    #[test]
    fn put_makes_or_replaces_a_file_and_fsyncs_it() {
        // autorewritten
        let t = dir_with(&[("old", "a longer text")]);
        put(&t.path().join("old"), b"short").unwrap();
        put(&t.path().join("new"), b"\0\xff").unwrap();
        assert_eq!(fs::read(t.path().join("old")).unwrap(), b"short");
        assert_eq!(fs::read(t.path().join("new")).unwrap(), b"\0\xff");
        let e = put(&t.path().join("no/new"), b"").unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound, "no folder is made");
        let null = t.path().join("null");
        refuse_fsync(&null);
        put(&null, b"x").unwrap_err();
        // A write that fails is said, not only the fsync after it.
        let full = t.path().join("full");
        symlink("/dev/full", &full).unwrap();
        assert_eq!(put(&full, b"x").unwrap_err().kind(), ErrorKind::StorageFull);
    }

    #[test]
    fn gone_minds_only_what_it_cannot_remove() {
        // autorewritten
        let t = dir_with(&[("file", "x"), ("kept", "y"), ("folder/", "")]);
        gone(&t.path().join("file")).unwrap();
        gone(&t.path().join("file")).unwrap();
        gone(&t.path().join("no/folder")).unwrap();
        gone(&t.path().join("folder")).unwrap_err();
        gone(&t.path().join("kept/file")).unwrap_err();
        assert_eq!(holds(t.path()), ["folder/", "kept=y"]);
        // A link goes, not what it names.
        symlink("kept", t.path().join("link")).unwrap();
        gone(&t.path().join("link")).unwrap();
        assert_eq!(holds(t.path()), ["folder/", "kept=y"]);
    }

    #[test]
    fn moved_renames_and_fsyncs_the_file() {
        // autorewritten
        let t = dir_with(&[("a", "new"), ("b", "old")]);
        let [a, b] = ["a", "b"].map(|n| t.path().join(n));
        moved(&a, &b).unwrap();
        assert_eq!(holds(t.path()), ["b=new"]);
        assert_eq!(moved(&a, &b).unwrap_err().kind(), ErrorKind::NotFound);
        assert_eq!(holds(t.path()), ["b=new"]);
        // The fsync comes after the rename: it fails, the rename is done.
        refuse_fsync(&a);
        moved(&a, &b).unwrap_err();
        assert_eq!(holds(t.path()), ["b="]);
    }

    #[test]
    fn sync_dir_fsyncs() {
        let t = dir_with(&[]);
        sync_dir(t.path()).unwrap();
        assert!(sync_dir(&t.path().join("no")).is_err());
        let null = t.path().join("null");
        refuse_fsync(&null);
        assert!(sync_dir(&null).is_err());
    }

    // ---- stick.json

    #[test]
    fn stick_json_must_be_the_sticks() {
        // autorewritten
        let mut s = usb().the_stick();
        let upper = STICK_B.to_uppercase();
        let doc = |format: &str, image: &str, id: &str| {
            format!(r#"{{"format": "{format}", "image_id": "{image}", "stick_id": {id}, "x": 1}}"#)
        };
        let own = |id: &str| doc("backotter-stick", IMAGE_ID, id);
        let quoted = |id: &str| format!("\"{id}\"");
        // The text, the `stick_id` found before, and whether it is the same
        // stick's.
        for (text, found, same) in [
            (own("null"), None, true),
            (own(&quoted(STICK_B)), Some(STICK_B), true),
            // In another case; and what isn't a UUID is no ID.
            (own(&quoted(&upper)), Some(STICK_B), true),
            (own("\"mine\""), None, true),
            (own("\"mine\""), Some(STICK_B), false),
            // One was found and there is none, the other way, or another's.
            (own("null"), Some(STICK_B), false),
            (own(&quoted(STICK_B)), None, false),
            (own(&quoted(NEW_ID)), Some(STICK_B), false),
            (doc("backotter-stick", BABBAGE, "null"), None, false),
            (
                doc("backotter-stick", &IMAGE_ID.to_uppercase(), "null"),
                None,
                false,
            ),
            (doc("backotter-system", IMAGE_ID, "null"), None, false),
            (r#"{"format": "backotter-stick"}"#.into(), None, false),
            ("{\"format\": \"backotter-st".into(), None, false),
            (String::new(), None, false),
        ] {
            let t = dir_with(&[(STICK_JSON, &text)]);
            s.stick_id = found.map(str::to_string);
            let got = stick_json(t.path(), &s);
            if same {
                let want = (parse(&text).unwrap(), s.stick_id.clone());
                assert_eq!(got.unwrap(), want, "{text}");
            } else {
                let e = got.unwrap_err();
                assert_eq!((e.exit, e.code), (Exit::Refused, "stick_changed"), "{text}");
                assert_eq!(
                    e.text,
                    format!(
                        "{}: the partition mounted holds a backotter/stick.json that isn't this stick's (image {IMAGE_ID}, stick {}): another disk took its place; nothing was written",
                        s.words(),
                        found.unwrap_or("with no ID yet")
                    )
                );
            }
        }
    }

    #[test]
    fn stick_json_that_cannot_be_read_fails() {
        // autorewritten
        let s = usb().the_stick();
        let t = dir_with(&[("backotter/", "")]);
        let p = t.path().join(STICK_JSON);
        for not_utf8 in [false, true] {
            if not_utf8 {
                fs::write(&p, b"\xff\xfe").unwrap();
            }
            let why = fs::read_to_string(&p).unwrap_err();
            let e = stick_json(t.path(), &s).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Failed, "stick_write_failed"));
            assert_eq!(
                e.text,
                format!("{}: backotter/stick.json: {why}", s.words())
            );
        }
    }

    #[test]
    fn a_stick_with_an_id_keeps_it() {
        let mut m = Watched::new(usb());
        let t = dir_with(&[]);
        let v = parse("{}").unwrap();
        let id = stick_id(&mut m, t.path(), v, Some(STICK_B.into()));
        assert_eq!(id.unwrap(), STICK_B);
        assert!(m.calls.borrow().is_empty() && holds(t.path()).is_empty());
    }

    #[test]
    fn a_stick_without_an_id_gets_one() {
        // autorewritten
        let mut fx = usb();
        let at = fx.mount("/dev/sdc3", true).unwrap();
        let was = fs::read_to_string(at.join(STICK_JSON)).unwrap();
        let v = parse(&was).unwrap();
        let mut m = Watched::new(fx);
        // No random source: nothing is begun.
        m.no_uuid = true;
        let e = stick_id(&mut m, &at, v.clone(), None).unwrap_err();
        assert_eq!(e, "no random source");
        assert_eq!(*m.calls.borrow(), ["new_uuid"]);
        // Not written.
        m.no_uuid = false;
        m.fx.stick_json_fails = Some((StickJsonStep::New, ErrorKind::StorageFull));
        let e = stick_id(&mut m, &at, v.clone(), None).unwrap_err();
        let why = Error::from(ErrorKind::StorageFull);
        assert_eq!(
            e,
            format!("backotter/stick.json's stick_id couldn't be written: {why}")
        );
        assert_eq!(fs::read_to_string(at.join(STICK_JSON)).unwrap(), was);
        // Written: the ID in its place, all else as it was.
        m.fx.stick_json_fails = None;
        assert_eq!(stick_id(&mut m, &at, v, None).unwrap(), NEW_ID);
        assert_eq!(
            fs::read_to_string(at.join(STICK_JSON)).unwrap(),
            was.replace("null", &format!("\"{NEW_ID}\""))
        );
    }

    /// `backotter/`'s files before each step of a `stick.json` write, and
    /// after it: what a power cut there leaves.
    #[test]
    fn stick_json_is_replaced_whole() {
        // autorewritten
        let mut fx = usb();
        fx.put("sdc", STICK_NEW, b"{\"format\": \"backotter-st");
        let at = fx.mount("/dev/sdc3", true).unwrap();
        let old = fs::read(at.join(STICK_JSON)).unwrap();
        let v = parse(r#"{"a": [1, "é"]}"#).unwrap();
        let new = v.pretty().into_bytes();
        put_stick_json(&mut fx, &at, &v).unwrap();
        let seen: Vec<_> = fx
            .stick_json_steps
            .iter()
            .map(|(step, files)| (*step, files.get(STICK_JSON), files.get(STICK_NEW)))
            .collect();
        assert_eq!(
            seen,
            [
                (StickJsonStep::New, Some(&old), None),
                (StickJsonStep::Rename, Some(&old), Some(&new)),
                (StickJsonStep::SyncDir, Some(&new), None),
            ]
        );
        assert_eq!(fs::read(at.join(STICK_JSON)).unwrap(), new);
        assert!(!at.join(STICK_NEW).exists());
    }

    #[test]
    fn a_failed_stick_json_write_leaves_no_new_one() {
        // autorewritten
        for (step, begun, written) in [
            (StickJsonStep::New, 1, false),
            (StickJsonStep::Rename, 2, false),
            (StickJsonStep::SyncDir, 3, true),
        ] {
            let mut fx = usb();
            let mut want = fx.files("sdc");
            let at = fx.mount("/dev/sdc3", true).unwrap();
            fx.stick_json_fails = Some((step, ErrorKind::StorageFull));
            let v = parse("{}").unwrap();
            let e = put_stick_json(&mut fx, &at, &v).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::StorageFull);
            assert_eq!(fx.stick_json_steps.len(), begun, "{step:?}");
            fx.unmount().unwrap();
            if written {
                want.insert(STICK_JSON.into(), v.pretty().into_bytes());
            }
            assert_eq!(fx.files("sdc"), want, "{step:?}");
        }
        // The rename itself fails: a folder is in the way.
        let mut fx = usb();
        let at = fx.mount("/dev/sdc3", true).unwrap();
        fs::remove_file(at.join(STICK_JSON)).unwrap();
        fs::create_dir(at.join(STICK_JSON)).unwrap();
        put_stick_json(&mut fx, &at, &parse("{}").unwrap()).unwrap_err();
        assert_eq!(fx.stick_json_steps.len(), 2);
        assert!(!at.join(STICK_NEW).exists());
        // So does removing the leftover: nothing is begun.
        let mut fx = usb();
        let at = fx.mount("/dev/sdc3", true).unwrap();
        fs::create_dir(at.join(STICK_NEW)).unwrap();
        put_stick_json(&mut fx, &at, &parse("{}").unwrap()).unwrap_err();
        assert!(fx.stick_json_steps.is_empty());
    }

    /// The new file, the renamed one and the folder are each fsynced, in
    /// their step: refused there, the write goes no further.
    #[test]
    fn stick_json_is_fsynced_at_every_step() {
        // autorewritten
        use StickJsonStep::{New, Rename, SyncDir};
        let v = parse("{}").unwrap();
        for (step, file, begun) in [
            (New, STICK_NEW, &["New"][..]),
            (Rename, STICK_NEW, &["New", "Rename"]),
            (SyncDir, "backotter", &["New", "Rename", "SyncDir"]),
        ] {
            let mut fx = usb();
            let at = fx.mount("/dev/sdc3", true).unwrap();
            let mut m = Watched::new(fx);
            m.no_fsync = Some((step, at.join(file)));
            assert!(put_stick_json(&mut m, &at, &v).is_err(), "{step:?}");
            assert_eq!(*m.calls.borrow(), begun);
            // The link was planted, and nothing of the .new is left.
            assert!(m.no_fsync.is_none(), "{step:?}");
            assert!(fs::symlink_metadata(at.join(STICK_NEW)).is_err());
            if step == SyncDir {
                let written = at.join("backotter.aside/stick.json");
                assert_eq!(fs::read_to_string(written).unwrap(), v.pretty());
            }
        }
    }

    // ---- The machine's folder

    #[test]
    fn another_machines_or_a_later_copy_refuses() {
        // autorewritten
        let us = LOVELACE;
        let doc = |id: &str, repo: &str, seq: &str| {
            format!(
                r#"{{"machine": {{"install_id": {id}}}, "backup": {{"repository_id": {repo}}}, "sequence": {seq}}}"#
            )
        };
        let quoted = format!("\"{us}\"");
        let own = quoted.as_str();
        let shouted = own.to_uppercase();
        let theirs = format!("\"{BABBAGE}\"");
        let (a, b) = ("\"a3f9\"", "\"b7c1\"");
        // What is there, this backup's repository, and the refusal of its
        // sequence 8.
        for (there, repo, code) in [
            (doc(own, a, "7"), a, None),
            (doc(own, a, "8"), a, None),
            (doc(own, a, "9"), a, Some("stick_newer")),
            (doc(&shouted, a, "9"), a, Some("stick_newer")),
            (doc(&shouted, a, "7"), a, None),
            (doc("null", a, "9"), a, Some("stick_newer")),
            // Another repository (the machine set up again), or none named.
            (doc(own, b, "9"), a, None),
            (doc(own, "null", "9"), a, None),
            (doc(own, a, "9"), "null", None),
            (doc(own, "null", "9"), "null", None),
            (doc(own, a, "null"), a, None),
            // Another machine's, whatever its backup is.
            (doc(&theirs, a, "7"), a, Some("stick_other_machine")),
            (doc(&theirs, a, "9"), a, Some("stick_other_machine")),
            (doc(&theirs, b, "null"), a, Some("stick_other_machine")),
            (doc("\"\"", a, "7"), a, Some("stick_other_machine")),
            // Nothing to go by.
            ("{}".into(), a, None),
            ("{\"machine\": {\"insta".into(), a, None),
        ] {
            let t = dir_with(&[(SYSTEM, &there)]);
            let new = parse(&doc(own, repo, "8")).unwrap();
            let got = other_machine(t.path(), us, &new).map_err(|e| (e.exit, e.code));
            assert_eq!(
                got,
                code.map_or(Ok(()), |c| Err((Exit::Refused, c))),
                "{there} {repo}"
            );
        }
        // This backup has no sequence; no system.json there; not text.
        let new = parse(&doc(own, a, "null")).unwrap();
        let t = dir_with(&[(SYSTEM, &doc(own, a, "9"))]);
        other_machine(t.path(), us, &new).unwrap();
        other_machine(&t.path().join("no"), us, &new).unwrap();
        fs::write(t.path().join(SYSTEM), b"\xff").unwrap();
        other_machine(t.path(), us, &new).unwrap();
    }

    /// What is there and can't be read may be another machine's, or later.
    #[test]
    fn a_copy_that_cannot_be_read_stops_the_write() {
        let new = parse(&fixture::system(8, "")).unwrap();
        let system = |t: &TempDir| t.path().join(SYSTEM);
        // Nothing there, or a link to nothing.
        let t = dir_with(&[]);
        other_machine(t.path(), LOVELACE, &new).unwrap();
        symlink("nothing", system(&t)).unwrap();
        other_machine(t.path(), LOVELACE, &new).unwrap();
        // The machine's folder is a file; a folder has the file's name; a
        // file that can't be opened (but by root).
        let file = dir_with(&[("m", "")]);
        let folder = dir_with(&[("m/system.json/", "")]);
        let closed = dir_with(&[("m/system.json", &fixture::system(9, ""))]);
        set_mode(&closed.path().join("m/system.json"), 0o000).unwrap();
        for t in [file, folder, closed] {
            let d = t.path().join("m");
            let Err(why) = fs::read(d.join(SYSTEM)) else {
                eprintln!("skipped: a file opens whatever its mode (root)");
                continue;
            };
            let e = other_machine(&d, LOVELACE, &new).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Failed, "stick_write_failed"));
            assert_eq!(
                e.text,
                format!(
                    "the stick's backotter/machines/{LOVELACE}/system.json can't be read ({why}), so it may be another machine's or a later backup; nothing was written.  If it stays unreadable, remove it from the stick to have this machine's written"
                )
            );
        }
    }

    #[test]
    fn a_copy_that_cannot_be_read_is_left_as_it_was() {
        let mut fx = usb();
        let s = fx.the_stick();
        let at = fx.mount("/dev/sdc3", true).unwrap();
        fs::create_dir_all(at.join(ours("system.json/kept"))).unwrap();
        for leftover in [ours(NEW), STICK_NEW.to_string()] {
            fs::write(at.join(leftover), "cut off").unwrap();
        }
        let before = [holds(&at.join(home())), holds(&at.join("backotter"))];
        let e = write_at(&mut fx, &at, &s, &fixture::system(1, ""), None).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "stick_write_failed"));
        let after = [holds(&at.join(home())), holds(&at.join("backotter"))];
        assert_eq!(after, before);
        assert_eq!(fx.uuids_made(), 0);
    }

    #[test]
    fn the_refusals_words() {
        // autorewritten
        let there = fixture::system(9, "");
        let t = dir_with(&[(SYSTEM, &there)]);
        let new = parse(&fixture::system(8, "")).unwrap();
        assert_eq!(
            other_machine(t.path(), LOVELACE, &new).unwrap_err().text,
            format!(
                "the stick holds this machine's backup 9 of the same repository, later than this one (8): another copy of this machine wrote it, or it is a backup that is no longer checked; nothing was written.  To keep it, unplug the stick: the next `bko-backup run` with it plugged in, a timer's too, makes a later backup and writes it over this copy, when the copy matches its .sha256; when it doesn't, remove backotter/machines/{LOVELACE}/system.json from the stick to have this machine's written"
            )
        );
        assert_eq!(
            other_machine(t.path(), BABBAGE, &new).unwrap_err().text,
            format!(
                "the stick's folder backotter/machines/{BABBAGE}/ holds the system.json of another machine (install ID {LOVELACE}): it was copied or edited by hand; nothing was written (remove that folder from the stick to write this machine's)"
            )
        );
    }

    /// A machine's folder, `m`, with every file the steps know, each
    /// holding a word of its own, and its restore logs.
    fn full_folder() -> TempDir {
        dir_with(&[
            ("m/system.json", "old"),
            ("m/system.json.sha256", "oldsum"),
            ("m/system.prev.json", "older"),
            ("m/system.prev.json.sha256", "oldersum"),
            ("m/system.json.new", "cut"),
            ("m/restore-logs/", ""),
        ])
    }

    /// `sha256sum`'s line for `new`.
    const NEW_LINE: &str =
        "11507a0e2f5e69d5dfa40a62a1bd7b6ee57e6bcd85c67c9b8431b36fff21c437  system.json\n";

    #[test]
    fn each_step_alone() {
        // autorewritten
        let new_sum = format!("system.json.sha256={NEW_LINE}");
        // None: the step changes nothing here.
        let cases: [(WriteStep, Option<&[&str]>); 8] = [
            (
                WriteStep::RemovePrev,
                Some(&[
                    "restore-logs/",
                    "system.json.new=cut",
                    "system.json.sha256=oldsum",
                    "system.json=old",
                ]),
            ),
            (WriteStep::RemoveOld, Some(&["restore-logs/"])),
            (
                WriteStep::WriteNew,
                Some(&[
                    "restore-logs/",
                    "system.json.new=new",
                    "system.json.sha256=oldsum",
                    "system.json=old",
                    "system.prev.json.sha256=oldersum",
                    "system.prev.json=older",
                ]),
            ),
            (
                WriteStep::PrevAside,
                Some(&[
                    "restore-logs/",
                    "system.json.new=cut",
                    "system.prev.json.sha256=oldsum",
                    "system.prev.json=old",
                ]),
            ),
            (
                WriteStep::NewInPlace,
                Some(&[
                    "restore-logs/",
                    "system.json.sha256=oldsum",
                    "system.json=cut",
                    "system.prev.json.sha256=oldersum",
                    "system.prev.json=older",
                ]),
            ),
            (
                WriteStep::WriteSum,
                Some(&[
                    "restore-logs/",
                    "system.json.new=cut",
                    &new_sum,
                    "system.json=old",
                    "system.prev.json.sha256=oldersum",
                    "system.prev.json=older",
                ]),
            ),
            (WriteStep::RemoveFolder, None),
            (WriteStep::SyncDir, None),
        ];
        for (step, left) in cases {
            let t = full_folder();
            let d = t.path().join("m");
            let was = holds(&d);
            steps(&d, &[step], b"new").unwrap();
            match left {
                Some(left) => assert_eq!(holds(&d), left, "{step:?}"),
                None => assert_eq!(holds(&d), was, "{step:?}"),
            }
        }
    }

    #[test]
    fn the_old_copy_aside_takes_its_sum_along() {
        // autorewritten
        let aside = |files: &[(&str, &str)]| {
            let t = dir_with(files);
            steps(t.path(), &[WriteStep::PrevAside], b"").unwrap();
            holds(t.path())
        };
        // An old system.json with no .sha256: the older prev's sum goes.
        assert_eq!(
            aside(&[
                (SYSTEM, "old"),
                (PREV, "older"),
                (PREV_SUM, "the older one's")
            ]),
            ["system.prev.json=old"]
        );
        // No system.json: nothing moves.
        assert_eq!(
            aside(&[(SUM, "sum"), (PREV, "older"), (PREV_SUM, "oldersum")]),
            [
                "system.json.sha256=sum",
                "system.prev.json.sha256=oldersum",
                "system.prev.json=older"
            ]
        );
    }

    /// A step that fails stops the rest, and its own parts go in order: a
    /// folder in the place of FILE can't be removed or written.
    #[test]
    fn a_failed_step_stops_the_rest() {
        // autorewritten
        let all = [SYSTEM, SUM, PREV, PREV_SUM, NEW];
        for (n, stuck) in all.iter().enumerate() {
            let t = full_folder();
            let d = t.path().join("m");
            fs::remove_file(d.join(stuck)).unwrap();
            fs::create_dir(d.join(stuck)).unwrap();
            steps(&d, &[WriteStep::RemoveOld, WriteStep::WriteSum], b"").unwrap_err();
            let left: Vec<_> = all.iter().filter(|f| d.join(f).exists()).collect();
            assert_eq!(left, all[n..].iter().collect::<Vec<_>>());
        }
        let t = full_folder();
        let d = t.path().join("m");
        fs::remove_file(d.join(PREV)).unwrap();
        fs::create_dir(d.join(PREV)).unwrap();
        steps(&d, &[WriteStep::RemovePrev], b"").unwrap_err();
        assert!(d.join(PREV_SUM).exists());
        steps(&d, &[WriteStep::PrevAside], b"").unwrap_err();
        assert!(d.join(SYSTEM).exists() && d.join(SUM).exists());
    }

    /// Each file written or renamed is fsynced: a link to a device that
    /// can't be is in its place.
    #[test]
    fn the_steps_fsync_their_files() {
        // autorewritten
        for (step, file) in [
            (WriteStep::WriteNew, NEW),
            (WriteStep::PrevAside, SYSTEM),
            (WriteStep::PrevAside, SUM),
            (WriteStep::NewInPlace, NEW),
            (WriteStep::WriteSum, SUM),
        ] {
            let t = full_folder();
            let d = t.path().join("m");
            refuse_fsync(&d.join(file));
            assert!(steps(&d, &[step], b"new").is_err(), "{step:?} {file}");
        }
    }

    #[test]
    fn the_folder_is_made_and_removed_when_empty() {
        // autorewritten
        use WriteStep::{RemoveFolder, RemoveOld, SyncDir, WriteNew};
        let t = full_folder();
        let d = t.path().join("m");
        // Its restore logs keep it.
        steps(&d, &[RemoveOld, RemoveFolder, SyncDir], b"").unwrap();
        assert_eq!(holds(&d), ["restore-logs/"]);
        fs::remove_dir(d.join(LOGS)).unwrap();
        steps(&d, &[RemoveOld, RemoveFolder, SyncDir], b"").unwrap();
        assert!(!d.exists());
        // Not there: nothing to remove, or to fsync.
        steps(&d, &[RemoveOld, RemoveFolder, SyncDir], b"").unwrap();
        assert!(!d.exists());
        let deep = t.path().join("backotter/machines/m");
        steps(&deep, &[WriteNew], b"new").unwrap();
        assert_eq!(holds(&deep), ["system.json.new=new"]);
    }

    #[test]
    fn the_folder_fsynced_is_the_one_that_changed() {
        // autorewritten
        use WriteStep::{RemoveFolder, SyncDir};
        let t = dir_with(&[("m/restore-logs/", "")]);
        let (above, d) = (t.path(), t.path().join("m"));
        // The machine's, there or kept.
        for todo in [&[SyncDir][..], &[RemoveFolder, SyncDir]] {
            let got = while_unopenable(&d, || steps(&d, todo, b""));
            assert!(got.is_none_or(|r| r.is_err()), "{todo:?}");
            let got = while_unopenable(above, || steps(&d, todo, b""));
            assert!(got.is_none_or(|r| r.is_ok()), "{todo:?}");
        }
        // The one above it, once it is removed.
        fs::remove_dir(d.join(LOGS)).unwrap();
        let got = while_unopenable(above, || steps(&d, &[RemoveFolder, SyncDir], b""));
        assert!(got.is_none_or(|r| r.is_err()));
        assert!(!d.exists());
        // Neither, when there was none.
        let got = while_unopenable(above, || steps(&d, &[RemoveFolder, SyncDir], b""));
        assert!(got.is_none_or(|r| r.is_ok()));
    }

    /// A system.json that an old stick can't restore: a schema and a dump
    /// schema it doesn't read, a ZFS feature it doesn't know, a newer
    /// kernel, and bcachefs with Secure Boot on.
    fn too_new(seq: u64) -> String {
        // autorewritten
        fixture::system(
            seq,
            ", \"requirements\": {\"zfs_features\": [\"raidz_expansion\"]}, \"layout\": {\"schema\": 9, \"type\": \"bcachefs\"}",
        )
        .replace("\"schema\": 1, \"sequence\"", "\"schema\": 2, \"sequence\"")
        .replace(
            "\"os\": {",
            "\"os\": {\"kernel\": \"7.9.0-1-amd64\", \"secure_boot\": true, ",
        )
    }

    #[test]
    fn the_warnings_of_each_answer() {
        // autorewritten
        let s = usb().the_stick();
        let doc = parse(&too_new(1)).unwrap();
        let short = bko_holt::stick::StickWarning {
            code: "stick_room_short",
            text: "little room".into(),
        };
        let refused = bko_holt::stick::StickRefusal {
            code: "stick_full",
            text: String::new(),
            remedy: String::new(),
        };
        let codes = |w: &StickWrite| -> Vec<&str> {
            let all = warnings(&s, w, &doc);
            assert!(all.iter().all(|(_, text)| !text.is_empty()));
            if let Some(first) = all.first() {
                assert_eq!(first.1, "little room");
            }
            all.into_iter().map(|(code, _)| code).collect()
        };
        let whole = StickWrite::Whole {
            warnings: vec![short.clone()],
            remove_old: false,
            remove_prev: false,
            text: String::new(),
        };
        assert_eq!(
            codes(&whole),
            [
                "stick_room_short",
                "system_schema_unread",
                "dump_schema_unread",
                "zfs_features_unknown",
                "kernel_newer",
                "bcachefs_secure_boot"
            ]
        );
        // Without its layout: no word about the layout.
        let without = |body: String| StickWrite::WithoutLayout {
            body,
            refused: refused.clone(),
            warnings: vec![short.clone()],
            text: String::new(),
            remove_old: false,
        };
        let body = bko_holt::stick::without_layout(&doc, "stick_full", 1).pretty();
        assert_eq!(
            codes(&without(body)),
            [
                "stick_room_short",
                "system_schema_unread",
                "zfs_features_unknown",
                "kernel_newer"
            ]
        );
        assert_eq!(codes(&without("{".into())), ["stick_room_short"]);
        // Nothing written, nothing to warn of.
        let nothing = StickWrite::RemoveOld {
            refused: refused.clone(),
            bare: refused.clone(),
            text: "gone".into(),
        };
        assert!(codes(&nothing).is_empty());
    }

    #[test]
    fn a_body_without_its_layout_is_known() {
        // autorewritten
        let doc = parse(&fixture::system(3, &fixture::layout_of(9))).unwrap();
        let without = |seq| {
            let doc = parse(&fixture::system(seq, &fixture::layout_of(9))).unwrap();
            bko_holt::stick::without_layout(&doc, "stick_full", 77)
        };
        let body = without(3).pretty();
        assert!(body_of(body.as_bytes(), &doc));
        // Whatever it says of why, and of the whole one's size.
        let other = bko_holt::stick::without_layout(&doc, "system_too_big", 1).pretty();
        assert!(body_of(other.as_bytes(), &doc));
        for no in [
            without(4).pretty(),
            // Not as bko-holt prints it.
            without(3).compact(),
            format!("{body} "),
            body.replace("layout_left_out", "left_out"),
            body.replace("\"code\"", "\"kode\""),
            body.replace("\"bytes\"", "\"size\""),
            body.replace("77", "\"77\""),
            doc.pretty(),
            "{}".into(),
            String::new(),
        ] {
            assert!(!body_of(no.as_bytes(), &doc), "{no}");
        }
        assert!(!body_of(b"\xff", &doc));
    }

    // ---- Write and check

    #[test]
    fn the_first_write_and_the_next() {
        // autorewritten
        let mut fx = usb();
        let shipped = fx.files("sdc");
        let one = fixture::system(1, "");
        let s = fx.the_stick();
        let o = update(&mut fx, &one).unwrap();
        let mut outcome = Outcome {
            stick: s.words(),
            stick_id: NEW_ID.into(),
            answer: Answer::Whole,
            sequence: Some(1),
            lines: vec![],
            warnings: vec![],
        };
        assert_eq!(o, outcome);
        // Three files written, no other touched: settings.json and
        // README.txt are as shipped.
        let mut want = shipped.clone();
        let sj = String::from_utf8(shipped[STICK_JSON].clone()).unwrap();
        let sj = sj.replace("null", &format!("\"{NEW_ID}\""));
        want.insert(STICK_JSON.into(), sj.into_bytes());
        want.insert(ours(SYSTEM), one.clone().into_bytes());
        want.insert(ours(SUM), sample::sum(&one).into_bytes());
        assert_eq!(fx.files("sdc"), want);
        // Mounted rw then ro, each unmounted.
        assert_eq!(fx.mounts(), ["/dev/sdc3 rw", "/dev/sdc3 ro"]);
        assert_eq!(fx.mounted(), None);

        // The same again: nothing written, and the ID kept.
        outcome.stick = fx.the_stick().words();
        outcome.answer = Answer::UpToDate;
        assert_eq!(update(&mut fx, &one).unwrap(), outcome);
        assert_eq!(fx.files("sdc"), want);
        assert_eq!(fx.uuids_made(), 1);

        // The next: the old one becomes system.prev.json with its sum; and
        // the one after goes over that.
        let mut was = one;
        for seq in [2, 3] {
            let now = fixture::system(seq, "");
            let o = update(&mut fx, &now).unwrap();
            assert_eq!((o.answer, o.sequence), (Answer::Whole, Some(seq)));
            want.insert(ours(PREV), was.clone().into_bytes());
            want.insert(ours(PREV_SUM), sample::sum(&was).into_bytes());
            want.insert(ours(SYSTEM), now.clone().into_bytes());
            want.insert(ours(SUM), sample::sum(&now).into_bytes());
            assert_eq!(fx.files("sdc"), want);
            was = now;
        }
    }

    #[test]
    fn leftovers_go_and_all_else_is_kept() {
        // autorewritten
        let mut fx = usb();
        let kept = [
            ours("restore-logs/20261201T000000Z.log.gz"),
            format!("{MACHINES}/{BABBAGE}/system.json"),
            format!("{MACHINES}/{BABBAGE}/system.json.new"),
            format!("{REPORTS}/bko-report-20261221-101500.txt"),
            "bin/bko-holt".into(),
        ];
        for p in &kept {
            fx.put("sdc", p, p.as_bytes());
        }
        fx.put("sdc", &ours(NEW), b"half a file");
        // Its name in full: an older bko-backup's leftover goes too.
        let stick_new = "backotter/stick.json.new";
        fx.put("sdc", stick_new, b"{\"format\": \"backotter-st");
        update(&mut fx, &fixture::system(1, "")).unwrap();
        let f = fx.files("sdc");
        assert!(!f.contains_key(&ours(NEW)) && !f.contains_key(stick_new));
        for p in &kept {
            assert_eq!(f[p], p.as_bytes(), "{p}");
        }
    }

    /// What `write` asks of the machine, in order: the room once the
    /// leftovers are gone, then `stick.json`, and only then the machine's
    /// own files.
    #[test]
    fn the_order_of_a_write() {
        // autorewritten
        let mut fx = usb();
        fx.put("sdc", &ours(NEW), b"half a file");
        fx.put("sdc", STICK_NEW, b"half a file");
        let s = fx.the_stick();
        let at = fx.mount("/dev/sdc3", true).unwrap();
        let mut m = Watched::new(fx);
        let one = fixture::system(1, "");
        let (o, expect) = write_at(&mut m, &at, &s, &one, None).unwrap();
        assert_eq!(o.answer, Answer::Whole);
        assert_eq!(expect, Expect::File(one.clone().into_bytes()));
        assert_eq!(
            m.calls.take(),
            ["free, 0 leftovers", "new_uuid", "New", "Rename", "SyncDir"]
        );
        for (step, files) in &m.fx.stick_json_steps {
            assert!(
                !files.keys().any(|p| p.starts_with(&home())),
                "{step:?}: {:?}",
                files.keys()
            );
        }
        // It has an ID now, and the bytes: only the room is asked.
        let s = Stick {
            stick_id: Some(NEW_ID.into()),
            ..s
        };
        let (o, again) = write_at(&mut m, &at, &s, &one, None).unwrap();
        assert_eq!((o.answer, again), (Answer::UpToDate, expect));
        assert_eq!(m.calls.take(), ["free, 0 leftovers"]);
    }

    #[test]
    fn a_later_copy_is_refused_and_left_as_it_was() {
        // autorewritten
        // Backup 9 is no longer checked, or another copy of the machine
        // wrote it: 8 isn't written over it, and nothing changes, a
        // leftover of a write cut off neither.
        let mut fx = usb();
        update(&mut fx, &fixture::system(9, "")).unwrap();
        fx.put("sdc", &ours(NEW), b"cut off");
        // With its .sha256 and with a wrong one (a run's step 8 skips it):
        // the copy is left for the person to look at.
        for sum in [sample::sum(&fixture::system(9, "")), String::new()] {
            fx.put("sdc", &ours(SUM), sum.as_bytes());
            let before = fx.files("sdc");
            let e = update(&mut fx, &fixture::system(8, "")).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "stick_newer"));
            assert_eq!(fx.files("sdc"), before);
            assert_eq!(fx.mounted(), None);
        }
        // The same sequence isn't later; a later backup goes on the stick,
        // and so does another repository's (the machine set up again).
        let other = fixture::system(3, "").replace("\"a3f9\"", "\"b7c1\"");
        for text in [fixture::system(9, ""), fixture::system(10, ""), other] {
            assert_eq!(update(&mut fx, &text).unwrap().answer, Answer::Whole);
        }
    }

    #[test]
    fn another_machines_folder_is_refused_before_anything_is_written() {
        // autorewritten
        let theirs = fixture::system(5, "").replace(LOVELACE, BABBAGE);
        let mut fx = usb_holding(&theirs);
        fx.put("sdc", STICK_NEW, b"cut off");
        let before = fx.files("sdc");
        let e = update(&mut fx, &fixture::system(6, "")).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "stick_other_machine"));
        assert_eq!(fx.files("sdc"), before);
        assert_eq!((fx.uuids_made(), fx.mounted()), (0, None));
        // Another stick's partition is the first thing refused.
        let s = fx.the_stick();
        fx.set_stick_id("sdc", Some(STICK_B));
        let at = fx.mount("/dev/sdc3", true).unwrap();
        let e = write_at(&mut fx, &at, &s, &fixture::system(6, ""), None).unwrap_err();
        assert_eq!(e.code, "stick_changed");
    }

    #[test]
    fn another_sticks_partition_is_never_written() {
        // autorewritten
        // Mounted, the partition holds another stick's stick.json, or
        // another image's (taken its place after the last look).
        let one = fixture::system(1, "");
        let swaps: [fn(&mut Fixture); 2] = [
            |fx| fx.set_stick_id("sdc", Some(STICK_B)),
            |fx| fx.bad_fat("sdc", fixture::BadFat::OtherImage),
        ];
        for swap in swaps {
            let mut fx = usb();
            fx.put("sdc", &ours(NEW), b"theirs");
            let s = fx.the_stick();
            swap(&mut fx);
            let before = fx.files("sdc");
            let at = fx.mount("/dev/sdc3", true).unwrap();
            let e = write_at(&mut fx, &at, &s, &one, None).unwrap_err();
            fx.unmount().unwrap();
            assert_eq!((e.exit, e.code), (Exit::Refused, "stick_changed"));
            assert_eq!(fx.files("sdc"), before);
            assert_eq!(fx.uuids_made(), 0);
        }
        // Through update: looked for again first, nothing mounted.
        let mut fx = usb();
        let s = fx.the_stick();
        fx.set_serial("sdc", "ZZ9999");
        let doc = parse(&one).unwrap();
        let w = ToWrite {
            text: &one,
            doc: &doc,
            folder: LOVELACE,
        };
        let e = crate::stick::update(&mut fx, &s, &w, None).unwrap_err();
        assert_eq!(e.code, "stick_changed");
        assert!(fx.mounts().is_empty());
    }

    #[test]
    fn stopped_before_writing_writes_nothing() {
        // autorewritten
        let mut fx = usb();
        let before = fx.files("sdc");
        // A leftover goes even then.
        fx.put("sdc", STICK_NEW, b"cut off");
        let s = fx.the_stick();
        let at = fx.mount("/dev/sdc3", true).unwrap();
        let one = fixture::system(1, "");
        let stop = AtomicBool::new(true);
        let e = write_at(&mut fx, &at, &s, &one, Some(&stop)).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "interrupted"));
        assert_eq!(
            e.text,
            format!(
                "{}: stopped before the stick was written: nothing was written",
                s.words()
            )
        );
        fx.unmount().unwrap();
        assert_eq!(fx.files("sdc"), before);
        assert_eq!(fx.uuids_made(), 0);
        // Not set: written.
        let at = fx.mount("/dev/sdc3", true).unwrap();
        stop.store(false, Ordering::SeqCst);
        write_at(&mut fx, &at, &s, &one, Some(&stop)).unwrap();
        assert!(at.join(ours(SYSTEM)).exists());
        // Set, on a stick that is refused: the refusal is said.
        stop.store(true, Ordering::SeqCst);
        let e = write_at(&mut fx, &at, &s, &one, Some(&stop)).unwrap_err();
        assert_eq!(e.code, "stick_changed", "it has an ID now");
    }

    #[test]
    fn what_fails_is_said_with_the_stick() {
        // autorewritten
        // The room can't be measured: free bytes, or the cluster.
        for free_unknown in [true, false] {
            let mut fx = usb();
            let mut s = fx.the_stick();
            let at = fx.mount("/dev/sdc3", true).unwrap();
            let mut m = Watched::new(fx);
            m.free_unknown = free_unknown;
            if !free_unknown {
                s.config_dev = "/dev/sdx3".into();
            }
            let e = write_at(&mut m, &at, &s, &fixture::system(1, ""), None).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Failed, "stick_write_failed"));
            assert_eq!(
                e.text,
                format!(
                    "{}: the config partition's free space or cluster size can't be read",
                    s.words()
                )
            );
            assert_eq!(m.fx.uuids_made(), 0);
        }
        // A leftover can't be removed.
        for leftover in [ours(NEW), STICK_NEW.to_string()] {
            let mut fx = usb();
            let s = fx.the_stick();
            let at = fx.mount("/dev/sdc3", true).unwrap();
            fs::create_dir_all(at.join(&leftover)).unwrap();
            let why = fs::remove_file(at.join(&leftover)).unwrap_err();
            let mut m = Watched::new(fx);
            let e = write_at(&mut m, &at, &s, &fixture::system(1, ""), None).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Failed, "stick_write_failed"));
            assert_eq!(e.text, format!("{}: {why}", s.words()));
            assert!(m.calls.borrow().is_empty());
        }
        // stick.json isn't written: nor is the machine's file.
        let mut fx = usb();
        let before = fx.files("sdc");
        let s = fx.the_stick();
        fx.stick_json_fails = Some((StickJsonStep::Rename, ErrorKind::StorageFull));
        let e = update(&mut fx, &fixture::system(1, "")).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "stick_write_failed"));
        assert_eq!(
            e.text,
            format!(
                "{}: backotter/stick.json's stick_id couldn't be written: {}",
                s.words(),
                Error::from(ErrorKind::StorageFull)
            )
        );
        assert_eq!(fx.files("sdc"), before);
        // A step fails: a folder where the sum goes.
        let mut fx = usb();
        let s = fx.the_stick();
        let at = fx.mount("/dev/sdc3", true).unwrap();
        fs::create_dir_all(at.join(ours(SUM))).unwrap();
        let why = fs::File::create(at.join(ours(SUM))).unwrap_err();
        let e = write_at(&mut fx, &at, &s, &fixture::system(1, ""), None).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "stick_write_failed"));
        assert_eq!(e.text, format!("{}: {why}", s.words()));
    }

    #[test]
    fn up_to_date_only_with_its_sum() {
        // autorewritten
        let one = fixture::system(1, "");
        // Put there by hand: held, and the stick gets its ID all the same.
        let mut fx = usb_holding(&one);
        let o = update(&mut fx, &one).unwrap();
        assert_eq!((o.answer, fx.uuids_made()), (Answer::UpToDate, 1));
        let sj = fx.files("sdc")[STICK_JSON].clone();
        let sj = parse(std::str::from_utf8(&sj).unwrap()).unwrap();
        assert_eq!(sj.get_str("stick_id"), Some(NEW_ID));
        for sum in [
            String::new(),
            sample::sum("other bytes"),
            sample::sum(&one).replace("system.json", "other.json"),
        ] {
            let mut fx = usb_holding(&one);
            fx.put("sdc", &ours(SUM), sum.as_bytes());
            assert_eq!(update(&mut fx, &one).unwrap().answer, Answer::Whole);
            let f = fx.files("sdc");
            assert_eq!(f[&ours(SUM)], sample::sum(&one).as_bytes());
            assert_eq!(f[&ours(PREV)], one.as_bytes());
        }
        let mut fx = usb_holding(&one);
        fx.remove("sdc", &ours(SUM));
        assert_eq!(update(&mut fx, &one).unwrap().answer, Answer::Whole);
    }

    #[test]
    fn up_to_date_whatever_the_room_answer_removes() {
        // autorewritten
        // Whole first; then the room shrinks (others' copies, restore logs):
        // the answer would now be without the layout, or remove the old
        // copies first.  The stick holds this very file: left as it is.
        let big = fixture::system(1, &fixture::layout_of(200_000));
        let mut fx = usb();
        assert_eq!(update(&mut fx, &big).unwrap().answer, Answer::Whole);
        let before = fx.files("sdc");
        for free in [120_000, 0] {
            fx.free = free;
            let s = fx.the_stick();
            let at = fx.mount("/dev/sdc3", true).unwrap();
            let (o, expect) = write_at(&mut fx, &at, &s, &big, None).unwrap();
            fx.unmount().unwrap();
            assert_eq!(o.answer, Answer::UpToDate, "free {free}");
            assert_eq!(expect, Expect::File(big.clone().into_bytes()));
            // Nothing is removed, nor said to be.
            assert!(!o.lines.iter().any(|l| l.contains("removed")), "{o:?}");
            assert_eq!(o.lines.len(), o.warnings.len());
            assert_eq!(fx.files("sdc"), before, "free {free}");
        }
        // Written without its layout; then no room even for that: the
        // body there is this backup's, so it stays (not removed).
        let mut fx = usb();
        fx.free = 120_000;
        assert_eq!(update(&mut fx, &big).unwrap().answer, Answer::WithoutLayout);
        let before = fx.files("sdc");
        for free in [120_000, 0] {
            fx.free = free;
            assert_eq!(update(&mut fx, &big).unwrap().answer, Answer::UpToDate);
            assert_eq!(fx.files("sdc"), before, "free {free}");
        }
        // Another backup's body isn't this one's.
        let next = fixture::system(2, &fixture::layout_of(200_000));
        assert_eq!(update(&mut fx, &next).unwrap().answer, Answer::RemoveOld);
        // Room for the whole one again: written whole over the body.
        fx.set_files("sdc", &before);
        fx.free = 200 << 20;
        assert_eq!(update(&mut fx, &big).unwrap().answer, Answer::Whole);
        assert_eq!(fx.files("sdc")[&ours(SYSTEM)], big.as_bytes());
    }

    #[test]
    fn a_body_left_out_for_another_reason_is_up_to_date() {
        // autorewritten
        let big = fixture::system(1, &fixture::layout_of(200_000));
        let doc = parse(&big).unwrap();
        let body = bko_holt::stick::without_layout(&doc, "system_too_big", 7).pretty();
        let mut fx = usb_holding(&body);
        fx.free = 120_000;
        let s = fx.the_stick();
        let at = fx.mount("/dev/sdc3", true).unwrap();
        let (o, expect) = write_at(&mut fx, &at, &s, &big, None).unwrap();
        assert_eq!(o.answer, Answer::UpToDate);
        assert_eq!(expect, Expect::File(body.into_bytes()), "what is there");
    }

    /// The machine's files on the stick: name, bytes.
    fn our_files(fx: &Fixture) -> BTreeMap<String, Vec<u8>> {
        fx.files("sdc")
            .into_iter()
            .filter_map(|(p, b)| Some((p.strip_prefix(&home())?[1..].to_string(), b)))
            .collect()
    }

    #[test]
    fn the_older_copies_make_room() {
        // autorewritten
        let big = |seq| fixture::system(seq, &fixture::layout_of(200_000));
        // It fits once system.prev.json is gone: the old one stays, as prev.
        let mut fx = usb();
        for seq in [1, 2] {
            update(&mut fx, &big(seq)).unwrap();
        }
        fx.free = 100_000;
        let o = update(&mut fx, &big(3)).unwrap();
        assert_eq!(o.answer, Answer::Whole);
        assert!(o.lines[0].contains("oldest copy (system.prev.json) is removed"));
        let f = our_files(&fx);
        assert_eq!(f.len(), 4);
        assert_eq!(f[SYSTEM], big(3).as_bytes());
        assert_eq!(f[PREV], big(2).as_bytes());
        assert_eq!(f[PREV_SUM], sample::sum(&big(2)).as_bytes());
        // It fits once the only copy is gone.
        let mut fx = usb();
        update(&mut fx, &big(1)).unwrap();
        fx.free = 50_000;
        let o = update(&mut fx, &big(2)).unwrap();
        assert_eq!(o.answer, Answer::Whole);
        assert!(o.lines[0].contains("(system.json) is removed"));
        let f = our_files(&fx);
        assert_eq!(f.len(), 2);
        assert_eq!(f[SYSTEM], big(2).as_bytes());
        assert_eq!(f[SUM], sample::sum(&big(2)).as_bytes());
    }

    #[test]
    fn without_room_the_layout_goes_then_the_copies() {
        // autorewritten
        // A layout too big for the room left: written without it.
        let mut fx = usb();
        let big = fixture::system(1, &fixture::layout_of(200_000));
        let doc = parse(&big).unwrap();
        fx.free = 120_000;
        let s = fx.the_stick();
        let at = fx.mount("/dev/sdc3", true).unwrap();
        let (o, expect) = write_at(&mut fx, &at, &s, &big, None).unwrap();
        fx.unmount().unwrap();
        assert_eq!((o.answer, o.sequence), (Answer::WithoutLayout, Some(1)));
        assert!(o.lines[0].contains("without its disk layout"));
        let body = bko_holt::stick::without_layout(&doc, "stick_full", big.len() as u64).pretty();
        let mut want = BTreeMap::from([
            (SYSTEM.to_string(), body.clone().into_bytes()),
            (SUM.to_string(), sample::sum(&body).into_bytes()),
        ]);
        assert_eq!(our_files(&fx), want);
        assert_eq!(expect, Expect::File(body.into_bytes()));
        // No room even for that: the older copies go, nothing written; the
        // restore logs stay.
        fx.put("sdc", &ours("restore-logs/x.log.gz"), b"log");
        want = BTreeMap::from([("restore-logs/x.log.gz".to_string(), b"log".to_vec())]);
        fx.free = 0;
        let s = fx.the_stick();
        let at = fx.mount("/dev/sdc3", true).unwrap();
        let next = fixture::system(2, &fixture::layout_of(200_000));
        let (o, expect) = write_at(&mut fx, &at, &s, &next, None).unwrap();
        fx.unmount().unwrap();
        assert_eq!((o.answer, o.sequence), (Answer::RemoveOld, Some(2)));
        assert_eq!((o.lines.len(), o.warnings.len()), (1, 0));
        assert!(o.lines[0].contains("removed from the stick"));
        assert_eq!(expect, Expect::Gone);
        assert_eq!(our_files(&fx), want);
    }

    #[test]
    fn an_older_backup_is_never_up_to_date() {
        // autorewritten
        // Only the new one's body fits.  The older backup there, whole or
        // without its layout, has its sum and is replaced all the same.
        let big = |seq| fixture::system(seq, &fixture::layout_of(200_000));
        let body = |text: &str| {
            let doc = parse(text).unwrap();
            bko_holt::stick::without_layout(&doc, "stick_full", text.len() as u64).pretty()
        };
        for old in [fixture::system(1, ""), body(&big(1))] {
            let mut fx = usb_holding(&old);
            fx.free = 120_000;
            let o = update(&mut fx, &big(2)).unwrap();
            assert_eq!(o.answer, Answer::WithoutLayout);
            let f = our_files(&fx);
            assert_eq!(f[SYSTEM], body(&big(2)).as_bytes());
            assert_eq!(f[PREV], old.as_bytes());
        }
    }

    #[test]
    fn the_whole_files_size_is_in_bytes() {
        // autorewritten
        // 100,000 letters of two bytes each: over the room in bytes only.
        let layout = fixture::layout_of(100_000).replace('x', "é");
        let text = fixture::system(1, &layout);
        assert!(text.chars().count() < 120_000 && text.len() > 200_000);
        let mut fx = usb();
        fx.free = 150_000;
        assert_eq!(
            update(&mut fx, &text).unwrap().answer,
            Answer::WithoutLayout
        );
    }

    #[test]
    fn the_room_is_counted_in_the_partitions_clusters() {
        // autorewritten
        // 50,000 bytes are plenty for a small file and its sum, but not in
        // clusters of 32 KiB: two files and a folder take three.
        for (sectors, answer) in [(1, Answer::Whole), (64, Answer::RemoveOld)] {
            let mut fx = usb();
            fx.free = 50_000;
            let mut boot = [0u8; 512];
            boot[12..14].copy_from_slice(&[2, sectors]);
            fx.tree.file("/dev/sdx3", boot);
            let mut s = fx.the_stick();
            s.config_dev = "/dev/sdx3".into();
            let at = fx.mount("/dev/sdc3", true).unwrap();
            let (o, _) = write_at(&mut fx, &at, &s, &fixture::system(1, ""), None).unwrap();
            assert_eq!(o.answer, answer, "{sectors} sectors a cluster");
        }
    }

    #[test]
    fn warnings_are_said_and_it_still_writes() {
        // autorewritten
        // Little room: the warning about it comes first, then the schemas',
        // then good.rs's.
        let mut fx = usb();
        fx.free = 1 << 20;
        let one = too_new(1);
        let o = update(&mut fx, &one).unwrap();
        assert_eq!(o.answer, Answer::Whole);
        assert_eq!(
            o.warnings,
            [
                "stick_room_short",
                "system_schema_unread",
                "dump_schema_unread",
                "zfs_features_unknown",
                "kernel_newer",
                "bcachefs_secure_boot"
            ]
        );
        assert_eq!(o.lines.len(), 6);
        for (line, words) in o.lines.iter().zip([
            "restore logs",
            "system.json schema",
            "dump schema",
            "raidz_expansion",
            "kernel 7.9.0-1-amd64",
            "Secure Boot",
        ]) {
            assert!(line.contains(words), "{words}: {line}");
        }
        assert_eq!(our_files(&fx)[SYSTEM], one.as_bytes());
        // The answer's own words come before them all.
        let mut fx = usb();
        fx.free = 120_000;
        let big = too_new(1).replace(
            "\"schema\": 9",
            &format!("\"pad\": \"{}\"", "x".repeat(200_000)),
        );
        let o = update(&mut fx, &big).unwrap();
        assert_eq!(o.answer, Answer::WithoutLayout);
        assert_eq!(o.lines.len(), o.warnings.len() + 1);
        assert!(o.lines[0].contains("without its disk layout"));
        assert_eq!(o.warnings[0], "stick_room_short");
    }

    #[test]
    fn check_says_what_differs() {
        // autorewritten
        let sj = format!(r#"{{"stick_id": "{}"}}"#, NEW_ID.to_uppercase());
        let m = |name: &str| format!("{MACHINES}/m/{name}");
        let t = dir_with(&[
            (STICK_JSON, &sj),
            (&m(SYSTEM), "{}"),
            (&m(SUM), &sample::sum("{}")),
        ]);
        let at = t.path();
        let file = Expect::File(b"{}".to_vec());
        check(at, "m", &file, NEW_ID).unwrap();
        check(at, "n", &Expect::Gone, NEW_ID).unwrap();
        let says = |folder: &str, expect: &Expect| check(at, folder, expect, NEW_ID).unwrap_err();
        let missing = Error::from_raw_os_error(2);
        assert_eq!(
            says("m", &Expect::Gone),
            "backotter/machines/m/system.json is still there"
        );
        assert_eq!(
            says("m", &Expect::File(b"[]".to_vec())),
            "backotter/machines/m/system.json isn't what was written"
        );
        assert_eq!(says("n", &file), format!("system.json: {missing}"));
        let sum = at.join(m(SUM));
        fs::write(&sum, sample::sum("[]")).unwrap();
        assert_eq!(
            says("m", &file),
            "system.json.sha256 doesn't match system.json"
        );
        fs::write(&sum, sample::sum("{}").replace("system", "other")).unwrap();
        assert_eq!(
            says("m", &file),
            "system.json.sha256 names other.json, not system.json"
        );
        fs::remove_file(&sum).unwrap();
        assert_eq!(says("m", &file), format!("system.json.sha256: {missing}"));
        // stick.json comes first: another ID, none, no JSON, no file.
        let e = check(at, "m", &Expect::Gone, STICK_B).unwrap_err();
        assert_eq!(
            e,
            format!("backotter/stick.json's stick_id isn't {STICK_B}")
        );
        for text in [r#"{"stick_id": null}"#, "{"] {
            fs::write(at.join(STICK_JSON), text).unwrap();
            assert_eq!(
                says("m", &Expect::Gone),
                format!("backotter/stick.json's stick_id isn't {NEW_ID}")
            );
        }
        fs::remove_file(at.join(STICK_JSON)).unwrap();
        assert_eq!(
            says("m", &Expect::Gone),
            format!("backotter/stick.json: {missing}")
        );
    }
}
