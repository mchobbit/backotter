//! The local store's own files (docs/design/bko-backup.md, "Targets and
//! repository layout"; docs/design/backup-store.md): on a local drive the
//! repository lives in backup-store.md's one layout, so bko-rescue's scan
//! (`bko-store scan --json`) finds it as it finds a stick's backups:
//!
//! ```text
//! <top of the file system>/backotter/
//!   README.txt                what this is, how to restore by hand
//!   store.json                {"format": "backotter-store", "schema": 1, "created": ...}
//!   machines/<install-id>/
//!     repo/                   the rustic repository
//!     backups.txt             one line per snapshot, rewritten from the repository
//!     README.txt              the machine, its disks, how to restore it
//!     logs/<UTC stamp>/       each run's logs
//! ```
//!
//! The drive may be one other users can write to (a desktop's
//! automounted drive), and this tool runs as root, so nothing here
//! follows a symbolic link or opens a device node or FIFO: each name is
//! first held `O_PATH | O_NOFOLLOW`, its type checked, and only a
//! directory or plain file opened (again, through that descriptor), and
//! every name below a directory is reached through the open directory
//! (`/proc/self/fd/N/NAME`), never by a path a link could redirect.  Files
//! are written as state.rs writes its own (a new file, synced, renamed
//! over the old, the directory synced), but with no `chmod` of anything,
//! which FAT and exFAT refuse.  A machine's folder others could write is
//! refused, and rustic-bko gets the repository through a bind mount of the
//! folder held open (`Machine::pin`), not by its path on the drive.
//!
//! `/var/log/backotter/<UTC stamp>/` (the newest 30 kept) is the same
//! kind of folder (`Logs`), its runs copied into the store's `logs/`.
//! Each run's folder holds `RUN_MARK`; only those are pruned, so
//! bko-stick-backup's runs in a machine folder both tools write stay.

use crate::installid::InstallId;
use crate::rustic::parse::Snapshot;
use bko_holt::json::{self, Obj, Value};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The store's folder at the top of its file system.
pub const STORE: &str = "backotter";
/// store.json's `format` (bko-store's `FORMAT_STORE`).
pub const FORMAT: &str = "backotter-store";
pub const SCHEMA: u64 = 1;
pub const STORE_JSON: &str = "store.json";
pub const README: &str = "README.txt";
pub const MACHINES: &str = "machines";
pub const REPO: &str = "repo";

/// The repository of machine ID from the drive's top, as system.json's
/// `repository.drive.path` names it: `backotter/machines/ID/repo`.
pub fn repo_from_top(id: &InstallId) -> String {
    format!("{STORE}/{MACHINES}/{}/{REPO}", id.as_str())
}
pub const BACKUPS_TXT: &str = "backups.txt";
pub const LOGS: &str = "logs";
/// The run's own logs on the machine (Run sequence).
pub const LOG_DIR: &str = "/var/log/backotter";
/// How many runs' logs are kept, on the machine and in the store.
pub const LOGS_KEPT: usize = 30;
/// The file in each run's folder this tool made (`Logs::new_run`): only
/// those are pruned, never bko-stick-backup's in a machine folder both
/// tools write.
pub const RUN_MARK: &str = "bko-backup.run";
const RUN_MARK_TEXT: &str = "A bko-backup run's logs: it keeps its newest 30 runs.\n";

/// The most of store.json read.
const STORE_JSON_MAX: u64 = 64 << 10;

/// The store's own README.txt, written where there is none.  Unlike
/// bko-store's, it is true of a machine that backs itself up too (its
/// password is kept on it) as well as of a stick's backup (kept nowhere):
/// whichever tool makes the store writes this file, once.
pub const STORE_README: &str = "\
BackOtter backups.

This folder holds the backups BackOtter made of one or more computers, one
folder per computer under machines/, named by the computer's install ID
(/var/lib/backotter/install-id on it, or root-<UUID> for a computer that never
ran BackOtter: its root filesystem's UUID).

Each machines/<ID>/ has:
  repo/         a rustic repository (restic reads it too), encrypted with the
                password set when it was made.  Without that password (or the
                recovery words, where they were made), nobody can read these
                backups.  A computer that backs itself up (bko-backup) keeps a
                copy of it in /var/lib/backotter, lost with its disks; a rescue
                stick's backup keeps it nowhere.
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

// ---- directories reached without following links ----------------------------

/// Linux's `open(2)` flags this module uses (they differ by architecture;
/// bko-holt's ovlorigin.rs keeps the same table).
#[cfg(target_os = "linux")]
mod oflag {
    const ARM_FLAGS: bool = cfg!(any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "powerpc",
        target_arch = "powerpc64"
    ));
    pub(super) const NOFOLLOW: i32 = if ARM_FLAGS { 0o100_000 } else { 0o400_000 };
    pub(super) const DIRECTORY: i32 = if ARM_FLAGS { 0o40_000 } else { 0o200_000 };
    pub(super) const NONBLOCK: i32 = 0o4000;
    pub(super) const PATH: i32 = 0o10_000_000;
}

/// A directory held open: every name in it is reached through it.
#[derive(Debug)]
struct Dir {
    f: File,
    /// Its path as given, for messages.
    shown: PathBuf,
}

/// What P is, held by an `O_PATH | O_NOFOLLOW` descriptor: nothing on the
/// drive is opened for reading (a device node's open can act, a FIFO's
/// blocks) before its type is known, and a link is held as itself, never
/// followed.  None when nothing is there.
#[cfg(target_os = "linux")]
fn open_path(p: &Path, shown: &Path) -> Result<Option<(File, std::fs::Metadata)>, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(oflag::PATH | oflag::NOFOLLOW)
        .open(p)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", shown.display())),
    };
    let m = f
        .metadata()
        .map_err(|e| format!("{}: {e}", shown.display()))?;
    Ok(Some((f, m)))
}

#[cfg(not(target_os = "linux"))]
fn open_path(_: &Path, shown: &Path) -> Result<Option<(File, std::fs::Metadata)>, String> {
    Err(format!("{}: the store is Linux's", shown.display()))
}

/// The `O_PATH` descriptor F opened again for reading (FLAGS added),
/// through `/proc/self/fd/N`: the same file, whatever its name names now.
#[cfg(target_os = "linux")]
fn reopen(f: &File, flags: i32, shown: &Path) -> Result<File, String> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags | oflag::NONBLOCK)
        .open(format!("/proc/self/fd/{}", f.as_raw_fd()))
        .map_err(|e| format!("{}: {e}", shown.display()))
}

#[cfg(not(target_os = "linux"))]
fn reopen(_: &File, _: i32, shown: &Path) -> Result<File, String> {
    Err(format!("{}: the store is Linux's", shown.display()))
}

#[cfg(target_os = "linux")]
const REOPEN_DIR: i32 = oflag::DIRECTORY;
#[cfg(not(target_os = "linux"))]
const REOPEN_DIR: i32 = 0;

/// What M (a link not followed) is, for a refusal.
fn kind_error(m: &std::fs::Metadata, shown: &Path, want: &str) -> String {
    if m.file_type().is_symlink() {
        format!("{} is a symbolic link", shown.display())
    } else {
        format!("{} isn't {want}", shown.display())
    }
}

/// The plain file at P, open for reading; None when nothing is there.  Only
/// P's last component is held to be no link.
pub(crate) fn open_file(p: &Path, shown: &Path) -> Result<Option<File>, String> {
    let Some((f, m)) = open_path(p, shown)? else {
        return Ok(None);
    };
    if !m.is_file() {
        return Err(kind_error(&m, shown, "a plain file"));
    }
    reopen(&f, 0, shown).map(Some)
}

impl Dir {
    /// The directory at P (its last component not a link).
    fn open(p: &Path) -> Result<Self, String> {
        Self::at_path(p, p.to_path_buf())?.ok_or_else(|| format!("{} isn't there", p.display()))
    }

    /// The directory at P, a link anywhere on the way followed (a system
    /// path only root can change, such as `/var/log`).
    fn open_following(p: &Path) -> Result<Self, String> {
        use std::os::unix::fs::OpenOptionsExt;
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(REOPEN_DIR)
            .open(p)
            .map_err(|e| format!("{}: {e}", p.display()))?;
        let m = f.metadata().map_err(|e| format!("{}: {e}", p.display()))?;
        if !m.is_dir() {
            return Err(format!("{} isn't a directory", p.display()));
        }
        Ok(Dir {
            f,
            shown: p.to_path_buf(),
        })
    }

    /// The directory at P (named SHOWN in messages), held by `open_path`
    /// and opened for reading only once it is known to be one.
    fn at_path(p: &Path, shown: PathBuf) -> Result<Option<Self>, String> {
        let Some((f, m)) = open_path(p, &shown)? else {
            return Ok(None);
        };
        if !m.is_dir() {
            return Err(kind_error(&m, &shown, "a directory"));
        }
        let f = reopen(&f, REOPEN_DIR, &shown)?;
        Ok(Some(Dir { f, shown }))
    }

    /// NAME in it, through the open directory.
    fn at(&self, name: &str) -> PathBuf {
        use std::os::fd::AsRawFd;
        PathBuf::from(format!("/proc/self/fd/{}/{name}", self.f.as_raw_fd()))
    }

    fn shown(&self, name: &str) -> PathBuf {
        self.shown.join(name)
    }

    /// The directory NAME in it, made (MODE, less the umask) when missing.
    fn sub(&self, name: &str, mode: u32) -> Result<Self, String> {
        use std::os::unix::fs::DirBuilderExt;
        name_ok(name)?;
        match std::fs::DirBuilder::new().mode(mode).create(self.at(name)) {
            Ok(()) => self.sync()?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("can't make {}: {e}", self.shown(name).display())),
        }
        self.sub_existing(name)?
            .ok_or_else(|| format!("{} went away", self.shown(name).display()))
    }

    /// The directory NAME in it, if there is one.
    fn sub_existing(&self, name: &str) -> Result<Option<Self>, String> {
        name_ok(name)?;
        Self::at_path(&self.at(name), self.shown(name))
    }

    /// Whether NAME is there, as anything (a link not followed).
    fn has(&self, name: &str) -> Result<bool, String> {
        match std::fs::symlink_metadata(self.at(name)) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("{}: {e}", self.shown(name).display())),
        }
    }

    /// Whether NAME is a plain file (a link not followed).
    fn has_file(&self, name: &str) -> bool {
        std::fs::symlink_metadata(self.at(name)).is_ok_and(|m| m.is_file())
    }

    /// The plain file NAME, up to MAX bytes; None when it isn't there.
    fn read(&self, name: &str, max: u64) -> Result<Option<Vec<u8>>, String> {
        let shown = self.shown(name);
        let Some(f) = open_file(&self.at(name), &shown)? else {
            return Ok(None);
        };
        let m = f
            .metadata()
            .map_err(|e| format!("{}: {e}", shown.display()))?;
        if m.len() > max {
            return Err(format!("{} is over {max} bytes", shown.display()));
        }
        let mut b = Vec::new();
        f.take(max + 1)
            .read_to_end(&mut b)
            .map_err(|e| format!("{}: {e}", shown.display()))?;
        if b.len() as u64 > max {
            return Err(format!("{} is over {max} bytes", shown.display()));
        }
        Ok(Some(b))
    }

    fn sync(&self) -> Result<(), String> {
        self.f
            .sync_all()
            .map_err(|e| format!("can't sync {}: {e}", self.shown.display()))
    }

    /// BYTES as NAME (MODE, less the umask): into `NAME.new`, synced,
    /// renamed over NAME (a link there replaced, never followed), the
    /// directory synced.
    fn write(&self, name: &str, bytes: &[u8], mode: u32) -> Result<(), String> {
        name_ok(name)?;
        let tmp_name = format!("{name}.new");
        let tmp = self.at(&tmp_name);
        let err = |e: std::io::Error| format!("can't write {}: {e}", self.shown(name).display());
        match std::fs::remove_file(&tmp) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(err(e)),
        }
        let written = (|| {
            let mut f = new_file(&tmp, mode)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            std::fs::rename(&tmp, self.at(name))
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(err(e));
        }
        self.sync()
    }

    /// BYTES as NAME when there is nothing by that name; whether it wrote.
    fn write_if_missing(&self, name: &str, bytes: &[u8], mode: u32) -> Result<bool, String> {
        name_ok(name)?;
        if self.has(name)? {
            return Ok(false);
        }
        self.write(name, bytes, mode).map(|()| true)
    }

    /// The names in it, sorted (`.` and `..` left out).
    fn names(&self) -> Result<Vec<String>, String> {
        let rd = std::fs::read_dir(self.at("."))
            .map_err(|e| format!("can't list {}: {e}", self.shown.display()))?;
        let mut out = Vec::new();
        for e in rd {
            let e = e.map_err(|e| format!("can't list {}: {e}", self.shown.display()))?;
            if let Some(n) = e.file_name().to_str() {
                out.push(n.to_string());
            }
        }
        out.sort();
        Ok(out)
    }
}

/// A new file at P (MODE, less the umask), never through a link or over
/// anything there.
fn new_file(p: &Path, mode: u32) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(p)
}

/// A name in a directory: one component, not `.` or `..`.
fn name_ok(name: &str) -> Result<(), String> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        return Err(format!("{name:?} isn't a file name"));
    }
    Ok(())
}

// ---- the store ----------------------------------------------------------------

/// store.json's text: bko-store's three keys, in its order.
pub fn store_json(created: &str) -> String {
    Obj::new()
        .set("format", FORMAT)
        .set("schema", SCHEMA)
        .set("created", created)
        .build()
        .pretty()
}

/// Whether TEXT is a store.json this tool writes into: format
/// `backotter-store`, schema 1.
///
/// # Errors
///
/// What it is instead.
pub fn check_store_json(text: &str) -> Result<(), String> {
    let v = json::parse(text.trim()).map_err(|_| "isn't JSON".to_string())?;
    if v.get_str("format") != Some(FORMAT) {
        return Err(format!("isn't a {FORMAT} document"));
    }
    match v.get_u64("schema") {
        Some(SCHEMA) => Ok(()),
        Some(n) => Err(format!(
            "is of schema {n}, a later BackOtter's: this bko-backup writes schema {SCHEMA}"
        )),
        None => Err("has no schema".into()),
    }
}

/// A local store: `backotter/` at the top of a file system.
#[derive(Debug)]
pub struct Store {
    machines: Dir,
    path: PathBuf,
}

impl Store {
    /// The store at the top of the file system mounted at TOP, made where
    /// missing: `backotter/` (0755), its store.json (`created` NOW, RFC
    /// 3339) and README.txt, and `machines/` (0755).  An existing
    /// store.json and README.txt are kept as they are (bko-store's
    /// `store-init`).
    ///
    /// # Errors
    ///
    /// TOP isn't a directory; `backotter/`, `machines/` or a store file is
    /// a link or of the wrong kind; store.json isn't a schema 1
    /// `backotter-store` document (another program's folder, or a store
    /// of a later schema); or a write failed.
    pub fn open(top: &Path, now: &str) -> Result<Self, String> {
        // autorewritten
        let store = Dir::open(top)?.sub(STORE, 0o755)?;
        if let Some(json) = store.read(STORE_JSON, STORE_JSON_MAX)? {
            let path = store.shown(STORE_JSON);
            let shown = path.display();
            let text = String::from_utf8(json).map_err(|_| format!("{shown} isn't text"))?;
            check_store_json(&text)
                .map_err(|e| format!("{shown} {e}: not a store this tool writes into"))?;
        } else {
            store.write(STORE_JSON, store_json(now).as_bytes(), 0o644)?;
        }
        store.write_if_missing(README, STORE_README.as_bytes(), 0o644)?;
        Ok(Store {
            machines: store.sub(MACHINES, 0o755)?,
            path: store.shown,
        })
    }

    /// The store at TOP as it is, nothing made or written (a dry run): None
    /// when there is no `backotter/` or `machines/`.
    ///
    /// # Errors
    ///
    /// As `open`: a link or a folder of the wrong kind, or a store.json
    /// that isn't a schema 1 `backotter-store` document.
    pub fn open_existing(top: &Path) -> Result<Option<Self>, String> {
        let fs = Dir::open(top)?;
        let Some(store) = fs.sub_existing(STORE)? else {
            return Ok(None);
        };
        if let Some(b) = store.read(STORE_JSON, STORE_JSON_MAX)? {
            let t = String::from_utf8(b)
                .map_err(|_| format!("{} isn't text", store.shown(STORE_JSON).display()))?;
            check_store_json(&t).map_err(|e| {
                format!(
                    "{} {e}: not a store this tool writes into",
                    store.shown(STORE_JSON).display()
                )
            })?;
        }
        let Some(machines) = store.sub_existing(MACHINES)? else {
            return Ok(None);
        };
        Ok(Some(Store {
            path: store.shown.clone(),
            machines,
        }))
    }

    /// `.../backotter`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The machine's folder as `machine` checks it, nothing made (a dry
    /// run); None when it isn't there.
    ///
    /// # Errors
    ///
    /// As `machine`.
    pub fn machine_existing(&self, id: &InstallId) -> Result<Option<Machine>, String> {
        let Some(dir) = self.machines.sub_existing(id.as_str())? else {
            return Ok(None);
        };
        if fs_type(&dir.f).is_none_or(|t| !NO_OWNERS.contains(&t.as_str())) {
            only_ours(&dir)?;
        }
        Ok(Some(Machine {
            path: dir.shown.clone(),
            dir,
        }))
    }

    /// The machine's folder (0700 when made): its repository, backups.txt,
    /// README.txt and logs.
    ///
    /// # Errors
    ///
    /// It can't be made, or is a link or not a directory.
    pub fn machine(&self, id: &InstallId) -> Result<Machine, String> {
        let dir = self.machines.sub(id.as_str(), 0o700)?;
        // The repository is handed to rustic-bko by path (`Machine::pin`
        // keeps every folder above this one out of it): no one else may
        // put a link where repo/ is.  FAT and exFAT have no links, and
        // their owner and modes are only the mount's options.
        if fs_type(&dir.f).is_none_or(|t| !NO_OWNERS.contains(&t.as_str())) {
            only_ours(&dir)?;
        }
        Ok(Machine {
            path: dir.shown.clone(),
            dir,
        })
    }
}

/// File systems with no owners, modes or links of their own.
const NO_OWNERS: [&str; 3] = ["vfat", "msdos", "exfat"];

/// The type of the file system F is on (its `mnt_id` in
/// `/proc/self/fdinfo`, found in this thread's mountinfo); None when it
/// can't be told.
#[cfg(target_os = "linux")]
fn fs_type(f: &File) -> Option<String> {
    use std::os::fd::AsRawFd;
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd())).ok()?;
    let id: u32 = info
        .lines()
        .find_map(|l| l.strip_prefix("mnt_id:"))?
        .trim()
        .parse()
        .ok()?;
    let mi = crate::ns::read_lossy("/proc/thread-self/mountinfo").ok()?;
    bko_holt::mounts::parse_mountinfo(&mi)
        .into_iter()
        .find(|m| m.id == id)
        .map(|m| m.fstype)
}

#[cfg(not(target_os = "linux"))]
fn fs_type(_: &File) -> Option<String> {
    None
}

/// DIR is owned by this process's user (root in a run) and no one else
/// can write to it.
fn only_ours(dir: &Dir) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let m = dir
        .f
        .metadata()
        .map_err(|e| format!("{}: {e}", dir.shown.display()))?;
    let me = bko_holt::sys::euid();
    if m.uid() != me {
        let who = if me == 0 {
            "root".to_string()
        } else {
            format!("user {me}")
        };
        return Err(format!(
            "{} is owned by user {}, not {who}: its owner could put a link where repo/ is \
             (chown it to {who}, or remove it)",
            dir.shown.display(),
            m.uid()
        ));
    }
    if m.mode() & 0o022 != 0 {
        return Err(format!(
            "{} can be written by other users (mode {:o}): one could put a link where repo/ \
             is (chmod go-w it)",
            dir.shown.display(),
            m.mode() & 0o7777
        ));
    }
    Ok(())
}

/// A machine's folder in a store.
#[derive(Debug)]
pub struct Machine {
    dir: Dir,
    path: PathBuf,
}

impl Machine {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The repository's path (`repo/`) on the drive, as messages, the
    /// README and bko-store name it; `rustic-bko init` makes it.  rustic-bko
    /// itself is given `pin`'s path: this one goes through folders other
    /// users may rename or replace while the run goes on.
    ///
    /// # Errors
    ///
    /// Something is there that isn't a directory, or is a link.
    pub fn repo(&self) -> Result<PathBuf, String> {
        self.dir.sub_existing(REPO)?;
        Ok(self.path.join(REPO))
    }

    /// The machine's folder, the very one held open, bind-mounted at AT
    /// (made 0700 when missing; a folder in the run's own mount namespace,
    /// under `/run/bko-backup`), then remounted nosuid, nodev, noexec; the
    /// repository's path through it (`AT/repo`), for rustic-bko.  No
    /// rename or link in the folders above the machine's (the drive's top,
    /// `backotter/`, `machines/`, which other users may be able to write)
    /// moves it, and `Store::machine` refused a machine folder others can
    /// write, so none is put where repo/ is.
    ///
    /// # Errors
    ///
    /// repo/ is a link or not a directory, or the mount failed or isn't
    /// the folder.
    #[cfg(target_os = "linux")]
    pub fn pin(&self, at: &Path) -> Result<PathBuf, String> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        self.repo()?;
        match std::fs::DirBuilder::new().mode(0o700).create(at) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("can't make {}: {e}", at.display())),
        }
        crate::ns::bind(&format!("/proc/self/fd/{}", self.dir.f.as_raw_fd()), at).map_err(|e| {
            format!(
                "can't mount {} at {}: {e}",
                self.path.display(),
                at.display()
            )
        })?;
        let want = self
            .dir
            .f
            .metadata()
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        let got = std::fs::symlink_metadata(at).map_err(|e| format!("{}: {e}", at.display()))?;
        if (got.dev(), got.ino()) != (want.dev(), want.ino()) {
            return Err(format!(
                "{} isn't {} after the mount",
                at.display(),
                self.path.display()
            ));
        }
        Ok(at.join(REPO))
    }

    /// backups.txt rewritten from the repository's snapshots (`backups_txt`).
    ///
    /// # Errors
    ///
    /// It couldn't be written; the old one is then as it was.
    pub fn write_backups_txt(&self, snaps: &[Snapshot]) -> Result<(), String> {
        self.dir
            .write(BACKUPS_TXT, backups_txt(snaps).as_bytes(), 0o644)
    }

    /// The machine's README.txt (`readme`'s text).  Written only once a
    /// backup is checked: bko-store's scan takes a README.txt to mean one
    /// was (its `finished`).
    ///
    /// # Errors
    ///
    /// It couldn't be written; the old one is then as it was.
    pub fn write_readme(&self, text: &str) -> Result<(), String> {
        self.dir.write(README, text.as_bytes(), 0o644)
    }

    /// Its `logs/` (0700 when made).
    ///
    /// # Errors
    ///
    /// As `Store::machine`.
    pub fn logs(&self) -> Result<Logs, String> {
        Ok(Logs {
            dir: self.dir.sub(LOGS, 0o700)?,
        })
    }

    /// `check --repair`'s take-out of the pack ID (a whole ID): its file,
    /// `repo/data/XX/ID`, moved into `damaged-packs/` in the machine's
    /// folder (made 0700 less the umask when missing, no `chmod`, which
    /// FAT and exFAT refuse; kept, never deleted), every name reached
    /// through the held folders, never by a path a link could redirect.
    ///
    /// # Errors
    ///
    /// ID isn't whole; something on the way, or the pack's file, is a link
    /// or of the wrong kind; or the move failed.
    pub fn take_out_pack(&self, id: &str) -> Result<TakenOut, String> {
        if !crate::rustic::parse::is_id(id) {
            return Err(format!("{id:?} isn't a whole pack ID"));
        }
        let repo = self
            .dir
            .sub_existing(REPO)?
            .ok_or_else(|| format!("{} isn't there", self.path.join(REPO).display()))?;
        let Some(data) = repo.sub_existing("data")? else {
            return Ok(TakenOut::Absent);
        };
        let Some(xx) = data.sub_existing(&id[..2])? else {
            return Ok(TakenOut::Absent);
        };
        let shown = xx.shown(id);
        match std::fs::symlink_metadata(xx.at(id)) {
            Ok(m) if m.is_file() => {}
            Ok(m) => return Err(kind_error(&m, &shown, "a plain file")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(TakenOut::Absent),
            Err(e) => return Err(format!("{}: {e}", shown.display())),
        }
        let aside = self.dir.sub(DAMAGED_PACKS, 0o700)?;
        std::fs::rename(xx.at(id), aside.at(id)).map_err(|e| {
            format!(
                "can't move {} to {}: {e}",
                shown.display(),
                aside.shown(id).display()
            )
        })?;
        aside.sync()?;
        xx.sync()?;
        Ok(TakenOut::Moved(aside.shown(id)))
    }

    /// Removes the files a rustic-bko left half written in `repo/`
    /// (`ID-tmp-`, which it renames to `ID` once whole; one that ended
    /// while another of its threads still wrote, as on a full drive, or
    /// was killed, leaves its own, and no rustic-bko command removes
    /// them); how many.  Only while none runs.
    ///
    /// # Errors
    ///
    /// Something on the way is a link or not a directory, or one can't be
    /// removed.
    pub fn remove_unfinished(&self) -> Result<usize, String> {
        let Some(repo) = self.dir.sub_existing(REPO)? else {
            return Ok(0);
        };
        let mut n = 0;
        for name in ["index", "keys", "snapshots"] {
            if let Some(d) = repo.sub_existing(name)? {
                n += remove_unfinished_in(&d)?;
            }
        }
        if let Some(data) = repo.sub_existing("data")? {
            for xx in data.names()?.iter().filter(|n| n.len() == 2) {
                if let Some(d) = data.sub_existing(xx)? {
                    n += remove_unfinished_in(&d)?;
                }
            }
        }
        Ok(n)
    }

    /// The lock a restic at work holds on the repository, by its file's
    /// name in `repo/locks/`: one younger than 30 minutes (restic writes
    /// its own anew every 5, and takes an older one for a dead restic's).
    /// rustic writes none.
    ///
    /// # Errors
    ///
    /// The folder is a link, or can't be listed.
    pub fn restic_lock(&self) -> Result<Option<String>, String> {
        let Some(repo) = self.dir.sub_existing(REPO)? else {
            return Ok(None);
        };
        let Some(locks) = repo.sub_existing("locks")? else {
            return Ok(None);
        };
        let live = |n: &String| {
            std::fs::symlink_metadata(locks.at(n))
                .and_then(|m| m.modified())
                // (An error: stamped later than now, so not old.)
                .is_ok_and(|t| t.elapsed().map_or(true, |a| a < RESTIC_LOCK_STALE))
        };
        Ok(locks.names()?.into_iter().find(live))
    }
}

/// restic's `staleLockTimeout`.
const RESTIC_LOCK_STALE: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// `Machine::remove_unfinished`'s in one folder.
fn remove_unfinished_in(d: &Dir) -> Result<usize, String> {
    let mut n = 0;
    for name in d.names()? {
        let half = name
            .strip_suffix("-tmp-")
            .is_some_and(crate::rustic::parse::is_id);
        if half && d.has_file(&name) {
            std::fs::remove_file(d.at(&name))
                .map_err(|e| format!("can't remove {}: {e}", d.shown(&name).display()))?;
            n += 1;
        }
    }
    Ok(n)
}

/// The folder in a machine's folder that takes the packs `check --repair`
/// moves out of `repo/`.
pub const DAMAGED_PACKS: &str = "damaged-packs";

/// What `Machine::take_out_pack` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakenOut {
    /// Moved there (as shown).
    Moved(PathBuf),
    /// The repository hasn't it: lost, or moved by an earlier repair.
    Absent,
}

// ---- logs -----------------------------------------------------------------------

/// A folder of runs' logs, one folder a run named by its UTC stamp
/// (`log_stamp`): `/var/log/backotter`, or a store's `logs/`.
#[derive(Debug)]
pub struct Logs {
    dir: Dir,
}

/// A run's folder: its name, and its `result.json` when it has one; why it
/// can't be read, when it is there and can't.
pub type RunFolder = (String, Result<Option<Vec<u8>>, String>);

/// A run's result, in its folder.
const RESULT: &str = "result.json";

impl Logs {
    /// The folder at P (0700 when made; its parent must be there).
    ///
    /// # Errors
    ///
    /// It can't be made, or is a link or not a directory.
    pub fn open(p: &Path) -> Result<Self, String> {
        let parent = p
            .parent()
            .filter(|x| !x.as_os_str().is_empty())
            .ok_or_else(|| format!("{} has no parent", p.display()))?;
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("{} names no folder", p.display()))?;
        Ok(Logs {
            dir: Dir::open_following(parent)?.sub(name, 0o700)?,
        })
    }

    pub fn path(&self) -> &Path {
        &self.dir.shown
    }

    /// A new run's folder (0700), named STAMP, or `STAMP-2`, `STAMP-3`, ...
    /// when that is taken, with this tool's mark (`RUN_MARK`) in it; its
    /// name.
    ///
    /// # Errors
    ///
    /// STAMP isn't one, or no folder could be made.
    pub fn new_run(&self, stamp: &str) -> Result<String, String> {
        if !is_log_name(stamp) {
            return Err(format!("{stamp:?} isn't a run's stamp"));
        }
        for n in 1..=99 {
            let name = if n == 1 {
                stamp.to_string()
            } else {
                format!("{stamp}-{n}")
            };
            if self.dir.has(&name)? {
                continue;
            }
            self.dir
                .sub(&name, 0o700)?
                .write(RUN_MARK, RUN_MARK_TEXT.as_bytes(), 0o600)?;
            return Ok(name);
        }
        Err(format!(
            "{}: 99 runs' folders named {stamp} already",
            self.path().display()
        ))
    }

    /// This tool's runs' folders (named as a run's, holding `RUN_MARK`),
    /// oldest first by name, each with its `result.json` when it has one
    /// (at most 1 MiB; `bko-backup status`).
    ///
    /// # Errors
    ///
    /// The folder can't be listed.
    pub fn runs(&self) -> Result<Vec<RunFolder>, String> {
        let mut out = Vec::new();
        for n in self.dir.names()? {
            if !is_log_name(&n) {
                continue;
            }
            let Ok(Some(d)) = self.dir.sub_existing(&n) else {
                continue;
            };
            if !d.has_file(RUN_MARK) {
                continue;
            }
            let result = d.read(RESULT, 1 << 20);
            out.push((n, result));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    /// BYTES as the `result.json` of the run's folder NAME: whole, or not
    /// there.
    ///
    /// # Errors
    ///
    /// It couldn't be written.
    pub fn write_result(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.dir
            .sub_existing(name)?
            .ok_or_else(|| format!("{} isn't there", self.run_path(name).display()))?
            .write(RESULT, bytes, 0o600)
    }

    /// The path of the run's folder NAME.
    pub fn run_path(&self, name: &str) -> PathBuf {
        self.dir.shown(name)
    }

    /// Removes this tool's runs' folders but the newest KEEP (by name) and
    /// EXCEPT (the run's own, newest or not: a clock set back names it
    /// earlier).  Only a folder named as a run's and holding `RUN_MARK` is
    /// this tool's: bko-stick-backup's runs in a machine folder both tools
    /// share (bko-stick-restore finds the machine's disks by their
    /// layout.json), links and anything else are left alone.  The names
    /// removed.
    ///
    /// # Errors
    ///
    /// The folder can't be listed, or one couldn't be removed.
    pub fn prune(&self, keep: usize, except: &str) -> Result<Vec<String>, String> {
        let ours =
            |n: &str| matches!(self.dir.sub_existing(n), Ok(Some(d)) if d.has_file(RUN_MARK));
        let runs: Vec<String> = self
            .dir
            .names()?
            .into_iter()
            .filter(|n| is_log_name(n) && n != except && ours(n))
            .collect();
        let keep_others = keep.saturating_sub(1);
        let n = runs.len().saturating_sub(keep_others);
        let mut gone = Vec::new();
        for name in runs.into_iter().take(n) {
            // A folder (no link: `ours`); remove_dir_all follows no link in it.
            std::fs::remove_dir_all(self.dir.at(&name))
                .map_err(|e| format!("can't remove {}: {e}", self.dir.shown(&name).display()))?;
            gone.push(name);
        }
        if !gone.is_empty() {
            self.dir.sync()?;
        }
        Ok(gone)
    }

    /// A copy of the run's folder FROM (the machine's own, under
    /// `/var/log/backotter`) as a new run's folder here, named as FROM is
    /// (`new_run`): its plain files (0600) and folders (0700), links and
    /// anything else left out.  The name it got and the files copied.
    ///
    /// # Errors
    ///
    /// FROM can't be read, or the copy couldn't be written (what was
    /// written stays: the next run's prune takes it).
    pub fn copy_run(&self, from: &Path) -> Result<(String, u64), String> {
        let stamp = from
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| is_log_name(n))
            .ok_or_else(|| format!("{} isn't a run's folder", from.display()))?;
        let base = stamp.get(..15).unwrap_or(stamp);
        let name = self.new_run(base)?;
        let to = self
            .dir
            .sub_existing(&name)?
            .ok_or_else(|| format!("{} went away", self.dir.shown(&name).display()))?;
        let src = Dir::open(from)?;
        let n = copy_tree(&src, &to, 0)?;
        Ok((name, n))
    }
}

/// The deepest folder `copy_tree` goes into.
const COPY_DEPTH: usize = 8;

fn copy_tree(src: &Dir, to: &Dir, depth: usize) -> Result<u64, String> {
    let mut n = 0;
    for name in src.names()? {
        // The run's mark: new_run gave the copy its own.
        if depth == 0 && name == RUN_MARK {
            continue;
        }
        let shown = src.shown(&name);
        // Links, devices, FIFOs and sockets are left out, never opened.
        let Some((held, m)) = open_path(&src.at(&name), &shown)? else {
            continue;
        };
        if m.is_dir() {
            if depth < COPY_DEPTH {
                let sub_src = Dir {
                    f: reopen(&held, REOPEN_DIR, &shown)?,
                    shown,
                };
                let sub_to = to.sub(&name, 0o700)?;
                n += copy_tree(&sub_src, &sub_to, depth + 1)?;
            }
        } else if m.is_file() {
            let f = reopen(&held, 0, &shown)?;
            let dest = to.shown(&name);
            let copied = (|| {
                let mut out = new_file(&to.at(&name), 0o600)?;
                std::io::copy(&mut &f, &mut out)?;
                out.sync_all()
            })();
            copied.map_err(|e| {
                format!("can't copy {} to {}: {e}", shown.display(), dest.display())
            })?;
            n += 1;
        }
    }
    to.sync()?;
    Ok(n)
}

/// A run's folder name: `YYYYMMDD-HHMMSS`, or that and `-N`.
pub fn is_log_name(n: &str) -> bool {
    let b = n.as_bytes();
    let stamp = b.len() >= 15
        && b[..15].iter().enumerate().all(|(i, c)| {
            if i == 8 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    let rest = &b[b.len().min(15)..];
    stamp
        && (rest.is_empty()
            || (rest.len() >= 2
                && rest.len() <= 3
                && rest[0] == b'-'
                && rest[1..].iter().all(u8::is_ascii_digit)
                && rest[1] != b'0'))
}

// ---- times ------------------------------------------------------------------------

/// SECS since 1970 as UTC (year, month, day, hour, minute, second):
/// Howard Hinnant's `civil_from_days`, before 1970 too.
pub fn civil(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    // Each below its bound: the casts can't lose anything.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (
        y,
        m as u32,
        d as u32,
        (rem / 3600) as u32,
        (rem % 3600 / 60) as u32,
        (rem % 60) as u32,
    )
}

/// A run's folder name for SECS: `YYYYMMDD-HHMMSS`, UTC (bko-stick-backup's
/// `date -u +%Y%m%d-%H%M%S`).
pub fn log_stamp(secs: i64) -> String {
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

/// A backup's name in backups.txt (bko-store's `backup_name`):
/// `bkoYYMMDDHHMM`, its time in UTC.
pub fn backup_name(secs: i64) -> String {
    let (y, mo, d, h, mi, _) = civil(secs);
    format!("bko{:02}{mo:02}{d:02}{h:02}{mi:02}", y.rem_euclid(100))
}

// ---- backups.txt ------------------------------------------------------------------

/// The snapshot tags backups.txt adds to a line (bko-store's `LEFT_OUT`):
/// a folder left out, a partition left empty, files that couldn't be read,
/// an array or a pool with a member missing, what a restore will do.  This
/// tool gives the first and the third; the others are of bko-stick-backup's
/// snapshots, in the same repository.
const LINE_TAGS: [&str; 6] = [
    "excluded:",
    "left-empty:",
    "partial:",
    "degraded:",
    "restore-refused",
    "restore-asks",
];

/// Whether C is white space as Python's `str.isspace` (bko-store's `\s`)
/// has it: Unicode's, and the four ASCII separators.
fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// backups.txt (bko-store's `backups-txt`, each snapshot's own hostname):
/// nine comment lines, then one line a snapshot, oldest first (by its
/// time to the second, then ID, as bko-store sorts), its name, `checked`
/// or `unchecked`, its hostname (white space as `_`, none `-`), its ID's
/// first 8 digits, and those of its tags that are `LINE_TAGS`, in their
/// own order.
pub fn backups_txt(snaps: &[Snapshot]) -> String {
    // Without a raw volume's image that isn't merged into its backup yet.
    let mut order: Vec<&Snapshot> = snaps.iter().filter(|s| s.label != "bko-raw").collect();
    order.sort_by(|a, b| a.utc.0.cmp(&b.utc.0).then_with(|| a.id.cmp(&b.id)));
    let mut out = String::from(
        "# BackOtter: this computer's backups, oldest first.  \"checked\": its\n\
         # read-back check passed.  The repository wins where this file differs.\n\
         # partial:N: N paths couldn't be read whole; degraded:NAME: the array or\n\
         # pool NAME was backed up with a member missing; left-empty:NAME: the\n\
         # partition NAME was left empty (a restore makes it again, empty).\n\
         # excluded:NAME: the folder or volume NAME was left out; restore-refused:\n\
         # a restore will refuse the backup as it is; restore-asks: a restore will\n\
         # need a decision.\n\
         # name  check  computer  snapshot  [what it left out, and what a restore will do]\n",
    );
    for s in order {
        let host = if s.hostname.is_empty() {
            "-".to_string()
        } else {
            let mut h = String::new();
            let mut in_space = false;
            for c in s.hostname.chars() {
                if py_space(c) {
                    if !in_space {
                        h.push('_');
                    }
                    in_space = true;
                } else {
                    h.push(c);
                    in_space = false;
                }
            }
            h
        };
        let mut row = vec![
            backup_name(s.utc.0),
            if s.has_tag(crate::rustic::argv::UNCHECKED) {
                "unchecked"
            } else {
                "checked"
            }
            .to_string(),
            host,
            s.id[..8].to_string(),
        ];
        let shown = |t: &&String| LINE_TAGS.iter().any(|p| t.starts_with(p));
        row.extend(s.tags.iter().filter(shown).cloned());
        out.push_str(&row.join("  "));
        out.push('\n');
    }
    out
}

// ---- the machine's README.txt -------------------------------------------------------

/// A disk backed up, as the machine's README.txt lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// The machine's name for it (`vda`, `nvme0n1`).
    pub name: String,
    /// The dump's own words for its size (`16 GiB`).
    pub size: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
}

/// The disks of LAYOUT (a `bko-holt dump`, made with one `--only-disk`
/// per recorded disk): `storage.disks`, in its order; a disk whose name
/// isn't a plain device name is left out.
pub fn readme_disks(layout: &Value) -> Vec<Disk> {
    let text = |d: &Value, k: &str| d.get_str(k).map(|s| clean(s, 64)).filter(|s| !s.is_empty());
    layout
        .arr_at(&["storage", "disks"])
        .iter()
        .filter_map(|d| {
            let name = d.get_str("name")?;
            bko_holt::sys::safe_dev_name(name).then(|| Disk {
                name: name.to_string(),
                size: text(d, "size"),
                model: text(d, "model"),
                serial: text(d, "serial"),
            })
        })
        .collect()
}

/// What the machine's README.txt says.
#[derive(Debug)]
pub struct Readme<'a> {
    /// The machine's hostname and OS (`os.pretty_name`), as the dump has
    /// them; empty when none.
    pub hostname: &'a str,
    pub os: &'a str,
    pub install_id: &'a InstallId,
    /// The store's file system's UUID (config's target), for the mount by
    /// hand.
    pub fs_uuid: &'a str,
    /// The newest checked snapshot.
    pub checked: &'a Snapshot,
    /// The newest snapshot, when it isn't the checked one.
    pub newest: Option<&'a Snapshot>,
    pub disks: &'a [Disk],
    /// Whether the layout has encrypted volumes (LUKS, ZFS native
    /// encryption): a restore needs their keys.
    pub encrypted: bool,
    /// Whether the checked snapshot keeps LUKS2 headers.
    pub luks_headers: bool,
    /// Whether setup made recovery words.
    pub recovery_key: bool,
    /// What setup left out (file systems, datasets), as the results name
    /// them.
    pub left_out: &'a [String],
}

/// TEXT on one line: control characters as spaces, runs of white space as
/// one, at most N characters.
fn clean(text: &str, n: usize) -> String {
    let t: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    t.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(n)
        .collect()
}

/// A snapshot's time as people read it: `2026-12-16 01:02 UTC`.
fn when(s: &Snapshot) -> String {
    let (y, mo, d, h, mi, _) = civil(s.utc.0);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02} UTC")
}

/// The machine's README.txt: what this folder is, the machine and its
/// disks, the checked backup, and the restore by hand (bko-stick-backup's
/// README, for a backup made on the machine itself).  bko-store's scan
/// reads its `Machine: HOST, OS` line.
#[allow(clippy::too_many_lines, reason = "the README's text, line by line")]
pub fn readme(r: &Readme<'_>) -> String {
    let host = clean(r.hostname, 64);
    let os = clean(r.os, 64);
    let id = r.install_id.as_str();
    let c = r.checked;
    let tags_of = |s: &Snapshot, prefix: &str| -> Vec<String> {
        s.tags
            .iter()
            .filter_map(|t| t.strip_prefix(prefix).map(|x| clean(x, 200)))
            .collect()
    };
    let excluded = tags_of(c, "excluded:");
    let partial = tags_of(c, "partial:");
    let uuid: String = r
        .fs_uuid
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
        .collect();
    let mut t = String::new();
    let mut line = |s: &str| {
        t.push_str(s);
        t.push('\n');
    };
    line("BackOtter: this computer's backups, made by bko-backup on the computer itself.");
    line("");
    if !excluded.is_empty() {
        line(&format!(
            "NOT BACKED UP by the last checked backup: the contents of {}.",
            excluded.join(", ")
        ));
        line("Their folders are in the backup, empty.  Back them up separately.");
        line("");
    }
    if !r.left_out.is_empty() {
        let l: Vec<String> = r.left_out.iter().map(|x| clean(x, 200)).collect();
        line(&format!(
            "Left out at setup, so a restore doesn't bring them back: {}.",
            l.join(", ")
        ));
        line("");
    }
    line(&format!(
        "Machine:     {}, {}",
        if host.is_empty() {
            "no hostname"
        } else {
            &host
        },
        if os.is_empty() { "unknown system" } else { &os }
    ));
    line(&format!("Folder:      {id}"));
    // bko-stick-backup's line, which bko-stick-restore reads in a folder
    // both tools write: "Last backup: YYYYMMDD-HHMMSS (UTC)".
    line(&format!(
        "Last backup: {} (UTC), {}, read back and checked",
        log_stamp(c.utc.0),
        backup_name(c.utc.0)
    ));
    line(&format!("Checked snapshot: {}", c.id));
    for p in &partial {
        line(&format!(
            "It is PARTIAL: {p} files couldn't be read (its run's log lists them)."
        ));
    }
    if let Some(n) = r.newest.filter(|n| n.id != c.id) {
        line(&format!(
            "Newest backup: {} ({}), snapshot {},",
            backup_name(n.utc.0),
            when(n),
            &n.id[..8]
        ));
        line("NOT checked: see backups.txt and logs/.");
    }
    line("");
    line("Disks backed up:");
    for d in r.disks {
        let mut w = vec![d.name.clone()];
        w.extend(d.size.iter().cloned());
        w.extend(d.model.iter().cloned());
        w.extend(d.serial.iter().map(|s| format!("serial {s}")));
        line(&format!("  {}", w.join("  ")));
    }
    line("");
    line("repo/ is a rustic repository (restic reads it too), encrypted with this");
    line("computer's backup password, the one typed at `bko-backup setup`.  The computer");
    line("keeps a copy in /var/lib/backotter/password, lost with its disks: keep the");
    line("password somewhere else too.");
    if r.recovery_key {
        line("The 12 recovery words setup showed open it as well.");
    }
    line("Without it, nobody (BackOtter included) can read these backups.  backups.txt");
    line("lists them; one marked \"unchecked\" didn't pass its read-back check.");
    line("");
    if r.luks_headers {
        line("Each backup carries this computer's disk layout, at /.bko-holt/system.json,");
        line("and its LUKS2 headers, at /.bko-holt/luks-headers/.");
    } else {
        line("Each backup carries this computer's disk layout, at /.bko-holt/system.json.");
    }
    line("");
    line("To restore this computer (it ERASES the disks it restores onto):");
    line("  1. Plug this drive in, boot the computer from a BackOtter rescue stick and");
    line("     choose the restore: it finds this folder on the disks it can see.");
    line("     Or, by hand, from the stick's shell:");
    line(&format!(
        "  2. mkdir -p /mnt/bko-store; mount -o ro UUID={uuid} /mnt/bko-store"
    ));
    line(&format!("  3. M=/mnt/bko-store/backotter/machines/{id}"));
    line("     put the password in a file in RAM, e.g. /run/pw, then");
    line("     mkdir -m 700 /run/bko; bko-holt snapshot-layout /run/bko/layout.json \\");
    line(&format!(
        "       --repo $M/repo --password-file /run/pw --snapshot {}",
        c.id
    ));
    if r.luks_headers {
        line("     bko-holt luks-headers /run/bko/layout.json /run/bko/luks-headers \\");
        line(&format!(
            "       --repo $M/repo --password-file /run/pw --snapshot {}",
            c.id
        ));
    }
    line("     bko-holt load /run/bko/layout.json \\");
    for d in r.disks {
        line(&format!(
            "       --map {0}=/dev/{0} --erase /dev/{0} \\",
            d.name
        ));
    }
    if !r.disks.is_empty() {
        let only: Vec<String> = r
            .disks
            .iter()
            .map(|d| format!("--only-disk {}", d.name))
            .collect();
        line(&format!("       {} \\", only.join(" ")));
    }
    line(&format!(
        "       --repo $M/repo --password-file /run/pw --snapshot {} \\",
        c.id
    ));
    if r.luks_headers {
        line("       --luks-header-dir /run/bko/luks-headers \\");
    }
    line("       --archiver rustic-bko");
    line("     prints the plan; check the disks it names, then run it again with");
    line("     --through restore --commit, then --through close --commit.");
    line("     The disk names are this computer's: the rescue may name them otherwise.");
    line("     Match them by size, model and serial (lsblk -o NAME,SIZE,MODEL,SERIAL)");
    line("     and change each --map and --erase to suit.  (--only-disk: it writes to");
    line("     no other disk.)");
    if r.encrypted {
        line("     Encrypted volumes: add --key-file NAME=FILE for each (its passphrase in a");
        line("     file in RAM, no final newline; NAME its UUID, crypttab name or dataset).");
        line("     A backup opens only with the passphrase each volume had when that backup");
        line("     was made: one changed since then means the old one for older backups.");
    }
    if r.recovery_key {
        line("     Lost the password: mkdir -m 700 /run/bko; cat | bko-holt recovery-words");
        line("     /run/bko/pw --json, the 12 words typed, then Ctrl-D, writes it to");
        line("     /run/bko/pw (use that for --password-file).");
    }
    line("logs/ has each run's log.");
    t
}

#[cfg(test)]
#[allow(clippy::many_single_char_names, reason = "short-lived test values")]
mod tests {
    use super::*;

    fn snap(id: char, time: &str, host: &str, tags: &[&str]) -> Snapshot {
        let id: String = std::iter::repeat_n(id, 64).collect();
        Snapshot {
            utc: crate::rustic::parse::utc(time).unwrap(),
            time: time.to_string(),
            original: None,
            tree: String::new(),
            hostname: host.to_string(),
            label: String::new(),
            paths: vec!["/".into()],
            tags: tags.iter().map(|t| (*t).to_string()).collect(),
            error_count: 0,
            id,
        }
    }

    #[test]
    fn names_and_stamps() {
        assert_eq!(backup_name(0), "bko7001010000");
        assert_eq!(log_stamp(0), "19700101-000000");
        // 2026-12-16T01:02:03Z
        let t = crate::rustic::parse::utc("2026-12-16T01:02:03Z").unwrap().0;
        assert_eq!(backup_name(t), "bko2612160102");
        assert_eq!(log_stamp(t), "20261216-010203");
        // Before 1970, as Python's gmtime has it.
        assert_eq!(log_stamp(-1), "19691231-235959");
        assert_eq!(backup_name(-86_400 * 366), "bko6812310000");
        // Leap day, and a century.
        let t = crate::rustic::parse::utc("2000-02-29T23:59:59Z").unwrap().0;
        assert_eq!(log_stamp(t), "20000229-235959");
        assert_eq!(backup_name(t), "bko0002292359");
    }

    #[test]
    fn log_names() {
        for ok in ["20261216-010203", "20261216-010203-2", "20261216-010203-99"] {
            assert!(is_log_name(ok), "{ok}");
        }
        for bad in [
            "",
            "20261216-01020",
            "20261216_010203",
            "20261216-010203-",
            "20261216-010203-0",
            "20261216-010203-100",
            "20261216-010203x",
            "x0261216-010203",
            "20261216-010203-2a",
        ] {
            assert!(!is_log_name(bad), "{bad}");
        }
    }

    #[test]
    fn store_json_checked() {
        let t = store_json("2026-12-16T01:02:03Z");
        assert_eq!(
            t,
            "{\n  \"format\": \"backotter-store\",\n  \"schema\": 1,\n  \"created\": \"2026-12-16T01:02:03Z\"\n}\n"
        );
        check_store_json(&t).unwrap();
        // bko-store's own (Python's indent=2), and one with more keys.
        check_store_json(
            "{\"format\": \"backotter-store\", \"schema\": 1, \"created\": \"x\", \"more\": [1]}",
        )
        .unwrap();
        for (bad, why) in [
            ("", "isn't JSON"),
            ("[]", "isn't a backotter-store"),
            (
                "{\"format\": \"other\", \"schema\": 1}",
                "isn't a backotter-store",
            ),
            ("{\"format\": \"backotter-store\"}", "has no schema"),
            (
                "{\"format\": \"backotter-store\", \"schema\": 2}",
                "schema 2",
            ),
        ] {
            let e = check_store_json(bad).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    #[test]
    fn backups_txt_lines() {
        let snaps = vec![
            snap('b', "2026-12-16T01:02:03+01:00", "lovelace", &[]),
            snap(
                'a',
                "2026-12-16T00:02:03.5Z",
                "love lace\u{1f}x",
                &["bko-unchecked", "partial:3", "excluded:/srv/a", "x"],
            ),
            snap(
                'c',
                "2026-12-15T23:59:00Z",
                "",
                &["excluded:/b", "left-empty:sda4", "degraded:md0"],
            ),
        ];
        assert_eq!(
            backups_txt(&snaps),
            "# BackOtter: this computer's backups, oldest first.  \"checked\": its\n\
             # read-back check passed.  The repository wins where this file differs.\n\
             # partial:N: N paths couldn't be read whole; degraded:NAME: the array or\n\
             # pool NAME was backed up with a member missing; left-empty:NAME: the\n\
             # partition NAME was left empty (a restore makes it again, empty).\n\
             # excluded:NAME: the folder or volume NAME was left out; restore-refused:\n\
             # a restore will refuse the backup as it is; restore-asks: a restore will\n\
             # need a decision.\n\
             # name  check  computer  snapshot  [what it left out, and what a restore will do]\n\
             bko2612152359  checked  -  cccccccc  excluded:/b  left-empty:sda4  degraded:md0\n\
             bko2612160002  unchecked  love_lace_x  aaaaaaaa  partial:3  excluded:/srv/a\n\
             bko2612160002  checked  lovelace  bbbbbbbb\n"
        );
        assert_eq!(backups_txt(&[]).lines().count(), 9);
    }

    fn layout() -> Value {
        json::parse(
            r#"{"storage": {"disks": [
                {"name": "nvme0n1", "size": "476.9 GiB", "model": "WD  Blue\nSN580", "serial": "23 01"},
                {"name": "vda", "size": "16 GiB", "model": null, "serial": null},
                {"name": "../x", "size": "1 GiB"}
            ]}}"#,
        )
        .unwrap()
    }

    #[test]
    fn disks_from_the_layout() {
        let d = readme_disks(&layout());
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].model.as_deref(), Some("WD Blue SN580"));
        assert_eq!(d[0].serial.as_deref(), Some("23 01"));
        assert_eq!(d[1].name, "vda");
        assert_eq!(d[1].model, None);
        assert!(readme_disks(&Value::Null).is_empty());
    }

    #[test]
    fn readme_text() {
        let id = InstallId::parse("0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7").unwrap();
        let c = snap(
            'c',
            "2026-12-15T23:59:00Z",
            "lovelace",
            &["excluded:/srv/cache", "partial:2"],
        );
        let n = snap('d', "2026-12-16T23:59:00Z", "lovelace", &["bko-unchecked"]);
        let disks = readme_disks(&layout());
        let left = vec!["/data (UUID 1234)".to_string()];
        let r = Readme {
            hostname: "lovelace",
            os: "Debian GNU/Linux 13 (trixie)",
            install_id: &id,
            fs_uuid: "5a1e-77c0; rm",
            checked: &c,
            newest: Some(&n),
            disks: &disks,
            encrypted: true,
            luks_headers: true,
            recovery_key: true,
            left_out: &left,
        };
        let t = readme(&r);
        assert!(
            t.contains("\nMachine:     lovelace, Debian GNU/Linux 13 (trixie)\n"),
            "{t}"
        );
        assert!(t.contains(&format!("\nFolder:      {id}\n")));
        assert!(t.contains(&format!("\nChecked snapshot: {}\n", c.id)));
        assert!(t.contains(
            "\nLast backup: 20261215-235900 (UTC), bko2612152359, read back and checked\n"
        ));
        assert!(t.contains(
            "Newest backup: bko2612162359 (2026-12-16 23:59 UTC), snapshot dddddddd,\nNOT checked"
        ));
        assert!(t.contains("the contents of /srv/cache."));
        assert!(t.contains("It is PARTIAL: 2 files"));
        assert!(t.contains(
            "Left out at setup, so a restore doesn't bring them back: /data (UUID 1234)."
        ));
        assert!(t.contains("  nvme0n1  476.9 GiB  WD Blue SN580  serial 23 01\n  vda  16 GiB\n"));
        assert!(t.contains("mount -o ro UUID=5a1e-77c0rm /mnt/bko-store\n"));
        assert!(t.contains(&format!("M=/mnt/bko-store/backotter/machines/{id}\n")));
        assert!(
            t.contains(
                "     bko-holt load /run/bko/layout.json \\\n       \
             --map nvme0n1=/dev/nvme0n1 --erase /dev/nvme0n1 \\\n       \
             --map vda=/dev/vda --erase /dev/vda \\\n       \
             --only-disk nvme0n1 --only-disk vda \\\n"
            ),
            "{t}"
        );
        assert!(t.contains("--luks-header-dir /run/bko/luks-headers"));
        assert!(t.contains("bko-holt luks-headers /run/bko/layout.json"));
        assert!(t.contains("--key-file NAME=FILE"));
        assert!(t.contains("recovery-words"));
        // Nothing a terminal would act on; every line but those holding a
        // snapshot's whole ID fits 80 columns.
        for l in t.lines() {
            assert!(!l.chars().any(char::is_control), "{l:?}");
            assert!(l.contains(&c.id) || l.chars().count() <= 80, "{l}");
        }
        // bko-store's machine_info reads "Machine: HOST, OS".
        let bare = Readme {
            hostname: " ",
            os: "",
            newest: Some(&c),
            encrypted: false,
            luks_headers: false,
            recovery_key: false,
            left_out: &[],
            ..r
        };
        let t = readme(&bare);
        assert!(t.contains("\nMachine:     no hostname, unknown system\n"));
        assert!(!t.contains("Newest backup"));
        assert!(!t.contains("luks"));
        assert!(!t.contains("--key-file"));
        assert!(!t.contains("recovery"));
    }

    #[cfg(target_os = "linux")]
    mod fs {
        use super::super::*;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        fn tmp(name: &str) -> PathBuf {
            let base = std::env::var_os("BKO_HOLT_TEST_TMP")
                .or_else(|| std::env::var_os("TMPDIR"))
                .map_or_else(std::env::temp_dir, PathBuf::from);
            let d = base.join(format!("bko-backup-store-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            d
        }

        const NOW: &str = "2026-12-16T01:02:03Z";

        #[test]
        fn a_new_store() {
            let d = tmp("new");
            let s = Store::open(&d, NOW).unwrap();
            assert_eq!(s.path(), d.join("backotter"));
            let top = d.join("backotter");
            assert_eq!(
                std::fs::read_to_string(top.join("store.json")).unwrap(),
                store_json(NOW)
            );
            assert_eq!(
                std::fs::read_to_string(top.join("README.txt")).unwrap(),
                STORE_README
            );
            assert!(top.join("machines").is_dir());
            assert!(!top.join("store.json.new").exists());
            let id = InstallId::parse("root-0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7").unwrap();
            let m = s.machine(&id).unwrap();
            assert_eq!(m.path(), top.join("machines").join(id.as_str()));
            assert_eq!(std::fs::metadata(m.path()).unwrap().mode() & 0o077, 0);
            assert_eq!(m.repo().unwrap(), m.path().join("repo"));
            m.write_backups_txt(&[]).unwrap();
            m.write_readme("hello\n").unwrap();
            assert_eq!(
                std::fs::read_to_string(m.path().join("README.txt")).unwrap(),
                "hello\n"
            );
            m.write_readme("again\n").unwrap();
            assert_eq!(
                std::fs::read_to_string(m.path().join("README.txt")).unwrap(),
                "again\n"
            );
            // Opened again: the files kept as they are.
            std::fs::write(top.join("README.txt"), "mine\n").unwrap();
            let created = "{\"format\": \"backotter-store\", \"schema\": 1, \"created\": \"2026-01-01T00:00:00Z\"}\n";
            std::fs::write(top.join("store.json"), created).unwrap();
            let s = Store::open(&d, "2027-01-01T00:00:00Z").unwrap();
            assert_eq!(
                std::fs::read_to_string(top.join("README.txt")).unwrap(),
                "mine\n"
            );
            assert_eq!(
                std::fs::read_to_string(top.join("store.json")).unwrap(),
                created
            );
            s.machine(&id).unwrap();
            // A machine folder others can write: refused (one could put a
            // link where repo/ is).  0755 is fine.
            let set = |mode: u32| {
                std::fs::set_permissions(m.path(), std::fs::Permissions::from_mode(mode)).unwrap();
            };
            set(0o775);
            let e = s.machine(&id).unwrap_err();
            assert!(
                e.contains("can be written by other users (mode 775)"),
                "{e}"
            );
            set(0o757);
            assert!(s.machine(&id).is_err());
            set(0o755);
            s.machine(&id).unwrap();
            std::fs::remove_dir_all(&d).unwrap();
        }

        /// A dry run's store: nothing made, the machine's folder checked.
        #[test]
        fn an_existing_store_read_only() {
            let d = tmp("existing");
            assert!(Store::open_existing(&d).unwrap().is_none());
            assert!(!d.join("backotter").exists(), "nothing made");
            let id = InstallId::parse("root-0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7").unwrap();
            let s = Store::open(&d, NOW).unwrap();
            let m = s.machine(&id).unwrap();
            let s = Store::open_existing(&d).unwrap().unwrap();
            let other = InstallId::parse("root-1b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7").unwrap();
            assert!(s.machine_existing(&other).unwrap().is_none());
            assert!(!s.path().join("machines").join(other.as_str()).exists());
            assert_eq!(s.machine_existing(&id).unwrap().unwrap().path(), m.path());
            std::fs::set_permissions(m.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
            assert!(s.machine_existing(&id).is_err());
            std::fs::set_permissions(m.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
            // A link where backotter/ is: refused, not followed.
            let e = tmp("existing-link");
            std::os::unix::fs::symlink(d.join("backotter"), e.join("backotter")).unwrap();
            assert!(Store::open_existing(&e).is_err());
            std::fs::remove_dir_all(&d).unwrap();
            std::fs::remove_dir_all(&e).unwrap();
        }

        /// `check --repair`'s take-out: moved and kept; a pack already gone
        /// is said absent; links never followed.
        #[test]
        fn packs_taken_out() {
            let d = tmp("takeout");
            let id = InstallId::parse("root-0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7").unwrap();
            let m = Store::open(&d, NOW).unwrap().machine(&id).unwrap();
            let pack = "ab".to_string() + &"0".repeat(62);
            assert!(m.take_out_pack(&pack).is_err(), "no repo/");
            let data = m.path().join("repo/data/ab");
            std::fs::create_dir_all(&data).unwrap();
            assert_eq!(m.take_out_pack(&pack).unwrap(), TakenOut::Absent);
            std::fs::write(data.join(&pack), b"pack").unwrap();
            let to = m.path().join(DAMAGED_PACKS).join(&pack);
            assert_eq!(m.take_out_pack(&pack).unwrap(), TakenOut::Moved(to.clone()));
            assert!(!data.join(&pack).exists());
            assert_eq!(std::fs::read(&to).unwrap(), b"pack");
            assert_eq!(m.take_out_pack(&pack).unwrap(), TakenOut::Absent);
            assert!(m.take_out_pack("../x").is_err());
            // A link in the pack's place, or where data/ is: refused.
            let other = "ac".to_string() + &"0".repeat(62);
            std::fs::create_dir_all(m.path().join("repo/data/ac")).unwrap();
            std::os::unix::fs::symlink(&to, m.path().join("repo/data/ac").join(&other)).unwrap();
            assert!(m.take_out_pack(&other).is_err());
            std::fs::remove_dir_all(m.path().join("repo/data")).unwrap();
            std::os::unix::fs::symlink(d.join("elsewhere"), m.path().join("repo/data")).unwrap();
            assert!(m.take_out_pack(&pack).is_err());
            std::fs::remove_dir_all(&d).unwrap();
        }

        /// `bko-backup prune`'s removal of half-written files: those alone,
        /// never the repository's own, a link or a folder.
        #[test]
        fn unfinished_files_removed() {
            let d = tmp("unfinished");
            let id = InstallId::parse("root-0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7").unwrap();
            let m = Store::open(&d, NOW).unwrap().machine(&id).unwrap();
            assert_eq!(m.remove_unfinished().unwrap(), 0, "no repo/");
            let repo = m.path().join("repo");
            let (a, b) = ("ab".to_string() + &"0".repeat(62), "c".repeat(64));
            let half = |x: &str| format!("{x}-tmp-");
            let mut stay = Vec::new();
            for (dir, x) in [
                ("data/ab", &a),
                ("index", &b),
                ("snapshots", &b),
                ("keys", &b),
            ] {
                let dir = repo.join(dir);
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join(half(x)), b"half").unwrap();
                for whole in [x.clone(), "notes-tmp-".into(), format!("{x}-tmp-x")] {
                    std::fs::write(dir.join(&whole), b"whole").unwrap();
                    stay.push(dir.join(whole));
                }
            }
            std::fs::write(repo.join("config"), b"config").unwrap();
            std::fs::create_dir_all(repo.join("data/ac").join(half(&b))).unwrap();
            std::os::unix::fs::symlink(repo.join("config"), repo.join("data/ac").join(half(&a)))
                .unwrap();
            stay.extend([repo.join("config"), repo.join("data/ac").join(half(&b))]);
            stay.push(repo.join("data/ac").join(half(&a)));
            assert_eq!(m.remove_unfinished().unwrap(), 4);
            for f in &stay {
                assert!(f.symlink_metadata().is_ok(), "{}", f.display());
            }
            assert!(!repo.join("data/ab").join(half(&a)).exists());
            assert_eq!(m.remove_unfinished().unwrap(), 0);
            // A link where a folder of the repository's is: not followed.
            std::os::unix::fs::symlink(d.join("elsewhere"), repo.join("data/ad")).unwrap();
            assert!(m.remove_unfinished().is_err());
            std::fs::remove_dir_all(&d).unwrap();
        }

        /// A restic at work is told by its lock's age.
        #[test]
        fn restic_locks() {
            let d = tmp("restic-lock");
            let id = InstallId::parse("root-0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7").unwrap();
            let m = Store::open(&d, NOW).unwrap().machine(&id).unwrap();
            assert_eq!(m.restic_lock().unwrap(), None);
            let locks = m.path().join("repo/locks");
            std::fs::create_dir_all(&locks).unwrap();
            assert_eq!(m.restic_lock().unwrap(), None);
            let lock = "d".repeat(64);
            let f = File::create(locks.join(&lock)).unwrap();
            assert_eq!(m.restic_lock().unwrap(), Some(lock.clone()));
            let now = std::time::SystemTime::now();
            let at = |ago: u64| f.set_modified(now - std::time::Duration::from_secs(ago));
            at(29 * 60).unwrap();
            assert_eq!(m.restic_lock().unwrap(), Some(lock.clone()));
            at(31 * 60).unwrap();
            assert_eq!(m.restic_lock().unwrap(), None, "a dead restic's");
            f.set_modified(now + std::time::Duration::from_secs(3600))
                .unwrap();
            assert_eq!(m.restic_lock().unwrap(), Some(lock));
            std::fs::remove_dir_all(&d).unwrap();
        }

        #[test]
        fn not_a_store_of_ours() {
            let d = tmp("foreign");
            std::fs::create_dir(d.join("backotter")).unwrap();
            std::fs::write(d.join("backotter/store.json"), "{\"format\": \"photos\"}").unwrap();
            let e = Store::open(&d, NOW).unwrap_err();
            assert!(e.contains("isn't a backotter-store document"), "{e}");
            std::fs::write(
                d.join("backotter/store.json"),
                "{\"format\": \"backotter-store\", \"schema\": 2}",
            )
            .unwrap();
            let e = Store::open(&d, NOW).unwrap_err();
            assert!(e.contains("schema 2"), "{e}");
            assert!(!d.join("backotter/README.txt").exists());
            std::fs::remove_dir_all(&d).unwrap();
        }

        /// Links are never followed, and a FIFO never blocks.
        #[test]
        fn links_and_fifos() {
            use std::os::unix::fs::symlink;
            let d = tmp("links");
            let elsewhere = d.join("elsewhere");
            std::fs::create_dir(&elsewhere).unwrap();
            let fs = d.join("fs");
            std::fs::create_dir(&fs).unwrap();
            symlink(&elsewhere, fs.join("backotter")).unwrap();
            let e = Store::open(&fs, NOW).unwrap_err();
            assert!(e.ends_with("backotter is a symbolic link"), "{e}");
            assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
            std::fs::remove_file(fs.join("backotter")).unwrap();

            // store.json and machines/ as links.
            std::fs::create_dir(fs.join("backotter")).unwrap();
            std::fs::write(elsewhere.join("s.json"), store_json(NOW)).unwrap();
            symlink(elsewhere.join("s.json"), fs.join("backotter/store.json")).unwrap();
            let e = Store::open(&fs, NOW).unwrap_err();
            assert!(e.ends_with("store.json is a symbolic link"), "{e}");
            std::fs::remove_file(fs.join("backotter/store.json")).unwrap();
            symlink(&elsewhere, fs.join("backotter/machines")).unwrap();
            let e = Store::open(&fs, NOW).unwrap_err();
            assert!(e.ends_with("machines is a symbolic link"), "{e}");
            std::fs::remove_file(fs.join("backotter/machines")).unwrap();

            // A machine folder, its README.txt and repo/ as links.
            let s = Store::open(&fs, NOW).unwrap();
            let id = InstallId::parse("m1").unwrap();
            symlink(&elsewhere, fs.join("backotter/machines/m1")).unwrap();
            assert!(
                s.machine(&id)
                    .unwrap_err()
                    .ends_with("m1 is a symbolic link")
            );
            std::fs::remove_file(fs.join("backotter/machines/m1")).unwrap();
            let m = s.machine(&id).unwrap();
            let target = elsewhere.join("victim");
            std::fs::write(&target, "untouched").unwrap();
            symlink(&target, m.path().join("README.txt")).unwrap();
            symlink(&target, m.path().join("backups.txt.new")).unwrap();
            m.write_readme("text\n").unwrap();
            m.write_backups_txt(&[]).unwrap();
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "untouched");
            assert!(
                !std::fs::symlink_metadata(m.path().join("README.txt"))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            symlink(&elsewhere, m.path().join("repo")).unwrap();
            assert!(m.repo().unwrap_err().ends_with("repo is a symbolic link"));
            std::fs::remove_file(m.path().join("repo")).unwrap();
            std::fs::write(m.path().join("repo"), "").unwrap();
            assert!(m.repo().unwrap_err().ends_with("repo isn't a directory"));

            // A FIFO where store.json goes: refused at once, not waited on.
            let f2 = d.join("fifo");
            std::fs::create_dir_all(f2.join("backotter")).unwrap();
            let st = std::process::Command::new("mkfifo")
                .arg(f2.join("backotter/store.json"))
                .status()
                .unwrap();
            assert!(st.success());
            let e = Store::open(&f2, NOW).unwrap_err();
            assert!(e.ends_with("store.json isn't a plain file"), "{e}");
            assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 2);
            std::fs::remove_dir_all(&d).unwrap();
        }

        #[test]
        #[allow(clippy::too_many_lines, reason = "one folder's runs, step after step")]
        fn runs_logs() {
            use std::os::unix::fs::symlink;
            let d = tmp("logs");
            let var = Logs::open(&d.join("var-log-backotter")).unwrap();
            assert_eq!(
                std::fs::metadata(var.path()).unwrap().permissions().mode() & 0o077,
                0
            );
            assert!(var.new_run("nope").is_err());
            let a = var.new_run("20261216-010203").unwrap();
            let b = var.new_run("20261216-010203").unwrap();
            assert_eq!(
                (a.as_str(), b.as_str()),
                ("20261216-010203", "20261216-010203-2")
            );
            let run = var.run_path(&a);
            std::fs::write(run.join("run.log"), "the log\n").unwrap();
            std::fs::create_dir(run.join("bko-holt-log")).unwrap();
            std::fs::write(run.join("bko-holt-log/dump.log"), "dump\n").unwrap();
            symlink("/etc/shadow", run.join("shadow")).unwrap();
            std::fs::create_dir(d.join("fs")).unwrap();
            let s = Store::open(&d.join("fs"), NOW).unwrap();
            let m = s.machine(&InstallId::parse("m1").unwrap()).unwrap();
            let logs = m.logs().unwrap();
            let (name, n) = logs.copy_run(&run).unwrap();
            assert_eq!((name.as_str(), n), ("20261216-010203", 2));
            let to = logs.run_path(&name);
            assert_eq!(
                std::fs::read_to_string(to.join("run.log")).unwrap(),
                "the log\n"
            );
            assert_eq!(
                std::fs::read_to_string(to.join("bko-holt-log/dump.log")).unwrap(),
                "dump\n"
            );
            assert!(
                !to.join("shadow").exists()
                    && std::fs::symlink_metadata(to.join("shadow")).is_err()
            );
            assert_eq!(
                std::fs::metadata(to.join("run.log")).unwrap().mode() & 0o077,
                0
            );
            // The copy is marked as this tool's run, by new_run.
            assert_eq!(
                std::fs::read_to_string(to.join(RUN_MARK)).unwrap(),
                RUN_MARK_TEXT
            );
            // A device node or FIFO in a run's folder is left out, never
            // opened (a FIFO's open would block).
            let fifo = var.run_path(&b).join("fifo");
            let st = std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap();
            assert!(st.success());
            // The same run again: a name of its own.
            assert_eq!(logs.copy_run(&run).unwrap().0, "20261216-010203-2");
            // A "-2" run keeps its stamp, takes the next free name.
            assert_eq!(
                logs.copy_run(&var.run_path(&b)).unwrap(),
                ("20261216-010203-3".into(), 0)
            );

            assert!(!logs.run_path("20261216-010203-3").join("fifo").exists());

            // Pruning: 3 kept, the run's own (here not the newest: a clock
            // set back) and the 2 newest others, by name; only this tool's
            // (marked) runs, never a link, nor bko-stick-backup's runs (no
            // mark: its layout.json and RESULT are how bko-stick-restore
            // finds the machine).
            for i in 0..6 {
                var.new_run(&format!("2026121{i}-000000")).unwrap();
            }
            std::fs::create_dir(var.path().join("keep-me")).unwrap();
            let target = d.join("target");
            std::fs::create_dir(&target).unwrap();
            std::fs::write(target.join("f"), "").unwrap();
            std::fs::write(target.join(RUN_MARK), "").unwrap();
            symlink(&target, var.path().join("20261201-000000")).unwrap();
            let stick = var.path().join("20261209-000000");
            std::fs::create_dir(&stick).unwrap();
            std::fs::write(stick.join("layout.json"), "{}").unwrap();
            std::fs::write(stick.join("RESULT"), "PASS\n").unwrap();
            // A mark that isn't a plain file doesn't count.
            let fake = var.path().join("20261208-000000");
            std::fs::create_dir_all(fake.join(RUN_MARK)).unwrap();
            let gone = var.prune(3, "20261210-000000").unwrap();
            assert_eq!(
                gone,
                [
                    "20261211-000000",
                    "20261212-000000",
                    "20261213-000000",
                    "20261214-000000",
                    "20261215-000000"
                ]
            );
            let left: Vec<String> = std::fs::read_dir(var.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            assert_eq!(
                left,
                [
                    "20261201-000000",
                    "20261208-000000",
                    "20261209-000000",
                    "20261210-000000",
                    "20261216-010203",
                    "20261216-010203-2",
                    "keep-me"
                ]
            );
            assert!(target.join("f").exists());
            assert!(stick.join("layout.json").exists());
            std::fs::remove_dir_all(&d).unwrap();
        }
    }
}
