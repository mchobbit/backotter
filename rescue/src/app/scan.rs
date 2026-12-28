//! The backups on this computer's disks (rescue-screens.md, "Type a
//! location"; docs/design/backup-store.md): before Type a location is
//! drawn, `bko-store scan --json` (the stick's helper, beside
//! bko-stick-backup) mounts every filesystem it can read-only, with no
//! journal or log replayed, the stick's own partition 4 included, and lists
//! each `backotter/` store's machines, from what they say without a
//! password: README.txt's "Machine:" line and backups.txt's lines.  A
//! filesystem that holds a store stays mounted (read-only) until the disks
//! are planned (`bko-store release`, App::release_stores): then only the
//! chosen repository's stays, for the restore; the others are unmounted at
//! once.
//!
//! Type a location lists one row per store (a disk's filesystem), the
//! first chosen: "WD Elements 25A3, 4.00 TB: backups of lovelace and
//! babbage".  The password comes next; it is tried on each machine's
//! repository there (each has its own), and Which machine? lists those it
//! opens, unless it opens one only (App::open_store).
//!
//! An old stick's folder that bko-stick-backup hasn't moved yet
//! (`backups/machines/ID`, backup-store.md's open question 2) is read
//! read-only, as bko-stick-restore reads it, until the image round after
//! next: its snapshots are of `/mnt/bko-src` (load's `--snapshot
//! ID:/mnt/bko-src`) and carry no layout of their own, so the layout is
//! the folder's `layouts/STAMP.json` saved no later than the snapshot,
//! else its `layout.json` (App::old_layout); which were checked, README.txt's
//! "Checked snapshot:" says (holt-json.md's open question 46: every
//! snapshot newer than it is unchecked; with no README.txt every one; with
//! no usable ID the newest).  Nothing there is moved, tagged or written.
//!
//! No program (an image from before it): nothing is listed, and typing is
//! all there is, as before.  A scan that fails lists nothing too, but Type
//! a location says so and why, and < Look again > scans once more; the
//! same with nothing found, when the scan names filesystems it couldn't
//! look in (its `skipped`).
//!
//! The FreeBSD stick has no `bko-store`: there `bko-holt store scan` and
//! `store release` do the same with the same document, for the stick's own
//! partition 4 alone (freebsd-stick-backup.md, step 6).  FreeBSD can't mount
//! that for a backup while a scan's mount is there, so it is given back
//! sooner: before a shell, and at the session's end (App::release_at_end).
//!
//! A typed address may name a machine's folder in a store
//! (`.../backotter/machines/ID`, as README.txt and the store's own
//! README.txt name it, backup-store.md's open question 3): its `repo/` is
//! the repository.

use std::path::{Path, PathBuf};

use crate::json::Value;
use crate::text::{cap, Clean};

use super::repo::{Snap, UNCHECKED_TAG};
use super::strings as s;
use super::sys::Cmd;

/// The helper, on PATH (the stick's /usr/local/bin).
pub const PROGRAM: &str = "bko-store";
pub const FORMAT: &str = "bko-store-scan";
pub const SCHEMA: u64 = 1;
/// Mounting every filesystem read-only: a minute is plenty, even for a
/// btrfs or XFS that takes its time.
pub const SCAN_MS: u64 = 120_000;

/// A layout an old stick's folder saved with a run (`layouts/STAMP.json`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldLayout {
    /// `YYYYMMDD-HHMMSS`, UTC: when the run saved it.
    pub stamp: String,
    pub path: String,
}

/// One machine found in a store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Its folder's name, the install ID.
    pub id: String,
    pub hostname: Option<String>,
    pub os: Option<String>,
    /// The repository, a local path under the read-only mount.
    pub repo: String,
    pub backups: Option<u64>,
    pub checked: Option<u64>,
    /// The newest backup's time (backups.txt's, to the minute, UTC).
    pub newest: Option<String>,
    /// An old stick's folder (bko-stick-backup's before the one layout).
    pub old: bool,
    /// Its README.txt is there (a backup was read back and checked once).
    pub finished: bool,
    /// An old folder's README.txt's "Checked snapshot:" ID.
    pub checked_snapshot: Option<String>,
    /// The layouts an old stick's runs saved (in its old folder, or one
    /// bko-stick-backup moved to the one layout), oldest first.
    pub layouts: Vec<OldLayout>,
    /// Its `layout.json` (the newest old-layout run's), the same way.
    pub layout: Option<String>,
}

impl Found {
    /// What it is called on screen: its hostname, else its folder.
    pub fn name(&self) -> Clean {
        match &self.hostname {
            Some(h) => Clean::line(h, cap::HOSTNAME),
            None => Clean::line(&self.id, cap::HOSTNAME),
        }
    }

    /// An old folder's layout for a snapshot taken at STAMP
    /// (`YYYYMMDD-HHMMSS`, UTC): the newest saved no later than it, else
    /// its `layout.json` (bko-stick-restore's choice).
    pub fn old_layout_for(&self, stamp: &str) -> Option<&str> {
        self.layouts.iter().rfind(|l| l.stamp.as_str() <= stamp).map(|l| l.path.as_str()).or(self.layout.as_deref())
    }
}

/// One store: a filesystem holding backups, and the disk it is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    pub device: String,
    /// Where it is mounted (read-only).
    pub top: String,
    /// Its disk as people tell disks apart: "WD Elements 25A3, 4.00 TB".
    pub disk: String,
    /// The file system's label and type, and its disk's serial, as lsblk
    /// gives them: what a machine's drive (drive.rs) is looked for by when
    /// its UUID can't be.
    pub label: Option<String>,
    pub fstype: Option<String>,
    pub serial: Option<String>,
    /// The file system's UUID, as lsblk gives it: what a machine's drive
    /// is found by (drive.rs).  None from a bko-store before 2026-12-22.
    pub uuid: Option<String>,
    /// Its mount is read-only: the scan's own (`mounted_here`), or another
    /// that mountinfo says is.  A mount someone made read-write (from the
    /// shell) isn't, and the drive's screens don't say it is unchanged.
    pub read_only: bool,
    pub machines: Vec<Found>,
}

/// A file system the scan couldn't read read-only (its `skipped`): its
/// mount failed (a type or option the kernel refuses, an XFS copy whose
/// UUID is mounted already), or it is a btrfs copy of another device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub device: String,
    pub uuid: Option<String>,
    pub why: Option<String>,
}

impl Store {
    /// Its row on the list, in the list's 64 columns: "WD Elements
    /// 25A3, 4.00 TB: backups of lovelace and babbage".
    pub fn row(&self) -> String {
        let names: Vec<String> = self.machines.iter().map(|m| m.name().as_str().to_string()).collect();
        format!("{}: {}", Clean::line(&self.disk, 40).as_str(), s::found_of(&names))
    }
}

/// A path as the scan gives one: absolute, no control characters.
fn path_ok(p: &str) -> bool {
    p.starts_with('/') && !p.chars().any(char::is_control)
}

/// The variable the Linux and BSD consoles set for each bko-rescue they start:
/// its own folder for the scan's mounts, `/run/bko-store/<tty>` (rescue-tui.md,
/// "What RT13 built").  tty1 and the serial console each run a bko-rescue;
/// with one folder between them, one's scan or release would unmount what
/// the other reads or kept.
pub const BASE_VAR: &str = "BKO_STORE_BASE";

/// The program that looks for the backups here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Looker {
    /// The Linux stick's bko-store: every disk of this computer.
    Store(PathBuf),
    /// The FreeBSD stick's bko-holt: the stick alone.
    Holt(PathBuf),
}

impl Looker {
    /// Where every scan's folder is (bko-store's SCAN_ROOT, bko-holt's
    /// `backupstore::scan::SCAN_ROOT`).
    fn root(&self) -> &'static str {
        match self {
            Looker::Store(_) => "/run/bko-store/",
            Looker::Holt(_) => "/var/run/bko-store/",
        }
    }

    /// Whether it looks on the stick only.
    pub fn stick_only(&self) -> bool {
        matches!(self, Looker::Holt(_))
    }

    /// The program and its arguments so far: WHAT.
    fn start(&self, what: &str) -> (&Path, Vec<std::ffi::OsString>) {
        match self {
            Looker::Store(p) => (p, vec![what.into()]),
            Looker::Holt(p) => (p, vec!["store".into(), what.into()]),
        }
    }
}

/// `--base DIR` for BASE, when it is a folder of its own in ROOT, the
/// program's (one name, no control characters, not `.` or `..`); else
/// nothing, and the program's default, ROOT itself.
fn base_args(root: &str, base: Option<&str>) -> Vec<std::ffi::OsString> {
    match base.and_then(|b| b.strip_prefix(root)) {
        Some(n) if !n.is_empty() && n != "." && n != ".." && !n.contains('/') && !n.chars().any(char::is_control) => {
            vec!["--base".into(), format!("{root}{n}").into()]
        }
        _ => Vec::new(),
    }
}

fn base_env() -> Option<String> {
    std::env::var(BASE_VAR).ok()
}

/// `bko-store scan --json [--base DIR]`.
pub fn cmd(by: &Looker) -> Cmd {
    let (prog, mut args) = by.start("scan");
    args.push("--json".into());
    args.extend(base_args(by.root(), base_env().as_deref()));
    let mut c = Cmd::new(prog, args);
    c.stdout_max = super::DOC_MAX;
    c.timeout_ms = SCAN_MS;
    c
}

/// `bko-store release [--base DIR] [--keep PATH]`: the scan's mounts
/// unmounted, but the one PATH (the chosen repository, a local path) is in.
pub fn release_cmd(by: &Looker, keep: Option<&str>) -> Cmd {
    let (prog, mut args) = by.start("release");
    args.extend(base_args(by.root(), base_env().as_deref()));
    if let Some(k) = keep {
        args.push("--keep".into());
        args.push(k.into());
    }
    let mut c = Cmd::new(prog, args);
    c.timeout_ms = 60_000;
    c
}

/// The stores of a `bko-store-scan` document, in its order, each with its
/// machines (a store with none is left out).  Anything it can't read is an
/// error: the caller lists nothing, and says why.
pub fn read(v: &Value) -> Result<Vec<Store>, String> {
    if v.get_str("format") != Some(FORMAT) {
        return Err(format!("not a {FORMAT} document"));
    }
    if v.get_u64("schema") != Some(SCHEMA) {
        return Err(format!("not of schema {SCHEMA}"));
    }
    let mut out = Vec::new();
    for st in v.arr_at(&["stores"]) {
        let device = st.get_str("device").ok_or("a store names no device")?.to_string();
        let top = st.get_str("top").filter(|t| path_ok(t)).unwrap_or("").to_string();
        let model = st.at(&["disk", "model"]).and_then(Value::as_str).unwrap_or("");
        let size = st.at(&["disk", "size_bytes"]).and_then(Value::as_u64);
        let disk = match (model.trim(), size) {
            ("", Some(n)) => format!("{} disk", super::plan::gb(n)),
            ("", None) => device.clone(),
            (m, Some(n)) => format!("{m}, {}", super::plan::gb(n)),
            (m, None) => m.to_string(),
        };
        let mut machines = Vec::new();
        for m in st.arr_at(&["machines"]) {
            let id = m.get_str("id").ok_or("a machine names no folder")?.to_string();
            let repo = m.get_str("repo").ok_or("a machine names no repository")?.to_string();
            if !path_ok(&repo) {
                return Err("a machine's repository isn't a path".into());
            }
            let text = |k: &str| m.get_str(k).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string);
            let old = m.get_str("layout") == Some("old-stick");
            let mut layouts: Vec<OldLayout> = m
                .arr_at(&["layouts"])
                .iter()
                .filter_map(|l| {
                    let stamp = l.get_str("stamp")?;
                    let path = l.get_str("path")?;
                    let b = stamp.as_bytes();
                    let shaped = b.len() == 15 && b.iter().enumerate().all(|(i, c)| if i == 8 { *c == b'-' } else { c.is_ascii_digit() });
                    (shaped && path_ok(path)).then(|| OldLayout { stamp: stamp.to_string(), path: path.to_string() })
                })
                .collect();
            layouts.sort_by(|a, b| a.stamp.cmp(&b.stamp));
            let checked_snapshot = text("checked_snapshot").filter(|c| c.len() == 64 && c.bytes().all(|b| b.is_ascii_hexdigit()));
            machines.push(Found {
                id,
                hostname: text("hostname"),
                os: text("os"),
                repo,
                backups: m.get_u64("backups"),
                checked: m.get_u64("checked"),
                newest: text("newest"),
                old,
                finished: m.get_bool("finished") == Some(true),
                checked_snapshot,
                layouts,
                layout: text("layout_json").filter(|p| path_ok(p)),
            });
        }
        if !machines.is_empty() {
            let hint = |x: Option<&Value>| x.and_then(Value::as_str).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string);
            let (label, fstype, serial, uuid) = (hint(st.get("label")), hint(st.get("fstype")), hint(st.at(&["disk", "serial"])), uuid_of(st));
            // An older bko-store says nothing of it: its own mounts were
            // read-only, another's can't be told.
            let read_only = match st.get("read_only") {
                Some(v) => v.as_bool() == Some(true),
                None => st.get_bool("mounted_here") == Some(true),
            };
            out.push(Store { device, top, disk, label, fstype, serial, uuid, read_only, machines });
        }
    }
    Ok(out)
}

/// A store's or skipped file system's `uuid`, when it is one (letters,
/// digits and `-`, as a drive's: stick.rs's `Drive::read`).
fn uuid_of(v: &Value) -> Option<String> {
    let u = v.get_str("uuid")?.trim();
    (!u.is_empty() && u.len() <= super::stick::DRIVE_UUID_MAX && u.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).then(|| u.to_string())
}

/// The file systems a `bko-store-scan` document says it skipped, in its
/// order (each with a device); none when it isn't one.
pub fn skipped(v: &Value) -> Vec<Skipped> {
    if v.get_str("format") != Some(FORMAT) || v.get_u64("schema") != Some(SCHEMA) {
        return Vec::new();
    }
    v.arr_at(&["skipped"])
        .iter()
        .filter_map(|k| {
            let device = k.get_str("device").filter(|d| path_ok(d))?.to_string();
            let why = k.get_str("why").map(str::trim).filter(|w| !w.is_empty()).map(str::to_string);
            Some(Skipped { device, uuid: uuid_of(k), why })
        })
        .collect()
}

/// An old stick's folder's snapshots (newest first) its README.txt
/// doesn't name as checked, marked `bko-unchecked` here, in memory only
/// (holt-json.md's open question 46, as `bko-store q46` picks them before
/// a move): every one newer than its "Checked snapshot:"; with no
/// README.txt, every one; with no usable ID (none, or one the repository
/// hasn't), the newest only.
pub fn old_unchecked(f: &Found, snaps: &mut [Snap]) {
    let checked = f.checked_snapshot.as_deref().and_then(|c| snaps.iter().filter(|x| x.id == c || x.original.as_deref() == Some(c)).map(|x| x.time).max());
    let n = snaps.len();
    let marked: Vec<usize> = match (f.finished, checked) {
        (false, _) => (0..n).collect(),
        (true, Some(t)) => (0..n).filter(|&i| snaps[i].time > t).collect(),
        (true, None) => (0..n.min(1)).collect(),
    };
    for i in marked {
        if !snaps[i].unchecked() {
            snaps[i].tags.push(UNCHECKED_TAG.to_string());
        }
    }
}

/// A typed address that names a machine's folder in a store
/// (`.../backotter/machines/ID`, a slash after it or not): its `repo/`.
/// Any other address as it is.
pub fn machine_repo(url: &str) -> String {
    let t = url.trim_end_matches('/');
    let mut parts = t.rsplitn(3, '/');
    let (id, machines, rest) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let id_ok = !id.is_empty() && id.len() <= 64 && !id.starts_with('.') && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    // `backotter` as the whole last folder of REST, not `xbackotter`.
    let store_ok = rest.rsplit('/').next() == Some("backotter");
    if machines == "machines" && store_ok && id_ok {
        return format!("{t}/repo");
    }
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(machines: &str) -> Value {
        crate::json::parse(&format!(
            r#"{{"format":"bko-store-scan","schema":1,"stores":[{{"device":"/dev/sdb4","fstype":"btrfs","top":"/run/bko-store/sdb4","mounted_here":true,
            "disk":{{"name":"/dev/sdb","model":"WD Elements 25A3","serial":"X","size_bytes":4000787030016,"tran":"usb"}},"machines":[{machines}]}}],"skipped":[]}}"#
        ))
        .unwrap()
    }

    const LOVELACE: &str = r#"{"id":"0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90","layout":"store","repo":"/run/bko-store/sdb4/backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/repo","hostname":"lovelace","os":"Debian GNU/Linux 13 (trixie)","finished":true,"backups":3,"checked":2,"newest":"2026-12-07T16:38:00Z","newest_checked":"2026-12-06T10:00:00Z"}"#;

    #[test]
    fn a_scan_lists_each_store_with_its_machines() {
        let old = r#"{"id":"root-x","layout":"old-stick","repo":"/run/bko-store/sdb4/backups/machines/root-x/repo","hostname":null,"os":null,"finished":true,"backups":2,"checked":null,"newest":null,
            "checked_snapshot":"3be04d2a5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f","layout_json":"/run/bko-store/sdb4/backups/machines/root-x/layout.json",
            "layouts":[{"stamp":"20261122-010000","path":"/l/b.json"},{"stamp":"20261121-010000","path":"/l/a.json"},{"stamp":"2026112","path":"/l/bad.json"},{"stamp":"20261123-010000","path":"rel.json"}]}"#;
        let st = read(&doc(&format!("{LOVELACE},{old}"))).unwrap();
        assert_eq!(st.len(), 1);
        assert_eq!(st[0].disk, "WD Elements 25A3, 4.00 TB");
        assert_eq!(st[0].top, "/run/bko-store/sdb4");
        let f = &st[0].machines;
        assert_eq!(f[0].hostname.as_deref(), Some("lovelace"));
        assert!(!f[0].old && f[1].old && f[1].finished);
        assert_eq!(f[1].name().as_str(), "root-x");
        assert_eq!(st[0].row(), "WD Elements 25A3, 4.00 TB: backups of lovelace and root-x");
        // An old folder's layouts: oldest first, malformed ones left out.
        assert_eq!(f[1].layouts.iter().map(|l| l.path.as_str()).collect::<Vec<_>>(), ["/l/a.json", "/l/b.json"]);
        assert_eq!(f[1].old_layout_for("20261121-120000"), Some("/l/a.json"));
        assert_eq!(f[1].old_layout_for("20261122-010000"), Some("/l/b.json"), "saved no later than the snapshot");
        assert_eq!(f[1].old_layout_for("20261120-000000"), Some("/run/bko-store/sdb4/backups/machines/root-x/layout.json"));
        assert_eq!(f[1].checked_snapshot.as_deref().map(|c| &c[..8]), Some("3be04d2a"));
        assert_eq!(f[0].old_layout_for("20261120-000000"), None);
    }

    #[test]
    fn a_stores_uuid_and_whether_its_mount_is_read_only() {
        let st = read(&doc(LOVELACE)).unwrap();
        assert_eq!((st[0].uuid.clone(), st[0].read_only), (None, true), "an older scan: its own mount");
        let with = |extra: &str, skipped: &str| {
            crate::json::parse(&format!(
                r#"{{"format":"bko-store-scan","schema":1,"stores":[{{"device":"/dev/sdb4","top":"/media/x","mounted_here":false{extra},
                "disk":{{"name":"/dev/sdb"}},"machines":[{LOVELACE}]}}],"skipped":[{skipped}]}}"#
            ))
            .unwrap()
        };
        let st = read(&with(r#","uuid":"1B2C-3D4E","read_only":null"#, "")).unwrap();
        assert_eq!((st[0].uuid.as_deref(), st[0].read_only), (Some("1B2C-3D4E"), false), "can't be told: not read-only");
        assert!(read(&with(r#","read_only":true"#, "")).unwrap()[0].read_only);
        assert!(!read(&with("", "")).unwrap()[0].read_only, "another's mount, an older scan");
        assert_eq!(read(&with(r#","uuid":"../x""#, "")).unwrap()[0].uuid, None);
        let k = skipped(&with("", r#"{"device":"/dev/sdc1","uuid":"1B2C-3D4E","why":"a copy"},{"device":"/dev/sdd1","why":" "},{"uuid":"x"},{"device":"rel"}"#));
        assert_eq!(
            k,
            vec![
                Skipped { device: "/dev/sdc1".into(), uuid: Some("1B2C-3D4E".into()), why: Some("a copy".into()) },
                Skipped { device: "/dev/sdd1".into(), uuid: None, why: None }
            ]
        );
        assert!(skipped(&crate::json::parse(r#"{"format":"other","skipped":[{"device":"/dev/sdc1"}]}"#).unwrap()).is_empty());
    }

    #[test]
    fn a_store_row_names_its_machines() {
        let one = read(&doc(LOVELACE)).unwrap();
        assert_eq!(one[0].row(), "WD Elements 25A3, 4.00 TB: backups of lovelace");
        let names = ["a", "b", "c", "d", "e"].map(str::to_string);
        assert_eq!(s::found_of(&names[..3]), "backups of a, b and c");
        assert_eq!(s::found_of(&names), "backups of a, b, c and 2 more");
    }

    #[test]
    fn anything_unreadable_lists_nothing() {
        assert!(read(&crate::json::parse(r#"{"format":"other","schema":1}"#).unwrap()).is_err());
        assert!(read(&crate::json::parse(r#"{"format":"bko-store-scan","schema":2,"stores":[]}"#).unwrap()).is_err());
        assert!(read(&doc(r#"{"id":"x","repo":"relative/repo"}"#)).is_err());
        assert!(read(&doc(r#"{"id":"x"}"#)).is_err());
        assert_eq!(read(&doc("")).unwrap(), vec![], "a store with no machine isn't listed");
    }

    #[test]
    fn a_consoles_own_base_and_nothing_else() {
        let a = |b: &str| base_args("/run/bko-store/", Some(b)).iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(a("/run/bko-store/tty1"), ["--base", "/run/bko-store/tty1"]);
        assert_eq!(a("/run/bko-store/ttyS0"), ["--base", "/run/bko-store/ttyS0"]);
        for bad in ["", "/run/bko-store", "/run/bko-store/", "/run/bko-store/..", "/run/bko-store/.", "/run/bko-store/a/b",
                    "/tmp/x", "/run/bko-store/a\nb", "run/bko-store/tty1"] {
            assert!(a(bad).is_empty(), "{bad:?}");
        }
        assert!(base_args("/run/bko-store/", None).is_empty());
        // The FreeBSD stick's root is another, and Linux's isn't one there.
        let holt = Looker::Holt("/usr/local/bin/bko-holt".into());
        assert_eq!(base_args(holt.root(), Some("/var/run/bko-store/ttyv0")).len(), 2);
        assert!(base_args(holt.root(), Some("/run/bko-store/ttyv0")).is_empty());
    }

    #[test]
    fn each_sticks_own_program_looks() {
        let line = |c: Cmd| c.line();
        let (store, holt) = (Looker::Store("/b/bko-store".into()), Looker::Holt("/b/bko-holt".into()));
        assert!(line(cmd(&store)).starts_with("/b/bko-store scan --json"));
        assert!(line(cmd(&holt)).starts_with("/b/bko-holt store scan --json"));
        assert!(line(release_cmd(&store, None)).starts_with("/b/bko-store release"));
        assert!(line(release_cmd(&holt, Some("/x"))).ends_with("--keep /x"));
        assert!(holt.stick_only() && !store.stick_only());
    }

    /// holt-json.md's open question 46, as `bko-store q46` picks them.
    #[test]
    fn an_old_folders_unchecked_backups() {
        let snap = |id: &str, t: i64, tags: &[&str], original: Option<&str>| Snap {
            id: id.to_string(),
            time: t,
            offset: 0,
            hostname: "bko-stick".into(),
            tags: tags.iter().map(|x| x.to_string()).collect(),
            bytes: None,
            path: Some("/mnt/bko-src".into()),
            original: original.map(str::to_string),
        };
        let c = |n: char| n.to_string().repeat(64);
        let list = || vec![snap(&c('3'), 30, &[], None), snap(&c('2'), 20, &[], Some(&c('9'))), snap(&c('1'), 10, &[], None)];
        let marks = |f: &Found| {
            let mut v = list();
            old_unchecked(f, &mut v);
            v.iter().map(Snap::unchecked).collect::<Vec<_>>()
        };
        let mut f = read(&doc(LOVELACE)).unwrap()[0].machines[0].clone();
        f.old = true;
        f.checked_snapshot = Some(c('2'));
        assert_eq!(marks(&f), [true, false, false], "newer than the checked one");
        f.checked_snapshot = Some(c('9'));
        assert_eq!(marks(&f), [true, false, false], "by the ID it had before a tag rewrote it");
        f.checked_snapshot = Some(c('1'));
        assert_eq!(marks(&f), [true, true, false]);
        f.checked_snapshot = Some(c('7'));
        assert_eq!(marks(&f), [true, false, false], "an ID the repository hasn't: the newest only");
        f.checked_snapshot = None;
        assert_eq!(marks(&f), [true, false, false], "none named: the newest only");
        f.finished = false;
        assert_eq!(marks(&f), [true, true, true], "no README.txt: no check ever passed");
        let mut v = vec![snap(&c('3'), 30, &[UNCHECKED_TAG], None)];
        old_unchecked(&f, &mut v);
        assert_eq!(v[0].tags, [UNCHECKED_TAG], "marked once");
    }

    #[test]
    fn a_machine_folder_typed_is_its_repository() {
        assert_eq!(machine_repo("sftp://nas.local/srv/backotter/machines/0b7e3c52"), "sftp://nas.local/srv/backotter/machines/0b7e3c52/repo");
        assert_eq!(machine_repo("/mnt/x/backotter/machines/root-abc/"), "/mnt/x/backotter/machines/root-abc/repo");
        assert_eq!(machine_repo("sftp://nas.local/backotter/lovelace"), "sftp://nas.local/backotter/lovelace");
        assert_eq!(machine_repo("/mnt/x/backotter/machines/a/repo"), "/mnt/x/backotter/machines/a/repo");
        assert_eq!(machine_repo("/mnt/x/backotter/machines/.a.moving"), "/mnt/x/backotter/machines/.a.moving");
        assert_eq!(machine_repo("/mnt/x/other/machines/a"), "/mnt/x/other/machines/a");
        assert_eq!(machine_repo("/mnt/x/xbackotter/machines/a"), "/mnt/x/xbackotter/machines/a");
        assert_eq!(machine_repo("/backotter/machines/a"), "/backotter/machines/a/repo");
    }
}
