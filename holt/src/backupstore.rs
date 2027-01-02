//! The backup store: the one layout every place that keeps backups uses
//! (docs/design/backup-store.md), here for the BSD rescue sticks
//! (docs/design/freebsd-stick-backup.md, build step 4).  On Linux
//! bko-store (Python) and bko-backup write it; the files are the same.
//!
//! ```text
//! <top of the file system>/backotter/
//!   README.txt              what this is
//!   store.json              {"format": "backotter-store", "schema": 1, "created": ...}
//!   machines/<install-id>/
//!     repo/                 the rustic repository (rustic-bko makes it)
//!     backups.txt           a line for each backup
//!     excluded.txt          the folders the last backup left out, if any
//!     README.txt            the machine, its disks, how to restore it
//!     logs/<UTC stamp>/     each run's logs
//! ```
//!
//! What says whether a backup was checked is its snapshot's tag
//! (`UNCHECKED`), and the repository wins over the store's files.  A run:
//!
//! 1. `Store::open`, `Store::machine`; rustic-bko makes or opens `repo_path`;
//!    `Machine::new_log` gives the run's folder.
//! 2. `system::system_json`; rustic-bko backs up with the tag `UNCHECKED`,
//!    and `Machine::record_unchecked` takes its `snapshots --json`.
//! 3. The read-back check passes, rustic-bko removes the tag, and
//!    `Machine::record_checked` takes its `snapshots --json`.
//! 4. A run that fails after step 1: `Machine::write_backups_txt`, when the
//!    repository can still be read.
//!
//! Nothing here runs a command or knows a file system: what differs between
//! systems comes in through `scan::Host` and `Readme::restore`.  Nothing
//! here takes a password.  How a file is written, so that a power cut
//! leaves the old one or the new one: `files`.
//!
//! Left out, against bko-store: what only Linux sticks need (moving an old
//! stick's folder, `q46`; raw volumes, `raw-*`; `gaps`; the root folder's
//! own metadata, `root-meta` and `root-compare`).

pub mod cmd;
mod files;
pub mod scan;
pub mod snaps;
pub mod system;

use crate::json::{self, Obj};
use crate::report::{human, rfc3339};
use scan::clean;
use snaps::Snapshot;
use std::path::{Path, PathBuf};

/// The store's folder at the top of its file system, and what is in it.
pub const STORE: &str = "backotter";
pub const STORE_JSON: &str = "store.json";
pub const README: &str = "README.txt";
pub const MACHINES: &str = "machines";
pub const REPO: &str = "repo";
/// A repository being made.
const REPO_NEW: &str = "repo.new";
pub const BACKUPS_TXT: &str = "backups.txt";
pub const EXCLUDED_TXT: &str = "excluded.txt";
pub const LOGS: &str = "logs";
/// What the last run was to save, and how far it came: `LastRun`.
pub const LAST_RUN: &str = "last-run.json";
/// Packs of a run that was cut off, which aren't whole.
pub const CUT_OFF: &str = "cut-off";
/// The log of a backup's read-back check, in its run's folder in `logs/`.
pub const CHECK_LOG: &str = "rustic-check.log";
/// At the top of the file system: the last checked backup on it.
pub const RESTORABLE: &str = "restorable.json";
/// store.json's `format` and `schema`.
pub const FORMAT: &str = "backotter-store";
pub const SCHEMA: u64 = 1;

/// The most of one of the store's own files read back.
const FILE_MAX: u64 = 1 << 20;

/// The store's own README.txt: bko-store's, byte for byte.
const STORE_README: &str = "\
BackOtter backups.

This folder holds the backups BackOtter made of one or more computers, one
folder per computer under machines/, named by the computer's install ID
(/var/lib/backotter/install-id on it, or root-<UUID> for a computer that never
ran BackOtter: its root filesystem's UUID).

Each machines/<ID>/ has:
  repo/         a rustic repository (restic reads it too), encrypted with the
                password set when it was made.  The password is stored nowhere:
                without it, nobody can read these backups.
  README.txt    the computer's name, its system and disks, and how to restore it
  backups.txt   one line per backup: its name, whether its read-back check
                passed (\"checked\"), the computer's name, the snapshot's ID
  logs/         each backup run's logs

Each backup (snapshot) carries the computer's disk layout in
/.bko-holt/system.json, so it can be restored onto empty disks by itself.

To restore: boot the computer from a BackOtter rescue stick and choose the
restore; it finds this folder on the disks it can see.  By hand, see the
computer's README.txt.
";

/// Whether ID can name a machine's folder: letters, digits, `.`, `_` and
/// `-`, at most 64, not starting with a dot.
pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

// ---- the store ---------------------------------------------------------------

/// A store, open for writing: `backotter/` at the top of a file system.
#[derive(Debug)]
pub struct Store {
    path: PathBuf,
    repaired: bool,
}

impl Store {
    /// The store at the top of the file system mounted at TOP, each part
    /// made that is missing; NOW, seconds since 1970, is `created` in a new
    /// store.json.  A README.txt that is there stays as it is, and a
    /// store.json too, but for one a power cut left (`cut_short`).
    ///
    /// # Errors
    ///
    /// TOP isn't a folder; something in the way is a link or of the wrong
    /// kind; store.json is another program's, a later `BackOtter`'s or
    /// damaged; or a write failed.
    pub fn open(top: &Path, now: u64) -> Result<Self, String> {
        if !files::is_dir(top)? {
            return Err(format!("{} isn't there", top.display()));
        }
        let path = top.join(STORE);
        files::make_dir(&path)?;
        let p = path.join(STORE_JSON);
        let was = files::read(&p, FILE_MAX)?;
        let repaired = was.as_deref().is_some_and(cut_short);
        match was {
            Some(b) if !repaired => {
                check_store_json(&b).map_err(|e| format!("{} {e}", p.display()))?;
            }
            _ => files::write(&p, store_json(&rfc3339(now)).as_bytes(), 0o644)?,
        }
        let r = path.join(README);
        if files::read(&r, FILE_MAX)?.is_none() {
            files::write(&r, STORE_README.as_bytes(), 0o644)?;
        }
        files::make_dir(&path.join(MACHINES))?;
        Ok(Self { path, repaired })
    }

    /// The folder of the machine ID in the store at the top of the file system
    /// mounted at TOP, as it is: nothing is made or written, so TOP may be
    /// mounted read-only.  None where there is none.
    ///
    /// # Errors
    ///
    /// As `open` and `machine`, for what is there.
    pub fn look(top: &Path, id: &str) -> Result<Option<Machine>, String> {
        if !valid_id(id) {
            return Err(format!("{id:?} can't name a machine's folder"));
        }
        let store = top.join(STORE);
        let path = store.join(MACHINES).join(id);
        for d in [&store, &store.join(MACHINES), &path] {
            if !files::is_dir(d)? {
                return Ok(None);
            }
        }
        let p = store.join(STORE_JSON);
        if let Some(b) = files::read(&p, FILE_MAX)?.filter(|b| !cut_short(b)) {
            check_store_json(&b).map_err(|e| format!("{} {e}", p.display()))?;
        }
        files::is_dir(&path.join(REPO))?;
        Ok(Some(Machine {
            path,
            id: id.to_string(),
        }))
    }

    /// `.../backotter`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether `open` found a store.json that a power cut had left without
    /// its text, and wrote a new one: without it no scan lists the store's
    /// backups.
    pub fn repaired(&self) -> bool {
        self.repaired
    }

    /// The folder of the machine ID, made when missing.
    ///
    /// # Errors
    ///
    /// ID can't name one; something else is there, or in the place of its
    /// `repo/` (a link too: rustic-bko would follow it); or it can't be made.
    pub fn machine(&self, id: &str) -> Result<Machine, String> {
        if !valid_id(id) {
            return Err(format!("{id:?} can't name a machine's folder"));
        }
        let path = self.path.join(MACHINES).join(id);
        files::make_dir(&path)?;
        files::is_dir(&path.join(REPO))?;
        Ok(Machine {
            path,
            id: id.to_string(),
        })
    }
}

/// A new store.json, made at CREATED.
fn store_json(created: &str) -> String {
    let v = Obj::new()
        .set("format", FORMAT)
        .set("schema", SCHEMA)
        .set("created", created);
    v.build().pretty()
}

/// Whether B is what a power cut can leave of a store.json this program or
/// bko-store was writing: nothing, only NULs, or the start of its text,
/// whatever its time.  Nothing else is ever written over: it may be another
/// program's, or a later `BackOtter`'s.
fn cut_short(b: &[u8]) -> bool {
    let any = "0000-00-00T00:00:00Z";
    let whole = store_json(any);
    let time = whole.find(any).map_or(0..0, |i| i..i + any.len());
    let same = |(i, (&b, w)): (usize, (&u8, u8))| {
        b == w || (time.contains(&i) && w == b'0' && b.is_ascii_digit())
    };
    // (Without its last line's end alone it is whole JSON.)
    b.iter().all(|&b| b == 0)
        || (b.len() + 1 < whole.len() && b.iter().zip(whole.bytes()).enumerate().all(same))
}

/// What is wrong with the store.json B, of a store this program is to read
/// or write.
fn check_store_json(b: &[u8]) -> Result<(), String> {
    let v = std::str::from_utf8(b)
        .ok()
        .and_then(|t| json::parse(t.trim()).ok());
    let v = v.ok_or("is damaged: it isn't JSON.  This folder is left alone")?;
    if v.get_str("format") != Some(FORMAT) {
        return Err("isn't BackOtter's: this folder is left alone".into());
    }
    match v.get_u64("schema") {
        Some(SCHEMA) => Ok(()),
        Some(n) if n > SCHEMA => Err(format!(
            "is a newer BackOtter's (schema {n}, this one knows {SCHEMA}): use a newer stick image"
        )),
        _ => Err("has no schema this program knows".into()),
    }
}

/// The file P with BYTES: written beside it, flushed, and renamed over it.
///
/// # Errors
///
/// It can't be written; the old one is as it was then.
pub(crate) fn write_file(p: &Path, bytes: &[u8]) -> Result<(), String> {
    files::write(p, bytes, 0o644)
}

// ---- a machine's folder --------------------------------------------------------

/// A folder a backup left out: its contents aren't in the backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excluded {
    path: String,
    bytes: u64,
}

impl Excluded {
    /// PATH (absolute), and the BYTES its contents take.
    ///
    /// # Errors
    ///
    /// PATH isn't absolute, or has a control character in it, which
    /// excluded.txt (a line each) can't hold.
    pub fn new(path: &str, bytes: u64) -> Result<Self, String> {
        if !path.starts_with('/') || path.chars().any(char::is_control) {
            return Err(format!("{path:?} can't be left out by its name"));
        }
        Ok(Self {
            path: path.to_string(),
            bytes,
        })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The tag its snapshot carries.
    pub fn tag(&self) -> String {
        format!("excluded:{}", snaps::tag_name(&self.path))
    }

    /// The tag beside it that says that the person chose this: bko-rescue
    /// says "You left this out" only by it.
    pub fn chosen(&self) -> String {
        format!("chosen:{}", snaps::tag_name(&self.path))
    }
}

/// What the machine's README.txt says of it and of its last backup.
#[derive(Debug, Default)]
pub struct Readme<'a> {
    pub hostname: Option<&'a str>,
    /// The system's name ("FreeBSD 15.1-RELEASE").
    pub os: &'a str,
    /// The run's stamp (`snaps::stamp`), its folder's name in `logs/`.
    pub stamp: &'a str,
    /// The disks backed up, a line each: name, size, model, serial.
    pub disks: &'a [String],
    /// The folders left out by choice.
    pub excluded: &'a [Excluded],
    /// What else the backup lacks ("the contents of the ZFS volume
    /// tank/vm"): with any, it is PARTIAL.
    pub missing: &'a [String],
    /// How to restore by hand, a line each, for the system the stick runs:
    /// mounting the store, then bko-holt.
    pub restore: &'a [String],
}

/// The machine README.txt R says for the folder ID, whose checked snapshot
/// is SNAPSHOT.  The lines `Machine:`, `Last backup:` and `Checked
/// snapshot:` are bko-stick-backup's, which other programs read.
fn readme_text(r: &Readme<'_>, id: &str, snapshot: &str) -> String {
    let one = |s: &str| clean(s, 400).unwrap_or_default();
    let host = r.hostname.and_then(|h| clean(h, 64));
    let mut t = vec![
        "BackOtter: this machine's backups, made by bko-stick-backup on its rescue stick.".into(),
        String::new(),
    ];
    if !r.missing.is_empty() {
        t.push(format!(
            "The last backup ({}) is PARTIAL.  It lacks:",
            one(r.stamp)
        ));
        t.extend(r.missing.iter().map(|m| format!("  {}", one(m))));
        t.push(String::new());
    }
    if !r.excluded.is_empty() {
        t.push(format!(
            "NOT BACKED UP by the last backup ({}): the contents of",
            one(r.stamp)
        ));
        let folder = |e: &Excluded| format!("  {} ({})", one(&e.path), human(e.bytes));
        t.extend(r.excluded.iter().map(folder));
        t.push("Their folders are in the backup, empty.  Back them up separately.".into());
        t.push(String::new());
    }
    t.extend([
        format!(
            "Machine:     {}, {}",
            host.as_deref().unwrap_or("no hostname"),
            one(r.os)
        ),
        format!("Folder:      {id}"),
        format!(
            "Last backup: {} (UTC), checked by reading all of it back",
            one(r.stamp)
        ),
        format!("Checked snapshot: {snapshot}"),
        String::new(),
        "Disks backed up:".into(),
    ]);
    t.extend(r.disks.iter().map(|d| format!("  {}", one(d))));
    t.push(README_REST.into());
    // As given, but for what isn't a line's: its indent is kept.
    let plain = |l: &String| l.chars().filter(|c| !c.is_control()).collect::<String>();
    t.extend(r.restore.iter().map(|l| format!("  {}", plain(l))));
    t.push("logs/ has each run's log and its disk layout (layout.json).\n".into());
    t.join("\n")
}

/// The machine README.txt between its disks and the restore by hand.
const README_REST: &str = "
repo/ is a rustic repository, encrypted with the password typed when it was
made.  That password is stored nowhere, on the stick or anywhere else: without
it, nobody (BackOtter included) can read this backup.  backups.txt lists its
backups; one marked \"unchecked\" didn't pass its read-back check.

Each backup carries this machine's disk layout, at /.bko-holt/system.json.

To restore this machine (it ERASES the disks it restores onto):";

/// What a run noted as it began, and as it ended: how the next one knows what
/// a run that was cut off left.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LastRun {
    /// The folders whose contents it left out.
    pub left_out: Vec<String>,
    /// The newest snapshot there was: what is newer was stored by runs that
    /// were cut off since.
    pub after: Option<String>,
    /// The bytes of that which runs with another choice of folders stored.
    pub other: u64,
    /// It ended because the stick was full.
    pub full: bool,
    /// There was a backup in the repository, or it saved one.
    pub backup: bool,
}

impl LastRun {
    const FORMAT: &str = "backotter-last-run";

    fn text(&self) -> String {
        Obj::new()
            .set("format", Self::FORMAT)
            .set("schema", 1)
            .set("left_out", self.left_out.clone())
            .set("after", self.after.clone())
            .set("other_bytes", self.other)
            .set("full", self.full)
            .set("backup", self.backup)
            .build()
            .pretty()
    }

    /// None unless V says all of it.
    fn read(v: &json::Value) -> Option<Self> {
        if v.get_str("format") != Some(Self::FORMAT) || v.get_u64("schema") != Some(1) {
            return None;
        }
        let out = v.get("left_out")?.as_array()?.iter();
        Some(Self {
            left_out: out
                .map(|p| p.as_str().map(str::to_string))
                .collect::<Option<_>>()?,
            after: match v.get("after")? {
                json::Value::Null => None,
                a => Some(a.as_str()?.to_string()),
            },
            other: v.get_u64("other_bytes")?,
            full: v.get_bool("full")?,
            backup: v.get_bool("backup")?,
        })
    }
}

/// A machine's folder in a store.
#[derive(Debug)]
pub struct Machine {
    path: PathBuf,
    id: String,
}

impl Machine {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The repository's path, whether or not there is one.
    pub fn repo_path(&self) -> PathBuf {
        self.path.join(REPO)
    }

    /// Whether the repository is there: `rustic-bko init` finished it.
    ///
    /// # Errors
    ///
    /// `repo/` or its `config` is a link or of the wrong kind: neither a
    /// repository nor a place to make one.
    pub fn has_repo(&self) -> Result<bool, String> {
        let repo = self.repo_path();
        Ok(files::is_dir(&repo)? && files::is_file(&repo.join("config"))?)
    }

    /// `has_repo`, for a caller that makes one where there is none.
    ///
    /// # Errors
    ///
    /// `has_repo`'s; or there is no `config`, and the folder holds something
    /// else of a repository: backups may be in it, and a new one made there
    /// would end them.
    pub fn repo_or_room(&self) -> Result<bool, String> {
        if self.has_repo()? {
            return Ok(true);
        }
        let repo = self.repo_path();
        if !files::is_dir(&repo)? {
            return Ok(false);
        }
        let mut left = vec![repo.clone()];
        while let Some(d) = left.pop() {
            let cant = |e| format!("{} can't be read: {e}", d.display());
            for e in std::fs::read_dir(&d).map_err(cant)? {
                let e = e.map_err(cant)?;
                if !e.file_type().map_err(cant)?.is_dir() {
                    return Err(format!(
                        "{STORE}/{MACHINES}/{}/{REPO} on the stick holds something of this PC's backups ({}), but its file config is missing.  They can't be opened for now, and nothing is written over them.  {}",
                        self.id,
                        e.path().strip_prefix(&repo).unwrap_or(&e.path()).display(),
                        self.set_aside()
                    ));
                }
                left.push(e.path());
            }
        }
        Ok(false)
    }

    /// The file system that the store is on.
    fn top(&self) -> &Path {
        self.path.ancestors().nth(3).unwrap_or(&self.path)
    }

    /// How a person starts anew without losing what is there: the commands
    /// for the rescue stick's own shell, a line each after the first.
    fn set_aside(&self) -> String {
        let top = self.top();
        let store = top.join(STORE);
        let mut to = store.join(format!("{}.set-aside", self.id));
        for n in 2..100 {
            if std::fs::symlink_metadata(&to).is_err() {
                break;
            }
            to = store.join(format!("{}.set-aside-{n}", self.id));
        }
        let (at, to) = (top.display(), to.display());
        let mut t = format!(
            "To start anew and keep them, type these commands in the stick's shell, and then run this again:\n  mount /dev/ufs/{} {at}\n  mv {} {to}",
            crate::stick::slice4::NAME,
            self.path.display()
        );
        if !matches!(self.in_restorable(), Ok(false)) {
            t.push_str(&format!("\n  mv {at}/{RESTORABLE} {to}/"));
        }
        t.push_str(&format!("\n  umount {at}"));
        t
    }

    /// Whether `RESTORABLE` names a backup of this machine.
    fn in_restorable(&self) -> Result<bool, String> {
        let p = self.top().join(RESTORABLE);
        let Some(b) = files::read(&p, FILE_MAX)? else {
            return Ok(false);
        };
        let t = String::from_utf8_lossy(&b);
        let v = json::parse(&t).map_err(|e| format!("{RESTORABLE} can't be read: {e}"))?;
        let m = v
            .get_str("machine")
            .ok_or_else(|| format!("{RESTORABLE} names no machine"))?;
        Ok(m.rsplit('/').next() == Some(self.id.as_str()))
    }

    /// Whether what LOOK found is, or may be, there: only "not found" says
    /// that it isn't.
    fn may_be<T>(look: &std::io::Result<T>) -> bool {
        !matches!(look, Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    }

    /// What says, outside the repository, that a backup was made in it: each
    /// such thing's name.  A file that can't be read may say so, and counts.
    ///
    /// # Errors
    ///
    /// A folder can't be read.
    pub fn traces(&self) -> Result<Vec<String>, String> {
        let there = |p: &Path| Self::may_be(&std::fs::symlink_metadata(p));
        let mut out: Vec<String> = [BACKUPS_TXT, README, EXCLUDED_TXT]
            .iter()
            .filter(|f| there(&self.path.join(f)))
            .map(ToString::to_string)
            .collect();
        if !matches!(self.in_restorable(), Ok(false)) {
            out.push(RESTORABLE.into());
        }
        if self.last_run().is_some_and(|r| r.backup) {
            out.push(LAST_RUN.into());
        }
        let logs = self.path.join(LOGS);
        if files::is_dir(&logs)? {
            let cant = |e| format!("{} can't be read: {e}", logs.display());
            for e in std::fs::read_dir(&logs).map_err(cant)? {
                let e = e.map_err(cant)?;
                // (A file among the folders holds no log.)
                if !e.file_type().is_ok_and(|t| t.is_file()) && there(&e.path().join(CHECK_LOG)) {
                    let n = e.file_name();
                    out.push(format!("{LOGS}/{}/{CHECK_LOG}", n.to_string_lossy()));
                }
            }
        }
        out.sort();
        Ok(out)
    }

    /// Refuses a repository that has lost backups: SNAPS, what it holds, lacks
    /// one that backups.txt names, or is empty while `traces` has something.
    ///
    /// # Errors
    ///
    /// The refusal, or it can't be told.
    pub fn none_lost(&self, snaps: &[Snapshot]) -> Result<(), String> {
        let at = format!("{STORE}/{MACHINES}/{}", self.id);
        let damaged = "The files of this PC's backups on the stick are damaged.  Damaged backups can't be repaired for now, and nothing of them is touched";
        if snaps.is_empty() {
            let t = self.traces()?;
            if t.is_empty() {
                return Ok(());
            }
            return Err(format!(
                "{at}/{REPO} holds no backup any more, but there was one, by {}.  {damaged}.  {}",
                t.join(", "),
                self.set_aside()
            ));
        }
        let p = self.path.join(BACKUPS_TXT);
        let b = files::read(&p, FILE_MAX)?.unwrap_or_default();
        let is = |s: &Snapshot, id: &str| {
            s.id.starts_with(id) || s.original.as_deref().is_some_and(|o| o.starts_with(id))
        };
        let named: Vec<(String, String)> = String::from_utf8_lossy(&b)
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let mut w = l.split_whitespace();
                Some((w.next()?.to_string(), w.nth(2)?.to_string()))
            })
            .collect();
        // A snapshot that no line names by its ID may be one whose tags
        // somebody changed: its name, which is its time, is still the same.
        let mut other: Vec<String> = snaps
            .iter()
            .filter(|s| !named.iter().any(|(_, id)| is(s, id)))
            .map(snaps::backup_name)
            .collect();
        let mut lost: Vec<String> = Vec::new();
        for (name, id) in &named {
            if snaps.iter().any(|s| is(s, id)) {
                continue;
            }
            match other.iter().position(|o| o == name) {
                Some(i) => drop(other.swap_remove(i)),
                None => lost.push(format!("{name} ({id})")),
            }
        }
        if lost.is_empty() {
            return Ok(());
        }
        Err(format!(
            "{at}/{REPO} lacks a backup that {BACKUPS_TXT} there names: {}.  {damaged}.  (If you removed it yourself, delete {at}/{BACKUPS_TXT}: the next backup writes it anew.)  {}",
            lost.join(", "),
            self.set_aside()
        ))
    }

    /// What the last run noted; None when there is nothing, or nothing that
    /// can be relied on.
    pub fn last_run(&self) -> Option<LastRun> {
        let b = files::read(&self.path.join(LAST_RUN), FILE_MAX).ok()??;
        LastRun::read(&json::parse(&String::from_utf8_lossy(&b)).ok()?)
    }

    /// R noted, in place of what the last run did.
    ///
    /// # Errors
    ///
    /// It can't be written; the old one is then as it was.
    pub fn note_run(&self, r: &LastRun) -> Result<(), String> {
        let t = r.text();
        files::write(&self.path.join(LAST_RUN), t.as_bytes(), 0o644)
    }

    /// The packs in `CUT_OFF` that aren't whole removed, and it too once it is
    /// empty: how many.  For after a backup that is read back whole.
    ///
    /// # Errors
    ///
    /// One can't be removed.
    pub fn drop_cut_off(&self) -> Result<usize, String> {
        let d = self.path.join(CUT_OFF);
        if !files::is_dir(&d)? {
            return Ok(0);
        }
        let cant = |e| format!("{}: {e}", d.display());
        let mut n = 0;
        for e in std::fs::read_dir(&d).map_err(cant)? {
            let p = e.map_err(cant)?.path();
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            if snaps::is_id(&name)
                && files::is_file(&p)?
                && crate::bytes::sha256_file(&p).is_ok_and(|h| h != name)
            {
                std::fs::remove_file(&p).map_err(cant)?;
                n += 1;
            }
        }
        // (Something else in it stays, and so does it.)
        let _ = std::fs::remove_dir(&d);
        Ok(n)
    }

    /// Whether the repository holds no backup at all: its first one was cut
    /// off.
    ///
    /// # Errors
    ///
    /// It can't be told.
    pub fn no_backup_yet(&self) -> Result<bool, String> {
        let d = self.repo_path().join("snapshots");
        if !files::is_dir(&d)? {
            return Ok(false);
        }
        let mut l = std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        Ok(l.next().is_none())
    }

    /// Away with a repository that holds no backup: `new_repo` clears it.
    ///
    /// # Errors
    ///
    /// It may hold one, and is as it was; or it can't be moved.
    pub fn start_anew(&self) -> Result<(), String> {
        let traces = self.traces()?;
        if !self.no_backup_yet()? || !traces.is_empty() {
            return Err(format!(
                "there may be a backup in this PC's store ({})",
                traces.join(", ")
            ));
        }
        let new = self.new_repo()?;
        std::fs::rename(self.repo_path(), &new).map_err(|e| format!("{}: {e}", new.display()))?;
        files::sync_dir(&self.path)
    }

    /// Where a new repository is made, before `keep_new_repo`: what a run
    /// that was cut off left there holds no backup, and goes.
    ///
    /// # Errors
    ///
    /// It can't be cleared.
    pub fn new_repo(&self) -> Result<PathBuf, String> {
        let p = self.path.join(REPO_NEW);
        if files::is_dir(&p)? {
            std::fs::remove_dir_all(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        Ok(p)
    }

    /// The one made at `new_repo` in its place, whole: `repo/` never has keys
    /// and no config.
    ///
    /// # Errors
    ///
    /// It isn't whole, or can't be moved.
    pub fn keep_new_repo(&self) -> Result<(), String> {
        let (new, repo) = (self.path.join(REPO_NEW), self.repo_path());
        if !files::is_file(&new.join("config"))? {
            return Err("the new store has no config".into());
        }
        if files::is_dir(&repo)? {
            // (Folders without a file: `repo_or_room` has looked.)
            std::fs::remove_dir_all(&repo).map_err(|e| format!("{}: {e}", repo.display()))?;
        }
        std::fs::rename(&new, &repo).map_err(|e| format!("{}: {e}", repo.display()))?;
        files::sync_dir(&self.path)
    }

    /// backups.txt, written anew from the repository's SNAPS.  HOSTNAME: the
    /// machine's name, for every line; else each snapshot's own.
    ///
    /// # Errors
    ///
    /// It can't be written; the old one is then as it was.
    pub fn write_backups_txt(
        &self,
        snaps: &[Snapshot],
        hostname: Option<&str>,
    ) -> Result<(), String> {
        files::write(
            &self.path.join(BACKUPS_TXT),
            snaps::backups_txt(snaps, hostname).as_bytes(),
            0o644,
        )
    }

    /// The backup just made, first saved as FIRST, recorded as unchecked in
    /// backups.txt.  SNAPS: the repository's, listed after the backup.  The
    /// machine's README.txt stays the last checked backup's.
    ///
    /// # Errors
    ///
    /// SNAPS has no such snapshot; it isn't tagged `UNCHECKED` (a stopped run
    /// would leave it looking checked); or the write failed.
    pub fn record_unchecked(
        &self,
        snaps: &[Snapshot],
        first: &str,
        hostname: Option<&str>,
    ) -> Result<(), String> {
        let s = find(snaps, first)?;
        if !s.unchecked() {
            return Err(format!(
                "snapshot {} isn't tagged {}",
                s.id,
                snaps::UNCHECKED
            ));
        }
        self.write_backups_txt(snaps, hostname)
    }

    /// The backup first saved as FIRST recorded as checked: excluded.txt,
    /// README.txt, then backups.txt.  SNAPS: the repository's, listed after
    /// the tag was removed.  The ID the snapshot has now.
    ///
    /// # Errors
    ///
    /// Nothing is written when SNAPS has no such snapshot, when it is still
    /// tagged `UNCHECKED`, or when its tags don't say what README does: the
    /// tag of each folder left out (`Excluded::tag`) and, with anything
    /// missing, one that marks it as not whole (`snaps::not_whole`).  The
    /// tags are what every later list and restore goes by.  Or a write
    /// failed: the next run, or calling this again, puts the files right.
    pub fn record_checked(
        &self,
        snaps: &[Snapshot],
        first: &str,
        readme: &Readme<'_>,
    ) -> Result<String, String> {
        let s = find(snaps, first)?;
        if s.unchecked() {
            return Err(format!(
                "snapshot {} is still tagged {}",
                s.id,
                snaps::UNCHECKED
            ));
        }
        for e in readme.excluded {
            let tag = e.tag();
            if !s.tags.contains(&tag) {
                return Err(format!("snapshot {} isn't tagged {tag}", s.id));
            }
        }
        if !readme.missing.is_empty() && !s.tags.iter().any(|t| snaps::not_whole(t)) {
            return Err(format!(
                "snapshot {} lacks something, and no tag of it says so",
                s.id
            ));
        }
        let p = self.path.join(EXCLUDED_TXT);
        if readme.excluded.is_empty() {
            files::remove(&p)?;
        } else {
            let line = |e: &Excluded| format!("{}\t{}\n", e.bytes, e.path);
            let t: String = readme.excluded.iter().map(line).collect();
            files::write(&p, t.as_bytes(), 0o644)?;
        }
        files::write(
            &self.path.join(README),
            readme_text(readme, &self.id, &s.id).as_bytes(),
            0o644,
        )?;
        self.write_backups_txt(snaps, readme.hostname)?;
        Ok(s.id.clone())
    }

    /// The folders the last checked backup left out (excluded.txt), to
    /// offer again.  A line that makes no sense is passed over.
    ///
    /// # Errors
    ///
    /// The file is there but can't be read.
    pub fn excluded(&self) -> Result<Vec<Excluded>, String> {
        let Some(b) = files::read(&self.path.join(EXCLUDED_TXT), FILE_MAX)? else {
            return Ok(Vec::new());
        };
        Ok(String::from_utf8_lossy(&b)
            .lines()
            .filter_map(|l| {
                let (n, p) = l.split_once('\t')?;
                Excluded::new(p, n.parse().unwrap_or(0)).ok()
            })
            .collect())
    }

    /// A new folder for the logs of the run that started at STAMP
    /// (`snaps::stamp`), `logs/STAMP`; with `-2`, `-3`, ... after it when
    /// there is one already (a PC whose clock is wrong).
    ///
    /// # Errors
    ///
    /// It can't be made.
    pub fn new_log(&self, stamp: &str) -> Result<PathBuf, String> {
        if !valid_id(stamp) {
            return Err(format!("{stamp:?} isn't a run's stamp"));
        }
        let logs = self.path.join(LOGS);
        files::make_dir(&logs)?;
        for n in 1..1000 {
            let p = logs.join(if n == 1 {
                stamp.to_string()
            } else {
                format!("{stamp}-{n}")
            });
            if std::fs::symlink_metadata(&p).is_err() {
                files::make_dir(&p)?;
                return Ok(p);
            }
        }
        Err(format!("{} has too many runs of {stamp}", logs.display()))
    }
}

fn find<'a>(all: &'a [Snapshot], first: &str) -> Result<&'a Snapshot, String> {
    snaps::renamed(all, first).ok_or_else(|| format!("the repository has no snapshot {first}"))
}

#[cfg(test)]
mod tests {
    use super::snaps::tests::{listed, sid};
    use super::*;
    use crate::testutil::TempDir;

    const NOW: u64 = 1_798_365_723; // 2026-12-27T10:02:03Z

    fn text(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn only_not_found_means_that_there_is_no_trace() {
        use std::io::Error;
        for (os, may) in [(2, false), (5, true), (13, true)] {
            let e = Err::<(), _>(Error::from_raw_os_error(os));
            assert_eq!(Machine::may_be(&e), may, "{os}");
        }
        assert!(Machine::may_be(&Ok(())));
        let t = TempDir::new("bs-traces");
        let m = Store::open(t.path(), 0).unwrap().machine("x").unwrap();
        let run = m.new_log("20261228-070000").unwrap();
        std::fs::write(m.path().join("logs/a-file"), "").unwrap();
        assert_eq!(m.traces(), Ok(Vec::new()));
        if crate::sys::euid() == 0 {
            return; // (Nothing is closed to root.)
        }
        let mode = |n| {
            let p = std::os::unix::fs::PermissionsExt::from_mode(n);
            std::fs::set_permissions(&run, p).unwrap();
        };
        mode(0);
        let l = m.traces();
        mode(0o755);
        assert_eq!(
            l,
            Ok(vec!["logs/20261228-070000/rustic-check.log".to_string()])
        );
    }

    /// Changed tags give a snapshot another ID; without `original` only its
    /// name says which it is.
    #[test]
    fn a_backup_whose_tags_were_changed_is_not_lost() {
        let t = TempDir::new("bs-retag");
        let m = Store::open(t.path(), 0).unwrap().machine("x").unwrap();
        let snap = |id: &str, time| Snapshot {
            id: id.repeat(64),
            original: None,
            time,
            hostname: "pc".into(),
            label: String::new(),
            tags: Vec::new(),
        };
        let (a, b) = (snap("a", NOW), snap("b", NOW + 3600));
        m.write_backups_txt(&[a.clone(), b.clone()], None).unwrap();
        assert_eq!(m.none_lost(&[snap("c", NOW), b.clone()]), Ok(()));
        assert_eq!(
            m.none_lost(&[snap("c", NOW), snap("d", NOW + 3600)]),
            Ok(())
        );
        // Really lost: also beside a new one of another time, or of the same
        // minute that has a line of its own.
        let e = m.none_lost(std::slice::from_ref(&b)).unwrap_err();
        assert!(e.contains("(aaaaaaaa)") && !e.contains("(bbbbbbbb)"), "{e}");
        assert!(m.none_lost(&[snap("c", NOW + 60), b.clone()]).is_err());
        let b = snap("b", NOW);
        m.write_backups_txt(&[a, b.clone()], None).unwrap();
        assert!(m.none_lost(&[b]).is_err());
    }

    #[test]
    fn only_packs_that_are_not_whole_are_dropped() {
        let t = TempDir::new("bs-cutoff");
        let m = Store::open(t.path(), 0).unwrap().machine("x").unwrap();
        assert_eq!(m.drop_cut_off(), Ok(0));
        let d = m.path().join(CUT_OFF);
        std::fs::create_dir(&d).unwrap();
        let whole = d.join(crate::bytes::sha256_hex(b"all of it"));
        std::fs::write(&whole, "all of it").unwrap();
        std::fs::write(d.join("a".repeat(64)), "a part").unwrap();
        std::fs::write(d.join("notes"), "a person's").unwrap();
        assert_eq!(m.drop_cut_off(), Ok(1));
        assert!(whole.exists() && d.join("notes").exists());
        assert!(!d.join("a".repeat(64)).exists());
    }

    #[test]
    fn a_new_store_and_the_same_again() {
        let t = TempDir::new("bkstore-new");
        let s = Store::open(t.path(), NOW).unwrap();
        let j = t.path().join("backotter/store.json");
        assert_eq!(
            text(&j),
            "{\n  \"format\": \"backotter-store\",\n  \"schema\": 1,\n  \"created\": \"2026-12-27T10:02:03Z\"\n}\n"
        );
        assert!(!s.repaired() && s.path().join("machines").is_dir());
        let r = s.path().join("README.txt");
        std::fs::write(&r, "mine").unwrap();
        let was = text(&j);
        Store::open(t.path(), NOW + 9).unwrap();
        assert_eq!((text(&j), text(&r)), (was, "mine".into()), "kept");
        assert!(Store::open(&t.path().join("none"), NOW).is_err());
    }

    #[test]
    fn a_damaged_store_json_is_written_anew_and_a_foreign_one_never() {
        let t = TempDir::new("bkstore-damaged");
        Store::open(t.path(), NOW).unwrap();
        let j = t.path().join("backotter/store.json");
        // Any part of our own text, of any time.
        let whole = store_json("2031-09-08T17:56:43Z");
        let cuts = (0..whole.len() - 1).map(|n| &whole[..n]);
        for cut in cuts.chain(["\0", "\0\0\0\0"]) {
            std::fs::write(&j, cut).unwrap();
            assert!(Store::open(t.path(), NOW).unwrap().repaired(), "{cut:?}");
            assert!(!Store::open(t.path(), NOW).unwrap().repaired());
            assert_eq!(text(&j), store_json("2026-12-27T10:02:03Z"));
        }
        let end = whole.trim_end();
        std::fs::write(&j, end).unwrap();
        assert!(!Store::open(t.path(), NOW).unwrap().repaired());
        assert_eq!(text(&j), end, "whole");
        for (other, why) in [
            (r#"{"format":"other","schema":1}"#, "isn't BackOtter's"),
            (
                r#"{"format":"backotter-store","schema":2}"#,
                "newer BackOtter",
            ),
            (r#"{"format":"backotter-store"}"#, "no schema"),
            // Not what a power cut leaves of ours.
            ("{\n  \"format\": \"other", "damaged"),
            ("{\"format\": \"backotter-store\", ", "damaged"),
            (
                "{\n  \"format\": \"backotter-store\",\n  \"schema\": 2",
                "damaged",
            ),
            (
                "{\n  \"format\": \"backotter-store\",\n  \"schema\": 1,\n  \"created\": \"2O",
                "damaged",
            ),
            ("{\n\0\0", "damaged"),
            (" ", "damaged"),
            ("my notes\n", "damaged"),
        ] {
            std::fs::write(&j, other).unwrap();
            let e = Store::open(t.path(), NOW).unwrap_err();
            assert!(e.contains(why) && e.contains("backotter/store.json"), "{e}");
            assert_eq!(text(&j), other);
        }
    }

    #[test]
    fn unchecked_then_checked() {
        let t = TempDir::new("bkstore-record");
        let m = Store::open(t.path(), NOW)
            .unwrap()
            .machine("root-5f3a")
            .unwrap();
        assert!(!m.has_repo().unwrap());
        let when = "2026-12-27T10:02:03Z";
        let list =
            |n, tags: &[&str], first| snaps::parse(&listed(&[(n, when, tags, first)])).unwrap();
        let before = list(1, &[snaps::UNCHECKED], None);
        let tags = ["excluded:/home", "chosen:/home", "excluded:tank/vm"];
        let after = list(2, &tags, Some(1));
        let home = [Excluded::new("/home", 6 << 30).unwrap()];
        let readme = Readme {
            hostname: Some("beastie"),
            os: "FreeBSD 15.1-RELEASE",
            stamp: "20261227-100203",
            disks: &["ada0  120 GB  Samsung SSD 850  S21X".into()],
            excluded: &home,
            missing: &["the contents of the ZFS volume tank/vm".into()],
            restore: &[
                "1. Boot the machine from this stick.".into(),
                "   mount it".into(),
            ],
        };
        // Not before its tag is gone, and not without the tag before that.
        assert!(
            m.record_checked(&before, &sid(1), &readme)
                .unwrap_err()
                .contains("still")
        );
        assert!(
            m.record_unchecked(&after, &sid(1), None)
                .unwrap_err()
                .contains("isn't tagged")
        );
        assert!(m.record_checked(&after, &sid(5), &readme).is_err());
        // Nor when its tags don't say what it lacks.
        for (tags, why) in [
            (&["excluded:/home"][..], "no tag of it says so"),
            (
                &["excluded:/home", "left-empty:da0p3", "mine"],
                "no tag of it says so",
            ),
            (&["excluded:tank/vm"], "isn't tagged excluded:/home"),
            (
                &["excluded:tank/vm", "excluded:/home/m"],
                "isn't tagged excluded:/home",
            ),
        ] {
            let e = m.record_checked(&list(2, tags, Some(1)), &sid(1), &readme);
            assert!(e.unwrap_err().contains(why), "{tags:?}");
        }
        assert_eq!(std::fs::read_dir(m.path()).unwrap().count(), 0);

        m.record_unchecked(&before, &sid(1), Some("beastie"))
            .unwrap();
        let b = m.path().join("backups.txt");
        assert!(text(&b).ends_with("\nbko2612271002  unchecked  beastie  11111111\n"));
        assert!(
            !m.path().join("README.txt").exists(),
            "no backup was checked"
        );

        assert_eq!(m.record_checked(&after, &sid(1), &readme).unwrap(), sid(2));
        assert!(text(&b).ends_with(
            "\nbko2612271002  checked  beastie  22222222  excluded:/home  excluded:tank/vm\n"
        ));
        assert_eq!(text(&m.path().join("excluded.txt")), "6442450944\t/home\n");
        assert_eq!(m.excluded().unwrap(), home);
        let r = text(&m.path().join("README.txt"));
        for l in [
            "Machine:     beastie, FreeBSD 15.1-RELEASE\n",
            "Folder:      root-5f3a\n",
            "Last backup: 20261227-100203 (UTC), checked by reading all of it back\n",
            &format!("Checked snapshot: {}\n", sid(2)),
            "is PARTIAL.  It lacks:\n  the contents of the ZFS volume tank/vm\n",
            "the contents of\n  /home (6 GiB)\n",
            "  1. Boot the machine from this stick.\n     mount it\nlogs/ has",
        ] {
            assert!(r.contains(l), "{l:?} isn't in:\n{r}");
        }
        // The next one leaves nothing out.
        let whole = Readme {
            excluded: &[],
            missing: &[],
            ..readme
        };
        m.record_checked(&after, &sid(1), &whole).unwrap();
        assert!(!m.path().join("excluded.txt").exists());
        assert!(m.excluded().unwrap().is_empty());
        let r = text(&m.path().join("README.txt"));
        assert!(
            !r.contains("PARTIAL") && !r.contains("NOT BACKED UP"),
            "{r}"
        );
    }

    #[test]
    fn a_link_in_a_repositorys_place_is_refused() {
        use std::os::unix::fs::symlink;
        let t = TempDir::new("bkstore-repo-link");
        let s = Store::open(t.path(), NOW).unwrap();
        let away = t.path().join("away");
        std::fs::create_dir(&away).unwrap();
        std::fs::write(away.join("config"), b"x").unwrap();
        let m = s.machine("x").unwrap();
        symlink(&away, m.repo_path()).unwrap();
        assert!(m.has_repo().unwrap_err().contains("symbolic link"));
        assert!(s.machine("x").unwrap_err().contains("symbolic link"));
        std::fs::remove_file(m.repo_path()).unwrap();
        std::fs::create_dir(m.repo_path()).unwrap();
        assert!(!m.has_repo().unwrap());
        symlink(away.join("config"), m.repo_path().join("config")).unwrap();
        assert!(m.has_repo().unwrap_err().contains("symbolic link"));
        std::fs::remove_file(m.repo_path().join("config")).unwrap();
        std::fs::write(m.repo_path().join("config"), b"x").unwrap();
        assert!(s.machine("x").unwrap().has_repo().unwrap());
    }

    #[test]
    fn folders_left_out_and_their_tags() {
        let e = Excluded::new("/mnt/My Data", 3).unwrap();
        assert_eq!(e.tag(), "excluded:/mnt/My\\040Data");
        assert_eq!(e.chosen(), "chosen:/mnt/My\\040Data");
        for bad in ["home", "", "/a\nb", "/a\tb"] {
            assert!(Excluded::new(bad, 0).is_err(), "{bad:?}");
        }
        let t = TempDir::new("bkstore-excl");
        let m = Store::open(t.path(), NOW).unwrap().machine("x").unwrap();
        std::fs::write(m.path().join("excluded.txt"), "12\t/a b\nrubbish\n0\trel\n").unwrap();
        assert_eq!(m.excluded().unwrap(), [Excluded::new("/a b", 12).unwrap()]);
    }

    #[test]
    fn names_and_logs() {
        let t = TempDir::new("bkstore-logs");
        let s = Store::open(t.path(), NOW).unwrap();
        for bad in ["", ".", "..", ".x", "a/b", "a b", "a\n", &"x".repeat(65)] {
            assert!(s.machine(bad).is_err(), "{bad:?}");
        }
        let m = s.machine(&"x".repeat(64)).unwrap();
        let st = snaps::stamp(NOW);
        let name = |p: PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name(m.new_log(&st).unwrap()), "20261227-100203");
        assert_eq!(name(m.new_log(&st).unwrap()), "20261227-100203-2");
        assert!(m.new_log("../x").is_err());
    }
}
