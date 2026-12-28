//! Reading stores: what a machine's folder says before any password, and
//! the list of the stores on a computer's file systems that bko-rescue
//! reads (its `app/scan.rs`), a `bko-store-scan` document as
//! `bko-store scan --json` writes it on Linux.
//!
//! What differs between systems (which file systems there are, how one is
//! mounted read-only) is behind `Host`, so nothing here runs a command.
//!
//! Left out, against bko-store: an old Linux stick's `backups/machines/`,
//! and the layouts such a stick saved beside a repository (`layouts` is
//! always empty, `layout_json` null).

use super::files;
use super::snaps::{is_space, not_whole};
use super::{BACKUPS_TXT, FORMAT, MACHINES, README, REPO, STORE, STORE_JSON};
use super::{check_store_json, valid_id};
use crate::json::{self, Obj, Value};
use std::path::{Path, PathBuf};

/// The list's `format` and `schema`.
pub const SCAN_FORMAT: &str = "bko-store-scan";
pub const SCAN_SCHEMA: u64 = 1;
/// Where every scan's mounts go, unless its `Host` says otherwise: this
/// folder itself, or a console's own folder in it (two consoles, two
/// bko-rescues).  In RAM: a BSD has no `/run`, and a rescue stick's root is
/// read-only.
pub const SCAN_ROOT: &str = if cfg!(target_os = "linux") {
    "/run/bko-store"
} else {
    "/var/run/bko-store"
};

/// The most read of one of a store's text files.
const TEXT_MAX: u64 = 1 << 20;

// ---- one machine's folder ----------------------------------------------------

/// Whether C shows as itself on a line: no control character, no white
/// space but the blank, none of the characters that only steer the text
/// around them.
fn printable(c: char) -> bool {
    !(c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(c,
            '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{180e}'
            | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
            | '\u{e000}'..='\u{f8ff}' | '\u{feff}' | '\u{fff0}'..='\u{fffb}'
            | '\u{fffe}' | '\u{ffff}' | '\u{e0000}'..='\u{10ffff}'))
}

/// S on one line, at most N characters (bko-store's `clean`); None when
/// nothing is left of it.
pub(super) fn clean(s: &str, n: usize) -> Option<String> {
    let s: String = s
        .chars()
        .map(|c| if printable(c) { c } else { ' ' })
        .collect();
    let words: Vec<&str> = s.split_whitespace().collect();
    let out: String = words.join(" ").chars().take(n).collect();
    (!out.is_empty()).then_some(out)
}

/// The start of the plain file P as text; None when it can't be read, or is
/// a link.
fn text(p: &Path) -> Option<String> {
    let b = files::read_start(p, TEXT_MAX).ok()??;
    Some(String::from_utf8_lossy(&b).into_owned())
}

/// The time in a backup's NAME (`bkoYYMMDDHHMM`), as RFC 3339; None when
/// it isn't such a name, or no time (a damaged line's 99th month).
fn time_of(name: &str) -> Option<String> {
    let d = name.strip_prefix("bko")?;
    if d.len() != 10 || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let at = |i: usize| &d[i..i + 2];
    // As strptime's %y: 69 to 99 are 19xx.
    let century = if at(0) >= "69" { "19" } else { "20" };
    let t = format!(
        "{century}{}-{}-{}T{}:{}:00Z",
        at(0),
        at(2),
        at(4),
        at(6),
        at(8)
    );
    // Back from its seconds (and 400 years, which repeat the calendar, so
    // that 1969 works too): a day the month hasn't comes back another.
    let secs = crate::tz::parse_utc(&t)? + 146_097 * 86400;
    let back = crate::report::rfc3339(u64::try_from(secs).ok()?);
    (back[4..] == t[4..]).then_some(t)
}

/// Whether C ends a line to Python's `splitlines`, by which bko-store reads
/// backups.txt.
fn ends_line(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// What the machine folder DIR says before any password (bko-store's
/// `machine-info`): README.txt's "Machine:" line, and backups.txt's lines.
/// `checked` and `newest_checked` count only the checked backups that are
/// whole; a checked one with a tag that says it isn't is counted in
/// `checked_partial`, its newest in `newest_checked_partial`.
pub fn machine_info(dir: &Path) -> Value {
    let id = dir.file_name().unwrap_or_default().to_string_lossy();
    let readme = text(&dir.join(README));
    let (mut hostname, mut os) = (None, None);
    let machine = readme
        .as_deref()
        .and_then(|t| t.split('\n').find_map(|l| l.strip_prefix("Machine:")));
    if let Some(m) = machine {
        let (host, name) = m.split_once(", ").unwrap_or((m, ""));
        if host.trim() != "no hostname" {
            hostname = clean(host, 64);
        }
        os = clean(name, 64);
    }
    let mut o = Obj::new();
    if let Some(t) = text(&dir.join(BACKUPS_TXT)) {
        // Each line's time and words.
        let rows: Vec<(String, Vec<&str>)> = t
            .split(ends_line)
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let w: Vec<&str> = l.split(is_space).filter(|w| !w.is_empty()).collect();
                let t = time_of(w.first().filter(|_| w.len() >= 4)?)?;
                Some((t, w))
            })
            .collect();
        let checked = |whole: bool| -> Vec<&str> {
            rows.iter()
                .filter(|(_, w)| w[1] == "checked" && w[4..].iter().all(|t| !not_whole(t)) == whole)
                .map(|(t, _)| t.as_str())
                .collect()
        };
        let (ok, part) = (checked(true), checked(false));
        if let Some((_, w)) = rows.last().filter(|(_, w)| w[2] != "-") {
            hostname = hostname.or_else(|| clean(w[2], 64));
        }
        o.put("backups", rows.len());
        o.put("checked", ok.len());
        o.put("newest", rows.last().map(|(t, _)| t.as_str()));
        o.put("newest_checked", ok.last().copied());
        o.put("checked_partial", part.len());
        o.put("newest_checked_partial", part.last().copied());
    } else {
        for k in [
            "backups",
            "checked",
            "newest",
            "newest_checked",
            "checked_partial",
            "newest_checked_partial",
        ] {
            o.put(k, Value::Null);
        }
    }
    let mut out = Obj::new()
        .set("id", id.as_ref())
        .set("layout", "store")
        .set("repo", dir.join(REPO).to_string_lossy().into_owned())
        .set("hostname", hostname)
        .set("os", os)
        .set("finished", readme.is_some());
    out.0.extend(o.0);
    out.set("layouts", Value::Arr(Vec::new()))
        .set("layout_json", Value::Null)
        .build()
}

/// The machines in the store at the top of the file system mounted at TOP,
/// `machine_info` of each folder that holds a repository; None when there
/// is no store.
///
/// No symbolic link is followed below TOP: on a stick it could lead into the
/// running system, or to another disk.  A machine's folder, its `repo/` or
/// that one's `config` that is a link is no machine, and a link in place of
/// README.txt or backups.txt is no such file.
///
/// # Errors
///
/// The store's folder or its `machines/` is a link or no folder, or can't be
/// listed; or the store is a later `BackOtter`'s.
pub fn machines(top: &Path) -> Result<Option<Vec<Value>>, String> {
    let store = top.join(STORE);
    if !files::is_dir(&store)? {
        return Ok(None);
    }
    let p = store.join(STORE_JSON);
    let Some(b) = files::read(&p, TEXT_MAX).ok().flatten() else {
        return Ok(None);
    };
    let v = json::parse(String::from_utf8_lossy(&b).trim());
    if v.ok().is_none_or(|v| v.get_str("format") != Some(FORMAT)) {
        return Ok(None);
    }
    check_store_json(&b).map_err(|e| format!("{} {e}", p.display()))?;
    let dir = store.join(MACHINES);
    if !files::is_dir(&dir)? {
        return Ok(Some(Vec::new()));
    }
    let cant = |e| format!("can't list {}: {e}", dir.display());
    let mut names = Vec::new();
    for e in std::fs::read_dir(&dir).map_err(cant)? {
        if let Ok(n) = e.map_err(cant)?.file_name().into_string() {
            names.push(n);
        }
    }
    names.sort();
    Ok(Some(
        names
            .iter()
            .filter(|n| valid_id(n))
            .map(|n| dir.join(n))
            .filter(|d| {
                let repo = d.join(REPO);
                let dir = |p| files::is_dir(p) == Ok(true);
                dir(d) && dir(&repo) && files::is_file(&repo.join("config")) == Ok(true)
            })
            .map(|d| machine_info(&d))
            .collect(),
    ))
}

// ---- the scan ----------------------------------------------------------------

/// Where a file system is mounted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub at: PathBuf,
    /// Whether read-only; None when it can't be told.
    pub read_only: Option<bool>,
}

/// The disk a file system is on, as people tell disks apart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Disk {
    /// Its device (`/dev/da0`).
    pub name: String,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub size_bytes: Option<u64>,
    /// How it is attached (`usb`).
    pub tran: Option<String>,
}

/// A file system that may hold a store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileSystem {
    /// Its device (`/dev/da0s4`), absolute.
    pub device: String,
    pub fstype: String,
    pub label: Option<String>,
    pub uuid: Option<String>,
    /// Where it is mounted now.
    pub mounts: Vec<Mount>,
    pub disk: Disk,
}

/// The system the scan runs on.
pub trait Host {
    /// Where this system's scans mount (`SCAN_ROOT`): a folder in RAM.
    fn scan_root(&self) -> PathBuf {
        SCAN_ROOT.into()
    }

    /// The file systems to look in, in the order to list them: only ones
    /// `mount_ro` mounts with nothing written to them.
    ///
    /// # Errors
    ///
    /// They can't be told: the scan then lists nothing.
    fn file_systems(&mut self) -> Result<Vec<FileSystem>, String>;

    /// FS mounted at AT (an empty folder), read-only, with nothing written
    /// to its device: no repair, no journal or log replayed.
    ///
    /// # Errors
    ///
    /// Why not: the scan lists it under `skipped`, with this.
    fn mount_ro(&mut self, fs: &FileSystem, at: &Path) -> Result<(), String>;

    /// The file system mounted at AT unmounted.
    ///
    /// # Errors
    ///
    /// It is still mounted, and why.
    fn unmount(&mut self, at: &Path) -> Result<(), String>;

    /// Every mount there is now, in the order they were made, as the system
    /// itself lists them (whole paths, no link in them).
    ///
    /// # Errors
    ///
    /// They can't be told.
    fn mounts(&mut self) -> Result<Vec<Mount>, String>;
}

/// Whether MNT is another scan's mount: under ROOT, and not directly in
/// BASE.  That scan may unmount it at any time.
fn foreign(mnt: &Path, root: &Path, base: &Path) -> bool {
    mnt.starts_with(root) && mnt.parent() != Some(base)
}

/// P as the system lists it: `/var/run` can be a link.  P itself when it
/// isn't there.
fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// FS mounted read-only at AT, a new folder, and the system asked whether it
/// is: what the scan says of a store (`read_only`) isn't what was asked for.
fn mount_checked(host: &mut dyn Host, fs: &FileSystem, at: &Path) -> Result<(), String> {
    host.mount_ro(fs, at)?;
    let is =
        host.mounts().and_then(
            |all| match all.iter().rfind(|m| m.at == at).map(|m| m.read_only) {
                Some(Some(true)) => Ok(()),
                Some(Some(false)) => Err("it was mounted for writing".into()),
                Some(None) => Err("can't tell whether it was mounted read-only".into()),
                None => Err("its mount isn't there".into()),
            },
        );
    is.map_err(|why| match host.unmount(at) {
        Ok(()) => why,
        Err(e) => format!("{why}, and it is still mounted: {e}"),
    })
}

/// The name of DEVICE's folder in the scan's: `da0s4`, `ufs_BKOBACKUP`.
fn mount_name(device: &str) -> String {
    device
        .strip_prefix("/dev/")
        .unwrap_or(device)
        .trim_matches('/')
        .replace('/', "_")
}

/// The `bko-store-scan` document of HOST's file systems: each that holds a
/// store, with its machines.  One that isn't mounted is mounted read-only
/// in BASE (made 0700; `Host::scan_root` or a folder in it), and stays
/// mounted when it holds a store, until `release`.  MOUNT false: only those that are mounted are looked in.
///
/// # Errors
///
/// HOST can't tell its file systems, or BASE can't be made.
pub fn scan(host: &mut dyn Host, base: &Path, mount: bool) -> Result<Value, String> {
    let (mut stores, mut skipped) = (Vec::new(), Vec::new());
    let mut seen: Vec<String> = Vec::new();
    let all = host.file_systems()?;
    if mount {
        make_private(base)?;
        // (A new look: what a restore kept here is chosen anew.)
        let _ = std::fs::remove_file(base.join(KEPT));
    }
    let (root, base) = (&real(&host.scan_root()), &real(base));
    for fs in &all {
        if seen.contains(&fs.device) {
            continue;
        }
        seen.push(fs.device.clone());
        let mut skip = |why: &str| {
            let why = clean(why, 200).unwrap_or_else(|| "mount failed".into());
            let o = Obj::new()
                .set("device", &fs.device)
                .set("uuid", fs.uuid.clone())
                .set("why", why);
            skipped.push(o.build());
        };
        let there = fs.mounts.iter().find(|m| !foreign(&m.at, root, base));
        let top = match there {
            Some(m) => m.at.clone(),
            None if !mount => continue,
            None => {
                let at = base.join(mount_name(&fs.device));
                if let Err(e) = make_private(&at).and_then(|()| mount_checked(host, fs, &at)) {
                    skip(&e);
                    let _ = std::fs::remove_dir(&at);
                    continue;
                }
                at
            }
        };
        let found = machines(&top).unwrap_or_else(|e| {
            skip(&e);
            None
        });
        let Some(machines) = found else {
            // (Still mounted, if that fails: `release` tries again.)
            if there.is_none() && host.unmount(&top).is_ok() {
                let _ = std::fs::remove_dir(&top);
            }
            continue;
        };
        let clean = |s: &Option<String>, n| s.as_deref().and_then(|s| clean(s, n));
        let disk = Obj::new()
            .set("name", &fs.disk.name)
            .set("model", clean(&fs.disk.model, 48))
            .set("serial", clean(&fs.disk.serial, 64))
            .set("size_bytes", fs.disk.size_bytes)
            .set("tran", fs.disk.tran.clone());
        let store = Obj::new()
            .set("device", &fs.device)
            .set("fstype", &fs.fstype)
            .set("label", clean(&fs.label, 64))
            .set("uuid", fs.uuid.clone())
            .set("top", top.to_string_lossy().into_owned())
            .set("mounted_here", there.is_none())
            .set("read_only", there.map_or(Some(true), |m| m.read_only))
            .set("disk", disk)
            .set("machines", machines);
        stores.push(store.build());
    }
    Ok(Obj::new()
        .set("format", SCAN_FORMAT)
        .set("schema", SCAN_SCHEMA)
        .set("stores", stores)
        .set("skipped", skipped)
        .build())
}

/// The folder P (0700), and those it is in, made where missing.  In RAM:
/// nothing is synced.
fn make_private(p: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)
        .map_err(|e| format!("can't make {}: {e}", p.display()))
}

/// What `release` did with one mount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Released {
    /// Unmounted, its folder removed.
    Released,
    /// Left mounted: it holds the repository chosen.
    Kept,
    /// Still mounted, and why.
    Busy(String),
}

/// In a base folder: a restore reads the repository its last `release` kept
/// there.  The next scan or `release` there takes it away.
pub const KEPT: &str = ".kept";

/// Unmounts what `scan` left mounted in BASE, but the file system KEEP (a
/// path, the chosen repository's) is in: `KEPT` then says that it is in use.
///
/// # Errors
///
/// HOST can't tell what is mounted.
pub fn release(
    host: &mut dyn Host,
    base: &Path,
    keep: Option<&Path>,
) -> Result<Vec<(PathBuf, Released)>, String> {
    let base = &real(base);
    let mut tops: Vec<PathBuf> = host
        .mounts()?
        .into_iter()
        .map(|m| m.at)
        .filter(|m| m.parent() == Some(base))
        .collect();
    tops.sort();
    tops.dedup();
    let mut out = Vec::new();
    for top in tops.into_iter().rev() {
        let did = if keep.is_some_and(|k| k.starts_with(&top)) {
            Released::Kept
        } else {
            match host.unmount(&top) {
                Ok(()) => {
                    let _ = std::fs::remove_dir(&top);
                    Released::Released
                }
                Err(e) => Released::Busy(clean(&e, 200).unwrap_or_else(|| "umount failed".into())),
            }
        };
        out.push((top, did));
    }
    let mark = base.join(KEPT);
    if out.iter().any(|(_, d)| *d == Released::Kept) {
        std::fs::write(&mark, b"").map_err(|e| format!("{}: {e}", mark.display()))?;
    } else {
        let _ = std::fs::remove_file(&mark);
    }
    Ok(out)
}

/// Unmounts what every console's scan left mounted, for a program that needs
/// those file systems for itself: `scan_root`'s own mounts and each folder's
/// in it.  Nothing is unmounted while one of them is a restore's (`KEPT`).
///
/// # Errors
///
/// A restore reads one, HOST can't tell what is mounted, or something is
/// still mounted.
pub fn release_all(host: &mut dyn Host) -> Result<Vec<PathBuf>, String> {
    let root = real(&host.scan_root());
    let there = |host: &mut dyn Host| -> Result<Vec<PathBuf>, String> {
        let mut b: Vec<PathBuf> = host
            .mounts()?
            .into_iter()
            .filter(|m| m.at.starts_with(&root) && m.at != root)
            .filter_map(|m| m.at.parent().map(Path::to_path_buf))
            .collect();
        b.sort();
        b.dedup();
        Ok(b)
    };
    let bases = there(host)?;
    if let Some(b) = bases.iter().find(|b| b.join(KEPT).exists()) {
        let on = b
            .strip_prefix(&root)
            .ok()
            .and_then(Path::to_str)
            .filter(|n| !n.is_empty())
            .map_or(String::new(), |n| format!(" on {n}"));
        return Err(format!(
            "bko-rescue{on} is restoring from this stick's backups, or was: leave it there first (or start the PC again)"
        ));
    }
    let (mut out, mut busy) = (Vec::new(), Vec::new());
    // One console's mount can stand on another's: again, while it helps.
    for _ in 0..=bases.len() {
        busy.clear();
        for b in there(host)? {
            for (top, did) in release(host, &b, None)? {
                match did {
                    Released::Released | Released::Kept => out.push(top),
                    Released::Busy(why) => busy.push(format!("{}: {why}", top.display())),
                }
            }
        }
        if busy.is_empty() {
            return Ok(out);
        }
    }
    Err(format!("still in use: {}", busy.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    const ID: &str = "root-5f3a";

    /// A store at TOP with one machine: its README.txt and backups.txt.
    fn store(top: &Path, readme: Option<&str>, backups: Option<&str>) {
        let d = top.join("backotter/machines").join(ID);
        std::fs::create_dir_all(d.join("repo")).unwrap();
        std::fs::write(d.join("repo/config"), b"x").unwrap();
        std::fs::write(
            top.join("backotter/store.json"),
            r#"{"format":"backotter-store","schema":1}"#,
        )
        .unwrap();
        for (n, t) in [("README.txt", readme), ("backups.txt", backups)] {
            if let Some(t) = t {
                std::fs::write(d.join(n), t).unwrap();
            }
        }
    }

    /// File systems that "mount" by a link's name: AT gets a copy of the
    /// store at the device's folder.
    #[derive(Default)]
    struct Fake {
        fs: Vec<FileSystem>,
        /// Devices whose file system holds a store.
        stores: Vec<String>,
        refuse: Vec<String>,
        mounted: Vec<PathBuf>,
        busy: Vec<PathBuf>,
        /// What the system says of a device's mount, where that isn't
        /// read-only; and of all, that it lists none.
        flags: Vec<(String, Option<bool>)>,
        lists_none: bool,
        root: Option<PathBuf>,
    }

    impl Host for Fake {
        fn scan_root(&self) -> PathBuf {
            self.root.clone().unwrap_or_else(|| SCAN_ROOT.into())
        }
        fn file_systems(&mut self) -> Result<Vec<FileSystem>, String> {
            Ok(self.fs.clone())
        }
        fn mount_ro(&mut self, fs: &FileSystem, at: &Path) -> Result<(), String> {
            assert!(std::fs::read_dir(at).unwrap().next().is_none(), "empty");
            if self.refuse.contains(&fs.device) {
                return Err("not\nclean".into());
            }
            if self.stores.contains(&fs.device) {
                store(at, None, None);
            }
            self.mounted.push(at.to_path_buf());
            Ok(())
        }
        fn unmount(&mut self, at: &Path) -> Result<(), String> {
            if self.busy.iter().any(|b| b == at) {
                return Err("Device busy".into());
            }
            let _ = std::fs::remove_dir_all(at.join("backotter"));
            self.mounted.retain(|m| m != at);
            Ok(())
        }
        fn mounts(&mut self) -> Result<Vec<Mount>, String> {
            let flag = |at: &Path| {
                let name = at.file_name().unwrap().to_str().unwrap();
                let f = self.flags.iter().find(|(d, _)| mount_name(d) == name);
                f.map_or(Some(true), |(_, f)| *f)
            };
            let of = |at: &PathBuf| Mount {
                at: at.clone(),
                read_only: flag(at),
            };
            Ok(self
                .mounted
                .iter()
                .filter(|_| !self.lists_none)
                .map(of)
                .collect())
        }
    }

    fn fs(device: &str, mounts: &[(&Path, Option<bool>)]) -> FileSystem {
        FileSystem {
            device: device.into(),
            fstype: "ufs".into(),
            label: Some("BKOBACKUP".into()),
            mounts: mounts
                .iter()
                .map(|(at, read_only)| Mount {
                    at: at.to_path_buf(),
                    read_only: *read_only,
                })
                .collect(),
            disk: Disk {
                name: "/dev/da0".into(),
                model: Some(" SanDisk\tUltra ".into()),
                serial: Some("4C53".into()),
                size_bytes: Some(64_000_000_000),
                tran: Some("usb".into()),
            },
            ..FileSystem::default()
        }
    }

    #[test]
    fn a_machine_by_its_files() {
        let t = TempDir::new("bkstore-info");
        store(
            t.path(),
            Some("x\nMachine:     beastie, FreeBSD 15.1-RELEASE\nMachine: other, os\n"),
            Some(
                "# a comment\n\
                 bko2612200102  checked  beastie  11111111\n\
                 bko2612210102  checked  beastie  22222222  excluded:/home\n\
                 bko2612220102  checked  beastie  33333333  partial:2\n\
                 bko2612230102  unchecked  beastie  44444444\n\
                 bko2699990102  checked  beastie  55555555\n\
                 bko2602300102  checked  beastie  66666666\n\
                 bko-unknown  checked  beastie  77777777\n\
                 bko2612240102  checked\n\n",
            ),
        );
        let d = t.path().join("backotter/machines").join(ID);
        let v = machine_info(&d);
        assert_eq!(v.get_str("id"), Some(ID));
        assert_eq!(v.get_str("hostname"), Some("beastie"));
        assert_eq!(v.get_str("os"), Some("FreeBSD 15.1-RELEASE"));
        assert_eq!(v.get_bool("finished"), Some(true));
        assert_eq!(v.get_u64("backups"), Some(4));
        assert_eq!(v.get_u64("checked"), Some(2));
        assert_eq!(v.get_u64("checked_partial"), Some(1));
        assert_eq!(v.get_str("newest"), Some("2026-12-23T01:02:00Z"));
        assert_eq!(v.get_str("newest_checked"), Some("2026-12-21T01:02:00Z"));
        assert_eq!(
            v.get_str("newest_checked_partial"),
            Some("2026-12-22T01:02:00Z")
        );
        assert_eq!(v.get_str("repo"), d.join("repo").to_str());
        // No hostname in README.txt: backups.txt's.
        std::fs::write(d.join("README.txt"), "Machine: no hostname, FreeBSD\n").unwrap();
        assert_eq!(machine_info(&d).get_str("hostname"), Some("beastie"));
        // Neither file: a first run that stopped.
        std::fs::remove_file(d.join("README.txt")).unwrap();
        std::fs::remove_file(d.join("backups.txt")).unwrap();
        let v = machine_info(&d);
        assert_eq!(v.get_bool("finished"), Some(false));
        assert!(v.get("backups").unwrap().is_null());
    }

    #[test]
    fn a_store_and_what_is_none() {
        let t = TempDir::new("bkstore-none");
        assert_eq!(machines(t.path()).unwrap(), None);
        store(t.path(), None, None);
        let m = t.path().join("backotter/machines");
        // Not machines: no repository, not an ID, a hidden folder.
        std::fs::create_dir_all(m.join("empty")).unwrap();
        for n in [".x", "a b"] {
            std::fs::create_dir_all(m.join(n).join("repo")).unwrap();
            std::fs::write(m.join(n).join("repo/config"), b"x").unwrap();
        }
        assert_eq!(machines(t.path()).unwrap().unwrap().len(), 1);
        for bad in ["", "{", "null", r#"{"format":"other"}"#] {
            std::fs::write(t.path().join("backotter/store.json"), bad).unwrap();
            assert_eq!(machines(t.path()).unwrap(), None, "{bad:?}");
        }
    }

    #[test]
    fn each_file_system_with_a_store_is_listed() {
        let t = TempDir::new("bkstore-scan");
        let base = real(t.path()).join("run");
        let elsewhere = Path::new(SCAN_ROOT).join("ttyv1/ada4p2");
        let (here, other) = (t.path().join("here"), t.path().join("other"));
        store(&here, None, None);
        std::fs::create_dir(&other).unwrap();
        let mut h = Fake {
            fs: vec![
                fs("/dev/da0s4", &[]),
                fs("/dev/ada0p2", &[]),
                fs("/dev/da0s4", &[]),
                fs("/dev/ada1p2", &[]),
                fs("/dev/ada2p2", &[(&here, Some(false))]),
                fs("/dev/ada3p2", &[(&other, Some(true))]),
                fs("/dev/ada4p2", &[(&elsewhere, Some(true))]),
            ],
            stores: vec!["/dev/da0s4".into(), "/dev/ada4p2".into()],
            refuse: vec!["/dev/ada1p2".into()],
            ..Fake::default()
        };
        let v = scan(&mut h, &base, true).unwrap();
        let s = v.arr_at(&["stores"]);
        let devs: Vec<_> = s.iter().filter_map(|s| s.get_str("device")).collect();
        assert_eq!(devs, ["/dev/da0s4", "/dev/ada2p2", "/dev/ada4p2"]);
        assert_eq!(s[0].get_str("top"), base.join("da0s4").to_str());
        assert_eq!(s[0].get_bool("mounted_here"), Some(true));
        assert_eq!(s[0].get_bool("read_only"), Some(true));
        assert_eq!(s[0].str_at(&["disk", "model"]), Some("SanDisk Ultra"));
        assert_eq!(s[1].get_bool("mounted_here"), Some(false));
        assert_eq!(s[1].get_bool("read_only"), Some(false));
        // Another console's mount isn't this one's to read.
        assert_eq!(s[2].get_str("top"), base.join("ada4p2").to_str());
        let skipped = v.arr_at(&["skipped"]);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].get_str("why"), Some("not clean"));
        // Only those with a store stay mounted, and no other folder is left.
        assert_eq!(h.mounted, [base.join("da0s4"), base.join("ada4p2")]);
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 2);

        h.busy = vec![base.join("ada4p2")];
        let keep = base.join("da0s4/backotter/machines/x/repo");
        let did = release(&mut h, &base, Some(&keep)).unwrap();
        assert_eq!(
            did,
            [
                (base.join("da0s4"), Released::Kept),
                (base.join("ada4p2"), Released::Busy("Device busy".into())),
            ]
        );
        h.busy.clear();
        release(&mut h, &base, None).unwrap();
        assert!(h.mounted.is_empty());
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 0);
    }

    #[test]
    fn the_scans_root_is_the_hosts_to_say() {
        assert!(SCAN_ROOT == "/run/bko-store" || !cfg!(target_os = "linux"));
        assert!(SCAN_ROOT == "/var/run/bko-store" || !cfg!(target_os = "freebsd"));
        // Reached by a link, as `/var/run` can be: the system lists the
        // mounts under its real name.
        let t = TempDir::new("bkstore-root");
        let (var, link) = (real(t.path()).join("var"), t.path().join("link"));
        std::fs::create_dir(&var).unwrap();
        std::os::unix::fs::symlink(&var, &link).unwrap();
        let root = link.join("bko-store");
        let mine = root.join("ttyv0");
        let mut h = Fake {
            fs: vec![fs(
                "/dev/da0s4",
                &[(&var.join("bko-store/ttyv1/da0s4"), Some(true))],
            )],
            stores: vec!["/dev/da0s4".into()],
            root: Some(root.clone()),
            ..Fake::default()
        };
        std::fs::create_dir(&root).unwrap();
        let v = scan(&mut h, &mine, true).unwrap();
        let top = var.join("bko-store/ttyv0/da0s4");
        assert_eq!(v.str_at(&["stores", "0", "top"]), top.to_str());
        assert_eq!(h.mounted, [top.clone()]);
        // Its own mount, found again, isn't another's.
        h.fs = vec![fs("/dev/da0s4", &[(&top, Some(true))])];
        let v = scan(&mut h, &mine, true).unwrap();
        assert_eq!(v.str_at(&["stores", "0", "top"]), top.to_str());
        let did = release(&mut h, &mine, None).unwrap();
        assert_eq!(did, [(top, Released::Released)]);
    }

    #[test]
    fn a_mount_that_isnt_read_only_is_undone() {
        let t = TempDir::new("bkstore-rw");
        let base = real(t.path()).join("run");
        let devs = ["/dev/da0s4", "/dev/da1s4", "/dev/da2s4"];
        let mut h = Fake {
            fs: devs.iter().map(|d| fs(d, &[])).collect(),
            stores: devs.iter().map(ToString::to_string).collect(),
            flags: vec![(devs[0].into(), Some(false)), (devs[1].into(), None)],
            ..Fake::default()
        };
        let why = |v: &Value| -> Vec<String> {
            let s = v.arr_at(&["skipped"]).iter();
            s.map(|s| s.get_str("why").unwrap().to_string()).collect()
        };
        let v = scan(&mut h, &base, true).unwrap();
        assert_eq!(v.arr_at(&["stores"]).len(), 1);
        assert_eq!(v.str_at(&["stores", "0", "device"]), Some(devs[2]));
        assert_eq!(
            why(&v),
            [
                "it was mounted for writing",
                "can't tell whether it was mounted read-only"
            ]
        );
        assert_eq!(h.mounted, [base.join("da2s4")], "the others are undone");
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 1);
        // One that can't be undone says so; one the system doesn't list.
        release(&mut h, &base, None).unwrap();
        h.busy = vec![base.join("da0s4")];
        h.fs.truncate(1);
        let v = scan(&mut h, &base, true).unwrap();
        assert_eq!(
            why(&v),
            ["it was mounted for writing, and it is still mounted: Device busy"]
        );
        h.busy.clear();
        release(&mut h, &base, None).unwrap();
        h.lists_none = true;
        let v = scan(&mut h, &base, true).unwrap();
        assert_eq!(why(&v), ["its mount isn't there"]);
        assert!(v.arr_at(&["stores"]).is_empty());
    }

    #[test]
    fn no_link_is_followed_on_a_stick() {
        use std::os::unix::fs::symlink;
        let t = TempDir::new("bkstore-scan-links");
        let away = t.path().join("away");
        store(&away, Some("Machine: secret, os\n"), Some(""));
        let there = away.join("backotter/machines").join(ID);
        let top = t.path().join("stick");
        store(&top, None, None);
        let m = top.join("backotter/machines");
        // A machine that is a link, one whose repo/ is, one whose config is.
        symlink(&there, m.join("a-link")).unwrap();
        std::fs::create_dir(m.join("repo-link")).unwrap();
        symlink(there.join("repo"), m.join("repo-link/repo")).unwrap();
        std::fs::create_dir_all(m.join("config-link/repo")).unwrap();
        symlink(there.join("repo/config"), m.join("config-link/repo/config")).unwrap();
        // The files the scan reads.
        for n in ["README.txt", "backups.txt"] {
            symlink(there.join(n), m.join(ID).join(n)).unwrap();
        }
        let found = machines(&top).unwrap().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].get_str("id"), Some(ID));
        assert!(found[0].get("hostname").unwrap().is_null());
        assert!(found[0].get("backups").unwrap().is_null());
        assert_eq!(found[0].get_bool("finished"), Some(false));
        // store.json, machines/, the store itself.
        let j = top.join("backotter/store.json");
        std::fs::remove_file(&j).unwrap();
        symlink(away.join("backotter/store.json"), &j).unwrap();
        assert_eq!(machines(&top).unwrap(), None);
        std::fs::remove_file(&j).unwrap();
        std::fs::copy(away.join("backotter/store.json"), &j).unwrap();
        std::fs::remove_dir_all(&m).unwrap();
        symlink(away.join("backotter/machines"), &m).unwrap();
        assert!(machines(&top).unwrap_err().contains("symbolic link"));
        std::fs::remove_dir_all(top.join("backotter")).unwrap();
        symlink(away.join("backotter"), top.join("backotter")).unwrap();
        assert!(machines(&top).unwrap_err().contains("symbolic link"));
    }

    #[test]
    fn a_later_backotters_store_is_skipped_and_says_why() {
        let t = TempDir::new("bkstore-later");
        let top = t.path().join("top");
        store(&top, None, None);
        let j = top.join("backotter/store.json");
        let mut h = Fake {
            fs: vec![fs("/dev/da0s4", &[(&top, Some(true))])],
            ..Fake::default()
        };
        for (text, why) in [
            (
                r#"{"format":"backotter-store","schema":2}"#,
                "a newer BackOtter's",
            ),
            (r#"{"format":"backotter-store"}"#, "no schema"),
        ] {
            std::fs::write(&j, text).unwrap();
            let v = scan(&mut h, &t.path().join("run"), true).unwrap();
            assert!(v.arr_at(&["stores"]).is_empty());
            let said = v.str_at(&["skipped", "0", "why"]).unwrap();
            assert!(said.contains(why), "{said}");
        }
    }

    #[test]
    fn without_mounting_only_what_is_mounted() {
        let t = TempDir::new("bkstore-nomount");
        let (here, base) = (t.path().join("here"), t.path().join("run"));
        store(&here, None, None);
        let mut h = Fake {
            fs: vec![fs("/dev/da0s4", &[]), fs("/dev/da1s4", &[(&here, None)])],
            stores: vec!["/dev/da0s4".into()],
            ..Fake::default()
        };
        let v = scan(&mut h, &base, false).unwrap();
        assert_eq!(v.arr_at(&["stores"]).len(), 1);
        assert!(v.at(&["stores", "0", "read_only"]).unwrap().is_null());
        assert!(!base.exists());
    }

    #[test]
    fn words_on_one_line() {
        assert_eq!(clean(" a\u{202e}b\n\tc ", 80).as_deref(), Some("a b c"));
        assert_eq!(clean("\u{7}\n", 80), None);
        assert_eq!(clean("abcdef", 3).as_deref(), Some("abc"));
        assert_eq!(mount_name("/dev/ufs/BKOBACKUP"), "ufs_BKOBACKUP");
    }
}
