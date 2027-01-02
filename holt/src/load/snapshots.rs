//! `bko-holt btrfs-snapshot VERB TOP PATH ID [OPTION]...` (not in the usage: run
//! for each btrfs snapshot that load makes: the live system's in the restore stage, the
//! others in the snapshots stage: commands/sharing.rs, docs/design/btrfs-snapshots.md).
//! TOP is where the btrfs's top level is mounted, PATH the snapshot's path from
//! there, ID its ID on the source.
//!
//!   - `make`: a snapshot of what it was taken of (`--base`, the first that is
//!     there), under a temporary name, `unfinished`, which starts with what
//!     `--unfinished` says where the source has a name like that;
//!   - `nest REST`: the subvolume nested in it at REST, never where a symlink leads;
//!   - `fill ... --run ARCHIVER...`: its contents exact, from the backup;
//!   - `fetch ... --run ARCHIVER...`: the files beside it, where only the backup's row has
//!     them (load/toprow.rs), so that the main restore left them out.  They are `HIDDEN`
//!     until `beside`;
//!   - `place`: whole now, so in its place.  Here and for `aside`, `--date` says that it is
//!     a part of a Timeshift snapshot of which the system starts from no part;
//!   - `aside`: it failed, or the backup hasn't got it.  What is left of it goes,
//!     or can't be taken for the snapshot, and `Left` says what is there now.  Only
//!     once all others are made: what it makes takes IDs.  With `DROP` in `STATE`, at
//!     any time: only its room is wanted, and nothing is made;
//!   - `ensure TOP PATH ID WHERE...`: what fstab mounts at WHERE, without `nofail`
//!     or `noauto`: a subvolume is there, an empty one if need be, or else the
//!     system would stop as it starts.  ID is the one in the plan here;
//!   - `id TOP PATH ID WHAT`: it has the ID that WHAT, a line of fstab or a boot entry,
//!     goes by.  With `--fstab FILE` the system can't start without what that line
//!     mounts, and FILE has it.
//!
//! With `--keep-free BYTES`, `fill` looks at the btrfs's free space while the archiver
//! writes, and stops it where less than that is left (`Room`): `EXIT_LOW`.
//!
//! With `--late`, for a snapshot that is made only after boot, `make`, `nest`, `fill`,
//! `place`, `aside` and `id` go by the list in the btrfs (load/state.rs) in place of
//! `WHOLE` and `BEGUN`.  A subvolume in its place that isn't on the list is somebody
//! else's: nothing touches it.  One that was whole and has gone from its place was
//! deleted since: it isn't made again.  Only then:
//!
//!   - `if-whole ... --run COMMAND...`: runs that, where the snapshot is whole and in
//!     its place: its read-only flag, its quota;
//!   - `beside`: once it is in its place, the files beside it that `aside` renamed
//!     (`HIDDEN`) get their names back; those beside a Timeshift snapshot only once all
//!     its parts are there, which `--part ID:PATH` and `--rw ID:PATH` name (the second,
//!     if the source had it writable);
//!   - `list-begin TOP [--record FILE]... [--rest [--sub PATH]...] BACKUP PATH...`, as
//!     restore starts: a new list, by which it may fill or replace what is at the PATHs, the
//!     late snapshots' places.  Each FILE, one beside a snapshot that `fetch` restores, goes,
//!     but not if that is whole.  `--rest`: `rest` comes too, for the subvolumes of `--sub`;
//!   - `rest TOP ...`: what the backup has of a btrfs that no mount showed, and that isn't
//!     made as a snapshot (load/snapshots/rest.rs);
//!   - `list-boot TOP...`, as boot starts: the live system isn't complete now;
//!   - `list-booted TOP...`, before the first late snapshot: it is, if boot has ended;
//!   - `list-end TOP...`, in close: the lists go, if nothing is missing.
//!
//! Only what these made, and didn't finish, is ever deleted or emptied: what has
//! the temporary name and isn't known to be whole (`WHOLE`); and in its own place
//! what a `fill` began when it was empty (`BEGUN`).  Any other subvolume that has
//! files stays, whatever fails: it may be whole, made before a restart that lost
//! the lists.  One without files in the snapshot's place is what `aside` left
//! there for fstab's line, and gives way to the snapshot.

use super::RUN_DIR;
use super::late::{DROP, EXIT_LOW, EXIT_NOT_THERE, NOT_THERE, STATE, no_space};
use super::settle::Flush;
use super::shared::beside;
use super::snapid;
use super::state::{self, State};
use super::status::boot_marker;
use super::unflag::{Kernel, Walked, clear_tree};
use crate::json::{Obj, Value};
use crate::report::human;
use crate::sys::{SIGCONT, SIGSTOP};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(super) mod rest;

/// The word after bko-holt.
pub const VERB: &str = "btrfs-snapshot";

/// In `RUN_DIR`, a line for each: the UUIDs of the snapshots that a restore onto
/// these targets made exact, and of those it began in their places.
pub const WHOLE: &str = "btrfs.whole";
const BEGUN: &str = "btrfs.begun";
/// The late snapshots that the backup turned out not to have, by their places.
const ABSENT: &str = "btrfs.absent";
/// In the text of what only the user can put right: to make the snapshot again doesn't
/// help.
pub const BEFORE_RESTART: &str = "BEFORE you restart";
/// What the last `aside` left (`Left`).
pub const LEFT: &str = "btrfs.left";
/// The top levels, a line for each, whose snapshots are all made and whose list is gone,
/// while another's is still there (`booted`).
const ENDED: &str = "btrfs.ended";

/// What the temporary names start with, but where the source has such a name
/// (`free_prefix`).
pub const UNFINISHED: &str = ".bko-holt-unfinished-";

/// What the files beside a late snapshot that isn't there have before their names.
pub const HIDDEN: &str = ".bko-holt-";

/// The name in the btrfs's top level of a snapshot that isn't whole, by its ID on
/// the source; PREFIX is the plan's (`free_prefix`).
pub fn unfinished(prefix: &str, id: u64) -> String {
    format!("{prefix}{id}")
}

/// What the temporary names start with on a btrfs whose subvolumes have the paths
/// SUBS on the source: none of those does.  (A restore that failed leaves such
/// names, and a backup made since, with the top level mounted, has them.)
pub fn free_prefix<'a>(subs: impl Iterator<Item = &'a str> + Clone) -> String {
    let is_taken = |p: &String| subs.clone().any(|s| s.starts_with(p.as_str()));
    let others = (2..).map(|n| format!("{UNFINISHED}{n}-"));
    let mut all = std::iter::once(UNFINISHED.to_string()).chain(others);
    all.find(|p| !is_taken(p)).unwrap_or_default()
}

/// What is there of a snapshot that wasn't made, or not finished.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Left {
    /// The name, in the top level, of what could be restored of it.
    pub kept: Option<String>,
    /// It has all its files, under that name.
    pub is_whole: bool,
    /// In its place: an empty subvolume, or what was there before.
    pub is_empty: bool,
    pub is_old: bool,
    /// The files beside it that were deleted, by their names.
    pub gone: Vec<String>,
    /// They were only renamed (`HIDDEN`).
    pub is_hidden: bool,
    /// They stayed, as they tell of another one too.
    pub is_listed: bool,
    /// The other parts of its Timeshift snapshot, which are there, and read-only until
    /// this one is too.
    pub held: Vec<String>,
    /// What couldn't be done.
    pub wrong: Vec<String>,
}

impl Left {
    fn json(&self) -> Value {
        Obj::new()
            .set("kept", self.kept.clone())
            .set("is_whole", self.is_whole)
            .set("is_empty", self.is_empty)
            .set("is_old", self.is_old)
            .set("gone", self.gone.clone())
            .set("is_hidden", self.is_hidden)
            .set("is_listed", self.is_listed)
            .set("held", self.held.clone())
            .set("wrong", self.wrong.clone())
            .build()
    }

    /// What `aside` wrote; None: it didn't get that far.
    pub fn read(text: &str) -> Option<Self> {
        let v = crate::json::parse(text).ok()?;
        let is = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
        let list = |k: &str| {
            let l = v.get(k).and_then(Value::as_array).into_iter().flatten();
            l.filter_map(Value::as_str).map(str::to_string).collect()
        };
        Some(Self {
            kept: v.get_str("kept").map(str::to_string),
            is_whole: is("is_whole"),
            is_empty: is("is_empty"),
            is_old: is("is_old"),
            gone: list("gone"),
            is_hidden: is("is_hidden"),
            is_listed: is("is_listed"),
            held: list("held"),
            wrong: list("wrong"),
        })
    }
}

/// How often a btrfs's free space is looked at while an archiver writes.  (A look takes
/// 60 microseconds, and an archiver may write 1.3 GiB a second.)
const LOOK: Duration = Duration::from_millis(100);

/// The room on a btrfs, in bytes: what is free by statvfs, which has all but what is
/// written and not on the disk yet; and how much that is, by btrfs's own counters.
/// (docs/design/live-first.md, 3.9: what was measured.)
#[derive(Debug, Clone, Copy)]
pub(crate) struct Room {
    pub free: u64,
    pub unwritten: u64,
}

impl Room {
    pub(crate) fn of(top: &Path, fsid: &str) -> Option<Self> {
        let (_, _, free) = crate::sys::statvfs(top)?;
        let count = |what: &str| -> Option<u64> {
            let file = format!("/sys/fs/btrfs/{fsid}/allocation/data/{what}");
            fs::read_to_string(file).ok()?.trim().parse().ok()
        };
        // (A btrfs that keeps data and metadata together has none.)
        let all = ["bytes_may_use", "bytes_reserved"].map(|what| count(what).unwrap_or(0));
        let unwritten = all[0].saturating_add(all[1]);
        Some(Self { free, unwritten })
    }

    /// Whether less than KEEP is free.  What isn't on the disk yet may take half of that:
    /// it counts there as it is before it is compressed.
    pub(crate) fn is_low(&self, keep: u64) -> bool {
        self.free < keep || self.free.saturating_sub(self.unwritten) < keep / 2
    }
}

/// Whether too little room is left; with `true`, once all that is written is on the disk.
pub(crate) type IsLow<'a> = &'a dyn Fn(bool) -> Result<bool, String>;

/// Runs C: its exit status, as a shell has it; None: `IS_LOW` said so, and it was killed.
/// It is killed too if this process ends first: load passes a SIGTERM on to this one
/// alone, and nobody would wake an archiver that waits.
pub(crate) fn watched(c: &mut Command, is_low: IsLow<'_>) -> Result<Option<u8>, String> {
    let name = c.get_program().to_string_lossy().into_owned();
    let wrong = |e| format!("{name}: {e}");
    // SAFETY: between fork and exec it only calls prctl(2), which takes no lock and no
    // memory of this process's.
    #[cfg(target_os = "linux")]
    unsafe {
        use std::os::unix::process::CommandExt;
        c.pre_exec(|| {
            crate::sys::die_with_parent();
            Ok(())
        });
    }
    let mut child = c.spawn().map_err(wrong)?;
    let pid = i32::try_from(child.id()).unwrap_or(0);
    let send = |signal| pid > 0 && crate::sys::send_signal(pid, signal);
    loop {
        if let Some(s) = child.try_wait().map_err(wrong)? {
            return Ok(Some(exit_of(s)));
        }
        let mut low = is_low(false);
        if low == Ok(true) {
            // Compressed it may take less: so it waits until that is known.
            send(SIGSTOP);
            low = is_low(true);
            if low == Ok(false) {
                send(SIGCONT);
            }
        }
        if low != Ok(false) {
            // (It leaves nothing to clean up: its snapshot is deleted.)
            child.kill().and_then(|()| child.wait()).map_err(wrong)?;
            return low.map(|_| None);
        }
        std::thread::sleep(LOOK);
    }
}

fn exit_of(s: std::process::ExitStatus) -> u8 {
    use std::os::unix::process::ExitStatusExt;
    let code = s.code().or_else(|| s.signal().map(|n| 128 + n));
    code.and_then(|c| u8::try_from(c).ok()).unwrap_or(1)
}

/// The system below, or a test's (`mounted_tests::Bench`).
pub(crate) trait Host {
    /// Runs ARGV, with this process's output: its exit status, as a shell has it.
    fn run(&self, argv: &[&str]) -> Result<u8, String>;
    /// The same, as `watched`.
    fn run_watched(&self, argv: &[&str], is_low: IsLow<'_>) -> Result<Option<u8>, String>;
    /// Runs ARGV: whether it ended well, and what it printed.
    fn ask(&self, argv: &[&str]) -> Result<(bool, String), String>;
    /// Whether P is a subvolume's root.
    fn is_sub(&self, p: &Path) -> bool;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// The UUIDs of the btrfs that P is on: that by which the kernel has it, and that
    /// on its disks, which is another while a second one with the same is mounted.
    fn fs_uuids(&self, p: &Path) -> io::Result<[String; 2]>;
    /// None: it can't be told.
    fn room(&self, top: &Path) -> Option<Room> {
        Room::of(top, &self.fs_uuids(top).ok()?[0])
    }
    /// What would refuse the exact restore of P goes (load/unflag.rs).
    fn clear(&self, p: &Path) -> Result<Walked, String> {
        clear_tree(p, &mut Kernel)
    }
    /// What was written on the file system of P is on its disks.
    fn sync(&self, p: &Path) -> io::Result<()>;
    fn run_dir(&self) -> PathBuf;
    /// `late::STATE`.
    fn state(&self) -> Option<String>;
    /// `state::BACKUP`.
    fn backup(&self) -> Option<String>;
    fn say(&self, text: &str);
    fn warn(&self, text: &str);
}

pub(crate) struct Real;

impl Host for Real {
    fn run(&self, argv: &[&str]) -> Result<u8, String> {
        let mut c = Command::new(argv[0]);
        let s = c.args(&argv[1..]).status();
        s.map(exit_of).map_err(|e| format!("{}: {e}", argv[0]))
    }

    fn run_watched(&self, argv: &[&str], is_low: IsLow<'_>) -> Result<Option<u8>, String> {
        watched(Command::new(argv[0]).args(&argv[1..]), is_low)
    }

    fn ask(&self, argv: &[&str]) -> Result<(bool, String), String> {
        let mut c = Command::new(argv[0]);
        let o = c.args(&argv[1..]).stdin(Stdio::null()).output();
        let o = o.map_err(|e| format!("{}: {e}", argv[0]))?;
        let text = [o.stdout, o.stderr].concat();
        Ok((o.status.success(), String::from_utf8_lossy(&text).into()))
    }

    /// (`BTRFS_FIRST_FREE_OBJECTID`, which no other directory has.)
    fn is_sub(&self, p: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.ino() == 256)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn fs_uuids(&self, p: &Path) -> io::Result<[String; 2]> {
        crate::ovlorigin::btrfs_uuids(p).map(|all| all.map(|u| crate::bytes::uuid(&u)))
    }

    fn sync(&self, p: &Path) -> io::Result<()> {
        super::settle::Real.syncfs(p)
    }

    fn run_dir(&self) -> PathBuf {
        RUN_DIR.into()
    }

    fn state(&self) -> Option<String> {
        std::env::var(STATE).ok()
    }

    fn backup(&self) -> Option<String> {
        std::env::var(state::BACKUP).ok()
    }

    fn say(&self, text: &str) {
        println!("{text}");
    }

    fn warn(&self, text: &str) {
        eprintln!("{text}");
    }
}

type Done<T = ()> = Result<T, String>;

/// Whether DIR has nothing in it.  One that can't be read isn't taken for empty.
fn is_empty(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none())
}

fn text_of(p: &Path) -> &str {
    p.to_str().unwrap_or_default()
}

/// E, of what was tried with P.
fn of(p: &Path) -> impl Fn(io::Error) -> String + '_ {
    move |e| format!("{}: {e}", p.display())
}

/// A directory's times, put back once what is in it has changed.
#[derive(Clone, Copy)]
pub(super) struct Times<'a>(&'a Path, Option<fs::FileTimes>);

impl<'a> Times<'a> {
    pub(super) fn of(dir: &'a Path) -> Self {
        let m = fs::metadata(dir).ok();
        let t = m.and_then(|m| {
            let t = fs::FileTimes::new();
            Some(
                t.set_accessed(m.accessed().ok()?)
                    .set_modified(m.modified().ok()?),
            )
        });
        Self(dir, t)
    }

    pub(super) fn put_back(self) -> Done {
        let Some(t) = self.1 else { return Ok(()) };
        let set = fs::File::open(self.0).and_then(|f| f.set_times(t));
        set.map_err(of(self.0))
    }
}

/// Whether something is at P, a symlink too.
fn is_there(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// A part of a Timeshift snapshot, and whether the source had it writable.
type Part<'a> = (Snap<'a>, bool);

/// A snapshot, and where it is.
struct Snap<'a> {
    host: &'a dyn Host,
    top: PathBuf,
    path: &'a str,
    /// Its temporary name.
    temp: String,
    /// It is made after boot, and the list in the btrfs has it.
    is_late: bool,
}

impl Snap<'_> {
    fn place(&self) -> PathBuf {
        self.top.join(self.path)
    }

    fn temp(&self) -> PathBuf {
        self.top.join(&self.temp)
    }

    /// Where `aside` has what could be restored of it, for a moment.
    fn copy(&self) -> PathBuf {
        self.top.join(format!("{}-copy", self.temp))
    }

    /// Deletes P, its temporary name or its copy, if an earlier try left that.  If it
    /// can't, that is said, and is no failure of this try's.
    fn drop_old(&self, p: &Path) {
        if !self.host.is_sub(p) {
            return;
        }
        if let Err(e) = self.delete_all(p) {
            self.host.warn(&format!(
                "warning: {}: {}, in the top level of the btrfs, is left of an earlier try and couldn't be deleted ({e})",
                self.path,
                p.strip_prefix(&self.top).unwrap_or(p).display()
            ));
        }
    }

    /// btrfs ARGV; what it prints only if it fails.
    fn btrfs(&self, argv: &[&str]) -> Done<String> {
        let argv = [&["btrfs"], argv].concat();
        match self.host.ask(&argv)? {
            (true, said) => Ok(said),
            (false, said) => {
                let last = said.lines().rfind(|l| !l.trim().is_empty());
                Err(last
                    .unwrap_or("btrfs failed, and doesn't say why")
                    .trim()
                    .into())
            }
        }
    }

    fn read_only(&self, p: &Path, is: bool) -> Done {
        let is = if is { "true" } else { "false" };
        self.btrfs(&["property", "set", "-ts", text_of(p), "ro", is])
            .map(drop)
    }

    fn id_of(&self, p: &Path) -> Done<u64> {
        let said = self.btrfs(&["inspect-internal", "rootid", text_of(p)])?;
        let id = said.trim().parse();
        id.map_err(|_| format!("{}: its ID can't be read: {said}", p.display()))
    }

    fn uuid(&self, p: &Path) -> Done<String> {
        let said = self.btrfs(&["subvolume", "show", text_of(p)])?;
        let mut its = said.lines().filter_map(|l| l.trim().strip_prefix("UUID:"));
        let its = its.next().map(|u| u.trim().to_string());
        its.filter(|u| !u.is_empty())
            .ok_or_else(|| format!("{}: its UUID can't be read", p.display()))
    }

    /// The list in the btrfs, which a late one can't do without.
    fn on_disk(&self) -> Done<State> {
        read_list(&self.top)?.ok_or_else(|| no_list(&self.top))
    }

    /// Whether the subvolume at P is the late snapshot itself, exact.
    fn is_whole_late(&self, p: &Path) -> Done<bool> {
        let its = self.uuid(p)?;
        Ok(self.on_disk()?.whole.get(&its).map(String::as_str) == Some(self.path))
    }

    /// Whether the late snapshot was whole once, and isn't where load had it.
    fn is_deleted(&self) -> Done<bool> {
        let was_whole = self.on_disk()?.whole.values().any(|p| p == self.path);
        Ok(was_whole && !self.is_whole(&self.place())? && !self.is_whole(&self.temp())?)
    }

    /// Whether a subvolume that load didn't make, and that wasn't there when restore
    /// began, is in the late snapshot's place; or load's empty one, with files since.
    fn is_strangers(&self) -> Done<bool> {
        self.is_anothers(|place| !is_empty(place))
    }

    /// The same, where HAS_FILES says what is no empty one any more.
    fn is_anothers(&self, has_files: impl Fn(&Path) -> bool) -> Done<bool> {
        let place = self.place();
        if !self.host.is_sub(&place) || self.is_whole(&place)? {
            return Ok(false);
        }
        let (its, all) = (self.uuid(&place)?, self.on_disk()?);
        Ok(!all.ours.contains(&its) || all.empty.contains(&its) && has_files(&place))
    }

    /// Whether VERB has something to do for the late one.
    fn is_to_do(&self, verb: &str, in_place: bool) -> Done<bool> {
        if self.is_deleted()? {
            if verb == "make" || in_place {
                self.host.say(&format!(
                    "{}: deleted since it was made, so not made again",
                    self.path
                ));
            }
            return Ok(false);
        }
        if verb != "id" && self.is_strangers()? {
            return Err(format!(
                "{}: something else is there, which load didn't make and doesn't touch (a subvolume, or files in the empty one that load left); to have the snapshot, move that away first",
                self.path
            ));
        }
        Ok(true)
    }

    /// Load made the empty subvolume P, and may replace it while it is empty.
    fn own(&self, p: &Path) -> Done {
        let (its, mut all) = (self.uuid(p)?, self.on_disk()?);
        all.begun.remove(&its);
        all.empty.insert(its.clone());
        all.ours.insert(its);
        save(self.host, &self.top, &all)
    }

    /// The late one at P is exact.  Its files are on the disk before the list says so,
    /// and the list before anything puts it in its place.
    fn list_whole(&self, p: &Path) -> Done {
        self.host.sync(&self.top).map_err(of(&self.top))?;
        let (its, old) = (self.uuid(p)?, self.on_disk()?);
        let mut all = old.clone();
        all.whole.insert(its, self.path.to_string());
        save(self.host, &self.top, &all).inspect_err(|_| {
            let _ = old.write(&self.top);
        })
    }

    fn is_listed(&self, p: &Path, list: &str) -> Done<bool> {
        if self.is_late && list == BEGUN {
            return Ok(self.on_disk()?.begun.contains(&self.uuid(p)?));
        }
        let all = fs::read_to_string(self.host.run_dir().join(list)).unwrap_or_default();
        if all.is_empty() {
            return Ok(false);
        }
        let its = self.uuid(p)?;
        Ok(all.lines().any(|u| u == its))
    }

    fn list(&self, p: &Path, list: &str) -> Done {
        use io::Write;
        if self.is_late && list == WHOLE {
            return self.list_whole(p);
        }
        if self.is_late {
            let (its, mut all) = (self.uuid(p)?, self.on_disk()?);
            all.empty.remove(&its);
            all.begun.insert(its);
            return save(self.host, &self.top, &all);
        }
        let its = self.uuid(p)?;
        let file = self.host.run_dir().join(list);
        let mut o = fs::OpenOptions::new();
        let add = o.create(true).append(true).open(&file);
        add.and_then(|mut f| writeln!(f, "{its}"))
            .map_err(of(&file))
    }

    fn is_whole(&self, p: &Path) -> Done<bool> {
        Ok(self.host.is_sub(p)
            && if self.is_late {
                self.is_whole_late(p)?
            } else {
                self.is_listed(p, WHOLE)?
            })
    }

    /// Whether a subvolume with files is at P.
    fn has_files(&self, p: &Path) -> bool {
        self.host.is_sub(p) && !is_empty(p)
    }

    /// Where its steps work: where it is whole; or in its place, if it was found
    /// there with files; or else under its temporary name.
    fn now(&self) -> Done<Option<PathBuf>> {
        let (temp, place) = (self.temp(), self.place());
        Ok(if self.is_whole(&place)? {
            Some(place)
        } else if self.is_whole(&temp)? || !self.has_files(&place) {
            Some(temp).filter(|t| self.host.is_sub(t))
        } else {
            Some(place)
        })
    }

    fn delete(&self, p: &Path) -> Done {
        if p.to_str().is_none() {
            return Err(format!(
                "{}: a subvolume whose name isn't UTF-8",
                p.display()
            ));
        }
        self.btrfs(&["subvolume", "delete", "--commit-after", text_of(p)])
            .map(drop)
    }

    /// The subvolumes nested in P, at any depth, parents first.
    fn nested(&self, p: &Path) -> Done<Vec<PathBuf>> {
        let (mut out, mut todo) = (Vec::new(), vec![p.to_path_buf()]);
        while let Some(dir) = todo.pop() {
            for e in fs::read_dir(&dir).map_err(of(&dir))? {
                let e = e.map_err(of(&dir))?;
                if e.file_type().map_err(of(&e.path()))?.is_dir() {
                    out.extend(Some(e.path()).filter(|d| self.host.is_sub(d)));
                    todo.push(e.path());
                }
            }
        }
        out.sort();
        Ok(out)
    }

    /// Deletes what is nested in P, one of this snapshot's that isn't whole: load
    /// made that too.  But nothing if one of them is a snapshot of its own, and
    /// whole.
    fn delete_nested(&self, p: &Path) -> Done {
        let inner = self.nested(p)?;
        let late = read_list(&self.top)?.unwrap_or_default().whole;
        for d in &inner {
            if self.is_listed(d, WHOLE)? || late.contains_key(&self.uuid(d)?) {
                let its = d.strip_prefix(&self.top).unwrap_or(d);
                return Err(format!("keep {}, in it: that is whole", its.display()));
            }
        }
        if !inner.is_empty() {
            let mut all = [p].into_iter().chain(inner.iter().map(PathBuf::as_path));
            all.try_for_each(|d| self.read_only(d, false))?;
        }
        inner.iter().rev().try_for_each(|d| self.delete(d))
    }

    fn delete_all(&self, p: &Path) -> Done {
        self.delete_nested(p)?;
        self.delete(p)
    }

    /// `Host::clear`, and what that did is said.
    fn clear(&self, p: &Path) -> Done {
        let w = self.host.clear(p)?;
        let done = w.report();
        done.iter()
            .for_each(|l| self.host.say(&format!("{}: {l}", self.path)));
        if w.errors.is_empty() {
            Ok(())
        } else {
            Err(w.errors.join("\n"))
        }
    }

    fn empty(&self, p: &Path) -> Done {
        self.delete_nested(p)?;
        self.clear(p)?;
        let find = ["find", text_of(p), "-xdev", "-mindepth", "1", "-delete"];
        match self.host.ask(&find)? {
            (true, _) if self.is_late => self.own(p),
            (true, _) => Ok(()),
            (false, said) => Err(said.trim().to_string()),
        }
    }

    /// NEW, with the ID ID or a later one: a snapshot of the first of BASES that is
    /// there and has files (the last may have none), or else empty.  Where one
    /// before it took no ID, or the source's IDs have a gap, it takes them up to
    /// its own; not where TAKES_UP says that it needs no ID of its own.
    fn create(&self, name: &str, new: &Path, (id, takes_up): (u64, bool), bases: &[&str]) -> Done {
        let mut its = bases.iter().map(|b| self.top.join(b)).enumerate();
        let is_last = |i: usize| i + 1 == bases.len();
        let base = its.find(|(i, b)| self.host.is_sub(b) && (is_last(*i) || !is_empty(b)));
        if let (Some(first), true) = (bases.first(), base.as_ref().is_none_or(|(i, _)| *i > 0)) {
            let from = base.as_ref().map_or("nothing", |(i, _)| bases[*i]);
            self.host
                .say(&format!("{name}: made from {from}, as {first} isn't there"));
        }
        let (t0, mut taken) = (Instant::now(), 0);
        let got = loop {
            match &base {
                Some((_, b)) => self.btrfs(&["subvolume", "snapshot", text_of(b), text_of(new)]),
                None => self.btrfs(&["subvolume", "create", text_of(new)]),
            }?;
            let got = self.id_of(new)?;
            if got >= id || !takes_up {
                break got;
            }
            self.btrfs(&["subvolume", "delete", text_of(new)])?;
            taken += 1;
        };
        if t0.elapsed() > Duration::from_secs(3) {
            let secs = t0.elapsed().as_secs();
            self.host.say(&format!(
                "{name}: {secs} s to take up the {taken} IDs before its own, {id}"
            ));
        }
        self.told_id(name, got, id);
        Ok(())
    }

    fn told_id(&self, name: &str, got: u64, id: u64) {
        if got != id {
            self.host
                .say(&format!("{name}: ID {got} here, {id} in the plan"));
        }
    }

    /// Whether the btrfs has less room than KEEP; SYNCS: once all is on the disk.
    fn is_low(&self, keep: u64, syncs: bool) -> Done<bool> {
        if syncs {
            self.host.sync(&self.top).map_err(of(&self.top))?;
        }
        Ok(self.host.room(&self.top).is_some_and(|r| r.is_low(keep)))
    }

    /// The first step: NEW_ID is its ID in the plan; something goes `BY_ID`.
    fn make(&self, new_id: u64, by_id: bool, bases: &[&str]) -> Done<u8> {
        let (temp, place) = (self.temp(), self.place());
        if self.is_whole(&place)? || self.is_whole(&temp)? {
            self.host.say(&format!("{}: whole already", self.path));
            return Ok(0);
        }
        let there = self.host.is_sub(&place);
        if self.has_files(&place) {
            self.host.say(&format!(
                "{}: there from an earlier restore, so made exact in its place",
                self.path
            ));
            self.read_only(&place, false)?;
            self.clear(&place)?;
            return Ok(0);
        }
        // The empty one that `aside` left has the ID.
        if there && by_id && self.id_of(&place)? == new_id {
            self.host.say(&format!(
                "{}: its ID {new_id} is needed, so its files are restored into the empty subvolume that has it",
                self.path
            ));
            if self.host.is_sub(&temp) {
                self.delete_all(&temp)?;
            }
            self.read_only(&place, false)?;
            self.rename(&place, &temp)?;
        }
        if self.host.is_sub(&temp) {
            self.read_only(&temp, false)?;
            self.told_id(self.path, self.id_of(&temp)?, new_id);
        } else {
            self.create(self.path, &temp, (new_id, true), bases)?;
        }
        self.clear(&temp)?;
        Ok(0)
    }

    /// Clears the way from HOLDER to REST, and says whether the subvolume can be made
    /// there.  Through a symlink it would be made where that leads, and the exact restore
    /// would put a plain directory at REST.  Under the temporary name what isn't a
    /// directory goes, as it would in that restore.  A snapshot in its place may be whole,
    /// so nothing goes there.  With a symlink on the way its files still come right, but
    /// REST is no subvolume, which is said; with a file there `nest` fails, and says why.
    fn clear_way(&self, holder: &Path, rest: &str) -> Done<bool> {
        let mut at = holder.to_path_buf();
        for part in Path::new(rest) {
            at.push(part);
            // (What isn't there, `nest` makes.)
            let Ok(m) = fs::symlink_metadata(&at) else {
                break;
            };
            if m.is_dir() {
                continue;
            }
            if holder == self.temp() {
                fs::remove_file(&at).map_err(of(&at))?;
            } else if m.is_symlink() {
                self.host.warn(&format!(
                    "warning: {}/{rest}: comes back as a directory, not as a subvolume, as {} is a symlink now",
                    self.path,
                    at.strip_prefix(&self.top).unwrap_or(&at).display()
                ));
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The subvolume at REST in it, with the ID ID, from what BASES have there.
    fn nest(&self, rest: &str, id: u64, bases: &[&str]) -> Done<u8> {
        let holder = match self.now()? {
            Some(h) if !self.is_whole(&h)? => h,
            _ => return Ok(0),
        };
        // (First, as `is_sub` too goes where a symlink on the way leads.)
        if !self.clear_way(&holder, rest)? {
            return Ok(0);
        }
        let new = holder.join(rest);
        if self.host.is_sub(&new) {
            self.read_only(&new, false)?;
        } else {
            // (The empty directory btrfs has there, or what the base had.)
            if fs::symlink_metadata(&new).is_ok_and(|m| m.is_dir()) {
                if holder == self.temp() {
                    fs::remove_dir_all(&new)
                } else {
                    fs::remove_dir(&new)
                }
                .map_err(of(&new))?;
            }
            let above = new.parent().unwrap_or(&holder);
            fs::create_dir_all(above).map_err(of(above))?;
            self.create(&format!("{}/{rest}", self.path), &new, (id, true), bases)?;
        }
        self.clear(&new)?;
        Ok(0)
    }

    /// The step that runs the archiver.  The first restore clones what the live
    /// subvolume has; with `reads_back` a second, cloning nothing, writes what isn't
    /// the backup's: a wrong file may have been cloned, unless the archiver
    /// compares them itself.  Where the backup hasn't got a path (it was left out of
    /// it), the archiver only says so and fails.
    fn fill(&self, f: &Fill<'_>) -> Done<u8> {
        let place = self.place();
        self.drop_old(&self.copy());
        let d = if f.in_place {
            Some(place.clone())
        } else {
            self.now()?
        };
        let Some(d) = d.filter(|d| self.host.is_sub(d)) else {
            if f.in_place {
                return Err(format!(
                    "{}: it isn't there, and only the format stage makes it",
                    self.path
                ));
            }
            return Ok(0);
        };
        if self.is_whole(&d)? {
            self.host.say(&format!("{}: whole already", self.path));
            return Ok(0);
        }
        if d == place {
            if is_empty(&d) {
                self.list(&d, BEGUN)?;
            }
            // (`make` did so for the others.)
            if self.is_late {
                self.read_only(&d, false)?;
            }
            self.clear(&d)?;
        }
        let low = u8::try_from(EXIT_LOW).unwrap_or(1);
        let restore = |from: Option<&str>| {
            let mut a = f.archiver.clone();
            a.extend(["restore", "--numeric-id", "--exact"]);
            a.extend(from.map(|x| ["--clone-from", x]).into_iter().flatten());
            a.extend([f.from, text_of(&d)]);
            let Some(keep) = f.keep_free else {
                return self.host.run(&a);
            };
            let code = self
                .host
                .run_watched(&a, &|syncs| self.is_low(keep, syncs))?;
            if code == Some(0) && self.is_low(keep, true)? {
                return Ok(low);
            }
            Ok(code.unwrap_or(low))
        };
        let code = match &f.live {
            None => restore(None)?,
            Some((at, sub)) => {
                let live = self.top.join(sub);
                let code = restore(Some(&format!("{at}={}", text_of(&live))))?;
                let id = f.from.split_once(':').map_or(f.from, |(id, _)| id);
                if code == 0 && f.reads_back && !self.compares() {
                    // (The first gave the directories their sticky bits.)
                    self.clear(&d)?;
                    restore(None)?
                } else if ![0, low].contains(&code)
                    && self.has(&f.archiver, f.from)
                    && !self.has(&f.archiver, &format!("{id}:{at}"))
                {
                    self.host.say(&format!(
                        "{}: restored without cloning: the backup hasn't got {at}",
                        self.path
                    ));
                    restore(None)?
                } else {
                    code
                }
            }
        };
        if code == 0 {
            self.list(&d, WHOLE)?;
            // What an earlier try kept of it.
            if d == place {
                self.drop_old(&self.temp());
            }
        } else if code == low {
            self.host.warn(&format!(
                "{}: stopped, as less than {} was left free, which the system needs",
                self.path,
                human(f.keep_free.unwrap_or_default())
            ));
        } else if !self.has(&f.archiver, f.from) {
            self.list_absent()?;
            return Ok(u8::try_from(EXIT_NOT_THERE).unwrap_or(1));
        }
        Ok(code)
    }

    /// Its line in `ABSENT`.
    fn as_absent(&self) -> String {
        Value::from(text_of(&self.place())).compact()
    }

    fn list_absent(&self) -> Done {
        use io::Write;
        let file = self.host.run_dir().join(ABSENT);
        let add = fs::OpenOptions::new().create(true).append(true).open(&file);
        add.and_then(|mut f| writeln!(f, "{}", self.as_absent()))
            .map_err(of(&file))
    }

    fn is_absent(&self) -> bool {
        let all = fs::read_to_string(self.host.run_dir().join(ABSENT)).unwrap_or_default();
        all.lines().any(|l| l == self.as_absent())
    }

    /// The files NAMES beside it, which the backup has in FROM.
    fn fetch(&self, from: &str, names: &[&str], archiver: &[&str]) -> Done<u8> {
        let place = self.place();
        let above = place.parent().unwrap_or(&self.top);
        fs::create_dir_all(above).map_err(of(above))?;
        let times = Times::of(above);
        for name in names {
            let hidden = above.join(format!("{HIDDEN}{name}"));
            if is_there(&above.join(name)) {
                continue;
            }
            // (One that is there may be cut short.)
            if is_there(&hidden) {
                fs::remove_file(&hidden).map_err(of(&hidden))?;
            }
            let from = format!("{from}/{name}");
            if !self.has(archiver, &from) {
                continue;
            }
            // (Where nothing is, the archiver takes the name for a directory's.)
            fs::File::create(&hidden).map_err(of(&hidden))?;
            let to = [&from, text_of(&hidden)];
            let restore = [archiver, &["restore", "--numeric-id"], &to].concat();
            let code = self.host.run(&restore)?;
            if code != 0 {
                fs::remove_file(&hidden).map_err(of(&hidden))?;
                times.put_back()?;
                return Ok(code);
            }
        }
        times.put_back()?;
        self.host.sync(&self.top).map_err(of(&self.top))?;
        Ok(0)
    }

    /// Whether the archiver compares what a source file holds with the backup's
    /// blobs before it clones it, by a word of its `restore --help`, which the
    /// stage has just written.  Up to rustic-bko 0.12.0+backotter.11 it
    /// goes by the path and the size, so that a file of another version gave the
    /// restored one its contents, with exit status 0 (docs/design/btrfs-snapshots.md,
    /// "The wrong clone source").
    fn compares(&self) -> bool {
        let help = fs::read_to_string(self.host.run_dir().join("restore.help"));
        let is_it = |w: &str| w == "compared";
        help.is_ok_and(|h| h.split(|c: char| !c.is_alphanumeric()).any(is_it))
    }

    /// Whether the backup has AT; in doubt it has.
    fn has(&self, archiver: &[&str], at: &str) -> bool {
        let argv = [archiver, &["ls", at]].concat();
        let Ok((false, said)) = self.host.ask(&argv) else {
            return true;
        };
        let named = said.split_once("path ");
        !(said.contains("not found in tree")
            || named.is_some_and(|(_, x)| x.contains(": not found")))
    }

    /// FROM as TO, in place of an empty subvolume or directory.  What holds them
    /// keeps its times.
    fn rename(&self, from: &Path, to: &Path) -> Done {
        if self.has_files(to) {
            return Err(format!("{} has files", to.display()));
        }
        let above = to.parent().unwrap_or(&self.top);
        fs::create_dir_all(above).map_err(of(above))?;
        let its_old = from.parent().unwrap_or(&self.top);
        let times = [Times::of(above), Times::of(its_old)];
        if self.host.is_sub(to) {
            // (Its times at once, and no commit before them: a power cut would keep the
            // new ones.)
            self.btrfs(&["subvolume", "delete", text_of(to)])?;
            times[0].put_back()?;
        }
        let mut done = self.host.rename(from, to);
        if done
            .as_ref()
            .is_err_and(|e| no_space(&e.to_string()).is_some())
        {
            // What was deleted gives its room back.
            let _ = self.btrfs(&["filesystem", "sync", text_of(&self.top)]);
            done = self.host.rename(from, to);
        }
        done.map_err(of(from))?;
        times.into_iter().try_for_each(Times::put_back)
    }

    /// IS_DATE: `--date`.
    fn put_in_place(&self, is_date: bool) -> Done<u8> {
        let (temp, place) = (self.temp(), self.place());
        if self.host.is_sub(&temp) && !self.is_whole(&place)? {
            if !self.is_whole(&temp)? {
                return Err(format!("{} isn't whole", self.path));
            }
            self.rename(&temp, &place)?;
        }
        // DECISION(timeshift-read-only-until-listed): a part of a Timeshift snapshot is read-only
        // from its place in the btrfs on until the snapshot is listed (`show_date`), as Timeshift
        // deletes one without its info.json, and can't delete a read-only one. Not if the system
        // starts from a part of it: that has its info.json at once. Alternative: note in the list
        // which were shown, and make the others again. Default, not asked.
        let has_record = || {
            let names = beside(self.path).split_whitespace();
            let mut names = names.flat_map(|n| [n.to_string(), format!("{HIDDEN}{n}")]);
            names.any(|n| is_there(&place.with_file_name(n)))
        };
        if is_date && has_record() && self.is_whole(&place)? {
            self.read_only(&place, true)?;
        }
        Ok(0)
    }

    /// An empty subvolume in its place, with ID (`create`).
    fn leave_empty(&self, id: (u64, bool)) -> Done {
        let place = self.place();
        let above = place.parent().unwrap_or(&self.top);
        fs::create_dir_all(above).map_err(of(above))?;
        let times = Times::of(above);
        if fs::symlink_metadata(&place).is_ok() {
            fs::remove_dir(&place).map_err(of(&place))?;
            times.put_back()?;
        }
        if self.is_late {
            // (In its place only once it is on the list, or it would be a stranger's.)
            let new = self.copy();
            self.create(self.path, &new, id, &[])?;
            self.own(&new)?;
            self.host.rename(&new, &place).map_err(of(&new))?;
        } else {
            self.create(self.path, &place, id, &[])?;
        }
        times.put_back()
    }

    /// Empties D, which isn't whole: its contents are read-only under the temporary
    /// name then, but where there is no room, or the backup hasn't got it.
    fn empty_out(&self, d: &Path, left: &mut Left) {
        let (copy, temp, place) = (self.copy(), self.temp(), self.place());
        if self.host.state().is_none() {
            let new = ["subvolume", "snapshot", "-r", text_of(d), text_of(&copy)];
            if let Err(e) = self.btrfs(&new) {
                left.wrong.push(format!(
                    "what could be restored of it couldn't be kept ({e})"
                ));
            }
        }
        let emptied = self.empty(d).and_then(|()| {
            if d == place {
                return Ok(());
            }
            self.rename(d, &place)
        });
        if let Err(e) = emptied {
            left.wrong.push(format!(
                "what is in {} is NOT complete and must be deleted ({e})",
                d.strip_prefix(&self.top).unwrap_or(d).display()
            ));
        }
        if self.host.is_sub(&copy) && !(self.host.is_sub(&temp) && self.delete_all(&temp).is_err())
        {
            let _ = self.host.rename(&copy, &temp);
        }
        left.kept = self.host.is_sub(&temp).then(|| self.temp.clone());
    }

    /// Gives back the room of what load made of it, if that isn't whole, and makes
    /// nothing.  Where something goes `BY_ID`, or `format` made it in its place, what
    /// has the ID stays, empty.
    fn free(&self, by_id: bool) -> Done<u8> {
        let (temp, place) = (self.temp(), self.place());
        let is_there = |p: &Path| self.host.is_sub(p);
        let is_begun = is_there(&place) && self.is_listed(&place, BEGUN)?;
        for d in [&temp, &place].into_iter().filter(|d| is_there(d)) {
            if self.is_whole(d)? || d == &place && !is_begun {
                if is_empty(d) {
                    continue;
                }
                self.host
                    .say(&format!("{}: it stays, as it may be whole", self.path));
                return Ok(0);
            }
            if by_id || d == &place {
                self.empty(d)?;
            } else {
                self.delete_all(d)?;
            }
        }
        self.cleaned();
        Ok(0)
    }

    /// Waits until the room of what was deleted is there.  (The last of it comes with the
    /// commit after the cleaning.)
    fn cleaned(&self) {
        for verb in ["filesystem", "subvolume", "filesystem"] {
            let _ = self.btrfs(&[verb, "sync", text_of(&self.top)]);
        }
    }

    fn aside(&self, a: &Aside<'_>) -> Done<Left> {
        let (temp, place) = (self.temp(), self.place());
        let (is_sub, drops) = (|p: &Path| self.host.is_sub(p), self.host.state().is_some());
        let mut left = Left::default();
        self.drop_old(&self.copy());
        let above = place.parent().unwrap_or(&self.top).to_path_buf();
        let times = Times::of(&above);
        if self.is_whole(&temp)? {
            left.kept = Some(self.temp.clone());
            left.is_whole = true;
        } else if is_sub(&temp) && a.stays && !is_sub(&place) {
            self.empty_out(&temp, &mut left);
        } else if is_sub(&temp) && drops {
            // DECISION(failed-snapshot-kept): a snapshot that failed for want of room is deleted;
            // one that failed otherwise is kept under its temporary name. Alternative: always
            // delete it. User, 2026-12-25.
            if let Err(e) = self.delete_all(&temp) {
                left.wrong.push(format!(
                    "{}, in the top level of the btrfs, is NOT complete and must be deleted ({e})",
                    self.temp
                ));
            }
        } else if is_sub(&temp) {
            self.read_only(&temp, true)?;
            left.kept = Some(self.temp.clone());
        }
        if self.is_late && self.is_strangers()? {
            self.cleaned();
            return Ok(left);
        }
        if self.has_files(&place) {
            if self.is_listed(&place, BEGUN)? && !self.is_whole(&place)? {
                self.empty_out(&place, &mut left);
            } else if a.is_ro {
                self.read_only(&place, true)?;
            }
        } else if self.is_late && is_sub(&place) {
            // (Nothing came into it.)
            if let Err(e) = self.own(&place) {
                left.wrong.push(format!(
                    "keep no files in it: a later try deletes them ({e})"
                ));
            }
        }
        if a.stays && !is_sub(&place) {
            // (No IDs are taken up for one that nothing goes by.)
            if let Err(e) = self.leave_empty((a.new_id, a.by_id)) {
                left.wrong.push(format!(
                    "not even an empty subvolume could be made in its place ({e})"
                ));
            }
        } else if !is_sub(&place) && place.is_dir() {
            // (The main restore's directory.)
            if let Err(e) = fs::remove_dir(&place) {
                left.wrong.push(format!("its place isn't empty ({e})"));
            }
        }
        left.is_empty = is_sub(&place) && is_empty(&place);
        left.is_old = is_sub(&place) && !left.is_empty;
        self.tidy(a, &above, &mut left);
        times.put_back()?;
        self.cleaned();
        Ok(left)
    }

    /// The files beside it, in ABOVE, by which snapper or Timeshift lists it, go;
    /// but not while they tell of another that is there or to come.  (Timeshift
    /// has one for the @ and the @home of a snapshot, restores those of the two
    /// that it finds, and deletes all there is of a snapshot without that file
    /// when it next makes one: `SnapshotRepo.remove_invalid`.)
    fn tidy(&self, a: &Aside<'_>, above: &Path, left: &mut Left) {
        let is_absent = self.host.state().as_deref() == Some(NOT_THERE);
        if a.is_date {
            if !is_absent {
                self.hide(a, above, left);
                self.hold(&a.others, left);
            } else if left.is_old {
                // (An earlier restore's: it goes by the record.)
            } else if a.others.iter().all(|(p, _)| p.is_absent()) {
                self.delete_beside(a, above, left);
            } else {
                // (Or else `hide` does it, for the one that failed.)
                let is_settled = |(p, _): &Part<'_>| p.is_settled().unwrap_or(false);
                let mut names = a.beside.iter();
                left.is_listed = a.others.iter().all(is_settled)
                    && names.any(|name| is_there(&above.join(name)));
            }
            return;
        }
        if left.is_old || left.is_whole {
            return;
        }
        let is_there = |s: &&str| self.has_files(&self.top.join(s));
        if !a.later.is_empty() || a.siblings.iter().any(is_there) {
            left.is_listed = !a.beside.is_empty();
            return;
        }
        // (What the backup hasn't got is never made, so its files go for good.)
        if self.is_late && !is_absent {
            self.hide(a, above, left);
        } else {
            self.delete_beside(a, above, left);
        }
    }

    /// The files beside it, in ABOVE, are `HIDDEN`.
    fn hide(&self, a: &Aside<'_>, above: &Path, left: &mut Left) {
        left.is_hidden = true;
        for name in &a.beside {
            let hidden = above.join(format!("{HIDDEN}{name}"));
            if let Err(e) = self.rename_new(&above.join(name), &hidden) {
                left.wrong
                    .push(format!("{name} beside it couldn't be renamed ({e})"));
            } else if hidden.exists() {
                left.gone.push((*name).to_string());
            }
        }
    }

    /// What is there of its Timeshift snapshot is read-only, with no record beside it now:
    /// its OTHERS, and what an earlier restore left in its own place.
    fn hold(&self, others: &[Part<'_>], left: &mut Left) {
        if left.gone.is_empty() {
            return;
        }
        let own = left.is_old.then_some(self);
        let whole = others.iter().map(|(p, _)| p);
        let whole = whole.filter(|p| p.is_whole(&p.place()).unwrap_or(false));
        for p in own.into_iter().chain(whole) {
            if let Err(e) = p.read_only(&p.place(), true) {
                left.wrong.push(format!(
                    "{} couldn't be made read-only ({e}), so Timeshift may delete it",
                    p.path
                ));
            } else if p.path != self.path {
                left.held.push(p.path.to_string());
            }
        }
    }

    fn delete_beside(&self, a: &Aside<'_>, above: &Path, left: &mut Left) {
        for name in &a.beside {
            // (An earlier try may have renamed it.)
            let hidden = self.is_late.then(|| format!("{HIDDEN}{name}"));
            for file in [Some((*name).to_string()), hidden].into_iter().flatten() {
                match fs::remove_file(above.join(&file)) {
                    Ok(()) => left.gone.push((*name).to_string()),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => left
                        .wrong
                        .push(format!("{file} beside it couldn't be deleted ({e})")),
                }
            }
        }
    }

    /// FROM as TO, if it is there, and nothing is at TO.
    fn rename_new(&self, from: &Path, to: &Path) -> Done {
        if !is_there(from) {
            return Ok(());
        }
        if is_there(to) {
            return Err(format!("{} is there already", to.display()));
        }
        self.host.rename(from, to).map_err(of(from))
    }

    /// The files BESIDE it, which `tidy` renamed or `fetch` made, get their names.
    fn show(&self, beside: &[&str]) -> Done {
        // (The list of the live ones is gone after a restart.)
        if self.is_late && !self.is_whole(&self.place())? {
            return Err(format!("{} isn't whole", self.path));
        }
        self.show_beside(beside)
    }

    /// Nothing more comes of it in this run, or it is there.
    fn is_settled(&self) -> Done<bool> {
        Ok(self.is_whole(&self.place())? || self.is_deleted()? || self.is_absent())
    }

    /// The same for a Timeshift snapshot, once all its PARTS that the backup has are in
    /// their places (but what was deleted since): then those are writable again that the
    /// source had so.  Until then nothing is done: what it lacks is named elsewhere.
    fn show_date(&self, beside: &[&str], parts: &[Part<'_>]) -> Done {
        // DECISION(timeshift-date-listed-last): a Timeshift snapshot gets its info.json, by which
        // Timeshift lists it, once all its subvolumes that the backup has are whole and in their
        // places. Alternative: with the first of them, but to restore one without its @ or @home
        // moves the system's away. Default, not asked.
        for (p, _) in parts {
            if !p.is_settled()? {
                return Ok(());
            }
        }
        let mut whole = Vec::new();
        for (p, is_rw) in parts {
            if p.is_whole(&p.place())? {
                whole.push((p, *is_rw));
            }
        }
        if whole.is_empty() {
            return Ok(());
        }
        self.show_beside(beside)?;
        let mut writable = whole.iter().filter(|(_, is_rw)| *is_rw);
        writable.try_for_each(|(p, _)| p.read_only(&p.place(), false))
    }

    fn show_beside(&self, beside: &[&str]) -> Done {
        let place = self.place();
        let above = place.parent().unwrap_or(&self.top);
        let times = Times::of(above);
        let done = beside.iter().try_for_each(|name| {
            self.rename_new(&above.join(format!("{HIDDEN}{name}")), &above.join(name))
        });
        done.and(times.put_back())
    }

    /// Whether it has ID, by which WHAT goes; FSTAB: `by_name`'s.
    fn has_id(&self, id: u64, what: &str, fstab: Option<&str>) -> Done {
        let place = self.place();
        let its = match self.host.is_sub(&place) {
            true => Some(self.id_of(&place)?),
            false => None,
        };
        if its == Some(id) {
            return Ok(());
        }
        let its = its.map_or("it isn't there".into(), |i| {
            format!("it has the ID {i} here")
        });
        let wanted = id.to_string();
        let resolve = [
            "inspect-internal",
            "subvolid-resolve",
            &wanted,
            text_of(&self.top),
        ];
        let now = match self.btrfs(&resolve) {
            Ok(other) => format!("would mount {}, the wrong one", other.trim()),
            Err(_) => "finds nothing to mount".into(),
        };
        Err(format!(
            "{its}, and {what} goes by the ID {id}: that {now}; {}",
            by_name(self.path, id, fstab)
        ))
    }

    /// Whether what fstab mounts at LINE is there; ID is its ID in the plan.
    fn ensure(&self, id: u64, line: &str) -> Done {
        if self.host.is_sub(&self.place()) {
            return Ok(());
        }
        self.host
            .say(&format!("{}: made empty, for fstab's line", self.path));
        self.leave_empty((id, true)).map_err(|e| {
            format!(
                "fstab mounts the btrfs subvolume {} at {line}, without nofail, and not even an empty one could be made: the system would stop as it starts: {e}",
                self.path
            )
        })
    }
}

/// What `fill` fills it from.
struct Fill<'a> {
    /// The snapshot is one that keeps its place (`shared::Plan::filled`).
    in_place: bool,
    /// Where the backup has its files, `SNAPSHOT:PATH`.
    from: &'a str,
    /// What it may clone from: where the backup has the live subvolume, and that
    /// one's path.
    live: Option<(&'a str, &'a str)>,
    reads_back: bool,
    /// So many bytes stay free on the btrfs.
    keep_free: Option<u64>,
    archiver: Vec<&'a str>,
}

/// What `aside` has to know of it.
struct Aside<'a> {
    new_id: u64,
    /// Something goes by its ID.
    by_id: bool,
    /// A subvolume stays in its place, empty: something mounts it, or it
    /// is the live system's.
    stays: bool,
    is_ro: bool,
    /// The files beside it that tell a tool that it is there; the others they tell
    /// of; and those of them that are made after it.
    beside: Vec<&'a str>,
    siblings: Vec<&'a str>,
    later: Vec<&'a str>,
    /// `--date`; then, in place of those: its other parts.
    is_date: bool,
    others: Vec<Part<'a>>,
}

/// What to do where something can't go by the ID ID of the subvolume PATH: at once, if
/// it is a line of FSTAB that stops the start.
pub fn by_name(path: &str, id: u64, fstab: Option<&str>) -> String {
    let put = format!("put subvol={path}");
    let Some(file) = fstab else {
        return format!("in the restored system, {put} there, in place of subvolid={id}");
    };
    format!(
        "{BEFORE_RESTART}, {put} in place of subvolid={id} in {file}, or the system stops as it starts; if that file isn't there any more, run load again with --only open (where the disks are encrypted, or hold LVM, RAID or a pool) and --only mount, change it, and run --only close"
    )
}

type Flags<'a> = Vec<(&'a str, &'a str)>;

/// ARGS' flags, those that take a value with it, as they come; and what is after `RUN`.
fn flags(args: &[String]) -> Done<(Flags<'_>, &[String])> {
    let mut out = Vec::new();
    let mut rest = args.iter();
    while let Some(f) = rest.next().map(String::as_str) {
        let value = match f {
            super::shtools::RUN => break,
            "--in-place" | "--read-back" | "--by-id" | "--stays" | "--ro" | "--late" | "--date" => {
                ""
            }
            "--new-id" | "--unfinished" | "--base" | "--from" | "--clone-at" | "--clone-from"
            | "--beside" | "--sibling" | "--later" | "--part" | "--rw" | "--fstab"
            | "--keep-free" | "--sub" | "--leave" => {
                rest.next().ok_or_else(|| format!("{f} needs a value"))?
            }
            _ => return Err(format!("unknown option {f}")),
        };
        out.push((f, value));
    }
    Ok((out, rest.as_slice()))
}

/// An error if TOP, where the plan mounts the btrfs whose UUID is its name, isn't on
/// that: nothing is mounted there, or something else.  (Any other name says nothing.)
fn is_its_btrfs(top: &Path, host: &dyn Host) -> Done {
    let name = top.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let is_uuid = name.len() == 36 && name.split('-').map(str::len).eq([8, 4, 4, 4, 12]);
    let is_it = |u: &String| u.eq_ignore_ascii_case(name);
    let is_on = || host.fs_uuids(top).is_ok_and(|all| all.iter().any(is_it));
    if is_uuid && !is_on() {
        return Err(format!(
            "{}: the btrfs {name} isn't mounted there",
            top.display()
        ));
    }
    Ok(())
}

fn no_list(top: &Path) -> String {
    let at = top.join(state::NAME);
    format!("{}: the restore made no such list", at.display())
}

fn read_list(top: &Path) -> Done<Option<State>> {
    State::read(top).map_err(of(&top.join(state::NAME)))
}

/// Whether all of the btrfs at TOP is made, and its list gone (`ENDED`).
fn has_ended(host: &dyn Host, top: &Path) -> Done<bool> {
    let all = fs::read_to_string(host.run_dir().join(ENDED)).unwrap_or_default();
    Ok(read_list(top)?.is_none() && all.lines().any(|t| Path::new(t) == top))
}

/// LIST is on the disks of the btrfs at TOP.
fn save(host: &dyn Host, top: &Path, list: &State) -> Done {
    let done = list.write(top).and_then(|()| host.sync(top));
    done.map_err(of(&top.join(state::NAME)))
}

/// The list for a restore of BACKUP that begins on the btrfs at TOP, where the late
/// snapshots' places are PATHS.  What an earlier restore of the same backup made whole
/// stays so, but not once the system was complete: it may have been used since.  RECORDS:
/// the files beside snapshots that `fetch` restores, which leaves one that is there.  REST:
/// the subvolumes that `rest` fills, where that comes too.
fn begin(
    host: &dyn Host,
    top: &Path,
    backup: &str,
    paths: &[String],
    records: &[&str],
    rest: Option<&[&str]>,
) -> Done {
    let old = read_list(top).unwrap_or_else(|e| {
        host.warn(&format!("warning: {e}; so a new one is made"));
        None
    });
    let old = old.unwrap_or_default();
    let is_known = snapid::is_id(backup.split(':').next().unwrap_or_default());
    let stays = is_known && !old.booted && !snapid::differ(&old.backup, backup);
    let mut new = State {
        backup: backup.into(),
        has_rest: rest.is_some(),
        ..State::default()
    };
    let _ = fs::remove_file(host.run_dir().join(ABSENT));
    let rest = rest.unwrap_or_default();
    let late = paths.iter().map(|p| (p.as_str(), false));
    for (path, is_rest) in late.chain(rest.iter().map(|p| (*p, true))) {
        let s = Snap {
            host,
            top: top.into(),
            path,
            temp: String::new(),
            is_late: true,
        };
        let place = s.place();
        // (The main restore brings them back, or `fetch`.)
        for name in beside(path).split_whitespace() {
            let _ = fs::remove_file(place.with_file_name(format!("{HIDDEN}{name}")));
        }
        if !host.is_sub(&place) {
            continue;
        }
        let its = s.uuid(&place)?;
        if stays && old.whole.get(&its).is_some_and(|p| p == path) {
            new.whole.insert(its, path.to_string());
            continue;
        }
        // (One that was whole had files: those of its user since, maybe.)
        if old.begun.contains(&its) && !old.whole.contains_key(&its) {
            new.begun.insert(its.clone());
        }
        // (Files that come into it before `rest` runs are somebody else's.)
        if is_rest && !rest::has_files(host, &place, &[]) {
            new.empty.insert(its.clone());
        }
        new.ours.insert(its);
    }
    for record in records {
        let record = top.join(record);
        let dir = record.parent();
        // (That of a whole one is this backup's.)
        if new.whole.values().any(|p| top.join(p).parent() == dir) {
            continue;
        }
        let times = Times::of(dir.unwrap_or(top));
        match fs::remove_file(&record) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                host.warn(&format!("warning: {}: {e}", record.display()));
            }
            _ => times.put_back()?,
        }
    }
    let is_whole = |p: &&str| new.whole.values().any(|w| w == p);
    new.top = new.has_rest && stays && old.top && rest.iter().all(is_whole);
    save(host, top, &new)
}

/// The live system is complete: the lists at TOPS say so, if all can.  (Where one can't
/// be written after another was, they differ, and after a restart status takes none at
/// its word.  To take the word back would be worse: a restore could go over a system
/// that is complete, and in use since.)
fn booted(host: &dyn Host, tops: &[&Path]) -> Done {
    let (mut lists, mut gone, mut is_told) = (Vec::new(), Vec::new(), false);
    let marker = boot_marker();
    let marker = Path::new(&marker).file_name().unwrap_or_default();
    let has_ended = host.run_dir().join(marker).exists();
    for top in tops {
        let Some(mut list) = read_list(top)? else {
            gone.push(*top);
            continue;
        };
        if let Some(now) = host.backup().filter(|b| snapid::differ(&list.backup, b)) {
            return Err(format!(
                "{}: it is of the restore of another backup, {}, not {now}",
                top.join(state::NAME).display(),
                list.backup
            ));
        }
        if !list.booted && !has_ended {
            return Err("the boot stage hasn't ended well: run that first".into());
        }
        is_told |= list.booted;
        if let Some(t) = list.changed.filter(|_| list.booted) {
            // (A stop or a power cut in this stage left another.)
            let set = fs::File::open(top).and_then(|f| f.set_modified(t));
            set.map_err(of(top))?;
        } else if !list.booted {
            list.booted = true;
            list.changed = fs::metadata(top).and_then(|m| m.modified()).ok();
            lists.push((top, list));
        }
    }
    // (After a restart one may be gone: close, which was cut off, deletes them one by one
    // once every snapshot is made.)
    if let Some(top) = gone.first().filter(|_| has_ended || !is_told) {
        return Err(no_list(top));
    }
    let gone: String = gone.iter().map(|t| format!("{}\n", t.display())).collect();
    let file = host.run_dir().join(ENDED);
    fs::write(&file, gone).map_err(of(&file))?;
    lists
        .iter()
        .try_for_each(|(top, list)| save(host, top, list))
}

/// VERB, one that is for the lists of the btrfs's at TOPS.
fn all_lists(verb: &str, host: &dyn Host, tops: &[&Path]) -> Done {
    for top in tops {
        is_its_btrfs(top, host)?;
    }
    if verb == "list-booted" {
        return booted(host, tops);
    }
    let is_done = host.run_dir().join(state::DONE).exists();
    // Each of them, whatever becomes of the others.
    let wrong = tops.iter().map(|top| match verb {
        "list-end" if is_done => State::delete(top).map_err(of(&top.join(state::NAME))),
        "list-boot" => match read_list(top)? {
            Some(list) if list.booted => {
                let booted = false;
                save(host, top, &State { booted, ..list })
            }
            _ => Ok(()),
        },
        _ => Ok(()),
    });
    let wrong: Vec<String> = wrong.filter_map(Result::err).collect();
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

/// ARGS, after the verb's word, done on HOST: the exit status.
pub(crate) fn run(args: &[String], host: &dyn Host) -> u8 {
    match steps(args, host) {
        Ok(code) => code,
        Err(e) => {
            host.warn(&e);
            1
        }
    }
}

fn steps(args: &[String], host: &dyn Host) -> Done<u8> {
    let [verb, top, rest @ ..] = args else {
        return Err(format!("bko-holt {VERB}: no VERB and TOP"));
    };
    let number = |id: &str| -> Done<u64> {
        id.parse()
            .map_err(|_| format!("bko-holt {VERB}: {id}: no ID"))
    };
    let snap = |path, temp: String| Snap {
        host,
        top: top.into(),
        path,
        temp,
        is_late: false,
    };
    if ["list-boot", "list-booted", "list-end"].contains(&verb.as_str()) {
        let tops: Vec<&Path> = args[1..].iter().map(Path::new).collect();
        return all_lists(verb, host, &tops).map(|()| 0);
    }
    is_its_btrfs(Path::new(top), host)?;
    if verb == "list-begin" {
        // (The options come first, as a subvolume may be called like one.)
        let (mut args, mut records) = (rest.iter(), Vec::new());
        let (mut has_rest, mut subs) = (false, Vec::new());
        let backup = loop {
            match args.next().map(String::as_str) {
                Some("--record") => records.extend(args.next().map(String::as_str)),
                Some("--rest") => has_rest = true,
                Some("--sub") => subs.extend(args.next().map(String::as_str)),
                Some(backup) => break backup,
                None => return Err(format!("bko-holt {VERB} {verb}: no BACKUP")),
            }
        };
        // (By hand there is only what the plan has.)
        let backup = host.backup().unwrap_or_else(|| backup.to_string());
        let (late, rest) = (args.as_slice(), has_rest.then_some(&subs[..]));
        return begin(host, Path::new(top), &backup, late, &records, rest).map(|()| 0);
    }
    if verb == "rest" {
        let is_over = has_ended(host, Path::new(top))?;
        return if is_over {
            Ok(0)
        } else {
            rest::run(host, Path::new(top), rest)
        };
    }
    if verb == "if-ours" {
        // A command for a subvolume of the rest: not where that was deleted since, or is
        // somebody else's.
        let [path, run, command @ ..] = rest else {
            return Err(format!(
                "bko-holt {VERB} {verb}: no PATH and {}",
                super::shtools::RUN
            ));
        };
        let s = Snap {
            is_late: true,
            ..snap(path, String::new())
        };
        let has_files = |place: &Path| rest::has_files(host, place, &[]);
        let is_there = run == super::shtools::RUN && host.is_sub(&s.place());
        if !is_there || has_ended(host, &s.top)? || s.is_anothers(has_files)? {
            return Ok(0);
        }
        return host.run(&command.iter().map(String::as_str).collect::<Vec<_>>());
    }
    if verb == "ensure" {
        // Each of them, whatever becomes of the others.
        let wrong = rest.chunks(3).map(|x| match x {
            [path, id, line] => snap(path, String::new()).ensure(number(id)?, line),
            _ => Err(format!("bko-holt {VERB} ensure: PATH ID WHERE for each")),
        });
        let wrong: Vec<String> = wrong.filter_map(Result::err).collect();
        return if wrong.is_empty() {
            Ok(0)
        } else {
            Err(wrong.join("\n"))
        };
    }
    let [path, id, rest @ ..] = rest else {
        return Err(format!("bko-holt {VERB} {verb}: no PATH and ID"));
    };
    let (inner, rest) = match rest {
        [inner, rest @ ..] if verb == "nest" || verb == "id" => (inner.as_str(), rest),
        _ => ("", rest),
    };
    let (flags, archiver) = flags(rest)?;
    let all = |f: &str| -> Vec<&str> {
        flags
            .iter()
            .filter(|(k, _)| *k == f)
            .map(|(_, v)| *v)
            .collect()
    };
    let one = |f: &str| all(f).first().copied();
    let is = |f: &str| one(f).is_some();
    let new_id = number(one("--new-id").unwrap_or(id))?;
    let prefix = one("--unfinished").unwrap_or(UNFINISHED);
    let s = Snap {
        is_late: is("--late"),
        ..snap(path, unfinished(prefix, number(id)?))
    };
    // What has the temporary name may be deleted, or renamed.
    if [s.temp(), s.copy()]
        .iter()
        .any(|p| s.place().starts_with(p))
    {
        return Err(format!(
            "{path}: a name that load gives a snapshot that isn't whole"
        ));
    }
    if s.is_late && has_ended(host, &s.top)? {
        return Ok(0);
    }
    let mut parts: Vec<Part<'_>> = Vec::new();
    for (flag, part) in flags.iter().filter(|(f, _)| ["--part", "--rw"].contains(f)) {
        let (id, path) = part
            .split_once(':')
            .ok_or_else(|| format!("{flag} needs ID:PATH"))?;
        let part = Snap {
            is_late: true,
            ..snap(path, unfinished(prefix, number(id)?))
        };
        parts.push((part, *flag == "--rw"));
    }
    if verb == "beside" && !parts.is_empty() {
        return s.show_date(&all("--beside"), &parts).map(|()| 0);
    }
    if s.is_late && verb != "aside" && !s.is_to_do(verb, is("--in-place"))? {
        return Ok(0);
    }
    match verb.as_str() {
        // (The system starts from it, and the backup hasn't got it, or it was deleted since.)
        "fetch" | "beside" if !s.is_late && !s.has_files(&s.place()) => Ok(0),
        "beside" => s.show(&all("--beside")).map(|()| 0),
        "make" => s.make(new_id, is("--by-id"), &all("--base")),
        "nest" => s.nest(inner, new_id, &all("--base")),
        "fill" => s.fill(&Fill {
            in_place: is("--in-place"),
            from: one("--from").ok_or("fill: no --from")?,
            live: one("--clone-at").zip(one("--clone-from")),
            reads_back: is("--read-back"),
            keep_free: one("--keep-free").map(number).transpose()?,
            archiver: archiver.iter().map(String::as_str).collect(),
        }),
        "fetch" => {
            let from = one("--from").ok_or("fetch: no --from")?;
            let archiver: Vec<&str> = archiver.iter().map(String::as_str).collect();
            s.fetch(from, &all("--beside"), &archiver)
        }
        "place" => s.put_in_place(is("--date")),
        "if-whole" if !s.is_whole(&s.place())? => Ok(0),
        "if-whole" => host.run(&archiver.iter().map(String::as_str).collect::<Vec<_>>()),
        "id" => s.has_id(new_id, inner, one("--fstab")).map(|()| 0),
        "aside" if host.state().as_deref() == Some(DROP) => s.free(is("--by-id")),
        "aside" => {
            let left = s.aside(&Aside {
                new_id,
                by_id: is("--by-id"),
                stays: is("--stays"),
                is_ro: is("--ro"),
                beside: all("--beside"),
                siblings: all("--sibling"),
                later: all("--later"),
                is_date: is("--date"),
                others: parts,
            })?;
            left.wrong
                .iter()
                .for_each(|w| host.warn(&format!("{path}: {w}")));
            let file = host.run_dir().join(LEFT);
            fs::write(&file, left.json().compact()).map_err(of(&file))?;
            Ok(0)
        }
        _ => Err(format!("bko-holt {VERB}: unknown verb {verb}")),
    }
}

/// `bko-holt btrfs-snapshot ARGS`.
pub fn main(args: &[String]) -> u8 {
    run(args, &Real)
}
