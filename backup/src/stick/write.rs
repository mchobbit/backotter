//! Writing one machine's system.json to a mounted config partition
//! (stick-config.md, "How it writes", "Room on the partition"): `Room`
//! filled from the folder, bko-holt's `stick_write` asked, and its
//! `write_steps` carried out in order; then (`check`) what was written read
//! back once the partition is mounted again read-only.
//!
//! Before anything is written: a leftover `system.json.new` (a write cut
//! off) is removed; a system.json in the machine's folder that names
//! another machine (`machine.install_id`), or one of the same repository
//! with a later `sequence`, refuses the stick; a stick already holding the
//! very bytes is left as it is.  `stick.json`'s `stick_id`, null until
//! then, is set first (`.new`, fsynced, renamed).  `settings.json`,
//! `README.txt`, `bin/`, the reports and every other machine's folder are
//! never written; the machine's `restore-logs/` are never touched.

use super::find::Stick;
use super::{Answer, MACHINES, Media, Outcome, REPORTS, STICK_JSON, ToWrite, failed, refused};
use crate::exit::{Exit, Stop};
use bko_holt::json::Value;
use bko_holt::stick::{Room, StickWrite, WriteStep};
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub const SYSTEM: &str = "system.json";
pub const SUM: &str = "system.json.sha256";
pub const PREV: &str = "system.prev.json";
pub const PREV_SUM: &str = "system.prev.json.sha256";
pub const NEW: &str = "system.json.new";
pub const LOGS: &str = "restore-logs";

/// What the stick should hold once written: this file, or no system.json.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    File(Vec<u8>),
    Gone,
}

fn size(p: &Path) -> Option<u64> {
    fs::symlink_metadata(p)
        .ok()
        .filter(fs::Metadata::is_file)
        .map(|m| m.len())
}

/// Whether NAME is one of bko-rescue's bug reports: `bko-report-`, a
/// `YYYYMMDD-HHMMSS` stamp, then `.txt` or `-UNREDACTED.txt` (its
/// `report_stamp` rule).
pub fn is_report(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("bko-report-") else {
        return false;
    };
    let (stamp, tail) = rest.split_at(rest.len().min(15));
    let b = stamp.as_bytes();
    b.len() == 15
        && b.iter().enumerate().all(|(i, c)| {
            if i == 8 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
        && (tail == ".txt" || tail == "-UNREDACTED.txt")
}

/// The partition mounted at AT's `Room` for FOLDER, its statvfs FREE
/// bytes and CLUSTER.
pub fn room(at: &Path, folder: &str, free: u64, cluster: u64) -> Room {
    let machines = at.join(MACHINES);
    let dir = machines.join(folder);
    let logs = dir.join(LOGS);
    let logs = logs.is_dir().then(|| {
        fs::read_dir(&logs)
            .map(|r| {
                r.flatten()
                    .filter_map(|e| size(&e.path()))
                    .collect::<Vec<u64>>()
            })
            .unwrap_or_default()
    });
    let others = fs::read_dir(&machines).is_ok_and(|r| {
        r.flatten().any(|e| {
            e.path().is_dir() && !e.file_name().to_string_lossy().eq_ignore_ascii_case(folder)
        })
    });
    let reports = fs::read_dir(at.join(REPORTS))
        .map(|r| {
            r.flatten()
                .filter(|e| is_report(&e.file_name().to_string_lossy()))
                .filter_map(|e| size(&e.path()))
                .collect()
        })
        .unwrap_or_default();
    Room {
        free,
        cluster,
        folder: dir.is_dir(),
        current: size(&dir.join(SYSTEM)),
        prev: size(&dir.join(PREV)),
        prev_sum: dir.join(PREV_SUM).exists(),
        logs,
        others,
        reports,
    }
}

/// A file's bytes written at P and fsynced.
fn put(p: &Path, b: &[u8]) -> std::io::Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(p)?;
    f.write_all(b)?;
    f.sync_all()
}

fn sync_dir(p: &Path) -> std::io::Result<()> {
    fs::File::open(p)?.sync_all()
}

fn gone(p: &Path) -> std::io::Result<()> {
    match fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The stick's `stick_id`: read from `stick.json` at AT, or, null there
/// (its first write), a new one written into it first.
///
/// # Errors
///
/// `stick.json` can't be read, isn't the stick's, or wasn't written.
pub fn stick_id(m: &mut dyn Media, at: &Path) -> Result<String, String> {
    let p = at.join(STICK_JSON);
    let text = fs::read_to_string(&p).map_err(|e| format!("{STICK_JSON}: {e}"))?;
    let mut v = bko_holt::json::parse(&text)
        .ok()
        .filter(|v| v.get_str("format") == Some("backotter-stick"))
        .ok_or_else(|| format!("{STICK_JSON} isn't a backotter-stick document"))?;
    if let Some(id) = v
        .get_str("stick_id")
        .filter(|i| crate::installid::is_uuid(i))
    {
        return Ok(id.to_ascii_lowercase());
    }
    let id = m.new_uuid()?;
    v.put("stick_id", id.as_str());
    let new = p.with_extension("json.new");
    put(&new, v.pretty().as_bytes())
        .and_then(|()| fs::rename(&new, &p))
        .and_then(|()| sync_dir(p.parent().unwrap_or(at)))
        .map_err(|e| format!("{STICK_JSON}'s stick_id couldn't be written: {e}"))?;
    Ok(id)
}

/// Why the system.json now in the machine's folder D refuses this write
/// of DOC: it names another machine, or it is a later backup of the same
/// repository.
fn other_machine(d: &Path, folder: &str, doc: &Value) -> Option<Stop> {
    let text = fs::read_to_string(d.join(SYSTEM)).ok()?;
    let there = bko_holt::json::parse(&text).ok()?;
    if let Some(id) = there.str_at(&["machine", "install_id"]) {
        if !id.eq_ignore_ascii_case(folder) {
            return Some(refused(
                "stick_other_machine",
                format!(
                    "the stick's folder {MACHINES}/{folder}/ holds the system.json of another machine (install ID {id}): it was copied or edited by hand; nothing was written (remove that folder from the stick to write this machine's)"
                ),
            ));
        }
    }
    let same = there.str_at(&["backup", "repository_id"]).is_some()
        && there.str_at(&["backup", "repository_id"]) == doc.str_at(&["backup", "repository_id"]);
    match (there.get_u64("sequence"), doc.get_u64("sequence")) {
        (Some(a), Some(b)) if same && a > b => Some(refused(
            "stick_newer",
            format!(
                "the stick holds this machine's backup {a} of the same repository, later than this one ({b}): another copy of this machine wrote it; nothing was written"
            ),
        )),
        _ => None,
    }
}

/// Carries out STEPS for the machine's folder D: NEW the bytes for
/// `system.json.new`.
fn steps(d: &Path, steps: &[WriteStep], new: &[u8]) -> std::io::Result<()> {
    let mut removed = false;
    for s in steps {
        match s {
            WriteStep::RemovePrev => {
                gone(&d.join(PREV))?;
                gone(&d.join(PREV_SUM))?;
            }
            WriteStep::RemoveOld => {
                for f in [SYSTEM, SUM, PREV, PREV_SUM, NEW] {
                    gone(&d.join(f))?;
                }
            }
            WriteStep::RemoveFolder => {
                // Only an empty folder goes: its restore-logs/ keep it.
                removed = d.is_dir() && fs::remove_dir(d).is_ok();
            }
            WriteStep::WriteNew => {
                fs::create_dir_all(d)?;
                put(&d.join(NEW), new)?;
            }
            WriteStep::PrevAside => {
                if d.join(SYSTEM).exists() {
                    fs::rename(d.join(SYSTEM), d.join(PREV))?;
                    if d.join(SUM).exists() {
                        fs::rename(d.join(SUM), d.join(PREV_SUM))?;
                    } else {
                        gone(&d.join(PREV_SUM))?;
                    }
                }
            }
            WriteStep::NewInPlace => fs::rename(d.join(NEW), d.join(SYSTEM))?,
            WriteStep::WriteSum => put(
                &d.join(SUM),
                format!("{}  {SYSTEM}\n", bko_holt::bytes::sha256_hex(new)).as_bytes(),
            )?,
            WriteStep::SyncDir => {
                if removed {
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
/// words.
fn warnings(s: &Stick, w: &StickWrite, doc: &Value) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&'static str, String)> = Vec::new();
    let written = match w {
        StickWrite::Whole { warnings, .. } => {
            out.extend(warnings.iter().map(|x| (x.code, x.text.clone())));
            Some(doc.clone())
        }
        StickWrite::WithoutLayout { body, warnings, .. } => {
            out.extend(warnings.iter().map(|x| (x.code, x.text.clone())));
            bko_holt::json::parse(body).ok()
        }
        StickWrite::RemoveOld { .. } => None,
    };
    if let Some(v) = written {
        out.extend(
            bko_holt::stick::schema_warnings(&s.marker, &v)
                .into_iter()
                .map(|x| (x.code, x.text)),
        );
        out.extend(super::good::warnings(&s.marker_doc, &v));
    }
    out
}

/// Writes W to the partition mounted at AT of stick S, as the module
/// says; the outcome, and what `check` should then find.
///
/// # Errors
///
/// Refused (3): another machine's folder, or a later backup there.
/// Failed (1): stopped before writing; a read or write failed.
pub fn write(
    m: &mut dyn Media,
    at: &Path,
    s: &Stick,
    w: &ToWrite<'_>,
    stop: Option<&AtomicBool>,
) -> Result<(Outcome, Expect), Stop> {
    let words = s.words();
    let fail = |e: std::io::Error| failed("stick_write_failed", format!("{words}: {e}"));
    let dir = at.join(MACHINES).join(w.folder);
    if let Some(no) = other_machine(&dir, w.folder, w.doc) {
        return Err(no);
    }
    // A write cut off leaves system.json.new: "Room" is measured without it.
    gone(&dir.join(NEW)).map_err(fail)?;
    let (Some(free), Some(cluster)) = (m.free(at), super::cluster(m.sys(), &s.config_dev)) else {
        return Err(failed(
            "stick_write_failed",
            format!("{words}: the config partition's free space or cluster size can't be read"),
        ));
    };
    let now = room(at, w.folder, free, cluster);
    let len = w.text.len() as u64;
    let answer = bko_holt::stick::stick_write(&s.marker, w.doc, len, &now);
    let (kind, new, text, removes) = match &answer {
        StickWrite::Whole {
            remove_old,
            remove_prev,
            text,
            ..
        } => (
            Answer::Whole,
            w.text.as_bytes().to_vec(),
            text.clone(),
            *remove_old || *remove_prev,
        ),
        StickWrite::WithoutLayout {
            body,
            text,
            remove_old,
            ..
        } => (
            Answer::WithoutLayout,
            body.as_bytes().to_vec(),
            text.clone(),
            *remove_old,
        ),
        StickWrite::RemoveOld { text, .. } => (Answer::RemoveOld, Vec::new(), text.clone(), true),
    };
    let warned = warnings(s, &answer, w.doc);
    if stop.is_some_and(|f| f.load(Ordering::SeqCst)) {
        return Err(Stop::new(
            Exit::Failed,
            "interrupted",
            format!("{words}: stopped before the stick was written: nothing was written"),
        ));
    }
    let id = stick_id(m, at).map_err(|e| failed("stick_write_failed", format!("{words}: {e}")))?;
    let same = !removes
        && fs::read(dir.join(SYSTEM)).is_ok_and(|b| b == new)
        && fs::read(dir.join(SUM))
            .is_ok_and(|sum| bko_holt::stick::checksum_ok(&sum, &new) == Ok(true));
    let kind = if same {
        Answer::UpToDate
    } else {
        steps(&dir, bko_holt::stick::write_steps(&answer), &new).map_err(fail)?;
        kind
    };
    let mut lines: Vec<String> = Vec::new();
    if !text.is_empty() {
        lines.push(text);
    }
    lines.extend(warned.iter().map(|(_, t)| t.clone()));
    let expect = if kind == Answer::RemoveOld {
        Expect::Gone
    } else {
        Expect::File(new)
    };
    Ok((
        Outcome {
            stick: words.clone(),
            stick_id: id,
            answer: kind,
            sequence: w.doc.get_u64("sequence"),
            lines,
            warnings: warned.into_iter().map(|(c, _)| c.to_string()).collect(),
        },
        expect,
    ))
}

/// What the partition mounted (read-only) at AT holds for FOLDER is what
/// was written: EXPECT's bytes and a `.sha256` that matches them, or no
/// system.json; and `stick.json`'s `stick_id` is ID.
///
/// # Errors
///
/// What differs, in words.
pub fn check(at: &Path, folder: &str, expect: &Expect, id: &str) -> Result<(), String> {
    let d = at.join(MACHINES).join(folder);
    let sj = fs::read_to_string(at.join(STICK_JSON)).map_err(|e| format!("{STICK_JSON}: {e}"))?;
    let got = bko_holt::json::parse(&sj)
        .ok()
        .and_then(|v| v.get_str("stick_id").map(str::to_ascii_lowercase));
    if got.as_deref() != Some(id) {
        return Err(format!("{STICK_JSON}'s stick_id isn't {id}"));
    }
    match expect {
        Expect::Gone => {
            if d.join(SYSTEM).exists() {
                return Err(format!("{MACHINES}/{folder}/{SYSTEM} is still there"));
            }
        }
        Expect::File(b) => {
            let body = fs::read(d.join(SYSTEM)).map_err(|e| format!("{SYSTEM}: {e}"))?;
            if body != *b {
                return Err(format!(
                    "{MACHINES}/{folder}/{SYSTEM} isn't what was written"
                ));
            }
            let sum = fs::read(d.join(SUM)).map_err(|e| format!("{SUM}: {e}"))?;
            match bko_holt::stick::checksum_ok(&sum, &body) {
                Ok(true) => {}
                Ok(false) => return Err(format!("{SUM} doesn't match {SYSTEM}")),
                Err(e) => return Err(format!("{SUM} {e}")),
            }
        }
    }
    Ok(())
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
