//! The layout file every `bko-holt load` of this session reads: the disk
//! layout the chosen snapshot's own system.json carries, else the one the
//! chosen machine's system.json on the stick carries, written once a
//! snapshot into the session's directory (0700).
//!
//! First the snapshot's own (holt-json.md's open question 15, approved
//! 2026-11-26; stick-config.md's "Which copy wins", step 2): once the
//! password is in and the snapshot chosen, `bko-holt snapshot-layout OUT
//! --repo URL --password-file FILE --snapshot ID [--install-id ID] --json`
//! reads `/.bko-holt/system.json` from that snapshot, checks it as `stick
//! --copy` checks the stick's (and that it is the chosen machine's), and
//! writes its `layout` to OUT.  The stick's copy is some backup's (the
//! newest one the stick was plugged in for), so only the snapshot's own is
//! the layout of the backup restored.  A snapshot that holds none (a backup
//! from before the backup tool kept one, bko-holt's `no_system_json`) falls
//! back to the stick's copy, as before; any other failure is a problem
//! screen, never that fallback.  A bko-holt whose api document doesn't list
//! `snapshot_layout` isn't asked: the stick's copy, as before.
//!
//! Not every snapshot without one is from before (holt-json.md's open
//! question 22, approved 2026-11-26): the backup tool tags a snapshot whose
//! read-back failed `bko-unchecked`, and the stick's system.json says since
//! when the machine's backups hold their own (`layouts_since`).  For a
//! snapshot so tagged, or one at or after that time, `no_system_json` is a
//! problem screen ("this backup's layout is missing"), never the stick's
//! copy: that is some other backup's layout.
//!
//! Disks says where the layout came from (rescue-screens.md, Snapshot):
//! the backup's own, when the stick's copy of the chosen machine (`stick
//! --copy` into a second file, compared as JSON and wiped) is another
//! layout: "This backup's disk layout differs from the stick's copy; the
//! backup's is used"; and the stick's copy for a backup that holds none,
//! with when the stick's copy was written (stick-config.md's "Which copy
//! wins", step 3).  A layout from a bko-holt that can't ask, or for a
//! typed address, says nothing.  When the stick's bko-holt doesn't list
//! `layouts_since` (open question 32) and the machine's row has no such
//! member (not even null), the stick's copy is still used, but Disks says
//! the backup may have been made since its backups began to keep one:
//! such a bko-holt drops the time.  A row with the member, null or a time,
//! is from a bko-holt that passes it on (from 26a79e4a), and is trusted.
//!
//! The stick's copy: `bko-holt stick --copy INSTALL_ID OUT --json`
//! (holt-json.md's open question 8, approved 2026-11-26).
//!
//! bko-holt finds the config partition as `stick --json` did, checks the
//! machine's system.json against its `.sha256`, and writes the dump it
//! carries (its `layout`) to OUT, a new 0600 file: parsed from the bytes it
//! checked, with no second read, and printed as dump prints it.  So
//! bko-rescue mounts nothing to have it and reads no FAT (D11), and what
//! load reads is the JSON whose checksum was checked.  bko-holt's
//! refusal (no layout in system.json, a checksum gone bad since, a layout
//! load won't take) is shown in its words on the Disks screen.  A typed
//! location has no system.json on the stick: only the snapshot's own then,
//! asked with no install ID, and without it a screen says there is none.
//!
//! A layout that kept LUKS2 headers (`dump --keep-luks-header`, Ubuntu
//! Core's encryption always: the copy document's `luks_headers` counts
//! them) needs their files, which the backup holds (holt-json.md's open
//! question 12, approved 2026-11-26).  Once the password is in and the
//! snapshot chosen, before the first plan, `bko-holt luks-headers LAYOUT
//! DIR --repo URL --password-file FILE --snapshot ID --json` fetches them
//! into DIR, `h` in the session's directory: bko-holt makes it 0700, each
//! header 0600, checked against the dump's size and SHA-256 (the layout's:
//! the snapshot's own, so its headers match).  Every load then gets
//! `--luks-header-dir DIR`.  Another snapshot finds its layout and fetches
//! them again; the session's end wipes them with the rest (key material).

use std::path::{Path, PathBuf};

use super::holt_args::HoltCmd;
use super::strings as s;
use super::sys;
use super::{document, raw_lines, same_version, wait, App, Go, Problem};
use crate::text::{cap, Clean};
use crate::ui::Ui;

/// Its name in the session's directory.
pub const NAME: &str = "layout.json";

/// The `bko-holt-stick-copy` schema read.
pub const COPY_SCHEMA: u64 = 1;

/// The headers' directory's name in the session's directory.
pub const HEADERS_DIR: &str = "h";

/// The `bko-holt-luks-headers` schema read.
pub const HEADERS_SCHEMA: u64 = 1;

/// The `bko-holt-snapshot-layout` schema read.
pub const SNAP_SCHEMA: u64 = 1;

/// How long reading a snapshot's system.json may take: one file, a dump
/// inside, but the archiver first loads the repository's index, which a
/// big repository over a slow link takes minutes for (load's own restore
/// has no cap).  The gauge's Back stops it before then.
pub const SNAP_MS: u64 = 1_800_000;

/// The most an old stick's saved layout may be (a dump of many disks is
/// well under 1 MiB).
pub const OLD_LAYOUT_MAX: usize = 16 * 1024 * 1024;

/// `YYYYMMDD-HHMMSS` (UTC) as seconds since 1970.
fn stamp_time(s: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s.get(r).and_then(|x| x.parse::<i64>().ok());
    let (y, mo, d) = (n(0..4)?, n(4..6)?, n(6..8)?);
    let (h, mi, se) = (n(9..11)?, n(11..13)?, n(13..15)?);
    if s.len() != 15 || !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    Some(super::time::days_from_civil(y, u32::try_from(mo).ok()?, u32::try_from(d).ok()?) * 86_400 + h * 3600 + mi * 60 + se)
}

/// The stick's copy's file in the session's directory, compared with the
/// snapshot's own and wiped.
const STICK_NAME: &str = "stick-layout.json";

/// How long a fetch may take: two Ubuntu Core headers are 13 MiB, a big
/// keyslots area 128 MiB each, over the network.
pub const HEADERS_MS: u64 = 600_000;

/// Whether the document V names COUNT headers, each a plain file in DIR.
fn headers_there(v: &crate::json::Value, dir: &Path, count: u64) -> bool {
    let rows = v.get_arr("headers").map(Vec::as_slice).unwrap_or(&[]);
    rows.len() as u64 == count
        && rows.iter().all(|r| {
            let file = r.get_str("file").unwrap_or("");
            let plain = !file.is_empty() && !file.starts_with('.') && !file.contains('/');
            let p = dir.join(file);
            plain && r.get_str("path") == p.to_str() && std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() && Some(m.len()) == r.get_u64("bytes"))
        })
}

/// An install ID as bko-holt names a machine: a UUID's shape, so nothing
/// else ever reaches its argument list.
pub fn install_id_ok(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, &c)| if matches!(i, 8 | 13 | 18 | 23) { c == b'-' } else { c.is_ascii_hexdigit() })
}

/// Why there is no layout file: the words, and whether bko-holt said the
/// machine's system.json carries none (`no_layout`: none written, or left
/// out by the backup tool for the stick's room, holt-json.md's open
/// question 16), which the Disks screen answers with its own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoLayout {
    pub what: String,
    pub none_on_stick: bool,
    /// The snapshot was asked for its own, and holds none (`no_system_json`).
    pub none_in_backup: bool,
}

impl NoLayout {
    fn said(what: &str) -> NoLayout {
        NoLayout { what: what.to_string(), none_on_stick: false, none_in_backup: false }
    }
}

/// What the snapshot said of its own layout.
enum Own {
    /// Written: the layout file.
    Written(PathBuf),
    /// It holds none (`no_system_json`).
    NoneThere,
    /// Not asked: a bko-holt that can't, or nothing to ask with.
    NotAsked,
}

/// Why the layout file isn't there: no layout (a screen of its own), or
/// where to go, its problem screen shown.
#[derive(Debug)]
pub(crate) enum LayoutErr {
    None(NoLayout),
    Go(Go),
}

/// Whether a run's standard output is bko-holt's refusal CODE.
fn is_refusal(x: &sys::Output, code: &str) -> bool {
    let v = std::str::from_utf8(&x.stdout).ok().and_then(|t| crate::json::parse(t.trim()).ok());
    v.is_some_and(|v| v.get_str("format") == Some("bko-holt-error") && v.get_str("code") == Some(code))
}

impl App {
    /// The layout file and its headers' count gone, the file zeroed first.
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
    /// the same file.  Err is why there is none.
    pub(crate) fn layout_file(&mut self, ui: &mut dyn Ui) -> Result<PathBuf, LayoutErr> {
        if let Some(p) = &self.layout {
            if p.is_file() && self.layout_for == self.snap {
                return Ok(p.clone());
            }
        }
        self.forget_headers();
        self.forget_layout();
        // An old stick's snapshot (in its old folder or one moved to the
        // one layout): the layout saved with it.
        if self.snap_from_old_folder() {
            return self.old_layout().map_err(LayoutErr::None);
        }
        // The snapshot's own first, then the stick's copy.
        let asked = match self.snapshot_layout(ui).map_err(LayoutErr::Go)? {
            Own::Written(p) => {
                if self.differs_from_stick(&p) {
                    self.layout_note = Some(s::LAYOUT_DIFFERS.to_string());
                }
                return Ok(p);
            }
            Own::NoneThere => true,
            Own::NotAsked => false,
        };
        let p = self.stick_layout(asked).map_err(LayoutErr::None)?;
        if asked {
            self.layout_none_in_backup = true;
            if let Some(m) = self.chosen().cloned() {
                // A bko-holt that doesn't pass layouts_since on (open
                // question 32): the backup may be one made since then
                // without its own.  A row with the member, even null, is
                // from a bko-holt that passes it on (from 26a79e4a).
                let when = self.machine_when(&m);
                self.layout_note = Some(if self.holt_since || m.layouts_since_sent {
                    s::layout_from_stick(&when)
                } else {
                    s::layout_from_stick_unsure(&when)
                });
            }
        }
        Ok(p)
    }

    /// An old stick's folder's layout for the chosen snapshot (scan.rs;
    /// bko-stick-restore's choice): the newest of its `layouts/STAMP.json`
    /// saved no later than the snapshot, else its `layout.json`.  Its
    /// snapshots are of `/mnt/bko-src` and carry none of their own, and
    /// their `/mnt/bko-src/.bko-holt/system.json` is the installed
    /// system's, never asked.  Copied into the session's directory: the
    /// folder is only read.  Err is why there is none.
    fn old_layout(&mut self) -> Result<PathBuf, NoLayout> {
        let f = self.store_found().cloned().ok_or_else(|| NoLayout::said(s::LAYOUT_OLD_NONE))?;
        let snap = self.snap.as_ref().and_then(|id| self.snaps.iter().find(|x| &x.id == id)).cloned().ok_or_else(|| NoLayout::said(s::LAYOUT_OLD_NONE))?;
        let stamp = super::time::stamp(snap.time);
        let src = f.old_layout_for(&stamp).ok_or_else(|| NoLayout::said(s::LAYOUT_OLD_NONE))?.to_string();
        let saved = f.layouts.iter().find(|l| l.path == src).map(|l| l.stamp.clone());
        let bytes = self.sys.read(Path::new(&src), OLD_LAYOUT_MAX).ok_or_else(|| NoLayout::said(s::LAYOUT_OLD_UNREADABLE))?;
        let v = std::str::from_utf8(&bytes).ok().and_then(|t| crate::json::parse(t).ok()).ok_or_else(|| NoLayout::said(s::LAYOUT_OLD_UNREADABLE))?;
        let headers = v.at(&["storage", "luks_headers"]).and_then(crate::json::Value::as_array).map_or(0, Vec::len);
        let out = self.session.bytes_file(NAME, &bytes).map_err(|_| NoLayout::said(s::LAYOUT_OLD_UNREADABLE))?;
        self.layout = Some(out.clone());
        self.layout_headers = headers as u64;
        self.layout_for = self.snap.clone();
        self.layout_own = false;
        let when = saved.as_deref().and_then(stamp_time).map(|t| super::time::Zone::Utc.show(t, 0));
        self.layout_note = Some(s::layout_from_old(when.as_deref()));
        Ok(out)
    }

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

    /// The chosen snapshot's own layout (open question 15).  Err is where
    /// to go, its problem screen shown.
    fn snapshot_layout(&mut self, ui: &mut dyn Ui) -> Result<Own, Go> {
        let (Some(t), Some(pw), Some(snap)) = (self.target(), self.password.clone(), self.snap.clone()) else { return Ok(Own::NotAsked) };
        if !self.snapshot_layouts {
            return Ok(Own::NotAsked);
        }
        let id = self.chosen().map(|m| m.install_id.clone());
        if id.as_deref().is_some_and(|i| !install_id_ok(i)) {
            // Not asked: the stick's copy then says the ID is bad, in
            // its own words (LAYOUT_NO_ID), not as bko-holt's answer.
            return Ok(Own::NotAsked);
        }
        let out = self.session.path(NAME);
        sys::wipe_file(&out);
        let key = self.ssh_key_for(&t.place.url);
        let login = self.repo_file_for(&t.place.url);
        let c = HoltCmd::SnapshotLayout { out: &out, repo: &t.place.url, repo_file: login.as_deref(), password_file: &pw, ssh_key: key.as_deref(), snapshot: &snap, install_id: id.as_deref() };
        // A problem screen, never the stick's copy in its place: this
        // backup's own was asked for.
        if let Some(f) = self.holt_lack(&c) {
            return Err(self.problem(ui, Problem::holt_lacks(s::SCR_DISKS, f)));
        }
        let Some(mut cmd) = self.holt_cmd(&c) else {
            return Ok(Own::NotAsked);
        };
        cmd.timeout_ms = SNAP_MS;
        let x = match self.run_job(ui, s::SCR_DISKS, s::SNAP_LAYOUT_TITLE, Clean::ours(s::SNAP_LAYOUT_TEXT), cmd) {
            Ok(x) => x,
            Err(g) => {
                sys::wipe_file(&out);
                return Err(g);
            }
        };
        let version = self.version.clone();
        let doc = document(&x, "bko-holt-snapshot-layout").and_then(|v| same_version(v, SNAP_SCHEMA, version.as_deref()));
        let size = std::fs::symlink_metadata(&out).ok().filter(|f| f.is_file()).map(|f| f.len());
        match doc {
            Ok(v) if x.code == Some(0)
                && v.get_str("snapshot") == Some(snap.as_str())
                && id.as_deref().is_none_or(|i| v.get_str("install_id").is_some_and(|g| g.eq_ignore_ascii_case(i)))
                && size.is_some()
                && v.get_u64("bytes") == size =>
            {
                self.layout = Some(out.clone());
                self.layout_headers = v.get_u64("luks_headers").unwrap_or(0);
                self.layout_for = Some(snap);
                self.layout_own = true;
                Ok(Own::Written(out))
            }
            Ok(_) => {
                sys::wipe_file(&out);
                Err(self.snapshot_layout_failed(ui, s::SNAP_LAYOUT_NOT_WRITTEN))
            }
            Err(_) if is_refusal(&x, "no_system_json") => {
                // A backup from before the backup tool kept one: the
                // stick's copy, as before.  Unless it should hold one
                // (open question 22).
                sys::wipe_file(&out);
                // DECISION(snapshot-without-layout): a recent backup that lacks its own layout is a
                // problem screen; an old one gets the stick's copy. Alternative: always offer the
                // stick's copy, with a warning. User, 2026-11-26.
                match self.layout_missing(&snap) {
                    Some(what) => Err(self.layout_missing_problem(ui, what)),
                    None => Ok(Own::NoneThere),
                }
            }
            Err(why) => {
                sys::wipe_file(&out);
                let why = why.strip_prefix("bko-holt snapshot-layout: ").unwrap_or(&why).to_string();
                Err(self.snapshot_layout_failed(ui, &why))
            }
        }
    }

    /// Why the snapshot SNAP, which holds no system.json, should have held
    /// one (open question 22): it is tagged `bko-unchecked`, or it is at or
    /// after the chosen machine's `layouts_since`.  None: a backup from
    /// before, which the stick's copy serves.  A snapshot not in the list
    /// is judged by neither.
    pub(crate) fn layout_missing(&self, snap: &str) -> Option<String> {
        let s = self.snaps.iter().find(|x| x.id == snap)?;
        if s.unchecked() {
            return Some(s::LAYOUT_MISSING_UNCHECKED.to_string());
        }
        let m = self.chosen()?;
        let since = m.layouts_since_secs()?;
        if s.time < since {
            return None;
        }
        let when = if since == i64::MIN {
            "a time this stick can't read".to_string()
        } else {
            match self.zone_of(m) {
                super::time::Zone::Offset => super::time::Zone::Utc.show(since, 0),
                z => z.show(since, 0),
            }
        };
        Some(s::layout_missing_since(&when))
    }

    /// The snapshot holds no layout, though it should: WHAT, Back, Report.
    /// Never the stick's copy, and Try again would say the same.
    fn layout_missing_problem(&mut self, ui: &mut dyn Ui, what: String) -> Go {
        let p = Problem {
            code: "layout_missing",
            screen: s::SCR_DISKS,
            title: s::LAYOUT_MISSING_TITLE.to_string(),
            what,
            why: s::LAYOUT_MISSING_WHY.to_string(),
            todo: s::LAYOUT_MISSING_TODO.to_string(),
            fixes: Vec::new(),
            again: false,
            back: Some(Go::Back),
        };
        self.problem(ui, p)
    }

    /// The snapshot's layout couldn't be had: why, Try again, Back, Report.
    fn snapshot_layout_failed(&mut self, ui: &mut dyn Ui, why: &str) -> Go {
        let p = Problem {
            code: "snapshot_layout_failed",
            screen: s::SCR_DISKS,
            title: s::SNAP_LAYOUT_FAILED_TITLE.to_string(),
            what: s::snap_layout_failed(Clean::line(why, cap::PROBLEM).as_str()),
            why: s::SNAP_LAYOUT_FAILED_WHY.to_string(),
            todo: s::SNAP_LAYOUT_FAILED_TODO.to_string(),
            fixes: Vec::new(),
            again: true,
            back: Some(Go::Back),
        };
        self.problem(ui, p)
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
