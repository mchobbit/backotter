//! `bko-holt btrfs-snapshot rest TOP [--sub PATH]... [--leave PATH]... [--keep-free
//! BYTES] --from SNAPSHOT:/.bko-holt/btrfs/UUID --run ARCHIVER...`: all that the backup
//! has of a btrfs which no mount showed when it was made, but for what load makes as a
//! snapshot (docs/design/unreached-subvolumes.md, 3.5).  One plain run of the archiver
//! over the top level fills the subvolumes PATH of `--sub`, which `format` made, and
//! brings back the top level's own files.
//!
//! **Never with `--exact` or `--delete`**: those delete what the backup hasn't got there,
//! and that is every subvolume that it has at another place.  A `/home` that lies in an
//! unmounted `@` would lose all its files.  `--leave` names those subvolumes, and the
//! late snapshots, so that nothing is restored into them either.
//!
//! With `--verify-existing` the archiver reads what is there: after a power cut a file
//! can have its size and its time, and not its contents.
//!
//! The list in the btrfs (load/state.rs) says what load may fill, and has the word `top`
//! once all that could be restored was.  From then on no run touches any of it again.  A
//! subvolume that couldn't be filled is named, each time, and the step fails.

use super::{Done, Fill, HIDDEN, Host, Snap, Times, flags, no_list, of, read_list, save, text_of};
use crate::load::late::EXIT_LOW;
use crate::load::shared::{beside, glob_literal, under_dir};
use crate::load::shtools::RUN;
use crate::load::state::{self, State};
use crate::report::human;
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

/// The archiver's warning that says nothing here: the list and the subvolumes of
/// `--leave` aren't in the backup's top level, ever.
pub(crate) const NOTE: &str = "Note: additional entries exist in destination";

/// What the top level's own files are called.
pub(crate) const OWN: &str = "the top level's own files";

/// Between a subvolume's name and why it isn't restored, in the line that says so.
pub(crate) const LACKS: &str = ": not restored: ";
/// Before the names of all, when the archiver failed.
pub(crate) const STAYS: &str = "what is there stays, but may not be complete: ";

/// So much may be written between two looks at the free space, at the least that is counted
/// on: a run that began near the reserve had up to 122 MiB less at the next.
pub(crate) const AHEAD: u64 = 128 << 20;

struct Rest<'a> {
    host: &'a dyn Host,
    top: &'a Path,
    subs: Vec<&'a str>,
    leave: Vec<&'a str>,
    how: Fill<'a>,
}

/// A subvolume's path, and why it isn't restored.
type Lacks<'a> = Vec<(&'a str, String)>;

/// The step with ARGS on the btrfs at TOP: its exit status.
pub(super) fn run(host: &dyn Host, top: &Path, args: &[String]) -> Done<u8> {
    let (flags, archiver) = flags(args)?;
    if archiver.is_empty() {
        return Err(format!("rest: no {RUN}"));
    }
    let all = |f: &str| {
        let its = flags.iter().filter(|(k, _)| *k == f);
        its.map(|(_, v)| *v).collect::<Vec<_>>()
    };
    let keep_free = all("--keep-free").first().map(|n| n.parse());
    let mut subs = all("--sub");
    // (So that what holds another comes before it.)
    subs.sort_unstable();
    Rest {
        host,
        top,
        subs,
        leave: all("--leave"),
        how: Fill {
            in_place: true,
            from: all("--from").first().copied().ok_or("rest: no --from")?,
            live: None,
            reads_back: false,
            keep_free: keep_free
                .transpose()
                .map_err(|_| "rest: --keep-free needs a number")?,
            archiver: archiver.iter().map(String::as_str).collect(),
        },
    }
    .restore()
}

/// The globs that leave out OUT, paths from the top level, and all that is in them: the
/// text of a file of globs, and those that no line of a file can have.
///
/// The archiver cuts off the white space at a glob's end, but not in braces.
fn globs<'a>(out: impl Iterator<Item = &'a str>) -> (String, Vec<String>) {
    let (mut file, mut others) = (String::new(), Vec::new());
    for path in out {
        let all = glob_literal(path);
        let its = match path.char_indices().next_back() {
            Some((i, c)) if c.is_whitespace() => {
                format!("{}{{{c}}}", glob_literal(&path[..i]))
            }
            _ => all.clone(),
        };
        for glob in [format!("!/{its}"), format!("!/{all}/**")] {
            if glob.contains('\n') {
                others.push(glob);
            } else {
                file += &format!("{glob}\n");
            }
        }
    }
    (file, others)
}

/// The files beside the snapshot PATH, by their paths.
fn files_beside(path: &str) -> impl Iterator<Item = String> + '_ {
    let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    beside(path)
        .split_whitespace()
        .map(move |name| format!("{dir}/{name}").trim_start_matches('/').to_string())
}

impl<'a> Rest<'a> {
    fn snap(&self, path: &'a str) -> Snap<'a> {
        Snap {
            host: self.host,
            top: self.top.into(),
            path,
            temp: String::new(),
            is_late: true,
        }
    }

    /// Where the backup has the subvolume PATH.
    fn at(&self, path: &str) -> String {
        format!("{}/{path}", self.how.from)
    }

    /// The files beside all snapshots.
    fn records(&self) -> impl Iterator<Item = String> + '_ {
        let all = self.subs.iter().chain(&self.leave);
        all.flat_map(|p| files_beside(p))
    }

    /// Those of `subs` that must not be filled.
    fn lacks(&self) -> Done<Lacks<'a>> {
        let mut out: Lacks<'a> = Vec::new();
        // (Load may have restored those already.)
        let records = self.records().flat_map(|file| {
            let file = self.top.join(file);
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            [file.with_file_name(format!("{HIDDEN}{name}")), file]
        });
        let records: Vec<PathBuf> = records.collect();
        let has_files = |place: &Path| has_files(self.host, place, &records);
        for path in &self.subs {
            let place = self.top.join(path);
            let mut others = self.leave.iter().chain(out.iter().map(|(p, _)| p));
            let why = if let Some(above) = others.find(|x| under_dir(path, x)) {
                format!("it is in {above}, which nothing is restored into here")
            } else if !self.host.is_sub(&place) {
                "its subvolume isn't there any more".to_string()
            } else if self.snap(path).is_anothers(has_files)? {
                "something else is there, which load didn't make and doesn't touch (a subvolume, or files in the empty one that load left)".to_string()
            } else {
                continue;
            };
            let why = format!("{why}; the backup has its files at {}", self.at(path));
            out.push((path, why));
        }
        Ok(out)
    }

    fn restore(&self) -> Done<u8> {
        let list = read_list(self.top)?.ok_or_else(|| no_list(self.top))?;
        if list.top {
            self.host
                .say("what no mount of this btrfs showed: restored already");
            let is_whole = |p: &&str| list.whole.values().any(|w| w == p);
            let lacks = self.subs.iter().filter(|p| !is_whole(p));
            let why = |p: &str| {
                let at = self.at(p);
                format!(
                    "an earlier run couldn't restore it; the backup should have its files at {at}"
                )
            };
            return Ok(self.named(&lacks.map(|p| (*p, why(p))).collect()));
        }
        let times = Times::of(self.top);
        let mut lacks = self.lacks()?;
        let done = self.fill(list, &mut lacks);
        if done == Ok(0) {
            return Ok(self.named(&lacks));
        }
        times.put_back()?;
        self.named(&lacks);
        // DECISION(rest-never-deleted): if the disk fills up, or anything else fails, while the
        // rest of a btrfs is restored (unmounted subvolumes, the top level's own files), what is
        // there stays, and is named as incomplete. Alternative: delete all of the rest.
        // User, 2027-01-01.
        let all = [OWN].into_iter().chain(self.subs.iter().copied());
        self.host
            .warn(&format!("{STAYS}{}", all.collect::<Vec<_>>().join(", ")));
        done
    }

    /// Says what LACKS lacks: the step's exit status.
    fn named(&self, lacks: &Lacks<'_>) -> u8 {
        for (path, why) in lacks {
            self.host.warn(&format!("{path}{LACKS}{why}"));
        }
        u8::from(!lacks.is_empty())
    }

    /// Fills all but LACKS, and says so in LIST; what turns out to be missing is added to
    /// LACKS.
    fn fill(&self, mut list: State, lacks: &mut Lacks<'a>) -> Done<u8> {
        let is_out = |p: &&&str| lacks.iter().any(|(l, _)| l == *p);
        let subs: Vec<&str> = self.subs.iter().filter(|p| !is_out(p)).copied().collect();
        for path in &subs {
            let s = self.snap(path);
            // (An earlier run may have set it.)
            s.read_only(&s.place(), false)?;
            list.empty.remove(&s.uuid(&s.place())?);
        }
        save(self.host, self.top, &list)?;
        let code = self.archive(lacks)?;
        if code != 0 {
            return Ok(code);
        }
        for path in subs {
            let s = self.snap(path);
            let place = s.place();
            if !self.host.is_sub(&place) {
                lacks.push((path, "it came back as a directory, not a subvolume".into()));
            } else if !s.has(&self.how.archiver, &self.at(path)) {
                // (Also where somebody stored files in it.)
                lacks.push((path, "the backup hasn't got it".into()));
            } else {
                list.whole.insert(s.uuid(&place)?, path.into());
            }
        }
        // The files are on the disk before the list says so.
        self.host.sync(self.top).map_err(of(self.top))?;
        list.top = true;
        list.changed = fs::metadata(self.top).and_then(|m| m.modified()).ok();
        save(self.host, self.top, &list)?;
        Ok(0)
    }

    /// The archiver's run, without what LACKS names: its exit status.
    fn archive(&self, lacks: &Lacks<'_>) -> Done<u8> {
        let mut out: Vec<String> = self.records().collect();
        out.extend([state::NAME, state::NEW].map(String::from));
        let paths = self.leave.iter().chain(lacks.iter().map(|(p, _)| p));
        let (text, others) = globs(paths.copied().chain(out.iter().map(String::as_str)));
        let file = self.host.run_dir().join("rest.globs");
        fs::write(&file, text).map_err(of(&file))?;
        let mut a = self.how.archiver.clone();
        a.extend(["restore", "--numeric-id", "--target-metadata"]);
        a.extend(["--verify-existing", "--glob-file", text_of(&file)]);
        a.extend(others.iter().flat_map(|g| ["--glob", g.as_str()]));
        a.extend([self.how.from, text_of(self.top)]);
        let last = Cell::new((None, 0));
        let is_low = |syncs| self.is_low(syncs, &last);
        let Some(code) = self.host.run_watched(&a, &is_low)? else {
            self.host.warn(&format!(
                "stopped, as less than {} was left free, which the system needs",
                human(self.how.keep_free.unwrap_or_default())
            ));
            return Ok(u8::try_from(EXIT_LOW).unwrap_or(1));
        };
        if code != 0 && !self.snap("").has(&self.how.archiver, self.how.from) {
            // DECISION(row-missing-in-backup): where the dump says that the backup has a btrfs's top
            // level, and the backup hasn't, all of it is named as missing and the run ends with 7.
            // Alternative: a note, and 0. Default, not asked.
            self.host.warn(&format!(
                "the backup hasn't got {}, though its dump says that it has",
                self.how.from
            ));
            return Ok(1);
        }
        Ok(code)
    }

    /// Whether less than `keep_free` is left, now or by the next look: nothing of this is
    /// deleted afterwards, so all that isn't on the disk yet counts.  SYNCS: once it is
    /// there.  LAST: what was left at the last look, and how much less it was than before.
    fn is_low(&self, syncs: bool, last: &Cell<(Option<u64>, u64)>) -> Done<bool> {
        let Some(keep) = self.how.keep_free else {
            return Ok(false);
        };
        if syncs {
            self.host.sync(self.top).map_err(of(self.top))?;
        }
        let Some(room) = self.host.room(self.top) else {
            return Ok(false);
        };
        let left = room.free.saturating_sub(room.unwritten);
        let (before, mut less) = last.get();
        if !syncs {
            less = before.unwrap_or(left).saturating_sub(left);
        }
        last.set((Some(left), less));
        Ok(left < keep.saturating_add(less.max(AHEAD)))
    }
}

/// Whether DIR has anything but directories and KNOWN, at any depth, but not in the
/// subvolumes nested in it: `format` makes those, and the directories that lead to them.
/// One that can't be read isn't taken for empty.
pub(super) fn has_files(host: &dyn Host, dir: &Path, known: &[PathBuf]) -> bool {
    let is_file = |e: std::io::Result<fs::DirEntry>| {
        let Ok((path, kind)) = e.and_then(|e| Ok((e.path(), e.file_type()?))) else {
            return true;
        };
        if kind.is_dir() {
            !host.is_sub(&path) && has_files(host, &path, known)
        } else {
            !known.contains(&path)
        }
    };
    fs::read_dir(dir).map_or(true, |mut all| all.any(is_file))
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
