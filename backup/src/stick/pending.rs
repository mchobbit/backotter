//! What `stick update` (renew.rs) keeps on this computer until a stick's update
//! is finished: enough to finish it when it is stopped.
//!
//! Each stick has a folder of its own, by its `stick_id`, for root alone:
//! `/var/lib/backotter/stick-update/STICK_ID/`:
//!
//! ```text
//! note.json   the stick in words, when, its backups' partition entry and file
//!             system, and the GUIDs of its partitions 1 to 3
//! files/...   the stick's settings, by their paths
//! start.bin   the stick's first 64 sectors: boot sector and table
//! end.bin     its last 63: the second table.  Nothing reads these two: they
//!             are for a person, if all else fails
//! started     empty; there once the stick may have been written
//! whole       the sum of the image whose rescue system is complete on the
//!             stick: only the backups' last look is missing
//! p3.img      the new partition 3, while it is made and written
//! ```
//!
//! `stick write`'s copy (kept.rs, `stick-saved`) is another folder.  Neither
//! command reads or removes the other's: that one is for a stick that was
//! erased, and `stick write` never erases one with backups.

use super::gpt::{self, Entry};
use super::kept::{self, new_file, new_folder};
use super::write::{put, sync_dir};
use super::{SMALL_MAX, failed};
use crate::exit::{Exit, Stop};
use crate::state;
use bko_holt::json::{Obj, Value, parse};
use std::fs;
use std::path::{Path, PathBuf};

/// The folder of all of them, in the state's.
pub const PENDING: &str = "stick-update";
const NOTE: &str = "note.json";
const FORMAT: &str = "bko-backup-stick-update";
pub const FILES: &str = "files";
const STARTED: &str = "started";
const WHOLE: &str = "whole";
const CONFIG: &str = "p3.img";

/// A stick whose update isn't finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub dir: PathBuf,
    /// In words.  For people only: cheap sticks share serials.
    pub disk: String,
    pub time: String,
    pub stick_id: String,
    /// Partition 4, as the table has it.
    pub backups: Entry,
    /// The UUID of its file system.
    pub fs: String,
    /// Of partitions 1 to 3.
    pub guids: [[u8; 16]; 3],
    /// Whether `files` are the stick's settings; else they were lost before.
    pub settings: bool,
}

/// What `save` is given to fill a new folder with.
pub struct Edges {
    pub start: Vec<u8>,
    pub end: Vec<u8>,
}

fn place(state: &Path, stick_id: &str) -> PathBuf {
    state.join(PENDING).join(stick_id)
}

/// The copy for the stick `STICK_ID` (a UUID) in the state folder STATE, if that
/// stick may have been written.  One whose stick wasn't is removed.
///
/// # Errors
///
/// It can't be read (2) or removed (1).
pub fn load(state: &Path, stick_id: &str) -> Result<Option<Pending>, Stop> {
    let dir = place(state, stick_id);
    let cant = |e: std::io::Error| failed("state", format!("{}: {e}", dir.display()));
    match fs::symlink_metadata(dir.join(STARTED)) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            kept::remove_marked(&dir, STARTED).map_err(cant)?;
            return Ok(None);
        }
        // (It may be there, and be the only copy of the settings.)
        Err(e) => return Err(cant(e)),
    }
    let bad = |why: String| {
        let text = format!(
            "{why}. The settings of a stick whose update isn't finished are saved in {}: move that folder away, then run this again",
            dir.display()
        );
        Stop::new(Exit::Usage, "bad_state", text)
    };
    let text = state::read_own(&dir, NOTE, SMALL_MAX)
        .map_err(bad)?
        .unwrap_or_default();
    parse(&text)
        .ok()
        .and_then(|v| read(&v, &dir))
        .filter(|p| p.stick_id == stick_id)
        .map(Some)
        .ok_or_else(|| bad(format!("{} can't be used", dir.join(NOTE).display())))
}

fn read(v: &Value, dir: &Path) -> Option<Pending> {
    if v.get_str("format") != Some(FORMAT) || v.get_u64("schema") != Some(1) {
        return None;
    }
    let member = |key| v.get_str(key).map(str::to_string);
    let guids: Vec<[u8; 16]> = v
        .get_arr("partition_guids")?
        .iter()
        .filter_map(|g| gpt::unhex(g.as_str()?)?.try_into().ok())
        .collect();
    Some(Pending {
        dir: dir.into(),
        disk: member("disk")?,
        time: member("time")?,
        stick_id: member("stick_id")?,
        backups: Entry(gpt::unhex(v.get_str("backups_entry")?)?.try_into().ok()?),
        fs: member("backups_fs")?,
        guids: guids.try_into().ok()?,
        settings: v.get_bool("settings")?,
    })
}

/// P made in the state folder STATE, with EDGES and the files that COPY puts
/// into the folder it is given, in place of a copy there.  P with its folder.
///
/// # Errors
///
/// Why it couldn't be; nothing of it is left then.
pub fn save(
    state: &Path,
    mut p: Pending,
    edges: &Edges,
    copy: &mut dyn FnMut(&Path) -> Result<(), String>,
) -> Result<Pending, String> {
    let all = state.join(PENDING);
    state::ensure_dir(state)?;
    state::ensure_dir(&all)?;
    p.dir = place(state, &p.stick_id);
    let part = all.join(format!("{}.part", p.stick_id));
    let shown = |at: &Path| {
        let at = at.display().to_string();
        move |e: std::io::Error| format!("{at}: {e}")
    };
    kept::remove_marked(&part, STARTED).map_err(shown(&part))?;
    let guids: Vec<Value> = p
        .guids
        .iter()
        .map(|g| Value::from(gpt::hex(g).as_str()))
        .collect();
    let note = Obj::new()
        .set("format", FORMAT)
        .set("schema", 1u64)
        .set("disk", p.disk.as_str())
        .set("time", p.time.as_str())
        .set("stick_id", p.stick_id.as_str())
        .set("backups_entry", gpt::hex(&p.backups.0))
        .set("backups_fs", p.fs.as_str())
        .set("partition_guids", guids)
        .set("settings", p.settings)
        .build();
    let mut fill = || {
        new_folder(&part).map_err(shown(&part))?;
        copy(&part.join(FILES))?;
        for (name, b) in [
            (NOTE, note.pretty().as_bytes()),
            ("start.bin", &edges.start),
            ("end.bin", &edges.end),
        ] {
            let to = part.join(name);
            new_file(&to, b).map_err(shown(&to))?;
        }
        sync_dir(&part)
            .and_then(|()| kept::remove_marked(&p.dir, STARTED))
            .and_then(|()| fs::rename(&part, &p.dir))
            .and_then(|()| sync_dir(&all))
            .and_then(|()| sync_dir(state))
            .map_err(shown(&p.dir))
    };
    fill().inspect_err(|_| {
        // No room, say: nothing of it is left behind.
        let _ = kept::remove_marked(&part, STARTED);
    })?;
    Ok(p)
}

impl Pending {
    fn mark(&self, name: &str, b: &[u8]) -> Result<(), String> {
        let p = self.dir.join(name);
        put(&p, b)
            .and_then(|()| sync_dir(&self.dir))
            .map_err(|e| format!("{}: {e}", p.display()))
    }

    /// Notes that the stick may be written from now on, and that its rescue
    /// system isn't whole.
    ///
    /// # Errors
    ///
    /// It couldn't be noted.
    pub fn start(&self) -> Result<(), String> {
        super::write::gone(&self.dir.join(WHOLE)).map_err(|e| format!("{WHOLE}: {e}"))?;
        self.mark(STARTED, b"")
    }

    /// Notes that the rescue system of the image SUM is complete on the stick.
    ///
    /// # Errors
    ///
    /// It couldn't be noted.
    pub fn finish(&self, sum: &str) -> Result<(), String> {
        self.mark(WHOLE, sum.as_bytes())
    }

    /// Whether `finish` noted the image SUM.
    pub fn is_whole(&self, sum: &str) -> bool {
        fs::read(self.dir.join(WHOLE)).is_ok_and(|b| b == sum.as_bytes())
    }

    /// Its saved files, by their paths.
    ///
    /// # Errors
    ///
    /// They can't be listed.
    pub fn files(&self) -> Result<Vec<PathBuf>, String> {
        let from = self.dir.join(FILES);
        kept::paths_below(&from).map_err(|e| format!("{}: {e}", from.display()))
    }

    /// What its file P holds.
    ///
    /// # Errors
    ///
    /// It can't be read.
    pub fn read(&self, p: &Path) -> Result<Vec<u8>, String> {
        fs::read(self.dir.join(FILES).join(p)).map_err(|e| format!("{}: {e}", p.display()))
    }

    /// Where the new partition 3 is made.
    pub fn config(&self) -> PathBuf {
        self.dir.join(CONFIG)
    }

    /// It moved aside, never to be read again by this program: where to.
    ///
    /// # Errors
    ///
    /// It couldn't be.
    pub fn set_aside(&self) -> Result<PathBuf, String> {
        let name = |n: u32| format!("{}.old-{n}", self.stick_id);
        let free = (1..1000)
            .map(|n| self.dir.with_file_name(name(n)))
            .find(|p| fs::symlink_metadata(p).is_err())
            .ok_or("too many old copies")?;
        fs::rename(&self.dir, &free)
            .and_then(|()| free.parent().map_or(Ok(()), sync_dir))
            .map_err(|e| format!("{}: {e}", self.dir.display()))?;
        Ok(free)
    }

    /// It removed: its stick is finished.
    ///
    /// # Errors
    ///
    /// It couldn't be.
    pub fn forget(&self) -> Result<(), String> {
        kept::remove_marked(&self.dir, STARTED).map_err(|e| format!("{}: {e}", self.dir.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::gpt::sample::part;
    use super::*;
    use bko_holt::testutil::TempDir;
    use std::os::unix::fs::PermissionsExt as _;

    const ID: &str = "9d8c7b6a-0000-4000-8000-000000000002";

    fn sample() -> Pending {
        Pending {
            dir: PathBuf::new(),
            disk: "Cruzer, serial 1".into(),
            time: "2027-01-02T10:00:00Z".into(),
            stick_id: ID.into(),
            backups: part(4, "BKOBACKUP", 400, 900),
            fs: "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf".into(),
            guids: [[1; 16], [2; 16], [0xfe; 16]],
            settings: true,
        }
    }

    fn saved(state: &Path, text: &str) -> Pending {
        let edges = Edges {
            start: vec![1; 9],
            end: vec![2; 9],
        };
        save(state, sample(), &edges, &mut |to| {
            new_folder(&to.join("backotter"))
                .and_then(|()| new_file(&to.join("backotter/key"), text.as_bytes()))
                .map_err(|e| e.to_string())
        })
        .unwrap()
    }

    #[test]
    fn saved_started_finished_and_forgotten() {
        let t = TempDir::new("bko-backup-pending");
        let state = t.path().join("state");
        assert_eq!(load(&state, ID), Ok(None));
        let p = saved(&state, "secret");
        // For root alone, every part of it.
        for (name, mode) in [
            ("", 0o700),
            ("files", 0o700),
            ("files/backotter/key", 0o600),
        ] {
            let md = fs::metadata(p.dir.join(name)).unwrap();
            assert_eq!(md.permissions().mode() & 0o777, mode, "{name}");
        }
        // Not started: the stick has its settings, and the copy goes.
        assert_eq!(load(&state, ID), Ok(None));
        assert!(!p.dir.exists());

        let p = saved(&state, "secret");
        p.start().unwrap();
        assert_eq!(load(&state, ID), Ok(Some(p.clone())));
        assert_eq!(
            load(&state, "9d8c7b6a-0000-4000-8000-000000000003"),
            Ok(None)
        );
        let key = PathBuf::from("backotter/key");
        assert_eq!(p.files(), Ok(vec![key.clone()]));
        assert_eq!(p.read(&key).unwrap(), b"secret");
        assert!(!p.is_whole("ab"));
        p.finish("ab").unwrap();
        assert!(p.is_whole("ab") && !p.is_whole("cd"));
        p.start().unwrap();
        assert!(!p.is_whole("ab"));

        // A new copy takes its place, and isn't started.
        let p = saved(&state, "new");
        assert_eq!(p.read(&key).unwrap(), b"new");
        assert!(!p.dir.join(STARTED).exists());
        p.start().unwrap();
        // Set aside, it is no copy any more, and isn't lost.
        let old = p.set_aside().unwrap();
        assert_eq!(load(&state, ID), Ok(None));
        assert_eq!(fs::read(old.join("files/backotter/key")).unwrap(), b"new");
        let p = saved(&state, "third");
        p.start().unwrap();
        p.forget().unwrap();
        assert!(!p.dir.exists() && old.exists());
    }

    #[test]
    fn a_note_that_cant_be_used_stops() {
        let t = TempDir::new("bko-backup-pending");
        let state = t.path().join("state");
        let p = saved(&state, "x");
        p.start().unwrap();
        let note = p.dir.join(NOTE);
        let good = fs::read_to_string(&note).unwrap();
        for bad in [
            String::new(),
            good.replace("\"schema\": 1", "\"schema\": 2"),
            good.replace(ID, "9d8c7b6a-0000-4000-8000-000000000003"),
            good.replace("fefe", "fe"),
        ] {
            fs::write(&note, &bad).unwrap();
            let e = load(&state, ID).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Usage, "bad_state"));
            assert!(e.text.contains("move that folder away"), "{}", e.text);
        }
        assert!(p.dir.exists());
    }

    #[test]
    fn a_copy_that_fails_leaves_the_old_one() {
        let t = TempDir::new("bko-backup-pending");
        let state = t.path().join("state");
        let p = saved(&state, "x");
        p.start().unwrap();
        let edges = Edges {
            start: Vec::new(),
            end: Vec::new(),
        };
        let e = save(&state, sample(), &edges, &mut |_| Err("no room".into())).unwrap_err();
        assert_eq!(e, "no room");
        assert!(load(&state, ID).unwrap().is_some());
        let all = fs::read_dir(state.join(PENDING)).unwrap().count();
        assert_eq!(all, 1);
    }
}
