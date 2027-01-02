//! The Restore with its Cancel?, Done and Failure (rescue-screens.md,
//! sections 9, 10a and 10b), a stage's help, and the restore log
//! (rescue-tui.md, RT12).
//!
//! - The runs are Review's (`App::reviewed`): one `--through close
//!   --commit --expect-plan`, or Start again's three, or Try again's and
//!   Install without an entry's stage by stage.  Each is started on its
//!   own (sys.rs's `How`): detached in a real restore (`systemd-run`,
//!   else a session of its own), a direct child in a dry run, its events
//!   to a 0600 file in the session's directory, followed a tick at a time
//!   (at most EVENTS_PER_TICK) by demo.rs's `Follow`.
//! - A dry run stops its child at once unless `start` says `dry_run` true
//!   and `commit` false, or once a command runs (holt-json.md, "The
//!   flow" 6).  A restore whose `start` doesn't say `commit` true, or names
//!   another plan's hash or bko-holt's version, isn't the run asked for:
//!   Failure, never Done (Principle 6).
//! - Cancel asks first; Stop sends SIGTERM to load's pid as its lock
//!   names it (pid and start time), checked against `start`'s pid, never a
//!   group (J7); a dry run's child, ours and not reaped, by its pid.
//! - Done only when every run ended 0 with every stage it named through;
//!   anything else is Failure, with the stage's help.  Try again runs
//!   status's `next` to `close` a stage at a time, within this session
//!   (J14 interim: after a reboot only Start again).
//! - The log (bko-holt's own, `start.log`) is saved on the stick, gzipped,
//!   in the machine's `restore-logs/` (the newest LOGS_KEPT kept, at most
//!   LOG_GZ_MAX), and in RAM; a dry run writes nothing to the stick.
//! - A log whose stamp isn't later than every other log there removes
//!   none (holt-json.md's open question 26): a clock is wrong, this
//!   computer's or the one that saved the later log, and "newest" can't be
//!   told.  The end screen says so, with the latest stamp, or in short
//!   when its box has no room (`fit_log`).  The log just written is never
//!   removed.  A log from the future stops the removal until it is copied
//!   off, so there may be more than LOGS_KEPT.
//! - While a detached load runs, the session's files are kept for it
//!   (`Session::keep`) and `run.json` beside the sessions says where, so a
//!   bko-rescue started again follows it and wipes them once it is gone.
//!   The runs after it are only in our memory, so run.json says how many
//!   there are: one followed to its end is Done only when it was the last,
//!   else the screen leads to the first one, whose Resume goes on.
//! - run.json also names us (`owner`): while we are open another
//!   bko-rescue only looks on, from run to run, and wipes, restarts and
//!   goes on with nothing (QA 4).
//! - run.json is written before a run is started, with its systemd unit,
//!   and again with its pid at once where the system says it, else when
//!   its `start` does.  Until then a later bko-rescue asks systemd whether
//!   it runs, and does nothing on a doubt (`earlier_run`).
//! - What bko-holt warned of, in any of the restore's runs, is on its last
//!   screen: a warning may be of the next start (QA 6).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::demo::{self, Failure, Follow, State, Warning};
use crate::json;
use crate::term::profile::Os;
use crate::text::{cap, Clean};
use crate::ui::{Act, Answer, Button, Chrome, Message, Progress, Question, TextView, Tick, Ui};

use super::holt_args::{HoltCmd, Load, Stage};
use super::plan::{self, Plan, SNAPSHOTS, STAGES};
use super::strings as s;
use super::sys::{self, Cmd, How, Running, Sys};
use super::{time, wait, write_new, App, Go, Step};

fn o(x: &str) -> Clean {
    Clean::ours(x)
}

// Buttons.
pub(crate) const B_CANCEL: usize = 60;
pub(crate) const B_LOG: usize = 61;
pub(crate) const B_HELP: usize = 62;
pub(crate) const B_TRY: usize = 63;
pub(crate) const B_POWER: usize = 64;
pub(crate) const B_RESTART: usize = 65;
pub(crate) const B_REPORT: usize = 66;
pub(crate) const B_RAW: usize = 67;
pub(crate) const B_FIX: usize = 68;
pub(crate) const B_STOP: usize = 69;
pub(crate) const B_LEAVE: usize = 70;
pub(crate) const B_COMMANDS: usize = 71;
pub(crate) const B_ANYWAY: usize = 72;
pub(crate) const B_FOLLOW: usize = 73;
pub(crate) const B_FIRST: usize = 74;
pub(crate) const B_WARNINGS: usize = 75;
pub(crate) const B_LOOK: usize = 76;
pub(crate) const B_TO_DO: usize = 77;
pub(crate) const B_MISSING: usize = 78;

/// The most of the events file read at each look (rescue-tui.md: the
/// follower reads 4 MiB a tick).
pub const EVENTS_PER_TICK: usize = 4 * 1024 * 1024;
/// How often the screen looks at the events.
pub const TICK_MS: u64 = 250;
/// How many looks, a tick apart, a followed restore's next run gets
/// before the screen says it is waited for: its bko-rescue starts it
/// within a tick or two, as a rule.
const NEXT_LOOKS: usize = 6;
/// How many warnings a line Ui's end screen lists before < Warnings >.
const WARNED_PLAIN: usize = 5;
/// The log view's lines (rescue-screens.md, "9. Restore": its last 200).
pub const LOG_LINES: usize = 200;
/// The most of an end screen's text: WARNED_PLAIN warnings and the rest.
const END_TEXT: usize = cap::PROBLEM * 8;
/// What of a log is read for the view.
pub const LOG_VIEW_MAX: usize = 512 * 1024;
/// The restore log on the stick: at most this much compressed, the newest
/// LOGS_KEPT kept (stick-config.md, "Restore logs"), or more under a wrong
/// clock (`logs_to_remove`).
pub const LOG_GZ_MAX: u64 = 2 * 1024 * 1024;
pub const LOGS_KEPT: usize = 10;
/// What of bko-holt's log is saved, at most, before compressing.
pub const LOG_READ_MAX: usize = 32 * 1024 * 1024;
/// Where restore logs go on the stick, under the machine's folder.
pub const LOGS_DIR: &str = "restore-logs";
/// Where every `bko-holt load --commit` that gets past its checks, in text
/// mode too, writes as it begins (exec.rs); a plan or a status never does.
/// In bko-holt's RUN_DIR (`App::run_dir`), which isn't the same everywhere.
pub const LOAD_LOG: &str = "log/load.log";
/// Time left is the rate over this long (rescue-screens.md, "9. Restore":
/// "the rate over the last minute of `progress`").
pub const RATE_WINDOW_MS: u64 = 60_000;
/// Lines of a stage's error Failure shows; Raw output has the rest.
pub const ERROR_LINES: usize = 6;
/// The boot loader's programs whose failure in the boot stage Help offers
/// "Install without an entry" for (rescue-screens.md, "A stage's command
/// failed"), beside holt's own `efi_vars`.
pub const BOOT_PROGRAMS: &[&str] = &["grub-install", "grub2-install", "efibootmgr"];
/// A dry run's Done offers Leave and the commands, never Restart or Power
/// off: `sudo bko-rescue --dry-run` runs on installed systems too (a
/// default taken: the mock is a restore's).
pub const DRY_RUN_RESTARTS: bool = false;
/// The file beside the sessions that says a detached load is running,
/// and in which session's files.
pub const RUN_JSON: &str = "run.json";
/// The most of run.json read.
const RUN_JSON_MAX: usize = 64 * 1024;
/// The most of bko-holt's lock read.
const LOCK_MAX: usize = 4096;

/// Each platform's restart and power off (*Check* each on the images at
/// RT13).
pub fn restart_argv(os: Os) -> &'static [&'static str] {
    match os {
        Os::Linux | Os::Illumos => &["reboot"],
        // (-q: no asking the running programs first, as the launcher's
        // menu restarts: no desktop here to answer them.)
        Os::Haiku => &["shutdown", "-r", "-q"],
        _ => &["shutdown", "-r", "now"],
    }
}

pub fn power_off_argv(os: Os) -> &'static [&'static str] {
    match os {
        Os::Linux | Os::Illumos => &["poweroff"],
        Os::Haiku => &["shutdown", "-q"],
        Os::OpenBsd => &["shutdown", "-hp", "now"],
        Os::MacOs => &["shutdown", "-h", "now"],
        _ => &["shutdown", "-p", "now"],
    }
}

/// The problems whose key is asked for again after the wipe (open
/// question 25): a passphrase, or a kept header's.
pub const KEYS_ASKED_AGAIN: &[&str] = &["key_needed", "kept_header_key_needed"];

/// What runs once the keys asked for again are typed (`App::key_retry`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    /// Failure's Try again.
    Again,
    /// Install without an entry.
    NoEntry,
}

/// Whether the erase that Review confirmed has begun (`App::wipe`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wipe {
    /// No run has begun it: the disks are as they were (`Seen`).
    Due,
    /// The run's events broke off before they said.
    Unsure,
    /// The partition stage ran a command, and didn't end.  Its first one
    /// may only let go of what holds the disks, or be the first disk's
    /// wipefs: each disk is as it was, or wiped.
    Begun,
    /// The partition stage ended, or no erase was confirmed (Go on).
    Past,
}

impl Wipe {
    /// What a run that includes the partition stage says of it, by its events
    /// F.  bko-holt writes a command's event before it runs it, so with no
    /// such event the disks are as they were.  No end, or an end 0 without
    /// the stage, doesn't say: events can be lost (a full RAM disk).
    pub(crate) fn after(f: &Follow) -> Wipe {
        let part = f.stages.iter().find(|x| x.name.as_str() == "partition");
        let state = part.map(|x| x.state);
        let later = f.stages.iter().any(|x| !matches!(x.name.as_str(), "close" | "partition") && x.ran > 0);
        if later || matches!(state, Some(State::Done | State::Skipped | State::SkippedWhy)) {
            return Wipe::Past;
        }
        if part.is_some_and(|x| x.ran > 0) {
            return Wipe::Begun;
        }
        let nothing_ran = f.refusal.is_some() || f.ended.is_some_and(|e| e != 0) || state == Some(State::Would);
        if f.error.is_none() && nothing_ran { Wipe::Due } else { Wipe::Unsure }
    }
}

/// The disks a confirmed erase is for, as they were on Review, or as Try
/// again found them when it last began that erase.  Try again erases them
/// without asking only where nothing but this session's own runs changed
/// them since: anything else, or anything it can't tell, is asked anew.
#[derive(Clone, Debug)]
pub struct Seen {
    status: plan::Status,
    disks: Vec<plan::Disk>,
    /// A partition stage of this session's began since: it takes
    /// bko-holt's marks off before its first command.
    unmarked: bool,
    /// A run before it may have erased them already: an erase begun anew.
    erased: bool,
    /// A run of ours since may have closed what was open: a command of it
    /// ended well, or it doesn't say.
    let_go: bool,
}

impl Seen {
    pub(crate) fn new(status: plan::Status, disks: Vec<plan::Disk>) -> Seen {
        Seen { status, disks, unmarked: false, erased: false, let_go: false }
    }

    /// Whether status ST has only what this session's runs leave.  A restore
    /// made since by hand (text mode takes no lock) leaves marks of its own,
    /// or takes off those that were there.  Our close makes what is open
    /// less, never more, and none of it where no command of ours ended well.
    pub(crate) fn holds(&self, st: &plan::Status, wipe: Wipe) -> bool {
        let was = &self.status;
        let marks = |x: &plan::Status| (x.partitioned.clone(), x.restore_started, x.restore_complete, x.booted, x.snapshot.clone());
        let none = marks(st) == marks(&plan::Status::default());
        let marks_ok = match wipe {
            Wipe::Due if !self.unmarked => marks(st) == marks(was),
            Wipe::Unsure if !self.unmarked => none || marks(st) == marks(was),
            _ => none,
        };
        let open_ok = match (&was.open_what, &st.open_what) {
            (Some(a), Some(b)) => b.iter().all(|x| a.contains(x)) && (self.let_go || a.is_empty() || !b.is_empty()),
            (a, b) => a == b,
        };
        marks_ok && open_ok && (wipe != Wipe::Due || st.ours == was.ours)
    }

    /// Whether each disk holds what it did, by plan P's candidates and
    /// status ST, or, once the partition stage may have run, nothing.  What
    /// a file system uses may change as our close unmounts it, so it counts
    /// only where nothing was open.
    pub(crate) fn holds_disks(&self, p: &Plan, st: &plan::Status, wipe: Wipe) -> bool {
        let shut = self.status.open_what.as_ref().is_some_and(Vec::is_empty);
        let on = |d: &plan::Disk| -> Vec<_> {
            d.contents.iter().map(|c| (c.dev.clone(), c.kind.clone(), c.label.clone(), c.size_bytes, c.used_bytes.filter(|_| shut))).collect()
        };
        self.disks.iter().all(|was| {
            let Some(now) = p.candidate(&was.node) else { return false };
            let ours = |x: &plan::Status| x.ours.contains(&was.node);
            let same = now.blank == was.blank && on(now) == on(was) && ours(st) == ours(&self.status);
            now.unread == was.unread && (same || wipe != Wipe::Due && now.contents.is_empty())
        })
    }
}

/// A stage on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Waiting,
    Running,
    Done,
    /// A dry run's: its commands would run.
    Would,
    Skipped,
    Failed,
    Stopped,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub name: String,
    pub mark: Mark,
    pub took_ms: Option<u64>,
    /// A dry run's commands that would run.
    pub would: usize,
    /// A dry run's restore stage: what its archiver, run read-only, says
    /// a restore would copy (holt-json.md's open question 5).
    pub would_restore: Option<demo::WouldRestore>,
}

impl Row {
    fn new(name: &str, mark: Mark) -> Row {
        Row { name: name.to_string(), mark, took_ms: None, would: 0, would_restore: None }
    }
}

/// How the runs ended.
#[derive(Clone, Debug)]
pub enum End {
    Done,
    Stopped { stage: Option<String> },
    Failed { stage: Option<String>, code: String, what: String, failure: Option<Box<Failure>> },
    /// The run stopped after partitioning for a restart (bko-holt's
    /// `restart_needed`, exit 6: Haiku sees new partitions only at boot);
    /// after it, Go on carries on from NEXT.
    Restart { next: String },
    /// An earlier bko-rescue's run, followed, is through, and wasn't the
    /// restore's last: what comes after it was that bko-rescue's to start.
    /// KNOWN false: its run.json didn't say, so it may have been.
    Step { known: bool },
}

/// Where the restore log went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogAt {
    /// On the stick: the machine's folder and the file's name there; and,
    /// when another log there is stamped as late or later (a wrong clock:
    /// holt-json.md's open question 26), this log's stamp and the latest
    /// other, and no log was removed.
    Stick { dir: String, file: String, clock: Option<(String, String)> },
    /// In RAM only, and why not on the stick.
    Ram { path: String, why: String },
    None(String),
}

/// One `bko-holt load` running, or ended, and what its events said.
pub struct Run {
    job: Box<dyn Running>,
    pub follow: Follow,
    buf: Vec<u8>,
    t0: Instant,
    drained: bool,
    pub exit: Option<Option<i32>>,
    pub events: PathBuf,
    /// The plan hash it was given (`--expect-plan`), and whether it was to
    /// commit: what its `start` must say.
    expect: Option<String>,
    commit: bool,
    dry_run: bool,
    /// It was stopped by us for not being the run asked for.
    killed: Option<String>,
    /// Its `keys_done` came and the secrets were wiped (`wipe_at_keys_done`).
    keys_wiped: bool,
}

impl Run {
    fn ms(&self) -> u64 {
        u64::try_from(self.t0.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn pid(&self) -> Option<u32> {
        self.follow.pid.and_then(|p| u32::try_from(p).ok())
    }

    /// One look: whether it ended, then new events (read after the end
    /// is seen, so a read to the end after it has every event).  A dry
    /// run that isn't one is stopped at once.
    fn poll(&mut self) {
        if !self.drained {
            if self.exit.is_none() {
                self.exit = self.job.ended(self.pid());
            }
            let at_end = if self.follow.error.is_some() {
                true
            } else {
                self.buf.clear();
                let end = self.job.read(&mut self.buf, EVENTS_PER_TICK);
                let ms = self.ms();
                self.follow.feed(&self.buf, ms);
                end
            };
            if self.dry_run && self.killed.is_none() {
                let why = self.follow.error.as_ref().map(|e| e.as_str().to_string()).or_else(|| self.follow.not_dry().map(|_| s::NOT_ASKED.to_string()));
                if let Some(w) = why {
                    self.killed = Some(w);
                    self.job.kill();
                    self.exit = self.job.ended(self.pid());
                }
            }
            if self.exit.is_some() && at_end {
                self.drained = true;
            }
        }
    }

    fn finished(&self) -> bool {
        self.drained
    }
}

/// What bko-holt warned of over a restore's runs: how many warnings, and
/// the texts its runs kept (`Follow::warned`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Warned {
    n: usize,
    kept: Vec<Warning>,
    /// The snapshots the last run that makes some left out, and whether it left
    /// something of one.
    missing: Vec<Warning>,
    has_kept: bool,
}

impl Warned {
    /// Run F's too.  One an earlier run gave is the same one: a stage that
    /// runs again warns again.
    pub(crate) fn add(&mut self, f: &Follow) {
        let had = self.kept.len();
        for w in &f.warned {
            if !self.kept[..had].contains(w) {
                self.n += 1;
                self.kept.push(w.clone());
            }
        }
        self.n += f.warnings.saturating_sub(f.warned.len());
        let restores = f.stages.iter().any(|x| matches!(x.name.as_str(), "restore" | SNAPSHOTS) && x.state == State::Done);
        if restores || f.missing.is_some() {
            self.missing = f.missing.clone().unwrap_or_default();
            self.has_kept = f.kept;
        }
    }

    fn n(&self) -> usize {
        self.n + self.missing.len()
    }

    fn all(&self) -> impl Iterator<Item = &Warning> {
        self.missing.iter().chain(&self.kept)
    }

    /// Each kept one's lines in a list, the commands' first: the archiver's
    /// are of a file, a command's may be of the next start.
    fn items(&self) -> impl Iterator<Item = String> + '_ {
        let inner = usize::from(crate::widgets::TEXT_W).saturating_sub(4);
        let of = |cmd: bool| self.all().filter(move |w| w.cmd == cmd);
        of(true).chain(of(false)).map(move |w| {
            let lines: Vec<String> = crate::text::wrap(&w.text, inner).iter().map(|l| l.as_str().to_string()).collect();
            format!("  - {}", lines.join("\n    "))
        })
    }

    /// The ways an end screen may say it, the one that shows the most
    /// first.  A warning shown is whole: what matters may be at its end.
    /// The last two only count them, the very last in the blank line's
    /// place, so that a screen already full stays as it is.
    fn ways(&self, full: bool) -> Vec<Way> {
        let n = self.n();
        if n == 0 {
            return vec![Way { text: "\n".to_string(), more: false, cmds: true }];
        }
        let cmds = self.all().filter(|w| w.cmd).count();
        let most = if full { usize::from(crate::widgets::MAX_BODY) } else { WARNED_PLAIN };
        let items: Vec<String> = self.items().take(most).collect();
        let mut v: Vec<Way> = (1..=items.len())
            .rev()
            .map(|k| Way { text: format!("\n{}\n{}\n\n", s::warned(n, k < n), items[..k].join("\n")), more: k < n, cmds: k >= cmds })
            .collect();
        let see = s::warned_see(n);
        v.extend([format!("\n{see}\n\n"), format!("{see}\n")].map(|text| Way { text, more: true, cmds: cmds == 0 }));
        v
    }

    /// All that are kept, for a text view.
    fn lines(&self) -> Vec<Clean> {
        let mut t = s::warned(self.n(), false);
        for i in self.items() {
            t.push('\n');
            t.push_str(&i);
        }
        let more = self.n().saturating_sub(self.all().count());
        if more > 0 {
            t.push('\n');
            t.push_str(&s::warned_more(more));
        }
        if self.has_kept {
            t.push_str("\n\n");
            t.push_str(s::SNAPSHOT_KEPT);
        }
        Clean::text(&t, usize::MAX).lines()
    }
}

/// What bko-holt warned of, as an end screen says it between its stages
/// and the rest (`Warned::ways`).
#[derive(Clone, Default)]
struct Way {
    text: String,
    /// < Warnings > has more of them.
    more: bool,
    /// All that commands gave are shown.
    cmds: bool,
}

/// The bko-rescue that started a restore, by its process: its pid and,
/// where it can be read (`Sys::proc_start`), its start time, so that a
/// pid used again isn't taken for it.
#[derive(Clone, Debug)]
struct Owner {
    pid: Option<u32>,
    start: Option<String>,
}

impl Owner {
    /// Its pid while it is open.  With no start times to compare (off
    /// Linux, an older bko-rescue's run.json) any process of that pid
    /// counts as it: nothing of an open one is ever deleted.
    fn open(&self, sys: &dyn Sys) -> Option<u32> {
        let pid = self.pid.filter(|p| *p != std::process::id() && sys.alive(*p))?;
        match (&self.start, sys.proc_start(pid)) {
            (Some(was), Some(is)) if *was != is => None,
            _ => Some(pid),
        }
    }
}

/// run.json, read: the run its bko-rescue started last.
struct RunFile {
    dir: PathBuf,
    events: PathBuf,
    stderr: PathBuf,
    pid: Option<u32>,
    /// The systemd unit it runs in, or was to be started in.
    unit: Option<String>,
    host: Option<String>,
    steps_left: Option<u64>,
    /// The stages the runs before it did or passed over.
    before: Vec<(String, Mark)>,
    owner: Owner,
}

/// run.json's bytes B; None when they name no session of a bko-rescue's
/// under BASE.
fn run_file(base: &Path, b: &[u8]) -> Option<RunFile> {
    let v = json::parse(std::str::from_utf8(b).ok()?.trim()).ok()?;
    let path = |k: &str| v.get_str(k).map(PathBuf::from);
    let dir = path("session").filter(|d| d.parent() == Some(base))?;
    let name = dir.file_name()?.to_str().filter(|n| n.starts_with("s-"))?;
    let (events, stderr) = (path("events").filter(|p| p.starts_with(&dir))?, path("stderr").filter(|p| p.starts_with(&dir))?);
    let pid = |v: Option<u64>| v.and_then(|p| u32::try_from(p).ok());
    let owner = match v.get("owner") {
        Some(o) => Owner { pid: pid(o.get_u64("pid")), start: o.get_str("start").map(str::to_string) },
        // An older bko-rescue's: its session's name has its pid.
        None => Owner { pid: name.split('-').nth(1).and_then(|p| p.parse().ok()), start: None },
    };
    let rows = |k: &str, m: Mark| -> Vec<(String, Mark)> {
        let list = v.get_arr(k).map(Vec::as_slice).unwrap_or_default();
        list.iter().filter_map(json::Value::as_str).map(|x| (x.to_string(), m)).collect()
    };
    let mut before = rows("done", Mark::Done);
    before.extend(rows("skipped", Mark::Skipped));
    let (host, steps_left) = (v.get_str("host").map(str::to_string), v.get_u64("steps_left"));
    let unit = v.get_str("unit").filter(|u| sys::is_unit_name(u)).map(str::to_string);
    Some(RunFile { events, stderr, pid: pid(v.get_u64("pid")), unit, host, steps_left, before, owner, dir })
}

/// run.json as it is now, when it names a session of a bko-rescue's.
fn run_json(sys: &dyn Sys) -> Option<RunFile> {
    let base = sys.run_base();
    run_file(&base, &sys.read(&base.join(RUN_JSON), RUN_JSON_MAX)?)
}

/// F's run: its pid, run.json's (there once it was started, where the
/// system says it), else its events' start; and whether its end came, from
/// the file's last EVENTS_PER_TICK (a long run's begins mid-line there).
fn load_of(sys: &dyn Sys, f: &RunFile) -> (Option<u32>, bool) {
    let tail = sys.read_tail(&f.events, EVENTS_PER_TICK).unwrap_or_default();
    let (start, ended) = scan_tail(&tail, tail.len() < EVENTS_PER_TICK);
    (f.pid.or(start.and_then(|p| u32::try_from(p).ok())), ended)
}

/// F's run has no pid and hasn't said anything yet: its bko-rescue may
/// still be starting it.
fn not_begun(sys: &dyn Sys, f: &RunFile) -> bool {
    f.pid.is_none() && sys.read_tail(&f.events, 1).is_none_or(|b| b.is_empty())
}

/// N of a run's `events-N`.
fn run_no(events: &Path) -> Option<usize> {
    events.file_name()?.to_str()?.strip_prefix("events-")?.parse().ok()
}

/// run.json gone, if it names the session DIR.
fn remove_run_json(base: &Path, dir: &Path) {
    let at = base.join(RUN_JSON);
    if std::fs::read(&at).ok().and_then(|b| run_file(base, &b)).is_some_and(|f| f.dir == dir) {
        let _ = std::fs::remove_file(at);
    }
}

/// Another bko-rescue's restore, followed from its run.json.
#[derive(Clone, Debug)]
pub struct Attached {
    /// Its session's directory, wiped here once the run followed ended
    /// and its bko-rescue is gone (`over`).
    pub dir: PathBuf,
    /// The runs it had still to start after this one; None: its run.json
    /// doesn't say (an older bko-rescue's).
    pub steps_left: Option<u64>,
    owner: Owner,
    /// Its bko-rescue's pid, when that was open at the last look
    /// (`end_other`).
    open: Option<u32>,
    over: bool,
    /// Its secrets were wiped here, at `keys_done`.
    keys_wiped: bool,
}

impl Attached {
    /// Whether RUN, followed to its end, was the restore's last: as
    /// run.json says, else only when it was a whole restore by itself.
    fn was_last(&self, run: Option<&Follow>) -> bool {
        match self.steps_left {
            Some(n) => n == 0,
            None => run.and_then(Follow::named).is_some_and(|n| plan::stages_of(false).all(|x| n.contains(&x))),
        }
    }
}

/// What a followed restore's bko-rescue did after the run followed.
enum Other {
    /// It started this one, or went while it did (`not_begun`).
    Next(Box<RunFile>),
    /// It is open (its pid), and hasn't started its next yet.
    Between(u32),
    /// It starts no more: it ended the restore (its pid, still open), or
    /// is gone.
    Over(Option<u32>),
}

/// `Other` for R, its followed run through.  Whether its bko-rescue is
/// open is looked at first: one gone by then has written its last
/// run.json.
fn other(sys: &dyn Sys, r: &Restore) -> Other {
    let Some(a) = &r.attached else { return Other::Over(None) };
    let open = a.owner.open(sys);
    match (run_json(sys).filter(|f| f.dir == a.dir), open) {
        (Some(f), Some(pid)) if not_begun(sys, &f) => Other::Between(pid),
        (Some(f), _) if r.is_next(sys, &f) => Other::Next(Box::new(f)),
        (Some(_), Some(pid)) => Other::Between(pid),
        (_, open) => Other::Over(open),
    }
}

/// The Restore: its runs, the one running, the stages as shown.
pub struct Restore {
    pub runs: Vec<Load>,
    pub next: usize,
    /// More runs may come after them: bko-holt's status says which, once they
    /// are through (`Status::ask_again`).
    pub ask_again: bool,
    pub run: Option<Run>,
    pub rows: Vec<Row>,
    pub t0: Instant,
    /// When it began, by the system's clock (seconds), and how long it
    /// took (ms): Done's "in 36 min".
    pub began: i64,
    pub took_ms: Option<u64>,
    pub stop_asked: bool,
    pub end: Option<End>,
    pub log: Option<LogAt>,
    /// The last run's events and stderr, for Failure's raw output and the
    /// report.
    pub last: Option<Follow>,
    pub stderr: Vec<Clean>,
    pub events: Option<PathBuf>,
    /// The systemd unit of the run started, or followed, last.
    unit: Option<String>,
    /// Commands a dry run showed, every run's.
    pub would: usize,
    pub cmds: Vec<Clean>,
    samples: VecDeque<(u64, u64)>,
    /// Followed from another bko-rescue's run.json: no Try again.
    pub attached: Option<Attached>,
}

impl Restore {
    /// Its runs, and the stages as they were before them (`before`: a
    /// resume's, Try again's): the rest wait.
    pub fn new(runs: Vec<Load>, before: &[(String, Mark)]) -> Restore {
        let mark = |n: &str| before.iter().find(|(d, _)| d == n).map(|x| x.1);
        let rows = plan::stages_of(mark(SNAPSHOTS).is_some()).map(|n| Row::new(n, mark(n).unwrap_or(Mark::Waiting))).collect();
        Restore {
            runs,
            next: 0,
            ask_again: false,
            run: None,
            rows,
            t0: Instant::now(),
            began: 0,
            took_ms: None,
            stop_asked: false,
            end: None,
            log: None,
            last: None,
            stderr: Vec::new(),
            events: None,
            unit: None,
            would: 0,
            cmds: Vec::new(),
            samples: VecDeque::new(),
            attached: None,
        }
    }

    /// holt-json.md's open question 25 (approved 2026-12-10 by the user):
    /// once the run's `keys_done` came, the session's secret files (OWN's)
    /// are wiped, at the look that read it, before the boot stage goes on
    /// to the restored system's programs.  Once a run.  A followed run's
    /// session's too, once its bko-rescue is gone: while it is open it
    /// wipes them itself.
    fn wipe_at_keys_done(&mut self, own: &Path, sys: &dyn Sys) {
        let Some(run) = self.run.as_mut().filter(|x| x.follow.keys_done) else { return };
        if !run.keys_wiped {
            run.keys_wiped = true;
            sys::wipe_secrets(own);
        }
        if self.attached.as_ref().is_none_or(|a| a.keys_wiped || a.owner.open(sys).is_some()) {
            return;
        }
        // Seen late, that one may have started its next run before it went:
        // the secrets are that run's then.
        if run_json(sys).is_some_and(|f| self.is_next(sys, &f)) {
            return;
        }
        if let Some(a) = self.attached.as_mut() {
            a.keys_wiped = true;
            sys::wipe_secrets(&a.dir);
        }
    }

    /// Whether run.json F is the followed restore's bko-rescue's, and names
    /// another run than the one followed (last).  Try again's runs name
    /// their files from 1 again: the unit tells, or the pid.
    fn is_next(&self, sys: &dyn Sys, f: &RunFile) -> bool {
        if self.attached.as_ref().is_none_or(|a| a.dir != f.dir) {
            return false;
        }
        let of = self.run.as_ref().map(|x| &x.follow).or(self.last.as_ref());
        let pid = of.and_then(|l| l.pid).and_then(|p| u32::try_from(p).ok());
        self.events.as_ref() != Some(&f.events) || self.unit != f.unit || f.pid.or_else(|| load_of(sys, f).0).is_some_and(|p| pid.is_some_and(|l| l != p))
    }

    fn mark(&self, stage: &str) -> Option<Mark> {
        self.rows.iter().find(|r| r.name == stage).map(|r| r.mark)
    }

    /// The system starts, and only its other snapshots aren't all made.
    fn lacks_only_snapshots(&self) -> bool {
        let rows = self.merged();
        let is = |stage: &str, done: bool| rows.iter().any(|r| r.name == stage && (r.mark == Mark::Done) == done);
        is("restore", true) && is("boot", true) && is(SNAPSHOTS, false)
    }

    /// The stage that makes the other snapshots hasn't begun here.  Only its
    /// start puts on the disks that the system is complete.
    fn snapshots_wait(&self) -> bool {
        self.merged().iter().any(|r| r.name == SNAPSHOTS && r.mark == Mark::Waiting)
    }

    /// The rows, with the running run's stages over them.
    fn merged(&self) -> Vec<Row> {
        let mut rows = self.rows.clone();
        if let Some(r) = &self.run {
            merge(&mut rows, &r.follow, r.ms());
        }
        rows
    }

    /// The stage where it stopped: the one that failed, ran, or came next.
    fn stage_at(&self) -> Option<String> {
        let rows = self.merged();
        rows.iter()
            .find(|r| matches!(r.mark, Mark::Failed | Mark::Running | Mark::Stopped))
            .or_else(|| rows.iter().find(|r| r.mark == Mark::Waiting))
            .map(|r| r.name.clone())
    }

    /// Time left from the copy's rate over the last minute.
    fn left(&mut self, bytes: Option<u64>, total: Option<u64>, ms: u64) -> Option<String> {
        let (b, t) = (bytes?, total?);
        if self.samples.back().is_none_or(|x| x.1 != b) {
            self.samples.push_back((ms, b));
        }
        while self.samples.front().is_some_and(|x| ms.saturating_sub(x.0) > RATE_WINDOW_MS) && self.samples.len() > 2 {
            self.samples.pop_front();
        }
        let (&(t0, b0), &(t1, b1)) = (self.samples.front()?, self.samples.back()?);
        if t1 <= t0 || b1 <= b0 {
            return None;
        }
        let rate = (b1 - b0) as f64 / (t1 - t0) as f64;
        let left_ms = t.saturating_sub(b) as f64 / rate;
        let min = (left_ms / 60_000.0).ceil() as u64;
        Some(if min <= 1 && left_ms < 60_000.0 { s::LESS_THAN_A_MINUTE.to_string() } else { s::minutes_left(min) })
    }
}

/// The row of the stage `snapshots`, which not every plan has, added.
fn add_snapshots(rows: &mut Vec<Row>) {
    if !rows.iter().any(|r| r.name == SNAPSHOTS) {
        rows.insert(rows.len().saturating_sub(1), Row::new(SNAPSHOTS, Mark::Waiting));
    }
}

/// A Follow's stages over the rows: what it ran, skipped or failed.
fn merge(rows: &mut Vec<Row>, f: &Follow, ms: u64) {
    if f.stages.iter().any(|st| st.name.as_str() == SNAPSHOTS) {
        add_snapshots(rows);
    }
    for st in &f.stages {
        let Some(r) = rows.iter_mut().find(|r| r.name == row_of(st.name.as_str())) else { continue };
        let mark = match st.state {
            State::Waiting => continue,
            // Done by an earlier run of this restore (Start again's
            // partition, then `--through close`): a skip of it as done
            // doesn't untick it.
            State::Skipped if r.mark == Mark::Done => continue,
            State::Running if f.stopped == Some(true) || f.ended.is_some() => Mark::Stopped,
            State::Running => Mark::Running,
            State::Done => Mark::Done,
            State::Would => Mark::Would,
            State::Skipped => Mark::Skipped,
            // Not plainly done: shown as skipped, never ticked.
            State::SkippedWhy => Mark::Skipped,
            State::Failed => Mark::Failed,
        };
        r.mark = mark;
        r.would = st.would;
        if st.would_restore.is_some() {
            r.would_restore = st.would_restore.clone();
        }
        r.took_ms = match mark {
            Mark::Running => Some(ms.saturating_sub(st.from_ms)),
            _ => st.took_ms,
        };
    }
}

/// The stages before status's `next`, as a resume's runs leave them:
/// done where status says `done`, else not ticked (Principle 6).
pub fn before_next(st: &plan::Status, next: &str) -> Vec<(String, Mark)> {
    let at = st.plan_stages().position(|x| x == next).unwrap_or(usize::MAX);
    marks(st, |i, _| i >= at)
}

/// The rows Go on's runs (status's `resume.stages`) don't run, as they
/// leave them: done where status says `done`, else not ticked.  `open`
/// runs on assemble's row (it opens what assemble made).  Where more may
/// come after them (`ask_again`), those not done still wait.
pub fn before_go_on(st: &plan::Status) -> Vec<(String, Mark)> {
    let runs = |x: &str| st.resume_stages.iter().any(|r| r == x || (r == "open" && x == "assemble"));
    marks(st, |_, x| runs(x) || st.ask_again && !st.done(x) && !plan::makes_or_wipes(x))
}

/// The plan's stages, each waiting where WAITS says so, else as status
/// leaves it.
fn marks(st: &plan::Status, waits: impl Fn(usize, &str) -> bool) -> Vec<(String, Mark)> {
    let mark = |i, x: &str| match st.done(x) {
        _ if waits(i, x) => Mark::Waiting,
        true => Mark::Done,
        false => Mark::Skipped,
    };
    st.plan_stages().enumerate().map(|(i, x)| (x.to_string(), mark(i, x))).collect()
}

/// A stage's row: `open`'s is assemble's (it opens what assemble made).
fn row_of(name: &str) -> &str {
    if name == "open" { "assemble" } else { name }
}

/// Whether a new plan writes only the disks confirmed on Review, each the
/// same disk (its size, model, link and serial): Err says which isn't.  On
/// OpenBSD and NetBSD a disk's serial is its disklabel's DUID, which the
/// partition stage writes (holt-json.md, "What RT10j found"): once
/// partition is done (`duid_written`) it may differ, nothing else.
pub fn same_disks(confirmed: &[plan::Disk], p: &Plan, duid_written: bool) -> Result<(), String> {
    for pair in &p.disks {
        let Some(t) = &pair.target else { continue };
        let node = Clean::line(&t.node, 64).as_str().to_string();
        let Some(c) = p.candidate(&t.node) else { return Err(s::moved_unknown(&node)) };
        let Some(k) = confirmed.iter().find(|k| k.node == c.node) else {
            if t.will_erase || !t.writes.is_empty() {
                return Err(s::moved_new(&node));
            }
            continue;
        };
        let what = if k.size_bytes != c.size_bytes {
            Some(s::WORD_SIZE)
        } else if k.model != c.model {
            Some(s::WORD_MODEL)
        } else if k.by_id != c.by_id || k.path != c.path {
            Some(s::WORD_LINK)
        } else if k.serial != c.serial && !duid_written {
            Some(s::WORD_SERIAL)
        } else {
            None
        };
        if let Some(w) = what {
            return Err(s::moved_what(&node, w));
        }
    }
    Ok(())
}

/// What the tail of an events file says: load's pid (from its `start`,
/// when the tail has it) and whether its `end` came.  A tail that isn't
/// the whole file begins mid-line: that line is left out.
fn scan_tail(b: &[u8], whole: bool) -> (Option<u64>, bool) {
    let (mut pid, mut ended) = (None, false);
    let mut lines = b.split(|&c| c == b'\n');
    if !whole {
        lines.next();
    }
    for l in lines {
        let Some(v) = std::str::from_utf8(l).ok().and_then(|x| json::parse(x.trim()).ok()) else { continue };
        match v.get_str("event") {
            Some("start") => pid = v.get_u64("pid"),
            Some("end") => ended = true,
            _ => {}
        }
    }
    (pid, ended)
}

/// The boot loader's help's why and what to do, by the mode this computer
/// was started in as the plan says (`here.boot_mode`): on a UEFI start
/// the variables may still be read-only (`efi_vars`, `here.efivars`
/// false).
pub fn boot_why(mode: Option<&str>, efivars: Option<bool>, code: &str) -> (&'static str, &'static str) {
    let unwritable = code == "efi_vars" || efivars == Some(false);
    match mode {
        Some("bios") => (s::BOOT_WHY_BIOS, s::BOOT_TODO_BIOS),
        Some("uefi") if unwritable => (s::BOOT_WHY_READ_ONLY, s::BOOT_TODO_UEFI),
        Some("uefi") => (s::BOOT_WHY_UEFI, s::BOOT_TODO_UEFI),
        // The plan doesn't say: as its variables are.
        _ if unwritable => (s::BOOT_WHY_BIOS, s::BOOT_TODO_BIOS),
        _ => (s::BOOT_WHY_UEFI, s::BOOT_TODO_UEFI),
    }
}

/// The progress screen as the Restore shows it, its text and gauge
/// aside.
fn progress_of(full: bool, dry: bool, host: &str) -> Progress {
    // Plain mode's first line is the screen's name, as its transcript.
    let title = if !full { s::SCR_RESTORE.to_string() } else if dry { s::dry_title(host) } else { s::restoring_title(host) };
    let mut p = Progress::new(Chrome::new(o(s::SCR_RESTORE), Clean::line(&title, cap::LINE)), Clean::default());
    if full {
        p.after = o(if dry { s::DRY_AFTER } else { s::RESTORE_AFTER });
        p.buttons = vec![Button::other(s::BTN_CANCEL, None, B_CANCEL)];
        p.hidden = vec![Button::other(s::BTN_LOG, Some('l'), B_LOG)];
        p.chrome.keys = Some(o(s::RESTORE_KEYS));
    } else {
        p.buttons = vec![Button::other(s::BTN_STOP_PLAIN, Some('c'), B_CANCEL)];
        p.hidden = vec![Button::other(s::BTN_LOG, Some('l'), B_LOG)];
    }
    p
}

/// The same between two runs of a restore another bko-rescue, PID, runs:
/// the stages so far, and that its next run is waited for.  Nothing to
/// cancel: Leave and Shell.
fn waiting_of(full: bool, host: &str, rows: &[Row], assemble: &[String], pid: u32) -> Progress {
    let mut p = progress_of(full, false, host);
    let rows = if full { format!("{}\n", rows_text(rows, assemble)) } else { rows_plain(rows, assemble) };
    p.text = Clean::text(&format!("{rows}{}", s::now_next(pid)), cap::PROBLEM);
    p.after = Clean::default();
    p.buttons = vec![Button::other(s::BTN_LEAVE, None, B_LEAVE), Button::shell()];
    p.hidden = Vec::new();
    p.chrome.keys = Some(o(s::DONE_KEYS));
    p
}

/// `2 s`, `21 min`, `1 h 5 min`.
pub fn dur(ms: u64) -> String {
    let s = ms / 1000;
    if s < 120 {
        format!("{s} s")
    } else if s < 3600 * 2 {
        format!("{} min", s / 60)
    } else {
        format!("{} h {} min", s / 3600, s / 60 % 60)
    }
}

/// A stage's plain words; the assemble stage's from what it runs.
pub fn label(name: &str, assemble: &[String]) -> String {
    if name == "assemble" {
        let enc = assemble.iter().any(|p| matches!(p.as_str(), "cryptsetup" | "geli" | "bioctl"));
        let raid = assemble.iter().any(|p| matches!(p.as_str(), "mdadm" | "pvcreate" | "vgcreate" | "lvcreate" | "zpool" | "vgchange" | "lvchange"));
        return match (enc, raid) {
            (false, true) => "Set up RAID and volumes",
            (true, true) => "Set up RAID and encryption",
            _ => "Set up encryption",
        }
        .to_string();
    }
    demo::stage_label(name).map_or_else(|| Clean::line(name, 32).as_str().to_string(), str::to_string)
}

fn mark_word(m: Mark) -> &'static str {
    match m {
        Mark::Waiting => "[ ]",
        Mark::Running => "[>]",
        Mark::Done => "[x]",
        Mark::Would => "[~]",
        Mark::Skipped => "[-]",
        Mark::Failed | Mark::Stopped => "[!]",
    }
}

/// A dry run's stage: "would run 12 commands", or the restore's figures
/// where its archiver ran read-only ("would restore 184,233 files, 41.7
/// GB").
fn would_words(r: &Row) -> String {
    r.would_restore.as_ref().and_then(demo::WouldRestore::words).unwrap_or_else(|| s::would_run(r.would))
}

/// The stages, a row each, as the Restore mock draws them.
fn rows_text(rows: &[Row], assemble: &[String]) -> String {
    let mut t = String::new();
    // Two spaces at least after the longest: "Set up RAID and encryption"
    // is 26 long itself.
    let wide = rows.iter().map(|r| label(&r.name, assemble).chars().count() + 2).max().unwrap_or(0).max(26);
    for r in rows {
        let after = match r.mark {
            Mark::Waiting => String::new(),
            Mark::Running => s::running_for(&dur(r.took_ms.unwrap_or(0))),
            Mark::Done => r.took_ms.map(dur).unwrap_or_default(),
            Mark::Would => would_words(r),
            Mark::Skipped => s::NOTHING_TO_DO.to_string(),
            Mark::Failed => s::FAILED_WORD.to_string(),
            Mark::Stopped => s::STOPPED_WORD.to_string(),
        };
        let row = format!("  {} {:<wide$}{after}", mark_word(r.mark), label(&r.name, assemble));
        t.push_str(row.trim_end());
        t.push('\n');
    }
    t
}

/// Plain mode's: only the stages begun, `[x] Make partitions: done in 2 s`.
fn rows_plain(rows: &[Row], assemble: &[String]) -> String {
    let mut t = String::new();
    for r in rows {
        let l = label(&r.name, assemble);
        let line = match r.mark {
            Mark::Waiting => continue,
            Mark::Running => s::plain_started(&l),
            Mark::Done => r.took_ms.map_or_else(|| l.clone(), |ms| s::done_in(&l, &dur(ms))),
            Mark::Would => format!("{l}: {}", would_words(r)),
            Mark::Skipped => format!("{l}: {}", s::NOTHING_TO_DO),
            Mark::Failed => format!("{l}: {}", s::FAILED_WORD),
            Mark::Stopped => format!("{l}: {}", s::STOPPED_WORD),
        };
        t.push_str(&format!("{} {line}\n", mark_word(r.mark)));
    }
    t
}

/// Done's and Failure's stages, two a row (rescue-screens.md, 10a, 10b).
fn rows_two(rows: &[Row], assemble: &[String], took: Option<&str>) -> String {
    let cells: Vec<String> = rows.iter().map(|r| format!("{} {}", mark_word(r.mark), label(&r.name, assemble))).collect();
    let wide = cells.iter().step_by(2).map(|c| c.chars().count() + 2).max().unwrap_or(0).max(30);
    let mut t = String::new();
    let mut i = 0;
    while i < cells.len() {
        let last = i + 2 >= cells.len();
        let mut line = match cells.get(i + 1) {
            Some(b) => format!("  {:<wide$}{b}", cells[i]),
            None => format!("  {}", cells[i]),
        };
        if let (true, Some(d)) = (last, took) {
            let w = line.chars().count();
            line.push_str(&" ".repeat(51usize.saturating_sub(w).max(2)));
            line.push_str(&s::in_time(d));
        }
        t.push_str(&line);
        t.push('\n');
        i += 2;
    }
    t
}

/// bko-holt's lock: its pid and start time (J8).
pub fn read_lock(b: &[u8]) -> Option<(u32, Option<String>)> {
    let v = json::parse(std::str::from_utf8(b).ok()?.trim()).ok()?;
    let pid = u32::try_from(v.get_u64("pid")?).ok()?;
    Some((pid, v.get_str("start").map(str::to_string)))
}

/// An absolute path with no `..`: one bko-holt named that may be read.
fn plain_path(p: &str) -> bool {
    p.starts_with('/') && !p.split('/').any(|c| c == "..") && !p.contains('\0') && p.len() < 4096
}

/// A name that can be a folder on the stick: an install ID.
fn plain_name(x: &str) -> bool {
    !x.is_empty() && x.len() <= 64 && x != "." && x != ".." && x.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

impl App {
    fn assemble(&self) -> Vec<String> {
        self.plan.as_ref().map(|p| p.assemble.clone()).unwrap_or_default()
    }

    // ---- 9. Restore ----

    pub(crate) fn restore_screen(&mut self, ui: &mut dyn Ui) -> Go {
        // Back from the keys asked for again after the wipe: with each
        // typed, the run is made again; else Failure, as it was.
        if let Some(retry) = self.key_retry.take() {
            let need = std::mem::take(&mut self.need_keys);
            if need.iter().all(|n| self.keys.iter().any(|(_, names, _)| names.contains(n))) {
                let g = match retry {
                    Retry::Again => self.try_again(ui),
                    Retry::NoEntry => self.no_entry(ui),
                };
                if g != Go::Stay {
                    return g;
                }
            } else {
                self.no_rest();
            }
        }
        if self.restore.is_none() {
            if self.reviewed.is_empty() {
                return Go::Back;
            }
            // Go on's runs begin at status's next: the stages before it
            // are as status says.
            let before = match (self.resume, self.status.as_ref()) {
                (Some(true), Some(st)) if !st.resume_stages.is_empty() => before_go_on(st),
                (Some(true), Some(st)) => st.next.as_deref().map(|n| before_next(st, n)).unwrap_or_default(),
                _ => Vec::new(),
            };
            let mut r = Restore::new(self.reviewed.clone(), &before);
            r.began = self.sys.now();
            r.ask_again = self.resume == Some(true) && self.status.as_ref().is_some_and(|st| st.ask_again);
            self.restore = Some(r);
            // Go on goes on with a restore that may have warned already
            // (a step of it followed here).
            if self.resume != Some(true) {
                self.warned = Warned::default();
            }
        }
        loop {
            if self.restore.is_none() {
                return Go::Back;
            }
            if self.restore.as_ref().is_some_and(|r| r.end.is_some()) {
                return self.end_screen(ui);
            }
            if self.restore.as_ref().is_some_and(|r| r.run.is_none()) {
                if self.restore.as_ref().is_some_and(|r| r.attached.is_some()) {
                    if let Some(g) = self.next_followed(ui) {
                        return g;
                    }
                    continue;
                }
                if let Some(g) = self.replan_after_wipe(ui) {
                    return g;
                }
                if self.asks_again() {
                    return self.try_again(ui);
                }
                self.start_next();
                continue;
            }
            match self.follow(ui) {
                Some(g) => return g,
                None => self.run_ended(),
            }
        }
    }

    /// Go on's stages run one by one, each with the secrets Review had:
    /// once boot's `keys_done` wiped them, close's run would still name
    /// the password file gone (bko-holt: "--password-file ...: isn't
    /// there", RT14 haiku6 rt17e).  The runs left, if any carries a secret,
    /// are made again from a new plan with none (`full_load` after the
    /// wipe), as Try again does: the same disks (`same_disks`), else
    /// Disks; the keys a plan still asks for, typed again.  None: on.  With
    /// no way on, the restore ends as failed (`no_rest`).
    fn replan_after_wipe(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        if !self.secrets_wiped {
            return None;
        }
        let r = self.restore.as_ref()?;
        let left = r.runs.get(r.next..).unwrap_or_default();
        let secret = |l: &Load| l.repo.is_some() || l.password_file.is_some() || l.ssh_key.is_some() || !l.key_files.is_empty();
        if !left.iter().any(secret) {
            return None;
        }
        let stages: Vec<Stage> = left.iter().map(|l| l.stage.clone()).collect();
        let erase = left.iter().any(|l| !l.erase.is_empty());
        let removable = left.iter().any(|l| l.removable);
        let mut pl = self.review_load(Stage::Plan, erase)?;
        pl.removable = removable;
        let p = match self.plan_run(ui, &pl, s::PLANNING_REVIEW) {
            Ok(p) => p,
            Err(g) => return Some(self.or_no_rest(g)),
        };
        let duid = matches!(self.wh.os, Os::OpenBsd | Os::NetBsd);
        if let Err(what) = same_disks(&self.confirmed, &p, duid) {
            return Some(self.disks_moved(ui, what));
        }
        if let Some(g) = self.keys_again(&p, Retry::Again) {
            return Some(g);
        }
        let runs: Vec<Load> = stages.into_iter().map(|x| pl.run_of(x, &p.plan_sha256)).collect();
        self.plan = Some(p);
        let r = self.restore.as_mut()?;
        r.runs.truncate(r.next);
        r.runs.extend(runs);
        None
    }

    /// The runs are through, and status is to be asked which come after them.
    /// (Not in a dry run: it opened nothing, so the answer would be the same.)
    fn asks_again(&self) -> bool {
        let Some(r) = self.restore.as_ref() else { return false };
        r.ask_again && r.end.is_none() && r.next >= r.runs.len() && !self.opts.dry_run
    }

    /// The runs still to come can't be made: a restore that hasn't ended ends
    /// as failed, where the user can try again or leave.  (Without an end, the
    /// Restore screen would try at once to make them again, for ever.)
    fn no_rest(&mut self) {
        let Some(r) = self.restore.as_ref().filter(|r| r.end.is_none() && r.run.is_none()) else { return };
        let stage = r.stage_at();
        self.end_with(End::Failed { stage, code: "plan_failed".into(), what: s::NO_REST.into(), failure: None });
    }

    /// G, but Back to the Restore's own screen: its end.
    fn or_no_rest(&mut self, g: Go) -> Go {
        if g != Go::Back {
            return g;
        }
        self.no_rest();
        Go::Stay
    }

    /// The runs through, the restore ends as END.
    fn end_with(&mut self, end: End) {
        let now = self.sys.now();
        if let Some(r) = self.restore.as_mut() {
            r.end = Some(end);
            r.took_ms = Some(u64::try_from(now.saturating_sub(r.began)).unwrap_or(0).saturating_mul(1000));
        }
        self.restore_ended();
    }

    /// A followed run is through: Done, when it was the restore's last.
    /// Else its bko-rescue's next one is followed, waited for while that
    /// one is open; with none to come, End::Step (QA 1, QA 4).
    fn next_followed(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        let full = ui.full_screen();
        let host = self.restore_host();
        let assemble = self.assemble();
        let r = self.restore.as_ref()?;
        let a = r.attached.as_ref()?;
        if a.was_last(r.last.as_ref()) {
            self.end_with(End::Done);
            return None;
        }
        let known = a.steps_left.is_some();
        let mut got = other(&*self.sys, r);
        for _ in 1..NEXT_LOOKS {
            if !matches!(got, Other::Between(_)) {
                break;
            }
            self.sys.sleep_ms(TICK_MS);
            got = other(&*self.sys, r);
        }
        if let Other::Between(pid) = got {
            let p = waiting_of(full, &host, &r.rows, &assemble, pid);
            let sys = &*self.sys;
            let a = ui.progress(&p, &mut || {
                got = other(sys, r);
                if matches!(got, Other::Between(_)) { Tick::At { text: None, pct: None, line: Clean::default(), next_ms: 4 * TICK_MS } } else { Tick::Done }
            });
            match a {
                Answer::Back | Answer::Ok(()) => {}
                Answer::Button(B_LEAVE) => return Some(Go::Exit(0)),
                a => return Some(Go::of(a)),
            }
        }
        match &got {
            // Looked at again.
            Other::Between(_) => {}
            // Gone while it started this one: `earlier_run` asks systemd.
            Other::Next(f) if not_begun(&*self.sys, f) => return Some(self.first_screen()),
            Other::Next(f) if self.follow_run(f, None).is_ok() => {}
            Other::Next(_) | Other::Over(_) => self.end_with(End::Step { known }),
        }
        None
    }

    /// Start the next run, or, with none left, end Done.
    fn start_next(&mut self) {
        let Some(r) = self.restore.as_mut() else { return };
        let Some(l) = r.runs.get(r.next).cloned() else {
            self.end_with(End::Done);
            return;
        };
        r.next += 1;
        r.stop_asked = false;
        let dry = self.opts.dry_run;
        let n = r.next;
        if let Some(f) = self.holt_lack(&HoltCmd::Load(&l)) {
            self.fail_now(s::NOT_STARTED, s::holt_lacks_what(s::lacks_words(f)));
            return;
        }
        let Some(mut cmd) = self.holt_cmd(&HoltCmd::Load(&l)) else {
            self.fail_now(s::NOT_STARTED, s::holt_missing("bko-holt"));
            return;
        };
        cmd.timeout_ms = u64::MAX;
        let events = self.session.path(&format!("events-{n}"));
        let stderr = self.session.path(&format!("stderr-{n}"));
        sys::wipe_file(&events);
        sys::wipe_file(&stderr);
        let how = if dry { How::Child } else { How::Detached };
        cmd.unit = if dry { None } else { self.sys.new_unit() };
        if let Some(r) = self.restore.as_mut() {
            r.unit = cmd.unit.clone();
        }
        if how == How::Detached {
            // Its key files and password outlive us, as it does.  Before it
            // starts: once systemd is asked it may run, whether or not we
            // are still here for the answer, and run.json never names the
            // run before it, which ended.
            self.session.keep = Some(None);
            self.write_run_json(&events, &stderr, None);
        }
        match self.sys.start_load(cmd, how, &events, &stderr) {
            Ok(job) => {
                let run = Run {
                    job,
                    follow: Follow::new(),
                    buf: Vec::new(),
                    t0: Instant::now(),
                    drained: false,
                    exit: None,
                    events: events.clone(),
                    expect: l.expect_plan.clone(),
                    commit: l.commit && !dry,
                    dry_run: dry,
                    killed: None,
                    keys_wiped: false,
                };
                if let Some(r) = self.restore.as_mut() {
                    r.events = Some(events);
                    r.run = Some(run);
                }
                self.keep_for_run();
            }
            Err(sys::NotStarted::No(why)) => self.fail_now(s::NOT_STARTED, why),
            Err(sys::NotStarted::Unsure { unit, why }) => self.may_run(&unit, &why),
        }
    }

    fn fail_now(&mut self, what: &str, why: String) {
        if let Some(r) = self.restore.as_mut() {
            let stage = r.stage_at();
            r.end = Some(End::Failed { stage, code: "not_started".into(), what: format!("{what}: {}", Clean::line(&why, cap::PROBLEM).as_str()), failure: None });
        }
        self.restore_ended();
    }

    /// systemd doesn't say whether it started the run, in UNIT (WHY: what
    /// came instead): it may be writing the disks.  Its files stay, as a
    /// run's do, and run.json leads the next bko-rescue to them.
    fn may_run(&mut self, unit: &str, why: &str) {
        if let Some(r) = self.restore.as_mut() {
            let what = s::may_run(unit, Clean::line(why, cap::PROBLEM).as_str());
            r.end = Some(End::Failed { stage: None, code: "may_run".into(), what, failure: None });
        }
    }

    /// The progress screen until the run ends (None), or an answer that
    /// leaves it.
    fn follow(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        let full = ui.full_screen();
        let dry = self.opts.dry_run;
        let host = self.restore_host();
        let assemble = self.assemble();
        let mut p = progress_of(full, dry, &host);
        loop {
            {
                let r = self.restore.as_mut()?;
                p.text = screen_text(r, &assemble, full, &host, dry);
            }
            let a = {
                let (own, sys) = (&self.session.dir, &*self.sys);
                // run.json has no pid yet: written once `start` says it.
                let unnamed = self.session.keep == Some(None);
                let r = self.restore.as_mut()?;
                let assemble = &assemble;
                let host = &host;
                let mut tick = || {
                    if let Some(run) = r.run.as_mut() {
                        run.poll();
                    }
                    r.wipe_at_keys_done(own, sys);
                    let Some(run) = r.run.as_ref() else { return Tick::Done };
                    if run.finished() || (unnamed && run.pid().is_some()) {
                        return Tick::Done;
                    }
                    let ms = run.ms();
                    let (bytes, total, pct) = (run.follow.bytes, run.follow.total, run.follow.pct());
                    let mut fig = run.follow.figures().as_str().to_string();
                    if let Some(l) = r.left(bytes, total, ms) {
                        fig = if fig.is_empty() { l } else if full { format!("{fig}   {l}") } else { format!("{fig}, {l}") };
                    }
                    Tick::At { text: Some(screen_text(r, assemble, full, host, dry)), pct, line: Clean::line(&fig, cap::LINE), next_ms: TICK_MS }
                };
                ui.progress(&p, &mut tick)
            };
            self.keys_wiped_now();
            self.keep_for_run();
            match a {
                Answer::Ok(()) => {
                    if self.restore.as_ref().and_then(|r| r.run.as_ref()).is_some_and(Run::finished) {
                        return None;
                    }
                }
                Answer::Button(B_CANCEL) => {
                    if let Some(g) = self.cancel(ui) {
                        return Some(g);
                    }
                }
                Answer::Button(B_LOG) => {
                    if let Some(g) = self.log_view(ui) {
                        return Some(g);
                    }
                }
                // A signal, or plain mode: the run goes on (a detached
                // one outlives us; a dry run's child is stopped with the
                // session).
                Answer::Quit => return Some(Go::Quit),
                Answer::Plain => return Some(Go::Plain),
                Answer::Shell => return Some(Go::Shell),
                _ => {}
            }
        }
    }

    /// The host the restore is of: the machine's, else the run's own.
    fn restore_host(&self) -> String {
        if self.chosen().is_some() || self.host.is_some() {
            return self.host_name();
        }
        self.restore
            .as_ref()
            .and_then(|r| r.run.as_ref().and_then(|x| x.follow.hostname.clone()).or_else(|| r.last.as_ref().and_then(|f| f.hostname.clone())))
            .map_or_else(|| "this machine".to_string(), |h| h.as_str().to_string())
    }

    /// The session keeps its files while a detached load runs, and
    /// run.json says its pid once it is known (`start`'s, where the system
    /// didn't say it at the start).
    fn keep_for_run(&mut self) {
        let Some(run) = self.restore.as_ref().and_then(|r| r.run.as_ref()) else { return };
        if !run.job.detached() {
            return;
        }
        let pid = run.pid().or_else(|| run.job.pid());
        if self.session.keep == Some(None) && pid.is_some() {
            self.session.keep = Some(pid);
            let (e, st) = (run.events.clone(), self.session.path(&format!("stderr-{}", self.restore.as_ref().map_or(0, |r| r.next))));
            self.write_run_json(&e, &st, pid);
        }
    }

    /// Whether run.json's bytes B name this session.
    fn names_us(&self, b: &[u8]) -> bool {
        run_file(&self.sys.run_base(), b).is_some_and(|f| f.dir == self.session.dir)
    }

    fn put_run_json(&self, b: &[u8]) -> std::io::Result<()> {
        let base = self.sys.run_base();
        let tmp = base.join(format!("{RUN_JSON}.{}", std::process::id()));
        sys::wipe_file(&tmp);
        write_new(&tmp, b)?;
        std::fs::rename(&tmp, base.join(RUN_JSON))
    }

    /// `run.json`, beside the sessions: where a detached load's events are,
    /// and its session (rescue-tui.md: a restarted bko-rescue "finds load
    /// still running and carries on here"); how many runs come after it,
    /// the stages those before it did or passed over, and us (`Owner`).
    /// Another session's is put back once this restore ended
    /// (`restore_ended`): its load may be the one running, and bko-holt
    /// refuses ours then.
    fn write_run_json(&mut self, events: &Path, stderr: &Path, pid: Option<u32>) {
        let base = self.sys.run_base();
        let other = self.sys.read(&base.join(RUN_JSON), RUN_JSON_MAX).filter(|b| run_file(&base, b).is_some_and(|f| f.dir != self.session.dir));
        let install = self.chosen().map(|m| m.install_id.clone()).unwrap_or_default();
        let r = self.restore.as_ref();
        // (At least one more where status is to be asked: never Done before.)
        let left = r.map_or(0, |r| r.runs.len().saturating_sub(r.next) + usize::from(r.ask_again));
        let rows = |m: Mark| -> Vec<String> { r.map(|r| r.rows.iter().filter(|x| x.mark == m).map(|x| x.name.clone()).collect()).unwrap_or_default() };
        let me = std::process::id();
        let doc = crate::json::Obj::new()
            .set("format", "bko-rescue-run")
            .set("session", self.session.dir.display().to_string())
            .set("events", events.display().to_string())
            .set("stderr", stderr.display().to_string())
            .set("pid", pid.map(u64::from))
            .set("unit", r.and_then(|r| r.unit.clone()))
            .set("host", self.host_name())
            .set("install_id", install)
            .set("steps_left", left)
            .set("done", rows(Mark::Done))
            .set("skipped", rows(Mark::Skipped))
            .set("owner", crate::json::Obj::new().set("pid", me).set("start", self.sys.proc_start(me)))
            .build();
        match (self.put_run_json(doc.compact().as_bytes()), other) {
            (Ok(()), Some(b)) => self.other_run = Some(b),
            // Not our old one: it names a run that ended, so a later
            // bko-rescue would wipe this one's files.
            (Err(_), None) => {
                let _ = std::fs::remove_file(base.join(RUN_JSON));
            }
            _ => {}
        }
    }

    /// Cancel?: Keep going (the focus, and Esc) or Stop.
    fn cancel(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        let dry = self.opts.dry_run;
        let host = self.restore_host();
        let copying = self.restore.as_ref().and_then(|r| r.stage_at()).as_deref() == Some("restore");
        let (title, text) = if dry {
            (s::DRY_STOP_TITLE, s::DRY_STOP_TEXT.to_string())
        } else if self.restore.as_ref().is_some_and(Restore::lacks_only_snapshots) {
            (s::STOP_TITLE, format!("{}\n\n{}", s::STOP_SNAPSHOTS, s::BACKUP_SAFE))
        } else {
            (s::STOP_TITLE, s::stop_text(&host, copying, self.stop_erase()))
        };
        let mut m = Message::new(Chrome::ours(s::SCR_RESTORE, title), Clean::text(&text, cap::PROBLEM));
        // Esc is Keep going: it is the Back of this box.
        m.buttons = vec![Button::new(s::BTN_KEEP_GOING, Some('k'), Act::Back), Button::other(s::BTN_STOP, None, B_STOP)];
        m.chrome.keys = Some(o(s::STOP_KEYS));
        match ui.message(&m) {
            Answer::Button(B_STOP) => {}
            Answer::Back | Answer::Ok(()) | Answer::Button(_) => return None,
            a => return Some(Go::of(a)),
        }
        match self.stop_load() {
            Ok(()) => {
                if let Some(r) = self.restore.as_mut() {
                    r.stop_asked = true;
                }
                None
            }
            Err(why) => {
                let m = Message::new(Chrome::ours(s::SCR_RESTORE, s::STOP_FAILED_TITLE), Clean::text(&s::stop_failed(&why), cap::PROBLEM));
                match ui.message(&m) {
                    Answer::Ok(()) | Answer::Back => None,
                    a => Some(Go::of(a)),
                }
            }
        }
    }

    /// SIGTERM to load (J7): the pid its lock names, which must be the
    /// one its `start` said, and on Linux of the start time the lock
    /// recorded; a dry run's child (no lock: its runs don't commit) by
    /// its pid, ours and not reaped.
    fn stop_load(&mut self) -> Result<(), String> {
        let run_dir = self.run_dir.clone();
        let dry = self.opts.dry_run;
        let Some(run) = self.restore.as_mut().and_then(|r| r.run.as_mut()) else { return Ok(()) };
        run.poll();
        if run.finished() {
            return Ok(());
        }
        let pid = run.pid().ok_or(s::STOP_NO_PID)?;
        if dry || !run.commit {
            return if run.job.term(pid) { Ok(()) } else { Err(s::STOP_NOT_SENT.to_string()) };
        }
        let lock = run_dir.map(|d| d.join("load.lock")).and_then(|p| self.sys.read(&p, LOCK_MAX)).and_then(|b| read_lock(&b)).ok_or(s::STOP_NO_LOCK)?;
        if lock.0 != pid {
            return Err(s::STOP_LOCK_OTHER.to_string());
        }
        if let (Some(want), Some(got)) = (&lock.1, self.sys.proc_start(pid)) {
            if *want != got {
                return Err(s::STOP_LOCK_OTHER.to_string());
            }
        }
        let run = self.restore.as_mut().and_then(|r| r.run.as_mut()).ok_or(s::STOP_NOT_SENT)?;
        if run.job.term(pid) {
            Ok(())
        } else {
            Err(s::STOP_NOT_SENT.to_string())
        }
    }

    /// `l`: bko-holt's log, its last lines; a dry run's, the commands
    /// shown so far.
    fn log_view(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        let dry = self.opts.dry_run;
        let lines = self.log_lines();
        let mut v = TextView::new(Chrome::ours(s::SCR_RESTORE, if dry { s::DRY_LOG_TITLE } else { s::LOG_TITLE }), lines);
        v.buttons.push(Button::back());
        match ui.view(&v) {
            Answer::Ok(()) | Answer::Back => None,
            a => Some(Go::of(a)),
        }
    }

    fn log_lines(&self) -> Vec<Clean> {
        let Some(r) = self.restore.as_ref() else { return Vec::new() };
        let f = r.run.as_ref().map(|x| &x.follow).or(r.last.as_ref());
        let mut cmds: Vec<Clean> = r.cmds.clone();
        if let Some(run) = &r.run {
            cmds.extend(run.follow.cmds.iter().cloned());
        }
        if self.opts.dry_run {
            let n = cmds.len().saturating_sub(demo::CMDS_MAX);
            return cmds.split_off(n);
        }
        let log = f.and_then(|f| f.log.clone()).filter(|p| plain_path(p));
        let text = log.and_then(|p| self.sys.read_tail(Path::new(&p), LOG_VIEW_MAX));
        match text {
            Some(b) => {
                let t = String::from_utf8_lossy(&b).to_string();
                let all: Vec<&str> = t.lines().collect();
                all[all.len().saturating_sub(LOG_LINES)..].iter().map(|l| Clean::line(l, cap::LOG_LINE)).collect()
            }
            None => vec![o(s::LOG_NONE)],
        }
    }

    /// A run ended: what it says, then the next run, or the end.
    fn run_ended(&mut self) {
        self.keys_wiped_now();
        let version = self.version.clone();
        let log = self.log_now();
        let Some(r) = self.restore.as_mut() else { return };
        let Some(run) = r.run.take() else { return };
        let verdict = judge(&run, version.as_deref());
        // Start again's `--only close` first only lets go of what is open:
        // Finish is ticked by the run that ends the restore, not by it.
        let close = Stage::Only("close".to_string());
        let closes = r.next.checked_sub(1).and_then(|i| r.runs.get(i)).is_some_and(|l| l.stage == close);
        let prelim = verdict.is_none()
            && match &r.attached {
                Some(a) => a.steps_left.is_some_and(|n| n > 0) && run.follow.named().is_some_and(|n| n == ["close"]),
                None => r.next < r.runs.len() && closes,
            };
        // Another load is running, or was: what it does to the disks can't
        // be seen from here.
        let f = &run.follow;
        if f.failed.as_ref().map(|x| &x.code).or(f.refusal.as_ref().map(|x| &x.code)).is_some_and(|c| c.as_str() == "lock_held") {
            self.outside = true;
        }
        self.log_mark = log;
        if let Some(seen) = self.seen.as_mut() {
            seen.let_go |= f.error.is_some() || f.ended.is_none_or(|e| e == 0) || f.stages.iter().any(|x| x.ran_well > 0);
        }
        if self.wipe != Wipe::Past && !closes {
            // One that began nothing doesn't say what an unsure one before
            // it did.
            match Wipe::after(f) {
                Wipe::Due => {}
                w => self.wipe = w,
            }
            let began = f.stages.iter().any(|x| x.name.as_str() == "partition" && !matches!(x.state, State::Waiting | State::Would));
            if let Some(seen) = self.seen.as_mut().filter(|_| began) {
                seen.unmarked = true;
            }
        }
        if !prelim {
            merge(&mut r.rows, &run.follow, run.ms());
        }
        r.would += run.follow.would;
        r.cmds.extend(run.follow.cmds.iter().cloned());
        r.stderr = String::from_utf8_lossy(&run.job.stderr()).lines().map(|l| Clean::line(l, cap::LOG_LINE)).collect();
        self.warned.add(&run.follow);
        r.last = Some(run.follow);
        match verdict {
            None => {}
            Some(End::Stopped { stage }) => {
                let stage = stage.or_else(|| r.stage_at());
                for row in &mut r.rows {
                    if Some(&row.name) == stage.as_ref() && matches!(row.mark, Mark::Running | Mark::Waiting) {
                        row.mark = Mark::Stopped;
                    }
                }
                r.end = Some(End::Stopped { stage });
            }
            Some(End::Failed { stage, code, what, failure }) => {
                let stage = stage.or_else(|| r.stage_at());
                r.end = Some(End::Failed { stage, code, what, failure });
            }
            Some(End::Restart { next }) => r.end = Some(End::Restart { next }),
            // `judge` gives neither.
            Some(End::Done | End::Step { .. }) => {}
        }
        if r.end.is_some() {
            let now = self.sys.now();
            if let Some(r) = self.restore.as_mut() {
                r.took_ms = Some(u64::try_from(now.saturating_sub(r.began)).unwrap_or(0).saturating_mul(1000));
            }
            self.restore_ended();
        }
    }

    /// The running run's `keys_done` came: its secrets wiped (also when no
    /// look of the progress screen took it), and the session forgets them,
    /// so nothing passes them again (`secrets_wiped`).
    fn keys_wiped_now(&mut self) {
        let Some(r) = self.restore.as_mut() else { return };
        r.wipe_at_keys_done(&self.session.dir, &*self.sys);
        if !r.run.as_ref().is_some_and(|x| x.keys_wiped) {
            return;
        }
        self.secrets_wiped = true;
        self.keys.clear();
        self.password = None;
        self.ssh_key = None;
        self.rest_login = None;
    }

    /// The runs are over: the session's files are its own again, the log
    /// saved (not a followed step's: the restore isn't over).  A followed
    /// one's session ends here once its bko-rescue is gone; while that is
    /// open, its files and the log are its own to see to.
    fn restore_ended(&mut self) {
        self.session.keep = None;
        // Another's run.json, which ours took the place of, is put back.
        let at = self.sys.run_base().join(RUN_JSON);
        let other = self.other_run.take();
        if std::fs::read(&at).ok().is_none_or(|b| self.names_us(&b)) && !other.is_some_and(|b| self.put_run_json(&b).is_ok()) {
            let _ = std::fs::remove_file(at);
        }
        if !self.end_other() || self.restore.as_ref().is_some_and(|r| r.log.is_some() || matches!(r.end, Some(End::Step { .. }))) {
            return;
        }
        let at = self.save_log();
        if let Some(r) = self.restore.as_mut() {
            r.log = Some(at);
        }
    }

    /// A followed restore's session ended, if its bko-rescue is gone: its
    /// files wiped, run.json too while it names it.  False while that one
    /// is open, or a run it started since may still use them.
    fn end_other(&mut self) -> bool {
        let Some(r) = self.restore.as_mut().filter(|r| r.attached.as_ref().is_some_and(|a| !a.over)) else { return true };
        let got = other(&*self.sys, r);
        let Some(a) = r.attached.as_mut() else { return true };
        a.open = match got {
            Other::Between(p) | Other::Over(Some(p)) => Some(p),
            Other::Next(_) | Other::Over(None) => None,
        };
        a.over = matches!(got, Other::Over(None));
        if a.over {
            sys::end_session(&a.dir);
            remove_run_json(&self.sys.run_base(), &a.dir);
        }
        a.over
    }

    // ---- The restore log ----

    /// bko-holt's log, gzipped, into RAM and onto the stick's machine
    /// folder.
    fn save_log(&mut self) -> LogAt {
        if self.opts.dry_run {
            return LogAt::None(s::REPORT_DRY_RUN.to_string());
        }
        let Some(src) = self.restore.as_ref().and_then(|r| r.last.as_ref()).and_then(|f| f.log.clone()).filter(|p| plain_path(p)) else {
            return LogAt::None(s::LOG_NO_HOLT_LOG.to_string());
        };
        let Some(mut data) = self.sys.read_tail(Path::new(&src), LOG_READ_MAX) else { return LogAt::None(s::LOG_NOT_READ.to_string()) };
        let dir = self.sys.run_base().join(LOGS_DIR);
        if let Err(e) = sys::own_dir(&dir, None) {
            return LogAt::None(e.to_string());
        }
        let stamp = time::stamp_z(self.sys.now());
        let mut file = dir.join(format!("{stamp}.log"));
        // gzip in place, a smaller tail each time it is too big.
        for _ in 0..8 {
            sys::wipe_file(&file);
            let gz = dir.join(format!("{stamp}.log.gz"));
            sys::wipe_file(&gz);
            if write_new(&file, &data).is_err() {
                return LogAt::None(s::LOG_NOT_READ.to_string());
            }
            let Some(gzip) = self.sys.which("gzip") else { break };
            let mut c = Cmd::new(&gzip, vec!["-n".into(), "-9".into(), file.as_os_str().to_owned()]);
            c.timeout_ms = 120_000;
            let out = wait(self.sys.start(c), &mut *self.sys);
            let size = std::fs::metadata(&gz).map(|m| m.len()).ok();
            match size {
                Some(n) if out.code == Some(0) && n <= LOG_GZ_MAX => {
                    file = gz;
                    break;
                }
                Some(_) if out.code == Some(0) && data.len() > 64 * 1024 => {
                    sys::wipe_file(&gz);
                    let keep = data.len() / 2;
                    data = data.split_off(data.len() - keep);
                }
                _ => {
                    sys::wipe_file(&gz);
                    break;
                }
            }
        }
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        let ram = file.display().to_string();
        let install = self.chosen().map(|m| m.install_id.clone()).filter(|x| plain_name(x));
        let Some(id) = install else { return LogAt::Ram { path: ram, why: s::LOG_NO_FOLDER.to_string() } };
        let rel = format!("backotter/machines/{id}/{LOGS_DIR}");
        match self.save_to_stick_dir(&file, &rel, Some(LOGS_KEPT)) {
            Ok((_, pruned)) => LogAt::Stick { dir: format!("backotter/machines/{id}"), file: format!("{LOGS_DIR}/{name}"), clock: pruned.clock },
            Err(why) => LogAt::Ram { path: ram, why },
        }
    }

    // ---- 10a. Done, 10b. Failure ----

    fn end_screen(&mut self, ui: &mut dyn Ui) -> Go {
        // A followed restore whose bko-rescue was open: looked at again (a
        // shell may have ended it).  Gone on with there: to the first
        // screen, which finds the run.
        if let Some(r) = self.restore.as_ref().filter(|r| r.attached.as_ref().is_some_and(|a| !a.over)) {
            if matches!(other(&*self.sys, r), Other::Next(_)) {
                return self.first_screen();
            }
            self.restore_ended();
        }
        match self.restore.as_ref().and_then(|r| r.end.clone()) {
            Some(e @ (End::Done | End::Step { .. })) if self.other_open().is_some() => self.end_elsewhere(ui, &e),
            Some(End::Done) if self.opts.dry_run => self.dry_done(ui),
            Some(End::Done) => self.done(ui),
            Some(End::Failed { code, what, .. }) if code == "may_run" => self.may_be_running(ui, s::MAY_RUN_TITLE, &what, false),
            Some(End::Restart { next }) => self.restart_to_go_on(ui, &next),
            Some(End::Step { known }) => self.step_done(ui, known),
            Some(e) => self.failure(ui, e),
            None => Go::Stay,
        }
    }

    /// The log's words for an end screen, the longest first: the screen
    /// takes the first that fits its box (`fit_log`).  AT_LENGTH gives the
    /// path first (Failure).  A wrong clock's words (open question 26)
    /// take the path's place, then go short, then go: the screen's last
    /// line (Done's "Remove the stick") must never be cut for them.
    fn log_words(&self, at_length: bool) -> Vec<String> {
        let host = self.restore_host();
        match self.restore.as_ref().and_then(|r| r.log.clone()) {
            Some(LogAt::Stick { clock: Some((new, latest)), .. }) => {
                let on = s::log_on_stick(&host);
                let long = s::logs_clock(&super::report::stamp_words(&new), &super::report::stamp_words(&latest));
                vec![format!("{on}  {long}"), format!("{on}  {}", s::LOGS_CLOCK_SHORT), on]
            }
            Some(LogAt::Stick { dir, file, .. }) if at_length => vec![s::log_on_stick_at(&host, &dir, &file), s::log_on_stick(&host)],
            Some(LogAt::Stick { .. }) => vec![s::log_on_stick(&host)],
            Some(LogAt::Ram { path, why }) => {
                let path = Clean::line(&path, cap::LINE);
                vec![s::log_in_ram(path.as_str(), Clean::line(&why, cap::LINE).as_str()), s::log_in_ram_short(path.as_str())]
            }
            Some(LogAt::None(why)) => vec![s::log_none(Clean::line(&why, cap::LINE).as_str())],
            None => vec![String::new()],
        }
    }

    pub(crate) fn done(&mut self, ui: &mut dyn Ui) -> Go {
        let full = ui.full_screen();
        let host = self.restore_host();
        let r = self.restore.as_ref().expect("a restore ended");
        let assemble = self.assemble();
        let took = r.took_ms.map(dur);
        let rows = if full { rows_two(&r.rows, &assemble, took.as_deref()) } else { rows_plain(&r.rows, &assemble) };
        let mut head = String::new();
        let missing = self.warned.missing.len();
        if missing > 0 {
            head.push_str(&s::snapshots_missing(missing, self.secrets_wiped, r.mark(SNAPSHOTS).is_some()));
            head.push_str("\n\n");
        }
        if !self.keys.is_empty() {
            head.push_str(s::DONE_PASSPHRASE);
            head.push_str("\n\n");
        }
        let boot = self.boot_areas_again();
        let vgs = self.vgs_missing();
        let mut left_out = String::new();
        if !vgs.is_empty() {
            left_out.push_str(s::VGS_MISSING);
            for g in &vgs {
                left_out.push('\n');
                left_out.push_str(&g.1);
            }
            left_out.push_str("\n\n");
        }
        let mut to_do = String::new();
        if !boot.is_empty() {
            to_do.push_str(s::BOOT_AREAS_AGAIN);
            for b in &boot {
                to_do.push('\n');
                to_do.push_str(b);
            }
            to_do.push_str("\n\n");
        }
        let mut last = String::new();
        let after = self.after_first();
        if !after.is_empty() {
            last.push_str(s::AFTER_FIRST);
            for a in &after {
                last.push('\n');
                last.push_str(a);
            }
            last.push_str("\n\n");
        }
        let tail = s::remove_stick(&host);
        let words = self.log_words(false);
        let build = |to_do: &str| self.end_text(full, &rows, &words, |log| format!("{head}{to_do}{last}{log}\n\n{tail}"));
        let (mut text, mut way) = build(&format!("{left_out}{to_do}"));
        // Too long for the box with any of the log's words, and the warnings
        // only counted: a line in their place, and a button that shows them.
        let short = full && !(boot.is_empty() && vgs.is_empty()) && !fits(&text);
        if short {
            let mut brief = String::new();
            if let Some((name, _)) = vgs.first() {
                brief.push_str(&format!("{}\n\n", s::vgs_missing_short(name, vgs.len() - 1)));
            }
            let first = self.accept_empty_boot.iter().find(|b| b.1.is_some()).map(|b| Clean::line(&b.0, cap::LINE));
            if let Some(first) = &first {
                brief.push_str(&format!("{}\n\n", s::boot_areas_short(first.as_str(), boot.len() - 1)));
            }
            (text, way) = build(&brief);
        }
        let title = if missing > 0 { s::done_title_missing(&host) } else { s::done_title(&host) };
        let mut m = Message::new(Chrome::new(o(s::SCR_DONE), Clean::line(&title, cap::LINE)), text);
        m.buttons = vec![Button::other(s::BTN_RESTART, None, B_RESTART), Button::shell(), Button::other(s::BTN_POWER_OFF, None, B_POWER)];
        if missing > 0 {
            m.buttons.insert(1, Button::other(s::BTN_TRY_AGAIN, None, B_TRY));
        }
        if short && !boot.is_empty() {
            m.buttons.insert(1, Button::other(s::BTN_TO_DO, None, B_TO_DO));
        }
        if short && !vgs.is_empty() {
            m.buttons.insert(1, Button::other(s::BTN_MISSING, None, B_MISSING));
        }
        m.chrome.keys = Some(o(s::DONE_KEYS));
        loop {
            match self.end_message(ui, &mut m, &way) {
                Answer::Button(b @ (B_TO_DO | B_MISSING)) => {
                    let (all, title) = if b == B_TO_DO { (&to_do, s::TO_DO_TITLE) } else { (&left_out, s::MISSING_TITLE) };
                    let lines = crate::text::wrap(&Clean::text(all.trim_end(), super::review::NAMES_MAX + cap::PROBLEM * 2), usize::from(crate::widgets::TEXT_W));
                    let mut v = TextView::new(Chrome::ours(s::SCR_DONE, title), lines);
                    v.buttons.push(Button::back());
                    match ui.view(&v) {
                        Answer::Ok(()) | Answer::Back => {}
                        a => return Go::of(a),
                    }
                }
                // (Followed here: Go on is offered from the first screen.)
                Answer::Button(B_TRY) if self.reviewed.is_empty() => return self.first_screen(),
                Answer::Button(B_TRY) => return self.try_again(ui),
                Answer::Button(B_RESTART) => {
                    if let Some(g) = self.restart(ui) {
                        return g;
                    }
                }
                Answer::Button(B_POWER) => {
                    if let Some(g) = self.power_off(ui) {
                        return g;
                    }
                }
                // No Back: nothing is left to go back to.
                Answer::Back | Answer::Ok(()) | Answer::Button(_) => {}
                a => return Go::of(a),
            }
        }
    }

    /// An end screen's text: the stages' ROWS, what bko-holt warned of, and
    /// REST, given the log's words, one of WORDS (`log_words`, the longest
    /// first); and the way it says the second.  The first that fits the
    /// box: the warnings of commands go before the log's longer words, and
    /// those before the archiver's.
    fn end_text(&self, full: bool, rows: &str, words: &[String], rest: impl Fn(&str) -> String) -> (Clean, Way) {
        let (cmds, less): (Vec<Way>, Vec<Way>) = self.warned.ways(full).into_iter().partition(|w| w.cmds);
        let tries = words.iter().flat_map(|l| cmds.iter().map(move |w| (w, l)));
        let mut last = (Clean::default(), Way::default());
        for (w, log) in tries.chain(less.iter().flat_map(|w| words.iter().map(move |l| (w, l)))) {
            last = (Clean::text(&format!("{rows}{}{}", w.text, rest(log)), END_TEXT), w.clone());
            if !full || fits(&last.0) {
                break;
            }
        }
        last
    }

    /// An end screen M, whose text says the warnings in this WAY
    /// (`end_text`), with < Warnings > when there are more: the answer to
    /// anything else.  A command's not shown starts the focus there: Enter
    /// is Done's restart, and the warning may be of the next start.
    fn end_message(&mut self, ui: &mut dyn Ui, m: &mut Message, way: &Way) -> Answer<()> {
        if way.more && !m.buttons.iter().any(|b| b.act == Act::Other(B_WARNINGS)) {
            m.buttons.insert(1, Button::other(s::BTN_WARNINGS, Some('w'), B_WARNINGS));
            m.chrome.keys = m.chrome.keys.take().map(|k| k.join(" | ", &o(s::WARNINGS_KEY)));
            m.focus = usize::from(!way.cmds);
        }
        loop {
            match ui.message(m) {
                Answer::Button(B_WARNINGS) => {
                    m.focus = 0;
                    let v = TextView::new(Chrome::new(m.chrome.screen.clone(), o(s::WARNINGS_TITLE)), self.warned.lines());
                    match ui.view(&v) {
                        Answer::Ok(()) | Answer::Back | Answer::Button(_) => {}
                        a => return a,
                    }
                }
                a => return a,
            }
        }
    }

    /// The boot areas restored without (`accept_empty_boot`): what
    /// bko-holt says is left to do.
    pub(crate) fn boot_areas_again(&self) -> Vec<String> {
        self.accept_empty_boot
            .iter()
            .filter_map(|(d, a)| Some(s::boot_area_again(Clean::line(d, cap::LINE).as_str(), Clean::line(a.as_deref()?, cap::PROBLEM).as_str())))
            .collect()
    }

    /// The volume groups left out, by the plan that was run: the name of each,
    /// and what is missing with it.
    fn vgs_missing(&self) -> Vec<(String, String)> {
        let notes = self.plan.iter().flat_map(Plan::vgs_left_out);
        let name = |n: &super::plan::Problem| Clean::line(n.name.as_deref().unwrap_or_default(), cap::LINE).as_str().to_string();
        notes.map(|n| (name(n), super::review::vg_left_out(n))).collect()
    }

    /// "After the first start": the tokens to enrol again, the
    /// filesystems made anew (rescue-screens.md, 10a: from `tokens` and
    /// `notes`).
    fn after_first(&self) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(p) = &self.plan {
            for (c, k) in &p.tokens {
                let c = Clean::line(c, 64).as_str().to_string();
                v.push(match k.as_str() {
                    "systemd-tpm2" | "tpm2" => s::token_tpm2(&c),
                    "systemd-fido2" | "fido2" => s::token_fido2(&c),
                    k => s::token_other(&c, Clean::line(k, 32).as_str()),
                });
            }
            for (m, t) in &self.reformat {
                let was = p.reformat.iter().find(|r| r.mount == *m).map(|r| super::review::fs_name(&r.kind)).unwrap_or_default();
                v.push(s::reformat_after(Clean::line(m, 64).as_str(), &super::review::fs_name(t), &was));
            }
        }
        v
    }

    fn dry_done(&mut self, ui: &mut dyn Ui) -> Go {
        let full = ui.full_screen();
        let host = self.restore_host();
        let r = self.restore.as_ref().expect("a restore ended");
        let assemble = self.assemble();
        let rows = if full { rows_two(&r.rows, &assemble, None) } else { rows_plain(&r.rows, &assemble) };
        // The figures where the archiver ran read-only (open question 5);
        // nothing from a stick's bko-holt before it.
        let figures = r.rows.iter().find_map(|x| x.would_restore.as_ref()).and_then(|w| w.figures().map(|x| (x, w.not_run)));
        let mut words = s::dry_done(r.would, figures.as_ref().map(|(x, n)| (x.as_str(), *n)));
        if r.ask_again {
            words.push_str(&format!("\n\n{}", s::DRY_ASK_AGAIN));
        }
        let (text, way) = self.end_text(full, &rows, &[words], str::to_string);
        let mut m = Message::new(Chrome::new(o(s::SCR_DONE), Clean::line(&s::dry_done_title(&host), cap::LINE)), text);
        m.buttons = vec![Button::other(s::BTN_SHOW_COMMANDS, Some('l'), B_COMMANDS), Button::other(s::BTN_LEAVE, None, B_LEAVE), Button::shell()];
        if DRY_RUN_RESTARTS {
            m.buttons.push(Button::other(s::BTN_RESTART, None, B_RESTART));
        }
        m.chrome.keys = Some(o(s::DRY_DONE_KEYS));
        loop {
            match self.end_message(ui, &mut m, &way) {
                Answer::Button(B_COMMANDS) => {
                    if let Some(g) = self.log_view(ui) {
                        return g;
                    }
                }
                Answer::Button(B_LEAVE) => return Go::Exit(0),
                Answer::Back | Answer::Ok(()) | Answer::Button(_) => {}
                a => return Go::of(a),
            }
        }
    }

    /// 10c. Restart to go on (RT14): the run stopped after partitioning,
    /// as bko-holt does on Haiku, which sees new partitions only at boot.
    /// Nothing failed: the stages so far, what to do, the stage Go on
    /// carries on from (NEXT, bko-holt's), and Restart (the stick stays
    /// in: it starts bko-rescue again, whose Resume offers Go on), Shell
    /// and Power off.  The session's secrets are wiped and forgotten
    /// first, as at any end: on Haiku they are in RAM (`session_base`), so
    /// the restart would lose them anyway, and Go on asks for what it
    /// still needs.  (bko-holt's own files in its `RUN_DIR`, its partition
    /// records and marks, are on the boot volume and last.)
    fn restart_to_go_on(&mut self, ui: &mut dyn Ui, next: &str) -> Go {
        let full = ui.full_screen();
        let r = self.restore.as_ref().expect("a restore ended");
        let assemble = self.assemble();
        let rows = if full { rows_two(&r.rows, &assemble, None) } else { rows_plain(&r.rows, &assemble) };
        let words = format!("{}{}", s::RESTART_TEXT, s::restart_goes_on(&label(next, &assemble)));
        let (text, way) = self.end_text(full, &rows, &[words], str::to_string);
        let mut m = Message::new(Chrome::ours(s::SCR_RESTART, s::RESTART_TITLE), text);
        m.buttons = vec![Button::other(s::BTN_RESTART, None, B_RESTART), Button::shell(), Button::other(s::BTN_POWER_OFF, None, B_POWER)];
        m.chrome.keys = Some(o(s::RESTART_KEYS));
        loop {
            match self.end_message(ui, &mut m, &way) {
                Answer::Button(B_RESTART) => {
                    self.forget_secrets();
                    if let Some(g) = self.off(ui, restart_argv(self.wh.os), s::BTN_RESTART) {
                        return g;
                    }
                }
                Answer::Button(B_POWER) => {
                    self.forget_secrets();
                    if let Some(g) = self.power_off(ui) {
                        return g;
                    }
                }
                Answer::Back | Answer::Ok(()) | Answer::Button(_) => {}
                a => return Go::of(a),
            }
        }
    }

    /// 10d. A followed step's end (QA 1): never Done, as the restore's next
    /// steps were never started.  The stages so far, and < Go on > to the
    /// first screen, whose Resume goes on from bko-holt's status.  No
    /// Restart, and no Power off: bko-holt's records of this restore are in
    /// RAM.
    fn step_done(&mut self, ui: &mut dyn Ui, known: bool) -> Go {
        let full = ui.full_screen();
        let host = self.restore_host();
        let r = self.restore.as_ref().expect("a restore ended");
        let assemble = self.assemble();
        let rows = if full { rows_two(&r.rows, &assemble, None) } else { rows_plain(&r.rows, &assemble) };
        let (text, way) = self.end_text(full, &rows, &[s::step_text(&host, known)], str::to_string);
        let mut m = Message::new(Chrome::new(o(s::SCR_RESTORE), Clean::line(&s::step_title(&host, known), cap::LINE)), text);
        m.buttons = vec![Button::other(s::BTN_GO_ON, None, B_FIRST), Button::shell()];
        m.chrome.keys = Some(o(s::DONE_KEYS));
        loop {
            match self.end_message(ui, &mut m, &way) {
                Answer::Button(B_FIRST) => return self.first_screen(),
                Answer::Back | Answer::Ok(()) | Answer::Button(_) => {}
                a => return Go::of(a),
            }
        }
    }

    /// From a followed restore's end to the first screen, as at a start.
    fn first_screen(&mut self) -> Go {
        self.restore = None;
        self.secrets_wiped = false;
        Go::Reset(Step::Start)
    }

    /// The pid of a followed restore's bko-rescue, when `end_other` found
    /// it open.
    fn other_open(&self) -> Option<u32> {
        self.restore.as_ref().and_then(|r| r.attached.as_ref()).and_then(|a| a.open)
    }

    /// A followed restore's end while its bko-rescue is open (QA 4): what
    /// came of it, and that restarting or going on is that one's.  Only <
    /// Leave bko-rescue > and < Shell >.
    fn end_elsewhere(&mut self, ui: &mut dyn Ui, end: &End) -> Go {
        let full = ui.full_screen();
        let host = self.restore_host();
        let pid = self.other_open().unwrap_or(0);
        let r = self.restore.as_ref().expect("a restore ended");
        let assemble = self.assemble();
        let (screen, title, words) = match end {
            End::Step { known } => (s::SCR_RESTORE, s::step_title(&host, *known), format!("{}\n\n{}", s::step_elsewhere(*known), s::go_on_there(pid))),
            _ if !self.warned.missing.is_empty() => (s::SCR_DONE, s::done_title_missing(&host), s::restart_there(pid)),
            _ => (s::SCR_DONE, s::done_title(&host), s::restart_there(pid)),
        };
        let took = r.took_ms.map(dur).filter(|_| matches!(end, End::Done));
        let rows = if full { rows_two(&r.rows, &assemble, took.as_deref()) } else { rows_plain(&r.rows, &assemble) };
        let (text, way) = self.end_text(full, &rows, &[words], str::to_string);
        let mut m = Message::new(Chrome::new(o(screen), Clean::line(&title, cap::LINE)), text);
        m.buttons = vec![Button::other(s::BTN_LEAVE, None, B_LEAVE), Button::shell()];
        m.chrome.keys = Some(o(s::DONE_KEYS));
        loop {
            match self.end_message(ui, &mut m, &way) {
                Answer::Button(B_LEAVE) => return self.leave_other(),
                Answer::Back | Answer::Ok(()) | Answer::Button(_) => {}
                a => return Go::of(a),
            }
        }
    }

    /// Leave bko-rescue: a followed restore's own, gone since the last
    /// look, is cleaned up after.
    fn leave_other(&mut self) -> Go {
        self.end_other();
        Go::Exit(0)
    }

    /// The session's secret files wiped and forgotten, before a restart
    /// or a power off from Restart to go on.
    fn forget_secrets(&mut self) {
        sys::wipe_secrets(&self.session.dir);
        self.secrets_wiped = true;
        self.keys.clear();
        self.password = None;
        self.ssh_key = None;
        self.rest_login = None;
    }

    /// Restart: the stick still in is said first, with Restart anyway.
    fn restart(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        let dev = self.stick.as_ref().and_then(|st| st.dev.clone());
        if dev.is_some_and(|d| self.sys.exists(Path::new(&d))) {
            let mut m = Message::new(Chrome::ours(s::SCR_DONE, s::STICK_IN_TITLE), o(s::STICK_IN));
            m.buttons = vec![Button::back(), Button::other(s::BTN_RESTART_ANYWAY, None, B_ANYWAY)];
            match ui.message(&m) {
                Answer::Button(B_ANYWAY) => {}
                Answer::Back | Answer::Ok(()) | Answer::Button(_) => return None,
                a => return Some(Go::of(a)),
            }
        }
        self.off(ui, restart_argv(self.wh.os), s::BTN_RESTART)
    }

    fn power_off(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        self.off(ui, power_off_argv(self.wh.os), s::BTN_POWER_OFF)
    }

    /// Run the restart or power off; once it is under way bko-rescue ends.
    fn off(&mut self, ui: &mut dyn Ui, argv: &[&str], what: &str) -> Option<Go> {
        let why = match self.sys.which(argv[0]) {
            Some(prog) => {
                let mut c = Cmd::new(&prog, argv[1..].iter().map(Into::into).collect());
                c.timeout_ms = 60_000;
                let out = wait(self.sys.start(c), &mut *self.sys);
                if out.code == Some(0) {
                    return Some(Go::Exit(0));
                }
                super::first_line(&out)
            }
            None => format!("{} isn't here", argv[0]),
        };
        let m = Message::new(Chrome::ours(s::SCR_DONE, s::OFF_FAILED_TITLE), Clean::text(&s::off_failed(what, &why), cap::PROBLEM));
        match ui.message(&m) {
            Answer::Ok(()) | Answer::Back => None,
            a => Some(Go::of(a)),
        }
    }

    fn failure(&mut self, ui: &mut dyn Ui, end: End) -> Go {
        let full = ui.full_screen();
        let assemble = self.assemble();
        let (stage, body, stopped) = match &end {
            End::Stopped { stage } => (stage.clone(), s::STOPPED_BY_YOU.to_string(), true),
            End::Failed { stage, what, failure, .. } => (stage.clone(), failure_text(what, failure.as_deref()), false),
            End::Done | End::Restart { .. } | End::Step { .. } => (None, String::new(), false),
        };
        let title = match &stage {
            Some(st) => s::stopped_at(&label(st, &assemble)),
            None => s::STOPPED_EARLY.to_string(),
        };
        let r = self.restore.as_ref().expect("a restore ended");
        let mut head = if full { format!("{}\n", rows_two(&r.rows, &assemble, None)) } else { String::new() };
        head.push_str(&body);
        head.push_str("\n\n");
        head.push_str(s::BACKUP_SAFE);
        let attached = r.attached.is_some() || self.reviewed.is_empty();
        let open = self.other_open();
        let text = fit_log(full, self.log_words(true), |log| {
            let mut t = head.clone();
            if !log.is_empty() {
                t.push_str("\n\n");
                t.push_str(log);
            }
            if attached {
                t.push_str("\n\n");
                t.push_str(&open.map_or_else(|| s::ATTACHED_NO_RETRY.to_string(), s::go_on_there));
            }
            t
        });
        let mut m = Message::new(Chrome::new(o(s::SCR_FAILURE), Clean::line(&s::problem_title(&title), cap::LINE)), Clean::text(&text, cap::PROBLEM * 2));
        m.buttons = vec![Button::other(s::BTN_HELP, Some('h'), B_HELP)];
        if open.is_none() {
            m.buttons.push(if attached { Button::other(s::BTN_FIRST, None, B_FIRST) } else { Button::other(s::BTN_TRY_AGAIN, None, B_TRY) });
        }
        m.buttons.push(Button::shell());
        if self.holt.is_some() {
            m.buttons.push(Button::other(s::BTN_REPORT, Some('r'), B_REPORT));
        }
        m.buttons.push(if self.opts.dry_run || open.is_some() { Button::other(s::BTN_LEAVE, None, B_LEAVE) } else { Button::other(s::BTN_POWER_OFF, None, B_POWER) });
        m.chrome.keys = Some(o(s::FAILURE_KEYS));
        loop {
            match ui.message(&m) {
                Answer::Button(B_HELP) => {
                    if let Some(g) = self.stage_help(ui, &end, stopped) {
                        return g;
                    }
                }
                Answer::Button(B_TRY) if !attached => return self.try_again(ui),
                Answer::Button(B_FIRST) if attached => return self.first_screen(),
                Answer::Button(B_REPORT) => {
                    if let Some(g) = self.restore_report(ui) {
                        return g;
                    }
                }
                Answer::Button(B_LEAVE) if open.is_some() => return self.leave_other(),
                Answer::Button(B_LEAVE) => return Go::Exit(1),
                Answer::Button(B_POWER) => {
                    let mut q = Question::new(Chrome::ours(s::SCR_FAILURE, s::POWER_OFF_TITLE), o(self.power_off_text()));
                    q.yes = o(s::BTN_POWER_OFF);
                    q.no = o(s::BTN_BACK);
                    q.no_first = true;
                    q.esc_no = true;
                    match ui.yes_no(&q) {
                        Answer::Ok(true) => {
                            if let Some(g) = self.power_off(ui) {
                                return g;
                            }
                        }
                        Answer::Ok(false) | Answer::Back | Answer::Button(_) => {}
                        a => return Go::of(a),
                    }
                }
                Answer::Back | Answer::Ok(()) | Answer::Button(_) => {}
                a => return Go::of(a),
            }
        }
    }

    /// `may_run`'s screen: only Shell and Leave, nothing that starts another
    /// restore or turns the computer off.  Shell has the focus, so that an
    /// Enter typed while systemd was asked doesn't leave.  At a start
    /// (`earlier_run`) AGAIN: < Look again > first, which asks once more;
    /// there it is also for one that can't be followed (TITLE).
    fn may_be_running(&mut self, ui: &mut dyn Ui, title: &str, text: &str, again: bool) -> Go {
        let mut m = Message::new(Chrome::new(o(s::SCR_FAILURE), Clean::line(&s::problem_title(title), cap::LINE)), Clean::text(text, cap::PROBLEM));
        m.buttons = vec![Button::shell(), Button::other(s::BTN_LEAVE, None, B_LEAVE)];
        if again {
            m.buttons.insert(0, Button::other(s::BTN_LOOK_AGAIN, None, B_LOOK));
        }
        m.chrome.keys = Some(o(s::DONE_KEYS));
        loop {
            match ui.message(&m) {
                Answer::Button(B_LEAVE) => return Go::Exit(1),
                Answer::Ok(()) | Answer::Button(B_LOOK) if again => return Go::Stay,
                Answer::Back | Answer::Ok(()) | Answer::Button(_) => {}
                a => return Go::of(a),
            }
        }
    }

    /// Report, with the last run's events attached (RT10i).
    fn restore_report(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        self.attach = self.restore.as_ref().and_then(|r| r.events.clone()).into_iter().collect();
        let g = self.report(ui);
        self.attach.clear();
        g
    }

    /// Try again (rescue-screens.md, 10b).
    ///
    /// Until the partition stage has ended, the erase that Review confirmed
    /// is still to do (`Wipe`): Review's runs again from the first
    /// (`runs_of`: Start again's close while something is open, partition,
    /// then to close), whatever status has next.  It may tell of the restore
    /// that was there before, and going on with that one isn't what was
    /// confirmed; or, after a partition stage that couldn't let go of the
    /// disks, have no next at all.  That erases without asking, so only where
    /// the disks are shown to be as they were confirmed (`Seen`); else, and
    /// after Shell or another load (`outside`), Disks, and all is asked anew.
    ///
    /// Once it ended, or after a Go on: `status --json`, then each stage of
    /// its `resume.stages` when Go on is offered (open first after a reboot,
    /// J14; mount, boot, close when the copy is complete and only the boot
    /// stage failed: audit review P-1), else from its `next` to `close`,
    /// one by one (`runs_each`), `--commit`.  `--erase` only when partition runs again,
    /// on disks whose partition stage this session recorded.
    ///
    /// All under a new plan's hash (the plan may change after partition:
    /// holt-json.md, "What RT10j found"), which must write only the disks
    /// confirmed on Review, each the same disk (`same_disks`): else Disks,
    /// never a run.  `--erase` only when that Review erased them (not Go
    /// on's).
    ///
    /// The runs after Go on's first ones are made here too, where status had
    /// to be asked again (`asks_again`): by its Go on alone, and never one that
    /// makes anything anew, as Review said that nothing is erased.
    fn try_again(&mut self, ui: &mut dyn Ui) -> Go {
        // DECISION(try-again-starts-again): until the confirmed erase has ended, Try again starts
        // again from the erase, and asks for the disks anew if they changed. Alternative: go on
        // with the restore that was there. Default, not asked.
        let redo = self.wipe != Wipe::Past;
        // Review's runs read the backup, with secrets that may be gone.
        if redo && self.secrets_wiped {
            return self.confirm_again();
        }
        if redo && self.elsewhere() {
            return self.unsure_disks();
        }
        let asked = self.asks_again();
        let Some(l) = self.review_load(Stage::Status, false) else { return self.or_no_rest(Go::Back) };
        let st = match self.status_run(ui, &l) {
            Ok(st) => st,
            Err(g) => return self.or_no_rest(g),
        };
        let why: Vec<String> = if st.go_on { Vec::new() } else { st.why_not.iter().take(4).map(|w| Clean::line(w, cap::LINE).as_str().to_string()).collect() };
        let said = if why.is_empty() { s::NO_GO_ON.to_string() } else { why.join("; ") };
        let makes = st.resume_stages.iter().any(|x| plan::makes_or_wipes(x));
        if asked && (!st.go_on || st.ask_again || makes || st.resume_stages.is_empty()) {
            let what = s::no_go_on(&said);
            let stage = self.restore.as_ref().and_then(Restore::stage_at);
            self.end_with(End::Failed { stage, code: "no_go_on".into(), what, failure: None });
            return Go::Stay;
        }
        if redo {
            let first = if st.go_on { st.resume_stages.first().or(st.next.as_ref()) } else { st.next.as_ref() };
            let known = self.wipe != Wipe::Unsure || first.is_some_and(|x| x == "partition");
            if !known || !self.seen.as_ref().is_some_and(|x| x.holds(&st, self.wipe)) {
                return self.unsure_disks();
            }
        }
        // Status's own stages when it offers Go on: after a reboot it
        // opens first (J14); with this session's copy complete it leaves
        // the copy out (audit review P-1).  Else from next to close.
        let (stages, before, erase): (Vec<String>, Vec<(String, Mark)>, bool) = if redo {
            // (Status has no rows while something else is wrong.)
            let snapshots = st.has_snapshots() || self.restore.as_ref().is_some_and(|r| r.mark(SNAPSHOTS).is_some());
            let before = if snapshots { vec![(SNAPSHOTS.to_string(), Mark::Waiting)] } else { Vec::new() };
            (plan::stages_of(snapshots).map(str::to_string).collect(), before, true)
        } else if st.go_on && !st.resume_stages.is_empty() {
            let erase = !st.opens() && st.resume_stages.first().is_some_and(|x| x == "partition") && self.confirmed_erase;
            (st.resume_stages.clone(), before_go_on(&st), erase)
        } else if st.has_snapshots() && !st.go_on && (st.next_opens || st.next.as_ref().is_some_and(|x| !plan::makes_or_wipes(x))) {
            // The system there may be complete, and in use since: nothing goes
            // over it without bko-holt's Go on.
            let text = if self.warned.missing.is_empty() { s::go_on_refused(&said) } else { s::snapshots_no_go(&said) };
            return self.nothing_again(ui, &text);
        } else {
            // (Nor boot on files that bko-holt didn't copy: a person put them
            // there, maybe from another backup, and goes on with them by hand.)
            let by_hand = |n: &str| n == "boot" && !st.restore_complete && !st.go_on;
            let Some(next) = st.next.clone().filter(|n| STAGES.contains(&n.as_str()) && !by_hand(n)) else {
                // Done only when bko-holt also gives no reason Go on can't
                // run: after a reboot, a target it can't tell from the
                // source's own disk leaves nothing open could take, so
                // `all_done` is true though the copy may not have ended
                // (audit list A, entry 1); its reasons are shown below.
                if st.all_done && st.earlier.is_empty() && st.why_not.is_empty() {
                    let mut r = Restore::new(Vec::new(), &marks(&st, |_, _| false));
                    let now = self.sys.now();
                    r.began = now;
                    // The restore's own time and log, as Failure had them.
                    if let Some(old) = self.restore.take() {
                        r.began = old.began;
                        r.log = old.log;
                        r.last = old.last;
                        r.events = old.events;
                    }
                    r.took_ms = Some(u64::try_from(now.saturating_sub(r.began)).unwrap_or(0).saturating_mul(1000));
                    r.end = Some(End::Done);
                    self.restore = Some(r);
                    return Go::Stay;
                }
                // Go on refused (a target after a reboot that open can't
                // take back): bko-holt's reasons, not only the generic text.
                let text = if why.is_empty() { s::NO_NEXT.to_string() } else { s::no_next(&why.join("; ")) };
                return self.nothing_again(ui, &text);
            };
            (st.plan_stages().skip_while(|x| *x != next).map(str::to_string).collect(), before_next(&st, &next), next == "partition" && self.confirmed_erase)
        };
        // After the wipe only mount, boot and close are left: anything
        // else would read the backup, or make or open the containers
        // again, with secrets this session no longer has.  Mount needs
        // none (bko-holt asks for no key once the copy is complete and the
        // key steps ran: audit review P-1).
        // To make snapshots, Go on starts from the password again.
        if self.secrets_wiped && stages.iter().any(|x| !matches!(x.as_str(), "mount" | "boot" | "close")) {
            let missing = !self.warned.missing.is_empty();
            let snapshots = st.ask_again || stages.iter().any(|x| x == SNAPSHOTS);
            // DECISION(password-again-before-boot): boot failed after the wipe, and snapshots are still
            // to be made: the backup's password is asked for again at once. Alternative: run boot
            // first, and ask only for the snapshots, as no_entry does; or keep the password in
            // memory. User, 2027-01-01.
            if st.go_on && (missing || snapshots) {
                // (Done has said so.)
                if !self.restore.as_ref().is_some_and(|r| matches!(r.end, Some(End::Done))) {
                    let waits = self.restore.as_ref().is_some_and(Restore::snapshots_wait);
                    let m = Message::new(Chrome::ours(s::SCR_RESTORE, s::PASSWORD_AGAIN_TITLE), Clean::text(&s::password_again(st.only_snapshots(), waits), cap::PROBLEM));
                    match ui.message(&m) {
                        Answer::Ok(()) | Answer::Button(_) => {}
                        a => return self.or_no_rest(Go::of(a)),
                    }
                }
                self.forget_review();
                self.resume = None;
                return Go::BackTo(Step::Repository);
            }
            let text = if missing { s::snapshots_no_go(&st.why_not.join("; ")) } else { s::wiped_no_next(&stages.join(", ")) };
            return self.nothing_again(ui, &text);
        }
        // The partition stage ended before, and is to run again: only over
        // what it made, and never over a copy.
        if erase && !redo && (self.elsewhere() || st.restore_started || st.restore_complete || !self.map.iter().filter(|m| !self.leave_out.contains(&m.0)).all(|m| st.partitioned.contains(&m.1))) {
            return self.unsure_disks();
        }
        let Some(mut pl) = self.review_load(Stage::Plan, erase) else { return self.or_no_rest(Go::Back) };
        if let Some(rm) = self.restore.as_ref().and_then(|r| r.runs.last()) {
            pl.removable = rm.removable;
        }
        let p = match self.plan_run(ui, &pl, s::PLANNING_REVIEW) {
            Ok(p) => p,
            Err(g) => return self.or_no_rest(g),
        };
        let duid = matches!(self.wh.os, Os::OpenBsd | Os::NetBsd) && !redo && st.done("partition");
        if let Err(what) = same_disks(&self.confirmed, &p, duid) {
            return self.disks_moved(ui, what);
        }
        if redo && !self.seen.as_ref().is_some_and(|x| x.holds_disks(&p, &st, self.wipe)) || erase && self.elsewhere() {
            return self.unsure_disks();
        }
        if let Some(g) = self.keys_again(&p, Retry::Again) {
            return g;
        }
        if erase {
            // Begun anew, on the disks as they are now.
            let disks = self.confirmed.iter().filter_map(|d| p.candidate(&d.node)).cloned().collect();
            let erased = self.wipe != Wipe::Due || self.seen.as_ref().is_some_and(|x| x.erased);
            self.seen = Some(Seen { erased, ..Seen::new(st.clone(), disks) });
            self.wipe = Wipe::Due;
        }
        // (A first restore's `--through close` would skip a partition stage
        // on record, and assemble can't make again over what it made.)
        let runs: Vec<Load> = if redo && (self.resume.is_some() || st.partitioned.is_empty()) {
            self.runs_of(&pl, &p.plan_sha256, st.open)
        } else {
            let stages: Vec<&str> = stages.iter().map(String::as_str).collect();
            App::runs_each(&pl, &p.plan_sha256, &stages)
        };
        self.plan = Some(p);
        let mut r = Restore::new(runs, &before);
        r.ask_again = !redo && st.ask_again;
        // (Go on's first runs are of the same restore.)
        let began = self.restore.as_ref().filter(|_| asked).map(|r| r.began);
        r.began = began.unwrap_or_else(|| self.sys.now());
        self.restore = Some(r);
        Go::Stay
    }

    /// Try again has nothing to run: TEXT says why, then the restore's end.
    fn nothing_again(&mut self, ui: &mut dyn Ui, text: &str) -> Go {
        let m = Message::new(Chrome::ours(s::SCR_FAILURE, s::NO_NEXT_TITLE), Clean::text(text, cap::PROBLEM));
        match ui.message(&m) {
            Answer::Ok(()) | Answer::Back | Answer::Button(_) => self.or_no_rest(Go::Back),
            a => Go::of(a),
        }
    }

    /// After the wipe (open question 25): the keys plan P still asks for
    /// (`KEYS_ASKED_AGAIN`: its boot stage would run its key steps again,
    /// bko-holt's keys.done not being there), and only those, asked for
    /// again on the passphrase screens (typed once: the containers are
    /// there), then RETRY made again (`restore_screen`).  None: on.
    /// Normally none: the key steps ran, so bko-holt skips them.
    fn keys_again(&mut self, p: &Plan, retry: Retry) -> Option<Go> {
        if !self.secrets_wiped {
            return None;
        }
        let mut need: Vec<String> = p.problems_in(KEYS_ASKED_AGAIN).filter_map(|x| x.name.clone()).collect();
        need.sort();
        need.dedup();
        if need.is_empty() || need.iter().all(|n| self.keys.iter().any(|(_, names, _)| names.contains(n))) {
            return None;
        }
        self.need_keys = need;
        self.key_retry = Some(retry);
        self.plan = Some(p.clone());
        Some(Go::To(Step::Passphrase(0)))
    }

    /// The new plan writes a disk that isn't one confirmed on Review: its
    /// help, with Disks (the confirmations asked for again) and Back.
    fn disks_moved(&mut self, ui: &mut dyn Ui, what: String) -> Go {
        let p = super::Problem {
            code: "disks_moved",
            screen: s::SCR_FAILURE,
            title: s::MOVED_TITLE.to_string(),
            what,
            why: s::MOVED_WHY.to_string(),
            todo: s::MOVED_TODO.to_string(),
            fixes: vec![(s::BTN_TO_DISKS.to_string(), Go::BackTo(Step::Disks))],
            again: false,
            back: Some(Go::Back),
        };
        let g = self.problem(ui, p);
        if matches!(g, Go::BackTo(_)) { self.confirm_again() } else { self.or_no_rest(g) }
    }

    /// Nothing shows that the disks are as they were confirmed: Disks, which
    /// says so, and Resume and Review ask again.
    fn unsure_disks(&mut self) -> Go {
        self.disks_notice = Some(s::WIPE_UNSURE.to_string());
        self.confirm_again()
    }

    /// Back to Disks for a Review of its own; after the wipe (open question
    /// 25) that needs the repository's password again: from there, as
    /// `fix_review`'s Disks does.
    fn confirm_again(&mut self) -> Go {
        self.forget_review();
        if self.secrets_wiped {
            self.resume = None;
            return Go::BackTo(Step::Repository);
        }
        Go::BackTo(Step::Disks)
    }

    /// Review's runs and confirmations, gone: Disks or the passphrases
    /// again lead to a Review of its own.
    fn forget_review(&mut self) {
        self.restore = None;
        self.reviewed.clear();
        self.serials.clear();
        self.confirmed.clear();
        self.seen = None;
    }

    /// Something else may have written the disks since Review: `outside`, or
    /// another load wrote bko-holt's log, or bko-holt didn't say where that
    /// is.  Not while a run of ours writes there.
    fn elsewhere(&self) -> bool {
        self.outside || self.run_dir.is_none() || self.log_now() != self.log_mark
    }

    /// bko-holt's log as it is now (`log_mark`).
    pub(crate) fn log_now(&self) -> Option<(u64, u64, u64)> {
        self.run_dir.as_ref().and_then(|d| self.sys.file_mark(&d.join(LOAD_LOG)))
    }

    /// What Try again does until the partition stage that Review confirmed
    /// has ended (None: it has, or none was): it starts again, or asks again.
    fn todo_due(&self) -> Option<&'static str> {
        match self.wipe {
            Wipe::Past => None,
            _ if self.opts.dry_run => None,
            _ if self.elsewhere() => Some(s::TODO_CONFIRM_AGAIN),
            Wipe::Unsure => None,
            _ if self.not_erased() => Some(s::TODO_START_AGAIN),
            _ => Some(s::TODO_ERASE_AGAIN),
        }
    }

    /// Power off's question.
    fn power_off_text(&self) -> &'static str {
        let r = self.restore.as_ref().filter(|r| r.lacks_only_snapshots());
        match self.wipe {
            _ if r.is_some_and(Restore::snapshots_wait) => s::POWER_OFF_SNAPSHOTS_FIRST,
            _ if r.is_some() => s::POWER_OFF_SNAPSHOTS,
            Wipe::Past => s::POWER_OFF_TEXT,
            _ if self.not_erased() && !self.elsewhere() => s::POWER_OFF_NOT_ERASED,
            _ => s::POWER_OFF_UNSURE,
        }
    }

    /// What Stop's question says of the disks, by the run so far.
    fn stop_erase(&self) -> s::Erase {
        let now = self.restore.as_ref().and_then(|r| r.run.as_ref()).map(|x| Wipe::after(&x.follow));
        match (self.wipe, now) {
            (Wipe::Past, _) | (_, Some(Wipe::Past)) => s::Erase::Over,
            _ if self.outside => s::Erase::Asked,
            (_, Some(Wipe::Begun)) => s::Erase::Begun,
            _ if self.not_erased() => s::Erase::NotYet,
            _ => s::Erase::Begun,
        }
    }

    /// No run since Review has begun the erase it confirmed.
    fn not_erased(&self) -> bool {
        self.wipe == Wipe::Due && self.seen.as_ref().is_some_and(|x| !x.erased)
    }

    /// A stage's help (rescue-screens.md, "A stage's command failed"):
    /// what happened, why, what to do, the backup-is-safe line, a fix only
    /// where one is known, never the focus.  None: back to Failure.
    fn stage_help(&mut self, ui: &mut dyn Ui, end: &End, stopped: bool) -> Option<Go> {
        let host = self.restore_host();
        let failure: Option<Failure> = match end {
            End::Failed { failure, .. } => failure.as_deref().cloned(),
            _ => None,
        };
        let code = match end {
            End::Failed { code, .. } => code.clone(),
            _ => String::new(),
        };
        let program = failure.as_ref().and_then(|f| f.program.as_ref()).map(|p| p.as_str().to_string()).unwrap_or_default();
        let stage = failure.as_ref().map(|f| f.stage.as_str().to_string()).unwrap_or_default();
        let plan_here = self.plan.as_ref().map(|p| (p.boot_mode.clone(), p.efivars));
        let attached = self.restore.as_ref().is_some_and(|r| r.attached.is_some()) || self.reviewed.is_empty();
        enum Fix {
            NoEntry,
            Passphrase,
            Disks,
        }
        let (title, what, why, todo, fix, again): (String, String, String, String, Option<Fix>, bool) = if stopped {
            let at = if let End::Stopped { stage } = end { stage.as_deref() } else { None };
            (s::STOPPED_TITLE.into(), s::STOPPED_WHAT.into(), s::stopped_why(at), self.todo_due().unwrap_or(s::STOPPED_TODO).into(), None, true)
        } else if code == "efi_vars" || (code == "cmd_failed" && stage == "boot" && BOOT_PROGRAMS.contains(&program.as_str())) {
            let (mode, efivars) = plan_here.unwrap_or_default();
            let (why, todo) = boot_why(mode.as_deref(), efivars, &code);
            let prog = if program.is_empty() { "the boot loader".to_string() } else { program.clone() };
            (s::BOOT_TITLE.into(), s::boot_what(&prog, &host), why.into(), todo.into(), Some(Fix::NoEntry), false)
        } else {
            match code.as_str() {
                "wrong_passphrase" => (s::PASSPHRASE_TITLE_HELP.into(), s::PASSPHRASE_WHAT.into(), s::PASSPHRASE_WHY.into(), s::PASSPHRASE_TODO.into(), Some(Fix::Passphrase), false),
                "archiver_failed" => (s::COPY_TITLE.into(), s::COPY_WHAT.into(), s::COPY_WHY.into(), s::COPY_TODO.into(), None, true),
                "lock_held" => (s::LOCK_TITLE.into(), s::LOCK_WHAT.into(), s::LOCK_WHY.into(), s::LOCK_TODO.into(), None, true),
                "problems" => {
                    let what = match end {
                        End::Failed { what, .. } => what.clone(),
                        _ => String::new(),
                    };
                    (s::CHECKS_TITLE.into(), what, s::CHECKS_WHY.into(), s::CHECKS_TODO.into(), Some(Fix::Disks), false)
                }
                "readback_failed" | "not_done_after" | "write_failed" | "internal" | "commit_refused" => {
                    let what = failure.as_ref().map(|f| f.text.as_str().to_string()).unwrap_or_default();
                    let todo = if code == "commit_refused" { s::REFUSED_TODO } else { s::REPORT_TODO };
                    (s::GENERAL_TITLE.into(), what, s::GENERAL_WHY.into(), todo.into(), None, false)
                }
                _ => {
                    let what = match end {
                        End::Failed { what, failure: Some(f), .. } if what.is_empty() => f.text.as_str().to_string(),
                        End::Failed { what, .. } => what.clone(),
                        _ => String::new(),
                    };
                    let todo = self.todo_due().map_or_else(|| s::GENERAL_TODO.to_string(), |x| format!("{x}  {}", s::GENERAL_TODO_REPORT));
                    (s::GENERAL_TITLE.into(), what, s::GENERAL_WHY.into(), todo, None, true)
                }
            }
        };
        let text = format!("{}{what}\n\n{}{why}\n\n{}{todo}\n\n{}", s::WHAT_HAPPENED, s::WHY, s::TODO, s::BACKUP_SAFE);
        let mut m = Message::new(Chrome::new(o(s::SCR_FAILURE), Clean::line(&s::problem_title(&title), cap::LINE)), Clean::text(&text, cap::PROBLEM * 2));
        m.buttons = Vec::new();
        let fix_label = match fix {
            Some(Fix::NoEntry) => Some(s::BTN_NO_ENTRY),
            Some(Fix::Passphrase) => Some(s::BTN_PASSPHRASE_AGAIN),
            Some(Fix::Disks) => Some(s::BTN_TO_DISKS),
            None => None,
        };
        if let Some(lb) = fix_label.filter(|_| !attached) {
            m.buttons.push(Button::other(lb, None, B_FIX));
        }
        let first = m.buttons.len();
        if again && !attached {
            m.buttons.push(Button::other(s::BTN_TRY_AGAIN, None, B_TRY));
        }
        m.buttons.push(Button::shell());
        if self.holt.is_some() {
            m.buttons.push(Button::other(s::BTN_REPORT, Some('r'), B_REPORT));
        }
        m.buttons.push(Button::other(s::BTN_RAW, Some('o'), B_RAW));
        // Esc is back, as the mock's key line says; its buttons fill the
        // row, so < Back > is drawn only in plain mode, as a choice.
        if ui.full_screen() {
            m.esc_back = true;
        } else {
            m.buttons.push(Button::back());
        }
        // The fix is offered, not chosen.
        m.focus = if again && !attached { first + 1 } else { first };
        m.chrome.keys = Some(o(s::HELP_KEYS));
        loop {
            match ui.message(&m) {
                Answer::Button(B_FIX) => match fix {
                    Some(Fix::NoEntry) => {
                        let mut q = Question::new(Chrome::ours(s::SCR_FAILURE, s::NO_ENTRY_TITLE), o(s::NO_ENTRY_TEXT));
                        q.yes = o(s::BTN_NO_ENTRY);
                        q.no = o(s::BTN_BACK);
                        q.no_first = true;
                        q.esc_no = true;
                        match ui.yes_no(&q) {
                            Answer::Ok(true) => return Some(self.no_entry(ui)),
                            Answer::Ok(false) | Answer::Back | Answer::Button(_) => {}
                            a => return Some(Go::of(a)),
                        }
                    }
                    // After the wipe (open question 25) a new Review
                    // needs the repository's password again: from there.
                    Some(Fix::Passphrase | Fix::Disks) if self.secrets_wiped => {
                        self.forget_review();
                        self.resume = None;
                        return Some(Go::BackTo(Step::Repository));
                    }
                    Some(Fix::Passphrase) => {
                        self.forget_review();
                        self.resume = None;
                        return Some(Go::BackTo(Step::Passphrase(0)));
                    }
                    Some(Fix::Disks) => {
                        self.forget_review();
                        return Some(Go::BackTo(Step::Disks));
                    }
                    None => {}
                },
                Answer::Button(B_TRY) => return Some(self.try_again(ui)),
                Answer::Button(B_REPORT) => {
                    if let Some(g) = self.restore_report(ui) {
                        return Some(g);
                    }
                }
                Answer::Button(B_RAW) => {
                    if let Some(g) = self.failed_raw(ui, failure.as_ref()) {
                        return Some(g);
                    }
                }
                Answer::Back => return None,
                Answer::Ok(()) | Answer::Button(_) => {}
                a => return Some(Go::of(a)),
            }
        }
    }

    /// Install without an entry: the boot stage again with `--removable
    /// --no-nvram`, then close, under that plan's hash.  Where the other
    /// snapshots are made after it, they need the backup's password: with
    /// that, all in one run (`runs_each`); once it was wiped, boot alone, then
    /// status is asked for the rest (`asks_again`), which asks for it.
    /// The new plan must write only the disks confirmed on Review, as Try
    /// again's.
    fn no_entry(&mut self, ui: &mut dyn Ui) -> Go {
        let Some(mut pl) = self.review_load(Stage::Plan, false) else { return Go::Stay };
        pl.removable = true;
        let p = match self.plan_run(ui, &pl, s::PLANNING_REVIEW) {
            Ok(p) => p,
            Err(g) => return if g == Go::Back { Go::Stay } else { g },
        };
        // The stages before boot as this restore left them.
        let mut before: Vec<(String, Mark)> =
            self.restore.as_ref().map(|r| r.rows.iter().take_while(|x| x.name != "boot").map(|x| (x.name.clone(), x.mark)).collect()).unwrap_or_default();
        let snapshots = self.restore.as_ref().is_some_and(|r| r.mark(SNAPSHOTS).is_some());
        if snapshots {
            before.push((SNAPSHOTS.to_string(), Mark::Waiting));
        }
        let partitioned = before.iter().any(|(n, m)| n == "partition" && *m == Mark::Done);
        let duid = matches!(self.wh.os, Os::OpenBsd | Os::NetBsd) && partitioned;
        if let Err(what) = same_disks(&self.confirmed, &p, duid) {
            return self.disks_moved(ui, what);
        }
        if let Some(g) = self.keys_again(&p, Retry::NoEntry) {
            return g;
        }
        let stages: &[&str] = match snapshots {
            false => &["boot", "close"],
            true if self.secrets_wiped => &["boot"],
            true => &["boot", SNAPSHOTS, "close"],
        };
        let runs = App::runs_each(&pl, &p.plan_sha256, stages);
        self.plan = Some(p);
        let mut r = Restore::new(runs, &before);
        r.ask_again = snapshots && self.secrets_wiped;
        r.began = self.sys.now();
        self.restore = Some(r);
        Go::Stay
    }

    /// `o`: the command, its exit status, its last output, bko-holt's own
    /// stderr, and what it warned of in the runs so far.
    fn failed_raw(&mut self, ui: &mut dyn Ui, f: Option<&Failure>) -> Option<Go> {
        let mut lines: Vec<Clean> = Vec::new();
        if let Some(f) = f {
            let argv: Vec<&str> = f.argv.iter().map(Clean::as_str).collect();
            if !argv.is_empty() {
                lines.push(Clean::line(&s::raw_command(&argv.join(" ")), cap::LOG_LINE));
            }
            lines.push(o(&s::raw_status(&s::status_words(f.status, f.signal))));
            lines.extend(Clean::text(f.text.as_str(), cap::PROBLEM).lines());
            if !f.tail.is_empty() {
                lines.push(o(s::RAW_TAIL));
                lines.extend(f.tail.iter().map(|l| Clean::line(&format!("  {}", l.as_str()), cap::LOG_LINE)));
            }
        }
        let stderr = self.restore.as_ref().map(|r| r.stderr.clone()).unwrap_or_default();
        if !stderr.is_empty() {
            lines.push(Clean::default());
            lines.push(o(s::RAW_STDERR));
            lines.extend(stderr);
        }
        if self.warned.n > 0 {
            lines.push(Clean::default());
            lines.extend(self.warned.lines());
        }
        let mut v = TextView::new(Chrome::ours(s::SCR_FAILURE, s::RAW_FAILED_TITLE), lines);
        v.buttons.push(Button::back());
        match ui.view(&v) {
            Answer::Ok(()) | Answer::Back => None,
            a => Some(Go::of(a)),
        }
    }

    // ---- An earlier bko-rescue's restore ----

    /// At start: run.json names a session whose load is still running, or
    /// whose bko-rescue is open and may start another (follow it), or one
    /// with both gone (its files wiped now).  While the load's pid isn't
    /// known, systemd is asked whether its unit runs.  With no clear
    /// answer nothing is wiped, and nothing here leads to another restore;
    /// with no unit to ask of nothing is wiped either (`earlier_unknown`).
    pub(crate) fn earlier_run(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        let base = self.sys.run_base();
        let at = base.join(RUN_JSON);
        let b = self.sys.read(&at, RUN_JSON_MAX)?;
        let Some(f) = run_file(&base, &b).filter(|f| f.dir != self.session.dir && f.dir.is_dir()) else {
            let _ = std::fs::remove_file(at);
            return None;
        };
        let host = f.host.as_deref().map_or_else(|| "this machine".to_string(), |h| Clean::line(h, cap::HOSTNAME).as_str().to_string());
        let (pid, ended) = load_of(&*self.sys, &f);
        let open = f.owner.open(&*self.sys);
        // Whether it runs, its unit is then all there is to go by.
        let unsaid = pid.is_none() && !ended && open.is_none();
        let mut unit = f.unit.as_deref().filter(|_| unsaid);
        if let Some(u) = unit {
            match self.unit_runs(ui, u) {
                Ok(Some(true)) => {}
                Ok(Some(false)) => unit = None,
                Ok(None) => return Some(self.may_be_running(ui, s::MAY_RUN_TITLE, &s::may_run_yet(&host, u), true)),
                Err(g) => return Some(g),
            }
        } else if unsaid {
            return self.earlier_unknown(ui, &host);
        }
        let runs = pid.map_or(unit.is_some(), |p| self.sys.alive(p)) && !ended;
        if !runs && open.is_none() {
            // Unless its bko-rescue started one more before it went.
            if self.sys.read(&at, RUN_JSON_MAX).as_ref() != Some(&b) {
                return Some(Go::Stay);
            }
            sys::end_session(&f.dir);
            let _ = std::fs::remove_file(at);
            return None;
        }
        let text = open.map_or_else(|| s::earlier(&host, pid), |p| s::earlier_open(&host, p));
        let mut m = Message::new(Chrome::ours(s::SCR_RESTORE, s::EARLIER_TITLE).first(), Clean::text(&text, cap::PROBLEM));
        m.buttons = vec![Button::other(s::BTN_FOLLOW, None, B_FOLLOW), Button::shell()];
        match ui.message(&m) {
            Answer::Button(B_FOLLOW) | Answer::Ok(()) => {}
            a => return Some(Go::of(a)),
        }
        // Another run by now (Try again's first is events-1 again), or the
        // restore ended: looked at anew, never followed as the old one.
        if self.sys.read(&at, RUN_JSON_MAX).as_ref() != Some(&b) {
            return Some(Go::Stay);
        }
        self.restore = None;
        self.warned = Warned::default();
        if let Err(why) = self.follow_run(&f, unit) {
            // It runs, or is open there, all the same: the first screens
            // would lead to another.
            let why = Clean::line(&why, cap::PROBLEM);
            let text = match open.filter(|_| !runs) {
                Some(p) => s::cant_follow_open(&host, p, why.as_str()),
                None => s::cant_follow(&host, why.as_str()),
            };
            return Some(self.may_be_running(ui, s::CANT_FOLLOW_TITLE, &text, true));
        }
        self.first = Step::Restore;
        Some(Go::Swap(Step::Restore))
    }

    /// A run with no pid, no end and no unit, its bko-rescue gone: it may
    /// be running, so nothing is wiped.  Not by bko-holt's lock: load takes
    /// it only once it has read the layout, so no lock doesn't say that no
    /// load runs.
    fn earlier_unknown(&mut self, ui: &mut dyn Ui, host: &str) -> Option<Go> {
        let mut m = Message::new(Chrome::ours(s::SCR_RESTORE, s::EARLIER_UNKNOWN_TITLE).first(), Clean::text(&s::earlier_unknown(host), cap::PROBLEM));
        m.buttons = vec![Button::other(s::BTN_LOOK_AGAIN, None, B_LOOK), Button::other(s::BTN_GO_ON, None, B_ANYWAY), Button::shell()];
        match ui.message(&m) {
            Answer::Button(B_ANYWAY) => None,
            Answer::Button(_) | Answer::Ok(()) => Some(Go::Stay),
            a => Some(Go::of(a)),
        }
    }

    /// Whether systemd runs UNIT, asked as when it was to start it (sys.rs's
    /// `start_unit`).  None: it doesn't say, or the start still waits.
    fn unit_runs(&mut self, ui: &mut dyn Ui, unit: &str) -> Result<Option<bool>, Go> {
        let Some(ctl) = self.sys.which("systemctl") else { return Ok(None) };
        let c = sys::ask_unit(&ctl, unit, sys::ASK_SYSTEMD);
        let out = self.run_job(ui, s::SCR_START, s::CHECK_HOLT_TITLE, o(s::ASKING_SYSTEMD), c)?;
        Ok(sys::unit_started(&out.stdout))
    }

    /// What bko-holt warned of in the runs before run.json F's that weren't
    /// followed here, from their events, as far as they are still there.
    fn warned_before(&mut self, f: &RunFile) {
        let this = run_no(&f.events).unwrap_or(0);
        // The runs of a restore tried again count from 1 again.
        let last = self.restore.as_ref().and_then(|r| r.events.as_deref()).and_then(run_no).filter(|&n| n < this).unwrap_or(0);
        for n in last + 1..this {
            let Ok(mut job) = self.sys.attach(None, &f.dir.join(format!("events-{n}")), &f.dir.join(format!("stderr-{n}")), None) else { return };
            let (mut run, mut buf, mut end) = (Follow::new(), Vec::new(), false);
            while !end {
                buf.clear();
                end = job.read(&mut buf, EVENTS_PER_TICK);
                run.feed(&buf, 0);
            }
            self.warned.add(&run);
        }
    }

    /// Follow run.json F's run, from its events' begin: in the Restore
    /// that followed the one before it, else a new one.  UNIT: its unit,
    /// when only systemd says that it runs.  Without that, a run
    /// `not_begun` is waited for, as its open bko-rescue's next
    /// (`next_followed`).
    fn follow_run(&mut self, f: &RunFile, unit: Option<&str>) -> Result<(), String> {
        let waits = unit.is_none() && not_begun(&*self.sys, f);
        let job = if waits { None } else { Some(self.sys.attach(load_of(&*self.sys, f).0, &f.events, &f.stderr, unit)?) };
        if !waits {
            self.warned_before(f);
        }
        let now = self.sys.now();
        let r = self.restore.get_or_insert_with(|| {
            let mut r = Restore::new(Vec::new(), &[]);
            r.began = now;
            r
        });
        if f.before.iter().any(|(n, _)| n == SNAPSHOTS) {
            add_snapshots(&mut r.rows);
        }
        // An older bko-rescue's run.json doesn't say what came before.
        if f.steps_left.is_some() {
            for row in &mut r.rows {
                let mark = f.before.iter().find(|(n, _)| *n == row.name).map_or(Mark::Waiting, |x| x.1);
                if row.mark != mark {
                    row.mark = mark;
                    row.took_ms = None;
                }
            }
        }
        r.stop_asked = false;
        // The one waited for is still to come too: its wait isn't Done.
        let steps_left = f.steps_left.map(|n| n.saturating_add(u64::from(waits)));
        r.attached = Some(Attached { dir: f.dir.clone(), steps_left, owner: f.owner.clone(), open: None, over: false, keys_wiped: false });
        r.events = (!waits).then(|| f.events.clone());
        r.unit = f.unit.clone();
        r.run = job.map(|job| Run {
            job,
            follow: Follow::new(),
            buf: Vec::new(),
            t0: Instant::now(),
            drained: false,
            exit: None,
            events: f.events.clone(),
            expect: None,
            commit: true,
            dry_run: false,
            killed: None,
            keys_wiped: false,
        });
        Ok(())
    }
}

/// The progress screen's text: the stages, then what runs now; in plain
/// mode the line before them and the stages begun.
fn screen_text(r: &Restore, assemble: &[String], full: bool, host: &str, dry: bool) -> Clean {
    let rows = r.merged();
    if !full {
        let head = if dry { s::dry_plain(host) } else { s::restoring_plain(host) };
        let begun = rows_plain(&rows, assemble);
        let t = if begun.is_empty() { head } else { format!("{head}\n{}", begun.trim_end()) };
        return Clean::text(&t, cap::PROBLEM);
    }
    let mut t = rows_text(&rows, assemble);
    t.push('\n');
    let f = r.run.as_ref().map(|x| &x.follow);
    let now = match f {
        _ if r.stop_asked && f.is_some_and(|f| !f.stopping) => s::NOW_STOPPING.to_string(),
        Some(f) if f.error.is_some() => s::now_unreadable(f.error.as_ref().map_or("", Clean::as_str)),
        Some(f) if f.doing.is_some() => s::now(f.doing.as_ref().map_or("", Clean::as_str)),
        Some(f) if f.started => match rows.iter().find(|x| x.mark == Mark::Running) {
            Some(x) => s::now(&label(&x.name, assemble).to_lowercase()),
            None => s::NOW_BETWEEN.to_string(),
        },
        _ => s::NOW_STARTING.to_string(),
    };
    t.push_str(&now);
    Clean::text(&t, cap::PROBLEM)
}

/// An end screen's text, from BUILD with the first of the log's WORDS
/// (`log_words`, the longest first) whose text fits the box: text past
/// MAX_BODY rows is cut, not scrolled.  The last words when none fits (as
/// before open question 26), and the first on a line Ui, which cuts
/// nothing.
fn fit_log(full: bool, words: Vec<String>, build: impl Fn(&str) -> String) -> String {
    let mut last = String::new();
    for w in &words {
        last = build(w);
        if !full || fits(&Clean::text(&last, cap::PROBLEM * 2)) {
            break;
        }
    }
    last
}

/// Whether a message's box has the rows for T.
fn fits(t: &Clean) -> bool {
    crate::text::wrap(t, usize::from(crate::widgets::TEXT_W)).len() <= usize::from(crate::widgets::MAX_BODY)
}

/// A failed stage's error as Failure shows it: `grub-install failed (exit
/// status 1):` and bko-holt's lines under it, at most ERROR_LINES.
fn failure_text(what: &str, f: Option<&Failure>) -> String {
    let Some(f) = f else { return what.to_string() };
    let mut lines: Vec<String> = Vec::new();
    if let Some(p) = &f.program {
        lines.push(s::exit_status(p.as_str(), &s::status_words(f.status, f.signal)));
    }
    let body: Vec<&str> = f.text.as_str().lines().collect();
    // bko-holt's first line says what failed; Failure's own line says it
    // when the program is named.
    let skip = usize::from(f.program.as_ref().is_some_and(|p| body.first().is_some_and(|l| l.starts_with(&format!("{} failed", p.as_str())))));
    // Indented, its wrapped lines too (the mock's).
    let inner = usize::from(crate::widgets::TEXT_W).saturating_sub(2);
    let rest: Vec<String> = body[skip..].iter().flat_map(|l| crate::text::wrap(&Clean::line(l.trim(), cap::PROBLEM), inner)).map(|l| format!("  {}", l.as_str())).collect();
    let more = rest.len().saturating_sub(ERROR_LINES);
    lines.extend(rest.into_iter().take(ERROR_LINES));
    if more > 0 {
        lines.push(s::error_more(more));
    }
    lines.join("\n")
}

/// How a run ended, from its events and exit (holt-json.md, "Exit
/// statuses"): None when it is through and the next may start.  Whatever
/// isn't plainly done isn't (Principle 6).
fn judge(run: &Run, version: Option<&str>) -> Option<End> {
    let f = &run.follow;
    let failed = |code: &str, what: String, failure: Option<Box<Failure>>| Some(End::Failed { stage: None, code: code.to_string(), what, failure });
    if let Some(why) = &run.killed {
        return failed("not_asked", format!("{}: {}.", s::NOT_ASKED, Clean::line(why, cap::LINE).as_str()), None);
    }
    if let Some(e) = &f.error {
        return failed("bad_events", format!("{}: {}.", s::BAD_EVENTS, e.as_str()), None);
    }
    let status = s::status_words(run.exit.flatten().map(i64::from), None);
    if let Some(r) = &f.refusal {
        return failed("refused", s::refused(r.text.as_str()), None);
    }
    if f.started {
        let commit_ok = if run.dry_run { f.not_dry().is_none() } else { f.commit == Some(run.commit) && f.dry_run == Some(false) };
        let version_ok = version.is_none_or(|v| f.version.as_deref() == Some(v));
        let hash_ok = run.expect.as_ref().is_none_or(|h| f.plan_sha256.as_ref() == Some(h));
        if !(commit_ok && version_ok && hash_ok) {
            return failed("not_asked", format!("{}.", s::NOT_ASKED), None);
        }
    }
    if f.ended == Some(5) || f.stopped == Some(true) {
        return Some(End::Stopped { stage: None });
    }
    if let Some(ps) = &f.problems {
        let text: Vec<String> = ps.iter().map(|(c, t)| format!("{} ({})", t.as_str(), c.as_str())).collect();
        return failed("problems", s::checks_stopped(&text.join("; ")), None);
    }
    // Haiku's stop for a restart after partitioning (RT14): its event, end
    // 6 and exit 6, nothing failed.  Anything less is no restart.
    if let Some(next) = &f.restart_next {
        if f.ended == Some(6) && run.exit == Some(Some(6)) && f.failed.is_none() {
            return Some(End::Restart { next: next.as_str().to_string() });
        }
    }
    if let Some(x) = &f.failed {
        let code = x.code.as_str().to_string();
        return Some(End::Failed { stage: Some(x.stage.as_str().to_string()), code, what: String::new(), failure: Some(Box::new(x.clone())) });
    }
    // The system is restored, but not all its btrfs snapshots are: through too,
    // and the end screen says so (`Warned`).
    let through = if f.missing.is_some() { 7 } else { 0 };
    let exit_ok = run.exit.flatten().is_none_or(|c| i64::from(c) == through) && run.exit.is_some();
    match f.ended {
        Some(e) if e == through && exit_ok && !f.odd_skip && f.unfinished().is_none() => None,
        Some(e) if e == through && exit_ok => failed("unclear", format!("{}.", s::UNCLEAR), None),
        // A stop that came too late is the first arm's (end 0, exit 0, all
        // through); end 0 with another exit says two things: not Done.
        Some(e) => failed("exit", s::ended_with(&format!("bko-holt's end event says exit {e}"), &status), None),
        None => failed("no_end", s::ended_with(s::NO_END, &status), None),
    }
}

/// A restore log's stamp (`YYYYMMDDTHHMMSSZ`, time::stamp_z) from its
/// name, when it is one of ours: `STAMP.log.gz`, or `STAMP.log` where
/// there was no gzip.
fn log_stamp(name: &str) -> Option<&str> {
    let (stamp, tail) = (name.get(..16)?, name.get(16..)?);
    let b = stamp.as_bytes();
    let ok = b[..8].iter().all(u8::is_ascii_digit) && b[8] == b'T' && b[9..15].iter().all(u8::is_ascii_digit) && b[15] == b'Z';
    (ok && (tail == ".log.gz" || tail == ".log")).then_some(stamp)
}

/// The logs in NAMES (a machine's `restore-logs/`) that go once NEW is
/// written there: the others beyond the newest KEEP - 1, by stamp (a UTC
/// timestamp: fixed-width digits, so by name is by time).  NEW always
/// stays; files that aren't logs stay.
///
/// When another log's stamp isn't earlier than NEW's, none go, and the
/// latest other stamp comes back (holt-json.md's open question 26): a
/// clock is wrong, this computer's or the one that saved that log, so
/// "newest" can't be told, and the log just written would sort first.
/// Stamps come from the clocks alone (FAT's file times too), so no other
/// order is safe.  Defaults taken: this holds however few logs there are,
/// so the end screen says the clock looks wrong even when nothing would
/// have gone; and a log of the same second (`.log` beside `.log.gz`)
/// counts as not earlier: two restores never end in one second under a
/// right clock.
pub(crate) fn logs_to_remove(names: &[String], new: &str, keep: usize) -> (Vec<String>, Option<String>) {
    let new_stamp = log_stamp(new);
    let mut others: Vec<(&str, &String)> = names.iter().filter(|n| n.as_str() != new).filter_map(|n| log_stamp(n).map(|st| (st, n))).collect();
    others.sort_unstable();
    if let (Some(n), Some((latest, _))) = (new_stamp, others.last()) {
        if *latest >= n {
            return (Vec::new(), Some((*latest).to_string()));
        }
    }
    let room = keep.saturating_sub(usize::from(new_stamp.is_some() && names.iter().any(|x| x == new)));
    let gone = &others[..others.len().saturating_sub(room)];
    (gone.iter().map(|(_, n)| (*n).clone()).collect(), None)
}

/// Once NEW is written in `dir`, the restore logs there beyond the newest
/// `keep` removed, unless a clock looks wrong (`logs_to_remove`).  How
/// many went, or NEW's stamp and the latest other when none did.
pub(crate) fn prune(dir: &Path, keep: usize, new: &str) -> super::report::Pruned {
    let Ok(rd) = std::fs::read_dir(dir) else { return super::report::Pruned::default() };
    // Files only: a folder with a log's name is no log, and can't go.
    let names: Vec<String> = rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).filter_map(|e| e.file_name().to_str().map(str::to_string)).collect();
    let (gone, latest) = logs_to_remove(&names, new, keep);
    let removed = gone.iter().filter(|x| std::fs::remove_file(dir.join(x)).is_ok()).count();
    let clock = latest.map(|l| (log_stamp(new).unwrap_or_default().to_string(), l));
    super::report::Pruned { removed, clock }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_labels() {
        assert_eq!(dur(2_100), "2 s");
        assert_eq!(dur(21 * 60_000 + 5), "21 min");
        assert_eq!(dur(3 * 3_600_000 + 5 * 60_000), "3 h 5 min");
        assert_eq!(label("assemble", &["cryptsetup".into()]), "Set up encryption");
        assert_eq!(label("assemble", &["mdadm".into(), "pvcreate".into()]), "Set up RAID and volumes");
        let both: Vec<String> = vec!["mdadm".into(), "cryptsetup".into()];
        assert_eq!(label("assemble", &both), "Set up RAID and encryption");
        // The longest label never runs into what comes after it.
        let row = |name: &str, mark, took_ms| Row { name: name.into(), mark, took_ms, would: 9, would_restore: None };
        let rows = [row("assemble", Mark::Done, Some(12_000)), row("format", Mark::Would, None)];
        assert_eq!(rows_text(&rows, &both), "  [x] Set up RAID and encryption  12 s\n  [~] Make filesystems            would run 9 commands\n");
        assert_eq!(rows_two(&rows, &both, None), "  [x] Set up RAID and encryption  [~] Make filesystems\n");
        assert_eq!(label("restore", &[]), "Copy your files back");
    }

    #[test]
    fn the_lock_and_paths() {
        assert_eq!(read_lock(br#"{"pid": 4711, "start": "123456"}"#), Some((4711, Some("123456".into()))));
        assert_eq!(read_lock(br#"{"pid": 4711, "start": null}"#), Some((4711, None)));
        assert_eq!(read_lock(b"not json"), None);
        assert_eq!(read_lock(br#"{"pid": -1}"#), None);
        assert!(plain_path("/run/bko-holt/log/load.log") && !plain_path("/run/../etc/shadow") && !plain_path("log"));
        assert!(plain_name("0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90") && !plain_name("../../etc") && !plain_name("..") && !plain_name(""));
    }

    #[test]
    fn two_a_row_with_the_time() {
        let rows: Vec<Row> = plan::stages_of(false).map(|n| Row::new(n, Mark::Done)).collect();
        let t = rows_two(&rows, &["cryptsetup".into()], Some("36 min"));
        let l: Vec<&str> = t.lines().collect();
        assert_eq!(l[0], "  [x] Make partitions           [x] Set up encryption");
        assert_eq!(l[3], format!("  [x] Finish{}in 36 min", " ".repeat(51 - 12)));
        // With the other snapshots.
        let rows: Vec<Row> = plan::stages_of(true).map(|n| Row::new(n, Mark::Done)).collect();
        assert_eq!(rows_two(&rows, &[], Some("36 min")).lines().last(), Some("  [x] Make the other snapshots  [x] Finish         in 36 min"));
    }

    /// A run whose job is over: only its events matter.
    struct Over;
    impl sys::Running for Over {
        fn read(&mut self, _: &mut Vec<u8>, _: usize) -> bool {
            true
        }
        fn ended(&mut self, _: Option<u32>) -> Option<Option<i32>> {
            Some(Some(0))
        }
        fn pid(&self) -> Option<u32> {
            None
        }
        fn term(&mut self, _: u32) -> bool {
            false
        }
        fn stderr(&self) -> Vec<u8> {
            Vec::new()
        }
        fn detached(&self) -> bool {
            true
        }
        fn kill(&mut self) {}
    }

    const START: &str = r#"{"event":"start","format":"bko-holt-events","schema":1,"version":"0.2.6","pid":4711,"commit":true,"dry_run":false,"stages":["partition","assemble","format","mount","restore","boot","close"],"plan_sha256":"d96eb1cb050075fea9a149802f66715587293889b6fbaa05015e53c0edfd54b1","log":"/run/bko-holt/log/load.log","layout":{"hostname":"lovelace"}}"#;

    /// A Run fed `lines`, each at its ms, begun `ago_ms` ago.
    fn run_of(lines: &[(&str, u64)], exit: Option<i32>, ago_ms: u64) -> Run {
        let mut follow = Follow::new();
        for (l, ms) in lines {
            follow.feed(format!("{l}\n").as_bytes(), *ms);
        }
        let t0 = Instant::now().checked_sub(std::time::Duration::from_millis(ago_ms)).expect("up long enough");
        Run { job: Box::new(Over), follow, buf: Vec::new(), t0, drained: true, exit: Some(exit), events: PathBuf::new(), expect: None, commit: true, dry_run: false, killed: None, keys_wiped: false }
    }

    fn stage(st: &str, from: u64, secs: u64) -> Vec<(String, u64)> {
        vec![(format!(r#"{{"event":"stage","stage":"{st}","commands":1}}"#), from), (format!(r#"{{"event":"stage_done","stage":"{st}","secs":{secs},"checked":true}}"#), from + secs * 1000)]
    }

    #[test]
    fn an_end_zero_with_another_exit_is_never_done() {
        let mut lines: Vec<(String, u64)> = vec![(START.to_string(), 0)];
        for st in STAGES {
            lines.extend(stage(st, 0, 1));
        }
        lines.push((r#"{"event":"end","exit":0,"stopped":false,"secs":7.0}"#.to_string(), 9000));
        let l: Vec<(&str, u64)> = lines.iter().map(|(a, b)| (a.as_str(), *b)).collect();
        assert!(judge(&run_of(&l, Some(0), 0), None).is_none(), "end 0, exit 0, every stage through: Done");
        // The same events, its exit 1 (a stop asked or not): Failure.
        match judge(&run_of(&l, Some(1), 0), None) {
            Some(End::Failed { code, .. }) => assert_eq!(code, "exit"),
            e => panic!("{e:?}"),
        }
        // End 7 is Done's too (`Warned` has the snapshots), but only with their
        // names and exit 7.
        let mut l7 = l.clone();
        l7.pop();
        let missing = r#"{"event":"failed","stage":"restore","n":null,"code":"snapshots_failed","text":"x","tail":[],"missing":[{"path":"@s/1","text":"@s/1: failed"}]}"#;
        let end7 = (r#"{"event":"end","exit":7,"stopped":false,"secs":7.0,"snapshots_missing":1}"#, 9000);
        for (named, exit, done) in [(true, 7, true), (true, 1, false), (true, 0, false), (false, 7, false)] {
            let v: Vec<(&str, u64)> = l7.iter().copied().chain(named.then_some((missing, 8999))).chain([end7]).collect();
            assert_eq!(judge(&run_of(&v, Some(exit), 0), None).is_none(), done, "{named} {exit}");
        }
        // A stage start named that never came: not Done, end 0 or not.
        let short: Vec<(&str, u64)> = l.iter().filter(|(x, _)| !x.contains("\"close\"")).copied().collect();
        assert!(matches!(judge(&run_of(&short, Some(0), 0), None), Some(End::Failed { .. })));
    }

    /// RT14 (Haiku): bko-holt's stop after partitioning for a restart is
    /// Restart to go on only with its event, end 6 and exit 6, and nothing
    /// failed; end 6 without the event, or the event with another exit, is
    /// a Failure, as any end bko-rescue can't account for.
    #[test]
    fn a_restart_after_partitioning_is_no_failure() {
        let mut lines: Vec<(String, u64)> = vec![(START.to_string(), 0)];
        lines.extend(stage("partition", 0, 1));
        let restart = r#"{"event":"restart_needed","stage":"partition","next":"assemble","why":"this system sees the new partitions only once restarted"}"#;
        let end6 = r#"{"event":"end","exit":6,"stopped":false,"secs":1.0}"#;
        let with = |extra: &[&str]| -> Vec<(String, u64)> {
            let mut v = lines.clone();
            v.extend(extra.iter().map(|x| (x.to_string(), 2000)));
            v
        };
        let judged = |l: &[(String, u64)], exit: i32| {
            let l: Vec<(&str, u64)> = l.iter().map(|(a, b)| (a.as_str(), *b)).collect();
            judge(&run_of(&l, Some(exit), 0), None)
        };
        match judged(&with(&[restart, end6]), 6) {
            Some(End::Restart { next }) => assert_eq!(next, "assemble"),
            e => panic!("{e:?}"),
        }
        for (l, exit) in [(with(&[end6]), 6), (with(&[restart, end6]), 1), (with(&[restart, r#"{"event":"end","exit":1,"stopped":false}"#]), 1)] {
            assert!(matches!(judged(&l, exit), Some(End::Failed { .. })), "{l:?} {exit}");
        }
        // Haiku's restart and power off ask nothing of the programs running.
        assert_eq!(restart_argv(Os::Haiku), ["shutdown", "-r", "-q"]);
        assert_eq!(power_off_argv(Os::Haiku), ["shutdown", "-q"]);
    }

    #[test]
    fn a_skip_doesnt_untick_an_earlier_runs_stage() {
        let mut rows: Vec<Row> = STAGES.iter().map(|n| Row { name: n.to_string(), mark: if *n == "partition" { Mark::Done } else { Mark::Waiting }, took_ms: Some(2000), would: 0, would_restore: None }).collect();
        let skip = r#"{"event":"skip","stage":"partition","state":"done","why":""}"#;
        let r = run_of(&[(START, 0), (skip, 0)], None, 0);
        merge(&mut rows, &r.follow, 0);
        assert_eq!(rows[0].mark, Mark::Done, "Start again's partition, then --through close skipping it");
        let mut fresh: Vec<Row> = STAGES.iter().map(|n| Row { name: n.to_string(), mark: Mark::Waiting, took_ms: None, would: 0, would_restore: None }).collect();
        merge(&mut fresh, &r.follow, 0);
        assert_eq!(fresh[0].mark, Mark::Skipped, "a skip alone is never a tick");
    }

    #[test]
    fn a_long_runs_tail_still_shows_its_end() {
        let mut b = b"ress\",\"bytes\":5}\n".to_vec();
        b.extend_from_slice(b"{\"event\":\"progress\",\"bytes\":9}\n{\"event\":\"end\",\"exit\":0}\n");
        assert_eq!(scan_tail(&b, false), (None, true), "the line it began in is left out, the end found");
        let mut whole = START.as_bytes().to_vec();
        whole.extend_from_slice(b"\n{\"event\":\"stage\",\"stage\":\"partition\"}\n{\"event\":\"cmd\",\"st");
        assert_eq!(scan_tail(&whole, true), (Some(4711), false), "its pid from start; a line being written isn't an end");
    }

    #[test]
    fn the_boot_help_follows_the_plans_boot_mode() {
        // holt's efi_vars on a UEFI start whose variables are read-only.
        assert_eq!(boot_why(Some("uefi"), Some(false), "efi_vars"), (s::BOOT_WHY_READ_ONLY, s::BOOT_TODO_UEFI));
        assert_eq!(boot_why(Some("uefi"), Some(true), "cmd_failed"), (s::BOOT_WHY_UEFI, s::BOOT_TODO_UEFI));
        assert_eq!(boot_why(Some("bios"), Some(false), "efi_vars"), (s::BOOT_WHY_BIOS, s::BOOT_TODO_BIOS));
        assert_eq!(boot_why(None, Some(false), "cmd_failed"), (s::BOOT_WHY_BIOS, s::BOOT_TODO_BIOS));
    }

    #[test]
    fn only_the_disks_confirmed_are_written() {
        let disk = |node: &str, size: u64, serial: Option<&str>| plan::Disk { node: node.into(), path: format!("/dev/{node}"), size_bytes: size, serial: serial.map(str::to_string), ..plan::Disk::default() };
        let plan_of = |c: Vec<plan::Disk>| Plan {
            disks: c.iter().map(|d| plan::Pair { source: plan::Source::default(), target: Some(plan::Target { node: d.node.clone(), writes: vec!["format".into()], ..plan::Target::default() }) }).collect(),
            candidates: c,
            ..Plan::default()
        };
        let confirmed = vec![disk("sd1", 12_884_901_888, Some("52fcb0b7cd1d05e5"))];
        assert_eq!(same_disks(&confirmed, &plan_of(confirmed.clone()), false), Ok(()));
        // Another disk at sd1: its size, then its serial.
        let bigger = plan_of(vec![disk("sd1", 16_106_127_360, Some("52fcb0b7cd1d05e5"))]);
        assert_eq!(same_disks(&confirmed, &bigger, false), Err(s::moved_what("sd1", s::WORD_SIZE)));
        let other = plan_of(vec![disk("sd1", 12_884_901_888, Some("a0b1c2d3e4f50617"))]);
        assert_eq!(same_disks(&confirmed, &other, false), Err(s::moved_what("sd1", s::WORD_SERIAL)));
        // OpenBSD's DUID, written by the partition stage: once it is done.
        assert_eq!(same_disks(&confirmed, &other, true), Ok(()));
        assert!(same_disks(&confirmed, &bigger, true).is_err(), "the DUID only");
        // A disk not confirmed, written: never.
        let more = plan_of(vec![confirmed[0].clone(), disk("sd2", 12_884_901_888, None)]);
        assert_eq!(same_disks(&confirmed, &more, false), Err(s::moved_new("sd2")));
        assert_eq!(same_disks(&[], &plan_of(confirmed.clone()), false), Err(s::moved_new("sd1")), "nothing confirmed: nothing written");
    }

    #[test]
    fn the_restore_screen_as_the_mock_draws_it() {
        // rescue-screens.md, "9. Restore": four stages done, the copy
        // running for 21 min, 62 %; no files count (progress has none).
        let mut lines: Vec<(String, u64)> = vec![(START.to_string(), 0)];
        let mut at = 0;
        for (st, secs) in [("partition", 2), ("assemble", 9), ("format", 4), ("mount", 1)] {
            lines.extend(stage(st, at, secs));
            at += secs * 1000;
        }
        lines.push((r#"{"event":"stage","stage":"restore","commands":2}"#.to_string(), at));
        lines.push((r#"{"event":"cmd","stage":"restore","n":1,"of":2,"kind":"run","argv":["/usr/bin/rustic-bko","restore","latest","/mnt/bko-target"],"why":"","archiver":{"part":1,"parts":1},"would":false}"#.to_string(), at));
        lines.push((r#"{"event":"progress","stage":"restore","n":1,"part":1,"parts":1,"bytes":38200000000,"total_bytes":61200000000,"secs":1260,"errors":0}"#.to_string(), at + 1_260_000));
        let l: Vec<(&str, u64)> = lines.iter().map(|(a, b)| (a.as_str(), *b)).collect();
        let mut r = Restore::new(Vec::new(), &[]);
        r.run = Some(run_of(&l, None, at + 21 * 60_000 + 30_000));
        let mut p = progress_of(true, false, "lovelace");
        p.text = screen_text(&r, &["cryptsetup".to_string()], true, "lovelace", false);
        let f = &r.run.as_ref().unwrap().follow;
        let fig = format!("{}   {}", f.figures().as_str(), s::minutes_left(14));
        let mut d = crate::widgets::Dialog::progress(&p);
        d.set_progress(None, f.pct(), Clean::line(&fig, cap::LINE));
        let c = d.canvas();
        let mut text = c.dump(crate::term::out::Lines::Utf8, true);
        let screen: Vec<&str> = text.lines().take(24).collect();
        for want in [
            "  │   [x] Make partitions           2 s                                      │",
            "  │   [>] Copy your files back      running for 21 min                       │",
            "  │   [ ] Finish                                                             │",
            "  │ Now: copying your files back.                                            │",
            " l: log | Tab: to Cancel | Enter on Cancel: stop (asks first) | Esc: nothing",
        ] {
            assert!(screen.iter().any(|x| x.trim_end() == want.trim_end()), "{want}\n{}", screen.join("\n"));
        }
        // The gauge, its figures and Cancel are the widgets' own (their
        // bar, `38.2 GB of 61.2 GB` and a padded button: w-progress.txt).
        assert!(screen.iter().any(|x| x.contains("62 %")) && screen.iter().any(|x| x.contains("38.2 GB of 61.2 GB   about 14 min left")), "{}", screen.join("\n"));
        assert!(screen[20].contains("Cancel") && screen[19].trim_matches(|c| c == ' ' || c == '│').is_empty(), "Cancel at the box's foot: {}", screen.join("\n"));
        text.push_str(&c.dump(crate::term::out::Lines::Ascii, false).lines().take(24).collect::<Vec<_>>().join("\n"));
        text.push('\n');
        crate::testkit::golden("tests/screens/app-restore.txt", &text);
    }

    #[test]
    fn the_wait_for_another_bko_rescues_next_run() {
        let mut r = Restore::new(Vec::new(), &[("partition".into(), Mark::Done), ("assemble".into(), Mark::Done), ("format".into(), Mark::Skipped), ("mount".into(), Mark::Done)]);
        r.rows[4].mark = Mark::Done;
        r.rows[4].took_ms = Some(21 * 60_000);
        let p = waiting_of(true, "lovelace", &r.rows, &["cryptsetup".to_string()], 411);
        let mut d = crate::widgets::Dialog::progress(&p);
        d.set_progress(None, None, Clean::default());
        let c = d.canvas();
        let mut text = c.dump(crate::term::out::Lines::Utf8, true);
        let screen = text.lines().take(24).collect::<Vec<_>>().join("\n");
        for want in ["[x] Copy your files back      21 min", "[ ] Make it bootable", "Now: waiting for the next step.", "kill 411", "< Leave bko-rescue >", "< Shell >"] {
            assert!(screen.contains(want), "{want}\n{screen}");
        }
        text.push_str(&c.dump(crate::term::out::Lines::Ascii, false).lines().take(24).collect::<Vec<_>>().join("\n"));
        text.push('\n');
        crate::testkit::golden("tests/screens/app-restore-waiting.txt", &text);
    }

    /// A dry run's Restore since open question 5: the dry-run title kept,
    /// the archiver's progress under the gauge while it reads the backup,
    /// then its figures on the restore's row.
    #[test]
    fn a_dry_runs_restore_screen_shows_the_archivers_figures() {
        let start = START.replace(r#""commit":true,"dry_run":false"#, r#""commit":false,"dry_run":true"#).replace(r#""log":"/run/bko-holt/log/load.log""#, r#""log":null"#);
        let mut lines: Vec<(String, u64)> = vec![(start, 0)];
        let mut at = 0;
        for st in ["partition", "assemble", "format", "mount"] {
            lines.push((format!(r#"{{"event":"stage","stage":"{st}","commands":1}}"#), at));
            lines.push((format!(r#"{{"event":"cmd","stage":"{st}","n":1,"of":1,"kind":"run","argv":["true"],"would":true}}"#), at));
            lines.push((format!(r#"{{"event":"stage_done","stage":"{st}","secs":0.0,"checked":false}}"#), at));
            at += 100;
        }
        lines.push((r#"{"event":"stage","stage":"restore","commands":2}"#.to_string(), at));
        lines.push((r#"{"event":"cmd","stage":"restore","n":1,"of":2,"kind":"run","argv":["/usr/bin/rustic-bko","restore","latest","/mnt/bko-target"],"why":"","archiver":{"part":1,"parts":1},"would":true,"runs_dry":true}"#.to_string(), at));
        lines.push((r#"{"event":"progress","stage":"restore","n":1,"part":1,"parts":1,"bytes":38200000000,"total_bytes":61200000000,"secs":20,"errors":0}"#.to_string(), at + 20_000));
        let l: Vec<(&str, u64)> = lines.iter().map(|(a, b)| (a.as_str(), *b)).collect();
        let mut r = Restore::new(Vec::new(), &[]);
        r.run = Some(run_of(&l, None, at + 21_000));
        let mut p = progress_of(true, true, "lovelace");
        p.text = screen_text(&r, &["cryptsetup".to_string()], true, "lovelace", true);
        let f = &r.run.as_ref().unwrap().follow;
        assert!(f.not_dry().is_none(), "a dry archiver is no command that ran");
        let mut d = crate::widgets::Dialog::progress(&p);
        d.set_progress(None, f.pct(), f.figures());
        let c = d.canvas();
        let mut text = c.dump(crate::term::out::Lines::Utf8, true);
        let screen: Vec<&str> = text.lines().take(24).collect();
        for want in [
            "  │   [~] Make partitions           would run 1 command                      │",
            "  │   [>] Copy your files back      running for 21 s                         │",
            "  │ Now: reading the backup for what would be copied back.                   │",
        ] {
            assert!(screen.iter().any(|x| x.trim_end() == want.trim_end()), "{want}\n{}", screen.join("\n"));
        }
        assert!(screen.iter().any(|x| x.contains("What restoring lovelace would do")), "the dry-run title kept: {}", screen.join("\n"));
        assert!(screen.iter().any(|x| x.contains("62 %")) && screen.iter().any(|x| x.contains("38.2 GB of 61.2 GB")), "{}", screen.join("\n"));
        text.push_str(&c.dump(crate::term::out::Lines::Ascii, false).lines().take(24).collect::<Vec<_>>().join("\n"));
        text.push('\n');
        crate::testkit::golden("tests/screens/app-restore-dry.txt", &text);
        // The stage done: its figures on its row, as Done reads them.
        lines.push((r#"{"event":"cmd","stage":"restore","n":2,"of":2,"kind":"run","argv":["sh","-c","x"],"would":true}"#.to_string(), at + 21_000));
        lines.push((r#"{"event":"stage_done","stage":"restore","secs":21.0,"checked":false,"would_restore":{"files":184233,"dirs":20114,"bytes":61200000000,"size":"57.0 GiB","ran":1,"not_run":0}}"#.to_string(), at + 21_000));
        let l: Vec<(&str, u64)> = lines.iter().map(|(a, b)| (a.as_str(), *b)).collect();
        r.run = Some(run_of(&l, None, at + 22_000));
        let t = screen_text(&r, &["cryptsetup".to_string()], true, "lovelace", true);
        assert!(t.as_str().contains("  [~] Copy your files back      would restore 184,233 files, 61.2 GB"), "{}", t.as_str());
        let plain = screen_text(&r, &["cryptsetup".to_string()], false, "lovelace", true);
        assert!(plain.as_str().contains("[~] Copy your files back: would restore 184,233 files, 61.2 GB"), "{}", plain.as_str());
    }

    #[test]
    fn only_the_newest_logs_are_kept() {
        let d = std::env::temp_dir().join(format!("bko-rescue-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for i in 0..13 {
            std::fs::write(d.join(format!("202611{:02}T120000Z.log.gz", i + 1)), b"x").unwrap();
        }
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        let p = prune(&d, 10, "20261113T120000Z.log.gz");
        assert_eq!(p, super::super::report::Pruned { removed: 3, clock: None });
        let mut left: Vec<String> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        left.sort();
        assert_eq!(left.len(), 11);
        assert_eq!(left[0], "20261104T120000Z.log.gz");
        assert!(left.contains(&"20261113T120000Z.log.gz".to_string()), "the new log stays");
        assert!(left.contains(&"notes.txt".to_string()), "not a log: left alone");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn a_wrong_clock_removes_no_log() {
        // holt-json.md's open question 26.  A dead clock (2000): the new log
        // sorts first; with 10 later ones there, none go, the new one
        // stays, and the latest stamp comes back.
        let mut v: Vec<String> = (1..=10).map(|d| format!("202611{d:02}T120000Z.log.gz")).collect();
        v.push("20000101T000312Z.log.gz".into());
        let (gone, latest) = logs_to_remove(&v, "20000101T000312Z.log.gz", 10);
        assert!(gone.is_empty(), "{gone:?}");
        assert_eq!(latest.as_deref(), Some("20261110T120000Z"));
        // A log from the future (2099) and 10 real ones: the new real one
        // isn't the latest, so none go, though there are 12.
        let mut v: Vec<String> = (1..=10).map(|d| format!("202611{d:02}T120000Z.log.gz")).collect();
        v.push("20990101T000000Z.log.gz".into());
        v.push("20261123T142630Z.log.gz".into());
        let (gone, latest) = logs_to_remove(&v, "20261123T142630Z.log.gz", 10);
        assert!(gone.is_empty() && latest.as_deref() == Some("20990101T000000Z"), "{gone:?} {latest:?}");
        // Once the far-off one is copied off, the oldest go down to 10.
        v.retain(|x| !x.starts_with("2099"));
        let (gone, latest) = logs_to_remove(&v, "20261123T142630Z.log.gz", 10);
        assert_eq!((gone, latest), (names(&["20261101T120000Z.log.gz"]), None));
        // The same second (a `.log` where there was no gzip, beside a
        // `.log.gz`): not earlier, so none go, and it says so.
        let v = names(&["20000101T000005Z.log", "20000101T000005Z.log.gz"]);
        assert_eq!(logs_to_remove(&v, "20000101T000005Z.log.gz", 1), (Vec::new(), Some("20000101T000005Z".to_string())));
        // Under a right clock, with fewer than 10, nothing goes and nothing
        // is said; files that aren't logs never count.
        let v = names(&["20261101T120000Z.log.gz", "notes.txt", "20991301T000000Z.log.gz.bak", "20261123T142630Z.log"]);
        assert_eq!(logs_to_remove(&v, "20261123T142630Z.log", 10), (Vec::new(), None));
        // Keep 1: only the new one stays; it is never among those that go.
        let v = names(&["20261101T120000Z.log.gz", "20261102T120000Z.log", "20261123T142630Z.log.gz"]);
        assert_eq!(logs_to_remove(&v, "20261123T142630Z.log.gz", 1).0, names(&["20261101T120000Z.log.gz", "20261102T120000Z.log"]));
    }

    #[test]
    fn a_wrong_clock_keeps_the_log_just_written() {
        let d = std::env::temp_dir().join(format!("bko-rescue-prune-clock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for i in 0..10 {
            std::fs::write(d.join(format!("202611{:02}T120000Z.log.gz", i + 1)), b"x").unwrap();
        }
        std::fs::write(d.join("20000101T000312Z.log.gz"), b"the failed restore's log").unwrap();
        let p = prune(&d, 10, "20000101T000312Z.log.gz");
        assert_eq!(p, super::super::report::Pruned { removed: 0, clock: Some(("20000101T000312Z".into(), "20261110T120000Z".into())) });
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 11);
        assert_eq!(std::fs::read(d.join("20000101T000312Z.log.gz")).unwrap(), b"the failed restore's log");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_folder_named_as_a_log_is_no_log() {
        // A folder with a log's name: never counted, never "removed".
        let d = std::env::temp_dir().join(format!("bko-rescue-prune-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("20990101T000000Z.log")).unwrap();
        std::fs::create_dir_all(d.join("20200101T000000Z.log")).unwrap();
        for i in 0..11 {
            std::fs::write(d.join(format!("202611{:02}T120000Z.log.gz", i + 1)), b"x").unwrap();
        }
        let p = prune(&d, 10, "20261111T120000Z.log.gz");
        assert_eq!(p, super::super::report::Pruned { removed: 1, clock: None });
        assert!(!d.join("20261101T120000Z.log.gz").exists() && d.join("20990101T000000Z.log").is_dir() && d.join("20200101T000000Z.log").is_dir());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_followed_steps_end_fits_its_box() {
        // At its longest: every stage, a hostname of 64, a pid of 7 digits;
        // its bko-rescue gone, or open.
        let rows: Vec<Row> = STAGES.iter().map(|n| Row { name: n.to_string(), mark: Mark::Done, took_ms: Some(83 * 60_000), would: 0, would_restore: None }).collect();
        for known in [true, false] {
            for words in [s::step_text(&"h".repeat(64), known), format!("{}\n\n{}", s::step_elsewhere(known), s::go_on_there(4_194_304))] {
                let t = Clean::text(&format!("{}\n{words}", rows_two(&rows, &[], None)), usize::MAX);
                assert!(fits(&t), "{}", t.as_str());
            }
        }
    }

    #[test]
    fn the_end_screen_takes_the_longest_log_words_that_fit() {
        let rows = |n: usize| (1..=n).map(|i| format!("row {i}")).collect::<Vec<_>>().join("\n");
        let words = || vec!["long ".repeat(40).trim_end().to_string(), "short words".to_string(), "least".to_string()];
        // 15 rows and the last: the long words (3 rows) don't fit, the
        // short ones do.
        let build = |head: String| move |log: &str| format!("{head}\n{log}\nRemove the stick.");
        assert!(fit_log(true, words(), build(rows(14))).contains("short words\nRemove"));
        assert!(fit_log(true, words(), build(rows(12))).contains("long long\nRemove"));
        // None fits: the last, as before.
        assert!(fit_log(true, words(), build(rows(20))).contains("least\nRemove"));
        // A line Ui cuts nothing: the first.
        assert!(fit_log(false, words(), build(rows(20))).contains("long long\nRemove"));
        let t = fit_log(true, words(), build(rows(14)));
        assert!(crate::text::wrap(&Clean::text(&t, usize::MAX), usize::from(crate::widgets::TEXT_W)).len() <= usize::from(crate::widgets::MAX_BODY));
    }
}
