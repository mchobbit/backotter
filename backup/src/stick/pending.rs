//! What `stick update` (renew.rs) keeps on this computer until a stick's update
//! is finished: enough to finish it when it is stopped.
//!
//! Each stick has a folder of its own, for root alone:
//! `/var/lib/backotter/stick-update/STICK_ID-KEY/`.  KEY is made of its serial
//! number and its size: a stick that was copied with `dd` has the `stick_id` of
//! the other, and the two must not take each other's settings.
//!
//! ```text
//! note.json   the stick in words, when, its backups' partition entry and file
//!             system, the GUIDs of its partitions 1 to 3, and what the backups
//!             were when its first update began (`Began`)
//! files/...   the stick's settings, by their paths
//! start.bin   the stick's first 64 sectors: boot sector and table
//! end.bin     its last 63: the second table.  Nothing reads these two: they
//!             are for a person, if all else fails
//! started     empty; there once the stick may have been written
//! whole       the sum of the image whose rescue system is complete on the
//!             stick: only the backups' last look is missing
//! changed     why the backups weren't what they were, once that was seen
//! p3.img      the new partition 3, while it is made and written
//! ```
//!
//! `stick write`'s copy (kept.rs, `stick-saved`) is another folder.  Neither
//! command reads or removes the other's: that one is for a stick that was
//! erased, and `stick write` never erases one with backups.

use super::failed;
use super::gpt::{self, Entry};
use super::kept::{self, new_file, new_folder};
use super::proof::Backups;
use super::write::{put, sync_dir};
use crate::exit::{Exit, Stop};
use crate::state;
use bko_holt::bytes::sha256_hex;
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
const CHANGED: &str = "changed";
/// More than any note: it has each backup's ID.
const NOTE_MAX: u64 = 64 << 20;
const CONFIG: &str = "p3.img";

/// Which stick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Which {
    pub stick_id: String,
    pub serial: String,
    pub bytes: u64,
}

impl Which {
    /// Its folder's name.
    fn folder(&self) -> String {
        let key = sha256_hex(format!("{}\n{}", self.bytes, self.serial).as_bytes());
        format!("{}-{}", self.stick_id, &key[..8])
    }
}

/// What the backups were when the first of a stick's updates began that isn't
/// finished.  A later run is measured by that, not by what it finds itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Began {
    pub time: String,
    /// The sums of partition 4's first and last MiB.
    pub ends: [String; 2],
    pub computers: Vec<Noted>,
}

/// A computer with backups on the stick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Noted {
    /// Its install ID.
    pub id: String,
    pub name: String,
    /// None: they weren't opened.
    pub backups: Option<Backups>,
}

/// A stick whose update isn't finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub dir: PathBuf,
    /// In words.  For people only: cheap sticks share serials.
    pub disk: String,
    pub time: String,
    pub which: Which,
    /// Partition 4, as the table has it.
    pub backups: Entry,
    /// The UUID of its file system.
    pub fs: String,
    /// Of partitions 1 to 3.
    pub guids: [[u8; 16]; 3],
    /// Whether `files` are the settings that the stick had; else it had none.
    pub settings: bool,
    /// Whether this update, or one before it, went on without the settings that
    /// the stick had first.
    pub lost: bool,
    pub began: Began,
    /// Why the backups weren't what they were, once that was seen.
    pub changed: Option<String>,
}

/// What `save` is given to fill a new folder with.
pub struct Edges {
    pub start: Vec<u8>,
    pub end: Vec<u8>,
}

/// The folder in the state folder STATE of the copy for the stick WHICH.
pub fn place(state: &Path, which: &Which) -> PathBuf {
    state.join(PENDING).join(which.folder())
}

/// A copy beside a stick's own.
pub struct Beside {
    pub dir: PathBuf,
    /// Set aside: an update of a stick with its settings found others on it.
    pub old: bool,
    /// None: its note can't be read.
    pub pending: Option<Pending>,
}

/// The other copies in the state folder STATE for a stick with WHICH's
/// `stick_id`: this one was copied from such a stick, or the reverse, or is in
/// another card reader now.
pub fn beside(state: &Path, which: &Which) -> Vec<Beside> {
    let own = which.folder();
    let start = format!("{}-", which.stick_id);
    let there = fs::read_dir(state.join(PENDING)).into_iter().flatten();
    let mut all: Vec<PathBuf> = there
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with(&start) && name != own && !name.ends_with(".part")
        })
        .map(|e| e.path())
        .filter(|p| p.join(STARTED).exists())
        .collect();
    all.sort();
    all.into_iter()
        .map(|dir| Beside {
            old: dir.extension().is_some(),
            pending: note_in(&dir).ok(),
            dir,
        })
        .collect()
}

/// What the note in the folder DIR tells.
fn note_in(dir: &Path) -> Result<Pending, String> {
    let text = state::read_own(dir, NOTE, NOTE_MAX)?.unwrap_or_default();
    parse(&text)
        .ok()
        .and_then(|v| read(&v, dir))
        .ok_or_else(|| format!("{} can't be used", dir.join(NOTE).display()))
}

/// The copy for the stick WHICH in the state folder STATE, if that stick may
/// have been written.  One whose stick wasn't is removed.
///
/// # Errors
///
/// It can't be read (2) or removed (1).
pub fn load(state: &Path, which: &Which) -> Result<Option<Pending>, Stop> {
    let dir = place(state, which);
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
    let mut p = note_in(&dir).map_err(bad)?;
    if p.which.stick_id != which.stick_id {
        return Err(bad(format!("{} can't be used", dir.join(NOTE).display())));
    }
    // (A person may have given this folder another copy, as the command tells them to.)
    p.which = which.clone();
    Ok(Some(p))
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
    let changed = match fs::read_to_string(dir.join(CHANGED)) {
        Ok(why) if !why.is_empty() => Some(why),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        _ => Some("an earlier run saw that they had changed".into()),
    };
    Some(Pending {
        dir: dir.into(),
        disk: member("disk")?,
        time: member("time")?,
        which: Which {
            stick_id: member("stick_id")?,
            serial: member("serial")?,
            bytes: v.get_u64("bytes")?,
        },
        backups: Entry(gpt::unhex(v.get_str("backups_entry")?)?.try_into().ok()?),
        fs: member("backups_fs")?,
        guids: guids.try_into().ok()?,
        settings: v.get_bool("settings")?,
        lost: v.get_bool("settings_lost")?,
        began: began(v.get("began")?)?,
        changed,
    })
}

/// Each of V, which are text.
fn texts(v: &[Value]) -> Option<Vec<String>> {
    v.iter().map(|t| Some(t.as_str()?.to_string())).collect()
}

fn began(v: &Value) -> Option<Began> {
    let computer = |c: &Value| {
        Some(Noted {
            id: c.get_str("id")?.into(),
            name: c.get_str("name")?.into(),
            backups: match c.get("backups")? {
                Value::Null => None,
                _ => Some(Backups {
                    stay: texts(c.get_arr("backups")?)?,
                    may_go: texts(c.get_arr("backups_of_bko_backup")?)?,
                }),
            },
        })
    };
    let computers = v.get_arr("computers")?.iter().map(computer);
    Some(Began {
        time: v.get_str("time")?.into(),
        ends: texts(v.get_arr("backups_first_and_last_mib")?)?
            .try_into()
            .ok()?,
        computers: computers.collect::<Option<_>>()?,
    })
}

/// P's note.
fn note(p: &Pending) -> String {
    let texts =
        |all: &[String]| -> Vec<Value> { all.iter().map(|t| Value::from(t.as_str())).collect() };
    let guids: Vec<String> = p.guids.iter().map(|g| gpt::hex(g)).collect();
    let computers: Vec<Value> = p
        .began
        .computers
        .iter()
        .map(|c| {
            let ids = |which: fn(&Backups) -> &Vec<String>| {
                let its = c.backups.as_ref();
                its.map_or(Value::Null, |its| texts(which(its)).into())
            };
            Obj::new()
                .set("id", c.id.as_str())
                .set("name", c.name.as_str())
                .set("backups", ids(|b| &b.stay))
                .set("backups_of_bko_backup", ids(|b| &b.may_go))
                .build()
        })
        .collect();
    let began = Obj::new()
        .set("time", p.began.time.as_str())
        .set("backups_first_and_last_mib", texts(&p.began.ends))
        .set("computers", computers)
        .build();
    let note = Obj::new()
        .set("format", FORMAT)
        .set("schema", 1u64)
        .set("disk", p.disk.as_str())
        .set("time", p.time.as_str())
        .set("stick_id", p.which.stick_id.as_str())
        .set("serial", p.which.serial.as_str())
        .set("bytes", p.which.bytes)
        .set("backups_entry", gpt::hex(&p.backups.0))
        .set("backups_fs", p.fs.as_str())
        .set("partition_guids", texts(&guids))
        .set("settings", p.settings)
        .set("settings_lost", p.lost)
        .set("began", began)
        .build();
    note.pretty()
}

/// P made in the state folder STATE, with EDGES and the files that COPY puts
/// into the folder it is given, in place of a copy there.  P with its folder.
/// STARTED: an earlier run may have written the stick, so what P tells of that
/// one must not be lost when this run stops before its first write.
///
/// # Errors
///
/// Why it couldn't be; nothing of it is left then.
pub fn save(
    state: &Path,
    mut p: Pending,
    edges: &Edges,
    started: bool,
    copy: &mut dyn FnMut(&Path) -> Result<(), String>,
) -> Result<Pending, String> {
    let all = state.join(PENDING);
    state::ensure_dir(state)?;
    state::ensure_dir(&all)?;
    p.dir = place(state, &p.which);
    let part = all.join(format!("{}.part", p.which.folder()));
    let shown = |at: &Path| {
        let at = at.display().to_string();
        move |e: std::io::Error| format!("{at}: {e}")
    };
    kept::remove_marked(&part, STARTED).map_err(shown(&part))?;
    let note = note(&p);
    let mut fill = || {
        new_folder(&part).map_err(shown(&part))?;
        copy(&part.join(FILES))?;
        let changed = p.changed.as_ref().map(|why| (CHANGED, why.as_bytes()));
        let started = started.then_some((STARTED, &b""[..]));
        for (name, b) in [
            (NOTE, note.as_bytes()),
            ("start.bin", &edges.start),
            ("end.bin", &edges.end),
        ]
        .into_iter()
        .chain(changed)
        .chain(started)
        {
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

    /// Notes WHY the backups aren't what they were: each later run tells it
    /// again.
    ///
    /// # Errors
    ///
    /// It couldn't be noted.
    pub fn backups_changed(&self, why: &str) -> Result<(), String> {
        self.mark(CHANGED, why.as_bytes())
    }

    /// Its note written again, as `began` is now.
    ///
    /// # Errors
    ///
    /// It couldn't be; the one there is as it was.
    pub fn note_again(&self) -> Result<(), String> {
        let (new, to) = (self.dir.join("note.new"), self.dir.join(NOTE));
        super::write::gone(&new)
            .and_then(|()| new_file(&new, note(self).as_bytes()))
            .and_then(|()| fs::rename(&new, &to))
            .and_then(|()| sync_dir(&self.dir))
            .map_err(|e| format!("{}: {e}", to.display()))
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

    /// How much its files hold.
    pub fn bytes(&self) -> u64 {
        let all = self.files().unwrap_or_default();
        let size =
            |f: &PathBuf| fs::metadata(self.dir.join(FILES).join(f)).map_or(0, |md| md.len());
        all.iter().map(size).sum()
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

    /// It moved aside, to be used only when a person says so: where to.
    ///
    /// # Errors
    ///
    /// It couldn't be.
    pub fn set_aside(&self) -> Result<PathBuf, String> {
        let name = |n: u32| format!("{}.old-{n}", self.which.folder());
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
            which: which("1"),
            backups: part(4, "BKOBACKUP", 400, 900),
            fs: "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf".into(),
            guids: [[1; 16], [2; 16], [0xfe; 16]],
            settings: true,
            lost: false,
            began: Began {
                time: "2027-01-01T10:00:00Z".into(),
                ends: ["aa".into(), "bb".into()],
                computers: vec![
                    noted(
                        "a",
                        Some(Backups {
                            stay: vec!["1".into(), "2".into()],
                            may_go: vec!["4".into()],
                        }),
                    ),
                    noted("b", None),
                ],
            },
            changed: None,
        }
    }

    fn noted(id: &str, backups: Option<Backups>) -> Noted {
        Noted {
            id: id.into(),
            name: "ada".into(),
            backups,
        }
    }

    fn which(serial: &str) -> Which {
        Which {
            stick_id: ID.into(),
            serial: serial.into(),
            bytes: 1 << 30,
        }
    }

    fn saved(state: &Path, text: &str) -> Pending {
        let edges = Edges {
            start: vec![1; 9],
            end: vec![2; 9],
        };
        save(state, sample(), &edges, false, &mut |to| {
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
        assert_eq!(load(&state, &which("1")), Ok(None));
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
        assert_eq!(load(&state, &which("1")), Ok(None));
        assert!(!p.dir.exists());

        let p = saved(&state, "secret");
        p.start().unwrap();
        assert_eq!(load(&state, &which("1")), Ok(Some(p.clone())));
        // A copy of that stick, with its ID: another serial number, or size.
        let mut bigger = which("1");
        bigger.bytes += 512;
        for other in [which("2"), bigger] {
            assert_eq!(load(&state, &other), Ok(None));
            let [b] = &beside(&state, &other)[..] else {
                panic!()
            };
            assert_eq!((&b.pending, b.old), (&Some(p.clone()), false));
        }
        assert!(beside(&state, &which("1")).is_empty());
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
        for (mine, n) in [("1", 1), ("2", 1)] {
            let all = beside(&state, &which(mine));
            assert_eq!(all.len(), n);
            assert!(all[0].old && all[0].pending.is_some() && all[0].dir == old);
        }
        assert_eq!(load(&state, &which("1")), Ok(None));
        assert_eq!(fs::read(old.join("files/backotter/key")).unwrap(), b"new");
        let p = saved(&state, "third");
        p.start().unwrap();
        p.forget().unwrap();
        assert!(!p.dir.exists() && old.exists());
    }

    /// What the first run found stays, whatever later ones do.
    #[test]
    fn what_the_first_run_noted() {
        let t = TempDir::new("bko-backup-pending");
        let state = t.path().join("state");
        let mut p = saved(&state, "x");
        p.start().unwrap();
        p.backups_changed("2 are gone").unwrap();
        p.began.computers[1].backups = Some(Backups {
            stay: vec!["3".into()],
            may_go: Vec::new(),
        });
        p.note_again().unwrap();
        p.changed = Some("2 are gone".into());
        assert_eq!(load(&state, &which("1")), Ok(Some(p.clone())));

        // Saved anew over it: it counts from the start, with all that was noted.
        let edges = Edges {
            start: Vec::new(),
            end: Vec::new(),
        };
        let new = save(&state, p.clone(), &edges, true, &mut |to| {
            new_folder(to).map_err(|e| e.to_string())
        });
        assert_eq!(new, Ok(p.clone()));
        assert_eq!(load(&state, &which("1")), Ok(Some(p)));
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
            let e = load(&state, &which("1")).unwrap_err();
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
        let e = save(&state, sample(), &edges, false, &mut |_| {
            Err("no room".into())
        })
        .unwrap_err();
        assert_eq!(e, "no room");
        assert!(load(&state, &which("1")).unwrap().is_some());
        let all = fs::read_dir(state.join(PENDING)).unwrap().count();
        assert_eq!(all, 1);
    }
}
