//! The proof of `stick update` (renew.rs): a stick's backups, mounted read-only,
//! are opened with the password by the bundled rustic-bko, before the first
//! write and after the last.
//!
//! Nothing is written: no lock (the mount takes none), and no cache.  The
//! password goes to rustic-bko in a file in the run's folder, which is in RAM,
//! and is zeroed right after; it is on no command line and in no log.

use super::image::shown;
use super::pending::Noted;
use super::{Media, SMALL_MAX, failed, refused};
use crate::exit::Stop;
use crate::program::Program;
use crate::run::decide::OWN_TAG;
use crate::rustic::argv::{Cache, UNCHECKED};
use crate::rustic::parse::Snapshot;
use crate::rustic::{Failed, Probe, Repo, Rustic};
use crate::setup::ask::Pw;
use crate::setup::{password_file, zero_out};
use crate::{installid, state, store};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// What bko-stick-backup writes at the top of partition 4.
const MARKER: &str = "backotter-backup.json";
/// Where the computers' folders are: the store, and an older stick's.
const FOLDERS: [&str; 2] = ["backotter/machines", "backups/machines"];
/// How often a password is asked for.
const TRIES: usize = 3;
const PASSWORD: &str = "update-password";

/// A computer that has backups on the stick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computer {
    /// Its install ID, its folder's name.
    id: String,
    /// Its repository, from the top of partition 4.
    repo: PathBuf,
    /// Its name, and if it has none, its ID.
    pub name: String,
    /// The newest backup, in words, as the stick's own list has it.
    pub newest: Option<String>,
}

/// Whether the path P below TOP leads through folders only, and no link.
fn folder(top: &Path, p: &Path) -> bool {
    let mut at = top.to_path_buf();
    p.components().all(|c| {
        at.push(c);
        std::fs::symlink_metadata(&at).is_ok_and(|md| md.is_dir())
    })
}

/// The plain file P as text, if it is one and small.
fn text(p: &Path) -> Option<String> {
    const MOST: u64 = 16 << 20;
    if !std::fs::symlink_metadata(p).ok()?.is_file() {
        return None;
    }
    let mut b = Vec::new();
    let file = std::fs::File::open(p).ok()?;
    file.take(MOST).read_to_end(&mut b).ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

/// The ID of the stick that the backups at TOP belong to.
///
/// # Errors
///
/// They aren't bko-stick-backup's, in words.
pub fn stick_id(top: &Path) -> Result<String, String> {
    let at = top.join(MARKER);
    let small = std::fs::symlink_metadata(&at).is_ok_and(|md| md.len() <= SMALL_MAX);
    let doc = text(&at)
        .filter(|_| small)
        .and_then(|t| bko_holt::json::parse(&t).ok())
        .filter(|v| v.get_str("format") == Some("backotter-stick-backup"))
        .ok_or_else(|| format!("it has no good {MARKER}"))?;
    if doc.get_u64("schema") != Some(1) {
        return Err(format!(
            "its {MARKER} is of a kind this BackOtter doesn't know"
        ));
    }
    let id = doc.get_str("stick_id").filter(|id| installid::is_uuid(id));
    id.map(str::to_ascii_lowercase)
        .ok_or_else(|| format!("its {MARKER} names no stick"))
}

/// The computers with backups at TOP.
///
/// # Errors
///
/// A folder can't be read.
pub fn computers(top: &Path) -> Result<Vec<Computer>, String> {
    let mut all = Vec::new();
    for folders in FOLDERS {
        let machines = Path::new(folders);
        if !folder(top, machines) {
            continue;
        }
        let bad = |e: std::io::Error| format!("/{folders}: {e}");
        let mut ids = Vec::new();
        for e in std::fs::read_dir(top.join(machines)).map_err(bad)? {
            ids.push(e.map_err(bad)?.file_name());
        }
        ids.sort();
        for id in ids {
            let (dir, id) = (machines.join(&id), id.to_string_lossy().into_owned());
            let repo = dir.join(store::REPO);
            // (A name with a dot in front: one that bko-store is making.)
            if id.starts_with('.') || !folder(top, &repo) {
                continue;
            }
            // DECISION(stick-update-unfinished-repo): a repository without a config and without a
            // snapshot, which a first backup that was stopped leaves, is passed over.  One that has
            // a snapshot and no config is damaged, and doesn't open. Alternative: refuse both.
            // Default, not asked.
            let has_config = |repo: &Path| top.join(repo).join("config").symlink_metadata().is_ok();
            let config = has_config(&repo);
            // (bko-stick-backup was stopped while it removed the old copy of a folder it had moved.)
            if !config && has_config(&Path::new(FOLDERS[0]).join(&id).join(store::REPO)) {
                continue;
            }
            let snapshots = std::fs::read_dir(top.join(&repo).join("snapshots"));
            if !config && !snapshots.is_ok_and(|mut s| s.next().is_some()) {
                continue;
            }
            all.push(about(top, &dir, repo, &id));
        }
    }
    Ok(all)
}

/// The computer ID, whose folder is DIR below TOP.
fn about(top: &Path, dir: &Path, repo: PathBuf, id: &str) -> Computer {
    let list = text(&top.join(dir).join(store::BACKUPS_TXT)).unwrap_or_default();
    let rows = list.lines().filter_map(row);
    let last = rows.max_by(|a, b| a.0.cmp(&b.0));
    let readme = text(&top.join(dir).join(store::README)).unwrap_or_default();
    let line = |key: &str| {
        let line = readme.lines().find_map(|l| l.strip_prefix(key));
        line.map(|l| l.trim().to_string())
    };
    let host = line("Machine:")
        .and_then(|l| l.split(", ").next().map(str::to_string))
        .filter(|h| !h.is_empty() && h != "no hostname")
        .or_else(|| last.as_ref().map(|r| r.2.clone()).filter(|h| h != "-"));
    let newest = match last {
        Some((when, check, _)) => Some(format!("{when}, {check}")),
        None => line("Last backup:"),
    };
    let short = |t: &str| shown(&t.chars().take(64).collect::<String>());
    Computer {
        id: id.into(),
        repo,
        name: short(host.as_deref().unwrap_or(id)),
        newest: newest.map(|n| short(&n)),
    }
}

/// A line of backups.txt: when, as `2027-01-02 10:00`, `checked` or not, and the
/// computer's name.
fn row(line: &str) -> Option<(String, String, String)> {
    let mut words = line.split_whitespace();
    let when = words.next()?.strip_prefix("bko")?;
    if when.len() != 10 || !when.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |at: usize| &when[at..at + 2];
    let when = format!("20{}-{}-{} {}:{}", n(0), n(2), n(4), n(6), n(8));
    let check = words
        .next()
        .filter(|w| matches!(*w, "checked" | "unchecked"))?;
    let check = if check == "checked" {
        "checked"
    } else {
        "not checked"
    };
    Some((when, check.into(), words.next()?.into()))
}

/// How rustic-bko is started for it.
pub struct Opener<'a> {
    /// The bundle's.
    pub exe: &'a Program,
    /// The run's folder, in RAM.
    pub work: &'a Path,
    pub stop: Option<&'static AtomicBool>,
}

/// What is known of a computer's backups.
pub enum Known {
    /// They opened: the password, and what there is.
    Open(Pw, Backups),
    /// The person gave no password.
    Skipped,
}

/// The backups of a computer, each by the ID that it was first saved with: a
/// changed tag gives a backup a new ID, and it keeps the first as `original`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Backups {
    /// Those that no program of `BackOtter` removes.
    pub stay: Vec<String>,
    /// Those that `bko-backup` made: it removes old ones by its keep policy,
    /// but never all of them.
    pub may_go: Vec<String>,
}

impl Backups {
    fn of(all: &[Snapshot]) -> Self {
        let ids = |own: bool| {
            let mut ids: Vec<String> = all
                .iter()
                // (A raw volume's, which a stopped run of bko-stick-backup left and its next one
                // removes: no backup of a computer.)
                .filter(|s| !(s.label == "bko-raw" && s.has_tag(UNCHECKED)))
                .filter(|s| s.has_tag(OWN_TAG) == own)
                .map(|s| s.first_id().to_string())
                .collect();
            ids.sort();
            ids.dedup();
            ids
        };
        Backups {
            stay: ids(false),
            may_go: ids(true),
        }
    }

    fn all(&self) -> impl Iterator<Item = &String> {
        self.stay.iter().chain(&self.may_go)
    }

    fn add(&mut self, other: &Backups) {
        for (to, from) in [
            (&mut self.stay, &other.stay),
            (&mut self.may_go, &other.may_go),
        ] {
            to.extend(from.iter().cloned());
            to.sort();
            to.dedup();
        }
    }
}

/// Why backups aren't known to be good, in words.
#[derive(Debug, PartialEq, Eq)]
pub enum Why {
    /// They aren't what they must be: a sign of damage.
    Harmed(String),
    /// They couldn't be looked at.  This computer may be the cause as well.
    Unknown(String),
}

impl From<String> for Why {
    fn from(why: String) -> Self {
        Why::Unknown(why)
    }
}

impl From<Failed> for Why {
    fn from(e: Failed) -> Self {
        Why::Unknown(e.to_string())
    }
}

impl Why {
    /// The same of the computer NAME's backups.
    fn of(self, name: &str) -> Self {
        let of = |why| format!("the backups of {name} don't open: {why}");
        match self {
            Why::Harmed(why) => Why::Harmed(of(why)),
            Why::Unknown(why) => Why::Unknown(of(why)),
        }
    }
}

impl Opener<'_> {
    /// The backups of C at TOP; None: PW isn't its password.
    fn open(&self, top: &Path, c: &Computer, pw: &Pw) -> Result<Option<Backups>, Why> {
        let file = password_file(self.work, PASSWORD, pw.as_str()).map_err(|e| e.text)?;
        let done = self.with(top, c, &file);
        zero_out(&file);
        state::remove_file(self.work, PASSWORD)?;
        done
    }

    fn with(&self, top: &Path, c: &Computer, password: &Path) -> Result<Option<Backups>, Why> {
        let repo = Repo::local(top.join(&c.repo))?;
        let mut rustic = Rustic::new(self.exe.clone(), self.work, password, repo, Cache::None)?;
        if let Some(stop) = self.stop {
            rustic.stop_on(stop);
        }
        match rustic.probe() {
            Probe::Opens(_) => {}
            Probe::WrongPassword => return Ok(None),
            Probe::NoConfig => {
                return Err(Why::Harmed("the repository has no config file".into()));
            }
            Probe::Unreachable(why) => return Err(why.into()),
            Probe::Failed(e) => return Err(e.into()),
        }
        Ok(Some(Backups::of(&rustic.snapshots()?)))
    }
}

/// What is told when it isn't known whose fault it is.
pub const UNKNOWN: &str = "The cause may be this computer or the stick. Try again, or use another computer. If they don't open there either, copy them off the stick first";

/// Opens the backups of each of ALL at TOP with passwords that M asks for.  One
/// that opened a computer's is tried on the next first.
///
/// # Errors
///
/// Refused (3): they don't open, or no password fits.
pub fn ask(
    m: &mut dyn Media,
    o: &Opener<'_>,
    top: &Path,
    all: &[Computer],
    say: &mut dyn FnMut(&str),
) -> Result<Vec<Known>, Stop> {
    let mut known: Vec<Known> = Vec::new();
    for c in all {
        let dont_open = |why: Why| {
            let (Why::Harmed(what) | Why::Unknown(what)) = &why;
            let then = match why {
                Why::Harmed(_) => "They are in danger already. Copy them off the stick first",
                Why::Unknown(_) => UNKNOWN,
            };
            let name = &c.name;
            refused(
                "backups_dont_open",
                format!(
                    "the backups of {name} on the stick don't open: {what}. {then}. Nothing was written"
                ),
            )
        };
        let mut found = None;
        for k in &known {
            if let Known::Open(pw, _) = k
                && let Some(ids) = o.open(top, c, pw).map_err(dont_open)?
            {
                let pw = Pw::new(pw.as_str().into()).map_err(|why| dont_open(why.into()))?;
                found = Some(Known::Open(pw, ids));
                break;
            }
        }
        for tried in 0..TRIES {
            if found.is_some() {
                break;
            }
            if tried > 0 {
                say("That isn't the password.");
            }
            let prompt = format!(
                "Backup password of {} (Enter: don't prove its backups): ",
                c.name
            );
            let typed = m
                .password(&prompt)
                .map_err(|why| failed("no_answer", format!("{why}. Nothing was written")))?;
            found = match typed {
                None => Some(Known::Skipped),
                Some(pw) => {
                    say(&format!("opening the backups of {}", c.name));
                    let ids = o.open(top, c, &pw).map_err(dont_open)?;
                    ids.map(|ids| Known::Open(pw, ids))
                }
            };
        }
        known.push(found.ok_or_else(|| {
            refused(
                "wrong_password",
                format!(
                    "{TRIES} passwords were tried, and none opens the backups of {}. Nothing was written",
                    c.name
                ),
            )
        })?);
    }
    Ok(known)
}

/// Opens the backups of each of ALL at TOP again, those that KNOWN opened.
///
/// # Errors
///
/// They don't open, or some are gone.
pub fn again(o: &Opener<'_>, top: &Path, all: &[Computer], known: &[Known]) -> Result<(), Why> {
    let there = computers(top)?;
    let mut now = Vec::new();
    for (c, known) in all.iter().zip(known) {
        if !there.iter().any(|t| t.repo == c.repo) {
            continue;
        }
        let its = match known {
            Known::Skipped => None,
            Known::Open(pw, _) => {
                let ids = o.open(top, c, pw).map_err(|why| why.of(&c.name))?;
                let wrong = || Why::Harmed("the same password isn't taken any more".into());
                Some(ids.ok_or_else(|| wrong().of(&c.name))?)
            }
        };
        now.push((c, its));
    }
    missing(&noted(all, known), &by_id(now), false).map_or(Ok(()), |why| Err(Why::Harmed(why)))
}

/// ALL as they are noted, with the backups that are KNOWN.
pub fn noted(all: &[Computer], known: &[Known]) -> Vec<Noted> {
    let its = |known: &Known| match known {
        Known::Open(_, its) => Some(its.clone()),
        Known::Skipped => None,
    };
    by_id(all.iter().zip(known.iter().map(its)))
}

/// ALL as they are noted.  A computer is known by its ID: bko-stick-backup moves
/// its folder from an older stick's place to today's, and both can be there.
fn by_id<'a>(all: impl IntoIterator<Item = (&'a Computer, Option<Backups>)>) -> Vec<Noted> {
    let mut noted: Vec<Noted> = Vec::new();
    for (c, its) in all {
        match noted.iter_mut().find(|n| n.id == c.id) {
            Some(n) => {
                n.backups = n.backups.take().zip(its).map(|(mut all, its)| {
                    all.add(&its);
                    all
                });
            }
            None => noted.push(Noted {
                id: c.id.clone(),
                name: c.name.clone(),
                backups: its,
            }),
        }
    }
    noted
}

/// What of FIRST isn't there NOW, in words; None: all is, as far as the backups
/// were opened both times.  There may be more now.  USED: the stick may have
/// been used in between, so what a keep policy removes may be gone.
pub fn missing(first: &[Noted], now: &[Noted], used: bool) -> Option<String> {
    let lost = |c: &Noted| {
        let name = &c.name;
        let Some(there) = now.iter().find(|n| n.id == c.id) else {
            return Some(format!("the backups of {name} aren't there any more"));
        };
        let (had, has) = (c.backups.as_ref()?, there.backups.as_ref()?);
        let none = has.all().next().is_none();
        let must = had
            .all()
            .filter(|id| !used || none || had.stay.contains(id));
        let gone: Vec<&str> = must
            .filter(|id| !has.all().any(|h| h == *id))
            .map(|id| id.get(..8).unwrap_or(id))
            .collect();
        let few = gone
            .get(..5)
            .map_or_else(|| gone.join(", "), |f| f.join(", ") + ", ...");
        (!gone.is_empty()).then(|| {
            let (n, all) = (gone.len(), had.all().count());
            format!("{n} of the {all} backups of {name} aren't there any more ({few})")
        })
    };
    let all: Vec<String> = first.iter().filter_map(lost).collect();
    (!all.is_empty()).then(|| all.join("; "))
}

/// FIRST, and what is only known NOW: a computer whose backups weren't opened
/// then, or that wasn't there.
pub fn with_new(first: &[Noted], now: &[Noted]) -> Vec<Noted> {
    let mut all = first.to_vec();
    for c in now {
        match all.iter_mut().find(|f| f.id == c.id) {
            Some(f) if f.backups.is_none() => f.backups.clone_from(&c.backups),
            Some(_) => {}
            None => all.push(c.clone()),
        }
    }
    all
}

/// What was proven, a line for each computer.
pub fn proven(all: &[Computer], known: &[Known]) -> Vec<String> {
    let line = |(c, known): (&Computer, &Known)| {
        let what = match known {
            Known::Open(_, its) if its.all().next().is_none() => {
                "nothing to prove. The password opens it, and there is no backup in it.".into()
            }
            Known::Open(_, its) => {
                let n = its.all().count();
                let s = if n == 1 { "" } else { "s" };
                format!("proven. Its {n} backup{s} opened with the password.")
            }
            Known::Skipped => {
                "not proven. No password was given, so its backups weren't opened.".into()
            }
        };
        format!("  {}: {what}", c.name)
    };
    all.iter().zip(known).map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::testutil::TempDir;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn put(top: &Path, p: &str, text: &str) {
        let p = top.join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    #[test]
    fn whose_backups_they_are() {
        let t = TempDir::new("bko-backup-proof");
        let id = "9D8C7B6A-0000-4000-8000-000000000002";
        let doc = |format: &str, schema: u32, id: &str| {
            format!(r#"{{"format": "{format}", "schema": {schema}, "stick_id": "{id}"}}"#)
        };
        assert!(stick_id(t.path()).unwrap_err().contains("no good"));
        for (text, want) in [
            (doc("backotter-stick-backup", 1, id), Ok(id.to_lowercase())),
            (doc("backotter-stick", 1, id), Err("no good")),
            (doc("backotter-stick-backup", 2, id), Err("doesn't know")),
            (
                doc("backotter-stick-backup", 1, "../x"),
                Err("names no stick"),
            ),
            ("{".into(), Err("no good")),
        ] {
            put(t.path(), MARKER, &text);
            match (stick_id(t.path()), want) {
                (Ok(got), Ok(want)) => assert_eq!(got, want),
                (Err(got), Err(want)) => assert!(got.contains(want), "{got}"),
                other => panic!("{other:?}"),
            }
        }
        fs::remove_file(t.path().join(MARKER)).unwrap();
        symlink("/etc/hostname", t.path().join(MARKER)).unwrap();
        assert!(stick_id(t.path()).is_err());
    }

    #[test]
    fn the_computers_and_their_newest_backups() {
        let t = TempDir::new("bko-backup-proof");
        let top = t.path();
        assert_eq!(computers(top), Ok(vec![]));
        put(top, "backotter/machines/aa/repo/config", "c");
        put(
            top,
            "backotter/machines/aa/backups.txt",
            "# BackOtter\nbko2612301405  checked  ada  12345678\nbko2701020900  unchecked  ada  aabbccdd  partial:2\nbkoX  checked  eve  1\n",
        );
        put(top, "backotter/machines/bb/repo/config", "c");
        // Stopped before its first backup; half made; no folder; a link.
        put(top, "backotter/machines/cc/repo/keys/k", "k");
        put(top, "backotter/machines/.dd/repo/config", "c");
        put(top, "backotter/machines/README.txt", "x");
        symlink("aa", top.join("backotter/machines/ee")).unwrap();
        // Damaged: it is asked for, and then doesn't open.
        put(top, "backotter/machines/ff/repo/snapshots/1", "s");
        // An older stick's.
        put(top, "backups/machines/gg/repo/config", "c");
        put(
            top,
            "backups/machines/gg/README.txt",
            "Machine: babbage\x1b[2J, Debian\nLast backup: 20261101-101010\n",
        );
        // Moved, and the old folder half removed.
        put(top, "backups/machines/aa/repo/snapshots/1", "s");
        let c = |repo: &str, name: &str, newest: Option<&str>| Computer {
            id: repo.split('/').nth(2).unwrap().into(),
            repo: repo.into(),
            name: name.into(),
            newest: newest.map(Into::into),
        };
        assert_eq!(
            computers(top).unwrap(),
            [
                c(
                    "backotter/machines/aa/repo",
                    "ada",
                    Some("2027-01-02 09:00, not checked")
                ),
                c("backotter/machines/bb/repo", "bb", None),
                c("backotter/machines/ff/repo", "ff", None),
                c(
                    "backups/machines/gg/repo",
                    "babbage?[2J",
                    Some("20261101-101010")
                ),
            ]
        );
    }

    /// What normal use does to backups is no harm; all else is.
    #[test]
    fn what_may_be_missing() {
        let snap = |id: &str, original: Option<&str>, label: &str, tags: &[&str]| Snapshot {
            id: id.into(),
            original: original.map(Into::into),
            tree: String::new(),
            time: String::new(),
            utc: (0, 0),
            hostname: String::new(),
            label: label.into(),
            paths: Vec::new(),
            tags: tags.iter().map(|t| (*t).to_string()).collect(),
            error_count: 0,
        };
        let noted = |id: &str, all: &[Snapshot]| Noted {
            id: id.into(),
            name: "ada".into(),
            backups: Some(Backups::of(all)),
        };
        let first = [noted(
            "aa",
            &[
                snap("1", None, "", &[]),
                snap("3", Some("2"), "", &[]),
                snap("4", None, "", &[OWN_TAG]),
                snap("5", None, "", &[OWN_TAG]),
                snap("6", None, "bko-raw", &[UNCHECKED]),
            ],
        )];
        // New tags, an old one of bko-backup's removed, a left-over volume too, and a new backup.
        let used = [
            snap("7", Some("1"), "", &[UNCHECKED]),
            snap("8", Some("2"), "", &[]),
            snap("5", None, "", &[OWN_TAG]),
            snap("9", None, "", &[]),
        ];
        let now = [noted("aa", &used)];
        assert_eq!(missing(&first, &now, true), None);
        // While this command has the stick, none of that happens.
        let gone = missing(&first, &now, false).unwrap();
        assert!(gone.contains("1 of the 4 backups of ada"), "{gone}");
        let now = [noted("aa", &used[1..])];
        assert!(missing(&first, &now, true).unwrap().contains("(1)"));
        // A keep policy leaves one.
        let first = [noted("aa", &[snap("4", None, "", &[OWN_TAG])])];
        assert!(missing(&first, &[noted("aa", &[])], true).is_some());
        assert!(missing(&first, &[noted("bb", &used)], true).is_some());
    }
}
