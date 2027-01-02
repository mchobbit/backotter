//! `bko-holt stick-backup`: FreeBSD's rescue stick backs the PC up to its own
//! partition 4 (docs/design/freebsd-stick-backup.md, section 7).  The Linux
//! stick's program is bko-stick-backup; both keep the promises of
//! docs/design/stick-promises.md, whose numbers (W3, N9) are used here.
//!
//! This file is the run itself, in the one order that keeps them: every look
//! and every refusal, then the confirm screen, then the typed YES, and only
//! then the first write to the stick.  What it does to the PC, the stick and
//! the person goes through `Pc` (`real.rs`), so the tests run all of it with a
//! made-up one, and another BSD can have its own.

mod archive;
mod real;
mod room;
mod screen;
#[cfg(test)]
mod tests;

use super::slice4::{Free, NAME, WIPE_FLAG, type_this};
use crate::backupstore::snaps::Snapshot;
use crate::backupstore::{self as store, Excluded, LastRun, Machine, snaps, system};
use crate::json::{Obj, Value};
use crate::sys::Sys;
use archive::Unread;
use room::{Adds, Folder};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const USAGE: &str = "Usage: bko-stick-backup [--dry-run] [--exclude FOLDER]...
                        [--leave-empty PARTITION]... [--leave-out VOLUME]...
                        [--try-anyway] [--accept-unconfirmed]
                        [--wipe-old-backups] [--password-file FILE]
                        [--poweroff]
       (the same as: bko-holt stick-backup ...; as root, on FreeBSD's rescue stick)

Backs this PC up to the stick it was started from: a FreeBSD, GhostBSD or
HardenedBSD system on UFS or ZFS, not encrypted.  The first run adds a fourth
partition to the stick; later runs add to the backups on it.  Nothing is ever
written to the PC's own disks, and nothing to the stick before you type YES.

  --dry-run        makes every check, says what it would do, and writes nothing
  --exclude FOLDER leaves out what is in FOLDER (the folder itself is saved)
  --leave-empty PARTITION
                   goes on without a partition (/dev/ada0p5) that it can't
                   save: a restore makes it again, empty
  --leave-out VOLUME
                   says that you know that the content of the ZFS volume
                   (POOL/NAME) isn't saved.  It never is in this version
  --try-anyway     goes ahead when it may not fit
  --accept-unconfirmed
                   goes on with a stick that gives the same error each time it
                   is asked to write out its own memory
  --wipe-old-backups
                   writes over something else, or over damaged backups, in the
                   place of partition 4.  They are LOST
  --password-file FILE
                   the backup's password, from a file in memory
  --poweroff       turns the PC off after a backup that is checked

It ends with: 0 PASS, everything is saved and checked; 3 PARTIAL, what is
saved is checked, but what it names is missing; 1 FAIL, or it stopped before
it wrote anything, which it says; 2 a wrong option, or it can't run here now.
";

/// The last run's log, in memory.
const LOG: &str = "/var/run/bko-holt/stick-backup.log";

/// The command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "one for each option")]
struct Opts {
    dry: bool,
    exclude: Vec<String>,
    leave_empty: Vec<String>,
    leave_out: Vec<String>,
    anyway: bool,
    accept: bool,
    wipe: bool,
    password_file: Option<String>,
    poweroff: bool,
    help: bool,
}

impl Opts {
    /// These options and MORE, as they are typed.
    fn and(&self, more: &[&str]) -> String {
        let mut a: Vec<&str> = Vec::new();
        for (flag, on) in [
            ("--dry-run", self.dry),
            ("--try-anyway", self.anyway),
            ("--accept-unconfirmed", self.accept),
            (WIPE_FLAG, self.wipe),
            ("--poweroff", self.poweroff),
        ] {
            if on {
                a.push(flag);
            }
        }
        let file: Vec<String> = self.password_file.iter().cloned().collect();
        for (flag, values) in [
            ("--exclude", &self.exclude),
            ("--leave-empty", &self.leave_empty),
            ("--leave-out", &self.leave_out),
            ("--password-file", &file),
        ] {
            for v in values {
                a.extend([flag, v.as_str()]);
            }
        }
        a.extend(more);
        crate::source::shell_words(&a)
    }
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            let v = it.next().filter(|v| !v.is_empty());
            v.cloned().ok_or(format!("{a} needs a value"))
        };
        match a.as_str() {
            "--dry-run" => o.dry = true,
            "--exclude" => {
                let v = value()?;
                if !v.starts_with('/') {
                    return Err(format!("--exclude {v}: give the folder's whole path"));
                }
                o.exclude.push(v);
            }
            "--leave-empty" => {
                let v = value()?;
                o.leave_empty
                    .push(v.strip_prefix("/dev/").unwrap_or(&v).to_string());
            }
            "--leave-out" => o.leave_out.push(value()?),
            "--try-anyway" => o.anyway = true,
            "--accept-unconfirmed" => o.accept = true,
            WIPE_FLAG => o.wipe = true,
            "--password-file" => o.password_file = Some(value()?),
            "--poweroff" => o.poweroff = true,
            "--help" | "-h" => o.help = true,
            _ => return Err(format!("unknown argument {a:?}")),
        }
    }
    Ok(o)
}

// ---- what the run asks of the machine it is on -----------------------------

/// The stick, as `Pc::look` found it.
#[derive(Debug, Clone, Default)]
struct Stick {
    /// What will happen to it, a line each.
    says: Vec<String>,
    /// It has backups to look at first (`Pc::look_at_backups`).
    backups: bool,
    /// The room there will be, when partition 4 is made anew.
    new_free: Option<Free>,
    /// The image it was made from.
    image: String,
}

/// How rustic-bko ended.
#[derive(Debug, Clone, Default)]
struct Ran {
    /// None: it couldn't be run, or a signal ended it.
    code: Option<i32>,
    out: String,
    err: String,
    /// It said more on its standard error than is kept in ERR.
    cut: bool,
}

impl Ran {
    /// Why it failed, by its last words.
    fn why(&self) -> String {
        let l: Vec<&str> = self
            .err
            .lines()
            .map(str::trim)
            // (rustic-bko's own error: its message is between these.)
            .take_while(|l| {
                !l.starts_with("For more information, see") && !l.starts_with("Some additional")
            })
            .filter(|l| !l.is_empty() && !l.starts_with("[INFO]") && *l != "Message:")
            .filter(|l| !l.starts_with("error: `rustic_core` experienced"))
            .collect();
        let said = l[l.len().saturating_sub(4)..].join("; ");
        match self.code {
            Some(c) if said.is_empty() => format!("exit {c}"),
            Some(c) => format!("exit {c}: {said}"),
            None if said.is_empty() => "it was stopped, or couldn't be run".into(),
            None => said,
        }
    }
}

/// What the stick says when it is told to write out its own memory.
#[derive(Debug, PartialEq)]
enum Said {
    Done,
    /// Only after this answer, which may pass: a reset, say, that lost data.
    DoneAfter(String),
    /// It has no such command, or none of this form: for sure.
    NoCommand,
    /// An error of its own.  It may have lost data, and may say so only once.
    Error(String),
    /// What may pass: it was reset, is busy or not ready, or gave up this
    /// command.  Or no answer.
    Passing(String),
    /// The same answer at every try: `first_flush` found it so, and then the
    /// person agreed to that very one.
    Odd(String),
}

/// Files, and the sum of each.
type Late = BTreeMap<PathBuf, String>;

/// How far a rustic-bko command is, on the screen or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Show<'a> {
    No,
    /// Nor stopped by a stop signal: a short look after one.
    Last,
    Yes,
    /// It reads the PC's tree, but for what is in these folders, and doesn't
    /// say how much that is.
    Tree(&'a [PathBuf]),
}

/// The PC, its stick and the person at it.
trait Pc {
    // The person.
    /// L on the screen and in the log.
    fn say(&mut self, l: &str);
    /// L on the screen only, as it is.
    fn show(&mut self, l: &str);
    /// How high the terminal is; None where the person isn't at one, or it
    /// doesn't say (a serial line).
    fn rows(&self) -> Option<usize>;
    /// L in lines for the screen, as `say` folds it on a terminal.
    fn folded(&self, l: &str) -> Vec<String>;
    /// The rows that L, a line of `folded`, takes.
    fn height(&self, l: &str) -> usize;
    /// Names that may have a blank in them, within which no line ends.
    fn whole(&mut self, names: Vec<String>);
    /// What was typed up to now answers no question.  Only on a terminal:
    /// answers may come through a pipe.
    fn drop_typed(&mut self);
    /// Whether what is typed stays hidden, but for the answers to `ask`, until
    /// it is turned off again.
    fn quiet(&mut self, on: bool);
    /// How far a long step is, now and then on the screen.
    fn progress(&mut self, far: archive::Far);
    /// The step is over: how far it came in the end, if it ended well.
    fn progress_ends(&mut self, far: Option<archive::Far>);
    /// L in the log only.
    fn log(&mut self, l: &str);
    fn log_text(&self) -> String;
    /// Whether questions can be asked.
    fn terminal(&self) -> bool;
    /// A line typed after PROMPT; None at its end, or once a stop came.
    fn ask(&mut self, prompt: &str) -> Option<String>;
    /// The same, never shown or logged.
    ///
    /// # Errors
    ///
    /// It isn't UTF-8, as rustic-bko wants a password: changed, it would be
    /// another one.
    fn ask_secret(&mut self, prompt: &str) -> Result<Option<String>, String>;
    /// Whether the person types on this PC's own screen, with the stick's
    /// keyboard layout.
    fn on_console(&self) -> bool;
    /// The stop signal that came.
    fn stopped(&self) -> Option<&'static str>;
    fn now(&self) -> u64;
    fn wait(&mut self, secs: u64);
    /// What is on the way of a second run, or left of one that was killed: put
    /// away.
    fn tidy(&mut self) -> Result<(), String>;

    // The PC's own system; all of it is only read.
    fn open_source(&mut self, uncovered: bool) -> Result<Value, String>;
    fn close_source(&mut self) -> Result<(), String>;
    /// The opened tree, and its place in this system.
    fn tree(&self) -> Sys;
    fn tree_at(&self) -> String;
    /// The bytes that the files mounted at each of AT take.
    fn used(&mut self, at: &[String]) -> Option<u64>;
    /// `/`'s own metadata (D5).
    fn root_meta(&mut self) -> Result<Value, String>;
    /// The layout, without the disks EXCLUDE.
    fn dump(&mut self, exclude: &[String]) -> Result<Value, String>;

    // The stick.
    /// FLAGS: the options given, and `WIPE_FLAG`, for a refusal's words.
    fn look(&mut self, wipe: bool, flags: &str) -> Result<Stick, String>;
    /// Partition 4 mounted read-only, at `top`, until `look_ends`.
    fn look_at_backups(&mut self) -> Result<Free, String>;
    fn look_ends(&mut self) -> Result<(), String>;
    /// The first write: partition 4 made or taken over, and mounted.
    fn carry_out(&mut self) -> Result<(), String>;
    /// Unmounted, until `put_on`.
    fn take_off(&mut self) -> Result<(), String>;
    fn put_on(&mut self) -> Result<(), String>;
    fn free(&mut self) -> Option<Free>;
    fn close_stick(&mut self) -> Result<(), String>;
    /// Partition 4 mounted read-only after that, at `top`, until
    /// `read_ends`: what is read then comes from the stick.
    fn read_again(&mut self) -> Result<(), String>;
    fn read_ends(&mut self) -> Result<(), String>;
    /// What the stick has still in its own memory, written.  An error of its
    /// own is the answer whatever it says next, as it may say only once that
    /// it lost data; what may pass, only after five tries.
    /// ODD: the answer that the person agreed to, which is then `Odd`.
    fn flush(&mut self, odd: Option<&str>) -> Said;
    /// The same before the first write, when no error can be of this run's
    /// data.
    fn first_flush(&mut self) -> Said;
    /// Whether the stick was pulled out; put back since `take_off` or not.
    fn stick_gone(&self) -> bool;
    /// Where partition 4 is mounted.
    fn top(&self) -> PathBuf;
    /// Bytes a second, by writing 64 MiB to the stick.
    fn speed(&mut self) -> Result<u64, String>;

    // The archiver.
    /// The password, kept in memory for the commands below.
    fn keep_password(&mut self, p: &str) -> Result<(), String>;
    /// `--password-file`'s.
    fn password_of(&mut self, file: &str) -> Result<String, String>;
    /// rustic-bko on the repository REPO; SHOW: how far it is goes on the
    /// screen.
    fn rustic(&mut self, repo: &Path, args: &[String], show: Show<'_>) -> Ran;
    /// TEXT in a private file in memory, for `rustic`'s --add-file.
    fn private(&mut self, name: &str, text: &str) -> Result<String, String>;
    /// `bko-holt snapshot-layout` of the snapshot SNAP: whether a restore
    /// finds its layout.
    fn read_back(&mut self, repo: &Path, snap: &str, id: &str) -> Result<(), String>;
}

/// How long a stick that can't say when it has written everything gets for it.
const WAIT_S: u64 = 10;
const NOT_SAID: &str = "the stick didn't say that it has all that was written to it";

// ---- how it ends -----------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum End {
    Pass,
    Partial,
    Dry,
    /// Before the first write.
    Refused(String),
    /// After it.
    Fail(String),
}

impl End {
    fn code(&self) -> u8 {
        match self {
            Self::Pass | Self::Dry => 0,
            Self::Partial => 3,
            Self::Refused(_) | Self::Fail(_) => 1,
        }
    }
}

type R<T> = Result<T, String>;

/// Something of the PC that isn't in the backup.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Gap {
    kind: String,
    name: String,
    why: String,
    bytes: Option<u64>,
    /// It makes the backup PARTIAL.
    partial: bool,
}

impl Gap {
    /// The tag that says it at a restore.
    fn tag(&self) -> String {
        match self.name.strip_prefix("/dev/") {
            Some(p) if self.kind == "partition" => format!("left-empty:{}", snaps::tag_name(p)),
            _ => format!("excluded:{}", snaps::tag_name(&self.name)),
        }
    }

    fn says(&self) -> String {
        let kind = match self.kind.as_str() {
            "boot_environment" => "the boot environment",
            "volume" => "the content of the ZFS volume",
            "dataset" => "the ZFS dataset",
            "pool" => "the ZFS pool",
            "partition" => "the partition",
            k => k,
        };
        let size = self.bytes.map(|b| format!(" ({})", size(b)));
        format!("{kind} {}{}", self.name, size.unwrap_or_default())
    }
}

/// What the run has found out, and chosen, before the YES.
struct Found {
    stick: Stick,
    /// The opener's document.
    source: Value,
    layout: Value,
    os: String,
    host: Option<String>,
    /// The PC's folder in the store.
    id: String,
    disks: Vec<String>,
    mounts: Vec<String>,
    gaps: Vec<Gap>,
    /// Degraded pools: each tag, and what to say.
    degraded: Vec<(String, String)>,
    /// Why a restore refuses this layout, and what it asks.
    refused: Vec<String>,
    asks: Vec<String>,
    /// Datasets that hold no files.
    empty: usize,
    /// What the PC's files take.
    used: u64,
    free: Option<Free>,
    /// The PC has backups on the stick already.
    again: bool,
    /// `snapshots --json` before this run.
    before: String,
    /// What the newest backup's files took, and the folders it left out, with
    /// what they take now.
    last: Option<u64>,
    last_out: Vec<Excluded>,
    /// What runs that were cut off stored: the bytes, and the packs.
    stored: Free,
    /// What the last run noted of itself.
    noted: Option<LastRun>,
    /// The newest snapshot's ID.
    newest: Option<String>,
    /// There is no backup yet, nor any trace of one.
    none_yet: bool,
    /// So all of it goes, to make room.
    anew: bool,
    since: Option<String>,
    home: String,
    exclude: Vec<Excluded>,
}

impl Default for Found {
    fn default() -> Self {
        Self {
            stick: Stick::default(),
            source: Value::Null,
            layout: Value::Null,
            os: String::new(),
            host: None,
            id: String::new(),
            disks: Vec::new(),
            mounts: Vec::new(),
            gaps: Vec::new(),
            degraded: Vec::new(),
            refused: Vec::new(),
            asks: Vec::new(),
            empty: 0,
            used: 0,
            free: None,
            again: false,
            before: String::new(),
            last: None,
            last_out: Vec::new(),
            stored: Free {
                bytes: 0,
                inodes: 0,
            },
            noted: None,
            newest: None,
            none_yet: false,
            anew: false,
            since: None,
            home: String::new(),
            exclude: Vec::new(),
        }
    }
}

/// A refusal without what the result says anyway.
fn bare(why: &str) -> &str {
    let w = why.trim_end_matches('.');
    w.strip_suffix(".  Nothing was written").unwrap_or(w)
}

/// Bytes for a person.
fn size(b: u64) -> String {
    crate::report::human(b)
}

struct Run<'a> {
    pc: &'a mut dyn Pc,
    o: &'a Opts,
    f: Found,
    /// Partition 4 has been written to.
    wrote: bool,
    /// The files are being stored.
    storing: bool,
    /// The stick was full.
    full: bool,
    /// The backup is read back, and marked as checked.
    marked: bool,
    /// This run's folder on the stick.
    logs: Option<PathBuf>,
    /// What the finished backup lacks, a line each, beside `exclude`.
    missing: Vec<String>,
    /// What to say at the end though the backup is good.
    warnings: Vec<String>,
    /// The same, when it is nothing to worry about.
    notes: Vec<String>,
    /// The result says already that the stick was pulled out.
    told_gone: bool,
    /// The stick says that it can't write out its own memory when told to.
    mute: bool,
    /// It did so before the first write: it has that command.
    can: bool,
    /// Or it answers with this error each time, and the person goes on.
    odd: Option<String>,
}

/// The whole run on PC: everything is closed when it returns.
fn run(pc: &mut dyn Pc, o: &Opts) -> End {
    let mut r = Run {
        pc,
        o,
        f: Found::default(),
        wrote: false,
        storing: false,
        full: false,
        marked: false,
        logs: None,
        missing: Vec::new(),
        warnings: Vec::new(),
        notes: Vec::new(),
        told_gone: false,
        mute: false,
        can: false,
        odd: None,
    };
    let end = r
        .before()
        .and_then(|go| if go { r.back_up() } else { Ok(End::Dry) });
    r.pc.quiet(false);
    let end = end.unwrap_or_else(|why| {
        if r.wrote {
            End::Fail(why)
        } else {
            End::Refused(why)
        }
    });
    // (Asked before everything else: closing takes its time.)
    let end = match end {
        End::Fail(w) if r.pc.stick_gone() => {
            r.told_gone = true;
            End::Fail(format!(
                "the stick isn't there any more.  Leave it in until the result; the next run repairs what this one left on it.  What failed: {}",
                bare(&w)
            ))
        }
        e => e,
    };
    let end = r.close(end);
    r.result(&end);
    end
}

impl Run<'_> {
    fn go_on(&self) -> R<()> {
        match self.pc.stopped() {
            Some(s) => Err(match key_of(s) {
                Some(k) => format!("stopped by you ({k})"),
                None => format!("stopped by {s}"),
            }),
            None => Ok(()),
        }
    }

    // ---- before the first write --------------------------------------------

    /// The options given, with `WIPE_FLAG`.
    fn with_wipe(&self) -> String {
        self.o.and(if self.o.wipe { &[] } else { &[WIPE_FLAG] })
    }

    /// Every look and every question.  True once the person has typed YES;
    /// false after a dry run.
    fn before(&mut self) -> R<bool> {
        // (A password typed too early must not show.  `run` ends it.)
        self.pc.quiet(self.o.password_file.is_none());
        self.pc.tidy()?;
        self.pc.say("Looking at the stick");
        self.f.stick = self.pc.look(self.o.wipe, &self.with_wipe())?;
        self.go_on()?;
        self.pc
            .say("Opening this PC's disks, for reading only, and its system");
        let open = !self.o.leave_empty.is_empty();
        self.f.source = self.pc.open_source(open)?;
        self.read_source()?;
        self.go_on()?;
        self.pc.say("Reading how the disks are laid out");
        let exclude = strings(&self.f.source, "dump_exclude");
        self.f.layout = self.pc.dump(&exclude)?;
        self.read_layout()?;
        self.go_on()?;
        let mounts = self.f.mounts.clone();
        self.f.used = self
            .pc
            .used(&mounts)
            .ok_or("how much this PC's files take can't be told")?;
        self.look_at_store()?;
        self.go_on()?;
        self.leave_out()?;
        self.f.anew = self.goes_anew();
        // (After it: a stick that is too small says so first.)
        if !self.f.again && !self.o.dry {
            self.new_password()?;
            self.go_on()?;
        }
        self.pc.quiet(false);
        self.confirm()?;
        if self.o.dry {
            return Ok(false);
        }
        self.pc.drop_typed();
        if self.pc.ask("Type YES to start: ").as_deref() != Some("YES") {
            self.go_on()?;
            return Err("YES wasn't typed".into());
        }
        self.go_on()?;
        Ok(true)
    }

    fn read_source(&mut self) -> R<()> {
        let d = self.f.source.clone();
        let f = &mut self.f;
        let os = |k| d.str_at(&["root", "os", k]).unwrap_or("");
        f.os = os("pretty_name").to_string();
        let words = |k: &str| {
            d.arr_at(&[k])
                .iter()
                .map(disk_words)
                .collect::<Vec<String>>()
        };
        f.disks = words("disks");
        f.mounts = d
            .arr_at(&["mounts"])
            .iter()
            .filter_map(|m| m.get_str("target").map(str::to_string))
            .collect();
        if f.mounts.is_empty() {
            return Err("the opener names no file system of this PC".into());
        }
        for u in d.arr_at(&["unmounted"]) {
            let s = |k| u.get_str(k).unwrap_or("").to_string();
            let mut g = Gap {
                kind: s("kind"),
                name: s("name"),
                why: s("why"),
                bytes: u.get_u64("size_bytes").filter(|n| *n > 0),
                partial: u.get_bool("partial") == Some(true),
            };
            // (W15: whatever the opener thinks of a partition, one that the
            // person had to name makes the backup PARTIAL.)
            g.partial |= g.kind == "partition";
            if g.kind == "dataset" && !g.partial {
                // (Nothing is missing: it holds no files, such as zroot/usr.)
                f.empty += 1;
                self.pc.log(&format!("not mounted: {}: {}", g.name, g.why));
            } else {
                f.gaps.push(g);
            }
        }
        let names = f.gaps.iter().map(|g| &g.name).chain(&f.mounts);
        self.pc.whole(names.cloned().collect());
        for p in d.arr_at(&["degraded"]) {
            let name = p.get_str("name").unwrap_or("?");
            let bad: Vec<String> = p.arr_at(&["vdevs"]).iter().map(vdev_words).collect();
            f.degraded.push((
                format!("degraded:{}", snaps::tag_name(name)),
                format!(
                    "the ZFS pool {name} is {}: a disk of it is missing or damaged{}.  Repair it on the PC (`zpool status` there names the disk; then `zpool replace`, or `zpool detach` for a mirror's), and back up again",
                    p.get_str("health").unwrap_or("DEGRADED"),
                    if bad.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", bad.join(", "))
                    }
                ),
            ));
        }
        // W15: a partition that can't be saved stops the run, until the person
        // names it.
        let part = |g: &&Gap| g.kind == "partition";
        let named = |g: &Gap| {
            let n = g.name.strip_prefix("/dev/").unwrap_or(&g.name);
            self.o.leave_empty.iter().any(|e| e == n)
        };
        if let Some(g) = f.gaps.iter().filter(part).find(|g| !named(g)) {
            return Err(format!(
                "{}: {}.  This backup can't have it.  If it holds nothing you need, leave it empty: a restore then makes it again, with nothing in it.  For that, {}",
                g.name,
                g.why,
                type_this(&self.o.and(&["--leave-empty", &g.name]))
            ));
        }
        let known = |kinds: &[&str], n: &str| {
            f.gaps.iter().any(|g| {
                kinds.contains(&g.kind.as_str())
                    && g.name.strip_prefix("/dev/").unwrap_or(&g.name) == n
            })
        };
        let wrong = |flag: &str, n: &str, what: &str| {
            Err(format!(
                "{flag} {n}: this PC has no {what} of that name that isn't saved.  Check the name, or leave the option out"
            ))
        };
        if let Some(n) = (self.o.leave_empty.iter()).find(|n| !known(&["partition"], n)) {
            return wrong("--leave-empty", n, "partition");
        }
        if let Some(n) = (self.o.leave_out.iter()).find(|n| !known(&["volume"], n)) {
            return wrong("--leave-out", n, "ZFS volume");
        }
        Ok(())
    }

    /// The PC's own ID, and what a restore will do with the layout.
    fn read_layout(&mut self) -> R<()> {
        let f = &mut self.f;
        let tree = self.pc.tree();
        f.id = match tree.read_user_file("/var/lib/backotter/install-id", 4096) {
            Some(b) => String::from_utf8_lossy(&b).trim().to_string(),
            None => own_id(&f.source, &f.layout)
                .ok_or("this PC's root file system has no ID to name the backup by")?,
        };
        if !store::valid_id(&f.id) {
            return Err(format!(
                "this PC's /var/lib/backotter/install-id isn't an ID: {:?}",
                f.id
            ));
        }
        f.home = tree.real_in_tree("/home");
        f.host = f
            .layout
            .str_at(&["host", "hostname"])
            .filter(|h| !h.is_empty())
            .map(str::to_string);
        for r in f.layout.arr_at(&["restore_refused"]) {
            let text = r.get_str("text").unwrap_or("?").to_string();
            match r.get("accept") {
                None | Some(Value::Null) => f.refused.push(text),
                Some(_) => f.asks.push(text),
            }
        }
        for t in crate::load::trial::whole(&f.layout) {
            if !f.refused.contains(&t) && !f.asks.contains(&t) {
                f.refused.push(t);
            }
        }
        Ok(())
    }

    /// The backups on the stick, the password, and the room.
    fn look_at_store(&mut self) -> R<()> {
        self.f.free = self.f.stick.new_free;
        if self.f.stick.backups {
            self.f.free = Some(self.pc.look_at_backups()?);
            let r = self.in_store();
            self.pc.look_ends()?;
            r?;
        }
        Ok(())
    }

    /// With partition 4 mounted read-only: this PC's backups, opened with the
    /// password (W18).
    fn in_store(&mut self) -> R<()> {
        let m = store::Store::look(&self.pc.top(), &self.f.id)?;
        let Some(m) = m else { return Ok(()) };
        if !m.repo_or_room()? {
            // (A repository that is gone altogether, beside what names its
            // backups.)
            return m.none_lost(&[]);
        }
        self.f.again = true;
        self.f.exclude = m.excluded().unwrap_or_default();
        let repo = m.repo_path();
        let ran = self.opened(&repo)?;
        let list = snaps::parse(&ran.out)?;
        m.none_lost(&list)?;
        self.f.before = ran.out;
        let left = room::cut_off(&repo);
        self.f.stored = Free {
            bytes: left.iter().map(|(_, n)| n).sum(),
            inodes: left.len() as u64,
        };
        self.f.noted = m.last_run();
        self.f.newest = list.last().map(|s| s.id.clone());
        self.f.none_yet = list.is_empty() && m.no_backup_yet()?;
        if let Some(s) = snaps::newest_checked(&list) {
            let doc = self.system_of(&repo, &s.id);
            self.f.since = system::layouts_since(&list, doc.as_ref(), &s.id);
        }
        // (What rustic-bko counted in a snapshot is no measure for what the
        // files take: on ZFS they are compressed.  Without the size noted, the
        // room for a whole backup is asked for.)
        if let Some(s) = list.last() {
            let doc = self.system_of(&repo, &s.id);
            self.f.last = doc.as_ref().and_then(system::used);
            let out = doc.as_ref().map(system::left_out).unwrap_or_default();
            if self.f.last.is_some() && !out.is_empty() {
                self.pc
                    .say("Measuring the folders that the last backup left out");
                let tree = self.pc.tree();
                let now = out.iter().filter_map(|p| {
                    let at = tree.p(p);
                    let n = if at.is_dir() { room::holds(&at) } else { 0 };
                    Excluded::new(p, n).ok()
                });
                self.f.last_out = room::joined(&now.collect::<Vec<_>>(), &[]);
            }
        }
        Ok(())
    }

    /// This PC's backups in REPO, listed, once the password opens them: three
    /// tries when it is typed.  (It only reads, so a wrong one harms nothing.)
    fn opened(&mut self, repo: &Path) -> R<Ran> {
        let file = self.o.password_file.clone();
        if file.is_none() {
            self.keyboard();
        }
        // (What comes through a pipe was all written before the first answer.)
        let tries = if file.is_none() && self.pc.terminal() {
            3
        } else {
            1
        };
        let mut left = tries;
        loop {
            let p = match &file {
                Some(p) => self.pc.password_of(p)?,
                None => self.typed("The password of this PC's backups on the stick: ")?,
            };
            self.pc.keep_password(&p)?;
            self.pc.say("Opening this PC's backups with it");
            let ran = self.pc.rustic(repo, &words("snapshots --json"), Show::No);
            if ran.code == Some(0) {
                return Ok(ran);
            }
            self.go_on()?;
            if !ran.err.contains("password") {
                return Err(format!(
                    "this PC's backups on the stick can't be opened: rustic-bko: {}.  Damaged backups can't be repaired for now",
                    ran.why()
                ));
            }
            left -= 1;
            if left == 0 {
                return Err(format!(
                    "the password doesn't open this PC's backups on the stick{}.  A lost password can't be recovered",
                    if tries > 1 {
                        ", and that was the third try"
                    } else {
                        ""
                    }
                ));
            }
            self.pc
                .say("That password doesn't open this PC's backups on the stick.  Try again.");
        }
    }

    /// A password that the person types after PROMPT.
    fn typed(&mut self, prompt: &str) -> R<String> {
        // (An Enter pressed while the disks were opened is no password.)
        self.pc.drop_typed();
        let p = self.pc.ask_secret(prompt)?.filter(|p| !p.is_empty());
        // (Ctrl-C at the question is a stop, not an empty answer.)
        self.go_on()?;
        p.ok_or("no password was typed".into())
    }

    /// The snapshot ID's system.json.
    fn system_of(&mut self, repo: &Path, id: &str) -> Option<Value> {
        let arg = format!("{id}:/.bko-holt/system.json");
        let ran = self.pc.rustic(repo, &["dump".into(), arg], Show::No);
        let doc = (ran.code == Some(0)).then(|| crate::json::parse(&ran.out).ok());
        doc.flatten()
    }

    /// Which keys the password is typed with, as Linux's stick says it.
    fn keyboard(&mut self) {
        if self.pc.on_console() {
            self.pc
                .say("The keyboard is the US layout (type the password with it).");
        }
    }

    fn new_password(&mut self) -> R<()> {
        if let Some(p) = &self.o.password_file {
            let p = self.pc.password_of(p)?;
            return self.pc.keep_password(&p);
        }
        self.pc.say("");
        self.pc
            .say("Choose a password for this PC's backups.  They are encrypted with it.");
        self.pc
            .say("If you lose it, nobody can read them, and nobody can recover it.");
        self.keyboard();
        for _ in 0..3 {
            let a = self.typed("New password: ")?;
            if a == self.typed("The same again: ")? {
                return self.pc.keep_password(&a);
            }
            self.pc.say("The two aren't the same.  Try again.");
        }
        Err("the two passwords weren't the same, three times".into())
    }

    /// What the person leaves out, by option or in a menu (W12, W13).
    fn leave_out(&mut self) -> R<()> {
        let before = std::mem::take(&mut self.f.exclude);
        let tree = self.pc.tree();
        let mut folders: Option<Vec<Folder>> = None;
        let mut list = |s: &mut Self| -> Vec<Folder> {
            folders
                .get_or_insert_with(|| {
                    s.pc.say("Measuring the folders");
                    let all = room::folders(&tree, &s.f.mounts);
                    s.pc.whole(all.iter().map(|f| f.path.clone()).collect());
                    all
                })
                .clone()
        };
        for p in &self.o.exclude {
            let real = tree.real_in_tree(p.trim_end_matches('/'));
            let all = list(self);
            let Some(f) = all.iter().find(|f| f.path == real) else {
                let big = all.iter().rev().take(20).filter(|f| f.bytes >= 1 << 20);
                let names: Vec<&str> = big.map(|f| f.path.as_str()).collect();
                return Err(format!(
                    "--exclude {p}: not one of the folders that can be left out{}",
                    if names.is_empty() {
                        String::new()
                    } else {
                        format!(" (the big ones are {})", names.join(", "))
                    }
                ));
            };
            let e = Excluded::new(&f.path, f.bytes)?;
            // One inside another goes with it, and is counted once.
            let in_one = |a: &Excluded, b: &Excluded| room::within(a.path(), b.path());
            if !self.f.exclude.iter().any(|o| in_one(&e, o)) {
                self.f.exclude.retain(|o| !in_one(o, &e));
                self.f.exclude.push(e);
            }
        }
        // Again what the last backup left out?
        if self.f.exclude.is_empty() && !before.is_empty() {
            let all = list(self);
            let live: Vec<Excluded> = before
                .iter()
                .filter_map(|e| all.iter().find(|f| f.path == e.path()))
                .filter_map(|f| Excluded::new(&f.path, f.bytes).ok())
                .collect();
            let names: Vec<&str> = live.iter().map(Excluded::path).collect();
            let names = names.join(", ");
            if live.is_empty() || self.o.dry || !self.pc.terminal() {
                self.pc.say(&format!("The last backup left out {}.  This one saves everything, unless you use --exclude.", if names.is_empty() { "a folder that isn't there any more" } else { &names }));
            } else {
                self.pc.say(&format!("The last backup left out {names}."));
                match self.menu(&[
                    format!("Leave out {names} again"),
                    "Save everything".into(),
                    "Stop".into(),
                ])? {
                    0 => self.f.exclude = live,
                    1 => {}
                    _ => return Err("you chose to stop".into()),
                }
            }
        }
        let Some(free) = self.f.free else {
            return Err("how much room the stick has can't be told".into());
        };
        while let Some(why) = self.short(free, &self.f.exclude) {
            self.pc.say(&format!("It may not fit: {why}."));
            self.pc
                .say("(What compression saves isn't counted, so it may fit all the same.)");
            if self.o.anyway {
                self.pc.say("--try-anyway: going on.  If the stick fills up, this backup fails, and the older ones stay as they are.");
                break;
            }
            let all = list(self);
            let fits = |f: &Folder| {
                let more = Excluded::new(&f.path, f.bytes).ok();
                let out: Vec<Excluded> = self.f.exclude.iter().cloned().chain(more).collect();
                self.short(free, &out).is_none()
            };
            let taken = |f: &Folder| {
                (self.f.exclude.iter())
                    .any(|e| room::within(&f.path, e.path()) || room::within(e.path(), &f.path))
            };
            let fits: Vec<Folder> = all
                .iter()
                .filter(|f| !taken(f))
                .filter(|f| fits(f))
                .cloned()
                .collect();
            let names: Vec<String> = fits
                .iter()
                .map(|f| format!("{} ({})", f.path, size(f.bytes)))
                .collect();
            let how = if names.is_empty() {
                "Leaving out any one folder wouldn't be enough".to_string()
            } else {
                format!(
                    "Leaving out one of these would be enough: {}",
                    names.join(", ")
                )
            };
            if self.o.dry {
                self.pc
                    .say(&format!("{how}.  A real run asks you what to do."));
                break;
            }
            if !self.pc.terminal() {
                return Err(format!(
                    "it may not fit: {why}.  {how}.  Use a larger stick, or {}\nor, to go ahead all the same:\n  bko-stick-backup {}",
                    type_this(&self.o.and(&["--exclude", "FOLDER"])),
                    self.o.and(&["--try-anyway"])
                ));
            }
            let mut items: Vec<String> = names
                .iter()
                .map(|n| format!("Leave out what is in {n}: it is then NOT saved"))
                .collect();
            items.push(
                "Try anyway: if the stick fills up, this backup fails, and the older ones stay"
                    .into(),
            );
            items.push("Stop".into());
            let n = self.menu(&items)?;
            if let Some(f) = fits.get(n) {
                self.f.exclude.push(Excluded::new(&f.path, f.bytes)?);
            } else if n == fits.len() {
                break;
            } else {
                return Err("you chose to stop".into());
            }
        }
        Ok(())
    }

    /// A choice of ITEMS, by its number.
    fn menu(&mut self, items: &[String]) -> R<usize> {
        for (i, t) in items.iter().enumerate() {
            self.pc.say(&format!("  {}. {t}", i + 1));
        }
        self.pc.drop_typed();
        let a = self.pc.ask("Type a number: ").unwrap_or_default();
        self.go_on()?;
        a.trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .filter(|n| *n < items.len())
            .ok_or("no number of the list was typed".into())
    }

    /// The confirm screen (W1, W2, W4, W5, W12 to W14, W16, W17, N3).  Where it
    /// is higher than the terminal it stops at each page, and the disks and the
    /// stick come once more at the end: what the YES is about stands above it.
    fn confirm(&mut self) -> R<()> {
        let (t, more) = self.confirm_text();
        let rows = self.pc.rows().filter(|n| *n >= 10);
        let lines = |s: &Self, t: &[String]| -> Vec<String> {
            t.iter().flat_map(|l| s.pc.folded(l)).collect()
        };
        let high = |s: &Self, l: &[String]| l.iter().map(|l| s.pc.height(l)).sum::<usize>();
        let long = rows
            .map(|rows| (rows, lines(self, &t)))
            .filter(|(rows, l)| high(self, l) >= *rows);
        if let Some((rows, all)) = long {
            t.iter().for_each(|l| self.pc.log(l));
            let pages = screen::pages(&all, rows, &|l| self.pc.height(l));
            for (i, page) in pages.iter().enumerate() {
                page.iter().for_each(|l| self.pc.show(l));
                if self.o.dry && i + 1 == pages.len() {
                    break;
                }
                self.pc.drop_typed();
                self.pc.ask("-- Enter: go on --");
                self.go_on()?;
            }
            if !self.o.dry {
                let mut again = lines(self, &self.once_more(Disks::InWords));
                for short in [Disks::ByName, Disks::Counted] {
                    if high(self, &again) >= rows {
                        again = lines(self, &self.once_more(short));
                    }
                }
                again.iter().for_each(|l| self.pc.show(l));
            }
        } else {
            t.iter().for_each(|l| self.pc.say(l));
        }
        for w in more {
            self.pc.log(&format!("dump: {w}"));
        }
        Ok(())
    }

    /// A long confirm screen's last page.
    fn once_more(&self, how: Disks) -> Vec<String> {
        let f = &self.f;
        let mut t = vec![
            String::new(),
            "============ Once more, before you type YES: what this does ============".into(),
        ];
        t.extend(self.confirm_main(how));
        if f.gaps.iter().any(|g| g.partial) || !f.exclude.is_empty() {
            t.push(String::new());
            t.push("This backup will be PARTIAL.  What is NOT saved is named above.".into());
        }
        if !f.refused.is_empty() {
            t.push(
                "WARNING: a restore will REFUSE this backup as it is.  Why is said above.".into(),
            );
        }
        t.push("======================================================================".into());
        t
    }

    /// This PC, what is read and what is written.
    fn confirm_main(&self, how: Disks) -> Vec<String> {
        let f = &self.f;
        let mut t = vec![format!(
            "This PC: {}, {}",
            f.host.as_deref().unwrap_or("no hostname"),
            f.os
        )];
        let (disks, left) = (f.source.arr_at(&["disks"]), f.source.arr_at(&["left_out"]));
        let short = |l: &[Value]| {
            let names = || l.iter().map(disk_name).collect::<Vec<_>>().join(", ");
            let t = match how {
                Disks::Counted if l.len() > 1 => format!("{} disks, named above", l.len()),
                _ => names(),
            };
            (!l.is_empty()).then_some(t).into_iter().collect()
        };
        let why = |d: &Value| format!("{}: {}", disk_words(d), d.get_str("why").unwrap_or(""));
        let words = how == Disks::InWords;
        part(
            &mut t,
            "Its disks, which are only read, never written:",
            if words { f.disks.clone() } else { short(disks) },
        );
        part(
            &mut t,
            "Left alone (not this PC's own disks, so not saved):",
            if words {
                left.iter().map(why).collect()
            } else {
                short(left)
            },
        );
        part(&mut t, "", f.stick.says.clone());
        t
    }

    /// The confirm screen's lines, and the dump's warnings for the log.
    fn confirm_text(&self) -> (Vec<String>, Vec<String>) {
        let old_restore = self.pc.tree().exists("/.bko-holt");
        let f = &self.f;
        let mut t: Vec<String> = vec![
            String::new(),
            "==================== Back up this PC to the stick ====================".into(),
        ];
        t.extend(self.confirm_main(Disks::InWords));
        let mut list = |head: &str, l: Vec<String>| part(&mut t, head, l);
        let kind = if f.again {
            "This PC has backups on the stick.  This one is added to them."
        } else {
            "This is this PC's first backup on this stick."
        };
        let mut about = vec![
            kind.into(),
            format!(
                "This PC's files take {}; the stick has room for {}.",
                size(f.used),
                f.free.map_or("?".into(), |f| size(f.bytes))
            ),
        ];
        if f.anew {
            about.push(format!(
                "This PC's first backup was cut off, so there is none yet.  The {} that it stored is removed, to make room.",
                size(f.stored.bytes)
            ));
        } else if f.stored.bytes > 0 {
            let n = size(f.stored.bytes);
            about.push(if self.adds().stored > 0 {
                format!("An earlier backup was cut off.  The {n} that it stored is used again.")
            } else {
                format!("An earlier backup was cut off.  Of the {n} that it stored, what this one saves too is used again.")
            });
        }
        about.push(
            "How long it takes depends on the stick: that is measured first, and said.".into(),
        );
        list("", about);
        let warn: Vec<String> = f
            .degraded
            .iter()
            .map(|(_, w)| {
                format!("WARNING: {w}.  It is saved as it is.  Nothing of it is repaired.")
            })
            .collect();
        list("", warn);
        list(
            "NOT saved, so this backup will be PARTIAL:",
            (f.gaps.iter().filter(|g| g.partial))
                .map(|g| format!("{}: {}", g.says(), g.why))
                .chain(f.exclude.iter().map(|e| {
                    format!(
                        "what is in {} ({}): you left it out",
                        e.path(),
                        size(e.bytes())
                    )
                }))
                .collect(),
        );
        let mut never: Vec<String> = (f.gaps.iter().filter(|g| !g.partial))
            .map(|g| format!("{} ({})", g.why, g.name))
            .collect();
        match f.empty {
            0 => {}
            1 => never.push(
                "1 ZFS dataset that isn't mounted and holds no files (the log names it)".into(),
            ),
            n => never.push(format!(
                "{n} ZFS datasets that aren't mounted and hold no files (the log names them)"
            )),
        }
        if old_restore {
            never.push("the folder /.bko-holt, which an older backup or restore left on this PC (a restore makes its own)".into());
        }
        never.push("sockets, and what is in swap".into());
        list("Never saved, and that is no fault:", never);
        list(
            "WARNING: a restore will REFUSE this backup as it is:",
            f.refused.clone(),
        );
        list("A restore will need a decision from you:", f.asks.clone());
        let known: Vec<&String> = f.refused.iter().chain(&f.asks).collect();
        let more: Vec<String> = strings(&f.layout, "warnings")
            .into_iter()
            .filter(|w| !known.contains(&w))
            .collect();
        let n = more.len();
        let mut few: Vec<String> = more.iter().take(8).cloned().collect();
        if n > few.len() {
            few.push(format!("... and {} more, in the log", n - few.len()));
        }
        list("Noted about the disks:", few);
        list("Notes:", strings(&f.source, "notes"));
        t.push("======================================================================".into());
        (t, more)
    }

    // ---- after the YES ---------------------------------------------------------

    fn back_up(&mut self) -> R<End> {
        // (Not found out after hours: a stick that can't confirm anything.)
        match self.pc.first_flush() {
            Said::Error(e) => {
                return Err(format!(
                    "the stick reports an error of its own: {e}.  {}",
                    self.advice()
                ));
            }
            Said::Passing(e) => {
                return Err(format!(
                    "the stick doesn't answer as it should: {e}.  {}",
                    self.advice()
                ));
            }
            Said::Odd(e) => self.unconfirmed(e)?,
            Said::NoCommand => self.mute = true,
            Said::Done | Said::DoneAfter(_) => self.can = true,
        }
        self.go_on()?;
        self.wrote = true;
        self.pc.carry_out()?;
        self.go_on()?;
        let now = self.pc.now();
        let st = store::Store::open(&self.pc.top(), now)?;
        let m = st.machine(&self.f.id)?;
        if self.f.anew {
            // (First: there may be no room even for what comes next.)
            m.start_anew()?;
            m.new_repo()?;
        }
        let stamp = snaps::stamp(now);
        self.logs = Some(m.new_log(&stamp)?);
        self.keep("layout.json", &self.f.layout.pretty());
        self.keep("source.json", &self.f.source.pretty());
        self.note_start(&m)?;
        self.how_long()?;
        let repo = m.repo_path();
        // (Partition 4 may have been made anew, or taken over, since.)
        if m.repo_or_room()? {
            self.use_again(&repo)?;
        } else {
            if self.f.again && !self.f.anew {
                return Err("this PC's backups aren't where they were a moment ago".into());
            }
            self.pc
                .say("Making the encrypted store for this PC's backups");
            let new = m.new_repo()?;
            self.must(&new, "init", "the store can't be made")?;
            m.keep_new_repo()?;
        }
        let json = self.system_json(&m, now)?;
        let first = match self.save(&repo, &json) {
            Ok(id) => {
                self.note(&m, |r| r.backup = true);
                id
            }
            Err(e) => {
                if self.full {
                    self.note(&m, |r| r.full = true);
                }
                return Err(e);
            }
        };
        let list = self.list(&repo, Show::No)?;
        m.record_unchecked(&list, &first, self.f.host.as_deref())?;
        self.keep_log();
        self.check(&repo, &first, &json)?;
        let end = self.finish(&m, &repo, &first, &stamp)?;
        // (All of the repository was read back, whatever this backup lacks.)
        if matches!(end, End::Pass | End::Partial) {
            match m.drop_cut_off() {
                Ok(0) => {}
                Ok(n) => self.pc.log(&format!(
                    "{}: {n} packs that weren't whole, removed",
                    store::CUT_OFF
                )),
                Err(e) => self.pc.log(&e),
            }
        }
        Ok(end)
    }

    /// What this run is to save, noted before it stores anything.
    fn note_start(&mut self, m: &Machine) -> R<()> {
        let f = &mut self.f;
        let (newest, out) = (f.newest.clone(), &f.exclude);
        let now = LastRun {
            left_out: out.iter().map(|e| e.path().to_string()).collect(),
            other: match f.noted_since() {
                _ if f.anew || !f.again => 0,
                Some(r) if !room::leaves_more(out, &r.left_out) => r.other,
                _ => f.stored.bytes,
            },
            backup: newest.is_some(),
            after: newest,
            full: false,
        };
        // (Without it, the old one would be taken for this run's.  Nothing is
        // stored yet, so that one still holds.)
        m.note_run(&now)
            .map_err(|e| format!("the stick can't be written to: {e}"))?;
        self.f.noted = Some(now);
        Ok(())
    }

    /// CHANGE made in what this run noted.  Should it fail, the next one takes
    /// less for granted.
    fn note(&mut self, m: &Machine, change: impl Fn(&mut LastRun)) {
        if let Some(r) = &mut self.f.noted {
            change(r);
            if let Err(e) = m.note_run(r) {
                self.pc.log(&e);
            }
        }
    }

    /// What a run that was cut off stored, made fit for use: rustic-bko lists
    /// packs every few minutes only, and stores again what isn't listed.
    fn use_again(&mut self, repo: &Path) -> R<()> {
        let left = room::cut_off(repo);
        if left.is_empty() {
            return Ok(());
        }
        let all: u64 = left.iter().map(|(_, n)| n).sum();
        self.pc.say(&format!("An earlier backup was cut off: looking through the {} that it stored, to use them again", size(all)));
        let start = Instant::now();
        let mut done = 0;
        for (p, n) in &left {
            if let Err(e) = self.go_on() {
                self.pc.progress_ends(None);
                return Err(e);
            }
            let secs = start.elapsed().as_secs();
            self.pc
                .progress(archive::Far::at(done, Some(all), secs));
            done += n;
            if room::whole(p) {
                continue;
            }
            // Not finished: out of the way, where nothing takes it for good.
            let name = p.file_name().unwrap_or_default();
            let aside = repo.with_file_name(store::CUT_OFF);
            let r =
                std::fs::create_dir_all(&aside).and_then(|()| std::fs::rename(p, aside.join(name)));
            let what = format!("{} isn't whole", p.display());
            match r {
                Ok(()) => self
                    .pc
                    .log(&format!("{what}: moved to {}", aside.display())),
                Err(e) => {
                    self.pc.progress_ends(None);
                    return Err(format!("{what}, and can't be moved away: {e}"));
                }
            }
        }
        self.pc
            .progress_ends(Some(archive::Far::at(all, Some(all), 0)));
        // (It only adds them to the list.  Should it fail, they are stored
        // again, as without it.)
        self.pc.rustic(repo, &words("repair index"), Show::No);
        self.go_on()
    }

    /// The stick's speed, and what it means (W22).
    fn how_long(&mut self) -> R<()> {
        self.pc.say("Measuring how fast the stick writes");
        let speed = self.pc.speed()?.max(1);
        self.go_on()?;
        let new = self.adds().bytes();
        // (Reading takes no longer than writing.)
        let old = if self.f.anew { 0 } else { self.f.stored.bytes };
        let first = if old > 0 {
            format!(
                "looking through the {} that an earlier run stored, and ",
                size(old)
            )
        } else {
            String::new()
        };
        self.pc.say(&format!(
            "The stick writes {} a second: {first}saving up to {} takes about {}.  Then all of it is read back, which takes more time.",
            size(speed),
            size(new),
            archive::time(new.saturating_add(old) / speed)
        ));
        if speed < 10_000_000 {
            self.pc.say("This stick is slow.  A USB 3 stick or drive, in a USB 3 port, would be much faster.");
        }
        Ok(())
    }

    fn adds(&self) -> Adds {
        let mut a = self.f.adds_without(&self.f.exclude);
        if self.f.anew {
            a.stored = 0;
        }
        a
    }

    /// Why a backup that leaves out OUT may not fit in FREE.
    fn short(&self, free: Free, out: &[Excluded]) -> Option<String> {
        let f = &self.f;
        let why = room::short(free, f.adds_without(out))?;
        (!f.may_go(out) || f.short_anew(free, out).is_some()).then_some(why)
    }

    /// Whether the store without a backup is made anew (D22): with little
    /// room, what a first run stored that was cut off goes, when it may be
    /// just what is left out now, or when that makes the backup fit.
    fn goes_anew(&self) -> bool {
        let f = &self.f;
        let Some(free) = f.free else { return false };
        let other = (f.noted.as_ref()).is_some_and(|r| room::leaves_more(&f.exclude, &r.left_out));
        f.may_go(&f.exclude)
            && room::short(free, f.adds_without(&f.exclude)).is_some()
            && (other || f.short_anew(free, &f.exclude).is_none())
    }

    fn system_json(&mut self, m: &Machine, now: u64) -> R<String> {
        let repo = m.repo_path();
        let conf = self.must(&repo, "cat config", "the store can't be read")?;
        let conf = crate::json::parse(&conf).map_err(|e| format!("the store's config: {e}"))?;
        let root = self.pc.root_meta()?;
        for u in crate::other::rootmeta::unread(&root) {
            self.missing.push(format!("of /'s own metadata: {u}"));
        }
        let mut layout = self.f.layout.clone();
        layout.put("snapshot_root", root);
        let f = &self.f;
        let os = |k: &str| f.layout.str_at(&["os", k]);
        let count = if f.before.is_empty() {
            0
        } else {
            snaps::parse(&f.before)?.len() as u64
        };
        let url = repo.to_string_lossy();
        let by = format!("bko-stick-backup ({})", f.stick.image);
        system::system_json(
            &system::System {
                folder: &f.id,
                hostname: f.host.as_deref(),
                os_id: os("id"),
                os_version: os("version_id"),
                os_name: os("pretty_name"),
                kernel: os("kernel_release"),
                boot_mode: f.layout.str_at(&["firmware", "mode"]),
                repo_url: &url,
                repo_id: conf.get_str("id"),
                sequence: count + 1,
                used: Some(self.adds().used),
                left_out: (f.exclude.iter()).map(|e| e.path().to_string()).collect(),
                layouts_since: f.since.as_deref(),
                written: now,
                written_by: &by,
            },
            layout,
        )
    }

    /// The tags the snapshot gets as it is made.
    fn tags(&self) -> Vec<String> {
        let f = &self.f;
        let mut t = vec![snaps::UNCHECKED.to_string()];
        t.extend(f.exclude.iter().flat_map(|e| [e.tag(), e.chosen()]));
        t.extend(f.gaps.iter().filter(|g| g.partial).map(Gap::tag));
        t.extend(f.degraded.iter().map(|(tag, _)| tag.clone()));
        if !f.refused.is_empty() {
            t.push("restore-refused".into());
        } else if !f.asks.is_empty() {
            t.push("restore-asks".into());
        }
        t
    }

    /// The backup itself: the new snapshot's ID.
    fn save(&mut self, repo: &Path, json: &str) -> R<String> {
        let file = self.pc.private("system.json", json)?;
        let at = self.pc.tree_at();
        let mut a = words(
            "--json-progress --progress-interval 5s backup --set-atime yes --group-by host,label --as-path /",
        );
        for t in self.tags() {
            a.extend(["--tag".into(), t]);
        }
        if let Some(h) = &self.f.host {
            a.extend(["--host".into(), h.clone()]);
        }
        let mut globs: Vec<String> = (self.f.exclude.iter())
            .map(|e| room::pattern(&at, e.path(), &self.f.home))
            .collect();
        let tree = self.pc.tree();
        let lit = |p: &str| format!("!{}", room::literal(&format!("{at}{p}")));
        // (A dataset that shows its snapshots, and UFS's snapshot files: the
        // screen says that snapshots aren't saved.)
        for m in &self.f.mounts {
            let m = m.trim_end_matches('/');
            if tree.exists(&format!("{m}/.zfs")) {
                globs.push(lit(&format!("{m}/.zfs")));
            }
            if self
                .f
                .gaps
                .iter()
                .any(|g| g.kind == "snapshots" && g.name.starts_with("/dev/"))
            {
                globs.push(lit(&format!("{m}/.snap/*")));
            }
        }
        if tree.exists("/.bko-holt") {
            // (The confirm screen says so.)
            globs.push(lit("/.bko-holt"));
        }
        for g in globs {
            a.extend(["--glob".into(), g]);
        }
        a.extend([
            "--add-file".into(),
            format!("/.bko-holt/system.json={file}"),
            at.clone(),
        ]);
        self.pc.say("Saving this PC's files");
        let mut skip: Vec<PathBuf> = (self.f.exclude.iter())
            .flat_map(|e| room::skipped(&at, e.path(), &self.f.home))
            .collect();
        let ours = self.f.mounts.iter().map(|m| m.trim_end_matches('/'));
        skip.extend(
            ours.flat_map(|m| [".zfs", ".snap"].map(|d| PathBuf::from(format!("{at}{m}/{d}")))),
        );
        skip.push(PathBuf::from(format!("{at}/.bko-holt")));
        // (On FreeBSD it doesn't count them first: on a system in use that
        // would change the access times that it saves.  Here all is read-only.)
        let before = room::cut_off(repo);
        self.storing = true;
        let ran = self.pc.rustic(repo, &a, Show::Tree(&skip));
        self.keep("rustic-backup.log", &ran.err);
        self.go_on()?;
        if !matches!(ran.code, Some(0 | 3)) {
            return Err(self.why_failed(&ran, repo, &before));
        }
        self.storing = false;
        let unread = archive::unread(&ran.err, &at);
        let id = archive::saved(&ran.out)
            .filter(|i| snaps::is_id(i))
            .ok_or("rustic-bko didn't say which snapshot it saved")?;
        if ran.code == Some(3) || !unread.is_empty() {
            self.unread(repo, &id, &unread);
        }
        if ran.cut {
            // (What wasn't kept may name a file that is missing.)
            self.missing.push("rustic-bko had more to say than could be kept: more files may be missing than are named here (rustic-backup.log, in this run's log folder on the stick, has the first of it)".into());
        }
        Ok(id)
    }

    /// Why a backup failed, with what to do about it.  BEFORE: the packs that
    /// no backup uses, from before this run.
    fn why_failed(&mut self, ran: &Ran, repo: &Path, before: &[(PathBuf, u64)]) -> String {
        let full = self
            .pc
            .free()
            .is_some_and(|f| f.bytes < 64 << 20 || f.inodes < 16)
            || ran.err.contains("No space left on device");
        if full {
            self.full = true;
            // The packs this run couldn't finish: of no use to any backup, and
            // the next run needs some room to begin at all.
            let new = room::cut_off(repo);
            for p in new.iter().filter(|p| !before.contains(p)).map(|(p, _)| p) {
                if room::unfinished(p) && std::fs::remove_file(p).is_ok() {
                    self.pc
                        .log(&format!("{}: not finished, removed", p.display()));
                }
            }
            return format!(
                "the stick is full.  Use a larger stick, or leave a folder out.  For that, {}",
                type_this(&self.o.and(&["--exclude", "FOLDER"]))
            );
        }
        format!("saving the files failed: rustic-bko: {}", ran.why())
    }

    /// What couldn't be read: named, and the backup is PARTIAL.
    fn unread(&mut self, repo: &Path, id: &str, all: &[Unread]) {
        let text: String = all
            .iter()
            .map(|u| {
                let how = if u.lost { "NOT saved: " } else { "" };
                format!("{}\t{how}{}\n", u.path, u.why)
            })
            .collect();
        self.keep("unreadable.txt", &text);
        let ran = self.pc.rustic(repo, &words("snapshots --json"), Show::No);
        let more = all.iter().filter(|u| u.uncounted).count() as u64;
        let n = (archive::incomplete(&ran.out, id) + more).max(all.len() as u64);
        for u in all.iter().take(20) {
            self.missing.push(if u.lost {
                format!("{} isn't in the backup: {}", u.path, u.why)
            } else {
                format!("{}: {}", u.path, u.why)
            });
        }
        let rest = n.saturating_sub(all.len().min(20) as u64);
        if rest > 0 {
            self.missing.push(format!(
                "{rest} more that couldn't be read whole (unreadable.txt or rustic-backup.log, in this run's log folder on the stick)"
            ));
        }
        if n == 0 {
            self.missing.push("something that rustic-bko couldn't read, and didn't name (rustic-backup.log, in this run's log folder on the stick)".into());
        }
    }

    /// The read-back: from the stick, not from memory (W3).
    fn check(&mut self, repo: &Path, first: &str, json: &str) -> R<()> {
        self.pc.say("Checking the backup: taking the stick's partition off and on again, so that everything is read from the stick");
        self.pc.take_off()?;
        // Only what the stick has confirmed is read back, and marked after it.
        let flushed = self.flush();
        if self.mute {
            // (Time to write it: the check then reads less from its memory.)
            self.pc.wait(WAIT_S);
        }
        // (For the log too, where it failed.)
        let on = self.pc.put_on();
        if on.is_err() {
            self.logs = None;
        }
        if let Said::Error(e) | Said::Passing(e) = flushed {
            return Err(format!("{NOT_SAID} ({e}).  {}", self.advice()));
        }
        on?;
        self.go_on()?;
        let a = words("--json-progress --progress-interval 5s check --read-data");
        let ran = self.pc.rustic(repo, &a, Show::Yes);
        self.keep(store::CHECK_LOG, &ran.err);
        self.go_on()?;
        if ran.code != Some(0) {
            return Err(format!(
                "the backup doesn't read back from the stick: the stick may be failing.  rustic-bko: {}",
                ran.why()
            ));
        }
        self.pc.say("Reading back what a restore needs");
        let arg = format!("{first}:/.bko-holt/system.json");
        let ran = self.pc.rustic(repo, &["dump".into(), arg], Show::No);
        self.go_on()?;
        if ran.code != Some(0) || ran.out != json {
            return Err("the disk layout in the backup doesn't read back as it was written".into());
        }
        let id = system::system_id(&self.f.id);
        self.pc.read_back(repo, first, &id)?;
        self.go_on()
    }

    /// The tags, the texts on the stick, and the mark that a restore may use
    /// it.
    fn finish(&mut self, m: &Machine, repo: &Path, first: &str, stamp: &str) -> R<End> {
        let gaps: Vec<String> = (self.f.gaps.iter().filter(|g| g.partial))
            .map(Gap::says)
            .collect();
        self.missing.splice(0..0, gaps);
        let n = self.missing.len();
        let mut id = first.to_string();
        // What it lacks is on it before it counts as checked.
        if n > 0 {
            let l = self.tag(repo, first, &id, &format!("partial:{n}"), true)?;
            id = l.last().map(|s| s.id.clone()).unwrap_or(id);
            self.go_on()?;
        }
        let new = self.tag(repo, first, &id, snaps::UNCHECKED, false)?;
        self.marked = true;
        // It is done, but for the texts on the stick.  A stop comes too late.
        if let Some(s) = self.pc.stopped() {
            let s = key_of(s).unwrap_or(s);
            self.warnings.push(format!(
                "{s} came when the backup was already checked and marked: it counts"
            ));
        }
        // (A tag change that was cut off may leave the unmarked one too.)
        let mut list = self.list(repo, Show::Last)?;
        list.retain(|s| !of(s, first) || new.contains(s));
        let id = new.last().map_or(id, |s| s.id.clone());
        let mut lacks = self.missing.clone();
        if !self.f.refused.is_empty() {
            lacks.push("a restore will refuse it as it is (this run's log says why)".into());
        } else if !self.f.asks.is_empty() {
            lacks.push("a restore will need a decision (this run's log says which)".into());
        }
        let restore = restore_words(&self.f.id, &id, &self.f.disks_named());
        let r = store::Readme {
            hostname: self.f.host.as_deref(),
            os: &self.f.os,
            stamp,
            disks: &self.f.disks,
            excluded: &self.f.exclude,
            missing: &lacks,
            restore: &restore,
        };
        let id = m.record_checked(&list, first, &r)?;
        let partial = !lacks.is_empty() || !self.f.exclude.is_empty();
        let mut doc = Obj::new()
            .set("format", "backotter-stick-restorable")
            .set("schema", 1)
            .set("stamp", stamp)
            .set("machine", format!("backotter/machines/{}", self.f.id))
            .set("snapshot", id.as_str())
            .set("written", crate::report::rfc3339(self.pc.now()));
        if n > 0 {
            doc.put("partial", n as u64);
        }
        if !self.f.refused.is_empty() {
            doc.put("restore", "refused");
        } else if !self.f.asks.is_empty() {
            doc.put("restore", "asks");
        }
        if !self.f.degraded.is_empty() {
            let d: Vec<String> = self.f.degraded.iter().map(|(t, _)| t.clone()).collect();
            doc.put("degraded", d);
        }
        let text = doc.build().pretty();
        store::write_file(&self.pc.top().join(store::RESTORABLE), text.as_bytes())?;
        Ok(if partial { End::Partial } else { End::Pass })
    }

    /// The tag TAG added to (ADD) or taken from the snapshot first saved as
    /// FIRST, now ID: what it is then.  Whatever came of the command, a stop
    /// or a failure, what counts is what the list says after it.
    fn tag(
        &mut self,
        repo: &Path,
        first: &str,
        id: &str,
        tag: &str,
        add: bool,
    ) -> R<Vec<Snapshot>> {
        let how = if add { "--add" } else { "--remove" };
        let a = ["tag", how, tag, id].map(str::to_string);
        let ran = self.pc.rustic(repo, &a, Show::No);
        let list = self.list(repo, Show::Last);
        let done = |s: &Snapshot| of(s, first) && s.tags.iter().any(|t| t == tag) == add;
        match list {
            Ok(l) if l.iter().any(done) => Ok(l.into_iter().filter(done).collect()),
            l => {
                self.go_on()?;
                Err(match (ran.code, l) {
                    (Some(0), Ok(_)) => "the backup isn't there after it was marked".into(),
                    (Some(0), Err(e)) => e,
                    _ => format!("the backup can't be marked: {}", ran.why()),
                })
            }
        }
    }

    fn list(&mut self, repo: &Path, show: Show<'_>) -> R<Vec<Snapshot>> {
        let ran = self.pc.rustic(repo, &words("snapshots --json"), show);
        if show != Show::Last {
            self.go_on()?;
        }
        match ran.code {
            Some(0) => snaps::parse(&ran.out),
            _ => Err(format!(
                "the backups can't be listed: rustic-bko: {}",
                ran.why()
            )),
        }
    }

    /// rustic-bko with the words A; its output.
    fn must(&mut self, repo: &Path, a: &str, what: &str) -> R<String> {
        let ran = self.pc.rustic(repo, &words(a), Show::No);
        self.go_on()?;
        match ran.code {
            Some(0) => Ok(ran.out),
            _ => Err(format!("{what}: rustic-bko: {}", ran.why())),
        }
    }

    /// `Pc::flush`.  A stick that did it once and has no such command now isn't
    /// one that can't say: something is wrong with it.
    fn flush(&mut self) -> Said {
        let said = match self.pc.flush(self.odd.as_deref()) {
            Said::NoCommand if self.can => {
                Said::Error("it says that it has no such command, and it did it before".into())
            }
            said => said,
        };
        self.can |= matches!(said, Said::Done | Said::DoneAfter(_));
        self.mute = matches!(said, Said::NoCommand | Said::Odd(_));
        said
    }

    /// The stick answers with the error E each time: on with it?
    fn unconfirmed(&mut self, e: String) -> R<()> {
        const CANT: &str = "this stick can't confirm that it has saved everything";
        if !self.o.accept && !self.pc.terminal() {
            return Err(format!(
                "{CANT}: {e}.  Use another stick, or add --accept-unconfirmed: the backup is then still read back and checked"
            ));
        }
        self.pc.say(&format!(
            "T{}: {e}.  The backup will still be read back and checked.",
            &CANT[1..]
        ));
        if !self.o.accept {
            self.pc.drop_typed();
            let a = self.pc.ask("Go on?  y: go on   Enter: stop: ");
            self.go_on()?;
            if !a.is_some_and(|a| a.trim().eq_ignore_ascii_case("y")) {
                return Err(format!("you chose to stop, as {CANT}"));
            }
        }
        (self.odd, self.mute) = (Some(e), true);
        Ok(())
    }

    // ---- the end -----------------------------------------------------------------

    /// TEXT in this run's folder on the stick.
    fn keep(&mut self, name: &str, text: &str) {
        if let Some(d) = &self.logs {
            if let Err(e) = store::write_file(&d.join(name), text.as_bytes()) {
                self.pc.log(&format!("{name}: {e}"));
            }
        }
    }

    fn keep_log(&mut self) {
        let t = self.pc.log_text();
        self.keep("backup.log", &t);
    }

    /// Everything closed, however it went, the stick last.
    fn close(&mut self, end: End) -> End {
        if let Err(e) = self.pc.close_source() {
            self.warnings.push(format!("something on this PC's disks is still open, for reading only: {e}.  Restart before you use them"));
        }
        if !self.wrote {
            return end;
        }
        let said = self.result_lines(&end);
        for l in said {
            self.pc.log(&l);
        }
        self.keep_log();
        let late = self.late();
        let closed = self.pc.close_stick();
        // (Until it is closed, some of it may be in memory only.)
        self.marked &= closed.is_ok();
        match (closed, end) {
            (Ok(()), end) => self.let_go(end, late),
            // (A command to type stays a line of its own.)
            (Err(e), End::Fail(w)) if w.contains('\n') => End::Fail(format!("{w}\nAlso: {e}")),
            (Err(e), End::Fail(w)) => End::Fail(format!("{w}.  Also: {e}")),
            (Err(e), _) => End::Fail(format!(
                "the backup is made, but the stick can't be let go: {e}"
            )),
        }
    }

    /// What is on the stick since the check, or may be: the mark, the texts
    /// and this run's log, each file's sum.
    fn late(&self) -> R<Late> {
        let top = self.pc.top();
        let m = top
            .join(store::STORE)
            .join(store::MACHINES)
            .join(&self.f.id);
        let mut all = vec![top.join(store::RESTORABLE)];
        // (A run that failed after the mark may not have got to it.)
        all.retain(|p| p.is_file());
        let dirs = [Some(m.join(store::REPO).join("snapshots")), Some(m)];
        for d in dirs.iter().flatten().chain(&self.logs) {
            let e = |e| format!("{}: {e}", d.display());
            for f in std::fs::read_dir(d).map_err(e)? {
                let f = f.map_err(e)?;
                if f.file_type().map_err(e)?.is_file() {
                    all.push(f.path());
                }
            }
        }
        let sum = |p: PathBuf| match crate::bytes::sha256_file(&p) {
            Ok(s) => Ok((p, s)),
            Err(e) => Err(format!("{}: {e}", p.display())),
        };
        all.into_iter().map(sum).collect()
    }

    /// That is read again, from the stick, and is as it was: LATE.
    fn read_late(&mut self, late: &R<Late>) -> R<()> {
        const CANT: &str = "what was written last can't be read back from the stick";
        let was = late.as_ref().map_err(|e| format!("{CANT}: {e}"))?;
        self.pc.read_again().map_err(|e| format!("{CANT}: {e}"))?;
        let now = self.late();
        let ends = self.pc.read_ends();
        if now.map_err(|e| format!("{CANT}: {e}"))? != *was {
            return Err("what was written last doesn't read back from the stick as it was".into());
        }
        ends.map_err(|e| format!("the stick can't be let go: {e}"))?;
        self.pc
            .log("what was written last reads back from the stick as it was");
        Ok(())
    }

    /// The stick is unmounted, and is told to write out its own memory.  No
    /// PASS or PARTIAL after all when it isn't there any more, or doesn't say
    /// that it did: what this run wrote last may not be on it, the mark as
    /// checked among it.  Where it didn't say so at once, that (LATE) is read
    /// back: after a reset a good answer says nothing of what was lost.  A run
    /// that failed already says so too.
    fn let_go(&mut self, end: End, late: R<Late>) -> End {
        if self.told_gone {
            self.marked = false;
            return end;
        }
        let kept = self.marked || matches!(end, End::Pass | End::Partial);
        let was = self.mute;
        let flushed = self.flush();
        let mut error = None;
        if let Said::Error(e) | Said::Passing(e) = &flushed {
            self.pc.log(&format!("the stick's own memory: {e}"));
            error = Some(format!("{NOT_SAID} ({e})"));
        }
        if self.mute && kept && !self.pc.stick_gone() {
            self.pc.say(&format!("This stick can't confirm that it has everything: waiting {WAIT_S} seconds for it."));
            self.pc.wait(WAIT_S);
        }
        if error.is_none() && flushed != Said::Done && kept && !self.pc.stick_gone() {
            error = self.read_late(&late).err();
        }
        let why = if self.pc.stick_gone() {
            "the stick was taken out before it said that it has all that was written to it".into()
        } else if let Some(e) = error {
            e
        } else {
            if self.mute && kept {
                self.notes.push(format!("This stick can't confirm that it has everything.  This run waited {WAIT_S} seconds for it at the end."));
            }
            if self.mute != was {
                self.result_again(&end);
            }
            return end;
        };
        self.marked = false;
        let why = format!("{why}.  {}", self.advice());
        let end = End::Fail(match end {
            // (It did say so before the read-back.)
            End::Fail(w) if w.starts_with(NOT_SAID) && why.starts_with(NOT_SAID) => w,
            // (A command to type stays a line of its own.)
            End::Fail(w) if w.contains('\n') => format!("{w}\nAnd then {why}."),
            End::Fail(w) => format!("{}.  And then {why}", bare(&w)),
            _ => why,
        });
        self.result_again(&end);
        end
    }

    /// (The log has the other result until here, and the one on the stick
    /// keeps it: the one in memory is named.)
    fn result_again(&mut self, end: &End) {
        self.logs = None;
        for l in self.result_lines(end) {
            self.pc.log(&l);
        }
    }

    /// What to do about a stick that didn't confirm what it was given.
    fn advice(&self) -> &'static str {
        if self.pc.stick_gone() {
            "Put it back in, start the PC from it, and back up again"
        } else {
            "Try again, and use another stick if it happens again"
        }
    }

    fn result_lines(&self, end: &End) -> Vec<String> {
        // (Commands to type are lines of their own, as they are.)
        let said = |w: &str, how: &dyn Fn(&str) -> String| -> Vec<String> {
            let mut l = w.lines();
            let mut t = vec![how(bare(l.next().unwrap_or_default())).replace(":.", ":")];
            t.extend(l.map(str::to_string));
            t
        };
        let mut t = vec![String::new()];
        match end {
            End::Pass => t.push("RESULT: PASS.  The backup is complete, and all of it was read back from the stick.".into()),
            End::Partial => {
                t.push("RESULT: PARTIAL.  What is in the backup was read back from the stick, but it lacks:".into());
                t.extend(self.missing.iter().map(|m| format!("  {m}")));
                t.extend(self.f.exclude.iter().map(|e| {
                    format!("  what is in {} ({}): you left it out", e.path(), size(e.bytes()))
                }));
                t.extend(self.f.refused.iter().map(|r| format!("  a restore will REFUSE it as it is: {r}")));
                t.extend(self.f.asks.iter().map(|r| format!("  a restore will need a decision: {r}")));
            }
            End::Dry => t.push("DRY RUN: every check is made.  Nothing was written, to the stick or to this PC's disks.".into()),
            End::Refused(w) => {
                t.extend(said(w, &|w| format!("STOPPED: {w}.")));
                t.push("Nothing was written: the stick and this PC's disks are as they were.".into());
            }
            End::Fail(w) if self.marked && self.mute => {
                t.push(format!("RESULT: FAIL, after the backup was read back and marked as checked.  What failed: {}.", bare(w)));
                t.push("Nothing was written to this PC's disks.".into());
            }
            End::Fail(w) if self.marked => {
                t.push(format!("RESULT: FAIL, but the backup itself is good: it was read back from the stick, and is marked as checked.  What failed after it: {}.", bare(w)));
                t.push("Nothing was written to this PC's disks.".into());
            }
            End::Fail(w) => {
                t.extend(said(w, &|w| {
                    format!("RESULT: FAIL.  Don't rely on this backup: {w}.")
                }));
                if self.storing {
                    t.push("What it stored so far stays on the stick.  The next backup of this PC uses what it can of it, and so may need less room and time.".into());
                }
                let old = if self.o.wipe {
                    ""
                } else {
                    "The older backups on the stick were not changed.  "
                };
                t.push(format!("{old}Nothing was written to this PC's disks."));
            }
        }
        if matches!(end, End::Pass | End::Partial) {
            t.extend(
                self.f
                    .degraded
                    .iter()
                    .map(|(_, w)| format!("WARNING: {w}.")),
            );
        }
        t.extend(self.warnings.iter().map(|w| format!("WARNING: {w}.")));
        t.extend(self.where_log());
        t.extend(self.notes.iter().cloned());
        if matches!(end, End::Pass | End::Partial) {
            t.push("You can turn this PC off now, and then take the stick out.".into());
        }
        t
    }

    /// Where the log of a run that wrote is.  The one in memory has all of it
    /// too, and is the only one when the stick is gone or got no folder for it.
    fn where_log(&self) -> Option<String> {
        let on_stick = self.logs.as_ref().filter(|_| !self.pc.stick_gone());
        let on_stick = on_stick.and_then(|d| d.strip_prefix(self.pc.top()).ok().map(Path::display));
        self.wrote.then(|| match on_stick {
            Some(d) => format!("Logs: {d} on the stick's {NAME} partition."),
            None => format!("Logs: {LOG} (in memory: gone at shutdown)."),
        })
    }

    fn result(&mut self, end: &End) {
        for l in self.result_lines(end) {
            self.pc.say(&l);
        }
    }
}

impl Found {
    /// What the last run noted, if it is of what was stored since the newest
    /// backup.
    fn noted_since(&self) -> Option<&LastRun> {
        self.noted.as_ref().filter(|r| r.after == self.newest)
    }

    /// What a backup that leaves out OUT may add to the stick.
    fn adds_without(&self, out: &[Excluded]) -> Adds {
        let bytes = |l: &[Excluded]| l.iter().map(Excluded::bytes).sum::<u64>();
        // What the last backup left out and this one doesn't is new; what it
        // is the other way round doesn't count as saved by then.
        let either = bytes(&room::joined(out, &self.last_out));
        let now = bytes(out);
        let then = either.saturating_sub(bytes(&self.last_out));
        let stored = match self.noted_since() {
            Some(r) if !room::leaves_more(out, &r.left_out) => {
                self.stored.bytes.saturating_sub(r.other)
            }
            _ => 0,
        };
        Adds {
            used: self.used.saturating_sub(now),
            fresh: either.saturating_sub(now),
            last: self.last.map(|l| l.saturating_sub(then)),
            stored,
        }
    }

    /// Whether what was stored may be deleted, if this run leaves out OUT:
    /// there is no backup and no trace of one, and the run that stored it is
    /// known to have saved more, or to have filled the stick.
    fn may_go(&self, out: &[Excluded]) -> bool {
        let r = self.noted_since();
        self.none_yet
            && self.stored.bytes > 0
            && r.is_some_and(|r| r.full || room::leaves_more(out, &r.left_out))
    }

    /// `room::short` once what was stored is deleted.
    fn short_anew(&self, free: Free, out: &[Excluded]) -> Option<String> {
        let free = Free {
            bytes: free.bytes.saturating_add(self.stored.bytes),
            inodes: free.inodes.saturating_add(self.stored.inodes),
        };
        let adds = Adds {
            stored: 0,
            ..self.adds_without(out)
        };
        room::short(free, adds)
    }

    /// The disks' kernel names.
    fn disks_named(&self) -> Vec<String> {
        let d = self.source.arr_at(&["disks"]).iter();
        d.filter_map(|d| d.get_str("name").map(str::to_string))
            .collect()
    }
}

/// Whether S is the snapshot first saved as FIRST: a tag change saves it anew.
fn of(s: &Snapshot, first: &str) -> bool {
    s.id == first || s.original.as_deref() == Some(first)
}

/// The key that gives the signal SIG.
fn key_of(sig: &str) -> Option<&'static str> {
    match sig {
        "SIGINT" => Some("Ctrl-C"),
        "SIGQUIT" => Some("Ctrl-\\"),
        _ => None,
    }
}

fn words(s: &str) -> Vec<String> {
    s.split(' ').map(str::to_string).collect()
}

/// The strings of V's list K.
fn strings(v: &Value, k: &str) -> Vec<String> {
    let l = v.arr_at(&[k]).iter();
    l.filter_map(|s| s.as_str().map(str::to_string)).collect()
}

/// How the confirm screen names the disks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Disks {
    /// Name, model, size and serial, and why one is left alone; a line each.
    InWords,
    ByName,
    Counted,
}

/// A part of the confirm screen in T, after a blank line: HEAD, and its lines L.
fn part(t: &mut Vec<String>, head: &str, l: Vec<String>) {
    if !l.is_empty() {
        t.push(String::new());
        t.extend((!head.is_empty()).then(|| head.to_string()));
        t.extend(l.into_iter().map(|l| format!("  {l}")));
    }
}

fn disk_name(d: &Value) -> &str {
    let s = |k: &str| d.get_str(k).map(str::trim).filter(|s| !s.is_empty());
    s("dev").or(s("name")).unwrap_or("?")
}

/// A disk as the person tells it apart.
fn disk_words(d: &Value) -> String {
    named(
        disk_name(d),
        d.get_str("model"),
        d.get_u64("size_bytes"),
        d.get_str("serial"),
    )
}

/// The disk DEV in words, the stick's too.
pub(super) fn named(
    dev: &str,
    model: Option<&str>,
    bytes: Option<u64>,
    serial: Option<&str>,
) -> String {
    let s = |t: Option<&str>| {
        t.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| !t.is_empty())
    };
    let mut t = vec![s(model).unwrap_or("no model name".into())];
    t.extend(bytes.map(size));
    t.extend(s(serial).map(|s| format!("serial {s}")));
    format!("{dev} ({})", t.join(", "))
}

/// A pool's device that isn't in order.
fn vdev_words(v: &Value) -> String {
    let s = |k: &str| v.get_str(k).unwrap_or("");
    match v.as_str() {
        Some(t) => t.to_string(),
        None => format!("{} {}", s("vdev"), s("state")).trim().to_string(),
    }
}

/// The folder name of a PC that has no install ID: by its root file system,
/// or the ZFS pool of it.  The pool's ID, not the dataset's: an update that
/// starts another boot environment must not make it another PC.
fn own_id(source: &Value, layout: &Value) -> Option<String> {
    let root = source.str_at(&["root", "dataset"]).map(|d| {
        let pool = d.split('/').next().unwrap_or(d);
        ("zfs_member", "pool_name", pool.to_string())
    });
    let dev = source
        .str_at(&["root", "dev"])
        .map(|d| d.strip_prefix("/dev/").unwrap_or(d).to_string());
    for d in layout.arr_at(&["storage", "disks"]) {
        for p in d.arr_at(&["partitions"]).iter().chain([d]) {
            let Some(c) = p.get("content") else { continue };
            let mine = match (&root, &dev) {
                (Some((ty, key, pool)), _) => {
                    c.get_str("type") == Some(ty) && c.get_str(key) == Some(pool)
                }
                (None, Some(dev)) => p.get_str("name") == Some(dev),
                _ => false,
            };
            if mine {
                let id = c.get_str("uuid").filter(|u| !u.is_empty())?;
                return Some(format!("root-{id}"));
            }
        }
    }
    None
}

/// How to restore by hand, for the README: the PC's folder ID, the snapshot
/// SNAP, and the DISKS that were backed up.
fn restore_words(id: &str, snap: &str, disks: &[String]) -> Vec<String> {
    let to = |d: &String| format!("     --map {d}=/dev/{d} --erase /dev/{d} --only-disk {d} \\");
    let mut t = [
        "1. Start the PC from this stick: BackOtter's restore opens by itself.",
        "   Or by hand, from the stick's shell:",
        "2. mkdir -p /mnt/bko-stick; mount -t ufs -o ro /dev/ufs/BKOBACKUP /mnt/bko-stick",
        "   (unplug any other BackOtter stick first)",
        &format!("3. M=/mnt/bko-stick/backotter/machines/{id}"),
        "   put the password in a file in memory, /tmp/pw say, then",
        "   mkdir -m 700 /tmp/bko; bko-holt snapshot-layout /tmp/bko/layout.json \\",
        &format!("     --repo $M/repo --password-file /tmp/pw --snapshot {snap}"),
        "4. bko-holt load /tmp/bko/layout.json \\",
    ]
    .map(str::to_string)
    .to_vec();
    t.extend(disks.iter().map(to));
    t.extend(
        [
            "     --archiver rustic-bko --repo $M/repo --password-file /tmp/pw \\",
            &format!("     --snapshot {snap}"),
            "   prints the plan.  The disk named after = , and again after --erase and",
            "   after --only-disk, is ERASED and restored onto.  As written, that is the",
            "   disk of that name: names can change, so compare the serial numbers, and",
            "   for another disk change all three.  Then run it again with",
            "   --through restore --commit, then with --through close --commit.",
        ]
        .map(str::to_string),
    );
    t
}

/// `bko-holt stick-backup`.
pub fn main(args: &[String]) -> u8 {
    let o = match parse(args) {
        Ok(o) => o,
        Err(e) => {
            eprint!("bko-stick-backup: {e}\n\n{USAGE}");
            return 2;
        }
    };
    if o.help {
        print!("{USAGE}");
        return 0;
    }
    real::main(&o)
}
