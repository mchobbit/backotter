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
//! once.  An old stick's folder that
//! bko-stick-backup hasn't moved yet (`backups/machines/ID`) is listed but
//! can't be chosen here: its snapshots carry no layout of their own and are
//! of `/mnt/bko-src`, which bko-rescue doesn't restore from; its next
//! backup moves it, or the stick's own restore reads it.
//!
//! No program (an image from before it) or a scan that fails: nothing is
//! listed, and typing is all there is, as before.  The scan is Linux's.
//!
//! A typed address may name a machine's folder in a store
//! (`.../backotter/machines/ID`, as README.txt and the store's own
//! README.txt name it, backup-store.md's open question 3): its `repo/` is
//! the repository.

use std::path::Path;

use crate::json::Value;
use crate::text::{cap, Clean};

use super::strings as s;
use super::sys::Cmd;

/// The helper, on PATH (the stick's /usr/local/bin).
pub const PROGRAM: &str = "bko-store";
pub const FORMAT: &str = "bko-store-scan";
pub const SCHEMA: u64 = 1;
/// Mounting every filesystem read-only: a minute is plenty, even for a
/// btrfs or XFS that takes its time.
pub const SCAN_MS: u64 = 120_000;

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
    /// The disk it is on: its model and size, as people tell disks apart.
    pub disk: String,
    pub device: String,
}

impl Found {
    /// What it is called on screen: its hostname, else its folder.
    pub fn name(&self) -> Clean {
        match &self.hostname {
            Some(h) => Clean::line(h, cap::HOSTNAME),
            None => Clean::line(&self.id, cap::HOSTNAME),
        }
    }
}

/// `bko-store scan --json`.
pub fn cmd(prog: &Path) -> Cmd {
    let mut c = Cmd::new(prog, vec!["scan".into(), "--json".into()]);
    c.stdout_max = super::DOC_MAX;
    c.timeout_ms = SCAN_MS;
    c
}

/// `bko-store release [--keep PATH]`: the scan's mounts unmounted, but
/// the one PATH (the chosen repository, a local path) is in.
pub fn release_cmd(prog: &Path, keep: Option<&str>) -> Cmd {
    let mut args: Vec<std::ffi::OsString> = vec!["release".into()];
    if let Some(k) = keep {
        args.push("--keep".into());
        args.push(k.into());
    }
    let mut c = Cmd::new(prog, args);
    c.timeout_ms = 60_000;
    c
}

/// The machines of a `bko-store-scan` document, store by store, in its
/// order.  Anything it can't read is an error: the caller lists nothing.
pub fn read(v: &Value) -> Result<Vec<Found>, String> {
    if v.get_str("format") != Some(FORMAT) {
        return Err(format!("not a {FORMAT} document"));
    }
    if v.get_u64("schema") != Some(SCHEMA) {
        return Err(format!("not of schema {SCHEMA}"));
    }
    let mut out = Vec::new();
    for st in v.arr_at(&["stores"]) {
        let device = st.get_str("device").ok_or("a store names no device")?.to_string();
        let model = st.at(&["disk", "model"]).and_then(Value::as_str).unwrap_or("");
        let size = st.at(&["disk", "size_bytes"]).and_then(Value::as_u64);
        let disk = match (model.trim(), size) {
            ("", Some(n)) => format!("{} disk", super::plan::gb(n)),
            ("", None) => device.clone(),
            (m, Some(n)) => format!("{} {m}", super::plan::gb(n)),
            (m, None) => m.to_string(),
        };
        for m in st.arr_at(&["machines"]) {
            let id = m.get_str("id").ok_or("a machine names no folder")?.to_string();
            let repo = m.get_str("repo").ok_or("a machine names no repository")?.to_string();
            if !repo.starts_with('/') || repo.chars().any(|c| c.is_control()) {
                return Err("a machine's repository isn't a path".into());
            }
            let text = |k: &str| m.get_str(k).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string);
            out.push(Found {
                id,
                hostname: text("hostname"),
                os: text("os"),
                repo,
                backups: m.get_u64("backups"),
                checked: m.get_u64("checked"),
                newest: text("newest"),
                old: m.get_str("layout") == Some("old-stick"),
                disk: disk.clone(),
                device: device.clone(),
            });
        }
    }
    Ok(out)
}

/// Its row on the list, in the list's 64 columns: "lovelace: 3 backups,
/// newest 07 Dec 2026; 4.00 TB WD Elements 25A3" (the day the newest
/// backup was taken, UTC; which of them weren't checked, the Which backup?
/// screen says).
pub fn row(f: &Found) -> String {
    let mut r = f.name().as_str().to_string();
    r.push_str(": ");
    r.push_str(&s::found_count(f.backups));
    let day = f.newest.as_deref().and_then(super::time::parse_rfc3339).map(|(t, _)| super::time::civil(t, 0)).and_then(|c| c.rsplit_once(' ').map(|(d, _)| d.to_string()));
    if let Some(d) = day {
        r.push_str(&format!(", {} {d}", s::FOUND_NEWEST));
    }
    r.push_str("; ");
    r.push_str(Clean::line(&f.disk, 40).as_str());
    r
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
    fn a_scan_lists_each_machine_with_its_disk() {
        let old = r#"{"id":"root-x","layout":"old-stick","repo":"/run/bko-store/sdb4/backups/machines/root-x/repo","hostname":null,"os":null,"finished":true,"backups":2,"checked":null,"newest":null}"#;
        let f = read(&doc(&format!("{LOVELACE},{old}"))).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].hostname.as_deref(), Some("lovelace"));
        assert_eq!(f[0].disk, "4.00 TB WD Elements 25A3");
        assert!(!f[0].old && f[1].old);
        assert_eq!(f[1].name().as_str(), "root-x");
        assert_eq!(row(&f[0]), "lovelace: 3 backups, newest 07 Dec 2026; 4.00 TB WD Elements 25A3");
        assert_eq!(row(&f[1]), "root-x: 2 backups; 4.00 TB WD Elements 25A3");
    }

    #[test]
    fn anything_unreadable_lists_nothing() {
        assert!(read(&crate::json::parse(r#"{"format":"other","schema":1}"#).unwrap()).is_err());
        assert!(read(&crate::json::parse(r#"{"format":"bko-store-scan","schema":2,"stores":[]}"#).unwrap()).is_err());
        assert!(read(&doc(r#"{"id":"x","repo":"relative/repo"}"#)).is_err());
        assert!(read(&doc(r#"{"id":"x"}"#)).is_err());
        assert_eq!(read(&doc("")).unwrap(), vec![]);
    }

    #[test]
    fn counts() {
        assert_eq!(s::found_count(Some(1)), "1 backup");
        assert_eq!(s::found_count(Some(3)), "3 backups");
        assert_eq!(s::found_count(None), "backups");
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
