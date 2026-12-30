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
fn parsed(bytes: &[u8]) -> Option<Value> {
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
    fn read_backup(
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
        let layout = parsed(&bytes).ok_or_else(unreadable)?;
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
        let Some(run) = self.read_backup(ui, &command, gauge, wipe)? else { return Ok(Own::NotAsked) };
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

impl App {
    /// Whether the stick holds a copy of the chosen machine's layout, and
    /// it is another layout than OWN's (compared as JSON).  No machine, no
    /// copy, a refusal: false, nothing to say.
    fn differs_from_stick(&mut self, own: &Path) -> bool {
        let Some(m) = self.chosen().cloned() else { return false };
        if !install_id_ok(&m.install_id) {
            return false;
        }
        let out = self.session.path(STICK_NAME);
        sys::wipe_file(&out);
        let Some(cmd) = self.holt_cmd(&HoltCmd::StickCopy { install_id: &m.install_id, out: &out }) else { return false };
        let x = wait(self.sys.start(cmd), &mut *self.sys);
        let version = self.version.clone();
        let doc = document(&x, "bko-holt-stick-copy").and_then(|v| same_version(v, COPY_SCHEMA, version.as_deref()));
        let size = std::fs::symlink_metadata(&out).ok().filter(|f| f.is_file()).map(|f| f.len());
        let theirs = match doc {
            Ok(v) if x.code == Some(0) && v.get_str("install_id").is_some_and(|i| i.eq_ignore_ascii_case(&m.install_id)) && size.is_some() && v.get_u64("bytes") == size => std::fs::read(&out).ok(),
            _ => None,
        };
        sys::wipe_file(&out);
        let parse = |b: &[u8]| std::str::from_utf8(b).ok().and_then(|t| crate::json::parse(t).ok());
        match (theirs, std::fs::read(own).ok()) {
            (Some(a), Some(b)) => match (parse(&a), parse(&b)) {
                (Some(a), Some(b)) => a != b,
                _ => a != b,
            },
            _ => false,
        }
    }

    /// The stick's copy of the chosen machine's layout; ASKED: the
    /// snapshot was asked for its own first, and holds none.  Err is why
    /// there is none.
    fn stick_layout(&mut self, asked: bool) -> Result<PathBuf, NoLayout> {
        let r = self.stick_copy(asked);
        r.map_err(|mut n| {
            n.none_in_backup = asked;
            n
        })
    }

    fn stick_copy(&mut self, asked: bool) -> Result<PathBuf, NoLayout> {
        let Some(m) = self.chosen().cloned() else {
            return Err(NoLayout::said(if asked { s::LAYOUT_NONE_TYPED_IN_BACKUP } else { s::LAYOUT_NONE_TYPED }));
        };
        if !install_id_ok(&m.install_id) {
            return Err(NoLayout::said(super::strings::LAYOUT_NO_ID));
        }
        let out = self.session.path(NAME);
        sys::wipe_file(&out);
        let Some(cmd) = self.holt_cmd(&HoltCmd::StickCopy { install_id: &m.install_id, out: &out }) else {
            return Err(NoLayout::said(super::strings::LAYOUT_NO_HOLT));
        };
        let x = wait(self.sys.start(cmd), &mut *self.sys);
        self.raw = raw_lines(&x);
        let version = self.version.clone();
        let doc = document(&x, "bko-holt-stick-copy").and_then(|v| same_version(v, COPY_SCHEMA, version.as_deref()));
        let size = std::fs::symlink_metadata(&out).ok().filter(|f| f.is_file()).map(|f| f.len());
        match doc {
            // bko-holt's word for it, and the file it says it wrote.
            Ok(v) if x.code == Some(0) && v.get_str("install_id").is_some_and(|i| i.eq_ignore_ascii_case(&m.install_id)) && size.is_some() && v.get_u64("bytes") == size => {
                self.layout = Some(out.clone());
                // A bko-holt from before open question 12 says none: it
                // refused such a layout.
                self.layout_headers = v.get_u64("luks_headers").unwrap_or(0);
                self.layout_for = self.snap.clone();
                self.layout_own = false;
                Ok(out)
            }
            Ok(_) => {
                sys::wipe_file(&out);
                Err(NoLayout::said(super::strings::LAYOUT_NOT_WRITTEN))
            }
            Err(why) => {
                sys::wipe_file(&out);
                // bko-holt's line names itself; the words before it do too.
                let why = why.strip_prefix("bko-holt stick --copy: ").unwrap_or(&why);
                Err(NoLayout { what: super::strings::layout_refused(why), none_on_stick: is_refusal(&x, "no_layout"), none_in_backup: false })
            }
        }
    }
}

impl App {
    /// The headers' directory gone, its files zeroed first.
    pub(crate) fn forget_headers(&mut self) {
        if let Some((d, _)) = self.headers.take() {
            sys::wipe_dir(&d);
        }
    }

    /// The directory of the LUKS2 headers the layout kept, fetched from
    /// the chosen snapshot the first time (None: it kept none).  Err is
    /// where to go, its problem screen shown.
    pub(crate) fn header_dir(&mut self, ui: &mut dyn Ui) -> Result<Option<PathBuf>, Go> {
        if self.layout_headers == 0 {
            return Ok(None);
        }
        // An old stick's snapshot is of /mnt/bko-src: no headers in it
        // (bko-stick-restore refuses the same), whatever folder it is in.
        if self.snap_from_old_folder() || self.snap_elsewhere().is_some() {
            return Err(self.headers_failed(ui, s::LAYOUT_OLD_HEADERS));
        }
        if let Some((d, from)) = &self.headers {
            if *from == self.snap && d.is_dir() {
                return Ok(Some(d.clone()));
            }
        }
        self.forget_headers();
        let (Some(layout), Some(t), Some(pw)) = (self.layout.clone(), self.target(), self.password.clone()) else {
            return Err(self.headers_failed(ui, s::HEADERS_NO_REPO));
        };
        let dir = self.session.path(HEADERS_DIR);
        sys::wipe_dir(&dir);
        let snap = self.snap.clone();
        let key = self.ssh_key_for(&t.place.url);
        let login = self.repo_file_for(&t.place.url);
        let c = HoltCmd::LuksHeaders { layout: &layout, dir: &dir, repo: &t.place.url, repo_file: login.as_deref(), password_file: &pw, ssh_key: key.as_deref(), snapshot: snap.as_deref() };
        if let Some(f) = self.holt_lack(&c) {
            return Err(self.problem(ui, Problem::holt_lacks(s::SCR_DISKS, f)));
        }
        let Some(mut cmd) = self.holt_cmd(&c) else {
            return Err(Go::Back);
        };
        cmd.timeout_ms = HEADERS_MS;
        // Cancelled or timed out: bko-holt (and the archiver, in its group)
        // was killed before its own undo, so what it wrote goes here.
        let x = match self.run_job(ui, s::SCR_DISKS, s::HEADERS_TITLE, Clean::ours(s::HEADERS_TEXT), cmd) {
            Ok(x) => x,
            Err(g) => {
                sys::wipe_dir(&dir);
                return Err(g);
            }
        };
        let version = self.version.clone();
        let doc = document(&x, "bko-holt-luks-headers").and_then(|v| same_version(v, HEADERS_SCHEMA, version.as_deref()));
        match doc {
            Ok(v) if x.code == Some(0) && v.get_str("dir") == dir.to_str() && headers_there(&v, &dir, self.layout_headers) => {
                self.headers = Some((dir.clone(), snap));
                Ok(Some(dir))
            }
            Ok(_) => {
                sys::wipe_dir(&dir);
                Err(self.headers_failed(ui, s::HEADERS_NOT_WRITTEN))
            }
            Err(why) => {
                sys::wipe_dir(&dir);
                let why = why.strip_prefix("bko-holt luks-headers: ").unwrap_or(&why).to_string();
                // Another snapshot's headers than the layout's: the stick's
                // copy, used for a backup that holds no layout of its own,
                // is another backup's (open question 15).
                let todo = match (is_refusal(&x, "header_mismatch"), self.layout_own, self.layout_none_in_backup) {
                    (true, false, true) => s::HEADERS_MISMATCH_STICK_TODO,
                    (true, false, false) => s::HEADERS_MISMATCH_UNASKED_TODO,
                    _ => s::HEADERS_FAILED_TODO,
                };
                Err(self.headers_failed_todo(ui, &why, todo))
            }
        }
    }

    /// The headers couldn't be fetched: why, Try again, Back, Report.
    fn headers_failed(&mut self, ui: &mut dyn Ui, why: &str) -> Go {
        self.headers_failed_todo(ui, why, s::HEADERS_FAILED_TODO)
    }

    /// The same, with TODO's words for what to do.
    fn headers_failed_todo(&mut self, ui: &mut dyn Ui, why: &str, todo: &str) -> Go {
        let p = Problem {
            code: "headers_failed",
            screen: s::SCR_DISKS,
            title: s::HEADERS_FAILED_TITLE.to_string(),
            what: s::headers_failed(Clean::line(why, cap::PROBLEM).as_str()),
            why: s::HEADERS_FAILED_WHY.to_string(),
            todo: todo.to_string(),
            fixes: Vec::new(),
            again: true,
            back: Some(Go::Back),
        };
        self.problem(ui, p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_install_id_is_passed_on() {
        assert!(install_id_ok("0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90"));
        assert!(install_id_ok("0B7E3C52-8D1F-4A6E-9C3B-2F5D7A1E4B90"));
        for bad in ["", "../../etc", "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b9", "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 ", "--json", "0b7e3c52_8d1f_4a6e_9c3b_2f5d7a1e4b90"] {
            assert!(!install_id_ok(bad), "{bad}");
        }
    }
}
