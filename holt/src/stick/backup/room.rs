//! The room a backup needs, and what may be left out to make it fit
//! (stick-promises.md, W12 and W13).

use super::super::slice4::Free;
use crate::backupstore::{Excluded, snaps};
use crate::sys::Sys;
use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

/// The least room to ask for, however much of the backup is there already.
const SPARE: u64 = 64 * MIB;

/// What a backup may add to the stick.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Adds {
    /// What the files it saves take on the PC's disks.
    pub used: u64,
    /// Of that, what the newest backup left out by choice: all of it is new.
    pub fresh: u64,
    /// What the files that both save took at the newest backup; none on a
    /// first run.
    pub last: Option<u64>,
    /// What a run that was cut off left on the stick, and this one uses.
    pub stored: u64,
}

impl Adds {
    fn grown(self) -> u64 {
        match self.last {
            None => self.used.saturating_add(self.used / 10),
            Some(l) => (self.used.saturating_sub(self.fresh))
                .saturating_sub(l)
                .saturating_add(self.fresh)
                .saturating_add(self.used / 20),
        }
    }

    /// The most it should write.
    pub(super) fn bytes(self) -> u64 {
        self.grown().saturating_sub(self.stored)
    }

    /// The room it needs: Linux's estimate, less what is there already.  A
    /// run that had room enough and was cut off has it again the next time.
    /// Compression and what the backups share aren't counted.
    pub(super) fn need(self) -> u64 {
        let all = self.grown().saturating_add(4 * GIB);
        all.saturating_sub(self.stored).max(SPARE)
    }
}

/// Whether leaving out OUT saves less than leaving out WAS did: then what
/// was stored with WAS may be of no use.
pub(super) fn leaves_more(out: &[Excluded], was: &[String]) -> bool {
    out.iter().any(|e| !was.iter().any(|w| within(e.path(), w)))
}

/// OUT and MORE, without a folder that is inside another.
pub(super) fn joined(out: &[Excluded], more: &[Excluded]) -> Vec<Excluded> {
    let mut l: Vec<Excluded> = Vec::new();
    for e in out.iter().chain(more) {
        if !l.iter().any(|o| within(e.path(), o.path())) {
            l.retain(|o| !within(o.path(), e.path()));
            l.push(e.clone());
        }
    }
    l
}

/// The packs that no backup in the repository REPO uses, with their sizes:
/// those written after its newest snapshot, by a run that was cut off.
pub(super) fn cut_off(repo: &Path) -> Vec<(PathBuf, u64)> {
    let in_dir = |d: PathBuf| std::fs::read_dir(d).into_iter().flatten().flatten();
    let at = |m: &std::fs::Metadata| (m.mtime(), m.mtime_nsec());
    let snaps = in_dir(repo.join("snapshots")).filter_map(|e| e.metadata().ok());
    let newest = snaps.map(|m| at(&m)).max();
    let packs = in_dir(repo.join("data")).flat_map(|d| in_dir(d.path()));
    let mut out: Vec<(PathBuf, u64)> = packs
        .filter(|e| snaps::is_id(&e.file_name().to_string_lossy()))
        .filter_map(|e| Some((e.path(), e.metadata().ok()?)))
        .filter(|(_, m)| m.is_file() && newest.is_none_or(|n| at(m) > n))
        .map(|(p, m)| (p, m.len()))
        .collect();
    out.sort();
    out
}

/// Whether the pack P is all there: its name is its content's SHA-256.
pub(super) fn whole(p: &Path) -> bool {
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    crate::bytes::sha256_file(p).is_ok_and(|h| h == name)
}

/// Whether the file P has places where nothing was ever written: rustic-bko
/// gives a pack its length first, so that one it couldn't finish, as the
/// stick was full, has.
pub(super) fn unfinished(p: &Path) -> bool {
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.blocks().saturating_mul(512) < m.len())
}

/// The files the store may need for BYTES: rustic-bko's packs are larger
/// than 4 MiB on average, and it has some hundreds of folders and small files.
fn files_for(bytes: u64) -> u64 {
    1000 + bytes / (4 * MIB)
}

/// Why ADDS may not fit in FREE; None when it should.
pub(super) fn short(free: Free, adds: Adds) -> Option<String> {
    let n = adds.need();
    if free.bytes < n {
        return Some(format!(
            "the backup may need {}, and the stick has room for {}",
            super::size(n),
            super::size(free.bytes)
        ));
    }
    let files = files_for(adds.bytes());
    (free.inodes < files).then(|| {
        format!(
            "the backup may need {files} files on the stick, and its file system has room for {} more",
            free.inodes
        )
    })
}

/// A folder whose contents may be left out, and the bytes they take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Folder {
    /// Its real path in the PC's system.
    pub path: String,
    pub bytes: u64,
}

/// What the system needs to start or to know itself: never left out, nor a
/// folder that holds one of them.
const VITAL: &[&str] = &[
    "/bin",
    "/boot",
    "/conf",
    "/dev",
    "/etc",
    "/lib",
    "/libexec",
    "/rescue",
    "/sbin",
    "/usr",
    "/usr/bin",
    "/usr/lib",
    "/usr/lib32",
    "/usr/libdata",
    "/usr/libexec",
    "/usr/local",
    "/usr/sbin",
    "/usr/share",
    "/var",
    "/var/at",
    "/var/cron",
    "/var/db",
    "/proc",
];
/// The only folders right under /usr that may be: no program needs them.
const USR: &[&str] = &[
    "/usr/home",
    "/usr/ports",
    "/usr/src",
    "/usr/obj",
    "/usr/doc",
];

/// Whether the folder at the real path P may be left out.  MOUNT: a file
/// system of its own is mounted there.
pub(super) fn may_leave(p: &str, mount: bool) -> bool {
    if p == "/" || p.contains(',') || p.chars().any(char::is_control) {
        return false; // (A tag can't hold a comma.)
    }
    // (A UFS's snapshots are never saved.)
    if p.ends_with("/.snap") || VITAL.iter().any(|v| within(v, p)) {
        return false;
    }
    if USR.iter().any(|d| within(p, d)) {
        return true;
    }
    // A file system of its own below these (a database's /var/db/mysql) may
    // be left out, but never the package database.
    if within(p, "/var/db") {
        return mount && !within(p, "/var/db/pkg");
    }
    !VITAL.iter().any(|v| !matches!(*v, "/var") && within(p, v))
}

/// Whether the path P is D, or below it.
pub(super) fn within(p: &str, d: &str) -> bool {
    p == d || p.strip_prefix(d).is_some_and(|r| r.starts_with('/'))
}

/// The folders that may be left out of the tree SYS (`Sys::with_tree`), the
/// smallest first: what is mounted (MOUNTS), what is at the top, in /var and
/// in /home, by their real paths there.
pub(super) fn folders(sys: &Sys, mounts: &[String]) -> Vec<Folder> {
    let mut all: BTreeSet<String> = mounts.iter().map(|m| sys.real_in_tree(m)).collect();
    let own = all.clone();
    all.insert(sys.real_in_tree("/home"));
    for top in ["/", "/var", "/home", "/usr"] {
        let top = sys.real_in_tree(top);
        let Ok(d) = std::fs::read_dir(sys.p(&top)) else {
            continue;
        };
        for e in d.flatten() {
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                all.insert(format!("{}/{name}", top.trim_end_matches('/')));
            }
        }
    }
    let mut out: Vec<Folder> = all
        .into_iter()
        .filter(|p| may_leave(p, own.contains(p)))
        .filter_map(|path| {
            let at = sys.p(&path);
            at.is_dir().then(|| Folder {
                bytes: holds(&at),
                path,
            })
        })
        .collect();
    out.sort_by(|a, b| (a.bytes, &a.path).cmp(&(b.bytes, &b.path)));
    out
}

/// What the files in the folder P take on the disk, a file with several names
/// once: what is mounted below it too, as leaving P out leaves that out.
pub(super) fn holds(p: &Path) -> u64 {
    let mut seen = BTreeSet::new();
    let mut left = vec![p.to_path_buf()];
    let mut n = 0u64;
    while let Some(d) = left.pop() {
        let Ok(list) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in list.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.nlink() > 1 && !m.is_dir() && !seen.insert((m.dev(), m.ino())) {
                continue;
            }
            n = n.saturating_add(m.blocks().saturating_mul(512));
            if m.is_dir() {
                left.push(e.path());
            }
        }
    }
    n
}

/// The bytes rustic-bko reads of the tree AT, for how far it is: every name of
/// a file counts, as it reads each.  Nothing in the folders SKIP.  None when
/// STOP says so.
pub(super) fn reads(at: &Path, skip: &[PathBuf], stop: &AtomicBool) -> Option<u64> {
    let mut left = vec![at.to_path_buf()];
    let mut n = 0u64;
    while let Some(d) = left.pop() {
        if skip.contains(&d) {
            continue;
        }
        let Ok(list) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in list.flatten() {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                left.push(e.path());
            } else if m.is_file() {
                n = n.saturating_add(m.len());
            }
        }
    }
    Some(n)
}

/// The folders at AT that `pattern` leaves the contents of PATH out by.
pub(super) fn skipped(at: &str, path: &str, home: &str) -> Vec<PathBuf> {
    let p = PathBuf::from(format!("{at}{path}"));
    if path != home {
        return vec![p];
    }
    let users = std::fs::read_dir(&p).into_iter().flatten().flatten();
    users.map(|e| e.path()).collect()
}

/// rustic-bko's pattern for the contents of the folder PATH in the tree at
/// AT.  For HOME, /home's real path, each user's folder stays too, so that
/// their logins still work after a restore.
pub(super) fn pattern(at: &str, path: &str, home: &str) -> String {
    let deep = if path == home { "/*/*" } else { "/*" };
    format!("!{}{deep}", literal(&format!("{at}{path}")))
}

/// P with what a pattern takes for more than itself escaped.
pub(super) fn literal(p: &str) -> String {
    let mut out = String::new();
    for c in p.chars() {
        if "[]*?{}\\!".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
