//! The list that load keeps in a btrfs's top level while snapshots of it are still to
//! be made (docs/design/live-first.md, "The list on the btrfs").  It says whether the
//! system was made bootable, and which of the late snapshots are exact, also after a
//! restart, when `RUN_DIR` is gone.  Plain text, a line for each thing it says:
//!
//!   - `backup "ID"`: the backup that is restored, in `--snapshot`'s form;
//!   - `booted`: the live system is complete.  Restore's and boot's start take it out;
//!   - `changed SECONDS`: the top level's time of change before the first late one is made;
//!   - `ours UUID`: a subvolume in a late snapshot's place that load may fill or replace:
//!     it was there when restore began, or load left it there, empty;
//!   - `begun UUID`: one of those that had no files when it was first filled;
//!   - `empty UUID`: one of those that load left empty: with files since, it is somebody
//!     else's;
//!   - `whole UUID "PATH"`: the late snapshot PATH, exact; or a subvolume that `rest`
//!     (load/snapshots/rest.rs) filled;
//!   - `top`: `rest` has restored all that it could.
//!
//! What it can't read, a damaged line or a newer load's word, counts as not said: then
//! load does less, and names what is missing.

use super::snapshots::Times;
use crate::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Its name in the top level.
pub const NAME: &str = ".bko-holt-state";
/// Where a new one is written, before it takes that name.
pub(super) const NEW: &str = ".bko-holt-state.new";
/// The variable that tells the list's steps which backup this run restores, by its ID:
/// the plan may only have `latest`.
pub const BACKUP: &str = "BKO_HOLT_BACKUP";
/// In `RUN_DIR`: no snapshot is missing any more, so close deletes the lists.
pub const DONE: &str = "snapshots.done";

/// Its first line; an older or newer load's starts with the same word.
const FIRST: &str = "bko-holt keeps this list while it restores this system, and deletes it once all snapshots are made. Don't change it.";
/// The same where `rest` has something to do.  A load from before that (2027-01) would take
/// the system for finished without it; this line it doesn't take for a list's.
const FIRST_REST: &str = "This list is bko-holt's, while it restores this system. It goes once all snapshots and other subvolumes are restored. Don't change it.";
/// How that starts, in a newer load's too.
const REST: &str = "This list is bko-holt's";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct State {
    pub backup: String,
    pub booted: bool,
    pub changed: Option<SystemTime>,
    pub ours: BTreeSet<String>,
    pub begun: BTreeSet<String>,
    /// Those that load left empty: one with files has somebody else's.
    pub empty: BTreeSet<String>,
    /// Each one's path, by its UUID.
    pub whole: BTreeMap<String, String>,
    /// `rest` is to restore something, and has.
    pub has_rest: bool,
    pub top: bool,
}

/// The time that `changed` has, in seconds with nine decimals.
fn time_of(text: &str) -> Option<SystemTime> {
    let (secs, nanos) = text.split_once('.').filter(|(_, n)| n.len() == 9)?;
    let since = Duration::new(secs.parse().ok()?, nanos.parse().ok()?);
    UNIX_EPOCH.checked_add(since)
}

impl State {
    /// The list in the top level mounted at TOP; None: there is none.
    pub fn read(top: &Path) -> io::Result<Option<Self>> {
        let at = top.join(NAME);
        let text = match fs::symlink_metadata(&at) {
            Ok(m) if m.is_file() => fs::read(&at)?,
            Ok(_) => Vec::new(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let list = Self::parse(&String::from_utf8_lossy(&text));
        let list = list.ok_or_else(|| io::Error::other("not a list that bko-holt wrote"))?;
        Ok(Some(list))
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        // (A last line without its end was cut off.)
        let (text, _) = text.rsplit_once('\n')?;
        let mut lines = text.lines();
        let first = lines.next()?;
        let has_rest = first.starts_with(REST);
        if !has_rest && !first.starts_with("bko-holt ") {
            return None;
        }
        let quoted = |t: &str| json::parse(t).ok()?.as_str().map(str::to_string);
        let (mut out, mut backup) = (Self::default(), None);
        for line in lines {
            let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
            match word {
                "backup" => backup = quoted(rest),
                "booted" => out.booted = true,
                "top" => out.top = true,
                "changed" => out.changed = time_of(rest),
                "ours" => _ = out.ours.insert(rest.into()),
                "begun" => _ = out.begun.insert(rest.into()),
                "empty" => _ = out.empty.insert(rest.into()),
                "whole" => {
                    let its = rest.split_once(' ');
                    let its = its.and_then(|(uuid, path)| Some((uuid.into(), quoted(path)?)));
                    out.whole.extend(its);
                }
                _ => {}
            }
        }
        (out.backup, out.has_rest) = (backup?, has_rest);
        Some(out)
    }

    fn text(&self) -> String {
        use std::fmt::Write;
        let quoted = |t: &String| Value::from(t).compact();
        let first = if self.has_rest { FIRST_REST } else { FIRST };
        let mut out = format!("{first}\nbackup {}\n", quoted(&self.backup));
        if self.booted {
            out += "booted\n";
        }
        let since = self.changed.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        if let Some(t) = since {
            let _ = writeln!(out, "changed {}.{:09}", t.as_secs(), t.subsec_nanos());
        }
        for (word, all) in [
            ("ours", &self.ours),
            ("begun", &self.begun),
            ("empty", &self.empty),
        ] {
            for uuid in all {
                let _ = writeln!(out, "{word} {uuid}");
            }
        }
        for (uuid, path) in &self.whole {
            let _ = writeln!(out, "whole {uuid} {}", quoted(path));
        }
        if self.top {
            out += "top\n";
        }
        out
    }

    /// Writes it in the top level mounted at TOP, which keeps its times.  A stop at any
    /// moment leaves the old list or this one.
    pub fn write(&self, top: &Path) -> io::Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        let times = Times::of(top);
        let new = top.join(NEW);
        let _ = fs::remove_file(&new);
        let mut file = fs::OpenOptions::new();
        let file = file.write(true).create_new(true).mode(0o600).open(&new);
        let written = file.and_then(|mut f| {
            f.write_all(self.text().as_bytes())?;
            f.sync_all()
        });
        let done = written.and_then(|()| fs::rename(&new, top.join(NAME)));
        if done.is_err() {
            let _ = fs::remove_file(&new);
        }
        done.and(times.put_back().map_err(io::Error::other))
    }

    /// Deletes the list in TOP, which keeps its times.
    pub fn delete(top: &Path) -> io::Result<()> {
        let times = Times::of(top);
        for name in [NEW, NAME] {
            match fs::remove_file(top.join(name)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        times.put_back().map_err(io::Error::other)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
