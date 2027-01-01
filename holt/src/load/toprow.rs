//! What a backup has of a btrfs that no mount showed when it was made
//! (docs/design/unreached-subvolumes.md): its top level, as the backup's
//! `/.bko-holt/btrfs/UUID`, without the subvolumes that the backup reads at their
//! own mount points.  The dump says so in an entry of `storage.backup_sources`,
//! the row:
//!
//! ```json
//! {"path": "/.bko-holt/btrfs/UUID", "from": null, "device": "vda2",
//!  "fstype": "btrfs", "subvol": "/", "mount": {...},
//!  "exclude": ["/@", "/@home"]}
//! ```
//!
//! `exclude` has what the backup left out, each a plain path from the top level.
//!
//! The row is no mount of the system's, and no answer to load's question before
//! it erases the files of a subvolume that nothing mounted.  So every dump that
//! load reads has its rows taken out of the list of sources first (`set_apart`),
//! and only what asks for them by name (`TopRow::of`) knows of them.

use crate::covered;
use crate::json::{Obj, Value};
use crate::load::shared::under_dir;

/// Where a backup has the top level of each btrfs, by its UUID.
pub(crate) const DIR: &str = "/.bko-holt/btrfs";

/// Where `set_apart` puts the rows.
const ROWS: [&str; 2] = ["storage", "top_rows"];

/// Whether S, a backup source, is a row, or has the place of one.
fn is_row(s: &Value) -> bool {
    let path = s.get_str("path").unwrap_or_default();
    s.get_str("from").is_none()
        && s.get_str("fstype") == Some("btrfs")
        && path != DIR
        && under_dir(path, DIR)
}

/// Takes the rows out of dump V's list of backup sources, and keeps them apart.
pub(crate) fn set_apart(v: &mut Value) {
    let sources = v.at_mut(&["storage", "backup_sources"]);
    let Some(sources) = sources.and_then(Value::as_array_mut) else {
        return;
    };
    let (rows, others): (Vec<Value>, Vec<Value>) =
        std::mem::take(sources).into_iter().partition(is_row);
    *sources = others;
    if rows.is_empty() {
        return;
    }
    let kept = |row: &Value| {
        let of = |k: &str| row.get(k).cloned();
        let kept = Obj::new().set_some("path", of("path"));
        kept.set_some("exclude", of("exclude")).build()
    };
    let rows: Vec<Value> = rows.iter().map(kept).collect();
    if let Some(storage) = v.get_mut(ROWS[0]) {
        storage.put(ROWS[1], rows);
    }
}

/// The top level of a btrfs in the backup.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TopRow {
    /// Its path in the backup.
    pub at: String,
    /// What the backup hasn't got of it: paths from the top level.
    left_out: Vec<String>,
}

impl TopRow {
    /// That of FS, an entry of dump V's `storage.btrfs`.  None where the backup
    /// read the top level at a mount of the system's too: it has everything there.
    pub(crate) fn of(v: &Value, fs: &Value) -> Option<Self> {
        let at = format!("{DIR}/{}", fs.get_str("uuid")?);
        let mut rows = v.arr_at(&ROWS).iter();
        let row = rows.find(|r| r.get_str("path") == Some(&at))?;
        if is_top_read(v, fs) {
            return None;
        }
        let left_out = row.arr_at(&["exclude"]).iter().filter_map(Value::as_str);
        let left_out = left_out.map(|p| p.trim_matches('/').to_string());
        Some(Self {
            at,
            left_out: left_out.collect(),
        })
    }

    /// Where the backup has PATH, a subvolume's from the top level.  None: it was left
    /// out, by itself or with a directory above it.
    pub(crate) fn backup_path(&self, path: &str) -> Option<String> {
        let is_out = self.left_out.iter().any(|dir| under_dir(path, dir));
        (!is_out).then(|| format!("{}/{path}", self.at))
    }
}

/// The paths in the backup of those rows of dump V that are of none of its btrfs.
pub(crate) fn of_no_btrfs(v: &Value) -> Vec<&str> {
    let all = v.arr_at(&["storage", "btrfs"]).iter();
    let uuids: Vec<&str> = all.filter_map(|fs| fs.get_str("uuid")).collect();
    let rows = v.arr_at(&ROWS).iter().filter_map(|r| r.get_str("path"));
    let is_known = |at: &&str| uuids.contains(&at[DIR.len()..].trim_start_matches('/'));
    rows.filter(|at| !is_known(at)).collect()
}

/// Whether one of dump V's backup sources shows all of the btrfs FS.
fn is_top_read(v: &Value, fs: &Value) -> bool {
    let devices = fs.arr_at(&["devices"]);
    let is_its = |s: &&Value| {
        let device = s.get_str("device");
        s.get_str("fstype") == Some("btrfs") && devices.iter().any(|d| d.as_str() == device)
    };
    let shows_all = |s: &Value| {
        let at = s.get_str("from").or(s.get_str("path")).unwrap_or_default();
        let here = |e: &&Value| e.get_str("target").map(covered::trim) == Some(covered::trim(at));
        // (A bind of a directory names the top level as its subvolume too.)
        let mut mounts = v.arr_at(&["storage", "mounts"]).iter().filter(here);
        covered::source_subvol(v, s).as_deref() == Some("")
            && mounts.all(|e| covered::directory(e).is_empty())
    };
    let mut sources = v.arr_at(&["storage", "backup_sources"]).iter();
    sources.any(|s| is_its(&s) && shows_all(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    const ROW: &str = r#"{"path": "/.bko-holt/btrfs/U", "from": null, "device": "vda2", "fstype": "btrfs", "subvol": "/", "exclude": ["/@", "/@home", "/a b/c"]}"#;

    /// A dump of the btrfs U on vda2, with these backup sources and mounts.
    fn dump(sources: &str, mounts: &str) -> Value {
        let text = format!(
            r#"{{"storage": {{"btrfs": [{{"uuid": "U", "devices": ["vda2"]}}], "backup_sources": [{sources}], "mounts": [{mounts}]}}}}"#
        );
        parse(&text).unwrap()
    }

    /// The row of its btrfs, once those are set apart.
    fn row_of(v: &mut Value) -> Option<TopRow> {
        set_apart(v);
        TopRow::of(v, &v.arr_at(&["storage", "btrfs"])[0])
    }

    /// A backup of its own mount has the place of a row, but isn't one; and a second
    /// look at the dump finds the same.
    #[test]
    fn only_rows_are_set_apart() {
        let others = r#"{"path": "/", "from": "/", "device": "vda2", "fstype": "btrfs", "subvol": "/@"}, {"path": "/.bko-holt/btrfs/x", "from": "/.bko-holt/btrfs/x", "fstype": "btrfs"}, {"path": "/part-future", "from": null, "fstype": "btrfs"}, {"path": "/.bko-holt/raw/a.img", "fstype": "raw"}"#;
        let was = dump(others, "");
        let mut v = was.clone();
        set_apart(&mut v);
        assert_eq!(v, was);
        let mut v = dump(&format!("{ROW}, {others}"), "");
        for _ in 0..2 {
            let row = row_of(&mut v).unwrap();
            assert_eq!(row.at, "/.bko-holt/btrfs/U");
            let sources = ["storage", "backup_sources"];
            assert_eq!(v.arr_at(&sources), was.arr_at(&sources));
            assert_eq!(of_no_btrfs(&v), [""; 0]);
        }
    }

    #[test]
    fn a_path_is_in_the_backup_unless_it_was_left_out() {
        let row = row_of(&mut dump(ROW, "")).unwrap();
        for (path, is_there) in [
            ("@old", true),
            ("@homes", true),
            ("a b", true),
            ("@", false),
            ("@home/x", false),
            ("a b/c", false),
        ] {
            let at = is_there.then(|| format!("/.bko-holt/btrfs/U/{path}"));
            assert_eq!(row.backup_path(path), at, "{path}");
        }
    }

    /// Ignored: one of another btrfs, one of a directory, and one beside a mount that
    /// showed everything; not beside one of a directory of the top level.
    #[test]
    fn a_row_is_its_btrfss_or_ignored() {
        for other in ["/.bko-holt/btrfs/V", "/.bko-holt/btrfs/U/@/x"] {
            let mut v = dump(&ROW.replace("/.bko-holt/btrfs/U", other), "");
            assert_eq!(row_of(&mut v), None);
            assert_eq!(v.arr_at(&["storage", "backup_sources"]), []);
            assert_eq!(of_no_btrfs(&v), [other]);
        }
        let top = r#"{"path": "/mnt/top", "from": "/mnt/top", "device": "vda2", "fstype": "btrfs", "subvol": "/"}"#;
        for (root, is_ignored) in [("/", true), ("/dir", false)] {
            let mount = format!(
                r#"{{"target": "/mnt/top", "fstype": "btrfs", "root": "{root}", "super_options": "rw,subvolid=5,subvol=/"}}"#
            );
            let mut v = dump(&format!("{top}, {ROW}"), &mount);
            assert_eq!(row_of(&mut v).is_none(), is_ignored, "{root}");
            assert_eq!(of_no_btrfs(&v), [""; 0]);
        }
    }
}
