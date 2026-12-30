//! The layout file that every `bko-holt load` of this session reads: the old
//! disks' layout, found once for the chosen snapshot and written into the
//! session's directory (0700); and the LUKS2 headers that go with it.
//!
//! # Which layout
//!
//! 1. The snapshot's own (holt-json.md's open question 15, approved
//!    2026-11-26; stick-config.md's "Which copy wins", step 2): the backup
//!    keeps `/.bko-holt/system.json`, and that alone is sure to be the layout
//!    of the backup restored.  `bko-holt snapshot-layout OUT --repo URL
//!    --password-file FILE --snapshot ID [--install-id ID] --json` reads it
//!    once the password is in and the snapshot chosen, checks it as `stick
//!    --copy` checks the stick's, and that it is the chosen machine's, and
//!    writes its `layout` to OUT.
//! 2. The stick's copy (open question 8, approved 2026-11-26): `bko-holt stick
//!    --copy INSTALL_ID OUT --json` writes the `layout` of the chosen
//!    machine's system.json.  That is some backup's, the newest one the stick
//!    was plugged in for, so it serves only a snapshot that holds none
//!    (`no_system_json`: from before the backup tool kept one), or a bko-holt
//!    whose api document doesn't list `snapshot_layout`.  Any other failure of
//!    step 1 is a problem screen, never this fallback.
//!
//! Not every snapshot without a layout is from before (open question 22,
//! approved 2026-11-26).  The backup tool tags one whose read-back failed
//! `bko-unchecked`, and the stick's system.json says since when the machine's
//! backups hold their own (`layouts_since`).  A snapshot so tagged, or made at
//! or after that time, should hold one: a problem screen says that it is
//! missing, and the stick's copy, some other backup's, isn't used.
//!
//! A typed address has no system.json on the stick: only step 1, with no
//! install ID, and a screen says so when that gives none.  An old stick's
//! snapshot has neither: its folder saved the layout (`App::old_layout`).
//!
//! # What Disks says of it (rescue-screens.md, Snapshot)
//!
//! - The snapshot's own, when the stick's copy (put in a second file, compared
//!   as JSON and wiped) is another layout: that they differ, and that the
//!   backup's is used.
//! - The stick's copy, for a snapshot that holds none: so, and when that copy
//!   was written (stick-config.md's "Which copy wins", step 3).
//! - The same from a bko-holt that may have dropped `layouts_since` (open
//!   question 32): also that the backup may have been made since then.
//! - The one an old stick's folder saved: so, and when it was saved.
//! - Nothing for a layout from a bko-holt that can't ask, or a typed address.
//!
//! # The stick's copy
//!
//! bko-holt finds the config partition as `stick --json` did, checks the
//! machine's system.json against its `.sha256`, and writes the dump it carries
//! to OUT, a new 0600 file: parsed from the bytes it checked, with no second
//! read, and printed as dump prints it.  So bko-rescue mounts nothing and
//! reads no FAT (D11), and load reads the JSON whose checksum was checked.
//! bko-holt's refusal (no layout in system.json, a checksum gone bad since, a
//! layout load won't take) is shown in its words on the Disks screen.
//!
//! # The LUKS2 headers
//!
//! A layout may keep LUKS2 headers (`dump --keep-luks-header`, Ubuntu Core's
//! encryption always: `luks_headers` in bko-holt's answer counts them), whose
//! files the backup holds (open question 12, approved 2026-11-26).  Once the
//! password is in and the snapshot chosen, before the first plan, `bko-holt
//! luks-headers LAYOUT DIR --repo URL --password-file FILE --snapshot ID
//! --json` fetches them into DIR, `h` in the session's directory: bko-holt
//! makes it 0700, each header 0600, and checks each against the size and
//! SHA-256 in the layout (the snapshot's own, so its headers match).  Every
//! load then gets `--luks-header-dir DIR`.  When another snapshot is chosen,
//! its layout is found and its headers are fetched; the session's end wipes
//! them with the rest (they are key material).

use std::path::{Path, PathBuf};

use super::holt_args::HoltCmd;
use super::strings as s;
use super::sys;
use super::time::{self, Zone};
use super::{document, raw_lines, same_version, wait, App, Go, Problem};
use crate::json::{self, Value};
use crate::text::{cap, Clean};
use crate::ui::Ui;

/// The layout file, in the session's directory.
pub const NAME: &str = "layout.json";

/// The stick's copy, there only while it is compared with the snapshot's own.
const STICK_NAME: &str = "stick-layout.json";

/// The headers' directory, in the session's.
pub const HEADERS_DIR: &str = "h";

/// The `bko-holt-stick-copy` schema read.
pub const COPY_SCHEMA: u64 = 1;

/// The `bko-holt-luks-headers` schema read.
pub const HEADERS_SCHEMA: u64 = 1;

/// The `bko-holt-snapshot-layout` schema read.
pub const SNAP_SCHEMA: u64 = 1;

/// How long reading a snapshot's system.json may take: one file, a dump
/// inside, but the archiver first loads the repository's index, which a
/// big repository over a slow link takes minutes for (load's own restore
/// has no cap).  The gauge's Back stops it before then.
pub const SNAP_MS: u64 = 1_800_000;

/// How long fetching the headers may take: two Ubuntu Core headers are
/// 13 MiB, a big keyslots area 128 MiB each, over the network.
pub const HEADERS_MS: u64 = 600_000;

/// The most an old stick's saved layout may be (a dump of many disks is
/// well under 1 MiB).
pub const OLD_LAYOUT_MAX: usize = 16 * 1024 * 1024;

/// Why there is no layout file, for the Disks screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoLayout {
    /// What happened, in words.
    pub what: String,
    /// bko-holt said that the machine's system.json on the stick carries none
    /// (`no_layout`: none written, or left out by the backup tool for the
    /// stick's room, holt-json.md's open question 16).  Disks has its own
    /// words for that.
    pub none_on_stick: bool,
    /// The snapshot was asked for its own, and holds none (`no_system_json`).
    pub none_in_backup: bool,
}

impl NoLayout {
    fn said(what: &str) -> NoLayout {
        NoLayout { what: what.to_string(), none_on_stick: false, none_in_backup: false }
    }
}

/// Why `App::layout_file` gives none.
#[derive(Debug)]
pub(crate) enum LayoutErr {
    /// There is no layout: Disks shows why.
    None(NoLayout),
    /// Where to go: a problem screen was shown, or a gauge left.
    Go(Go),
}

/// What came of asking the snapshot for its own layout.
enum Own {
    /// Written: the layout file.
    Written(PathBuf),
    /// It holds none (`no_system_json`), and needn't.
    NoneThere,
    /// Not asked: a bko-holt that can't, or nothing to ask with.
    NotAsked,
}

/// An install ID as bko-holt names a machine: a UUID's shape, so nothing
/// else ever reaches its argument list.
pub fn install_id_ok(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
}

/// `YYYYMMDD-HHMMSS` (UTC) as seconds since 1970; None when it is no time.
/// scan.rs passes on stamps of that shape only, so the `-` isn't looked at.
fn stamp_time(stamp: &str) -> Option<i64> {
    // autorewritten
    fn part<T: std::str::FromStr>(stamp: &str, at: std::ops::Range<usize>) -> Option<T> {
        stamp.get(at)?.parse().ok()
    }
    let (year, month, day): (i64, u32, u32) = (part(stamp, 0..4)?, part(stamp, 4..6)?, part(stamp, 6..8)?);
    let (hour, min, sec): (i64, i64, i64) = (part(stamp, 9..11)?, part(stamp, 11..13)?, part(stamp, 13..15)?);
    // Second 60 is a leap second.
    let is_time =
        stamp.len() == 15 && (1..=12).contains(&month) && (1..=31).contains(&day) && hour <= 23 && min <= 59 && sec <= 60;
    is_time.then(|| time::days_from_civil(year, month, day) * 86_400 + hour * 3600 + min * 60 + sec)
}

/// The JSON in a file's bytes.
fn json_in(bytes: &[u8]) -> Option<Value> {
    json::parse(std::str::from_utf8(bytes).ok()?).ok()
}

/// How long the plain file at PATH is.  None: there is nothing, or something
/// else, a link too.
fn plain_size(path: &Path) -> Option<u64> {
    std::fs::symlink_metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// Whether bko-holt's answer V is about the machine ID (a UUID: in either
/// case).
fn is_of_machine(v: &Value, id: &str) -> bool {
    v.get_str("install_id").is_some_and(|said| said.eq_ignore_ascii_case(id))
}

/// How many LUKS2 headers are kept by the layout that bko-holt's answer V is
/// about.  A bko-holt from before open question 12 doesn't say: it refused a
/// layout that kept any.
fn headers_kept(v: &Value) -> u64 {
    v.get_u64("luks_headers").unwrap_or(0)
}

/// Whether the document V names COUNT headers, each a plain file in DIR.
fn headers_there(v: &Value, dir: &Path, count: u64) -> bool {
    let is_there = |row: &Value| {
        let name = row.get_str("file").unwrap_or("");
        let file = dir.join(name);
        let in_dir = !name.is_empty() && !name.starts_with('.') && !name.contains('/');
        in_dir && row.get_str("path") == file.to_str() && plain_size(&file).is_some_and(|size| row.get_u64("bytes") == Some(size))
    };
    let rows = v.arr_at(&["headers"]);
    rows.len() as u64 == count && rows.iter().all(is_there)
}

/// Whether RUN's standard output is bko-holt's refusal CODE.
fn is_refusal(run: &sys::Output, code: &str) -> bool {
    let doc = std::str::from_utf8(&run.stdout).ok().and_then(|text| json::parse(text.trim()).ok());
    doc.is_some_and(|v| v.get_str("format") == Some("bko-holt-error") && v.get_str("code") == Some(code))
}

/// A bko-holt command that writes into the session's directory, and says in
/// a document what it wrote.
struct Writer {
    /// What its refusals begin with.
    prefix: &'static str,
    /// Its document's format and schema.
    format: &'static str,
    schema: u64,
}

/// Why what a `Writer` was to write can't be used.
enum Unusable {
    /// It says that it wrote it, but it failed all the same, or what it says
    /// isn't what was asked for, or isn't what is there.
    NotAsSaid,
    /// It refused, or its answer is no answer: why, without its prefix (the
    /// screen's words before it name bko-holt already).
    Refused(String),
}

/// What the user sees while bko-holt reads the backup, and for how long.
struct Gauge {
    title: &'static str,
    text: &'static str,
    /// bko-holt is killed after this long.
    timeout_ms: u64,
}

/// A problem screen of this file, all but what happened.  They are all on
/// Disks and offer no fix, and Back leaves Disks.
struct ProblemWords {
    code: &'static str,
    title: &'static str,
    why: &'static str,
    todo: &'static str,
    /// Try again is offered.
    again: bool,
}

impl App {
    /// Run COMMAND, which reads the backup, under GAUGE.  None: there is no
    /// bko-holt to run.  Err is where to go: the gauge was left, or this
    /// bko-holt lacks a flag that COMMAND needs (its problem screen shown).
    ///
    /// WIPE wipes what COMMAND writes: first, and again when the gauge was
    /// left, as bko-holt (and the archiver, in its group) was then killed
    /// before its own undo.  One that took too long was killed so too, but its
    /// run is returned: `answer` finds it unusable, and the caller wipes.
    fn run_on_backup(
        &mut self,
        ui: &mut dyn Ui,
        command: &HoltCmd,
        gauge: Gauge,
        wipe: impl Fn(),
    ) -> Result<Option<sys::Output>, Go> {
        // autorewritten
        wipe();
        if let Some(feature) = self.holt_lack(command) {
            return Err(self.problem(ui, Problem::holt_lacks(s::SCR_DISKS, feature)));
        }
        let Some(mut cmd) = self.holt_cmd(command) else { return Ok(None) };
        cmd.timeout_ms = gauge.timeout_ms;
        self.run_job(ui, s::SCR_DISKS, gauge.title, Clean::ours(gauge.text), cmd).map(Some).inspect_err(|_| wipe())
    }

    /// The document that RUN, one of WRITER's, printed, if the run went well and
    /// AS_SAID finds in the document what was asked for, and on disk what it
    /// says.  With an Err, what was written is still to be wiped.
    fn answer(&self, writer: &Writer, run: &sys::Output, as_said: impl FnOnce(&Value) -> bool) -> Result<Value, Unusable> {
        let doc = document(run, writer.format).and_then(|v| same_version(v, writer.schema, self.version.as_deref()));
        match doc {
            Ok(v) if run.code == Some(0) && as_said(&v) => Ok(v),
            Ok(_) => Err(Unusable::NotAsSaid),
            Err(why) => Err(Unusable::Refused(why.strip_prefix(writer.prefix).unwrap_or(&why).to_string())),
        }
    }

    /// The same for a layout written to OUT: a plain file of the size said, and
    /// ASKED_FOR finds that it is the layout asked for.
    fn layout_answer(
        &self,
        writer: &Writer,
        run: &sys::Output,
        out: &Path,
        asked_for: impl FnOnce(&Value) -> bool,
    ) -> Result<Value, Unusable> {
        let size = plain_size(out);
        self.answer(writer, run, |v| asked_for(v) && size.is_some_and(|size| v.get_u64("bytes") == Some(size)))
    }

    /// FILE is the chosen snapshot's layout from now on, and keeps HEADERS
    /// LUKS2 headers.  OWN: the snapshot itself held it.
    fn use_layout(&mut self, file: &Path, headers: u64, own: bool) {
        self.layout = Some(file.to_path_buf());
        self.layout_headers = headers;
        self.layout_for = self.snap.clone();
        self.layout_own = own;
    }

    /// The problem screen of WORDS, with WHAT happened, until the user picks a
    /// way on.
    fn layout_problem(&mut self, ui: &mut dyn Ui, words: ProblemWords, what: String) -> Go {
        // autorewritten
        let p = Problem {
            code: words.code,
            screen: s::SCR_DISKS,
            title: words.title.to_string(),
            what,
            why: words.why.to_string(),
            todo: words.todo.to_string(),
            fixes: Vec::new(),
            again: words.again,
            back: Some(Go::Back),
        };
        self.problem(ui, p)
    }
}

impl App {
    /// The layout file wiped, and all that was known of it forgotten.
    pub(crate) fn forget_layout(&mut self) {
        if let Some(p) = self.layout.take() {
            sys::wipe_file(&p);
        }
        self.layout_headers = 0;
        self.layout_for = None;
        self.layout_own = false;
        self.layout_none_in_backup = false;
        self.layout_note = None;
    }

    /// The layout file for the chosen snapshot: found the first time, then
    /// the same file.
    pub(crate) fn layout_file(&mut self, ui: &mut dyn Ui) -> Result<PathBuf, LayoutErr> {
        // autorewritten
        if let Some(p) = self.layout.as_ref().filter(|p| p.is_file() && self.layout_for == self.snap) {
            return Ok(p.clone());
        }
        self.forget_headers();
        self.forget_layout();
        // An old stick's snapshot, in its old folder or one moved to the one
        // layout: the layout saved with it.
        if self.snap_from_old_folder() {
            return self.old_layout().map_err(LayoutErr::None);
        }
        match self.snapshot_layout(ui).map_err(LayoutErr::Go)? {
            Own::Written(p) => {
                if self.differs_from_stick(&p) {
                    self.layout_note = Some(s::LAYOUT_DIFFERS.to_string());
                }
                Ok(p)
            }
            Own::NoneThere => {
                let p = self.stick_layout(true).map_err(LayoutErr::None)?;
                self.layout_none_in_backup = true;
                self.layout_note = self.stick_copy_note();
                Ok(p)
            }
            Own::NotAsked => self.stick_layout(false).map_err(LayoutErr::None),
        }
    }

    /// What Disks says of the stick's copy, used for a backup that holds no
    /// layout.
    ///
    /// The backup may be one made since `layouts_since` that lost its own.
    /// Only a bko-holt that passes that time on can tell (open question 32):
    /// one that lists `layouts_since`, or that gave the machine's row the
    /// member, even null (from 26a79e4a).
    fn stick_copy_note(&self) -> Option<String> {
        let m = self.chosen()?;
        let written = self.machine_when(m);
        let can_tell = self.holt_since || m.layouts_since_sent;
        Some(if can_tell { s::layout_from_stick(&written) } else { s::layout_from_stick_unsure(&written) })
    }

    /// The layout an old stick's folder saved for the chosen snapshot (scan.rs;
    /// bko-stick-restore's choice): the newest of its `layouts/STAMP.json`
    /// saved no later than the snapshot, else its `layout.json`.  Its
    /// snapshots are of `/mnt/bko-src` and carry none of their own, and
    /// their `/mnt/bko-src/.bko-holt/system.json` is the installed
    /// system's, never asked.  Copied into the session's directory: the
    /// folder is only read.
    fn old_layout(&mut self) -> Result<PathBuf, NoLayout> {
        // autorewritten
        let none = || NoLayout::said(s::LAYOUT_OLD_NONE);
        let unreadable = || NoLayout::said(s::LAYOUT_OLD_UNREADABLE);
        let folder = self.store_found().ok_or_else(none)?;
        let snap = self.snaps.iter().find(|x| Some(&x.id) == self.snap.as_ref()).ok_or_else(none)?;
        let saved = folder.old_layout_for(&time::stamp(snap.time)).ok_or_else(none)?;
        // `layout.json` has no stamp: when it was saved isn't known.
        let stamp = folder.layouts.iter().find(|l| l.path == saved).map(|l| l.stamp.as_str());
        let when = stamp.and_then(stamp_time).map(|t| Zone::Utc.show(t, 0));

        let bytes = self.sys.read(Path::new(saved), OLD_LAYOUT_MAX).ok_or_else(unreadable)?;
        let layout = json_in(&bytes).ok_or_else(unreadable)?;
        let headers = layout.arr_at(&["storage", "luks_headers"]).len();
        let out = self.session.bytes_file(NAME, &bytes).map_err(|_| unreadable())?;
        self.use_layout(&out, headers as u64, false);
        self.layout_note = Some(s::layout_from_old(when.as_deref()));
        Ok(out)
    }
}

const SNAPSHOT_LAYOUT: Writer =
    Writer { prefix: "bko-holt snapshot-layout: ", format: "bko-holt-snapshot-layout", schema: SNAP_SCHEMA };

/// The snapshot's layout couldn't be had.
const SNAPSHOT_LAYOUT_FAILED: ProblemWords = ProblemWords {
    code: "snapshot_layout_failed",
    title: s::SNAP_LAYOUT_FAILED_TITLE,
    why: s::SNAP_LAYOUT_FAILED_WHY,
    todo: s::SNAP_LAYOUT_FAILED_TODO,
    again: true,
};

/// The snapshot holds no layout, though it should.  Trying again would say
/// the same.
const LAYOUT_MISSING: ProblemWords = ProblemWords {
    code: "layout_missing",
    title: s::LAYOUT_MISSING_TITLE,
    why: s::LAYOUT_MISSING_WHY,
    todo: s::LAYOUT_MISSING_TODO,
    again: false,
};

impl App {
    /// The chosen snapshot's own layout (open question 15).  Err is where to
    /// go: a problem screen was shown, or the gauge left.
    fn snapshot_layout(&mut self, ui: &mut dyn Ui) -> Result<Own, Go> {
        // autorewritten
        let (Some(t), Some(password), Some(snap)) = (self.target(), self.password.clone(), self.snap.clone()) else {
            return Ok(Own::NotAsked);
        };
        let id = self.chosen().map(|m| m.install_id.clone());
        // With a bad ID it isn't asked either: the stick's copy then says so in
        // our own words (LAYOUT_NO_ID), not as bko-holt's answer.
        if !self.snapshot_layouts || id.as_deref().is_some_and(|id| !install_id_ok(id)) {
            return Ok(Own::NotAsked);
        }
        let out = self.session.path(NAME);
        let wipe = || sys::wipe_file(&out);
        let url = &t.place.url;
        let (login, key) = (self.repo_file_for(url), self.ssh_key_for(url));
        let command = HoltCmd::SnapshotLayout {
            out: &out,
            repo: url,
            repo_file: login.as_deref(),
            password_file: &password,
            ssh_key: key.as_deref(),
            snapshot: &snap,
            install_id: id.as_deref(),
        };
        let gauge = Gauge { title: s::SNAP_LAYOUT_TITLE, text: s::SNAP_LAYOUT_TEXT, timeout_ms: SNAP_MS };
        // An Err never becomes the stick's copy: this backup's own was asked
        // for.
        let Some(run) = self.run_on_backup(ui, &command, gauge, wipe)? else { return Ok(Own::NotAsked) };
        let asked_for =
            |v: &Value| v.get_str("snapshot") == Some(snap.as_str()) && id.as_deref().is_none_or(|id| is_of_machine(v, id));
        let why = match self.layout_answer(&SNAPSHOT_LAYOUT, &run, &out, asked_for) {
            Ok(v) => {
                self.use_layout(&out, headers_kept(&v), true);
                return Ok(Own::Written(out));
            }
            Err(why) => why,
        };
        wipe();
        match why {
            Unusable::Refused(_) if is_refusal(&run, "no_system_json") => {
                // DECISION(snapshot-without-layout): a recent backup that lacks its own layout is a
                // problem screen; an old one gets the stick's copy. Alternative: always offer the
                // stick's copy, with a warning. User, 2026-11-26.
                match self.layout_missing(&snap) {
                    Some(what) => Err(self.layout_problem(ui, LAYOUT_MISSING, what)),
                    None => Ok(Own::NoneThere),
                }
            }
            Unusable::Refused(why) => Err(self.snapshot_layout_failed(ui, &why)),
            Unusable::NotAsSaid => Err(self.snapshot_layout_failed(ui, s::SNAP_LAYOUT_NOT_WRITTEN)),
        }
    }

    fn snapshot_layout_failed(&mut self, ui: &mut dyn Ui, why: &str) -> Go {
        let what = s::snap_layout_failed(Clean::line(why, cap::PROBLEM).as_str());
        self.layout_problem(ui, SNAPSHOT_LAYOUT_FAILED, what)
    }

    /// Why the snapshot SNAP, which holds no system.json, should have held
    /// one (open question 22): it is tagged `bko-unchecked`, or it is at or
    /// after the chosen machine's `layouts_since`.  None: a backup from
    /// before, which the stick's copy serves.  A snapshot not in the list
    /// is judged by neither.
    pub(crate) fn layout_missing(&self, snap: &str) -> Option<String> {
        // autorewritten
        let backup = self.snaps.iter().find(|x| x.id == snap)?;
        if backup.unchecked() {
            return Some(s::LAYOUT_MISSING_UNCHECKED.to_string());
        }
        let m = self.chosen()?;
        let since = m.layouts_since_secs()?;
        if backup.time < since {
            return None;
        }
        let when = if since == i64::MIN {
            // `layouts_since_secs` for one that it can't read.
            "a time this stick can't read".to_string()
        } else {
            match self.zone_of(m) {
                // The machine's zone isn't known.
                Zone::Offset => Zone::Utc.show(since, 0),
                zone => zone.show(since, 0),
            }
        };
        Some(s::layout_missing_since(&when))
    }
}

const STICK_COPY: Writer = Writer { prefix: "bko-holt stick --copy: ", format: "bko-holt-stick-copy", schema: COPY_SCHEMA };

impl App {
    /// Whether the stick holds a copy of the chosen machine's layout, and it
    /// is another layout than the one in the file OWN (compared as JSON).
    /// No machine, no copy, a refusal: false, nothing to say.
    fn differs_from_stick(&mut self, own: &Path) -> bool {
        // autorewritten
        let Some(id) = self.chosen().map(|m| m.install_id.clone()).filter(|id| install_id_ok(id)) else { return false };
        let out = self.session.path(STICK_NAME);
        let Some((_, answer)) = self.copy_off_stick(&id, &out) else { return false };
        let theirs = answer.ok().and_then(|_| std::fs::read(&out).ok());
        sys::wipe_file(&out);
        let ours = std::fs::read(own).ok();
        let (Some(theirs), Some(ours)) = (theirs, ours) else { return false };
        match (json_in(&theirs), json_in(&ours)) {
            (Some(theirs), Some(ours)) => theirs != ours,
            // One isn't JSON: byte by byte.
            _ => theirs != ours,
        }
    }

    /// The stick's copy of the chosen machine's layout, as the layout file.
    /// ASKED: the snapshot was asked for its own first, and holds none.
    fn stick_layout(&mut self, asked: bool) -> Result<PathBuf, NoLayout> {
        // autorewritten
        let none = |what: &str| NoLayout { none_in_backup: asked, ..NoLayout::said(what) };
        let Some(id) = self.chosen().map(|m| m.install_id.clone()) else {
            return Err(none(if asked { s::LAYOUT_NONE_TYPED_IN_BACKUP } else { s::LAYOUT_NONE_TYPED }));
        };
        if !install_id_ok(&id) {
            return Err(none(s::LAYOUT_NO_ID));
        }
        let out = self.session.path(NAME);
        let (run, answer) = self.copy_off_stick(&id, &out).ok_or_else(|| none(s::LAYOUT_NO_HOLT))?;
        self.raw = raw_lines(&run);
        let why = match answer {
            Ok(v) => {
                self.use_layout(&out, headers_kept(&v), false);
                return Ok(out);
            }
            Err(Unusable::NotAsSaid) => none(s::LAYOUT_NOT_WRITTEN),
            Err(Unusable::Refused(why)) => {
                NoLayout { none_on_stick: is_refusal(&run, "no_layout"), ..none(&s::layout_refused(&why)) }
            }
        };
        sys::wipe_file(&out);
        Err(why)
    }

    /// Have bko-holt copy the machine ID's layout off the stick to OUT, wiped
    /// first: the run, and its document if OUT is as that says.  None: there is
    /// no bko-holt.
    fn copy_off_stick(&mut self, id: &str, out: &Path) -> Option<(sys::Output, Result<Value, Unusable>)> {
        sys::wipe_file(out);
        let cmd = self.holt_cmd(&HoltCmd::StickCopy { install_id: id, out })?;
        let run = wait(self.sys.start(cmd), &mut *self.sys);
        let answer = self.layout_answer(&STICK_COPY, &run, out, |v| is_of_machine(v, id));
        Some((run, answer))
    }
}

const LUKS_HEADERS: Writer =
    Writer { prefix: "bko-holt luks-headers: ", format: "bko-holt-luks-headers", schema: HEADERS_SCHEMA };

impl App {
    /// The headers' directory gone, its files zeroed first.
    pub(crate) fn forget_headers(&mut self) {
        if let Some((dir, _)) = self.headers.take() {
            sys::wipe_dir(&dir);
        }
    }

    /// The directory of the LUKS2 headers the layout kept, fetched from
    /// the chosen snapshot the first time (None: it kept none).  Err is
    /// where to go: a problem screen was shown, or the gauge left.
    pub(crate) fn header_dir(&mut self, ui: &mut dyn Ui) -> Result<Option<PathBuf>, Go> {
        // autorewritten
        if self.layout_headers == 0 {
            return Ok(None);
        }
        // An old stick's snapshot is of /mnt/bko-src: no headers in it
        // (bko-stick-restore refuses the same), whatever folder it is in.
        if self.snap_from_old_folder() || self.snap_elsewhere().is_some() {
            return Err(self.headers_failed(ui, s::LAYOUT_OLD_HEADERS, s::HEADERS_FAILED_TODO));
        }
        if let Some((dir, _)) = self.headers.as_ref().filter(|(dir, from)| *from == self.snap && dir.is_dir()) {
            return Ok(Some(dir.clone()));
        }
        self.forget_headers();
        let (Some(layout), Some(t), Some(password)) = (self.layout.clone(), self.target(), self.password.clone()) else {
            return Err(self.headers_failed(ui, s::HEADERS_NO_REPO, s::HEADERS_FAILED_TODO));
        };
        let dir = self.session.path(HEADERS_DIR);
        let wipe = || sys::wipe_dir(&dir);
        let snap = self.snap.clone();
        let url = &t.place.url;
        let (login, key) = (self.repo_file_for(url), self.ssh_key_for(url));
        let command = HoltCmd::LuksHeaders {
            layout: &layout,
            dir: &dir,
            repo: url,
            repo_file: login.as_deref(),
            password_file: &password,
            ssh_key: key.as_deref(),
            snapshot: snap.as_deref(),
        };
        let gauge = Gauge { title: s::HEADERS_TITLE, text: s::HEADERS_TEXT, timeout_ms: HEADERS_MS };
        let Some(run) = self.run_on_backup(ui, &command, gauge, wipe)? else { return Err(Go::Back) };
        let as_said = |v: &Value| v.get_str("dir") == dir.to_str() && headers_there(v, &dir, self.layout_headers);
        let why = match self.answer(&LUKS_HEADERS, &run, as_said) {
            Ok(_) => {
                self.headers = Some((dir.clone(), snap));
                return Ok(Some(dir));
            }
            Err(why) => why,
        };
        wipe();
        Err(match why {
            Unusable::NotAsSaid => self.headers_failed(ui, s::HEADERS_NOT_WRITTEN, s::HEADERS_FAILED_TODO),
            Unusable::Refused(why) => {
                let todo = if is_refusal(&run, "header_mismatch") { self.mismatch_todo() } else { s::HEADERS_FAILED_TODO };
                self.headers_failed(ui, &why, todo)
            }
        })
    }

    /// What to do when bko-holt says `header_mismatch`: the headers are of
    /// another snapshot than the layout.  The stick's copy is another backup's
    /// (open question 15): it was used as this backup holds none of its own, or
    /// as it couldn't be asked.
    fn mismatch_todo(&self) -> &'static str {
        match (self.layout_own, self.layout_none_in_backup) {
            (true, _) => s::HEADERS_FAILED_TODO,
            (false, true) => s::HEADERS_MISMATCH_STICK_TODO,
            (false, false) => s::HEADERS_MISMATCH_UNASKED_TODO,
        }
    }

    /// The headers couldn't be fetched: WHY, and TODO, what to do about it.
    fn headers_failed(&mut self, ui: &mut dyn Ui, why: &str, todo: &'static str) -> Go {
        let words = ProblemWords {
            code: "headers_failed",
            title: s::HEADERS_FAILED_TITLE,
            why: s::HEADERS_FAILED_WHY,
            todo,
            again: true,
        };
        self.layout_problem(ui, words, s::headers_failed(Clean::line(why, cap::PROBLEM).as_str()))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::super::{repo, scan, stick, Opts, Os, Where};
    use super::*;
    use crate::json::{self, Value};
    use crate::secret::Secret;
    use crate::ui::{Act, Answer, Input, Menu, Message, Password, Progress, Question, Radio, TextView, Tick, Words};

    const ID: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";

    fn some(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    // The checks, each by itself.

    #[test]
    fn an_install_id_is_a_uuid() {
        // autorewritten
        assert!(install_id_ok(ID) && install_id_ok(&ID.to_uppercase()));
        for i in 0..ID.len() {
            let with = |c: &str| install_id_ok(&format!("{}{c}{}", &ID[..i], &ID[i + 1..]));
            let dash = [8, 13, 18, 23].contains(&i);
            assert_eq!((with("-"), with("f"), with("g")), (dash, !dash, false), "at {i}");
        }
        for bad in ["", "--json", "../../etc", &ID[1..], &format!("{ID}0"), &format!("{ID} "), &format!("\u{e9}{}", &ID[2..])] {
            assert!(!install_id_ok(bad), "{bad}");
        }
    }

    #[test]
    fn a_stamp_is_a_time() {
        // autorewritten
        for (stamp, time) in [
            ("19700101-000000", 0),
            ("19700203-040506", 33 * 86_400 + 4 * 3600 + 5 * 60 + 6),
            ("20261123-142630", 1_795_443_990),
            ("19701231-235960", 365 * 86_400),
        ] {
            assert_eq!(stamp_time(stamp), Some(time), "{stamp}");
        }
        for bad in [
            "",
            "20261123",
            "20261123-14263",
            "20261123-1426300",
            "20260023-142630",
            "20261323-142630",
            "20261100-142630",
            "20261132-142630",
            "20261123-242630",
            "20261123-146030",
            "20261123-142661",
            "2026x123-142630",
            "20261123-14263x",
            "2026112\u{e9}142630",
        ] {
            assert_eq!(stamp_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_refusal_is_known_by_its_code() {
        // autorewritten
        let refusal = r#"{"format":"bko-holt-error","code":"no_layout"}"#;
        let says = |stdout: &[u8], code| is_refusal(&ended(Some(1), stdout), code);
        assert!(says(refusal.as_bytes(), "no_layout"));
        assert!(says(format!("\u{a0}\n{refusal}\n\u{a0}").as_bytes(), "no_layout"), "any white space around it");
        assert!(!says(refusal.as_bytes(), "no_system_json"));
        assert!(!says(refusal.replace("-error", "-stick").as_bytes(), "no_layout"));
        assert!(!says(refusal.replace("code", "text").as_bytes(), "no_layout"));
        assert!(!says(&refusal.as_bytes()[1..], "no_layout"), "not JSON");
        assert!(!says(b"\xff", "no_layout") && !says(b"", "no_layout"));
    }

    #[test]
    fn each_header_is_a_plain_file_of_the_directory() {
        // autorewritten
        let scratch = Scratch::new();
        let dir = scratch.0.join("h");
        fs::create_dir_all(dir.join("sub")).unwrap();
        for name in ["a", "b", ".hidden", "sub/in"] {
            fs::write(dir.join(name), "12345").unwrap();
        }
        // The link itself is 5 bytes long too.
        symlink("././a", dir.join("link")).unwrap();
        let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
        let row = |name: &str| json::Obj::new().set("file", name).set("path", path(name)).set("bytes", 5u64).build();
        let there = |rows: Vec<Value>, count| headers_there(&json::Obj::new().set("headers", rows).build(), &dir, count);

        assert!(there(vec![row("a"), row("b")], 2));
        assert!(!there(vec![row("a"), row("b")], 1) && !there(vec![row("a"), row("b")], 3));
        assert!(there(vec![], 0) && !there(vec![], 1));
        let not_listed = json::parse("{}").unwrap();
        assert!(headers_there(&not_listed, &dir, 0) && !headers_there(&not_listed, &dir, 1));

        for name in ["", ".hidden", "sub/in", "../h/a", "link", "gone"] {
            assert!(!there(vec![row("a"), row(name)], 2), "{name:?}");
        }
        let mut folder = row("sub");
        folder.put("bytes", Value::from(fs::metadata(dir.join("sub")).unwrap().len()));
        assert!(!there(vec![row("a"), folder], 2), "a folder, its size as said");
        let mut gone = row("gone");
        gone.put("bytes", Value::from(0u64));
        assert!(!there(vec![row("a"), gone], 2), "no file, and no bytes said");
        for (member, value) in [
            ("path", Value::from(path("b"))),
            ("path", Value::from("a")),
            ("path", Value::Null),
            ("bytes", Value::from(4u64)),
            ("bytes", Value::Null),
            ("file", Value::Null),
        ] {
            let mut spoilt = row("a");
            spoilt.put(member, value.clone());
            assert!(!there(vec![spoilt, row("b")], 2), "{member}: {value:?}");
        }
    }

    // What the rest is tested with: a made-up bko-holt, and a made-up user.

    /// A new directory for one test, removed with all in it at the end, also
    /// when the test fails.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Scratch {
            static MADE: AtomicU32 = AtomicU32::new(0);
            let n = MADE.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("bko-layout-{}-{n}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What a run of bko-holt leaves at a path of the session's directory.
    #[derive(Clone, Copy, Debug)]
    enum Put {
        File(&'static str, &'static str),
        /// A link to a file that holds LAYOUT.
        Link(&'static str),
        Folder(&'static str),
    }

    /// The session's directory, with a hard link elsewhere to each file made
    /// there: it shows whether the file was wiped, or only removed.
    struct Files {
        dir: PathBuf,
        links: PathBuf,
        made: Vec<(String, PathBuf)>,
    }

    impl Files {
        fn put(&mut self, put: Put) {
            // autorewritten
            match put {
                Put::File(name, text) => {
                    let file = self.dir.join(name);
                    fs::create_dir_all(file.parent().unwrap()).unwrap();
                    fs::write(&file, text).unwrap();
                    let link = self.links.join(self.made.len().to_string());
                    fs::hard_link(&file, &link).unwrap();
                    self.made.push((format!("{name}: {text}"), link));
                }
                Put::Link(name) => {
                    fs::write(self.links.join("target"), LAYOUT).unwrap();
                    symlink(self.links.join("target"), self.dir.join(name)).unwrap();
                }
                Put::Folder(name) => fs::create_dir(self.dir.join(name)).unwrap(),
            }
        }

        /// The files made and not wiped, `NAME: TEXT` each.
        fn kept(&self) -> Vec<String> {
            let wiped = |link: &Path| fs::read(link).unwrap().iter().all(|&b| b == 0);
            self.made.iter().filter(|(_, link)| !wiped(link)).map(|(file, _)| file.clone()).collect()
        }
    }

    /// What a run of bko-holt puts there, and how it ends.
    type Run = (Vec<Put>, sys::Output);

    /// What the app's fakes and the test both hold.
    type Shared<T> = Rc<RefCell<T>>;

    /// A system whose bko-holt answers each run with the next of `runs`.
    struct Holt {
        runs: Shared<VecDeque<Run>>,
        files: Shared<Files>,
        /// What the app did, in order: runs, reads, and jobs killed.
        did: Shared<Vec<String>>,
        /// The one file outside the session that can be read.
        saved: Shared<(String, Vec<u8>)>,
    }

    struct Done(sys::Output, Shared<Vec<String>>);

    impl sys::Job for Done {
        fn poll(&mut self) -> Option<sys::Output> {
            Some(self.0.clone())
        }
        fn kill(&mut self) {
            self.1.borrow_mut().push("killed".into());
        }
    }

    impl sys::Sys for Holt {
        fn start(&mut self, c: sys::Cmd) -> Box<dyn sys::Job> {
            let mut files = self.files.borrow_mut();
            let line = c.line().replace(files.dir.to_str().unwrap(), "DIR");
            self.did.borrow_mut().push(format!("{line} [{} s]", c.timeout_ms / 1000));
            let out = c.args.iter().rev().map(Path::new).find(|a| a.starts_with(&files.dir) && !a.ends_with("login"));
            assert!(fs::symlink_metadata(out.expect("a path to write to")).is_err(), "what was there is wiped first: {line}");
            let (puts, end) = self.runs.borrow_mut().pop_front().unwrap_or_else(|| panic!("a run too many: {line}"));
            puts.into_iter().for_each(|put| files.put(put));
            Box::new(Done(end, Rc::clone(&self.did)))
        }
        fn read(&self, path: &Path, max: usize) -> Option<Vec<u8>> {
            self.did.borrow_mut().push(format!("read {} [{max}]", path.display()));
            let saved = self.saved.borrow();
            (path == Path::new(&saved.0)).then(|| saved.1.clone())
        }
        fn which(&self, name: &str) -> Option<PathBuf> {
            Some(Path::new("/bin").join(name))
        }
        fn now(&self) -> i64 {
            0
        }
        fn run_base(&self) -> PathBuf {
            PathBuf::from("/nowhere")
        }
        fn exists(&self, _: &Path) -> bool {
            false
        }
        fn alive(&self, _: u32) -> bool {
            false
        }
        fn proc_start(&self, _: u32) -> Option<String> {
            None
        }
        fn read_tail(&self, _: &Path, _: usize) -> Option<Vec<u8>> {
            None
        }
        fn room(&self, _: &Path) -> Option<(u64, u64)> {
            None
        }
        fn ports(&self) -> Option<Vec<sys::Port>> {
            None
        }
        fn reachable(&mut self, _: &str, _: u16, _: u64) -> bool {
            false
        }
        fn shell(&mut self) {}
        fn sleep_ms(&mut self, _: u64) {}
        fn start_load(&mut self, _: sys::Cmd, _: sys::How, _: &Path, _: &Path) -> Result<Box<dyn sys::Running>, sys::NotStarted> {
            unreachable!("no load is started here")
        }
        fn attach(&mut self, _: Option<u32>, _: &Path, _: &Path, _: Option<&str>) -> Result<Box<dyn sys::Running>, String> {
            unreachable!("no load is started here")
        }
    }

    /// The user, who answers the first message with `answer` and any other with
    /// Back.
    struct User {
        files: Shared<Files>,
        /// The files not wiped when the last message was shown.
        kept: Option<Vec<String>>,
        /// How the first gauge is left; None: it isn't, but runs to its end.
        leaves: Option<Answer<()>>,
        answer: Answer<()>,
        /// Each gauge and message, as `gauge` and `problem` put them.
        seen: Vec<String>,
    }

    fn gauge(title: &str, text: &str) -> String {
        format!("Disks | {title} | {text}")
    }

    fn problem(title: &str, [what, why, todo]: [&str; 3], again: bool) -> String {
        let text = [s::WHAT_HAPPENED, what, "\n\n", s::WHY, why, "\n\n", s::TODO, todo, "\n\n", s::BACKUP_SAFE].concat();
        format!("Disks | Problem: {title} | {text} | again: {again}, fixes: 0")
    }

    impl Ui for User {
        fn progress(&mut self, d: &Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
            assert_eq!(d.chrome.screen.as_str(), "Disks");
            self.seen.push(gauge(d.chrome.title.as_str(), d.text.as_str()));
            if let Some(leaves) = self.leaves.take() {
                return leaves;
            }
            while tick() != Tick::Done {}
            Answer::Ok(())
        }
        fn message(&mut self, d: &Message) -> Answer<()> {
            let again = d.buttons.iter().any(|b| b.label.as_str() == s::BTN_TRY_AGAIN);
            let fixes = d.buttons.iter().filter(|b| matches!(b.act, Act::Other(n) if n >= super::super::B_FIX)).count();
            let (screen, title, text) = (d.chrome.screen.as_str(), d.chrome.title.as_str(), d.text.as_str());
            self.seen.push(format!("{screen} | {title} | {text} | again: {again}, fixes: {fixes}"));
            self.kept = Some(self.files.borrow().kept());
            std::mem::replace(&mut self.answer, Answer::Back)
        }
        fn menu(&mut self, _: &Menu) -> Answer<usize> {
            unreachable!("only gauges and messages here")
        }
        fn radio(&mut self, _: &Radio) -> Answer<usize> {
            unreachable!("only gauges and messages here")
        }
        fn input(&mut self, _: &Input) -> Answer<String> {
            unreachable!("only gauges and messages here")
        }
        fn password(&mut self, _: &Password) -> Answer<Secret> {
            unreachable!("only gauges and messages here")
        }
        fn yes_no(&mut self, _: &Question) -> Answer<bool> {
            unreachable!("only gauges and messages here")
        }
        fn view(&mut self, _: &TextView) -> Answer<()> {
            unreachable!("only gauges and messages here")
        }
        fn words(&mut self, _: &Words) -> Answer<Secret> {
            unreachable!("only gauges and messages here")
        }
    }

    /// The chosen snapshot, made on 22 Nov 2026 at 01:00 UTC, and one an hour
    /// before it.
    const SNAP: &str = "a7f3c901";
    const OLDER: &str = "3be04d2a";
    const SNAP_TIME: i64 = 1_795_309_200;

    /// A session at Disks: machine ID chosen on the stick, SNAP of its backups
    /// chosen, its password in, and a bko-holt that can do it all.
    struct Test {
        app: App,
        user: User,
        runs: Shared<VecDeque<Run>>,
        files: Shared<Files>,
        did: Shared<Vec<String>>,
        saved: Shared<(String, Vec<u8>)>,
        // After `app`, whose session is in it.
        _scratch: Scratch,
    }

    /// What the app knows of its layout: file, headers, snapshot, own, none in
    /// the backup, note.
    type State = (Option<PathBuf>, u64, Option<String>, bool, bool, Option<String>);

    impl Test {
        fn new() -> Test {
            // autorewritten
            let scratch = Scratch::new();
            let session = sys::Session::new(&scratch.0.join("run")).unwrap();
            let links = scratch.0.join("links");
            fs::create_dir(&links).unwrap();
            let files = Rc::new(RefCell::new(Files { dir: session.dir.clone(), links, made: Vec::new() }));
            let (runs, did, saved): (Shared<VecDeque<Run>>, Shared<Vec<String>>, _) = Default::default();
            let holt = Holt { runs: Rc::clone(&runs), files: Rc::clone(&files), did: Rc::clone(&did), saved: Rc::clone(&saved) };
            let opts = Opts { holt: None, rustic: "rustic-bko".into(), dry_run: false };
            let mut app = App::new(Box::new(holt), session, opts, Where { os: Os::Linux, ssh: false, serial: false });
            app.version = some("1.0");
            app.snapshot_layouts = true;
            app.holt_since = true;
            app.holt_ssh_key = true;
            app.holt_repo_file = true;
            let doc = format!(
                r#"{{"format":"bko-holt-stick","schema":1,"config":{{"state":"ok"}},"machines":[{{"install_id":"{ID}","state":"ok",
                "hostname":"lovelace","written":"2026-11-20T10:00:00Z","repository":{{"kind":"local","url":"/repo"}}}}]}}"#
            );
            app.stick = Some(stick::read(&json::parse(&doc).unwrap(), None).unwrap());
            app.machine = Some(0);
            app.password = Some("/pw".into());
            app.snaps = [(SNAP, SNAP_TIME), (OLDER, SNAP_TIME - 3600)].map(|(id, time)| backup(id, time)).into();
            app.snap = some(SNAP);
            let user = User { files: Rc::clone(&files), kept: None, leaves: None, answer: Answer::Back, seen: Vec::new() };
            Test { app, user, runs, files, did, saved, _scratch: scratch }
        }

        /// One whose bko-holt is to be run once for each of RUNS (`did` checks
        /// that it was), which say what comes of it.
        fn with<const N: usize>(runs: [Run; N]) -> Test {
            let t = Test::new();
            t.runs.borrow_mut().extend(runs);
            t
        }

        fn machine(&mut self) -> &mut stick::Machine {
            &mut self.app.stick.as_mut().unwrap().machines[0]
        }

        /// A typed address in the machine's place.
        fn typed(&mut self) {
            self.app.machine = None;
            self.app.location = repo::place("/typed/repo");
        }

        /// An old stick's FOLDER chosen, with this backup in it.
        fn in_folder(&mut self, folder: scan::Found) {
            // autorewritten
            self.app.store = Some(scan::Store {
                device: "/dev/sdb1".into(),
                top: "/old".into(),
                disk: "a disk".into(),
                label: None,
                fstype: None,
                serial: None,
                uuid: None,
                read_only: true,
                machines: vec![folder],
            });
            self.app.store_machine = Some(0);
        }

        fn put(&self, name: &'static str, text: &'static str) -> PathBuf {
            self.files.borrow_mut().put(Put::File(name, text));
            self.dir().join(name)
        }

        fn dir(&self) -> PathBuf {
            self.app.session.dir.clone()
        }

        fn snapshot_layout(&mut self) -> Result<String, Go> {
            Ok(match self.app.snapshot_layout(&mut self.user)? {
                Own::Written(p) => format!("written: {}", p.strip_prefix(self.dir()).unwrap().display()),
                Own::NoneThere => "none there".to_string(),
                Own::NotAsked => "not asked".to_string(),
            })
        }

        /// `App::layout_file` where there is a layout, or another way to go: the
        /// file's name.
        fn layout_file(&mut self) -> Result<String, Go> {
            match self.app.layout_file(&mut self.user) {
                Ok(p) => Ok(p.strip_prefix(self.dir()).unwrap().display().to_string()),
                Err(LayoutErr::Go(go)) => Err(go),
                Err(LayoutErr::None(none)) => panic!("{none:?}"),
            }
        }

        /// `App::layout_file` where there is no layout: why.
        fn no_layout(&mut self) -> NoLayout {
            match self.app.layout_file(&mut self.user) {
                Err(LayoutErr::None(none)) => none,
                other => panic!("{other:?}"),
            }
        }

        fn state(&self) -> State {
            // autorewritten
            let a = &self.app;
            (
                a.layout.clone(),
                a.layout_headers,
                a.layout_for.clone(),
                a.layout_own,
                a.layout_none_in_backup,
                a.layout_note.clone(),
            )
        }

        fn raw(&self) -> Vec<&str> {
            self.app.raw.iter().map(Clean::as_str).collect()
        }

        fn did(&self) -> Vec<String> {
            assert!(self.runs.borrow().is_empty(), "every run was made");
            self.did.borrow().clone()
        }

        /// The files not wiped.  What was, was wiped before the user could stay
        /// at a problem screen.
        fn kept(&self) -> Vec<String> {
            let kept = self.files.borrow().kept();
            assert!(self.user.kept.as_ref().is_none_or(|then| *then == kept), "wiped after the screen");
            kept
        }
    }

    /// A case of what is missing, and what takes it from a T that has it all.
    type Without<T> = (&'static str, fn(&mut T));

    fn backup(id: &str, time: i64) -> repo::Snap {
        // autorewritten
        repo::Snap {
            id: id.into(),
            time,
            // No time here is shown with it.
            offset: 3600,
            hostname: "lovelace".into(),
            tags: Vec::new(),
            bytes: None,
            path: some("/"),
            original: None,
        }
    }

    /// Why there is no layout, with neither flag set.
    fn only_words(what: &str) -> NoLayout {
        NoLayout { what: what.into(), none_on_stick: false, none_in_backup: false }
    }

    /// A run's end, with a line of standard error.
    fn ended(code: Option<i32>, stdout: &[u8]) -> sys::Output {
        sys::Output { code, stdout: stdout.into(), stderr: b"said\n".into(), ..sys::Output::default() }
    }

    fn refused(code: &str, text: &str) -> Run {
        (vec![], ended(Some(1), format!(r#"{{"format":"bko-holt-error","code":"{code}","text":"{text}"}}"#).as_bytes()))
    }

    const LAYOUT: &str = r#"{"disks": [1]}"#;

    /// The answers of a bko-holt that wrote LAYOUT, which keeps 2 headers.
    /// They name the machine in upper case.
    const OWN_ANSWER: &str = r#"{"format":"bko-holt-snapshot-layout","schema":1,"version":"1.0","snapshot":"a7f3c901","install_id":"0B7E3C52-8D1F-4A6E-9C3B-2F5D7A1E4B90","bytes":14,"luks_headers":2}"#;
    const COPY_ANSWER: &str = r#"{"format":"bko-holt-stick-copy","schema":1,"version":"1.0","install_id":"0B7E3C52-8D1F-4A6E-9C3B-2F5D7A1E4B90","bytes":14,"luks_headers":2}"#;

    fn own_written() -> Run {
        (vec![Put::File(NAME, LAYOUT)], ended(Some(0), OWN_ANSWER.as_bytes()))
    }

    /// The stick's copy, TEXT, written to NAME.
    fn copied(name: &'static str, text: &'static str) -> Run {
        let answer = COPY_ANSWER.replace("\"bytes\":14", &format!("\"bytes\":{}", text.len()));
        (vec![Put::File(name, text)], ended(Some(0), answer.as_bytes()))
    }

    const OWN_RUN: &str = "/bin/bko-holt snapshot-layout DIR/layout.json --repo /repo --password-file /pw --snapshot a7f3c901 --install-id 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 --json [1800 s]";
    const COPY_RUN: &str = "/bin/bko-holt stick --copy 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 DIR/layout.json --json [60 s]";
    const COMPARE_RUN: &str =
        "/bin/bko-holt stick --copy 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 DIR/stick-layout.json --json [60 s]";

    /// The ways for a run to end with no answer that can be used.  ANSWER is a
    /// good one of the command's, PREFIX how its refusals begin.  With each, why
    /// in words; None: it isn't as said.
    fn bad_ends(answer: &str, prefix: &str) -> Vec<(sys::Output, Option<String>)> {
        // autorewritten
        let good = || ended(Some(0), answer.as_bytes());
        let with = |from: &str, to: &str| {
            assert!(answer.contains(from), "{from}");
            ended(Some(0), answer.replacen(from, to, 1).as_bytes())
        };
        let format = json::parse(answer).unwrap().get_str("format").unwrap().to_string();
        let refusal = |text: &str| refused("other", text).1;
        vec![
            (sys::Output { code: Some(1), ..good() }, None),
            (sys::Output { code: None, ..good() }, None),
            (with("\"schema\":1", "\"schema\":2"), some("a document of schema Some(\"2\"), not 1")),
            (with("\"1.0\"", "\"1.1\""), some("written by bko-holt 1.1, not 1.0")),
            (with("bko-holt-", "holt-"), Some(format!("its answer isn't a {format} document"))),
            (ended(Some(3), b"{"), some("its answer isn't JSON (exit 3)")),
            (sys::Output { timed_out: true, ..good() }, some("it took too long, and was stopped")),
            (sys::Output::failed_to_start("gone\nfor good".into()), some("it couldn't be started: gone\nfor good")),
            (refusal(&format!("{prefix}no such thing")), some("no such thing")),
            (sys::Output { code: Some(0), ..refusal("bko-holt: no\\u001b such thing") }, some("bko-holt: no? such thing")),
        ]
    }

    /// The same for a command that writes a layout to NAME, and the ways for
    /// what it leaves there not to be what it says, or what was asked for.
    fn bad_layouts(answer: &str, prefix: &str, name: &'static str) -> Vec<(Run, Option<String>)> {
        // autorewritten
        let written = || vec![Put::File(name, LAYOUT)];
        let mut bad: Vec<_> = bad_ends(answer, prefix).into_iter().map(|(end, words)| ((written(), end), words)).collect();
        for (from, to) in
            [("0B7E", "1B7E"), ("4B90", "4B91"), ("\"install_id\"", "\"id\""), (":14", ":13"), ("\"bytes\"", "\"size\"")]
        {
            assert!(answer.contains(from), "{from}");
            bad.push(((written(), ended(Some(0), answer.replacen(from, to, 1).as_bytes())), None));
        }
        for put in [vec![], vec![Put::Link(name)], vec![Put::File(name, "{\"disks\": [12]}")]] {
            bad.push(((put, ended(Some(0), answer.as_bytes())), None));
        }
        // No file, and an answer that says no size.
        bad.push(((vec![], ended(Some(0), answer.replacen("\"bytes\"", "\"size\"", 1).as_bytes())), None));
        // A folder, its size as said.
        let scratch = Scratch::new();
        let bytes = fs::metadata(&scratch.0).unwrap().len();
        let answer = answer.replacen(":14", &format!(":{bytes}"), 1);
        bad.push(((vec![Put::Folder(name)], ended(Some(0), answer.as_bytes())), None));
        bad
    }

    // The snapshot's own layout.

    fn own_gauge() -> String {
        gauge(s::SNAP_LAYOUT_TITLE, s::SNAP_LAYOUT_TEXT)
    }

    /// WHY is put on one line, and cut.
    fn own_failed(why: &str) -> String {
        let what = s::snap_layout_failed(Clean::line(why, cap::PROBLEM).as_str());
        problem(s::SNAP_LAYOUT_FAILED_TITLE, [&what, s::SNAP_LAYOUT_FAILED_WHY, s::SNAP_LAYOUT_FAILED_TODO], true)
    }

    #[test]
    fn the_snapshots_own_layout_is_written() {
        // autorewritten
        let mut t = Test::with([own_written()]);
        t.put(NAME, "stale");
        t.app.layout_none_in_backup = true;
        assert_eq!(t.snapshot_layout().unwrap(), "written: layout.json");
        assert_eq!(t.did(), [OWN_RUN]);
        assert_eq!(t.user.seen, [own_gauge()]);
        assert_eq!(t.kept(), [format!("layout.json: {LAYOUT}")]);
        assert_eq!(t.state(), (Some(t.dir().join(NAME)), 2, some(SNAP), true, true, None));
        assert_eq!(t.raw(), ["said"]);

        // A typed address: no install ID to ask with, nor to check.  No count
        // of headers is none.
        let answer = OWN_ANSWER.replace("0B7E", "1B7E").replace(",\"luks_headers\":2", "");
        let mut t = Test::with([(vec![Put::File(NAME, LAYOUT)], ended(Some(0), answer.as_bytes()))]);
        t.typed();
        t.app.layout_headers = 9;
        assert_eq!(t.snapshot_layout().unwrap(), "written: layout.json");
        assert_eq!(t.did(), [OWN_RUN.replace("/repo", "/typed/repo").replace(&format!(" --install-id {ID}"), "")]);
        assert_eq!(t.app.layout_headers, 0);
    }

    #[test]
    fn a_snapshots_layout_that_isnt_as_said_is_a_problem() {
        // autorewritten
        let mut bad = bad_layouts(OWN_ANSWER, "bko-holt snapshot-layout: ", NAME);
        for (from, to) in [("a7f3", "b7f3"), ("a7f3", "A7F3"), ("\"snapshot\"", "\"snap\"")] {
            bad.push(((vec![Put::File(NAME, LAYOUT)], ended(Some(0), OWN_ANSWER.replacen(from, to, 1).as_bytes())), None));
        }
        for (run, words) in bad {
            let case = format!("{run:?}");
            let raw = raw_lines(&run.1);
            let mut t = Test::with([run]);
            t.put(NAME, "stale");
            assert_eq!(t.snapshot_layout(), Err(Go::Back), "{case}");
            assert_eq!(t.app.raw, raw, "{case}");
            assert_eq!(t.did(), [OWN_RUN]);
            let words = words.as_deref().unwrap_or(s::SNAP_LAYOUT_NOT_WRITTEN);
            assert_eq!(t.user.seen, [own_gauge(), own_failed(words)], "{case}");
            assert_eq!(t.state(), State::default(), "{case}");
            assert!(t.kept().is_empty(), "{case}");
            assert!(!t.dir().join(NAME).is_file(), "{case}");
        }
        // Long words are cut, and Try again asks again.
        let mut t = Test::with([refused("other", &"x".repeat(3000))]);
        t.user.answer = Answer::Button(super::super::B_TRY);
        assert_eq!(t.snapshot_layout(), Err(Go::Stay));
        assert_eq!(t.user.seen[1], own_failed(&"x".repeat(3000)));
    }

    #[test]
    fn a_snapshot_isnt_asked_without_what_that_takes() {
        // autorewritten
        let cases: [Without<App>; 7] = [
            ("no repository", |a| a.stick.as_mut().unwrap().machines[0].repo_url = None),
            ("no password", |a| a.password = None),
            ("no snapshot", |a| a.snap = None),
            ("a bko-holt that can't", |a| a.snapshot_layouts = false),
            ("an install ID that is no UUID", |a| a.stick.as_mut().unwrap().machines[0].install_id = "--json".into()),
            ("an install ID too long", |a| a.stick.as_mut().unwrap().machines[0].install_id.push('0')),
            ("no bko-holt", |a| a.holt = None),
        ];
        for (case, spoil) in cases {
            let mut t = Test::new();
            t.put(NAME, "stale");
            spoil(&mut t.app);
            assert_eq!(t.snapshot_layout().unwrap(), "not asked", "{case}");
            assert!(t.did().is_empty() && t.user.seen.is_empty(), "{case}");
            assert_eq!(t.state(), State::default(), "{case}");
            // That there is no bko-holt is seen after the wipe only.
            assert_eq!(t.kept().is_empty(), case == "no bko-holt", "{case}");
        }
    }

    /// An sftp server's key and a rest-server's login, for the layout and for
    /// the headers: passed on, and a problem with a bko-holt that takes neither.
    #[test]
    fn a_servers_key_and_login_are_passed_on() {
        // autorewritten
        let (sftp, rest) = ("sftp://nas/repo", "rest:http://me@nas/repo");
        for (url, args, feature) in [
            (sftp, "--repo sftp://nas/repo --password-file /pw --ssh-key /key", "ssh_key"),
            (rest, "--repo-file DIR/login --password-file /pw", "repo_file"),
        ] {
            for headers in [false, true] {
                let name = if headers { HEADERS_DIR } else { NAME };
                let session = |runs: Vec<Run>| {
                    let mut t = Test::new();
                    t.runs.borrow_mut().extend(runs);
                    t.machine().repo_url = some(url);
                    t.app.ssh_key = Some("/key".into());
                    t.app.rest_login = Some((rest.into(), t.dir().join("login")));
                    if headers {
                        t.app.layout = Some("/layout".into());
                        t.app.layout_headers = 1;
                    }
                    t
                };
                let ask = |t: &mut Test| {
                    if headers {
                        t.app.header_dir(&mut t.user).map(|_| ())
                    } else {
                        t.snapshot_layout().map(|_| ())
                    }
                };
                let mut t = session(vec![refused("other", "no")]);
                assert_eq!(ask(&mut t), Err(Go::Back));
                assert!(t.did()[0].contains(&format!(" {args} --snapshot ")), "{:?}", t.did());

                let mut t = session(vec![]);
                t.put(if headers { "h/stale" } else { NAME }, "stale");
                t.app.holt_ssh_key = false;
                t.app.holt_repo_file = false;
                assert_eq!(ask(&mut t), Err(Go::Back), "{url}, {name}");
                let what = s::holt_lacks_what(s::lacks_words(feature));
                assert_eq!(t.user.seen, [problem(s::HOLT_LACKS_TITLE, [&what, s::HOLT_LACKS_WHY, s::HOLT_LACKS_TODO], false)]);
                assert!(t.did().is_empty() && t.kept().is_empty() && !t.dir().join(name).exists());
            }
        }
    }

    #[test]
    fn a_gauge_left_wipes_what_was_written() {
        // autorewritten
        type Leaves = fn() -> Answer<()>;
        let ways: [(Leaves, Go); 4] = [
            (|| Answer::Back, Go::Back),
            (|| Answer::Shell, Go::Shell),
            (|| Answer::Quit, Go::Quit),
            (|| Answer::Ok(()), Go::Stay),
        ];
        for (leaves, go) in ways {
            let mut t = Test::with([own_written()]);
            t.user.leaves = Some(leaves());
            assert_eq!(t.layout_file().unwrap_err(), go);
            assert_eq!(t.did(), [OWN_RUN, "killed"], "never the stick's copy");
            assert!(t.kept().is_empty() && !t.dir().join(NAME).exists());
            assert_eq!(t.state(), State::default());

            let mut t = Test::with([headers_written()]);
            keeps_headers(&mut t);
            t.user.leaves = Some(leaves());
            assert_eq!(t.app.header_dir(&mut t.user), Err(go));
            assert_eq!(t.did(), [HEADERS_RUN, "killed"]);
            assert!(t.kept().is_empty() && !t.dir().join(HEADERS_DIR).exists() && t.app.headers.is_none());
            assert_eq!(t.user.seen.len(), 1, "no problem screen");
        }
    }

    // A snapshot that holds none.

    #[test]
    fn a_layout_is_missing_from_a_backup_that_should_hold_one() {
        // autorewritten
        let berlin = r#"{"posix_rule":"CET-1CEST,M3.5.0,M10.5.0/3"}"#;
        for (since, time, says) in [
            (None, None, None),
            (Some("2026-11-22T01:00:01Z"), None, None),
            (Some("2026-11-22T01:00:00Z"), None, Some("22 Nov 2026 01:00 UTC")),
            (Some("2026-11-21T23:30:00Z"), None, Some("21 Nov 2026 23:30 UTC")),
            (Some("2026-11-21T23:30:00Z"), Some(berlin), Some("22 Nov 2026 00:30 CET")),
            (Some("soon"), Some(berlin), Some("a time this stick can't read")),
        ] {
            let mut t = Test::new();
            t.machine().layouts_since = since.map(str::to_string);
            t.machine().time = time.map(|time| json::parse(time).unwrap());
            assert_eq!(t.app.layout_missing(SNAP), says.map(s::layout_missing_since), "{since:?}");
            assert_eq!(t.app.layout_missing("another"), None, "one not in the list");
            t.typed();
            assert_eq!(t.app.layout_missing(SNAP), None);
            t.app.snaps[0].tags = vec!["weekly".into(), "bko-unchecked".into()];
            assert_eq!(t.app.layout_missing(SNAP), some(s::LAYOUT_MISSING_UNCHECKED));
            assert_eq!(t.app.layout_missing(OLDER), None);
        }
    }

    #[test]
    fn a_missing_layout_is_never_the_sticks() {
        // autorewritten
        let mut run = refused("no_system_json", "none");
        run.0.push(Put::File(NAME, LAYOUT));
        let mut t = Test::with([run]);
        t.app.snaps[0].tags = vec!["bko-unchecked".into()];
        assert_eq!(t.layout_file(), Err(Go::Back));
        assert_eq!(t.did(), [OWN_RUN]);
        let words = [s::LAYOUT_MISSING_UNCHECKED, s::LAYOUT_MISSING_WHY, s::LAYOUT_MISSING_TODO];
        assert_eq!(t.user.seen[1..], [problem(s::LAYOUT_MISSING_TITLE, words, false)]);
        assert!(t.kept().is_empty());
        assert_eq!(t.state(), State::default());
    }

    #[test]
    fn the_sticks_copy_serves_an_older_backup() {
        // autorewritten
        let written = "20 Nov 2026 10:00 UTC";
        for (holt_since, sent, note) in [
            (true, true, s::layout_from_stick(written)),
            (true, false, s::layout_from_stick(written)),
            (false, true, s::layout_from_stick(written)),
            (false, false, s::layout_from_stick_unsure(written)),
        ] {
            let mut run = refused("no_system_json", "none");
            run.0.push(Put::File(NAME, "not the stick's"));
            let mut t = Test::with([run, copied(NAME, LAYOUT)]);
            t.app.holt_since = holt_since;
            t.machine().layouts_since_sent = sent;
            assert_eq!(t.layout_file(), Ok(NAME.into()));
            assert_eq!(t.did(), [OWN_RUN, COPY_RUN]);
            assert_eq!(t.user.seen.len(), 1, "no problem screen");
            assert_eq!(t.kept(), [format!("layout.json: {LAYOUT}")]);
            assert_eq!(t.state(), (Some(t.dir().join(NAME)), 2, some(SNAP), false, true, Some(note)));
        }
        // Neither holds one.
        let mut t = Test::with([refused("no_system_json", "none"), refused("no_layout", "none here")]);
        let none = NoLayout { what: s::layout_refused("none here"), none_on_stick: true, none_in_backup: true };
        assert_eq!(t.no_layout(), none);
        assert_eq!(t.state(), State::default());
    }

    // The stick's copy.

    #[test]
    fn the_sticks_copy_is_the_layout() {
        // autorewritten
        for asked in [false, true] {
            let mut t = Test::with([copied(NAME, LAYOUT)]);
            t.put(NAME, "stale");
            t.app.layout_own = true;
            assert_eq!(t.app.stick_layout(asked), Ok(t.dir().join(NAME)));
            assert_eq!(t.did(), [COPY_RUN]);
            assert_eq!(t.state(), (Some(t.dir().join(NAME)), 2, some(SNAP), false, false, None));
            assert_eq!(t.kept(), [format!("layout.json: {LAYOUT}")]);
            assert_eq!(t.raw(), ["said"]);
            assert!(t.user.seen.is_empty());
        }
        let answer = COPY_ANSWER.replace("luks_headers", "headers");
        let mut t = Test::with([(vec![Put::File(NAME, LAYOUT)], ended(Some(0), answer.as_bytes()))]);
        t.app.layout_headers = 9;
        assert!(t.app.stick_layout(false).is_ok());
        assert_eq!(t.app.layout_headers, 0, "an older bko-holt gives no count");
    }

    #[test]
    fn a_sticks_copy_that_isnt_as_said_is_no_layout() {
        // autorewritten
        let mut bad: Vec<_> = bad_layouts(COPY_ANSWER, "bko-holt stick --copy: ", NAME)
            .into_iter()
            .map(|(run, words)| (run, words.map_or(s::LAYOUT_NOT_WRITTEN.to_string(), |w| s::layout_refused(&w)), false))
            .collect();
        bad.push((refused("no_layout", "bko-holt stick --copy: none"), s::layout_refused("none"), true));
        for (i, (run, what, none_on_stick)) in bad.into_iter().enumerate() {
            let case = format!("{run:?}");
            let asked = i % 2 == 0;
            let raw = raw_lines(&run.1);
            let mut t = Test::with([run]);
            t.put(NAME, "stale");
            assert_eq!(t.app.stick_layout(asked), Err(NoLayout { what, none_on_stick, none_in_backup: asked }), "{case}");
            assert_eq!(t.did(), [COPY_RUN]);
            assert_eq!(t.state(), State::default(), "{case}");
            assert!(t.kept().is_empty() && !t.dir().join(NAME).is_file(), "{case}");
            assert_eq!(t.app.raw, raw, "{case}");
        }
    }

    #[test]
    fn the_stick_isnt_asked_without_a_machine() {
        // autorewritten
        for asked in [false, true] {
            let cases: [Without<Test>; 3] = [
                (if asked { s::LAYOUT_NONE_TYPED_IN_BACKUP } else { s::LAYOUT_NONE_TYPED }, Test::typed),
                (s::LAYOUT_NO_ID, |t| t.machine().install_id = "--json".into()),
                (s::LAYOUT_NO_HOLT, |t| t.app.holt = None),
            ];
            for (what, spoil) in cases {
                let mut t = Test::new();
                t.put(NAME, "stale");
                spoil(&mut t);
                let none = NoLayout { what: what.into(), none_on_stick: false, none_in_backup: asked };
                assert_eq!(t.app.stick_layout(asked), Err(none));
                assert_eq!(t.kept().is_empty(), what == s::LAYOUT_NO_HOLT, "{what}");
                let own = t.put("own.json", "{}");
                t.put(STICK_NAME, "stale");
                assert!(!t.app.differs_from_stick(&own));
                assert_eq!(t.kept().len(), if what == s::LAYOUT_NO_HOLT { 1 } else { 3 }, "{what}");
                assert!(t.did().is_empty());
            }
        }
    }

    #[test]
    fn a_layout_differs_from_the_sticks_as_json() {
        // autorewritten
        for (own, sticks, differs) in [
            (LAYOUT, LAYOUT, false),
            ("{\"disks\":[1]}\n", LAYOUT, false),
            (r#"{"disks": [2]}"#, LAYOUT, true),
            // Not both JSON: byte by byte.
            ("{", "{", false),
            ("{", LAYOUT, true),
            (LAYOUT, "{", true),
        ] {
            let mut t = Test::with([copied(STICK_NAME, sticks)]);
            let own_file = t.put("own.json", own);
            t.put(STICK_NAME, "stale");
            assert_eq!(t.app.differs_from_stick(&own_file), differs, "{own} {sticks}");
            assert_eq!(t.did(), [COMPARE_RUN]);
            assert_eq!(t.kept(), [format!("own.json: {own}")]);
            assert_eq!(t.state(), State::default());
            assert!(t.raw().is_empty(), "Raw output stays that of the snapshot's run");
        }
        let mut t = Test::with([copied(STICK_NAME, LAYOUT)]);
        assert!(!t.app.differs_from_stick(Path::new("/nowhere/own.json")));

        // No copy to compare with: nothing to say.
        for (run, _) in bad_layouts(COPY_ANSWER, "", STICK_NAME) {
            let case = format!("{run:?}");
            let mut t = Test::with([run]);
            let own_file = t.put("own.json", "{}");
            assert!(!t.app.differs_from_stick(&own_file), "{case}");
            assert_eq!(t.kept(), ["own.json: {}"], "{case}");
            assert!(!t.dir().join(STICK_NAME).is_file(), "{case}");
        }
    }

    // Which layout is used.

    #[test]
    fn the_layout_is_found_once_a_snapshot() {
        // autorewritten
        let mut t = Test::with([own_written(), copied(STICK_NAME, "{\"disks\":[1]}\n")]);
        assert_eq!(t.layout_file(), Ok(NAME.into()));
        let found: State = (Some(t.dir().join(NAME)), 2, some(SNAP), true, false, None);
        assert_eq!(t.state(), found);
        assert_eq!(t.layout_file(), Ok(NAME.into()));
        assert_eq!(t.did(), [OWN_RUN, COMPARE_RUN], "no more runs for the same snapshot");
        assert_eq!(t.state(), found);

        // Another snapshot, or the file gone: found again, and the headers of
        // the last one wiped.
        for older in [true, false] {
            let snap = if older { OLDER } else { SNAP };
            let mut again = own_written();
            again.1.stdout = OWN_ANSWER.replace(SNAP, snap).into_bytes();
            let mut t = Test::with([own_written(), copied(STICK_NAME, LAYOUT), again, copied(STICK_NAME, "{}")]);
            assert_eq!(t.layout_file(), Ok(NAME.into()));
            t.put("h/a", "a header");
            t.app.headers = Some((t.dir().join(HEADERS_DIR), some(SNAP)));
            if older {
                t.app.snap = some(OLDER);
            } else {
                sys::wipe_file(&t.dir().join(NAME));
            }
            assert_eq!(t.layout_file(), Ok(NAME.into()));
            assert_eq!(t.did()[2..], [OWN_RUN.replace(SNAP, snap), COMPARE_RUN.to_string()]);
            assert_eq!(t.state(), (Some(t.dir().join(NAME)), 2, some(snap), true, false, some(s::LAYOUT_DIFFERS)));
            assert_eq!(t.kept(), [format!("layout.json: {LAYOUT}")]);
            assert!(t.app.headers.is_none() && !t.dir().join(HEADERS_DIR).exists());
        }
    }

    #[test]
    fn a_folder_in_the_layouts_place_is_no_layout() {
        let mut t = Test::with([own_written(), copied(STICK_NAME, LAYOUT)]);
        t.files.borrow_mut().put(Put::Folder("folder"));
        t.app.layout = Some(t.dir().join("folder"));
        t.app.layout_for = some(SNAP);
        assert_eq!(t.layout_file(), Ok(NAME.into()));
        assert_eq!(t.did(), [OWN_RUN, COMPARE_RUN]);
    }

    #[test]
    fn a_folder_in_the_one_layout_is_asked_for_the_snapshots_own() {
        let mut t = Test::with([own_written(), copied(STICK_NAME, LAYOUT)]);
        t.in_folder(scan::Found { old: false, ..old_folder() });
        assert_eq!(t.layout_file(), Ok(NAME.into()));
        assert_eq!(t.did(), [OWN_RUN.replace("--repo /repo", "--repo /old"), COMPARE_RUN.to_string()]);
        assert_eq!(t.state(), (Some(t.dir().join(NAME)), 2, some(SNAP), true, false, None));
    }

    #[test]
    fn a_bko_holt_that_cant_ask_uses_the_sticks_copy() {
        // autorewritten
        let mut t = Test::with([copied(NAME, LAYOUT)]);
        t.app.snapshot_layouts = false;
        t.app.layout_none_in_backup = true;
        t.app.layout_note = some("the last one's");
        assert_eq!(t.layout_file(), Ok(NAME.into()));
        assert_eq!(t.did(), [COPY_RUN]);
        assert_eq!(t.state(), (Some(t.dir().join(NAME)), 2, some(SNAP), false, false, None));

        let mut t = Test::new();
        t.app.snapshot_layouts = false;
        t.typed();
        assert_eq!(t.no_layout(), only_words(s::LAYOUT_NONE_TYPED));
    }

    #[test]
    fn a_forgotten_layout_is_wiped() {
        // autorewritten
        let mut t = Test::new();
        let (layout, header) = (t.put(NAME, LAYOUT), t.put("h/a", "a header"));
        t.app.layout = Some(layout.clone());
        t.app.layout_headers = 1;
        t.app.layout_for = some(SNAP);
        t.app.layout_own = true;
        t.app.layout_none_in_backup = true;
        t.app.layout_note = some("a note");
        t.app.headers = Some((t.dir().join(HEADERS_DIR), some(SNAP)));
        t.app.forget_headers();
        assert!(t.app.headers.is_none() && !header.parent().unwrap().exists());
        assert_eq!(t.kept(), [format!("layout.json: {LAYOUT}")]);
        t.app.forget_layout();
        assert!(t.kept().is_empty() && !layout.exists());
        assert_eq!(t.state(), State::default());
        t.app.forget_layout();
        t.app.forget_headers();
    }

    // An old stick's.

    /// An old stick's folder, with layouts saved at 00:30, at 01:00 (SNAP's own
    /// time) and a second later.
    fn old_folder() -> scan::Found {
        // autorewritten
        let saved = ["20261122-003000", "20261122-010000", "20261122-010001"];
        scan::Found {
            id: ID.into(),
            hostname: None,
            os: None,
            repo: "/old/repo".into(),
            backups: None,
            checked: None,
            newest: None,
            old: true,
            finished: true,
            checked_snapshot: None,
            layouts: saved.map(|stamp| scan::OldLayout { stamp: stamp.into(), path: format!("/old/{stamp}.json") }).into(),
            layout: some("/old/layout.json"),
        }
    }

    #[test]
    fn an_old_sticks_backup_has_the_layout_saved_with_it() {
        // autorewritten
        let layout = br#"{"storage":{"luks_headers":[{},{},{}]}}"#;
        // The last one's folder was moved to the one layout.
        for (snap, time, path, when, moved) in [
            (SNAP, SNAP_TIME, "/old/20261122-010000.json", Some("22 Nov 2026 01:00 UTC"), false),
            (OLDER, SNAP_TIME - 1, "/old/20261122-003000.json", Some("22 Nov 2026 00:30 UTC"), false),
            (OLDER, SNAP_TIME - 3600, "/old/layout.json", None, false),
            (OLDER, SNAP_TIME - 3600, "/old/layout.json", None, true),
        ] {
            let mut t = Test::new();
            t.in_folder(scan::Found { old: !moved, ..old_folder() });
            t.app.snap = some(snap);
            t.app.snaps[1].time = time;
            if moved {
                t.app.snaps[1].path = some("/mnt/bko-src");
            }
            t.put(NAME, "stale");
            *t.saved.borrow_mut() = (path.into(), layout.into());
            assert_eq!(t.layout_file(), Ok(NAME.into()));
            assert_eq!(t.did(), [format!("read {path} [16777216]")], "nothing is run");
            let note = s::layout_from_old(when);
            assert_eq!(t.state(), (Some(t.dir().join(NAME)), 3, some(snap), false, false, Some(note)));
            assert_eq!(fs::read(t.dir().join(NAME)).unwrap(), layout);
            assert!(t.kept().is_empty());
        }
    }

    #[test]
    fn an_old_sticks_backup_may_have_no_layout() {
        // autorewritten
        let path = "/old/20261122-010000.json";
        let unreadable = only_words(s::LAYOUT_OLD_UNREADABLE);
        for (saved, bytes) in [("/elsewhere", &b"{}"[..]), (path, b"{"), (path, b"\"\xff\"")] {
            let mut t = Test::new();
            t.in_folder(old_folder());
            *t.saved.borrow_mut() = (saved.into(), bytes.into());
            assert_eq!(t.no_layout(), unreadable);
            assert_eq!(t.did(), [format!("read {path} [16777216]")]);
            assert_eq!(t.state(), State::default());
            assert!(!t.dir().join(NAME).exists(), "copied only once it was read as JSON");
        }
        // The session's file can't be made.
        let mut t = Test::new();
        t.in_folder(old_folder());
        *t.saved.borrow_mut() = (path.into(), b"{}".into());
        t.files.borrow_mut().put(Put::Folder(NAME));
        assert_eq!(t.no_layout(), unreadable);
        assert_eq!(t.state(), State::default());

        // None saved, or no such snapshot.
        let none = scan::Found { layouts: Vec::new(), layout: None, ..old_folder() };
        for (folder, snap) in [(none, some(SNAP)), (old_folder(), some("another")), (old_folder(), None)] {
            let mut t = Test::new();
            t.in_folder(folder);
            t.app.snap = snap;
            assert_eq!(t.no_layout(), only_words(s::LAYOUT_OLD_NONE));
            assert!(t.did().is_empty());
        }
        // One that kept no headers.
        let mut t = Test::new();
        t.in_folder(old_folder());
        *t.saved.borrow_mut() = (path.into(), br#"{"storage":{}}"#.into());
        assert_eq!(t.layout_file(), Ok(NAME.into()));
        assert_eq!(t.app.layout_headers, 0);
    }

    // The LUKS2 headers.

    const HEADERS_RUN: &str =
        "/bin/bko-holt luks-headers /layout DIR/h --repo /repo --password-file /pw --snapshot a7f3c901 --json [600 s]";

    /// Two headers written, and the answer that says so; DIR stands for the
    /// session's directory (`keeps_headers` puts it in).
    const HEADERS_ANSWER: &str = r#"{"format":"bko-holt-luks-headers","schema":1,"version":"1.0","dir":"DIR/h","headers":[{"file":"a","path":"DIR/h/a","bytes":3},{"file":"b","path":"DIR/h/b","bytes":4}]}"#;

    fn headers_written() -> Run {
        (vec![Put::File("h/a", "aaa"), Put::File("h/b", "bbbb")], ended(Some(0), HEADERS_ANSWER.as_bytes()))
    }

    /// T's layout keeps two headers, and its runs answer for its directory.
    fn keeps_headers(t: &mut Test) {
        t.app.layout = Some("/layout".into());
        t.app.layout_headers = 2;
        let dir = t.dir().to_str().unwrap().to_string();
        for (_, end) in t.runs.borrow_mut().iter_mut() {
            if let Ok(text) = std::str::from_utf8(&end.stdout) {
                end.stdout = text.replace("DIR", &dir).into_bytes();
            }
        }
    }

    fn headers_gauge() -> String {
        gauge(s::HEADERS_TITLE, s::HEADERS_TEXT)
    }

    fn headers_problem(why: &str, todo: &str) -> String {
        let what = s::headers_failed(Clean::line(why, cap::PROBLEM).as_str());
        problem(s::HEADERS_FAILED_TITLE, [&what, s::HEADERS_FAILED_WHY, todo], true)
    }

    #[test]
    fn the_headers_are_fetched_once_a_snapshot() {
        // autorewritten
        let mut t = Test::new();
        assert_eq!(t.app.header_dir(&mut t.user), Ok(None), "it kept none");

        let mut older = headers_written();
        older.0[0] = Put::File("h/a", "AAA");
        let mut t = Test::with([headers_written(), older, headers_written()]);
        keeps_headers(&mut t);
        t.put("h/stale", "stale");
        let dir = t.dir().join(HEADERS_DIR);
        for _ in 0..2 {
            assert_eq!(t.app.header_dir(&mut t.user), Ok(Some(dir.clone())));
            assert_eq!(t.app.headers, Some((dir.clone(), some(SNAP))));
            assert_eq!(*t.did.borrow(), [HEADERS_RUN], "once");
        }
        assert_eq!(t.user.seen, [headers_gauge()]);
        assert_eq!(t.raw(), ["said"]);
        assert_eq!(t.kept(), ["h/a: aaa", "h/b: bbbb"]);
        // Another snapshot's.
        t.app.snap = some(OLDER);
        assert_eq!(t.app.header_dir(&mut t.user), Ok(Some(dir.clone())));
        assert_eq!(t.app.headers, Some((dir.clone(), some(OLDER))));
        assert_eq!(t.kept(), ["h/a: AAA", "h/b: bbbb"]);
        // The directory gone.
        sys::wipe_dir(&dir);
        assert_eq!(t.app.header_dir(&mut t.user), Ok(Some(dir)));
        assert_eq!(t.did()[1..], [HEADERS_RUN.replace(SNAP, OLDER), HEADERS_RUN.replace(SNAP, OLDER)]);

        // No snapshot chosen: none named.
        let mut t = Test::with([headers_written()]);
        keeps_headers(&mut t);
        t.app.snap = None;
        let dir = t.dir().join(HEADERS_DIR);
        assert_eq!(t.app.header_dir(&mut t.user), Ok(Some(dir.clone())));
        assert_eq!(t.app.headers, Some((dir, None)));
        assert_eq!(t.did(), [HEADERS_RUN.replace(" --snapshot a7f3c901", "")]);
    }

    #[test]
    fn headers_that_arent_as_said_are_a_problem() {
        // autorewritten
        let mut bad = bad_ends(HEADERS_ANSWER, "bko-holt luks-headers: ");
        for (from, to) in
            [("DIR/h\"", "DIR/x\""), ("\"dir\"", "\"to\""), ("/h/a", "/h/b"), (":3", ":2"), ("\"headers\"", "\"files\"")]
        {
            assert!(HEADERS_ANSWER.contains(from), "{from}");
            bad.push((ended(Some(0), HEADERS_ANSWER.replacen(from, to, 1).as_bytes()), None));
        }
        for (end, words) in bad {
            let case = format!("{end:?}");
            let raw = raw_lines(&end);
            let mut t = Test::with([(headers_written().0, end)]);
            keeps_headers(&mut t);
            assert_eq!(t.app.header_dir(&mut t.user), Err(Go::Back), "{case}");
            assert_eq!(t.app.raw, raw, "{case}");
            let words = words.as_deref().unwrap_or(s::HEADERS_NOT_WRITTEN);
            let screens = [headers_gauge(), headers_problem(words, s::HEADERS_FAILED_TODO)];
            assert_eq!(t.user.seen, screens, "{case}");
            assert_eq!(t.did(), [HEADERS_RUN]);
            assert!(t.kept().is_empty() && !t.dir().join(HEADERS_DIR).exists() && t.app.headers.is_none(), "{case}");
        }
        // One more or fewer than the layout kept.
        for count in [1, 3] {
            let mut t = Test::with([headers_written()]);
            keeps_headers(&mut t);
            t.app.layout_headers = count;
            assert_eq!(t.app.header_dir(&mut t.user), Err(Go::Back));
            assert_eq!(t.user.seen[1..], [headers_problem(s::HEADERS_NOT_WRITTEN, s::HEADERS_FAILED_TODO)]);
            assert!(t.kept().is_empty());
        }
    }

    #[test]
    fn long_words_about_headers_are_cut() {
        let mut t = Test::with([refused("other", &"x".repeat(3000))]);
        keeps_headers(&mut t);
        assert_eq!(t.app.header_dir(&mut t.user), Err(Go::Back));
        assert_eq!(t.user.seen[1..], [headers_problem(&"x".repeat(3000), s::HEADERS_FAILED_TODO)]);
    }

    #[test]
    fn a_mismatch_says_whose_layout_it_was() {
        // autorewritten
        for (code, own, none_in_backup, todo) in [
            ("header_mismatch", false, true, s::HEADERS_MISMATCH_STICK_TODO),
            ("header_mismatch", false, false, s::HEADERS_MISMATCH_UNASKED_TODO),
            ("header_mismatch", true, false, s::HEADERS_FAILED_TODO),
            ("header_mismatch", true, true, s::HEADERS_FAILED_TODO),
            ("other", false, true, s::HEADERS_FAILED_TODO),
            ("other", false, false, s::HEADERS_FAILED_TODO),
        ] {
            let mut t = Test::with([refused(code, "no")]);
            keeps_headers(&mut t);
            t.app.layout_own = own;
            t.app.layout_none_in_backup = none_in_backup;
            assert_eq!(t.app.header_dir(&mut t.user), Err(Go::Back));
            assert_eq!(t.user.seen[1..], [headers_problem("no", todo)], "{code} {own} {none_in_backup}");
        }
    }

    #[test]
    fn headers_that_cant_be_asked_for() {
        // autorewritten
        let cases: [Without<Test>; 5] = [
            (s::LAYOUT_OLD_HEADERS, |t| t.in_folder(old_folder())),
            // Not in an old stick's folder, but of one by its path.
            (s::LAYOUT_OLD_HEADERS, |t| t.app.snaps[0].path = some("/mnt/bko-src")),
            (s::HEADERS_NO_REPO, |t| t.app.layout = None),
            (s::HEADERS_NO_REPO, |t| t.app.password = None),
            (s::HEADERS_NO_REPO, |t| t.machine().repo_url = None),
        ];
        for (why, spoil) in cases {
            let mut t = Test::new();
            keeps_headers(&mut t);
            t.put("h/a", "another's");
            t.app.headers = Some((t.dir().join(HEADERS_DIR), some(OLDER)));
            spoil(&mut t);
            assert_eq!(t.app.header_dir(&mut t.user), Err(Go::Back));
            assert_eq!(t.user.seen, [headers_problem(why, s::HEADERS_FAILED_TODO)]);
            // The headers of another snapshot stay until these are asked for.
            let wiped = why == s::HEADERS_NO_REPO;
            assert_eq!((t.app.headers.is_none(), t.kept().is_empty()), (wiped, wiped), "{why}");
            assert!(t.did().is_empty());
        }
        // No bko-holt: back, and nothing to say.
        let mut t = Test::new();
        keeps_headers(&mut t);
        t.put("h/a", "stale");
        t.app.holt = None;
        assert_eq!(t.app.header_dir(&mut t.user), Err(Go::Back));
        assert!(t.user.seen.is_empty() && t.kept().is_empty());
    }
}
