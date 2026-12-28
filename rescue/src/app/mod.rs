//! The app: the restore screens on the `Ui` trait (rescue-tui.md, "The
//! app on top", RT11; rescue-screens.md).  RT11 builds the first ones:
//! Machine (from `bko-holt stick --json`), Type a location, the Network
//! notice (wired only), Repository (the password, the hint after two
//! wrong tries, the recovery key through `bko-holt recovery-words
//! --json`), the keyboard offer and the Keyboard screen, Which machine?,
//! Snapshot, the problems' help screens these reach, and the bug report.
//! RT12's first part builds what comes after: Disks (disks.rs), the
//! Passphrases, the Resume offer and Review (review.rs), from bko-holt's
//! plan and status documents (plan.rs), the layout copied off the stick
//! (layout.rs).  Its second part (restore.rs) runs what Review confirmed:
//! the Restore (load detached, its events followed, Cancel and Stop),
//! Done, Failure with each stage's help and Try again, the restore log on
//! the stick, and the dry run's walk through every command.
//!
//! - The app never touches the terminal: it talks to a `Ui`, and to the
//!   system through `Sys` (sys.rs), so the screens' tests run on the
//!   scripted Ui and a fake system.
//! - `App::run` walks the steps until one needs the terminal itself (the
//!   shell, plain mode) or the program ends; `run` (below) is the runner
//!   that gives it a full screen or plain mode and comes back to the same
//!   step after the shell.
//! - Back goes one step up the history, to the last screen shown:
//!   screens skipped (Network) are skipped going back too.
//! - Secrets (the password, the recovery key's password) are only 0600
//!   files in the session's new 0700 directory in RAM, wiped when it ends
//!   (sys.rs's `Session`); the words reach bko-holt on a pipe.
//! - Everything from outside is cleaned before it is shown (`Clean`).

pub mod disks;
pub mod drive;
pub mod holt_args;
pub mod hostkey;
pub mod keyboard;
pub mod layout;
pub mod pending;
pub mod plan;
pub mod repo;
pub mod report;
pub mod restlogin;
pub mod restore;
pub mod review;
pub mod scan;
pub mod stick;
pub mod strings;
pub mod sys;
pub mod time;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::json::{self, Value};
use crate::plain::{Plain, StdLine};
use crate::term::ffi;
use crate::term::profile::{self, Facts, Os, Profile};
use crate::text::{cap, Clean};
use crate::ui::{Answer, Button, Choose, Chosen, Chrome, Input, Message, Password, Progress, Question, Radio, TextView, Tick, Ui, Words};
use crate::widgets::FullScreen;

use holt_args::HoltCmd;
use keyboard::{Keyboard, Xkb};
use repo::{Code, Place, Snap};
use stick::Stick;
use strings as s;
use sys::{Cmd, Output, Session, Sys};
use time::Zone;

/// The api feature every size change here needs (holt-json.md,
/// `bko-holt-api`).
pub const FIT_FEATURE: &str = "fit_per_disk";

/// The api feature `--fit SRC=fill-lv` needs (holt-json.md's open
/// question 37): without it the much bigger screen has no third row.
pub const FIT_FILL_LV_FEATURE: &str = "fit_fill_lv";

/// The api feature that says `stick --json` passes each machine's
/// `layouts_since` on (holt-json.md's open question 32).
pub const SINCE_FEATURE: &str = "layouts_since";

/// The api features for the flags bko-rescue passes that an older bko-holt
/// refuses as unknown arguments (holt-json.md's open question 50), each
/// with the older features whose bko-holt had the flag already, so a
/// bko-holt from before the feature was named still counts: load's
/// `--only-disk` (from 3997e3e5, before `open_stage` and `fit_per_disk`
/// were listed), needed by every plan from Review on, dry runs too.
pub const ONLY_DISK_FEATURES: &[&str] = &["only_disk", "open_stage", FIT_FEATURE];
/// Load's `--wipe-secret` (from e6ad44ee, before `stick_boot_default`):
/// every committing run passes it, so a restore that writes needs it.
pub const WIPE_SECRET_FEATURES: &[&str] = &["wipe_secret", "stick_boot_default"];
/// `--ssh-key`, and an sftp repository at all (b45ce8d2, open question
/// 49): every restore from an sftp server needs it.  No older feature
/// implies it.
pub const SSH_KEY_FEATURES: &[&str] = &["ssh_key"];
/// `--repo-file`: a rest-server whose address holds a login (bko-backup.md,
/// BB12).  No older feature implies it.
pub const REPO_FILE_FEATURES: &[&str] = &["repo_file"];

/// The api document's schema this reads, and the documents it needs.
pub const API_SCHEMA: u64 = 1;
pub const NEEDS: &[(&str, u64)] = &[("stick", 1), ("recovery", 1), ("stick_copy", layout::COPY_SCHEMA), ("plan", plan::PLAN_SCHEMA), ("status", plan::STATUS_SCHEMA)];
/// How long `--version --json`, `stick --json` and `stick --copy` may
/// take.  `stick --json` reads and checks every machine's system.json
/// (each up to 64 MiB, a dump inside); `stick --copy` the chosen one's.
pub const HOLT_MS: u64 = 60_000;
/// A connection to the repository's server, to tell if the network is
/// there, waits this long.
pub const NET_MS: u64 = 3_000;
/// Try again on the Network screen waits for a route this long.
pub const NET_WAIT_S: u64 = 30;
/// The most of bko-holt's documents read: a stick's is small.
pub const DOC_MAX: usize = 4 * 1024 * 1024;

fn o(s: &str) -> Clean {
    Clean::ours(s)
}

/// `--holt`, `--rustic`, `--dry-run`.
#[derive(Clone, Debug)]
pub struct Opts {
    pub holt: Option<String>,
    pub rustic: String,
    pub dry_run: bool,
}

/// Where bko-rescue is running, for the keyboard and the texts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Where {
    pub os: Os,
    /// On a pseudo-terminal: ssh (rescue-tui.md, "Console profiles").
    pub ssh: bool,
    pub serial: bool,
}

impl Where {
    pub fn of(f: &Facts, p: &Profile) -> Where {
        let tty = f.tty.as_deref().unwrap_or("");
        Where { os: f.os, ssh: f.os != Os::Haiku && profile::is_pty(f.os, tty), serial: p.serial }
    }
}

/// Why `App::run` came back.
#[derive(Debug, PartialEq, Eq)]
pub enum Exit {
    /// Open a shell; then run again at the same step.
    Shell,
    /// Go on in plain mode at the same step.
    Plain,
    /// A signal, a hang-up, or the terminal gone.
    Quit,
    Done(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Start,
    Machine,
    Location,
    Network,
    /// A machine's backup drive looked for on this computer's disks
    /// (drive.rs), before the password; asked for when it isn't there.
    Drive,
    Repository,
    /// An sftp server's login: the key file (keys only).
    Login,
    Recovery,
    Which,
    Snapshot,
    Disks,
    /// The n-th key asked for.
    Passphrase(usize),
    Resume,
    Review,
    /// What Review confirmed, run (restore.rs): then Done or Failure.
    Restore,
}

/// What a step leads to.
#[derive(Debug, PartialEq, Eq)]
pub enum Go {
    /// The next step; this one goes on the history.
    To(Step),
    /// In this one's place: it isn't on the history.
    Swap(Step),
    /// A step from the start: the history is emptied.
    Reset(Step),
    Back,
    /// Back to STEP, the steps after it gone from the history (Review's
    /// "Go back and change it" goes to Disks, past Passphrases and
    /// Resume); where it isn't on the history, this step again.
    BackTo(Step),
    /// This step's screen again.
    Stay,
    Shell,
    Plain,
    Quit,
    Exit(i32),
}

impl Go {
    /// What an answer that isn't the dialog's own means.
    fn of<T>(a: Answer<T>) -> Go {
        match a {
            Answer::Back => Go::Back,
            Answer::Shell => Go::Shell,
            Answer::Plain => Go::Plain,
            Answer::Quit => Go::Quit,
            Answer::Ok(_) | Answer::Button(_) => Go::Stay,
        }
    }
}

// Buttons' numbers.
const B_LOCATION: usize = 1;
const B_KEYBOARD: usize = 2;
const B_RECOVERY: usize = 3;
const B_TRY: usize = 4;
const B_BY_HAND: usize = 5;
const B_REPORT: usize = 7;
const B_RAW: usize = 8;
const B_KEPT: usize = 9;
const B_FIX: usize = 20;
const B_GO_ON_ANYWAY: usize = 10;

/// The repository a machine (or a typed address) names.
#[derive(Clone, Debug)]
pub struct Target {
    pub name: Clean,
    pub place: Place,
    pub repository_id: Option<String>,
}

pub struct App {
    pub sys: Box<dyn Sys>,
    pub(crate) session: Session,
    pub(crate) opts: Opts,
    pub(crate) wh: Where,
    pub(crate) holt: Option<PathBuf>,
    pub(crate) rustic: Option<PathBuf>,
    /// bko-holt's version, from its api document.
    pub(crate) version: Option<String>,
    pub(crate) stick: Option<Stick>,
    pub step: Step,
    pub(crate) history: Vec<Step>,
    /// The first screen: Machine, or Type a location by itself.
    pub(crate) first: Step,
    pub(crate) machine: Option<usize>,
    /// The row the no-layout notice was left from (Back or Shell): the
    /// Machine screen's focus once, so the pick isn't lost.
    pub(crate) machine_focus: Option<usize>,
    /// Why Type a location came up by itself.
    pub(crate) location_why: Option<&'static str>,
    pub(crate) typed: String,
    pub(crate) typed_bad: bool,
    /// The backups found on this computer's disks (scan.rs), a store
    /// each: None until looked for, once a session (again after
    /// `release_stores`).
    pub(crate) found: Option<Vec<scan::Store>>,
    /// Why that scan gave no answer, when it failed: not "no backups".
    pub(crate) found_failed: Option<String>,
    /// The file systems that scan couldn't read read-only (its
    /// `skipped`): a machine's drive among them is said (drive.rs).
    pub(crate) found_skipped: Vec<scan::Skipped>,
    /// The FreeBSD stick's partition 4 may be mounted by our scan.
    stick_mounted: bool,
    /// The row of `found` chosen.
    pub(crate) found_pick: Option<usize>,
    /// The store chosen there, while it is the target (kept when the
    /// list is released).
    pub(crate) store: Option<scan::Store>,
    /// Its machine the password opened and Which machine? chose.
    pub(crate) store_machine: Option<usize>,
    /// The store's machines the password opened: each one's index, its
    /// backups and how many of them couldn't be read.
    pub(crate) opened: Vec<(usize, Vec<Snap>, usize)>,
    /// The store's machines whose backups couldn't be read (not a wrong
    /// password): each one's index, bko's name for why (`repo_error`) and
    /// its words, for Which machine? (audit 2026-12-23 F13).
    pub(crate) store_failed: Vec<(usize, &'static str, &'static str)>,
    /// Whether one of the store's machines said the password isn't
    /// theirs, on its last try (open_store): Which machine? says so when
    /// it opened none.
    pub(crate) store_wrong: bool,
    /// The device of the store chosen when the stores were released
    /// (`release_stores`): chosen again in the list looked for anew.
    pub(crate) rescan_pick: Option<String>,
    pub(crate) location: Option<Place>,
    /// The chosen machine's backup drive, found (drive.rs): its
    /// repository is the target.
    pub(crate) drive_at: Option<drive::At>,
    /// The hostname picked on "Which machine?".
    pub(crate) host: Option<String>,
    pub keyboard: Keyboard,
    /// The password file in the session's directory.
    pub(crate) password: Option<PathBuf>,
    /// The ssh key the user gave on Log in, copied 0600 into the
    /// session's directory, and the path they typed (for the field and
    /// the bug report's strip file).
    pub(crate) ssh_key: Option<PathBuf>,
    pub(crate) ssh_key_typed: String,
    /// A rest-server's address as the stick has it, and the session's 0600
    /// file with the same address and its login's password (restlogin.rs).
    pub(crate) rest_login: Option<(String, PathBuf)>,
    /// A run's `keys_done` wiped the session's secrets (holt-json.md's open
    /// question 25, approved 2026-12-10 by the user): the password, the ssh
    /// key and the passphrases are gone, and the runs after it (Try again,
    /// Install without an entry: boot and close) pass none of them, nor
    /// `--repo`.  A password typed again ends it.
    pub(crate) secrets_wiped: bool,
    /// Another session's run.json, which this one's took the place of: put
    /// back when this restore ended (`restore_ended`).
    pub(crate) other_run: Option<Vec<u8>>,
    /// After the wipe, Try again's or Install without an entry's plan
    /// still needs keys (its boot stage runs its key steps again): those
    /// are asked for (`need_keys`, by name), then the run made again.
    pub(crate) key_retry: Option<restore::Retry>,
    pub(crate) need_keys: Vec<String>,
    /// Why Log in didn't take what was typed, for its notice.
    pub(crate) login_notice: Option<&'static str>,
    /// The sftp servers (host, port) whose key was checked this session:
    /// known, accepted on the host-key screen, or not to be had.
    pub(crate) host_checked: Vec<(String, u16)>,
    /// The keys added to known_hosts so far (hostkey.rs's records).
    pub(crate) known_added: usize,
    /// Log in gave a key: the password kept is tried at once.
    pub(crate) retry_open: bool,
    pub(crate) tries: u32,
    pub(crate) recovery_note: Option<String>,
    pub(crate) snaps: Vec<Snap>,
    pub(crate) unread: usize,
    pub snap: Option<String>,
    /// What the last program said, for Raw output.
    pub(crate) raw: Vec<Clean>,
    /// The layout file load reads (layout.rs).
    pub(crate) layout: Option<PathBuf>,
    /// The LUKS2 headers that layout kept (its copy document's count):
    /// fetched from the backup before the first plan (layout.rs).
    pub(crate) layout_headers: u64,
    /// The snapshot the layout was found for, and whether it is that
    /// snapshot's own (its system.json in the backup) or the stick's copy,
    /// which is some backup's, not always that one's (layout.rs).
    pub(crate) layout_for: Option<String>,
    pub(crate) layout_own: bool,
    /// The stick's copy is used because the snapshot was asked for its own
    /// and holds none (`no_system_json`), not because it wasn't asked.
    pub(crate) layout_none_in_backup: bool,
    /// What Disks says of where the layout came from: the backup's own,
    /// unlike the stick's copy; or the stick's copy, and how old it is
    /// (stick-config.md's "Which copy wins", step 3).
    pub(crate) layout_note: Option<String>,
    /// Their directory in the session's, and the snapshot they are from.
    pub(crate) headers: Option<(PathBuf, Option<String>)>,
    /// The last plan bko-holt made.
    pub(crate) plan: Option<plan::Plan>,
    /// Each old disk put on a disk here: (old disk, node, what `--map`
    /// names it by).
    pub(crate) map: Vec<(String, String, String)>,
    /// The shrinks and grows agreed: (old disk, its `--fit`, chosen on a
    /// screen where nothing was chosen for the user: "you decide", or
    /// grow to fill).
    pub(crate) fit: Vec<(String, holt_args::Fit, bool)>,
    /// The passphrases typed: (group, its names, the 0600 file).
    pub(crate) keys: Vec<(String, Vec<String>, PathBuf)>,
    /// Advanced's filesystems: (mount point, type).
    pub(crate) reformat: Vec<(String, String)>,
    /// What the user agreed may come back empty or be erased, as
    /// `--accept-empty` names it: an LV (`VG/LV`), a device, or, as long as
    /// the disks chosen stay the same, a target (`/dev/sdb`).
    pub(crate) accept_empty: Vec<String>,
    /// Those of them that hold an old ZFS pool (`zfs_stale_pool`): Review
    /// says each is erased, not that it comes back empty.
    pub(crate) accept_empty_pools: Vec<String>,
    /// And those of which the backup may have a part, or others' files for
    /// their place (`only_copy`, plan.rs `Lack::empties`): not empty then.
    pub(crate) accept_empty_part: Vec<String>,
    /// And the seed devices (`only_copy`'s `seed_of`) whose files the backup
    /// has, by the btrfs built on them, each with whether those are several.
    pub(crate) accept_empty_seeds: Vec<(String, bool)>,
    /// Those of them that are a boot area (`boot_area_missing`), each with
    /// what is left to do about it: Review and Done say so.
    pub(crate) accept_empty_boot: Vec<(String, Option<String>)>,
    /// The LUKS2 volumes (`luks_unread`) the user agreed may be made with
    /// cryptsetup's defaults.
    pub(crate) accept_luks_defaults: Vec<String>,
    /// The old disks that hold none of the backup the user agreed to leave
    /// out (`--leave-out-disk`, plan.rs `NOT_IN_BACKUP`).
    pub(crate) leave_out: Vec<String>,
    /// What the backup has images of on the disks asked about, which no plan
    /// names once they are left out.
    pub(crate) leave_out_images: Vec<plan::Image>,
    /// The old disks Disks has asked about (yes or no): asked once there;
    /// Review's problem and the disk's own row ask again.
    pub(crate) leave_out_asked: Vec<String>,
    /// What `status --json` found on the disks mapped.
    pub(crate) status: Option<plan::Status>,
    /// Resume's answer: Some(true) Go on, Some(false) Start again.
    pub(crate) resume: Option<bool>,
    /// What the passphrases on file were last asked for: `resume` as it
    /// was then (None: before Resume).  Start again's are new (typed
    /// twice), Go on's the first time's (once), so a change of answer asks
    /// them again.
    pub(crate) pass_round: Option<bool>,
    /// Review's fields, as typed, each with the disk it confirmed
    /// (review.rs, `DiskId`): kept only for that same disk, and gone
    /// after Shell and the bystander's help (audit 2026-12-23 F11).
    pub(crate) serials: Vec<review::Typed>,
    /// The runs Review confirmed, in order (holt_args.rs, `Load::run_of`):
    /// one, or Start again's (J14) `--only close` when anything is open,
    /// `--only partition`, `--through close`.  Empty: none yet.
    pub(crate) reviewed: Vec<holt_args::Load>,
    /// The disks whose confirmation was typed on Review, as its plan
    /// named them, and whether that Review erased them (not Go on's):
    /// Try again and Install without an entry write only these.
    pub(crate) confirmed: Vec<plan::Disk>,
    pub(crate) confirmed_erase: bool,
    /// Whether the erase that Review confirmed has begun.
    pub(crate) wipe: restore::Wipe,
    /// The disks as that erase was confirmed for, which Try again looks for
    /// before it erases them without asking.
    pub(crate) seen: Option<restore::Seen>,
    /// Something else may have written them since: Shell was opened, or
    /// another bko-holt load held the lock.
    pub(crate) outside: bool,
    /// bko-holt's log (`restore::LOAD_LOG`, `Sys::file_mark`) as Review was
    /// confirmed, then as each run of ours ended.
    pub(crate) log_mark: Option<(u64, u64, u64)>,
    /// Why the Disks overview didn't go on, for its notice.
    pub(crate) disks_notice: Option<String>,
    /// The keys (plan kind and group, as bko-holt groups them) the keyboard
    /// at start-up was offered for: once each (holt-json.md's open question
    /// 34).
    pub(crate) boot_offered: Vec<(String, String)>,
    /// bko-holt's RUN_DIR, from its api document: where its lock is.
    pub(crate) run_dir: Option<PathBuf>,
    /// Its api document lists `snapshot_layout`: a snapshot's own layout
    /// is asked for first (holt-json.md's open question 15).
    pub(crate) snapshot_layouts: bool,
    /// Its api document lists `fit_per_disk` (RT10n): it takes `--fit
    /// SRC=PCT|fill`, which every size change here passes.  Without it
    /// the size screens say "not on this stick" instead of failing.
    pub(crate) fit_per_disk: bool,
    /// Its api document lists `fit_fill_lv` (open question 37): it takes
    /// `--fit SRC=fill-lv`, the much bigger screen's third row.
    pub(crate) fit_fill_lv: bool,
    /// The (old disk, chosen disk) pairs whose third row the second plan
    /// refused (`much_bigger`): their list row names the partition again,
    /// as with no third row (rescue-screens.md).  Forgotten with the
    /// disks.
    pub(crate) lv_refused: Vec<(String, String)>,
    /// Its api document lists `layouts_since` (open question 32): its
    /// `stick --json` passes each machine's `layouts_since` on.  Without
    /// it, a machine's row has none whatever its system.json says, so the
    /// stick's copy for a backup that holds no layout says it can't tell
    /// whether the backup's check failed.
    pub(crate) holt_since: bool,
    /// Its api document lists `ssh_key` (holt-json.md's open questions 49
    /// and 50): it takes `--ssh-key` and an sftp repository.  Without it
    /// Repository stops at an sftp address, before anything is typed.
    pub(crate) holt_ssh_key: bool,
    /// Its api document lists `repo_file`: it takes `--repo-file`.  Without
    /// it Repository stops at a rest-server's address with a login.
    pub(crate) holt_repo_file: bool,
    /// The Restore: its runs, the one running, how they ended.
    pub(crate) restore: Option<restore::Restore>,
    /// What bko-holt warned of in the restore's runs, for its last screen.
    pub(crate) warned: restore::Warned,
    /// Files a bug report attaches (a failed run's events).
    pub(crate) attach: Vec<PathBuf>,
    /// The stick looked for while files wait for it (pending.rs).
    pub(crate) watch: pending::Watch,
}

impl App {
    pub fn new(sys: Box<dyn Sys>, session: Session, opts: Opts, wh: Where) -> App {
        let holt = sys.which(opts.holt.as_deref().unwrap_or("bko-holt"));
        let rustic = sys.which(&opts.rustic);
        let can = wh.os == Os::Linux
            && !wh.ssh
            && !wh.serial
            && sys.which(keyboard::CKBCOMP).is_some()
            && sys.which(keyboard::LOADKEYS).is_some();
        App {
            sys,
            session,
            opts,
            wh,
            holt,
            rustic,
            version: None,
            stick: None,
            step: Step::Start,
            history: Vec::new(),
            first: Step::Machine,
            machine: None,
            machine_focus: None,
            location_why: None,
            typed: String::new(),
            typed_bad: false,
            found: None,
            found_failed: None,
            found_skipped: Vec::new(),
            stick_mounted: false,
            found_pick: None,
            store: None,
            store_machine: None,
            opened: Vec::new(),
            store_failed: Vec::new(),
            store_wrong: false,
            rescan_pick: None,
            location: None,
            drive_at: None,
            host: None,
            keyboard: Keyboard::new(can),
            password: None,
            ssh_key: None,
            ssh_key_typed: String::new(),
            rest_login: None,
            secrets_wiped: false,
            other_run: None,
            key_retry: None,
            need_keys: Vec::new(),
            login_notice: None,
            host_checked: Vec::new(),
            known_added: 0,
            retry_open: false,
            tries: 0,
            recovery_note: None,
            snaps: Vec::new(),
            unread: 0,
            snap: None,
            raw: Vec::new(),
            layout: None,
            layout_headers: 0,
            layout_for: None,
            layout_own: false,
            layout_none_in_backup: false,
            layout_note: None,
            headers: None,
            plan: None,
            map: Vec::new(),
            fit: Vec::new(),
            keys: Vec::new(),
            reformat: Vec::new(),
            accept_empty: Vec::new(),
            accept_empty_pools: Vec::new(),
            accept_empty_part: Vec::new(),
            accept_empty_seeds: Vec::new(),
            accept_empty_boot: Vec::new(),
            accept_luks_defaults: Vec::new(),
            leave_out: Vec::new(),
            leave_out_images: Vec::new(),
            leave_out_asked: Vec::new(),
            status: None,
            resume: None,
            pass_round: None,
            serials: Vec::new(),
            reviewed: Vec::new(),
            confirmed: Vec::new(),
            confirmed_erase: false,
            wipe: restore::Wipe::Past,
            seen: None,
            outside: false,
            log_mark: None,
            disks_notice: None,
            boot_offered: Vec::new(),
            run_dir: None,
            snapshot_layouts: false,
            fit_per_disk: false,
            fit_fill_lv: false,
            lv_refused: Vec::new(),
            holt_since: false,
            holt_ssh_key: false,
            holt_repo_file: false,
            restore: None,
            warned: restore::Warned::default(),
            attach: Vec::new(),
            watch: pending::Watch::default(),
        }
    }

    /// The steps from where it is, until one needs the terminal itself or
    /// the program ends.  A dry run says so on every screen (`Banner`).
    pub fn run(&mut self, ui: &mut dyn Ui) -> Exit {
        if self.opts.dry_run {
            let mut b = Banner { ui, text: o(s::DRY_RUN_BANNER) };
            return self.steps(&mut b);
        }
        self.steps(ui)
    }

    fn steps(&mut self, ui: &mut dyn Ui) -> Exit {
        loop {
            // Files waiting for the stick, and the stick back (pending.rs):
            // looked for before each screen but the first.
            let back = if self.step == Step::Start { None } else { self.stick_back(ui) };
            let g = if let Some(g) = back {
                g
            } else {
                match self.step {
                    Step::Start => self.start(ui),
                    Step::Machine => self.machine_screen(ui),
                    Step::Location => self.location_screen(ui),
                    Step::Network => self.network(ui),
                    Step::Drive => self.drive_screen(ui),
                    Step::Repository => self.repository(ui),
                    Step::Login => self.login(ui),
                    Step::Recovery => self.recovery(ui),
                    Step::Which => self.which(ui),
                    Step::Snapshot => self.snapshot(ui),
                    Step::Disks => self.disks(ui),
                    Step::Passphrase(n) => self.passphrase(ui, n),
                    Step::Resume => self.resume_screen(ui),
                    Step::Review => self.review_screen(ui),
                    Step::Restore => self.restore_screen(ui),
                }
            };
            match g {
                Go::To(s) => {
                    self.history.push(self.step);
                    self.step = s;
                }
                Go::Swap(s) => self.step = s,
                Go::Reset(s) => {
                    self.history.clear();
                    self.step = s;
                }
                Go::Back => {
                    if let Some(s) = self.history.pop() {
                        self.step = s;
                    }
                }
                Go::BackTo(s) => {
                    if let Some(i) = self.history.iter().rposition(|h| *h == s) {
                        self.history.truncate(i);
                        self.step = s;
                    }
                }
                Go::Stay => {}
                Go::Shell => {
                    self.release_for_shell();
                    // What Shell does to the disks can't be seen from
                    // here: Review asks for every confirmation again.
                    self.serials.clear();
                    self.outside = true;
                    return Exit::Shell;
                }
                Go::Plain => return Exit::Plain,
                Go::Quit => return Exit::Quit,
                Go::Exit(c) => return Exit::Done(c),
            }
        }
    }

    // ---- Running programs ----

    /// Whether this bko-holt takes what api feature F names (`holt_args::
    /// needs`' names).  `only_disk` and `wipe_secret` once its api
    /// document was read: `api` refused one without them (without
    /// `wipe_secret` in a dry run only, which never passes it).
    pub(crate) fn holt_has(&self, f: &str) -> bool {
        match f {
            FIT_FEATURE => self.fit_per_disk,
            FIT_FILL_LV_FEATURE => self.fit_fill_lv,
            "ssh_key" => self.holt_ssh_key,
            "repo_file" => self.holt_repo_file,
            "only_disk" | "wipe_secret" => self.version.is_some(),
            _ => false,
        }
    }

    /// The first api feature C's command line needs (`holt_args::needs`)
    /// that this bko-holt doesn't list: a flag it would refuse as unknown
    /// (holt-json.md's open question 50).  Start and Repository stop
    /// before any screen could ask for one; each caller that can pass one
    /// asks this first all the same and, if it ever answers, shows
    /// `Problem::holt_lacks` (or fails the run in its words), never runs it.
    pub(crate) fn holt_lack(&self, c: &HoltCmd) -> Option<&'static str> {
        holt_args::needs(c, self.opts.dry_run).into_iter().find(|f| !self.holt_has(f))
    }

    pub(crate) fn holt_cmd(&self, c: &HoltCmd) -> Option<Cmd> {
        let h = self.holt.as_ref()?;
        // Never a flag this bko-holt would refuse as unknown: a caller
        // that can pass one asked `holt_lack` already (the app tests fail
        // on one that didn't).
        if let Some(f) = self.holt_lack(c) {
            if cfg!(test) {
                panic!("a bko-holt command needing {f}, which this bko-holt doesn't list, built without asking holt_lack");
            }
            return None;
        }
        let mut cmd = Cmd::new(h, holt_args::argv(c, self.opts.dry_run));
        cmd.env = holt_args::env(self.opts.dry_run);
        cmd.stdout_max = DOC_MAX;
        cmd.timeout_ms = HOLT_MS;
        Some(cmd)
    }

    /// Run `cmd` with a gauge under `text`; its output, or what left the
    /// gauge (a signal, `p` on the too-small notice).
    pub(crate) fn run_job(&mut self, ui: &mut dyn Ui, screen: &str, title: &str, text: Clean, cmd: Cmd) -> Result<Output, Go> {
        let mut job = self.sys.start(cmd);
        let mut out: Option<Output> = None;
        let p = Progress::new(Chrome::ours(screen, title), text);
        let a = ui.progress(&p, &mut || match job.poll() {
            Some(x) => {
                out = Some(x);
                Tick::Done
            }
            None => Tick::At { text: None, pct: None, line: Clean::default(), next_ms: 100 },
        });
        match (a, out) {
            (Answer::Ok(()), Some(x)) => {
                self.raw = raw_lines(&x);
                Ok(x)
            }
            (Answer::Ok(()), None) => {
                job.kill();
                Err(Go::Stay)
            }
            (a, _) => {
                job.kill();
                Err(Go::of(a))
            }
        }
    }

    // ---- Start: bko-holt's version, then the stick ----

    fn start(&mut self, ui: &mut dyn Ui) -> Go {
        let name = self.opts.holt.clone().unwrap_or_else(|| "bko-holt".to_string());
        // Looked for again on each try: the shell may have fixed PATH or
        // mounted what was missing.
        self.holt = self.sys.which(&name);
        self.rustic = self.sys.which(&self.opts.rustic);
        let Some(cmd) = self.holt_cmd(&HoltCmd::Version) else {
            return self.holt_problem(ui, s::holt_missing(&name));
        };
        let out = match self.run_job(ui, s::SCR_START, s::CHECK_HOLT_TITLE, o(s::CHECKING_HOLT), cmd) {
            Ok(x) => x,
            Err(g) => return g,
        };
        match api(&out, self.opts.dry_run) {
            Ok(a) => {
                self.version = Some(a.version);
                self.run_dir = a.run_dir;
                self.snapshot_layouts = a.snapshot_layouts;
                self.fit_per_disk = a.fit_per_disk;
                self.fit_fill_lv = a.fit_fill_lv;
                self.holt_since = a.holt_since;
                self.holt_ssh_key = a.ssh_key;
                self.holt_repo_file = a.repo_file;
            }
            Err(why) => return self.holt_problem(ui, why),
        }
        // A restore an earlier bko-rescue started, still running: follow
        // it; one that ended: its files wiped.
        if let Some(g) = self.earlier_run(ui) {
            return g;
        }
        let cmd = self.holt_cmd(&HoltCmd::Stick).expect("bko-holt was found");
        let out = match self.run_job(ui, s::SCR_START, s::START_TITLE, o(s::STARTING), cmd) {
            Ok(x) => x,
            Err(g) => return g,
        };
        let st = match document(&out, "bko-holt-stick").and_then(|v| stick::read(&v, self.version.as_deref())) {
            Ok(st) => st,
            Err(why) => return self.holt_problem(ui, s::holt_says(&why)),
        };
        let why = match st.state.as_str() {
            "ok" if st.machines.is_empty() => Some(s::LOCATION_EMPTY),
            "ok" => None,
            "missing" => Some(s::LOCATION_MISSING),
            "unreadable" => Some(s::LOCATION_UNREADABLE),
            "two_sticks" => {
                // Linux's guard has more than one reason (ro-boot.md, "Two
                // sticks"): bko-holt's words say which.
                let text = match st.why.as_deref().filter(|w| self.wh.os == Os::Linux && !w.is_empty()) {
                    Some(w) => Clean::text(&s::two_sticks_linux(w), cap::PROBLEM),
                    None => o(s::TWO_STICKS),
                };
                let mut m = Message::new(Chrome::ours(s::SCR_MACHINE, s::TWO_STICKS_TITLE).first(), text);
                m.buttons = vec![Button::other(s::BTN_RETRY, None, B_TRY), Button::shell()];
                return match ui.message(&m) {
                    Answer::Button(_) | Answer::Ok(()) => Go::Stay,
                    a => Go::of(a),
                };
            }
            // `damaged`, and any state this doesn't know.
            _ => Some(s::LOCATION_DAMAGED),
        };
        let mut st = st;
        // What partition N is now, for the check before a write there
        // (report.rs's stale_dev; rescue-ram.md, L4).
        if self.wh.os == Os::Linux && !st.from_ram_copy {
            st.fat_id = st.dev.as_deref().filter(|d| report::plain_dev(d)).and_then(|d| self.sys.fat_id(Path::new(d)));
        }
        self.stick = Some(st);
        match why {
            None => {
                self.first = Step::Machine;
                Go::Swap(Step::Machine)
            }
            Some(w) => {
                self.first = Step::Location;
                self.location_why = Some(w);
                Go::Swap(Step::Location)
            }
        }
    }

    /// bko-holt missing, too old, or saying something that can't be
    /// used: Try again, Type a location (the repository needs only
    /// rustic-bko), Shell.
    fn holt_problem(&mut self, ui: &mut dyn Ui, why: String) -> Go {
        let mut m = Message::new(Chrome::ours(s::SCR_START, s::HOLT_TITLE).first(), Clean::text(&why, cap::PROBLEM));
        m.buttons = vec![Button::other(s::BTN_TRY_AGAIN, None, B_TRY), Button::other(s::BTN_TYPE_LOCATION, None, B_LOCATION), Button::shell()];
        if !self.raw.is_empty() {
            m.buttons.push(Button::other(s::BTN_RAW, Some('o'), B_RAW));
        }
        loop {
            match ui.message(&m) {
                Answer::Button(B_LOCATION) => {
                    self.first = Step::Location;
                    self.location_why = Some(s::LOCATION_NO_HOLT);
                    return Go::Swap(Step::Location);
                }
                Answer::Button(B_RAW) => {
                    if let Some(g) = self.raw_view(ui) {
                        return g;
                    }
                }
                Answer::Button(_) | Answer::Ok(()) => return Go::Stay,
                a => return Go::of(a),
            }
        }
    }

    // ---- 1. Machine ----

    pub(crate) fn machines(&self) -> &[stick::Machine] {
        self.stick.as_ref().map(|s| s.machines.as_slice()).unwrap_or(&[])
    }

    fn machine_screen(&mut self, ui: &mut dyn Ui) -> Go {
        let ms = self.machines().to_vec();
        let pad = |c: &Clean, w: usize| c.join(&" ".repeat(w.saturating_sub(c.width()) + 3), &Clean::default());
        let names: Vec<Clean> = ms.iter().map(stick::Machine::name).collect();
        let oses: Vec<Clean> = ms.iter().map(|m| Clean::line(m.os.as_deref().unwrap_or(""), 24)).collect();
        let nw = names.iter().map(Clean::width).max().unwrap_or(0);
        let ow = oses.iter().map(Clean::width).max().unwrap_or(0);
        let mut items = Vec::new();
        let mut blocked = Vec::new();
        for (i, m) in ms.iter().enumerate() {
            let (n, os) = (pad(&names[i], nw), pad(&oses[i], ow));
            if !m.ok() {
                let why = state_words(m);
                items.push(o(&s::machine_bad(names[i].as_str(), why)));
                blocked.push((i, o(&s::machine_blocked(names[i].as_str(), why))));
            } else if m.this_computer {
                items.push(o(&s::machine_row_here(n.as_str(), os.as_str())));
            } else {
                items.push(o(&s::machine_row(n.as_str(), os.as_str(), &self.machine_when(m))));
            }
        }
        // The FreeBSD stick's own backups are rows here too: behind Type a
        // location nobody would look for them.
        let mut stores = Vec::new();
        if self.looks_on_stick() {
            if let Some(g) = self.scan(ui) {
                return g;
            }
            stores = self.found.clone().unwrap_or_default();
        }
        for st in &stores {
            let names: Vec<String> = st.machines.iter().map(|m| m.name().as_str().to_string()).collect();
            items.push(Clean::line(&s::machine_row_stick(&names), cap::LINE));
        }
        let here = ms.iter().position(|m| m.this_computer && m.ok());
        let on_stick = self.found_pick.filter(|&i| self.store.is_some() && i < stores.len()).map(|i| ms.len() + i);
        let chosen = self.machine_focus.take().or(self.machine).or(on_stick).or(here);
        let mut text = match here {
            Some(h) => o(&s::machine_here(names[h].as_str(), &self.machine_when(&ms[h]))),
            None => o(s::MACHINE_NONE_HERE),
        };
        let unsure = self.unsure_of_stick(&stores);
        if let Some(u) = &unsure {
            text = text.join("\n\n", &Clean::text(u, cap::PROBLEM));
        }
        let mut r = Radio::new(Chrome::ours(s::SCR_MACHINE, s::MACHINE_TITLE).first(), text, items, chosen);
        r.none = o(s::MACHINE_PICK_FIRST);
        r.blocked = blocked;
        let mut after = o(s::MACHINE_AFTER);
        if self.keyboard.can_change {
            after = after.join("\n\n", &o(&s::keyboard_set(&self.keyboard.set.name(), "")).join(s::K_CHANGES, &Clean::default()));
        }
        r.after = after;
        r.buttons = vec![Button::ok(), Button::other(s::BTN_TYPE_LOCATION, None, B_LOCATION)];
        if unsure.is_some() {
            r.buttons.push(Button::other(s::BTN_LOOK_AGAIN, None, B_TRY));
        }
        if self.keyboard.can_change {
            r.buttons.push(Button::other(s::BTN_KEYBOARD, Some('k'), B_KEYBOARD));
        }
        r.buttons.push(Button::shell());
        match ui.radio(&r) {
            Answer::Ok(i) if ms.get(i).is_some_and(stick::Machine::ok) => {
                if let Some(g) = self.no_layout_notice(ui, &ms[i]) {
                    self.machine_focus = Some(i);
                    return g;
                }
                if self.machine != Some(i) {
                    self.forget_repository();
                }
                self.machine = Some(i);
                self.location = None;
                self.host = None;
                self.found_pick = None;
                self.forget_store();
                self.on_to_repository()
            }
            Answer::Ok(i) if i >= ms.len() => self.pick_store(i - ms.len()),
            Answer::Ok(_) => Go::Stay,
            Answer::Button(B_LOCATION) => {
                self.location_why = None;
                Go::To(Step::Location)
            }
            Answer::Button(B_TRY) => {
                // What a scan cut short left mounted goes first.
                self.release_stores();
                Go::Stay
            }
            Answer::Button(B_KEYBOARD) => self.keyboard_screen(ui),
            // No Back: this is the first screen.
            Answer::Back | Answer::Button(_) => Go::Stay,
            a => Go::of(a),
        }
    }

    /// A machine whose system.json on the stick carries no layout: said
    /// before the password, with why and the advice for that reason alone
    /// (holt-json.md's open question 18).  None: on to the password (OK, or
    /// nothing to say); else where to go (Back stays on Machine, its focus
    /// on M).
    fn no_layout_notice(&mut self, ui: &mut dyn Ui, m: &stick::Machine) -> Option<Go> {
        let (why, advice) = m.no_layout()?;
        let text = s::no_layout_notice(m.name().as_str(), &why, self.snapshot_layouts, advice, m.layout_too_big());
        let mut d = Message::new(Chrome::ours(s::SCR_MACHINE, s::NO_LAYOUT_NOTICE_TITLE), Clean::text(&text, cap::PROBLEM));
        d.buttons = vec![Button::other(s::BTN_GO_ON, None, B_GO_ON_ANYWAY), Button::shell(), Button::back()];
        match ui.message(&d) {
            Answer::Ok(()) | Answer::Button(B_GO_ON_ANYWAY) => None,
            Answer::Back => Some(Go::Stay),
            a => Some(Go::of(a)),
        }
    }

    /// When the machine was last backed up, in its own zone (UTC until
    /// its backup records one: RT10l).
    pub(crate) fn machine_when(&self, m: &stick::Machine) -> String {
        let Some((t, _)) = m.written.as_deref().and_then(time::parse_rfc3339) else { return "unknown".to_string() };
        match self.zone_of(m) {
            Zone::Offset => Zone::Utc.show(t, 0),
            z => z.show(t, 0),
        }
    }

    pub(crate) fn zone_of(&self, m: &stick::Machine) -> Zone {
        let sys = &self.sys;
        Zone::of(m.time.as_ref(), &|p: &str| sys.read(Path::new(p), time::TZIF_MAX))
    }

    /// A new machine or address: the password and backups go.
    fn forget_repository(&mut self) {
        if let Some(p) = self.password.take() {
            sys::wipe_file(&p);
        }
        if let Some((_, f)) = self.rest_login.take() {
            sys::wipe_file(&f);
        }
        self.tries = 0;
        self.snaps.clear();
        self.snap = None;
        self.recovery_note = None;
        self.drive_at = None;
        self.forget_disks();
    }

    /// Another snapshot or machine: the disks' choices and the keys go.
    pub(crate) fn forget_disks(&mut self) {
        for (_, _, p) in self.keys.drain(..) {
            sys::wipe_file(&p);
        }
        // Another snapshot's headers and layout may differ: found again.
        self.forget_headers();
        self.forget_layout();
        self.plan = None;
        self.map.clear();
        self.fit.clear();
        self.lv_refused.clear();
        self.reformat.clear();
        self.accept_empty.clear();
        self.accept_empty_pools.clear();
        self.accept_empty_part.clear();
        self.accept_empty_seeds.clear();
        self.accept_empty_boot.clear();
        self.accept_luks_defaults.clear();
        self.leave_out.clear();
        self.leave_out_images.clear();
        self.leave_out_asked.clear();
        self.status = None;
        self.resume = None;
        self.pass_round = None;
        self.serials.clear();
        self.reviewed.clear();
        self.confirmed.clear();
        self.disks_notice = None;
        // Another machine's start-up prompt, or the same one's again.
        self.boot_offered.clear();
    }

    /// The machine chosen, if one is.
    pub(crate) fn chosen(&self) -> Option<&stick::Machine> {
        self.machine.and_then(|i| self.machines().get(i))
    }

    /// The repository to open: the machine's, the typed address's, or
    /// that of the store's machine the password opened.  A store whose
    /// machine isn't known yet is its folder (only named, never opened).
    pub(crate) fn target(&self) -> Option<Target> {
        if let Some(p) = &self.location {
            let name = self.host.as_deref().map_or_else(|| Clean::ours("this machine"), |h| Clean::line(h, cap::HOSTNAME));
            return Some(Target { name, place: p.clone(), repository_id: None });
        }
        if let Some(st) = &self.store {
            return Some(Target { name: Clean::line(&st.disk, cap::LINE), place: repo::place(&st.top)?, repository_id: None });
        }
        let m = self.chosen()?;
        // A drive by its file system: the repository found on it (none
        // until it is: Step::Drive).
        if m.drive.is_some() {
            let at = self.drive_at.as_ref()?;
            return Some(Target { name: m.name(), place: at.place.clone(), repository_id: m.repository_id.clone() });
        }
        let place = repo::place(m.repo_url.as_deref()?)?;
        Some(Target { name: m.name(), place, repository_id: m.repository_id.clone() })
    }

    /// Where the chosen machine's drive was found, while its repository
    /// is the target.
    pub(crate) fn drive_target(&self) -> Option<&drive::At> {
        if self.location.is_some() || self.store.is_some() {
            return None;
        }
        self.chosen().filter(|m| m.drive.is_some())?;
        self.drive_at.as_ref()
    }

    /// The store's machine chosen, if one is.
    pub(crate) fn store_found(&self) -> Option<&scan::Found> {
        self.store.as_ref()?.machines.get(self.store_machine?)
    }

    /// The chosen snapshot as load takes it: its ID, or `ID:PATH` for a
    /// snapshot of another path than `/` (an old stick's, of
    /// `/mnt/bko-src`, its folder moved to the one layout or not;
    /// bko-stick-restore's SNAPARG).  A snapshot with no one path can't be
    /// chosen (the Snapshot screen blocks it).
    pub(crate) fn snap_arg(&self) -> Option<String> {
        let id = self.snap.clone()?;
        match self.snap_elsewhere() {
            Some(p) => Some(format!("{id}:{p}")),
            None => Some(id),
        }
    }

    /// The key bko-holt logs in to URL's server with (`--ssh-key`): the
    /// session's copy of the one given on Log in, for an sftp address
    /// only (holt-json.md's open question 49).
    pub(crate) fn ssh_key_for(&self, url: &str) -> Option<PathBuf> {
        repo::sftp(url)?;
        self.ssh_key.clone()
    }

    /// The file bko-holt (`--repo-file`) and rustic-bko read URL from: the
    /// session's, once URL's login was typed; None for any other address.
    pub(crate) fn repo_file_for(&self, url: &str) -> Option<PathBuf> {
        self.rest_login.as_ref().filter(|(u, _)| u == url).map(|(_, f)| f.clone())
    }

    /// The chosen snapshot's one path when it isn't `/`: an old stick's
    /// (`/mnt/bko-src`), whose tree holds the system under that path and
    /// carries no layout or LUKS2 headers of its own.
    pub(crate) fn snap_elsewhere(&self) -> Option<String> {
        let id = self.snap.as_ref()?;
        self.snaps.iter().find(|x| &x.id == id)?.path.clone().filter(|p| p != "/")
    }

    /// Whether the chosen snapshot is read as an old stick's: one in an
    /// old stick's folder, or one not of `/` in a folder bko-stick-backup
    /// moved to the one layout.  Its layout is the one its folder saved
    /// (`layouts/`, `layout.json`), never its own system.json.
    pub(crate) fn snap_from_old_folder(&self) -> bool {
        self.store_found().is_some_and(|f| f.old || self.snap_elsewhere().is_some())
    }

    /// No store is the target any more.
    fn forget_store(&mut self) {
        self.store = None;
        self.store_machine = None;
        self.opened.clear();
        self.store_failed.clear();
        self.store_wrong = false;
    }

    /// To Repository, or to Network first when the server can't be
    /// reached (the images try wired DHCP before any screen).
    fn on_to_repository(&mut self) -> Go {
        // A machine's drive: looked for first.
        if self.location.is_none() && self.store.is_none() && self.drive_at.is_none() && self.chosen().is_some_and(|m| m.drive.is_some()) {
            return Go::To(Step::Drive);
        }
        let Some(t) = self.target() else { return Go::Stay };
        if let Some(h) = &t.place.host {
            if !self.sys.reachable(h, t.place.port, NET_MS) {
                return Go::To(Step::Network);
            }
        }
        Go::To(Step::Repository)
    }

    // ---- Type a location ----

    /// What looks for backups here: the stick's bko-store, or the FreeBSD
    /// stick's bko-holt.  None: nothing does, and typing is all there is.
    fn looker(&self) -> Option<scan::Looker> {
        if let Some(p) = self.sys.which(scan::PROGRAM) {
            return Some(scan::Looker::Store(p));
        }
        self.holt.clone().filter(|_| self.wh.os == Os::FreeBsd).map(scan::Looker::Holt)
    }

    fn looks_on_stick(&self) -> bool {
        self.looker().is_some_and(|l| l.stick_only())
    }

    /// The backups on this computer's disks, looked for once (scan.rs):
    /// none when the helper isn't on this stick, and none when its answer
    /// can't be read, but then `found_failed` says why.
    fn scan(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        if self.found.is_some() {
            return None;
        }
        let Some(by) = self.looker() else {
            self.found = Some(Vec::new());
            return None;
        };
        let raw = std::mem::take(&mut self.raw);
        // (From now on: a scan that is stopped can leave its mount too.)
        self.stick_mounted = by.stick_only();
        let text = if by.stick_only() { s::SCANNING_STICK } else { s::SCANNING };
        let r = self.run_job(ui, s::SCR_MACHINE, s::SCAN_TITLE, o(text), scan::cmd(&by));
        self.raw = raw;
        let out = match r {
            Ok(x) => x,
            Err(g) => return Some(g),
        };
        let answer = document(&out, scan::FORMAT).and_then(|v| Ok((scan::read(&v)?, scan::skipped(&v))));
        self.found_failed = answer.as_ref().err().map(|e| {
            // It ended with an error: its own words, the last line (a
            // Python error's says what it was).
            let said = if out.code.is_some_and(|c| c != 0) { out.stderr_text() } else { String::new() };
            said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(e).to_string()
        });
        let (found, skipped) = answer.unwrap_or_default();
        self.found_skipped = skipped;
        if let Some(r) = self.rescan_pick.take() {
            self.found_pick = found.iter().position(|f| f.device == r);
        }
        self.found = Some(found);
        None
    }

    /// The filesystems the scan left mounted (read-only, under
    /// /run/bko-store) unmounted, but the one the chosen repository is in
    /// (`bko-store release --keep`): before the disks are planned, so no
    /// target's partition is in use for it, and at the session's end.  The
    /// list is looked for again if Type a location comes back.  Nothing
    /// when this session didn't look.
    pub(crate) fn release_stores(&mut self) {
        if self.found.is_none() {
            return;
        }
        let keep = self.target().map(|t| t.place).filter(|p| p.host.is_none() && p.url.starts_with('/')).map(|p| p.url);
        self.release(keep);
    }

    /// The same at the session's end, and there the chosen repository's too
    /// on the FreeBSD stick (a backup can't start while it is mounted), unless
    /// a restore left running reads it.
    pub(crate) fn release_at_end(&mut self) {
        if self.stick_mounted && self.session.keep.is_none() {
            self.release(None);
        } else {
            self.release_stores();
        }
    }

    /// Before a shell on the FreeBSD stick: what is there may be the backup.
    /// While a location is still being chosen nothing is kept.
    fn release_for_shell(&mut self) {
        if !self.stick_mounted {
            return;
        }
        if matches!(self.step, Step::Machine | Step::Location) {
            self.release(None);
        } else {
            self.release_stores();
        }
    }

    fn release(&mut self, keep: Option<String>) {
        let Some(by) = self.looker() else { return };
        let picked = self.store.as_ref().map(|st| st.device.clone());
        // What it couldn't unmount stays as it was: a target's partition
        // then says it is in use, as it would for any other mount.
        let _ = wait(self.sys.start(scan::release_cmd(&by, keep.as_deref())), &mut *self.sys);
        self.stick_mounted &= keep.is_some();
        // A machine's drive found, its mount not the one kept: looked for
        // again when it is next the target.
        if self.drive_at.as_ref().is_some_and(|a| keep.as_deref() != Some(a.place.url.as_str())) {
            self.drive_at = None;
        }
        self.found = None;
        self.found_skipped.clear();
        self.rescan_pick = picked;
    }

    /// A row of the found list chosen: its store is the target, the
    /// password next (tried on each machine's repository there), then
    /// Which machine? (rescue-screens.md, "Type a location").
    fn pick_store(&mut self, i: usize) -> Go {
        let Some(st) = self.found.as_ref().and_then(|f| f.get(i)).cloned() else { return Go::Stay };
        let same = self.store.as_ref().is_some_and(|x| x.device == st.device && x.top == st.top);
        if !same || self.machine.is_some() {
            self.forget_repository();
            self.forget_store();
        }
        self.store = Some(st);
        self.found_pick = Some(i);
        self.typed_bad = false;
        self.machine = None;
        self.location = None;
        self.host = None;
        Go::To(Step::Repository)
    }

    /// An address typed: its repository is the target.
    fn typed_address(&mut self, t: &str) -> Go {
        self.typed = t.trim().to_string();
        // A machine's folder in a store is its repo/ (backup-store.md).
        let Some(p) = repo::place(&scan::machine_repo(&self.typed)) else {
            self.typed_bad = true;
            return Go::Stay;
        };
        self.typed_bad = false;
        if self.location.as_ref() != Some(&p) || self.machine.is_some() || self.store.is_some() {
            self.forget_repository();
        }
        self.forget_store();
        self.location = Some(p);
        self.machine = None;
        self.host = None;
        self.found_pick = None;
        self.on_to_repository()
    }

    /// The look on the FreeBSD stick failed, or couldn't read partition 4:
    /// said beside what the screen has.
    fn unsure_of_stick(&self, stores: &[scan::Store]) -> Option<String> {
        if !self.looks_on_stick() || !stores.is_empty() {
            return None;
        }
        self.unsure()
    }

    /// Nothing listed, and the scan failed or couldn't look everywhere: said,
    /// never passed off as "no backups".  The reason is cut short: the screen
    /// has the field and its help to show too.
    fn unsure(&self) -> Option<String> {
        if let Some(w) = &self.found_failed {
            let w = Clean::line(w, 120);
            Some(if self.looks_on_stick() { s::scan_failed_stick(w.as_str()) } else { s::scan_failed(w.as_str()) })
        } else if !self.found_skipped.is_empty() {
            let names: Vec<String> = self.found_skipped.iter().map(|k| Clean::line(k.device.trim_start_matches("/dev/"), 24).as_str().to_string()).collect();
            Some(s::scan_skipped(&names))
        } else {
            None
        }
    }

    /// Type a location: with backups found, one dialog with their list
    /// (a row per disk, the first chosen) and the field; else the field
    /// alone.
    fn location_screen(&mut self, ui: &mut dyn Ui) -> Go {
        let by_itself = self.first == Step::Location;
        if let Some(g) = self.scan(ui) {
            return g;
        }
        let stores = self.found.clone().unwrap_or_default();
        let mut text = Clean::default();
        let here = self.looks_on_stick();
        let unsure = if stores.is_empty() { self.unsure() } else { None };
        // (The stick knows no machine, and has backups on its partition 4, or
        // may have some.)
        let none_yet = |w: &&str| here && (!stores.is_empty() || unsure.is_some()) && *w == s::LOCATION_EMPTY;
        if let Some(w) = self.location_why.filter(|w| by_itself && !none_yet(w)) {
            text = o(w).join("\n\n", &Clean::default());
        }
        if let Some(u) = &unsure {
            text = text.join("", &Clean::text(u, cap::PROBLEM)).join("\n\n", &Clean::default());
        }
        let ask = o(if self.typed_bad {
            s::LOCATION_BAD
        } else if stores.is_empty() {
            s::LOCATION_ASK
        } else {
            s::FOUND_TYPE
        });
        let mut chrome = Chrome::ours(s::SCR_MACHINE, s::LOCATION_TITLE);
        if by_itself {
            chrome = chrome.first();
        }
        let mut after = o(s::LOCATION_EXAMPLES);
        if self.keyboard.can_change {
            after = after.join("\n", &o(&s::keyboard_set(&self.keyboard.set.name(), "")).join(s::KEYBOARD_BEFORE_TYPING, &Clean::default()));
        }
        let mut buttons = vec![Button::ok()];
        if unsure.is_some() {
            buttons.push(Button::other(s::BTN_LOOK_AGAIN, None, B_TRY));
        }
        if self.keyboard.can_change {
            buttons.push(Button::other(s::BTN_KEYBOARD, Some('k'), B_KEYBOARD));
        }
        buttons.push(Button::shell());
        if !by_itself {
            buttons.push(Button::back());
        }
        if stores.is_empty() {
            let mut d = Input::new(chrome, text.join("", &ask));
            d.value = self.typed.clone();
            d.after = after;
            d.buttons = buttons;
            return match ui.input(&d) {
                Answer::Ok(t) => self.typed_address(&t),
                Answer::Button(B_TRY) => {
                    // What a scan cut short left mounted goes first.
                    self.release_stores();
                    Go::Stay
                }
                Answer::Button(B_KEYBOARD) => self.keyboard_screen(ui),
                Answer::Back if by_itself => Go::Stay,
                a => Go::of(a),
            };
        }
        let items: Vec<Clean> = stores.iter().map(|st| Clean::line(&st.row(), cap::LINE)).collect();
        let chosen = self.found_pick.filter(|&i| i < stores.len()).unwrap_or(0);
        let mut c = Choose::new(chrome, text.join("", &o(if here { s::FOUND_TEXT_STICK } else { s::FOUND_TEXT })), items, Some(chosen));
        c.none = o(s::FOUND_PICK_FIRST);
        c.between = ask;
        c.value = self.typed.clone();
        c.focus_field = self.typed_bad;
        c.after = after;
        c.buttons = buttons;
        match ui.choose(&c) {
            Answer::Ok(Chosen::Row(i)) => self.pick_store(i),
            Answer::Ok(Chosen::Typed(t)) => self.typed_address(&t),
            Answer::Button(B_KEYBOARD) => self.keyboard_screen(ui),
            Answer::Back if by_itself => Go::Stay,
            a => Go::of(a),
        }
    }

    // ---- The backup drive (drive.rs) ----

    /// The chosen machine's backup drive, by its file system: looked for
    /// among the backups found on this computer's disks (the scan, once a
    /// session), then on to the password.  Not there, or locked: said, with
    /// Look again (the scan's mounts released and looked for anew, so a drive
    /// plugged in since is found; after the shell too), Type a location, the
    /// shell and Back.
    fn drive_screen(&mut self, ui: &mut dyn Ui) -> Go {
        let Some(m) = self.chosen().cloned() else { return Go::Back };
        let Some(d) = m.drive.clone() else { return Go::Swap(Step::Repository) };
        if self.drive_at.is_some() {
            return Go::Swap(Step::Repository);
        }
        // The FreeBSD stick looks at itself only: Look again would never find it.
        let can_look = self.looker().is_some_and(|l| !l.stick_only());
        if let Some(g) = self.scan(ui) {
            return g;
        }
        let stores = self.found.clone().unwrap_or_default();
        let look = {
            let sys = &self.sys;
            drive::find(&d, &stores, &self.found_skipped, &|p| sys.real_path(p))
        };
        let (name, words) = (m.name(), d.words());
        let text = match look {
            drive::Look::Found(at) => {
                self.drive_at = Some(at);
                // Not on the history: Back from the password is Machine.
                return Go::Swap(Step::Repository);
            }
            _ if !can_look => s::drive_cant_look(name.as_str(), &words),
            drive::Look::Missing => {
                // No disk's serial: its file system is on a mapping, a LUKS
                // container's perhaps (a backup from before it was named).
                let encrypted = d.luks_uuid.is_none() && d.serial.is_none();
                let failed = self.found_failed.as_ref().map(|w| format!("\n\n{}", s::scan_failed(Clean::line(w, 120).as_str())));
                s::drive_missing(name.as_str(), &words) + failed.as_deref().unwrap_or(if encrypted { s::DRIVE_IF_ENCRYPTED } else { "" })
            }
            drive::Look::NotOnIt { disk } => s::drive_no_backups(name.as_str(), &words, Clean::line(&disk, cap::LINE).as_str()),
            drive::Look::CantRead { disk, why } => {
                s::drive_cant_read(name.as_str(), &words, Clean::line(&disk, cap::LINE).as_str(), why.as_deref().map(|w| Clean::line(w, cap::LINE)).as_ref().map(Clean::as_str))
            }
            drive::Look::Locked { device, unlocked } => {
                // Its passphrase is typed in the shell, before any here.
                if !unlocked {
                    if let Some(g) = self.offer(ui) {
                        return g;
                    }
                }
                let how = if unlocked { s::drive_unlocked } else { s::drive_locked };
                how(name.as_str(), &words, Clean::line(&device, cap::LINE).as_str(), Clean::line(&drive::mapping(&device), cap::LINE).as_str())
            }
            drive::Look::Copies(disks) => {
                let disks: Vec<String> = disks.iter().map(|x| Clean::line(x, 48).as_str().to_string()).collect();
                s::drive_copies(name.as_str(), &words, &disks)
            }
            drive::Look::Several(n) => s::drive_several(name.as_str(), &words, n),
        };
        let mut msg = Message::new(Chrome::ours(s::SCR_REPOSITORY, s::DRIVE_TITLE), Clean::text(&text, cap::PROBLEM));
        msg.buttons = Vec::new();
        if can_look {
            msg.buttons.push(Button::other(s::BTN_LOOK_AGAIN, None, B_TRY));
        }
        msg.buttons.extend([Button::other(s::BTN_TYPE_LOCATION, None, B_LOCATION), Button::shell(), Button::back()]);
        match ui.message(&msg) {
            Answer::Button(B_TRY) | Answer::Ok(()) if can_look => {
                // The scan's mounts released (nothing kept: no target
                // yet), the disks looked at again.
                self.release_stores();
                Go::Stay
            }
            // The shell may unlock or mount it: looked for anew after it.
            Answer::Shell => {
                self.release_stores();
                Go::Shell
            }
            Answer::Button(B_LOCATION) | Answer::Ok(()) => {
                self.location_why = None;
                Go::Swap(Step::Location)
            }
            a => Go::of(a),
        }
    }

    // ---- 2. Network ----

    fn network(&mut self, ui: &mut dyn Ui) -> Go {
        let Some(t) = self.target() else { return Go::Back };
        let host = t.place.host.clone().unwrap_or_default();
        let mut text = s::network_text(t.name.as_str(), Clean::line(&host, cap::HOSTNAME).as_str());
        text.push_str("\n\n");
        match self.sys.ports() {
            Some(ps) if ps.is_empty() => text.push_str(s::NETWORK_NO_PORTS),
            Some(ps) => {
                text.push_str(s::NETWORK_PORTS);
                for (i, p) in ps.iter().enumerate() {
                    let state = match (p.carrier, p.has_address) {
                        (Some(false), _) => s::PORT_NO_CABLE,
                        (Some(true), Some(true)) => s::PORT_UP,
                        (Some(true), _) => s::PORT_NO_ADDRESS,
                        (None, _) => s::PORT_UNKNOWN,
                    };
                    text.push('\n');
                    text.push_str(&s::port_row(i + 1, state, Clean::line(&p.name, 16).as_str()));
                }
            }
            None => text.push_str(s::NETWORK_CANT_LIST),
        }
        text.push_str("\n\n");
        text.push_str(s::NO_WIFI);
        let mut m = Message::new(Chrome::ours(s::SCR_NETWORK, s::NETWORK_TITLE), Clean::text(&text, cap::PROBLEM));
        m.buttons = vec![Button::other(s::BTN_TRY_AGAIN, None, B_TRY), Button::other(s::BTN_SET_BY_HAND, None, B_BY_HAND), Button::shell(), Button::back()];
        match ui.message(&m) {
            Answer::Button(B_TRY) | Answer::Ok(()) => {
                let (h, port) = (host, t.place.port);
                let mut up = false;
                let mut waited = 0u64;
                let p = Progress::new(Chrome::ours(s::SCR_NETWORK, s::NETWORK_TITLE), o(s::NETWORK_WAITING));
                let sys = &mut self.sys;
                let a = ui.progress(&p, &mut || {
                    if sys.reachable(&h, port, 1_500) {
                        up = true;
                        return Tick::Done;
                    }
                    waited += 2;
                    if waited > NET_WAIT_S {
                        return Tick::Done;
                    }
                    let pct = (waited * 100 / NET_WAIT_S).min(100) as u8;
                    Tick::At { text: None, pct: Some(pct), line: o(&format!("{waited} of {NET_WAIT_S} s")), next_ms: 500 }
                });
                match a {
                    // Network was shown: Back from Repository comes here.
                    Answer::Ok(()) if up => Go::To(Step::Repository),
                    Answer::Ok(()) => Go::Stay,
                    a => Go::of(a),
                }
            }
            Answer::Button(B_BY_HAND) => {
                let mut m = Message::new(Chrome::ours(s::SCR_NETWORK, s::SET_BY_HAND_TITLE), o(s::SET_BY_HAND));
                m.buttons = vec![Button::ok(), Button::shell()];
                match ui.message(&m) {
                    Answer::Ok(()) => Go::Stay,
                    a => Go::of(a),
                }
            }
            a => Go::of(a),
        }
    }

    // ---- 3. Repository ----

    /// The keyboard line under a password, and why it is as it is.
    pub(crate) fn keyboard_line(&self) -> String {
        let name = self.chosen().map(|m| m.name().as_str().to_string()).unwrap_or_else(|| "this machine".to_string());
        let backup = self.chosen().and_then(|m| keyboard::password(m.keyboard.as_ref()));
        if self.wh.ssh {
            return s::KEYBOARD_SSH.to_string();
        }
        if self.wh.serial {
            return s::KEYBOARD_SERIAL.to_string();
        }
        if !self.keyboard.can_change {
            return match &backup {
                Some(b) => s::keyboard_fixed_backup(&name, &b.name()),
                None => s::KEYBOARD_FIXED.to_string(),
            };
        }
        let from = match &self.keyboard.from {
            keyboard::From::Default => s::FROM_DEFAULT.to_string(),
            keyboard::From::Backup(m) => s::from_backup(m),
            keyboard::From::Chosen => s::FROM_CHOSEN.to_string(),
        };
        let mut line = s::keyboard_set(&self.keyboard.set.name(), &from);
        if self.chosen().is_some() {
            match &backup {
                None => line.push_str(&s::backup_silent(&name)),
                Some(b) if b.row().is_none() && b.layout != "us" => line.push_str(&s::backup_unknown(&name, &b.name())),
                _ => {}
            }
        }
        line
    }

    /// The keyboard offer, once per machine, before the first password (a
    /// locked drive's passphrase, typed in the shell, is one): when the
    /// machine's backup names a layout this stick has and it isn't the one
    /// set now.
    fn offer(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        let m = self.chosen()?.clone();
        // Once per machine: by its install ID, or its row when it has none.
        let key = if m.install_id.is_empty() { format!("#{}", self.machine.unwrap_or(0)) } else { m.install_id.clone() };
        if !self.keyboard.can_change || self.keyboard.offered.contains(&key) {
            return None;
        }
        // The layout the password was typed on (setup's answer), else the
        // machine's own.
        let named = keyboard::password(m.keyboard.as_ref())?;
        // A variant this stick hasn't: its base layout, saying so.
        let (want, missing) = match (named.row(), &named.variant) {
            (Some(_), _) => (named.clone(), None),
            (None, Some(v)) => {
                let base = keyboard::Xkb { layout: named.layout.clone(), variant: None };
                base.row()?;
                (base, Some(v.clone()))
            }
            (None, None) => return None,
        };
        if want == self.keyboard.set {
            return None;
        }
        self.keyboard.offered.push(key);
        let now = self.keyboard.set.name();
        // The layout the backup names, as it names it.
        let xkb = match &named.variant {
            Some(v) => format!("{}, {v}", named.layout),
            None => named.layout.clone(),
        };
        let short = want.short();
        let mut text = s::offer(m.name().as_str(), &short, &xkb, &now);
        let others: Vec<String> = keyboard::desktop(m.keyboard.as_ref()).iter().filter(|x| **x != want && **x != named).map(Xkb::name).collect();
        if !others.is_empty() {
            text.push_str("  ");
            text.push_str(s::OFFER_DESKTOP);
            text.push_str(&others.join(", "));
            text.push('.');
        }
        if let Some(v) = &missing {
            text.push_str("\n\n");
            text.push_str(&s::offer_base(&short, Clean::line(v, 32).as_str()));
        }
        text.push_str("\n\n");
        text.push_str(&s::offer_why(&short, &now));
        let mut q = Question::new(Chrome::ours(s::SCR_REPOSITORY, s::OFFER_TITLE), Clean::text(&text, cap::PROBLEM));
        q.yes = o(&s::btn_switch(&short));
        q.no = o(&s::btn_keep(&now));
        q.esc_no = true;
        q.buttons = vec![Button::other(s::BTN_ANOTHER_LAYOUT, None, B_KEYBOARD)];
        q.chrome.keys = Some(o(&s::offer_keys(&now)));
        match ui.yes_no(&q) {
            Answer::Ok(true) => {
                if let Err(e) = self.set_layout(&want) {
                    return Some(self.layout_failed(ui, &want, e));
                }
                self.keyboard.set = want;
                self.keyboard.from = keyboard::From::Backup(m.name().as_str().to_string());
                None
            }
            Answer::Ok(false) => None,
            Answer::Button(_) => match self.keyboard_screen(ui) {
                Go::Stay => None,
                g => Some(g),
            },
            a => Some(Go::of(a)),
        }
    }

    fn repository(&mut self, ui: &mut dyn Ui) -> Go {
        let Some(t) = self.target() else { return Go::Back };
        // A bko-holt without `ssh_key` can't restore from an sftp server
        // (holt-json.md's open question 50): said here, before its host
        // key, a password or a plan, never as an unknown argument later.
        if repo::sftp(&t.place.url).is_some() && !self.holt_ssh_key {
            return self.problem(ui, Problem::holt_no_sftp(&t));
        }
        // A login a bko-holt without `repo_file` can't be given.
        let login = restlogin::login(&t.place.url);
        if login.is_some() && !self.holt_repo_file {
            return self.problem(ui, Problem::holt_no_login(&t));
        }
        // An sftp server's key, before anything is typed (hostkey.rs).
        if let Some(g) = self.host_key(ui, &t) {
            return g;
        }
        if self.password.is_none() && self.tries == 0 {
            if let Some(g) = self.offer(ui) {
                return g;
            }
        }
        // A rest-server's login first, its password apart from the
        // repository's.
        if let Some(l) = login.filter(|_| self.repo_file_for(&t.place.url).is_none()) {
            return self.rest_password(ui, &t, &l);
        }
        if std::mem::take(&mut self.retry_open) && self.password.is_some() {
            return self.open(ui, &t);
        }
        let url = Clean::line(&t.place.url, cap::LINE);
        let at = self.drive_target().cloned();
        let on_drive = at.as_ref().map(|a| Clean::line(&a.disk, cap::LINE));
        let mut text = match (&t.place.host, on_drive) {
            // A store found on a disk, its machine not known yet.
            (None, _) if self.store.is_some() && self.location.is_none() => s::store_kept(t.name.as_str(), url.as_str()),
            (Some(h), _) => s::kept_at(t.name.as_str(), Clean::line(h, cap::HOSTNAME).as_str(), url.as_str()),
            // The machine's backup drive, found (drive.rs).
            // Read-only only when its mount is; a guess by its hints said.
            (None, Some(disk)) => {
                let a = at.as_ref().expect("on a drive");
                let mut x = if a.read_only { s::kept_on_drive(t.name.as_str(), disk.as_str(), url.as_str()) } else { s::kept_on_drive_rw(t.name.as_str(), disk.as_str(), url.as_str()) };
                if !a.by_uuid {
                    let uuid = self.chosen().and_then(|m| m.drive.as_ref()).map(|d| Clean::line(&d.uuid, 64)).unwrap_or_default();
                    x.push_str("\n\n");
                    x.push_str(&s::drive_guessed(uuid.as_str()));
                }
                x
            }
            (None, None) => s::kept_in(t.name.as_str(), url.as_str()),
        };
        text.push_str("\n\n");
        let kb = self.keyboard_line();
        if self.tries > 0 {
            let state = if self.wh.ssh {
                s::KB_SSH_SHORT.to_string()
            } else if self.wh.serial {
                s::KB_SERIAL_SHORT.to_string()
            } else {
                s::set_to(&self.keyboard.set.name())
            };
            text = if self.tries == 1 { s::wrong_once(&state) } else { s::wrong_again(&state) };
            if self.tries >= 3 {
                text.push_str("  ");
                text.push_str(s::YZ_SWAPPED);
            }
            text.push_str("\n\n");
            let hint = self.chosen().and_then(|m| m.hint.clone());
            if let (true, Some(h)) = (self.tries >= 2, hint) {
                text.push_str(s::HINT_HEAD);
                text.push('\n');
                text.push_str(&s::hint_line(Clean::line(&h, cap::LINE).as_str()));
                text.push_str("\n\n");
            }
        }
        // Plain mode: an empty line shows the other choices (the recovery
        // key, Back), so the prompt says so, as its transcript does.
        let full = ui.full_screen();
        text.push_str(if full { s::TYPE_PASSWORD } else { s::TYPE_PASSWORD_PLAIN });
        let mut d = Password::new(Chrome::ours(s::SCR_REPOSITORY, s::PASSWORD_TITLE), Clean::text(&text, cap::PROBLEM));
        d.after = if self.tries > 0 {
            o(&s::tries(self.tries))
        } else {
            let mut a = s::PASSWORD_NOT_THIS.to_string();
            if self.password.is_some() {
                a.push_str("  ");
                a.push_str(if full { s::PASSWORD_KEPT } else { s::PASSWORD_KEPT_PLAIN });
            }
            a.push_str("\n\n");
            a.push_str(&kb);
            Clean::text(&a, cap::PROBLEM)
        };
        d.buttons = vec![Button::ok()];
        if !full && self.password.is_some() && self.tries == 0 {
            // Plain mode's empty line is the menu: the kept password is a
            // choice there.  Full screen: Enter in the empty field.
            d.buttons.push(Button::other(s::BTN_KEPT, Some('p'), B_KEPT));
        }
        if self.keyboard.can_change {
            // No letter: `k` is typed in the field.
            d.buttons.push(Button::other(s::BTN_KEYBOARD, None, B_KEYBOARD));
        }
        if self.holt.is_some() {
            d.buttons.push(Button::other(s::BTN_RECOVERY, None, B_RECOVERY));
        }
        d.buttons.push(Button::back());
        match ui.password(&d) {
            Answer::Ok(secret) => {
                if secret.is_empty() {
                    return if self.password.is_some() { self.open(ui, &t) } else { Go::Stay };
                }
                match self.session.secret_file("password", &secret) {
                    Ok(p) => {
                        self.password = Some(p);
                        self.secrets_wiped = false;
                    }
                    Err(e) => return self.failed_here(ui, s::SESSION_FAILED, &e.to_string()),
                }
                drop(secret);
                self.open(ui, &t)
            }
            Answer::Button(B_KEYBOARD) => self.keyboard_screen(ui),
            Answer::Button(B_RECOVERY) => Go::To(Step::Recovery),
            Answer::Button(B_KEPT) if self.password.is_some() => self.open(ui, &t),
            Answer::Back => {
                self.tries = 0;
                Go::Back
            }
            a => Go::of(a),
        }
    }

    /// Open the repository with the password file: its ID, then its
    /// backups.  A wrong password counts a try and asks again.  A store
    /// found on a disk: each of its machines' (open_store).
    fn open(&mut self, ui: &mut dyn Ui, t: &Target) -> Go {
        if self.store.is_some() {
            return self.open_store(ui, t);
        }
        if self.rustic.is_none() {
            self.rustic = self.sys.which(&self.opts.rustic);
        }
        let Some(rustic) = self.rustic.clone() else {
            let why = s::rustic_missing(&self.opts.rustic);
            return self.problem(ui, Problem::repo(Code::Error, t, Some(why)));
        };
        let Some(pw) = self.password.clone() else { return Go::Stay };
        let place = t.place.host.as_deref().unwrap_or(&t.place.url).to_string();
        let shown = Clean::line(&place, cap::HOSTNAME);
        let key = self.ssh_key.clone();
        let login = self.repo_file_for(&t.place.url);
        let c = repo::cmd(&rustic, &t.place.url, &pw, &["cat", "config"], repo::CONFIG_MAX, key.as_deref(), login.as_deref());
        let out = match self.run_job(ui, s::SCR_REPOSITORY, s::OPENING_TITLE, o(&s::opening(t.name.as_str(), shown.as_str())), c) {
            Ok(x) => x,
            Err(g) => return g,
        };
        if let Some(code) = repo::classify(&out) {
            if code == Code::LoginFailed {
                return self.login_failed(ui, t, repo::login_why(&out));
            }
            return self.repo_failed(ui, code, t);
        }
        // Never a silent switch: an ID the stick has that can't be
        // checked stops here as a mismatch does.
        let id = repo::config_id(&out.stdout);
        match repo::id_check(t.repository_id.as_deref(), id.as_deref()) {
            repo::IdCheck::NoneKept | repo::IdCheck::Matches => {}
            repo::IdCheck::Differs => return self.problem(ui, Problem::repo(Code::IdMismatch, t, None)),
            repo::IdCheck::CantCheck => return self.problem(ui, Problem::repo(Code::IdMismatch, t, Some(s::id_unchecked(t.name.as_str())))),
        }
        let c = repo::cmd(&rustic, &t.place.url, &pw, &["snapshots", "--json"], repo::SNAPSHOTS_MAX, key.as_deref(), login.as_deref());
        let out = match self.run_job(ui, s::SCR_REPOSITORY, s::OPENING_TITLE, o(&s::listing(t.name.as_str())), c) {
            Ok(x) => x,
            Err(g) => return g,
        };
        if let Some(code) = repo::classify(&out) {
            if code == Code::LoginFailed {
                return self.login_failed(ui, t, repo::login_why(&out));
            }
            return self.repo_failed(ui, code, t);
        }
        let (snaps, unread) = match repo::snapshots(&out.stdout) {
            Ok(x) => x,
            Err(_) => return self.problem(ui, Problem::repo(Code::Error, t, Some(s::UNREADABLE_LIST.to_string()))),
        };
        self.tries = 0;
        self.snaps = snaps;
        self.unread = unread;
        self.snap = None;
        self.opened_from_recovery();
        if self.location.is_some() && self.host.is_none() {
            let hosts = hostnames(&self.snaps);
            if hosts.len() == 1 {
                self.host = hosts.into_iter().next().map(|(h, _)| h);
            } else if hosts.len() > 1 {
                return Go::To(Step::Which);
            }
        }
        Go::To(Step::Snapshot)
    }

    /// Back from Snapshot comes to the password screen, not the
    /// recovery key's.
    fn opened_from_recovery(&mut self) {
        if self.step == Step::Recovery {
            self.step = Step::Repository;
            if self.history.last() == Some(&Step::Repository) {
                self.history.pop();
            }
        }
    }

    /// The password tried on each machine's repository in the store
    /// chosen (each has its own: backup-store.md's open question 1).
    /// Which machine? lists those it opens, unless it opens one only and
    /// every other said the password isn't theirs: one whose backups
    /// couldn't be read (repo_error, repo_unreachable, a timeout, an
    /// address that can't be used) is listed there too, with why, never
    /// passed over in silence (audit 2026-12-23 F13).  It opens none: a
    /// wrong password (a try counted) when every one said so; the first
    /// failure's help when one couldn't be read; else, when only addresses
    /// that can't be used are left (the password tried on none of them),
    /// Which machine? naming each, none to choose, a try counted only if
    /// another said the password isn't theirs.  An old stick's folder's
    /// backups are marked as its README.txt says (scan.rs).
    fn open_store(&mut self, ui: &mut dyn Ui, t: &Target) -> Go {
        let Some(st) = self.store.clone() else { return Go::Stay };
        if self.rustic.is_none() {
            self.rustic = self.sys.which(&self.opts.rustic);
        }
        let Some(rustic) = self.rustic.clone() else {
            let why = s::rustic_missing(&self.opts.rustic);
            return self.problem(ui, Problem::repo(Code::Error, t, Some(why)));
        };
        let Some(pw) = self.password.clone() else { return Go::Stay };
        // The store is the target again until a machine is chosen.
        self.location = None;
        self.host = None;
        self.opened.clear();
        self.store_failed.clear();
        self.store_wrong = false;
        let disk = Clean::line(&st.disk, cap::LINE);
        let mut failed: Option<(Code, Target, Option<String>)> = None;
        for (j, f) in st.machines.iter().enumerate() {
            let Some(place) = repo::place(&f.repo) else {
                self.store_failed.push((j, "place", s::STORE_PLACE));
                continue;
            };
            let mt = Target { name: f.name(), place, repository_id: None };
            let c = repo::cmd(&rustic, &f.repo, &pw, &["cat", "config"], repo::CONFIG_MAX, self.ssh_key.as_deref(), None);
            let out = match self.run_job(ui, s::SCR_REPOSITORY, s::OPENING_TITLE, o(&s::opening_store(mt.name.as_str(), disk.as_str())), c) {
                Ok(x) => x,
                Err(g) => return g,
            };
            match repo::classify(&out) {
                Some(Code::WrongPassword) => {
                    self.store_wrong = true;
                    continue;
                }
                Some(code) => {
                    self.store_failed.push(store_why(j, code, &out, None));
                    failed.get_or_insert((code, mt, None));
                    continue;
                }
                None => {}
            }
            let c = repo::cmd(&rustic, &f.repo, &pw, &["snapshots", "--json"], repo::SNAPSHOTS_MAX, self.ssh_key.as_deref(), None);
            let out = match self.run_job(ui, s::SCR_REPOSITORY, s::OPENING_TITLE, o(&s::listing(mt.name.as_str())), c) {
                Ok(x) => x,
                Err(g) => return g,
            };
            if let Some(code) = repo::classify(&out) {
                self.store_failed.push(store_why(j, code, &out, None));
                failed.get_or_insert((code, mt, None));
                continue;
            }
            let (mut snaps, unread) = match repo::snapshots(&out.stdout) {
                Ok(x) => x,
                Err(_) => {
                    self.store_failed.push(store_why(j, Code::Error, &out, Some(s::STORE_LIST_UNREAD)));
                    failed.get_or_insert((Code::Error, mt, Some(s::UNREADABLE_LIST.to_string())));
                    continue;
                }
            };
            if f.old {
                scan::old_unchecked(f, &mut snaps);
            }
            self.opened.push((j, snaps, unread));
        }
        if self.opened.is_empty() {
            return match failed {
                Some((code, mt, why)) if code != Code::WrongPassword => self.problem(ui, Problem::repo(code, &mt, why)),
                // Only addresses that can't be used beside any that said
                // the password isn't theirs: never a wrong password unless
                // one said so (audit 2026-12-23 F13, review).
                _ if !self.store_failed.is_empty() => {
                    if self.store_wrong {
                        self.wrong_password();
                    }
                    Go::To(Step::Which)
                }
                _ => self.repo_failed(ui, Code::WrongPassword, t),
            };
        }
        self.tries = 0;
        self.snap = None;
        self.opened_from_recovery();
        // One opened and none that failed: its backups.  Any that failed
        // are named on Which machine?, even beside one opened.
        if self.opened.len() == 1 && self.store_failed.is_empty() {
            self.take_opened(0);
            return Go::To(Step::Snapshot);
        }
        Go::To(Step::Which)
    }

    /// The store's machine the password opened, row K of `opened`: its
    /// repository is the target from here on, its hostname the name.
    fn take_opened(&mut self, k: usize) {
        let Some((j, snaps, unread)) = self.opened.get(k).cloned() else { return };
        let Some(f) = self.store.as_ref().and_then(|st| st.machines.get(j)).cloned() else { return };
        if self.store_machine != Some(j) {
            self.snap = None;
            self.forget_disks();
        }
        self.store_machine = Some(j);
        self.location = repo::place(&f.repo);
        self.host = Some(f.name().as_str().to_string());
        self.snaps = snaps;
        self.unread = unread;
    }

    fn repo_failed(&mut self, ui: &mut dyn Ui, code: Code, t: &Target) -> Go {
        if code == Code::WrongPassword {
            self.wrong_password();
            return Go::Stay;
        }
        self.problem(ui, Problem::repo(code, t, None))
    }

    /// A password (or recovery key) that isn't the backups': a try
    /// counted (the key's own note), the password's file wiped.
    fn wrong_password(&mut self) {
        if self.step == Step::Recovery {
            self.recovery_note = Some(s::RECOVERY_NOT_IT.to_string());
        } else {
            self.tries += 1;
        }
        if let Some(p) = self.password.take() {
            sys::wipe_file(&p);
        }
    }

    /// An sftp login that failed: its help says why, from ssh's words.  A
    /// key no longer known is asked for again by Try again.
    fn login_failed(&mut self, ui: &mut dyn Ui, t: &Target, why: repo::LoginWhy) -> Go {
        if why == repo::LoginWhy::KeyUnknown {
            if let Some(sf) = repo::sftp(&t.place.url) {
                self.host_checked.retain(|h| *h != (sf.host.clone(), sf.port));
            }
        }
        self.problem(ui, Problem::login(t, why))
    }

    // ---- An sftp server: its key, and the key to log in with ----

    /// The host-key screen, when the server's key isn't known here
    /// (rescue-screens.md, "A server seen for the first time"): once a
    /// session per server, before the password.  None goes on.  Without
    /// ssh-keyscan or ssh-keygen, or no key from the server, nothing is
    /// shown: rustic-bko's strict check then says it (`login_failed`).
    fn host_key(&mut self, ui: &mut dyn Ui, t: &Target) -> Option<Go> {
        let sf = repo::sftp(&t.place.url)?;
        let hp = (sf.host.clone(), sf.port);
        if self.host_checked.contains(&hp) {
            return None;
        }
        let (Some(scan), Some(keygen)) = (self.sys.which(hostkey::KEYSCAN), self.sys.which(hostkey::KEYGEN)) else {
            self.host_checked.push(hp);
            return None;
        };
        let host = Clean::line(&sf.host, cap::HOSTNAME);
        // What the last program said stays rustic-bko's for Raw output.
        let raw = std::mem::take(&mut self.raw);
        let r = self.run_job(ui, s::SCR_REPOSITORY, s::HOSTKEY_ASKING_TITLE, o(&s::hostkey_asking(host.as_str())), hostkey::scan_cmd(&scan, &sf.host, sf.port));
        self.raw = raw;
        let out = match r {
            Ok(x) => x,
            Err(g) => return Some(g),
        };
        let offered = hostkey::keys(&out.stdout);
        let Some(best) = hostkey::best(&offered).cloned() else {
            self.host_checked.push(hp);
            return None;
        };
        let pattern = hostkey::pattern(&sf.host, sf.port);
        let mut known = Vec::new();
        for f in [self.sys.known_hosts(), Some(PathBuf::from(hostkey::GLOBAL))].into_iter().flatten() {
            if self.sys.exists(&f) {
                let x = wait(self.sys.start(hostkey::find_cmd(&keygen, &pattern, &f)), &mut *self.sys);
                known.extend(hostkey::keys(&x.stdout));
            }
        }
        if offered.iter().any(|k| known.contains(k)) {
            self.host_checked.push(hp);
            return None;
        }
        if !known.is_empty() {
            let mut p = Problem::login(t, repo::LoginWhy::KeyChanged);
            // Back leaves this server: this check would stop here again.
            p.back = Some(Go::Back);
            return Some(self.problem(ui, p));
        }
        let line = best.line(&pattern);
        let file = match self.session.bytes_file("host-key", format!("{line}\n").as_bytes()) {
            Ok(f) => f,
            Err(e) => return Some(self.failed_here(ui, s::HOSTKEY_NOT_KEPT, &e.to_string())),
        };
        let x = wait(self.sys.start(hostkey::fingerprint_cmd(&keygen, &file)), &mut *self.sys);
        sys::wipe_file(&file);
        let Some(fp) = hostkey::fingerprint(&x.stdout) else {
            self.host_checked.push(hp);
            return None;
        };
        let mut q = Question::new(Chrome::ours(s::SCR_REPOSITORY, &s::hostkey_title(host.as_str())), Clean::text(&s::hostkey_text(host.as_str(), &fp, best.server_file()), cap::PROBLEM));
        q.yes = o(s::BTN_THEY_MATCH);
        q.no = o(s::BTN_DONT);
        // Trusting is never the default.
        q.no_first = true;
        q.esc_no = true;
        q.chrome.keys = Some(o(s::HOSTKEY_KEYS));
        match ui.yes_no(&q) {
            Answer::Ok(true) => {
                let Some(kh) = self.sys.known_hosts() else {
                    return Some(self.failed_here(ui, s::HOSTKEY_NOT_KEPT, s::HOSTKEY_NO_HOME));
                };
                let n = self.known_added;
                let added = hostkey::add(&self.session.dir, n, &kh, &line, &offered);
                // Its record made, the number is taken, whatever came after.
                if self.session.dir.join(format!("{}{n}", hostkey::RECORD)).exists() {
                    self.known_added += 1;
                }
                if let Err(e) = added {
                    return Some(self.failed_here(ui, s::HOSTKEY_NOT_KEPT, &format!("{}: {e}", kh.display())));
                }
                self.host_checked.push(hp);
                None
            }
            // No: back to the first screen, another machine or address.
            Answer::Ok(false) => {
                self.forget_repository();
                Some(Go::Reset(self.first))
            }
            a => Some(Go::of(a)),
        }
    }

    /// Log in: the private key file that logs in to the sftp server
    /// (keys only: there is no password form).  It is copied 0600 into
    /// the session's directory, checked with `ssh-keygen -y` where that
    /// is here, and given to rustic-bko as opendal's `key`.  Then the
    /// password kept is tried again.
    fn login(&mut self, ui: &mut dyn Ui) -> Go {
        let Some(t) = self.target() else { return Go::Back };
        if let Some(l) = restlogin::login(&t.place.url) {
            return self.rest_password(ui, &t, &l);
        }
        let Some(sf) = repo::sftp(&t.place.url) else { return Go::Back };
        let host = Clean::line(&sf.host, cap::HOSTNAME);
        let user = sf.user.clone().unwrap_or_else(|| "root".to_string());
        let mut d = Input::new(Chrome::ours(s::SCR_REPOSITORY, &s::login_title(host.as_str())), o(&s::login_text(host.as_str(), &user)));
        d.value = self.ssh_key_typed.clone();
        d.after = o(s::LOGIN_AFTER);
        d.notice = self.login_notice.take().map(o);
        d.buttons = vec![Button::ok(), Button::shell(), Button::back()];
        match ui.input(&d) {
            Answer::Ok(typed) => {
                let typed = typed.trim().to_string();
                if typed.is_empty() {
                    if let Some(k) = self.ssh_key.take() {
                        sys::wipe_file(&k);
                    }
                    self.ssh_key_typed.clear();
                    self.retry_open = true;
                    return Go::Back;
                }
                self.ssh_key_typed = typed.clone();
                match self.take_key(Path::new(&typed)) {
                    Ok(()) => {
                        self.retry_open = true;
                        Go::Back
                    }
                    Err(why) => {
                        self.login_notice = Some(why);
                        Go::Stay
                    }
                }
            }
            a => Go::of(a),
        }
    }

    /// A rest-server's login L: its password, typed on a screen of its own
    /// (rescue-screens.md, "A server that wants a login"), kept with the
    /// address in the session's 0600 file (restlogin.rs).  From Repository,
    /// before the repository's password; from a problem's < Log in again >,
    /// after which the password kept is tried again.
    fn rest_password(&mut self, ui: &mut dyn Ui, t: &Target, l: &restlogin::Login) -> Go {
        let host = Clean::line(&l.host, cap::HOSTNAME);
        let user = Clean::line(&l.user, cap::HOSTNAME);
        let full = ui.full_screen();
        let mut text = s::rest_login_text(t.name.as_str(), host.as_str(), user.as_str());
        text.push_str("\n\n");
        text.push_str(if full { s::REST_LOGIN_TYPE } else { s::REST_LOGIN_TYPE_PLAIN });
        let mut d = Password::new(Chrome::ours(s::SCR_REPOSITORY, &s::login_title(host.as_str())), Clean::text(&text, cap::PROBLEM));
        d.after = Clean::text(&format!("{}\n\n{}", s::REST_LOGIN_AFTER, self.keyboard_line()), cap::PROBLEM);
        d.buttons = vec![Button::ok()];
        if self.keyboard.can_change {
            d.buttons.push(Button::other(s::BTN_KEYBOARD, None, B_KEYBOARD));
        }
        d.buttons.push(Button::back());
        match ui.password(&d) {
            Answer::Ok(secret) => {
                if secret.is_empty() {
                    return Go::Stay;
                }
                let kept = match restlogin::Address::new(&t.place.url, &secret) {
                    Some(a) => self.session.bytes_file(restlogin::FILE, a.bytes()).map_err(|e| e.to_string()),
                    None => Err(s::REST_LOGIN_TOO_LONG.to_string()),
                };
                drop(secret);
                match kept {
                    Ok(f) => self.rest_login = Some((t.place.url.clone(), f)),
                    Err(e) => return self.failed_here(ui, s::SESSION_FAILED, &e),
                }
                if self.step == Step::Login {
                    self.retry_open = true;
                    return Go::Back;
                }
                Go::Stay
            }
            Answer::Button(B_KEYBOARD) => self.keyboard_screen(ui),
            a => Go::of(a),
        }
    }

    /// The key file at PATH copied into the session (`ssh-key`, 0600),
    /// the copy kept when ssh can use it without a passphrase.  Its bytes
    /// are wiped from memory after.
    fn take_key(&mut self, path: &Path) -> Result<(), &'static str> {
        const MAX: usize = 64 * 1024;
        if !path.is_absolute() {
            return Err(s::KEY_NOT_ABSOLUTE);
        }
        let mut b = self.sys.read(path, MAX + 1).ok_or(s::KEY_UNREADABLE)?;
        let why = if b.len() > MAX {
            Some(s::KEY_TOO_BIG)
        } else if b.starts_with(b"ssh-") || b.starts_with(b"ecdsa-") || b.starts_with(b"sk-") {
            Some(s::KEY_PUBLIC)
        } else if !b.windows(b"PRIVATE KEY-----".len()).any(|w| w == b"PRIVATE KEY-----") {
            Some(s::KEY_NOT_KEY)
        } else {
            None
        };
        let copy = match why {
            Some(_) => None,
            None => self.session.bytes_file("ssh-key", &b).ok(),
        };
        crate::secret::wipe(&mut b);
        if let Some(w) = why {
            return Err(w);
        }
        let copy = copy.ok_or(s::KEY_UNREADABLE)?;
        if let Some(keygen) = self.sys.which(hostkey::KEYGEN) {
            let x = wait(self.sys.start(hostkey::loads_cmd(&keygen, &copy)), &mut *self.sys);
            if x.code != Some(0) {
                sys::wipe_file(&copy);
                self.ssh_key = None;
                return Err(s::KEY_PASSPHRASE);
            }
        }
        self.ssh_key = Some(copy);
        Ok(())
    }

    /// Something of ours failed (the session's directory).
    fn failed_here(&mut self, ui: &mut dyn Ui, what: &str, why: &str) -> Go {
        let m = Message::new(Chrome::ours(s::SCR_REPOSITORY, &s::problem_title(what)), Clean::text(why, cap::PROBLEM));
        match ui.message(&m) {
            Answer::Ok(()) => Go::Stay,
            a => Go::of(a),
        }
    }

    // ---- The recovery key ----

    fn recovery(&mut self, ui: &mut dyn Ui) -> Go {
        let Some(t) = self.target() else { return Go::Back };
        let mut text = o(s::RECOVERY_TEXT);
        if let Some(n) = self.recovery_note.take() {
            text = Clean::text(&n, cap::PROBLEM).join("\n\n", &text);
        }
        let mut w = Words::new(Chrome::ours(s::SCR_REPOSITORY, s::RECOVERY_TITLE), text, o(s::RECOVERY_PLAIN));
        w.after = o(s::RECOVERY_AFTER);
        let words = match ui.words(&w) {
            Answer::Ok(x) => x,
            a => return Go::of(a),
        };
        let out_path = self.session.path("recovery-password");
        sys::wipe_file(&out_path);
        let Some(mut cmd) = self.holt_cmd(&HoltCmd::RecoveryWords { out: &out_path }) else { return Go::Back };
        cmd.stdin = Some(words);
        let out = match self.run_job(ui, s::SCR_REPOSITORY, s::RECOVERY_TITLE, o(s::RECOVERY_CHECKING), cmd) {
            Ok(x) => x,
            Err(g) => return g,
        };
        let version = self.version.clone();
        let doc = match document(&out, "bko-holt-recovery").and_then(|v| same_version(v, 1, version.as_deref())) {
            Ok(v) => v,
            Err(why) => {
                sys::wipe_file(&out_path);
                self.recovery_note = Some(s::holt_says(&why));
                return Go::Stay;
            }
        };
        let ok = doc.get_bool("ok") == Some(true) && doc.get_bool("written") == Some(true) && out.code == Some(0);
        if !ok {
            sys::wipe_file(&out_path);
            self.recovery_note = Some(recovery_problem(&doc));
            return Go::Stay;
        }
        if let Some(p) = self.password.take() {
            sys::wipe_file(&p);
        }
        self.password = Some(out_path);
        self.secrets_wiped = false;
        self.open(ui, &t)
    }

    // ---- Which machine? ----

    fn which(&mut self, ui: &mut dyn Ui) -> Go {
        if self.store.is_some() {
            return self.which_store(ui);
        }
        let hosts = hostnames(&self.snaps);
        let names: Vec<Clean> = hosts.iter().map(|(h, _)| Clean::line(h, cap::HOSTNAME)).collect();
        let w = names.iter().map(Clean::width).max().unwrap_or(0) + 3;
        let items: Vec<Clean> = hosts
            .iter()
            .zip(&names)
            .map(|((h, n), c)| {
                let newest = self.snaps.iter().find(|x| &x.hostname == h).map(|x| Zone::Offset.show(x.time, x.offset)).unwrap_or_default();
                let padded = c.join(&" ".repeat(w - c.width()), &Clean::default());
                o(&s::which_row(padded.as_str(), *n, &newest))
            })
            .collect();
        let mut r = Radio::new(Chrome::ours(s::SCR_MACHINE, s::WHICH_TITLE), o(&s::which_text(hosts.len())), items, None);
        r.none = o(s::WHICH_PICK_FIRST);
        match ui.radio(&r) {
            Answer::Ok(i) => match hosts.get(i) {
                Some((h, _)) => {
                    self.host = Some(h.clone());
                    Go::To(Step::Snapshot)
                }
                None => Go::Stay,
            },
            a => Go::of(a),
        }
    }

    /// Which machine? for a store: the machines whose backups the
    /// password opened, by their hostnames (an old stick's backups carry
    /// the stick's own, so README.txt's is the one to show).
    fn which_store(&mut self, ui: &mut dyn Ui) -> Go {
        let Some(st) = self.store.clone() else { return Go::Back };
        let names: Vec<Clean> = self.opened.iter().map(|(j, _, _)| st.machines.get(*j).map(scan::Found::name).unwrap_or_default()).collect();
        // The machines whose backups couldn't be read: after them, each
        // with why, never chosen (audit 2026-12-23 F13).  One column for
        // both lists' names.
        let failed: Vec<(Clean, &str, &str)> = self.store_failed.iter().map(|(j, code, words)| (st.machines.get(*j).map(scan::Found::name).unwrap_or_default(), *code, *words)).collect();
        let w = names.iter().chain(failed.iter().map(|(c, _, _)| c)).map(Clean::width).max().unwrap_or(0) + 3;
        let items: Vec<Clean> = self
            .opened
            .iter()
            .zip(&names)
            .map(|((_, snaps, _), c)| {
                let newest = snaps.first().map(|x| Zone::Offset.show(x.time, x.offset)).unwrap_or_default();
                let padded = c.join(&" ".repeat(w - c.width()), &Clean::default());
                o(&s::which_row(padded.as_str(), snaps.len(), &newest))
            })
            .collect();
        let mut items = items;
        let mut blocked = Vec::new();
        let mut after = Vec::new();
        for (c, code, words) in &failed {
            let padded = c.join(&" ".repeat(w - c.width()), &Clean::default());
            blocked.push((items.len(), o(&s::which_failed_why(c.as_str(), words, code))));
            items.push(o(&s::which_failed_row(padded.as_str(), code)));
            after.push(s::which_failed_line(c.as_str(), words, code));
        }
        let text = if failed.is_empty() {
            s::which_store_text(self.opened.len())
        } else {
            let names: Vec<&str> = failed.iter().map(|(c, _, _)| c.as_str()).collect();
            if self.opened.is_empty() {
                s::which_store_none_text(self.store_wrong, &names)
            } else {
                s::which_store_failed_text(self.opened.len(), &names)
            }
        };
        let mut r = Radio::new(Chrome::ours(s::SCR_MACHINE, s::WHICH_TITLE), o(&text), items, None);
        r.none = o(s::WHICH_PICK_FIRST);
        r.blocked = blocked;
        r.after = Clean::text(&after.join("\n"), cap::PROBLEM);
        match ui.radio(&r) {
            Answer::Ok(i) if i < self.opened.len() => {
                self.take_opened(i);
                Go::To(Step::Snapshot)
            }
            Answer::Ok(_) => Go::Stay,
            a => Go::of(a),
        }
    }

    // ---- 4. Snapshot ----

    fn snapshot(&mut self, ui: &mut dyn Ui) -> Go {
        let (name, host, zone) = match self.chosen() {
            Some(m) => (m.name(), m.hostname.clone(), self.zone_of(m)),
            // A store's machine: its own repository, every backup in it.
            None => (self.host.as_deref().map_or_else(|| o("this machine"), |h| Clean::line(h, cap::HOSTNAME)), self.host.clone().filter(|_| self.store.is_none()), Zone::Offset),
        };
        let list: Vec<Snap> = self.snaps.iter().filter(|x| host.as_ref().is_none_or(|h| &x.hostname == h)).cloned().collect();
        if list.is_empty() {
            let mut m = Message::new(Chrome::ours(s::SCR_SNAPSHOT, s::NO_SNAPSHOTS_TITLE), o(&s::no_snapshots(name.as_str())));
            m.buttons = vec![Button::back(), Button::shell()];
            return match ui.message(&m) {
                Answer::Ok(()) => Go::Back,
                a => Go::of(a),
            };
        }
        let times: Vec<String> = list.iter().map(|x| zone.show(x.time, x.offset)).collect();
        let tw = times.iter().map(String::len).max().unwrap_or(0).max(21) + 4;
        // The newest unchecked: a first row that chooses nothing takes the
        // focus, so Enter alone restores no backup whose check failed
        // (holt-json.md's open question 28, the user's design).
        let none_row = usize::from(list.first().is_some_and(Snap::unchecked));
        let mut items: Vec<Clean> = Vec::with_capacity(list.len() + none_row);
        if none_row == 1 {
            items.push(o(s::NONE_ROW));
        }
        items.extend(list.iter().zip(&times).enumerate().map(|(i, (x, t))| {
            let size = x.bytes.map(crate::demo::size).unwrap_or_default();
            // An unchecked backup says so before all else (open question
            // 22), then one that lacks something, the newest too.
            let tag = if x.unchecked() {
                s::UNCHECKED.to_string()
            } else if let Some(m) = x.mark() {
                m.to_string()
            } else if i == 0 {
                s::NEWEST.to_string()
            } else {
                x.tags.join(",")
            };
            let tag = Clean::line(&tag, 12);
            o(&format!("{t:<tw$}{size:>7}   {:<13}", tag.as_str())).join("", &x.short_id())
        }));
        let mut r = Radio::new(Chrome::ours(s::SCR_SNAPSHOT, s::SNAPSHOT_TITLE), o(&s::snapshots_of(name.as_str())), items, Some(0));
        if none_row == 1 {
            r.blocked = vec![(0, o(s::NONE_ROW_WHY))];
        }
        // A snapshot of no one path (none, or several that bko-stick-backup
        // didn't merge): load can't tell where its system is in its tree.
        r.blocked.extend(list.iter().enumerate().filter(|(_, x)| x.path.is_none()).map(|(i, _)| (i + none_row, o(s::SNAPSHOT_NO_PATH))));
        let mut after = match &zone {
            Zone::Rule { name: Some(z), rule, .. } => {
                let (std, dst) = rule.names();
                s::zone_named(name.as_str(), Clean::line(z, 64).as_str(), &std, dst.as_deref())
            }
            Zone::Rule { rule, .. } => {
                let (std, dst) = rule.names();
                s::zone_rule(name.as_str(), &std, dst.as_deref())
            }
            _ => s::zone_offsets(name.as_str()),
        };
        after.push_str(if none_row == 1 { s::NEWEST_UNCHECKED } else { s::NEWEST_USUAL });
        if list.iter().any(Snap::unchecked) {
            after.push('\n');
            after.push_str(s::UNCHECKED_AFTER);
        }
        if list.iter().any(|x| !x.unchecked() && x.mark().is_some()) {
            after.push('\n');
            after.push_str(s::MARKED_AFTER);
        }
        if self.unread > 0 {
            after.push('\n');
            after.push_str(&s::some_unread(self.unread));
        }
        r.after = Clean::text(&after, cap::PROBLEM);
        match ui.radio(&r) {
            // The row that chooses nothing: the Ui said why; stay.
            Answer::Ok(i) => match i.checked_sub(none_row).and_then(|j| list.get(j)) {
                // A blocked row (no one path): the Ui said why; stay.
                Some(x) if x.path.is_none() => Go::Stay,
                Some(x) => {
                    if self.snap.as_ref() != Some(&x.id) {
                        // What it lacks, said and agreed to before any
                        // disk is chosen; once for the backup in use.
                        let gaps = x.gaps();
                        if !gaps.is_empty() {
                            let text = s::gaps_text(&zone.show(x.time, x.offset), &gaps);
                            let mut q = Question::new(Chrome::ours(s::SCR_SNAPSHOT, s::GAPS_TITLE), Clean::text(&text, cap::PROBLEM));
                            q.yes = o(s::BTN_USE_BACKUP);
                            q.no = o(s::BTN_CHOOSE_ANOTHER);
                            q.no_first = true;
                            q.esc_no = true;
                            match ui.yes_no(&q) {
                                Answer::Ok(true) => {}
                                Answer::Ok(false) | Answer::Back => return Go::Stay,
                                a => return Go::of(a),
                            }
                        }
                        self.forget_disks();
                    }
                    self.snap = Some(x.id.clone());
                    Go::To(Step::Disks)
                }
                None => Go::Stay,
            },
            a => Go::of(a),
        }
    }

    // ---- The Keyboard screen ----

    /// Load a layout with the system's own tools.
    pub(crate) fn set_layout(&mut self, x: &Xkb) -> Result<(), String> {
        let (Some(ck), Some(lk)) = (self.sys.which(keyboard::CKBCOMP), self.sys.which(keyboard::LOADKEYS)) else {
            return Err("ckbcomp or loadkeys isn't here".to_string());
        };
        let mut c = Cmd::new(&ck, keyboard::ckbcomp_args(x).into_iter().map(Into::into).collect());
        c.stdout_max = 2 * 1024 * 1024;
        c.timeout_ms = 20_000;
        let out = wait(self.sys.start(c), &mut *self.sys);
        if out.code != Some(0) || out.stdout.is_empty() {
            return Err(first_line(&out));
        }
        let map = self.session.path("keymap");
        sys::wipe_file(&map);
        if let Err(e) = write_new(&map, &out.stdout) {
            return Err(e.to_string());
        }
        let mut c = Cmd::new(&lk, vec![map.as_os_str().to_owned()]);
        c.timeout_ms = 20_000;
        let out = wait(self.sys.start(c), &mut *self.sys);
        sys::wipe_file(&map);
        if out.code != Some(0) {
            // It may have changed some of the keys before it failed.
            if out.not_started.is_none() {
                self.keyboard.loaded = Xkb::unknown();
            }
            return Err(first_line(&out));
        }
        self.keyboard.loaded = x.clone();
        Ok(())
    }

    /// The layout set loaded again, when the console has another: one the
    /// Keyboard screen tried, or part of one.  Err: it couldn't be, and
    /// the layout set is now what the console has (`Xkb::unknown` when
    /// that isn't known).
    fn layout_back(&mut self) -> Result<(), String> {
        let set = self.keyboard.set.clone();
        if self.keyboard.loaded == set {
            return Ok(());
        }
        // Not known, it can't be loaded again: the one tried stays.
        let r = if set == Xkb::unknown() { Ok(()) } else { self.set_layout(&set) };
        if self.keyboard.loaded != set {
            self.keyboard.set = self.keyboard.loaded.clone();
            self.keyboard.from = keyboard::From::Default;
        }
        r
    }

    /// X couldn't be loaded, for WHY: the layout there was is put back.
    fn layout_failed(&mut self, ui: &mut dyn Ui, x: &Xkb, why: String) -> Go {
        let was = self.keyboard.set.clone();
        let _ = self.layout_back();
        self.layout_said(ui, x, &was, &why)
    }

    /// X didn't load, for WHY: the keyboard is as it was (WAS), or is set
    /// to another layout now.
    fn layout_said(&self, ui: &mut dyn Ui, x: &Xkb, was: &Xkb, why: &str) -> Go {
        let now = &self.keyboard.set;
        let what = if now == was { s::layout_failed(&x.name()) } else { s::layout_not_back(&x.name(), &now.name()) };
        let text = format!("{what}\n\n{}", Clean::line(why, cap::LOG_LINE).as_str());
        let m = Message::new(Chrome::ours(s::SCR_KEYBOARD, s::LAYOUT_FAILED_TITLE), Clean::text(&text, cap::PROBLEM));
        match ui.message(&m) {
            Answer::Ok(()) => Go::Stay,
            a => Go::of(a),
        }
    }

    /// The layouts, as the Keyboard screen lists them: the one set now,
    /// the machine's own, then the rest.
    pub(crate) fn layout_rows(&self) -> Vec<(Xkb, Option<String>)> {
        let mut v: Vec<(Xkb, Option<String>)> = vec![(self.keyboard.set.clone(), None)];
        v.retain(|(x, _)| *x != Xkb::unknown());
        if let Some(m) = self.chosen() {
            let whose = s::whose(m.name().as_str());
            let mut own: Vec<Xkb> = keyboard::password(m.keyboard.as_ref()).into_iter().collect();
            own.extend(keyboard::canonical(m.keyboard.as_ref()));
            own.extend(keyboard::desktop(m.keyboard.as_ref()));
            for x in own.into_iter().filter(|x| x.row().is_some()) {
                match v.iter_mut().find(|(y, _)| *y == x) {
                    Some(row) => row.1 = Some(whose.clone()),
                    None => v.push((x, Some(whose.clone()))),
                }
            }
        }
        for l in keyboard::LAYOUTS {
            let x = Xkb::of(l);
            if !v.iter().any(|(y, _)| *y == x) {
                v.push((x, None));
            }
        }
        v
    }

    fn keyboard_screen(&mut self, ui: &mut dyn Ui) -> Go {
        let rows = self.layout_rows();
        let items: Vec<Clean> = rows
            .iter()
            .map(|(x, whose)| {
                let tag = match &x.variant {
                    Some(v) => format!("{} {v}", x.layout),
                    None => x.layout.clone(),
                };
                let name = x.row().map(|r| r.name).unwrap_or("");
                o(format!("{tag:<16}{name:<32}{}", whose.as_deref().unwrap_or("")).trim_end())
            })
            .collect();
        let mut r = Radio::new(Chrome::ours(s::SCR_KEYBOARD, s::LAYOUT_TITLE), o(s::LAYOUT_TEXT), items, Some(0));
        r.try_it = Some(o(s::TRY_IT));
        let before = self.keyboard.set.clone();
        let mut tried: Option<Xkb> = None;
        let a = {
            let mut moved = |i: usize| {
                if let Some((x, _)) = rows.get(i) {
                    tried = self.set_layout(x).is_ok().then(|| x.clone());
                }
            };
            ui.radio_live(&r, &mut moved)
        };
        match a {
            Answer::Ok(i) => {
                let Some((x, _)) = rows.get(i) else { return Go::Stay };
                if tried.as_ref() != Some(x) {
                    if let Err(e) = self.set_layout(x) {
                        let x = x.clone();
                        return self.layout_failed(ui, &x, e);
                    }
                }
                if *x != self.keyboard.set {
                    self.keyboard.set = x.clone();
                    self.keyboard.from = keyboard::From::Chosen;
                }
                Go::Stay
            }
            a => {
                // Back and Esc: the layout there was.
                match (a, self.layout_back()) {
                    (Answer::Back, Err(e)) => self.layout_said(ui, &before, &before, &e),
                    (Answer::Back, Ok(())) => Go::Stay,
                    (a, _) => Go::of(a),
                }
            }
        }
    }

    // ---- Raw output ----

    /// What the last program said; None to go on, else where to.
    pub(crate) fn raw_view(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        let mut v = TextView::new(Chrome::ours(s::SCR_REPOSITORY, s::RAW_TITLE), self.raw.clone());
        v.buttons.push(Button::back());
        match ui.view(&v) {
            Answer::Ok(()) | Answer::Back => None,
            a => Some(Go::of(a)),
        }
    }
}

/// A `Ui` that puts a banner on every dialog it passes on: the dry run's
/// (rescue-tui.md, "Dry run": "It says so on every screen"), so no
/// screen can be built without it.
struct Banner<'a> {
    ui: &'a mut dyn Ui,
    text: Clean,
}

impl Banner<'_> {
    fn on<D: Clone>(&self, d: &D, chrome: impl FnOnce(&mut D) -> &mut Chrome) -> D {
        let mut d = d.clone();
        chrome(&mut d).banner = self.text.clone();
        d
    }
}

impl Ui for Banner<'_> {
    fn menu(&mut self, d: &crate::ui::Menu) -> Answer<usize> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.menu(&d)
    }
    fn radio(&mut self, d: &Radio) -> Answer<usize> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.radio(&d)
    }
    fn input(&mut self, d: &Input) -> Answer<String> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.input(&d)
    }
    fn password(&mut self, d: &Password) -> Answer<crate::secret::Secret> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.password(&d)
    }
    fn yes_no(&mut self, d: &Question) -> Answer<bool> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.yes_no(&d)
    }
    fn message(&mut self, d: &Message) -> Answer<()> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.message(&d)
    }
    fn view(&mut self, d: &TextView) -> Answer<()> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.view(&d)
    }
    fn progress(&mut self, d: &Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.progress(&d, tick)
    }
    fn words(&mut self, d: &Words) -> Answer<crate::secret::Secret> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.words(&d)
    }
    fn radio_live(&mut self, d: &Radio, moved: &mut dyn FnMut(usize)) -> Answer<usize> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.radio_live(&d, moved)
    }
    fn full_screen(&self) -> bool {
        self.ui.full_screen()
    }
    fn passphrase(&mut self, d: &crate::ui::Passphrase) -> Answer<Vec<crate::secret::Secret>> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.passphrase(&d)
    }
    fn review(&mut self, d: &crate::ui::Review, typed: &mut Vec<String>) -> Answer<()> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.review(&d, typed)
    }
    fn cycle(&mut self, d: &crate::ui::Cycle) -> Answer<Vec<usize>> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.cycle(&d)
    }
    fn choose(&mut self, d: &crate::ui::Choose) -> Answer<crate::ui::Chosen> {
        let d = self.on(d, |d| &mut d.chrome);
        self.ui.choose(&d)
    }
}

/// A problem's help screen (rescue-screens.md, "Problems and their
/// help"): what happened, why, what to do, the backup-is-safe line.
pub struct Problem {
    pub code: &'static str,
    pub screen: &'static str,
    pub title: String,
    pub what: String,
    pub why: String,
    pub todo: String,
    /// The fixes known and safe, as buttons: never the focus at first.
    pub fixes: Vec<(String, Go)>,
    /// Try again is offered (it reruns the step).
    pub again: bool,
    /// Where Back goes: None, the screen that was showing, again.
    pub back: Option<Go>,
}

impl Problem {
    pub(crate) fn repo(code: Code, t: &Target, what: Option<String>) -> Problem {
        let host = t.place.host.as_deref().map(|h| Clean::line(h, cap::HOSTNAME).as_str().to_string()).unwrap_or_default();
        let url = Clean::line(&t.place.url, cap::LINE).as_str().to_string();
        let name = t.name.as_str();
        let (title, w, why, todo, fixes, again) = match code {
            Code::Unreachable => (
                s::UNREACHABLE_TITLE,
                s::unreachable_what(name, &host),
                s::UNREACHABLE_WHY,
                s::UNREACHABLE_TODO,
                vec![(s::BTN_NETWORK.to_string(), Go::Swap(Step::Network))],
                true,
            ),
            Code::NotFound => (s::NOT_FOUND_TITLE, s::not_found_what(&url), s::NOT_FOUND_WHY, s::NOT_FOUND_TODO, vec![(s::BTN_TYPE_LOCATION.to_string(), Go::To(Step::Location))], false),
            Code::LoginFailed => (s::LOGIN_TITLE, s::login_what(&host), s::LOGIN_WHY, s::LOGIN_TODO, vec![(s::BTN_TYPE_LOCATION.to_string(), Go::To(Step::Location))], false),
            Code::IdMismatch => (
                s::MISMATCH_TITLE,
                s::mismatch_what(name),
                s::MISMATCH_WHY,
                s::MISMATCH_TODO,
                vec![(s::BTN_MACHINE.to_string(), Go::Reset(Step::Machine)), (s::BTN_TYPE_LOCATION.to_string(), Go::To(Step::Location))],
                false,
            ),
            Code::Error | Code::WrongPassword => (s::ERROR_TITLE, s::error_what(name), s::ERROR_WHY, s::ERROR_TODO, Vec::new(), true),
        };
        let mut p = Problem {
            code: code.name(),
            screen: s::SCR_REPOSITORY,
            title: title.to_string(),
            what: what.unwrap_or(w),
            why: why.to_string(),
            todo: todo.to_string(),
            fixes,
            again,
            back: None,
        };
        // A rest-server: rustic-bko says "no repository" of a login it was
        // refused too, so both are said, and the login can be typed again.
        if matches!(code, Code::NotFound | Code::LoginFailed) && t.place.url.starts_with("rest:") {
            match restlogin::login(&t.place.url) {
                Some(l) => {
                    p.why = s::rest_refused_why(Clean::line(&l.user, cap::HOSTNAME).as_str());
                    p.todo = s::REST_REFUSED_TODO.to_string();
                    // Its one fix: no room for < Type a location > too.
                    p.fixes = vec![(s::BTN_LOG_IN_AGAIN.to_string(), Go::To(Step::Login))];
                }
                None => {
                    p.why = s::REST_NO_LOGIN_WHY.to_string();
                    p.todo = s::REST_NO_LOGIN_TODO.to_string();
                }
            }
        }
        p
    }

    /// A command line this bko-holt would refuse, for want of api feature
    /// F (`App::holt_lack`; holt-json.md's open question 50), on SCREEN:
    /// the last guard behind Start's and Repository's, so it names the
    /// feature's flag.  Nothing was run.  No Try again: the stick stays
    /// what it is.  Back goes back.
    pub(crate) fn holt_lacks(screen: &'static str, f: &str) -> Problem {
        Problem {
            code: "holt_lacks",
            screen,
            title: s::HOLT_LACKS_TITLE.to_string(),
            what: s::holt_lacks_what(s::lacks_words(f)),
            why: s::HOLT_LACKS_WHY.to_string(),
            todo: s::HOLT_LACKS_TODO.to_string(),
            fixes: Vec::new(),
            again: false,
            back: Some(Go::Back),
        }
    }

    /// An sftp address with a bko-holt that can't reach one (no `ssh_key`
    /// in its api: holt-json.md's open question 50).  No Try again: the
    /// stick stays what it is.  Back leaves Repository.
    pub(crate) fn holt_no_sftp(t: &Target) -> Problem {
        let url = Clean::line(&t.place.url, cap::LINE).as_str().to_string();
        Problem {
            code: "holt_no_sftp",
            screen: s::SCR_REPOSITORY,
            title: s::HOLT_NO_SFTP_TITLE.to_string(),
            what: s::holt_no_sftp_what(t.name.as_str(), &url),
            why: s::HOLT_NO_SFTP_WHY.to_string(),
            todo: s::HOLT_NO_SFTP_TODO.to_string(),
            fixes: vec![(s::BTN_TYPE_LOCATION.to_string(), Go::To(Step::Location)), (s::BTN_MACHINE.to_string(), Go::Reset(Step::Machine))],
            again: false,
            back: Some(Go::Back),
        }
    }

    /// A rest-server's address with a login, and a bko-holt that can't be
    /// given one (no `repo_file` in its api: bko-backup.md, BB12), as
    /// `holt_no_sftp`.
    pub(crate) fn holt_no_login(t: &Target) -> Problem {
        let url = Clean::line(&t.place.url, cap::LINE).as_str().to_string();
        Problem {
            title: s::HOLT_NO_LOGIN_TITLE.to_string(),
            code: "holt_no_login",
            what: s::holt_no_login_what(t.name.as_str(), &url),
            why: s::HOLT_NO_LOGIN_WHY.to_string(),
            todo: s::HOLT_NO_LOGIN_TODO.to_string(),
            ..Problem::holt_no_sftp(t)
        }
    }

    /// An sftp login's help (`repo_login_failed`), by ssh's words: a key
    /// the server refused gets the "use a key" words and the key-file fix
    /// (keys only: no password form); a key that changed, a key that
    /// couldn't be checked, their own.
    pub(crate) fn login(t: &Target, why: repo::LoginWhy) -> Problem {
        let mut p = Problem::repo(Code::LoginFailed, t, None);
        let Some(sf) = repo::sftp(&t.place.url) else { return p };
        let host = Clean::line(&sf.host, cap::HOSTNAME).as_str().to_string();
        let user = Clean::line(sf.user.as_deref().unwrap_or("root"), cap::HOSTNAME).as_str().to_string();
        let key = (s::BTN_USE_KEY.to_string(), Go::To(Step::Login));
        let (title, what, wy, todo, again) = match why {
            // Log in tries again itself: no room for < Try again > too.
            repo::LoginWhy::Refused => (s::LOGIN_TITLE, s::login_refused_what(&host, &user), s::LOGIN_KEY_WHY, s::LOGIN_KEY_TODO, false),
            repo::LoginWhy::KeyChanged => (s::KEY_CHANGED_TITLE, s::key_changed_what(&host), s::KEY_CHANGED_WHY, s::KEY_CHANGED_TODO, false),
            repo::LoginWhy::KeyUnknown => (s::KEY_UNKNOWN_TITLE, s::key_unknown_what(&host), s::KEY_UNKNOWN_WHY, s::KEY_UNKNOWN_TODO, true),
            repo::LoginWhy::Other => (s::LOGIN_TITLE, p.what.clone(), s::LOGIN_WHY, s::LOGIN_OTHER_TODO, false),
        };
        // As many buttons as fit a row of 80 columns with Raw output's.
        p.fixes = match why {
            repo::LoginWhy::Refused | repo::LoginWhy::Other => vec![key],
            repo::LoginWhy::KeyUnknown => Vec::new(),
            repo::LoginWhy::KeyChanged => p.fixes,
        };
        p.title = title.to_string();
        p.what = what;
        p.why = wy.to_string();
        p.todo = todo.to_string();
        p.again = again;
        p
    }

    pub fn text(&self) -> String {
        format!("{}{}\n\n{}{}\n\n{}{}\n\n{}", s::WHAT_HAPPENED, self.what, s::WHY, self.why, s::TODO, self.todo, s::BACKUP_SAFE)
    }
}

impl App {
    /// A problem's help screen, until the user picks a way on.
    pub(crate) fn problem(&mut self, ui: &mut dyn Ui, mut p: Problem) -> Go {
        // Another machine needs a stick that knows some.
        if self.machines().is_empty() {
            p.fixes.retain(|(_, g)| *g != Go::Reset(Step::Machine));
        }
        // The program's own words, up to PROBLEM of them, and ours after.
        let mut m = Message::new(Chrome::ours(p.screen, &s::problem_title(&p.title)), Clean::text(&p.text(), cap::PROBLEM * 2));
        m.buttons = Vec::new();
        for (i, (label, _)) in p.fixes.iter().enumerate() {
            m.buttons.push(Button::other(label, None, B_FIX + i));
        }
        let first = m.buttons.len();
        if p.again {
            m.buttons.push(Button::other(s::BTN_TRY_AGAIN, None, B_TRY));
        }
        m.buttons.push(Button::shell());
        if self.holt.is_some() {
            m.buttons.push(Button::other(s::BTN_REPORT, Some('r'), B_REPORT));
        }
        if !self.raw.is_empty() {
            m.buttons.push(Button::other(s::BTN_RAW, Some('o'), B_RAW));
        }
        m.buttons.push(Button::back());
        // A fix is never the default: the focus starts after them.
        m.focus = first;
        loop {
            match ui.message(&m) {
                Answer::Button(B_TRY) => return Go::Stay,
                Answer::Button(B_REPORT) => {
                    if let Some(g) = self.report(ui) {
                        return g;
                    }
                }
                Answer::Button(B_RAW) => {
                    if let Some(g) = self.raw_view(ui) {
                        return g;
                    }
                }
                Answer::Button(n) if n >= B_FIX && n - B_FIX < p.fixes.len() => {
                    let g = p.fixes.swap_remove(n - B_FIX).1;
                    if g == Go::Reset(Step::Machine) || g == Go::To(Step::Location) {
                        self.forget_repository();
                    }
                    return g;
                }
                // Back: the screen that was showing, again, unless the
                // problem says where.
                Answer::Back => return p.back.take().unwrap_or(Go::Stay),
                Answer::Ok(()) | Answer::Button(_) => return Go::Stay,
                a => return Go::of(a),
            }
        }
    }
}

/// Why the store's machine J's backups couldn't be read, for Which
/// machine?: bko's name for it and its words, the run's timeout, else
/// CODE's (WORDS when given).
fn store_why(j: usize, code: Code, out: &Output, words: Option<&'static str>) -> (usize, &'static str, &'static str) {
    if out.timed_out {
        return (j, "timeout", s::STORE_TIMED_OUT);
    }
    let w = words.unwrap_or(match code {
        Code::Unreachable => s::STORE_UNREACHABLE,
        Code::NotFound => s::STORE_NOT_FOUND,
        Code::LoginFailed => s::STORE_LOGIN,
        Code::IdMismatch | Code::Error | Code::WrongPassword => s::STORE_ERROR,
    });
    (j, code.name(), w)
}

/// A machine's state, in words.
fn state_words(m: &stick::Machine) -> &'static str {
    match m.state.as_str() {
        "ok" if m.repo_url.is_none() && m.drive.is_none() => s::STATE_NO_REPO,
        "ok" if m.hostname.is_some() => s::STATE_BAD_REPO,
        "ok" => s::STATE_OTHER,
        "checksum_bad" => s::STATE_CHECKSUM_BAD,
        "checksum_missing" => s::STATE_CHECKSUM_MISSING,
        "schema_unknown" => s::STATE_SCHEMA_UNKNOWN,
        "unreadable" => s::STATE_UNREADABLE,
        _ => s::STATE_OTHER,
    }
}

/// The hostnames in a snapshot list, newest first, with their counts.
pub fn hostnames(snaps: &[Snap]) -> Vec<(String, usize)> {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    let mut order: Vec<&str> = Vec::new();
    for x in snaps {
        if !count.contains_key(x.hostname.as_str()) {
            order.push(&x.hostname);
        }
        *count.entry(&x.hostname).or_default() += 1;
    }
    order.into_iter().map(|h| (h.to_string(), count[h])).collect()
}

/// A run's standard error, a line each, cleaned, for Raw output.
pub(crate) fn raw_lines(x: &Output) -> Vec<Clean> {
    let mut v: Vec<Clean> = x.stderr_text().lines().rev().take(3000).map(|l| Clean::line(l, cap::LOG_LINE)).collect();
    v.reverse();
    if let Some(n) = &x.not_started {
        v.push(Clean::line(n, cap::LOG_LINE));
    }
    if x.timed_out {
        v.push(o("(it took too long, and was stopped)"));
    }
    v
}

fn first_line(x: &Output) -> String {
    x.not_started.clone().unwrap_or_else(|| x.stderr_text().lines().find(|l| !l.trim().is_empty()).unwrap_or("it failed").to_string())
}

/// Wait for a short job, polling.
pub(crate) fn wait(mut j: Box<dyn sys::Job>, sys: &mut dyn Sys) -> Output {
    loop {
        if let Some(x) = j.poll() {
            return x;
        }
        sys.sleep_ms(20);
    }
}

/// A new 0600 file holding `b`.
pub(crate) fn write_new(path: &Path, b: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(b)?;
    f.sync_all()
}

/// A bko-holt document from a run's standard output: the format asked
/// for, or a `bko-holt-error` (its text), or why it isn't one.
pub(crate) fn document(x: &Output, format: &str) -> Result<Value, String> {
    if let Some(n) = &x.not_started {
        return Err(format!("it couldn't be started: {n}"));
    }
    if x.timed_out {
        return Err("it took too long, and was stopped".to_string());
    }
    if x.too_big {
        return Err("its answer was too big".to_string());
    }
    let text = std::str::from_utf8(&x.stdout).map_err(|_| "its answer isn't UTF-8".to_string())?;
    let v = json::parse(text.trim()).map_err(|_| match x.code {
        Some(c) => format!("its answer isn't JSON (exit {c})"),
        None => "its answer isn't JSON".to_string(),
    })?;
    match v.get_str("format") {
        Some(f) if f == format => Ok(v),
        Some("bko-holt-error") => Err(Clean::line(v.get_str("text").unwrap_or("an error"), cap::PROBLEM).as_str().to_string()),
        _ => Err(format!("its answer isn't a {format} document")),
    }
}

/// A document of `schema`, written by the bko-holt the api document
/// named (holt-json.md, "Versions and schemas").
pub(crate) fn same_version(v: Value, schema: u64, version: Option<&str>) -> Result<Value, String> {
    if v.get_u64("schema") != Some(schema) {
        return Err(format!("a document of schema {:?}, not {schema}", v.get("schema").map(Value::compact)));
    }
    match (version, v.get_str("version")) {
        (Some(want), Some(got)) if want != got => Err(format!("written by bko-holt {}, not {want}", Clean::line(got, 32).as_str())),
        _ => Ok(v),
    }
}

/// What the api document says of the bko-holt this runs.
#[derive(Debug, PartialEq)]
pub(crate) struct Api {
    pub version: String,
    pub run_dir: Option<PathBuf>,
    /// It writes `bko-holt-snapshot-layout` (open question 15: without
    /// it, the stick's copy is the layout, as before).
    pub snapshot_layouts: bool,
    /// Its `features` list `fit_per_disk`: `--fit SRC=PCT|fill` (RT10n).
    pub fit_per_disk: bool,
    /// Its `features` list `fit_fill_lv`: `--fit SRC=fill-lv` (open
    /// question 37).
    pub fit_fill_lv: bool,
    /// Its `features` list `layouts_since` (open question 32).
    pub holt_since: bool,
    /// It takes `--ssh-key` and an sftp repository (`SSH_KEY_FEATURES`).
    /// `--only-disk` and, in a run that may write, `--wipe-secret` are
    /// needed by every restore: without them `api` refuses.
    pub ssh_key: bool,
    /// It takes `--repo-file` (`REPO_FILE_FEATURES`).
    pub repo_file: bool,
}

/// `--version --json`: its version, its RUN_DIR and what of the later
/// steps it has, once it says it speaks what this reads and, in a dry
/// run, that its lock took.
pub(crate) fn api(x: &Output, dry_run: bool) -> Result<Api, String> {
    let v = match document(x, "bko-holt-api") {
        Ok(v) => v,
        // Before RT10 it answered `bko-holt 0.2.6` in text.
        Err(_) if x.code == Some(0) && x.stdout.starts_with(b"bko-holt ") => return Err(s::HOLT_TOO_OLD.to_string()),
        Err(e) => return Err(s::holt_says(&e)),
    };
    if v.get_u64("schema") != Some(API_SCHEMA) {
        return Err(s::HOLT_TOO_OLD.to_string());
    }
    for (doc, schema) in NEEDS {
        let has = v.at(&["documents", doc]).and_then(Value::as_array).is_some_and(|a| a.iter().any(|n| n.as_u64() == Some(*schema)));
        if !has {
            return Err(s::HOLT_TOO_OLD.to_string());
        }
    }
    if dry_run && v.get_bool("no_commit") != Some(true) {
        return Err(s::HOLT_NO_LOCK.to_string());
    }
    let run_dir = v.get_str("run_dir").filter(|d| d.starts_with('/') && !d.split('/').any(|c| c == "..")).map(PathBuf::from);
    let version = v.get_str("version").map(str::to_string).ok_or_else(|| s::holt_says("no version"))?;
    let snapshot_layouts = v.at(&["documents", "snapshot_layout"]).and_then(Value::as_array).is_some_and(|a| a.iter().any(|n| n.as_u64() == Some(layout::SNAP_SCHEMA)));
    let has = |name: &str| v.get("features").and_then(Value::as_array).is_some_and(|a| a.iter().any(|f| f.as_str() == Some(name)));
    let (fit_per_disk, holt_since) = (has(FIT_FEATURE), has(SINCE_FEATURE));
    let fit_fill_lv = fit_per_disk && has(FIT_FILL_LV_FEATURE);
    let any = |names: &[&str]| names.iter().any(|n| has(n));
    // The flags every restore here passes (holt-json.md's open question
    // 50): refused now, before a machine is chosen, not as an unknown
    // argument once the plans begin.  A dry run never passes
    // --wipe-secret.
    if !any(ONLY_DISK_FEATURES) {
        return Err(s::holt_lacks(s::LACKS_ONLY_DISK));
    }
    if !dry_run && !any(WIPE_SECRET_FEATURES) {
        return Err(s::holt_lacks(s::LACKS_WIPE_SECRET));
    }
    let (ssh_key, repo_file) = (any(SSH_KEY_FEATURES), any(REPO_FILE_FEATURES));
    Ok(Api { version, run_dir, snapshot_layouts, fit_per_disk, fit_fill_lv, holt_since, ssh_key, repo_file })
}

/// The recovery document's verdict, in words.
fn recovery_problem(doc: &Value) -> String {
    match doc.get_str("problem") {
        Some("checksum") => s::RECOVERY_SUM.to_string(),
        Some("count") => s::recovery_count(doc.get_u64("words").unwrap_or(0)),
        Some("unknown_words") => {
            let u = doc.arr_at(&["unknown"]);
            let first = u.first();
            let n = first.and_then(|x| x.get_u64("position")).unwrap_or(0);
            let sug: Vec<String> = first
                .map(|x| x.arr_at(&["suggest"]).iter().filter_map(Value::as_str).take(3).map(|w| Clean::line(w, 16).as_str().to_string()).collect())
                .unwrap_or_default();
            s::recovery_unknown(n, &sug.join(", "))
        }
        _ => match doc.get_str("error") {
            Some(e) => s::holt_says(Clean::line(e, cap::LOG_LINE).as_str()),
            None => s::RECOVERY_SUM.to_string(),
        },
    }
}

// ---- The runner ----

/// The signals caught for the whole session, so a Ctrl-C, a Ctrl-\, a
/// hang-up or a SIGTERM still wipes the session's files before it ends the
/// program.  The full screen's `Term` catches SIGHUP and SIGTERM itself as
/// well, and leaves them caught when it drops (`tty::keep_signals_caught`):
/// one that came while a job was being stopped is still pending then.
const SIGS: &[i32] = &[ffi::SIGINT, ffi::SIGQUIT, ffi::SIGHUP, ffi::SIGTERM];

/// Where the session's directory goes: `BKO_RESCUE_RUN_DIR` (for the
/// tests, which don't run as root), else the platform's RAM directory.
pub fn run_base() -> PathBuf {
    match std::env::var("BKO_RESCUE_RUN_DIR") {
        Ok(d) if d.starts_with('/') => PathBuf::from(d),
        _ => PathBuf::from(crate::secret::default_dir()),
    }
}

/// The session's base directory, ready for secrets: on Haiku, whose
/// `/var/run` is on the stick's BFS, a RAM file system bko-rescue mounts
/// there first (`haiku_ram`; holt-json.md, "Secrets" step 1, its open
/// question 1); `BKO_RESCUE_RUN_DIR`'s as it is.  Err: why no secret can
/// be written, so the session isn't started.
pub fn session_base() -> Result<PathBuf, String> {
    let base = run_base();
    if cfg!(target_os = "haiku") && base == Path::new(crate::secret::default_dir()) {
        haiku_ram(&base, &dev_of, &mut mount_now)?;
    }
    Ok(base)
}

/// A path's device, its own (not a link's).
fn dev_of(p: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::symlink_metadata(p).ok().map(|m| m.dev())
}

/// `mount ARGV`, in the small environment: Err with its first line of
/// error when it fails.
fn mount_now(argv: &[String]) -> Result<(), String> {
    let prog = sys::which("mount").unwrap_or_else(|| PathBuf::from("/bin/mount"));
    let out = std::process::Command::new(&prog)
        .args(argv)
        .env_clear()
        .envs(sys::small_env(&[]))
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{} couldn't be started: {e}", prog.display()))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let first = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("no message");
    Err(format!("mount {} failed ({}): {}", argv.join(" "), out.status, Clean::line(first, cap::LOG_LINE).as_str()))
}

/// Haiku's RAM file system on BASE (ui.md's open question 4): BASE made
/// (0700) where it isn't there, then, unless a RAM file system of
/// bko-rescue's is mounted on it already (its mark), `mount -t ramfs
/// BASE` run by RUN; the mount checked to have taken (BASE's device no
/// longer its parent's), made 0700 and marked.  Any failure is Err: no
/// secret goes on the disk's file system.  The mount stays when the
/// session ends; the session's files are wiped as anywhere.
pub(crate) fn haiku_ram(base: &Path, dev: &dyn Fn(&Path) -> Option<u64>, run: &mut dyn FnMut(&[String]) -> Result<(), String>) -> Result<(), String> {
    use crate::secret::{ram_step, ramfs_argv, RamStep, RAMFS_MARK};
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
    let shown = base.display();
    match std::fs::DirBuilder::new().mode(0o700).create(base) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("{shown}: {e}")),
    }
    let parent = base.parent().unwrap_or(Path::new("/"));
    let own = std::fs::symlink_metadata(base).map_err(|e| format!("{shown}: {e}"))?;
    if !own.is_dir() {
        return Err(format!("{shown} is not a directory"));
    }
    let marked = std::fs::symlink_metadata(base.join(RAMFS_MARK)).is_ok_and(|m| m.is_file() && m.uid() == own.uid());
    match ram_step(base, dev(base), dev(parent), marked) {
        RamStep::Ours => Ok(()),
        RamStep::Refuse(why) => Err(why),
        RamStep::Mount => {
            run(&ramfs_argv(base))?;
            if dev(base).is_none() || dev(base) == dev(parent) {
                return Err(format!("mount -t ramfs {shown} ended well, but {shown} is still on the disk's file system"));
            }
            std::fs::set_permissions(base, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("{shown}: {e}"))?;
            std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(base.join(RAMFS_MARK)).map_err(|e| format!("{shown}/{RAMFS_MARK}: {e}"))?;
            Ok(())
        }
    }
}

/// `bko-rescue --save-pending` (pending.rs): the files waiting for the
/// stick saved on it when it is plugged in, without asking; one line each
/// on standard output.  The exit status: 0 when nothing waits or all were
/// saved.
pub fn save_pending_now() -> i32 {
    let base = match session_base() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("bko-rescue: {}: {}", s::NO_RAM_FOR_SECRETS, crate::text::ascii(&e));
            return 1;
        }
    };
    let session = match Session::new(&base) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("bko-rescue: {}: {}: {}", s::SESSION_FAILED, base.display(), crate::text::ascii(&e.to_string()));
            return 1;
        }
    };
    let scratch = session.dir.clone();
    let sys = sys::RealSys::new(base, scratch);
    let wh = Where { os: Os::this(), ssh: false, serial: false };
    let mut app = App::new(Box::new(sys), session, Opts { holt: None, rustic: "rustic-bko".to_string(), dry_run: false }, wh);
    let (lines, code) = app.save_now();
    for l in lines {
        println!("{}", crate::text::ascii(&l));
    }
    code
}

/// `bko-rescue` with no hidden option: the screens, full screen or plain
/// as the profile says.  The exit status.
pub fn run(p: &Profile, f: &Facts, opts: Opts) -> i32 {
    let base = match session_base() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("bko-rescue: {}: {}", s::NO_RAM_FOR_SECRETS, crate::text::ascii(&e));
            return 1;
        }
    };
    let session = match Session::new(&base) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("bko-rescue: {}: {}: {}", s::SESSION_FAILED, base.display(), crate::text::ascii(&e.to_string()));
            return 1;
        }
    };
    let scratch = session.dir.clone();
    let sys = sys::RealSys::new(base, scratch);
    let mut app = App::new(Box::new(sys), session, opts, Where::of(f, p));
    let mut prof = p.clone();
    let mut plain = p.plain.is_some();
    let code;
    catch_all();
    loop {
        let r = if !plain {
            let mut fs = match FullScreen::open(&prof) {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("bko-rescue: {}", crate::text::ascii(&e.to_string()));
                    code = 1;
                    break;
                }
            };
            let r = app.run(&mut fs);
            prof = fs.profile.clone();
            let sig = fs.signal();
            let err = fs.error().map(|e| e.to_string());
            drop(fs);
            catch_all();
            if r == Exit::Quit {
                if let Some(e) = &err {
                    eprintln!("bko-rescue: {}", crate::text::ascii(e));
                }
                // A signal the full screen took: 128 + it.
                code = sig.map_or(if err.is_some() { 1 } else { 0 }, |s| 128 + s);
                break;
            }
            r
        } else {
            let mut pl = Plain::new(StdLine::new(), prof.lines);
            let r = app.run(&mut pl);
            let err = pl.error().is_some();
            drop(pl);
            if r == Exit::Quit {
                // A signal still pending ends it below, by that signal.
                code = i32::from(err);
                break;
            }
            r
        };
        match r {
            Exit::Shell => {
                // None on a terminal that hung up as the screen closed.
                if !ffi::signal_pending() {
                    app.sys.shell();
                }
                // A Ctrl-C or Ctrl-\ typed in the shell was the shell's.
                match ffi::take_signal() {
                    Some(sig) if sig != ffi::SIGINT && sig != ffi::SIGQUIT => {
                        code = 128 + sig;
                        break;
                    }
                    _ => {}
                }
            }
            Exit::Plain => plain = true,
            Exit::Done(c) => {
                code = c;
                break;
            }
            Exit::Quit => unreachable!("handled above"),
        }
    }
    // The scan's mounts but the chosen repository's (a restore left
    // running reads it), then the session's files, wiped here, before a
    // signal ends it.
    app.release_at_end();
    drop(app);
    crate::term::tty::keep_signals_caught(false);
    ffi::default(SIGS);
    ffi::raise_pending();
    code
}

/// The session's signals caught, a password read's `Quiet` included.
fn catch_all() {
    crate::term::tty::keep_signals_caught(true);
    ffi::catch(SIGS);
}
