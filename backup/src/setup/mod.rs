//! `bko-backup setup [--answers FILE] [--new-id]`
//! (docs/design/bko-backup.md, "Setup", build step BB7): what every run follows,
//! asked once (again to change it), over a `SetupHost` as the run's
//! sequence is over a `Host`, so the whole of it runs against a real
//! rustic-bko and a local store without root (`tests/setup_whole.rs`).
//!
//! In order: refused early (not root, not Linux, a container, a system
//! the dump or "Refused in v1" refuses, nothing to start runs with); the
//! bundle found and checked, and where it goes closed to other users; the
//! target asked (before the disks, so the target's file system is never
//! offered to be left out nor its disk to be recorded; one whose own files
//! would otherwise be backed up only when confirmed); the disks recorded
//! and the left-out list; the dry run's checks on the layout as runs will
//! dump it (a token-only LUKS volume refused), and its capture table; the
//! target mounted and the store opened, the install ID chosen; an
//! existing repository opened and judged: adopted when its newest snapshot
//! names this install ID (an empty one only when the person says it is
//! this machine's, or an earlier setup made it; another machine's
//! refused, exit 3); the keyboard as XKB names; the hint; the recovery key
//! asked; the excludes; the recovery words shown and typed back (or
//! written); only then a new repository made (and the machine's folder on
//! a store) and the recovery key added; the LUKS listing; the bundle
//! (written and checked beside the installed one before the target is
//! touched, its rustic-bko the one setup runs) put in place;
//! `/var/lib/backotter/` written as one change; the timer or
//! cron file checked live.  Each answer is checked here, whoever gave it
//! (`ask.rs`).
//!
//! A signal (SIGINT, SIGTERM, SIGHUP) at a prompt ends setup at once,
//! the terminal's echo put back: nothing is written while a prompt waits.
//! Elsewhere it stops setup at the next step that would write, and stops
//! rustic-bko as in a run.  A setup that stops after making a repository
//! says so and leaves `state::SETUP_MADE`, so setup again takes it.
//!
//! The hooks (step 10, BB9): the databases running are said, with an
//! example hook for each PostgreSQL, MySQL or MariaDB server no hook
//! covers (`pg_dumpall` or the dump into `hook::DUMP_DIR`); the hooks are
//! config.json's earlier ones and those the person adds (at a terminal,
//! each asked; an answers file's `hooks`), never an example by itself; a
//! database read live that none covers is warned of, as runs warn.
//!
//! Left to later build steps, said or refused, never silent: a plugged-in
//! stick's `root-<uuid>` folder (open question 18: not looked for, said).
//! The capture table is the one a run would list now.
//!
//! A rest-server's login (BB12): the URL is asked for with the user's name
//! only, then the login's password without echo (an answers file names a
//! file); together they go to rustic-bko in its environment and, with the
//! state, into the 0600 file `rest-url`, nowhere else.

pub mod answers;
pub mod ask;
pub mod disks;
pub mod install;
pub mod offers;
pub mod place_only;
pub mod schedule;

#[cfg(target_os = "linux")]
pub mod live;

use crate::config::{self, Config, Hook, Keep, Keyboard, LeftOut, Room, Target};
use crate::exit::{Exit, Stop};
use crate::hook;
use crate::installid::InstallId;
use crate::program::Program;
use crate::run::bundle;
use crate::run::place::{Kind, Places};
use crate::run::report::{Report, capture_line};
use crate::run::{Host, Paths, Start, Zeroed, decide};
use crate::rustic::{Cache, Dumped, Probe, Repo, Rustic, Snapshot};
use crate::state;
use crate::store::{self, Store};
use crate::system::Capture;
use crate::tree::{self, Setup, others::Facts};
use answers::TargetAnswer;
use ask::{Ask, TargetOffer};
use bko_holt::json::Value;
use disks::{Choice, Role};
use install::Links;
use schedule::Scheduler;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// What setup says of a password hint (rescue-screens.md: two wrong
/// passwords show it to whoever has the stick).
pub const HINT_WARNING: &str = "A password hint, if you want one: bko-rescue shows it after two wrong passwords, so anyone with the stick or a backup can read it. It must not give the password away.";

/// What setup asks of the machine, beyond a run's `Host`.
pub trait SetupHost: Host {
    /// Itself as a run's `Host` (from when the floor was below 1.86, the first Rust with trait upcasting).
    fn host(&mut self) -> &mut dyn Host;
    /// The machine's mounts, fstab, block devices and disks
    /// (tree/others.rs's facts, gathered as a run gathers them).
    ///
    /// # Errors
    ///
    /// They couldn't be read.
    fn facts(&mut self) -> Result<Facts, Stop>;
    /// bko-holt's `needed_by_system` over DISKS (kernel names): each disk
    /// the running system needs, and why.
    fn needed(&self, disks: &[String]) -> Vec<(String, String)>;
    /// The running program's path and bytes (the bundle's bko-backup).
    ///
    /// # Errors
    ///
    /// It can't be read.
    fn running(&self) -> Result<(PathBuf, Vec<u8>), Stop>;
    /// Where the tarball's installed bundle is linked for people to type;
    /// None: no links.
    fn links(&self) -> Option<Links>;
    /// The two folders a bundle may be installed in (run/place.rs).
    fn places(&self) -> Places {
        Places::default()
    }
    /// The type of the file system mounted at P (its mount's root).
    fn fs_type(&self, p: &Path) -> Option<String>;
    /// What starts runs here (Setup step 11).
    ///
    /// # Errors
    ///
    /// Exit 3: neither systemd nor a cron daemon that reads `/etc/cron.d`.
    fn scheduler(&mut self) -> Result<Scheduler, Stop>;
    /// The timer (enabled, started) or the cron file written for EXE,
    /// then checked live; the lines said.  SEED picks a cron file's time;
    /// `STOP_S` is the service's stop timeout (`schedule::stop_timeout_s`).
    ///
    /// # Errors
    ///
    /// Exit 1: it couldn't be written, or isn't live after.
    fn schedule(
        &mut self,
        s: &Scheduler,
        exe: &Path,
        seed: u32,
        stop_s: u64,
    ) -> Result<Vec<String>, Stop>;
    /// When the next run is due, as the scheduler says it (`status`).
    fn next_run(&self) -> Option<String>;
    /// The process that holds the run lock, by its pid (`status`); None:
    /// none does.  Only asked, never taken: a run that starts now isn't
    /// refused by it.
    fn lock_holder(&self) -> Option<i64> {
        None
    }
    /// Four random bytes.
    fn random(&self) -> [u8; 4];
    /// Whether the command NAME is in the hooks' `PATH` (step 10's
    /// examples).
    fn hook_tool(&self, name: &str) -> bool {
        hook::exec::resolve(name).is_ok()
    }
    /// The `postmaster.pid` of the PostgreSQL data folder DATA (step 10's
    /// examples: its port).
    fn postmaster_pid(&self, data: &str) -> Option<String> {
        use std::io::Read;
        let mut t = String::new();
        std::fs::File::open(Path::new(data).join("postmaster.pid"))
            .and_then(|f| f.take(4096).read_to_string(&mut t))
            .ok()?;
        Some(t)
    }
}

/// The command line's choices.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// `--new-id`: a new install ID (a real second machine restored from
    /// another's backup, open question 11).
    pub new_id: bool,
}

/// What setup did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub install_id: InstallId,
    pub repository_id: String,
    /// The person asked for a first run now.
    pub first_run: bool,
}

/// The work folder's files setup makes (secrets in RAM, zeroed after).
const WORK_FILES: [&str; 3] = ["setup-password", "probe-password", "recovery-password"];

/// The file systems a local target may be (Targets: one the kernel
/// mounts read-write).
pub const TARGET_TYPES: &[&str] = &[
    "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "vfat", "msdos", "exfat", "ntfs3",
];

/// Exit 1, CODE, with E's text.
fn failed(code: &'static str, e: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, e.to_string())
}

/// Exit 2, an answer refused: TEXT says why.
fn bad_answer(text: impl Into<String>) -> Stop {
    Stop::new(Exit::Usage, "bad_answers", text)
}

/// Zeroes what P, a secret's file, holds, when it is a plain file.
fn zero_out(p: &Path) {
    if let Ok(m) = p.symlink_metadata()
        && m.is_file()
    {
        crate::run::zero_file(p, m.len());
    }
}

/// `bko-backup setup` over H, its answers from ASK.
///
/// # Errors
///
/// Why setup stopped, its exit code with it; what it wrote before is
/// said (the repository, the bundle), state is written only at the end.
pub fn setup(
    h: &mut dyn SetupHost,
    o: &Options,
    ask: &mut dyn Ask,
    rep: &mut Report,
) -> Result<Done, Stop> {
    // autorewritten
    let mut started = false;
    let done = steps(h, *o, ask, rep, &mut started);
    if started {
        remove_work_files(&h.paths().work);
    }
    match &done {
        Ok(d) => rep.say(&format!(
            "set up: machine {}, repository {}",
            d.install_id, d.repository_id
        )),
        Err(s) => rep.say(&format!("setup stopped: {}", s.text)),
    }
    done
}

/// Removes each of `WORK_FILES` that is in WORK, a plain file zeroed first.
fn remove_work_files(work: &Path) {
    // autorewritten
    for name in WORK_FILES {
        let p = work.join(name);
        if let Ok(m) = p.symlink_metadata() {
            if m.is_file() {
                crate::run::zero_file(&p, m.len());
            }
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// What setup finds from an earlier setup: the install ID and config,
/// and the repository a setup made and didn't finish (`state::SETUP_MADE`).
#[derive(Default)]
struct Previous {
    id: Option<InstallId>,
    config: Option<Config>,
    made: Option<Made>,
    /// The thin LVs runs read live since one stopped at their pool's
    /// ceiling (`state::LVM_LIVE`): setup removes the file.
    lvm_live: Vec<state::HeldLv>,
}

/// Where setup's bundle comes from.
enum Origin {
    /// An unpacked tarball's, to be installed.
    Tarball(install::Source),
    /// The package's, used where it is.
    Package(install::Staged),
}

/// `state::SETUP_MADE`'s.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Made {
    install_id: InstallId,
    repository_id: String,
    /// The recovery key was added to it.
    recovery_key: bool,
    /// Setup made it.  False: it was there before, and only its recovery
    /// key is setup's, so setup again judges it as any other.
    made: bool,
}

/// M as `state::SETUP_MADE` holds it.
fn made_json(m: &Made) -> String {
    bko_holt::json::Obj::new()
        .set("install_id", m.install_id.as_str())
        .set("repository_id", m.repository_id.as_str())
        .set("recovery_key", m.recovery_key)
        .set("made", m.made)
        .build()
        .pretty()
}

/// What T, `state::SETUP_MADE`'s text, says; None: it doesn't parse.
fn parse_made(t: &str) -> Option<Made> {
    // autoreviewed: original kept
    let v = bko_holt::json::parse(t).ok()?;
    Some(Made {
        install_id: InstallId::parse(v.get_str("install_id")?).ok()?,
        repository_id: v
            .get_str("repository_id")
            .filter(|r| crate::rustic::parse::is_id(r))?
            .to_string(),
        recovery_key: matches!(v.get("recovery_key"), Some(Value::Bool(true))),
        // (An earlier version's, which has no `made`, wrote only those.)
        made: !matches!(v.get("made"), Some(Value::Bool(false))),
    })
}

/// What an earlier setup left in DIR, the state directory (none there:
/// nothing).  A file that doesn't parse is said and passed over, but an
/// install ID that doesn't stops setup.
fn previous(dir: &Path, rep: &mut Report) -> Result<Previous, Stop> {
    // autorewritten
    let bad = |e: String| Stop::new(Exit::Usage, "bad_state", e);
    if !state::check_dir(dir).map_err(bad)? {
        return Ok(Previous::default());
    }
    let read = |name: &str| state::read_state_file(dir, name).map_err(bad);
    let shown = |name: &str| dir.join(name).display().to_string();

    let id = read(state::INSTALL_ID)?
        .map(|t| InstallId::parse(&t))
        .transpose()
        .map_err(|e| bad(format!("{}: {e}", shown(state::INSTALL_ID))))?;
    let config = read(state::CONFIG)?.and_then(|t| {
        let config = Config::parse(&t);
        if let Err(e) = &config {
            rep.say(&format!(
                "the earlier config.json isn't read ({e}): setup writes a new one"
            ));
        }
        config.ok()
    });
    let made = read(state::SETUP_MADE)?.and_then(|t| {
        let made = parse_made(&t);
        if made.is_none() {
            rep.say(&format!(
                "{} isn't read: setup passes over it",
                shown(state::SETUP_MADE)
            ));
        }
        made
    });
    let lvm_live = read(state::LVM_LIVE)?.map_or_else(Vec::new, |t| {
        state::parse_lvm_live(&t).unwrap_or_else(|e| {
            rep.say(&format!(
                "{} isn't read ({e}): setup removes it",
                shown(state::LVM_LIVE)
            ));
            Vec::new()
        })
    });
    for l in &lvm_live {
        rep.note(format!(
            "LVM {} ({}) has been read live since run {} stopped at its thin pool {}'s ceiling ({}): setup ends that, and the next runs snapshot it again while the pool has room",
            l.lv, l.path, l.run, l.pool, l.why
        ));
    }
    Ok(Previous {
        id,
        config,
        made,
        lvm_live,
    })
}

/// The dump, as runs make it (step 3's request), of the disks ONLY (all
/// of them when empty).
fn dump(h: &mut dyn SetupHost, only: &[String]) -> Result<Value, Stop> {
    // autoreviewed: original kept
    let req = bko_holt::DumpRequest {
        compact: true,
        only: only.to_vec(),
        keyboard_desktop: true,
        no_sizes: true,
        ..Default::default()
    };
    let text = h
        .dump(&req)
        .map_err(|e| decide::dump_stop(e.code, &e.message))?;
    bko_holt::json::parse(&text).map_err(|e| failed("dump_failed", format!("the dump: {e:?}")))
}

/// URL as setup quotes it in a message: any login cut down to its user
/// name (everything between `://` and the last `@`, a password with a raw
/// '/', '?', '#' or '@' in it included).
pub fn url_shown(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let Some((login, after)) = rest.rsplit_once('@') else {
        return url.to_string();
    };
    let user = login.split([':', '/', '?', '#']).next().unwrap_or("");
    format!("{scheme}://{user}@{after}")
}

/// Whether one of DISKS is internal: not removable, on USB or an SD card.
fn on_internal(facts: &Facts, disks: &[String]) -> bool {
    disks
        .iter()
        .filter_map(|d| facts.disks.get(d))
        .any(|d| !(d.removable || d.usb || d.sd))
}

/// Where fstab names file system DEV (its kernel name) to be mounted at
/// boot without `nofail`, so that the boot waits for it.
fn waited_for_at<'a>(facts: &'a Facts, dev: &'a str) -> impl Iterator<Item = &'a String> {
    facts
        .fstab
        .iter()
        .filter(move |e| {
            tree::others::waited_for(e) && facts.resolve.get(&e.spec).is_some_and(|d| d == dev)
        })
        .map(|e| &e.file)
}

/// Where the system mounts file system DEV (its kernel name, on DISKS),
/// or fstab names it to be mounted at boot, when its own contents would
/// otherwise be in the backup (mounted from an internal disk, or named in
/// fstab without `nofail`): as the target they are in none.  None: not so.
fn holds_data(facts: &Facts, dev: &str, disks: &[String]) -> Option<String> {
    // autorewritten
    let is_dev = |name: &str| facts.resolve.get(name).is_some_and(|d| d == dev);
    let own = |at: &str| {
        at.strip_prefix(tree::others::OWN_MOUNTS)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let mut at: Vec<String> = Vec::new();
    if on_internal(facts, disks) {
        for m in &facts.mounts {
            // (A device number 0:N is no block device's.)
            let here = is_dev(&m.source) || (!m.devno.starts_with("0:") && is_dev(&m.devno));
            if here && !own(&m.target) && !at.contains(&m.target) {
                at.push(m.target.clone());
            }
        }
    }
    for file in waited_for_at(facts, dev) {
        let line = format!("fstab's {file}");
        if !at.contains(file) && !at.contains(&line) {
            at.push(line);
        }
    }
    (!at.is_empty()).then(|| at.join(", "))
}

/// The file systems setup offers as a local target: every one with a UUID
/// that isn't on a disk the system needs, each with where it is mounted.
fn target_offers(facts: &Facts, needed: &[(String, String)]) -> Vec<TargetOffer> {
    // autorewritten
    let mut out = Vec::new();
    for (dev, uuid) in &facts.uuid_of {
        let disks = facts.disks_of.get(dev).map_or(&[][..], Vec::as_slice);
        if disks.is_empty() || needed.iter().any(|(n, _)| disks.contains(n)) {
            continue;
        }
        let on: Vec<String> = disks.iter().map(|d| disks::shown(facts, d)).collect();
        let mut mounted: Vec<&str> = facts
            .mounts
            .iter()
            .filter(|m| facts.resolve.get(&m.source) == Some(dev))
            .map(|m| m.target.as_str())
            .filter(|t| !t.starts_with(tree::others::OWN_MOUNTS))
            .collect();
        mounted.dedup();
        let mut shown = format!("{dev}, UUID {uuid}, on {}", on.join(", "));
        if !mounted.is_empty() {
            shown.push_str(", mounted at ");
            shown.push_str(&mounted.join(", "));
        }
        if holds_data(facts, dev, disks).is_some() {
            shown.push_str(": its own files are then in no backup");
        }
        out.push(TargetOffer {
            shown,
            uuid: uuid.clone(),
        });
    }
    out
}

/// The target as asked, checked: a local file system the machine has
/// (its kernel name, its disks), not on a disk the system needs; or a
/// REST URL, a login's without its password.
enum Chosen {
    Local {
        uuid: String,
        dev: String,
        disks: Vec<String>,
        /// `holds_data`'s.
        holds: Option<String>,
        holds_data_ok: bool,
    },
    Rest {
        url: String,
    },
}

/// T as `Chosen`, of the file systems of FACTS and the disks NEEDED.
///
/// # Errors
///
/// Exit 2: no such file system here, or a URL that can't be a target.
/// Exit 3: it is on a disk the system needs.
fn check_target(
    t: &TargetAnswer,
    facts: &Facts,
    needed: &[(String, String)],
) -> Result<Chosen, Stop> {
    // autorewritten
    match t {
        TargetAnswer::Local {
            uuid: typed,
            holds_data_ok,
        } => {
            let Some((dev, uuid)) = facts
                .uuid_of
                .iter()
                .find(|(_, uuid)| uuid.eq_ignore_ascii_case(typed))
            else {
                return Err(bad_answer(format!(
                    "no file system with UUID {typed} here (is the backup drive plugged in, and unlocked if it is encrypted?)"
                )));
            };
            let disks = facts.disks_of.get(dev).cloned().unwrap_or_default();
            if let Some((d, why)) = needed.iter().find(|(n, _)| disks.contains(n)) {
                return Err(Stop::new(
                    Exit::Refused,
                    "target_on_recorded_disk",
                    format!(
                        "the file system with UUID {uuid} is on {}, a disk the system needs ({why}): it would be in its own backup; choose a drive of its own",
                        disks::shown(facts, d)
                    ),
                ));
            }
            Ok(Chosen::Local {
                uuid: uuid.clone(),
                dev: dev.clone(),
                holds: holds_data(facts, dev, &disks),
                holds_data_ok: *holds_data_ok,
                disks,
            })
        }
        TargetAnswer::Rest { url, .. } => {
            // Never the URL as given: a refused one may hold a password.
            config::rest_url_ok(url, false)
                .and_then(|()| config::rescue_opens(url))
                .map_err(|e| bad_answer(format!("{}: {e}", url_shown(url))))?;
            Ok(Chosen::Rest { url: url.clone() })
        }
    }
}

/// The disks recorded (`--only-disk` IDs) and what is left out.
struct Recorded {
    ids: Vec<String>,
    left_out: Vec<LeftOut>,
}

impl Recorded {
    /// Disk D recorded; said when that is by a name that can change.
    fn record(&mut self, d: &disks::Disk, rep: &mut Report) {
        let (id, why) = disks::record_id(d);
        if let Some(w) = why {
            rep.note(w);
        }
        self.ids.push(id);
    }
}

/// A left-out entry of LO that is also on a disk the system needs, among
/// DISKS (a pool, an LV or an md array across both): why it can't be.
fn left_out_needed(lo: &[LeftOut], disks: &[disks::Disk], from: &disks::Disk) -> Option<String> {
    // autoreviewed: original kept
    for l in lo {
        for d in disks.iter().filter(|d| matches!(d.role, Role::Needed(_))) {
            if let Some(f) = d.fss.iter().find(|f| f.id.as_ref() == Some(&l.id)) {
                return Some(format!(
                    "{} is on {} too, which the system needs: it can't be left out; record {}",
                    f.what, d.shown, from.shown
                ));
            }
        }
    }
    None
}

/// Whether file system F, by what names it, is on disk D.
fn is_on(f: &disks::Fs, d: &disks::Disk) -> bool {
    f.id.is_some() && d.fss.iter().any(|x| x.id == f.id)
}

/// A file system of D that is on one of OTHERS too, disks answered the
/// other way (HOW): why D can't be, as load can't make it from some of its
/// disks.
fn on_both(d: &disks::Disk, others: &[&disks::Disk], how: &str) -> Option<String> {
    others.iter().find_map(|o| {
        let f = d.fss.iter().find(|f| is_on(f, o))?;
        Some(format!(
            "{} is on {} too, {how}: record both disks or neither",
            f.what, o.shown
        ))
    })
}

/// Notes what is on D, a removable disk of DISKS.  A file system that is on
/// an internal disk too is said with that one (or by the check of the
/// machine's other disks).
fn note_removable(d: &disks::Disk, disks: &[disks::Disk], rep: &mut Report) {
    // autorewritten
    let inner = |f: &disks::Fs| {
        disks
            .iter()
            .any(|o| o.role != Role::Removable && is_on(f, o))
    };
    for f in d.fss.iter().filter(|f| !inner(f)) {
        rep.note(format!(
            "{} ({} {}) on {} (removable): not in the backup",
            f.what, f.fstype, f.source, d.shown
        ));
    }
}

/// Which of DISKS are recorded: those the system needs; of the other
/// internal ones, those ASK says, the file systems of the rest left out.
/// EARLIER: what config.json leaves out (`leave_out_uncovered` too).
fn choose_disks(
    disks: &[disks::Disk],
    target_disks: &[String],
    earlier: &Setup<'_>,
    ask: &mut dyn Ask,
    rep: &mut Report,
) -> Result<Recorded, Stop> {
    // autorewritten
    let mut rec = Recorded {
        ids: Vec::new(),
        left_out: Vec::new(),
    };
    // The disks asked about: recorded, and with their file systems left out.
    let (mut kept, mut gone): (Vec<&disks::Disk>, Vec<&disks::Disk>) = (Vec::new(), Vec::new());
    for d in disks {
        match &d.role {
            Role::Needed(why) => {
                rep.say(&format!(
                    "recorded: {} (the system needs it: {why})",
                    d.shown
                ));
                rec.record(d, rep);
            }
            Role::Removable => note_removable(d, disks, rep),
            Role::Ask => {
                let left = |f: &disks::Fs| f.id.as_ref().is_some_and(|i| earlier.left_out_id(i));
                let all_left = !d.fss.is_empty() && d.fss.iter().all(left);
                // Asked until the answer can be taken.
                loop {
                    let done = match ask.disk(d, all_left)? {
                        Choice::Record => may_record(d, target_disks, &gone).map(|()| {
                            rep.say(&format!("recorded: {}", d.shown));
                            rec.record(d, rep);
                            kept.push(d);
                        }),
                        Choice::LeaveOut => may_leave_out(d, disks, &kept).map(|(lo, said)| {
                            for l in said {
                                rep.note(l);
                            }
                            rec.left_out.extend(lo);
                            gone.push(d);
                        }),
                    };
                    let Err(refused) = done else { break };
                    if !ask.interactive() {
                        return Err(bad_answer(refused));
                    }
                    ask.show(&refused);
                }
            }
        }
    }
    if rec.ids.is_empty() {
        return Err(Stop::new(
            Exit::Refused,
            "no_disk",
            "no disk to record: the root file system is on none of this machine's disks",
        ));
    }
    Ok(rec)
}

/// Whether disk D can be recorded, with GONE's file systems left out.
fn may_record(
    d: &disks::Disk,
    target_disks: &[String],
    gone: &[&disks::Disk],
) -> Result<(), String> {
    // autorewritten
    if target_disks.contains(&d.name) {
        return Err(format!(
            "{} holds the backup's target: it can't be recorded (it would be in its own backup); leave its file systems out",
            d.shown
        ));
    }
    match on_both(d, gone, "whose file systems are left out") {
        Some(why) => Err(why),
        None => Ok(()),
    }
}

/// D's file systems left out, with KEPT recorded: `disks::leave_out`'s, or
/// why they can't be.
fn may_leave_out(
    d: &disks::Disk,
    disks: &[disks::Disk],
    kept: &[&disks::Disk],
) -> Result<(Vec<LeftOut>, Vec<String>), String> {
    // autorewritten
    let (lo, said) = disks::leave_out(d)?;
    match left_out_needed(&lo, disks, d).or_else(|| on_both(d, kept, "which is recorded")) {
        Some(why) => Err(why),
        None => Ok((lo, said)),
    }
}

/// Asks about each thing on LAYOUT's disks that no backup would have, and
/// adds those left out to `LEFT_OUT`; the first one that stays is
/// `tree::plan`'s to refuse, with the rest.  True: there is one.  What an
/// entry of EARLIER names but no longer covers (`coverage::unlike`) is
/// asked about as if it were new.
fn leave_out_uncovered(
    layout: &Value,
    target_uuid: Option<&str>,
    earlier: &Setup<'_>,
    left_out: &mut Vec<LeftOut>,
    ask: &mut dyn Ask,
) -> Result<bool, Stop> {
    // autorewritten
    let before = Setup {
        left_out: earlier.left_out,
        target_uuid,
    };
    let anew = tree::uncovered(layout, &before)?;
    loop {
        // Judged again after each answer: one entry may cover several things.
        let view = Setup {
            left_out,
            target_uuid,
        };
        let Some(item) = tree::uncovered(layout, &view)?.into_iter().next() else {
            return Ok(false);
        };
        let still = before.left_out_id(&item.id) && !anew.iter().any(|i| i.id == item.id);
        // (One already left out that isn't covered all the same would be
        // asked about for ever.)
        if left_out.iter().any(|l| l.id == item.id) || !ask.leave_out(&item, still)? {
            return Ok(true);
        }
        left_out.push(LeftOut {
            id: item.id,
            path: item.path,
        });
    }
}

/// Whether NOW leaves out what L, an entry of an earlier config.json, names:
/// by the same name, or on LAYOUT's disks by another (a partition formatted
/// since, by its file system's UUID; what it is in, whole).
fn still_left_out(l: &LeftOut, layout: &Value, now: &Setup<'_>) -> bool {
    // autorewritten
    if now.left_out_id(&l.id) {
        return true;
    }
    let was = Setup {
        left_out: std::slice::from_ref(l),
        target_uuid: None,
    };
    let devs = tree::coverage::devices(layout);
    let out = tree::coverage::left_out(&devs, now);
    let mut named = devs
        .iter()
        .filter(|d| was.naming(d).next().is_some())
        .peekable();
    named.peek().is_some() && named.all(|d| out.contains(&d.name))
}

/// The UUID of LAYOUT's root file system, for `root-<uuid>` (open
/// question 18): as bko-stick-backup names a machine it backs up.
fn root_uuid(layout: &Value) -> Option<String> {
    tree::coverage::devices(layout)
        .into_iter()
        .find(|d| d.mounted_at.iter().any(|m| m == "/"))
        .and_then(|d| d.uuid)
        .filter(|u| !u.is_empty() && u.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
}

/// The newest snapshot's system.json, as Run step 1 reads it: of the
/// newest not tagged `bko-damaged`, a `bko-unchecked` one whose system.json
/// is missing or unreadable passed over.  One whose tree is no longer in
/// the index is passed over too, but when nothing else is found the first
/// such is the answer (a `Doc` that can't be read), never "no snapshot":
/// the repository holds snapshots, possibly another machine's.
fn newest_system(r: &Rustic, snaps: &[Snapshot]) -> Result<decide::NewestSystem, Stop> {
    // autorewritten
    use decide::NewestSystem;
    let (damaged, sound): (Vec<&Snapshot>, Vec<&Snapshot>) = snaps
        .iter()
        .rev()
        .partition(|s| s.has_tag(decide::DAMAGED_TAG));
    // The first passed over, and the first whose tree is lost.
    let mut passed = None;
    let mut lost = None;
    for s in sound.into_iter().chain(damaged).take(64) {
        let read = match r.dump(
            &s.id,
            crate::run::SYSTEM_JSON_AT,
            bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX,
        ) {
            Ok(Dumped::NotInTree) => NewestSystem::Missing(s.id.clone()),
            Ok(Dumped::Bytes(b)) => NewestSystem::Doc(
                s.id.clone(),
                String::from_utf8(b)
                    .map_err(|_| "not UTF-8".to_string())
                    .and_then(|t| bko_holt::json::parse(&t).map_err(|e| format!("{e:?}"))),
            ),
            Err(e) if crate::run::parse_lost_from_index(&e) => {
                lost.get_or_insert(&s.id);
                continue;
            }
            Err(e) => return Err(failed("snapshot_read", e)),
        };
        if !decide::passes_over(s, &read) {
            return Ok(read);
        }
        passed.get_or_insert(read);
    }
    Ok(match (passed, lost) {
        (Some(read), _) => read,
        (None, Some(id)) => NewestSystem::Doc(
            id.clone(),
            Err("its tree is no longer in the repository's index".into()),
        ),
        (None, None) => NewestSystem::NoSnapshot,
    })
}

/// The password in the work folder's NAME (0600, in RAM), for rustic-bko;
/// the one an earlier try left there zeroed first (it is often the
/// password but for a letter).
fn password_file(work: &Path, name: &str, pw: &str) -> Result<PathBuf, Stop> {
    let p = work.join(name);
    zero_out(&p);
    state::write_file(work, name, pw.as_bytes()).map_err(|e| failed("work", e))?;
    Ok(p)
}

/// How setup starts its rustic-bko.
struct Driver<'a> {
    /// The bundle's, as checked.
    exe: &'a Program,
    /// The work folder.
    work: &'a Path,
    /// What stops it (`Host::stop_flag`).
    stop: Option<&'static AtomicBool>,
}

impl Driver<'_> {
    /// It on REPO, with the password in `PASSWORD_FILE`, and no cache.
    fn on(&self, password_file: PathBuf, repo: Repo) -> Result<Rustic, Stop> {
        // autorewritten
        let mut r = Rustic::new(
            self.exe.clone(),
            self.work,
            password_file,
            repo,
            Cache::None,
        )
        .map_err(|e| failed("rustic", e))?;
        if let Some(f) = self.stop {
            r.stop_on(f);
        }
        Ok(r)
    }
}

/// A password no one types, for the probe before one is asked: a
/// repository there doesn't take it (wrong password), and none there
/// gives no config.
fn probe_password(h: &dyn SetupHost) -> String {
    let r = h.random();
    format!(
        "bko-backup-probe-{:08x}{:08x}",
        u32::from_le_bytes(r),
        h.now()
    )
}

/// Exit 1 when STOP (SIGTERM, SIGINT or SIGHUP) came while setup worked
/// (at a prompt it ends setup at once: `ask::interrupted_at_prompt`).
fn stopped(stop: Option<&'static AtomicBool>) -> Result<(), Stop> {
    if stop.is_some_and(|f| f.load(Ordering::SeqCst)) {
        return Err(Stop::new(
            Exit::Failed,
            "interrupted",
            "stopped by a signal",
        ));
    }
    Ok(())
}

/// E, with what a setup that made a new repository leaves: the repository,
/// and that setup again takes it (`state::SETUP_MADE`).
fn with_made(mut e: Stop, made: Option<(&str, &str)>) -> Stop {
    if let Some((shown, id)) = made {
        e.text = format!(
            "{}; a new repository was made at {shown} ({id}): setup again takes it as this machine's",
            e.text
        );
    }
    e
}

/// The recovery words file WORDS as checked against where setup is: not
/// in setup's own folder (RUN, a tmpfs gone when setup ends), nor on the
/// target's file system (TOP, a local target's mount; the words would sit
/// in the clear beside the repository they open).
///
/// # Errors
///
/// Exit 2, naming the file.
fn check_words_file(words: &Path, run: Option<&Path>, top: Option<&Path>) -> Result<(), Stop> {
    // autorewritten
    let bad = |why: &str| bad_answer(format!("recovery_words_file {}{why}", words.display()));
    let dir = words.parent().unwrap_or(Path::new("/"));
    let real = std::fs::canonicalize(dir).map_err(|e| bad(&format!(": {}: {e}", dir.display())))?;
    if run.is_some_and(|run| is_under(&real, run)) {
        return Err(bad(
            " is in setup's own folder, which is gone when setup ends: name a file elsewhere",
        ));
    }
    if top.is_some_and(|top| is_on_target(&real, top)) {
        return Err(bad(
            " is on the backup drive: the words would lie in the clear beside the repository they open; name a file elsewhere",
        ));
    }
    Ok(())
}

/// Whether folder REAL, a real path, is BASE or under it.
fn is_under(real: &Path, base: &Path) -> bool {
    std::fs::canonicalize(base).is_ok_and(|b| real.starts_with(b))
}

/// Whether folder REAL, a real path, is on the target mounted at TOP: by
/// the file system's device when TOP is a mount's root, else (a test's
/// folder) by its path.  A btrfs's subvolumes each have a device number of
/// their own, so two folders with the same btrfs UUID are on one drive too.
fn is_on_target(real: &Path, top: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &Path| std::fs::metadata(p).map(|m| m.dev()).ok();
    let mount_root = dev(top).is_some() && top.parent().and_then(dev) != dev(top);
    if mount_root {
        let same_btrfs = || btrfs_uuid(top).is_some_and(|id| btrfs_uuid(real) == Some(id));
        dev(real) == dev(top) || same_btrfs()
    } else {
        is_under(real, top)
    }
}

/// The UUID of the btrfs that folder P is on; None on another file system.
#[cfg(target_os = "linux")]
fn btrfs_uuid(p: &Path) -> Option<String> {
    use std::os::fd::AsRawFd;
    let folder = std::fs::File::open(p).ok()?;
    crate::ns::sys::fs_uuid(folder.as_raw_fd()).ok()
}

#[cfg(not(target_os = "linux"))]
fn btrfs_uuid(_: &Path) -> Option<String> {
    None
}

/// This machine's DMI system UUID and the one the newest snapshot's
/// system.json NEWEST names, when both are known and differ: theirs, then
/// ours.
fn other_dmi(full: &Value, newest: &decide::NewestSystem) -> Option<(String, String)> {
    let decide::NewestSystem::Doc(_, Ok(v)) = newest else {
        return None;
    };
    let known = |v: &Value, at: &[&str]| v.str_at(at).filter(|s| !s.is_empty()).map(String::from);
    let ours = known(full, &["host", "dmi", "product_uuid"])?;
    let theirs = known(v, &["machine", "dmi", "system_uuid"])?;
    (!ours.eq_ignore_ascii_case(&theirs)).then_some((theirs, ours))
}

/// The program that runs, and which of the two bundles it sets up.
struct Running {
    exe: PathBuf,
    /// EXE's own bytes: the bundle's bko-backup has to be this one.
    bytes: Vec<u8>,
    places: Places,
    kind: Kind,
}

impl Running {
    /// Refused as `Places::for_setup` says.
    fn of(h: &dyn SetupHost) -> Result<Self, Stop> {
        // autorewritten
        let (exe, bytes) = h.running()?;
        let places = h.places();
        let kind = places.for_setup(&exe)?;
        Ok(Running {
            exe,
            bytes,
            places,
            kind,
        })
    }

    /// The bundle's folder.
    fn home(&self) -> &Path {
        self.places.folder(self.kind)
    }

    /// ORIGIN's bundle ready to go in place, and its programs, copied as
    /// checked into WORK.
    fn stage(
        &self,
        origin: Origin,
        links: Option<&Links>,
        work: &Path,
    ) -> Result<(install::Staged, bundle::Programs), Stop> {
        // autorewritten
        let staged = match origin {
            Origin::Tarball(src) => install::stage(&src, self.home(), links, &self.bytes)?,
            Origin::Package(staged) => staged,
        };
        let programs = bundle::open(staged.dir(), work)?;
        if self.kind == Kind::Package {
            // (It may have been upgraded since `find_bundle` checked it.)
            bundle::same_round(&programs, &bko_holt::bytes::sha256_hex(&self.bytes))?;
        }
        Ok((staged, programs))
    }
}

/// Whose backups these are.
struct Identity<'a> {
    id: InstallId,
    /// The repository an earlier setup made and didn't finish.
    unfinished: Option<&'a Made>,
    /// ID was made now: a `root-<uuid>` folder on the store may take its
    /// place.
    fresh: bool,
    /// It did.
    from_root: bool,
}

impl Identity<'_> {
    /// Whether the repository named REPOSITORY is the unfinished one, and
    /// is this ID's.
    fn left_unfinished(&self, repository: &str) -> bool {
        self.unfinished
            .is_some_and(|m| m.install_id == self.id && m.repository_id == repository)
    }
}

/// What the machine has, as setup finds it.
struct Inventory {
    /// The dump of all its disks.
    full: Value,
    /// Its mounts, fstab and block devices.
    facts: Facts,
    /// The disks the system needs, and why.
    needed: Vec<(String, String)>,
}

impl Chosen {
    /// A local target's file system UUID.
    fn uuid(&self) -> Option<&str> {
        match self {
            Chosen::Local { uuid, .. } => Some(uuid),
            Chosen::Rest { .. } => None,
        }
    }

    /// The disks a local target is on.
    fn disks(&self) -> &[String] {
        match self {
            Chosen::Local { disks, .. } => disks,
            Chosen::Rest { .. } => &[],
        }
    }

    /// As config.json names it.
    fn to_config(&self) -> Target {
        match self {
            Chosen::Local { uuid, .. } => Target::Local { uuid: uuid.clone() },
            Chosen::Rest { url } => Target::Rest { url: url.clone() },
        }
    }
}

/// A rest-server's login: the URL with the user's name, and the password.
struct Login<'a> {
    url: &'a str,
    pw: ask::Pw,
}

impl Login<'_> {
    fn repo(&self) -> Result<Repo, Stop> {
        Repo::rest_with_password(self.url, self.pw.as_str()).map_err(|e| failed("target", e))
    }
}

/// What runs will back up.
struct Covered {
    recorded: Recorded,
    /// The dump of the recorded disks, as runs make it.
    layout: Value,
    capture: Vec<Capture>,
}

/// Where the repository is, or goes.
enum Place {
    /// Here, if rustic-bko finds one.
    At(Repo),
    /// In a folder for this machine that STORE, on the drive mounted at
    /// TOP, doesn't have: made only with the repository.
    NoFolder { store: Store, top: PathBuf },
}

/// The repository, open.
struct Opened {
    rustic: Rustic,
    id: String,
    /// This setup made it.
    made: bool,
}

impl Opened {
    fn repo(&self) -> &Repo {
        self.rustic.repo()
    }

    /// E, with the repository this setup leaves behind, if it made it.
    fn left_by(&self, e: Stop) -> Stop {
        let shown = self.repo().shown();
        with_made(e, self.made.then_some((&shown, &self.id)))
    }
}

/// Whether there was a repository to take.
enum Found {
    Adopted(Opened),
    /// None: a new one goes here.
    New(Place),
}

/// The passwords typed.
struct Passwords<'a> {
    repository: ask::Pw,
    login: Option<Login<'a>>,
}

/// Setup's steps in the order they run; their numbers are those of the
/// spec's list ("Setup"), which this order leaves where a person would
/// otherwise be asked too late or something written too early.  STARTED is
/// set once the lock and the work folder are this setup's.
fn steps(
    h: &mut dyn SetupHost,
    o: Options,
    ask: &mut dyn Ask,
    rep: &mut Report,
    started: &mut bool,
) -> Result<Done, Stop> {
    // autorewritten
    // 1. Refused early, before anything is written.
    h.start(Start::Setup, &mut |l| rep.say(l))?;
    *started = true;
    let stop = h.stop_flag();
    // One bundle on a machine: which, before anything else.
    let running = Running::of(h)?;
    // A container, among the rest "Refused in v1" names: special::check.
    let sched = h.scheduler()?;
    let paths = h.paths().clone();
    let prev = previous(&paths.state, rep)?;
    let old = prev.config.as_ref();
    rep.say("reading the layout (bko-holt dump)");
    let full = dump(h, &[])?;
    crate::special::check(&full, &h.special())?;
    let mut s = Steps {
        h,
        ask,
        rep,
        stop,
        paths: &paths,
    };

    // 2. The bundle: found, checked, and where it goes closed to others,
    // now; installed once the repository is judged.  The package's is
    // where it stays.
    let origin = s.find_bundle(&running)?;
    let links = s.h.links();
    // (The package has links of its own.)
    let link_in = links.as_ref().filter(|_| running.kind == Kind::Local);
    let mut identity = s.identify(&prev, o.new_id)?;

    // 4 (asked first). The target, and a rest-server's login.
    let inv = s.take_inventory(full)?;
    let chosen = s.choose_target(&inv, &identity.id)?;
    let mut login = s.ask_login(&chosen)?;

    // 3. What is backed up.
    let covered = s.cover(&inv, &chosen, old.map_or(&[], |c| &c.left_out))?;

    // 2. The bundle written beside the installed one and checked: setup
    // runs its rustic-bko, a copy as checked here; it goes in place once the
    // repository is judged and made (dropped before then: removed).
    let (staged, programs) = running.stage(origin, link_in, &paths.work)?;
    // (Of its own: its copy is removed before bko-holt's.)
    let rustic_exe = programs.rustic;
    let driver = Driver {
        exe: &rustic_exe,
        work: &paths.work,
        stop,
    };

    // 4. The target reached, the store opened.
    let layout = &covered.layout;
    let (top, mut place) = s.reach(&inv, &chosen, login.as_ref(), layout, &mut identity)?;
    s.rep.say(&format!("install ID {}", identity.id));

    // 5. The password, and an existing repository opened and judged, before
    // anything else is asked; a new one is made only once every question is
    // answered and the recovery words are written down.
    let there = s.find_repository(&driver, &mut place, &mut login)?;
    let (found, pw) = match place {
        Place::At(repo) if there => {
            let (opened, pw) = s.adopt(&driver, &repo, &identity, &inv.full)?;
            (Found::Adopted(opened), pw)
        }
        place => (Found::New(place), s.ask.new_password()?),
    };
    let passwords = Passwords {
        repository: pw,
        login,
    };
    // 6. The keyboard the password was typed on.
    let keyboard = s.ask_keyboard(&inv.full)?;
    // 7. The hint.
    let hint = s.ask_hint(&passwords)?;
    // 8 (asked). A recovery key; setup's earlier one on this repository
    // makes another one no longer the default.
    let had_key = matches!(&found, Found::Adopted(r) if prev.gave_key(&r.id));
    let make_key = s.ask_recovery(had_key, top.as_deref())?;
    // 9. Excludes.
    let excludes = s.ask_excludes(old.map_or(&[], |c| &c.excludes))?;
    // 8. The recovery words, shown and typed back (or written to their
    // file), before a new repository is made: one that fails here leaves
    // none behind.
    let words = if make_key {
        let words = bko_holt::recovery::generate().map_err(|e| failed("recovery_key", e))?;
        s.ask.words(&words)?;
        Some(words)
    } else {
        None
    };
    // 5, a new repository: made now; then the recovery key added.
    let opened = s.open_with_key(&driver, found, &identity, &passwords, words.as_ref());
    if opened.is_err() {
        s.ask.words_unused();
    }
    let opened = opened?;
    drop(words);
    s.say_other_repository(old, &opened.id);
    // 8. Keys.
    s.say_keys(&opened, had_key, make_key, layout);
    // 10. Hooks.
    let hooks = s.ask_hooks(old.map_or(&[], |c| &c.hooks), &covered, &excludes)?;

    // 11. The state, then what starts runs.
    let config = Config {
        target: chosen.to_config(),
        repository_id: opened.id.clone(),
        disks: covered.recorded.ids,
        left_out: covered.recorded.left_out,
        asked_all: true,
        excludes,
        hooks,
        keyboard_at_setup: Some(keyboard),
        password_hint: hint,
        recovery_key: had_key || make_key,
        keep: old.map_or_else(Keep::default, |c| c.keep),
        room: old.map_or_else(Room::default, |c| c.room),
    };
    let left_by = |e| opened.left_by(e);
    let text = config.to_json().pretty();
    // The config as a run reads it.
    Config::parse(&text).map_err(|e| left_by(failed("config", e)))?;
    // 2. The bundle in place, now that the repository is judged and made.
    s.check_place(&running).map_err(left_by)?;
    for l in staged.commit(link_in).map_err(left_by)? {
        s.rep.say(&l);
    }
    s.write_state(&identity.id, &passwords.repository, opened.repo(), &text)
        .map_err(left_by)?;
    s.finish_state(&prev.lvm_live)?;
    s.start_runs(&running, links.as_ref(), &sched, &config.hooks)?;
    Ok(Done {
        install_id: identity.id,
        repository_id: opened.id,
        first_run: s.ask_first_run()?,
    })
}

impl Previous {
    /// Whether setup gave the repository named ID a recovery key.
    fn gave_key(&self, id: &str) -> bool {
        self.config
            .as_ref()
            .is_some_and(|c| c.repository_id == id && c.recovery_key)
            || self
                .made
                .as_ref()
                .is_some_and(|m| m.repository_id == id && m.recovery_key)
    }
}

/// What each step has to do with: the machine, who answers, and what is
/// told; whether a signal came (`stopped`); and where setup keeps things.
struct Steps<'a> {
    h: &'a mut dyn SetupHost,
    ask: &'a mut dyn Ask,
    rep: &'a mut Report,
    stop: Option<&'static AtomicBool>,
    paths: &'a Paths,
}

/// Step 2 up to the bundle's checks, the install ID, and step 4's questions.
impl Steps<'_> {
    /// Step 2: the bundle to set up, checked as far as it can be before
    /// anything is written.
    fn find_bundle(&mut self, running: &Running) -> Result<Origin, Stop> {
        // autorewritten
        let named = self.ask.bundle();
        let home = running.home();
        if running.kind == Kind::Package {
            let its_own =
                |b: &Path| running.places.kind_of(&b.join(install::BACKUP)) == Some(Kind::Package);
            if let Some(b) = named.filter(|b| !its_own(b)) {
                return Err(bad_answer(format!(
                    "the answers' `bundle` is {}, but this is the package's bko-backup, whose bundle is {}: leave `bundle` out",
                    b.display(),
                    home.display()
                )));
            }
            return Ok(Origin::Package(install::in_place(home, &running.bytes)?));
        }
        let folder = named
            .or_else(|| running.exe.parent().map(Path::to_path_buf))
            .ok_or_else(|| failed("bundle", "the running program has no folder"))?;
        let src = install::find(&folder, install::arch())?;
        install::check_places(home, self.h.links().as_ref())?;
        Ok(Origin::Tarball(src))
    }

    /// The install ID: that of the repository an earlier setup made and
    /// didn't finish; else the earlier one, unless `--new-id`; else one made
    /// now.
    fn identify<'p>(&mut self, prev: &'p Previous, new_id: bool) -> Result<Identity<'p>, Stop> {
        // autorewritten
        let random = || InstallId::new_random().map_err(|e| failed("install_id", e));
        let earlier = prev.id.as_ref();
        let unfinished = prev
            .made
            .as_ref()
            .filter(|m| m.made)
            .filter(|m| new_id || earlier.is_none_or(|id| *id == m.install_id));
        let id = match (earlier, unfinished) {
            (_, Some(m)) if earlier != Some(&m.install_id) => {
                self.rep.note(format!(
                    "install ID {}: that of the repository ({}) an earlier setup made and didn't finish",
                    m.install_id, m.repository_id
                ));
                m.install_id.clone()
            }
            (Some(id), _) if !new_id => {
                self.rep
                    .say(&format!("install ID {id} (setup's earlier one)"));
                id.clone()
            }
            (Some(old), _) => {
                let id = random()?;
                self.rep
                    .note(format!("--new-id: install ID {id} replaces {old}"));
                id
            }
            (None, _) => random()?,
        };
        Ok(Identity {
            id,
            unfinished,
            // (--new-id is a machine that isn't the one backed up.)
            fresh: earlier.is_none() && !new_id && unfinished.is_none(),
            from_root: false,
        })
    }

    /// What the machine has besides FULL, the dump of all its disks.
    fn take_inventory(&mut self, full: Value) -> Result<Inventory, Stop> {
        let facts = self.h.facts()?;
        let all: Vec<String> = facts.disks.keys().cloned().collect();
        let needed = self.h.needed(&all);
        Ok(Inventory {
            full,
            facts,
            needed,
        })
    }

    /// Step 4's question, asked until the target can be one, and until the
    /// person agrees that the target's own files are in no backup.
    fn choose_target(&mut self, inv: &Inventory, id: &InstallId) -> Result<Chosen, Stop> {
        // autorewritten
        let offers = target_offers(&inv.facts, &inv.needed);
        let suggest = format!("/{id}");
        loop {
            let answer = self.ask.target(&offers, &suggest)?;
            let chosen = match check_target(&answer, &inv.facts, &inv.needed) {
                Ok(chosen) => chosen,
                Err(e) if self.ask.interactive() => {
                    self.ask.show(&e.text);
                    continue;
                }
                Err(e) => return Err(e),
            };
            let Chosen::Local {
                holds: Some(at),
                holds_data_ok: false,
                ..
            } = &chosen
            else {
                return Ok(chosen);
            };
            if !self.ask.interactive() {
                return Err(bad_answer(format!(
                    "the target's file system is {at}: its own files would be in no backup; target.holds_data_ok true takes it all the same"
                )));
            }
            if self.ask.confirm(&format!(
                "That file system is {at}: as the backup's target, its own files are in no backup. Take it all the same?"
            ))? {
                return Ok(chosen);
            }
        }
    }

    /// A rest-server's login: its password, asked for apart from the URL.
    fn ask_login<'c>(&mut self, chosen: &'c Chosen) -> Result<Option<Login<'c>>, Stop> {
        match chosen {
            Chosen::Rest { url } if state::has_login(url) => Ok(Some(Login {
                url,
                pw: self.ask.login_password(url)?,
            })),
            _ => Ok(None),
        }
    }

    /// That the files of a local target the system uses are in no backup.
    fn say_held(&mut self, chosen: &Chosen) {
        if let Chosen::Local {
            holds: Some(at), ..
        } = chosen
        {
            self.rep.note(format!(
                "the target's file system is {at}: its own files are in no backup"
            ));
        }
    }
}

/// Step 3.
impl Steps<'_> {
    /// The disks recorded and what is left out, with the dry run's checks
    /// passed; what a backup captures, shown.  EARLIER: what config.json
    /// leaves out.
    fn cover(
        &mut self,
        inv: &Inventory,
        chosen: &Chosen,
        earlier: &[LeftOut],
    ) -> Result<Covered, Stop> {
        // autorewritten
        let earlier = Setup {
            left_out: earlier,
            target_uuid: None,
        };
        self.say_held(chosen);
        let survey = disks::survey(&inv.facts, &inv.needed, chosen.uuid());
        let mut recorded = choose_disks(&survey, chosen.disks(), &earlier, self.ask, self.rep)?;
        // The dry run's checks, on the layout as runs dump it.
        let layout = dump(self.h, &recorded.ids)?;
        // Decision 11, on the volumes runs will back up.
        let token_only = decide::token_only(&layout);
        if !token_only.is_empty() {
            return Err(decide::token_only_stop(&token_only));
        }
        let layout = tree::blank::marked(layout, &mut |dev| self.h.blank(dev));
        let stays = leave_out_uncovered(
            &layout,
            chosen.uuid(),
            &earlier,
            &mut recorded.left_out,
            self.ask,
        )?;
        let now = Setup {
            left_out: &recorded.left_out,
            target_uuid: chosen.uuid(),
        };
        // A pool or array with a removable disk too, which can't be recorded,
        // is `others`'s to judge: load refuses half of one, and setup only
        // says so.
        let in_part = tree::others::in_part(&tree::coverage::recorded_disks(&layout), &inv.facts);
        let planned = if in_part {
            tree::plan(&layout, &now)
        } else {
            tree::plan_restorable(&layout, &now)
        };
        let plan = planned.map_err(|mut e| {
            if stays && !self.ask.interactive() {
                e.text.push_str(
                    "\n(disks.leave_out in the answers takes the UUID, PARTUUID or ZFS dataset)",
                );
            }
            e
        })?;
        self.ask.disks_done(&survey)?;
        for l in earlier.left_out {
            if !still_left_out(l, &layout, &now) {
                self.rep.note(format!(
                    "config.json left out {}: it is no longer left out",
                    l.shown()
                ));
            }
        }
        for l in &plan.said {
            self.rep.note(l);
        }
        for l in self.h.others(&layout, &now)? {
            self.rep.note(l);
        }
        let capture = self.show_capture(&layout, &plan);
        Ok(Covered {
            recorded,
            layout,
            capture,
        })
    }

    /// The capture table, as a run would list its snapshots now (a listed
    /// file system read live shown as it must come out).
    fn show_capture(&mut self, layout: &Value, plan: &tree::Plan) -> Vec<Capture> {
        // autorewritten
        let facts = self.h.snap_facts(layout, plan);
        let sp = crate::snap::plan(layout, plan, &facts, &Room::default());
        for l in &sp.said {
            self.rep.note(l);
        }
        let capture = crate::snap::capture(&sp, None, &BTreeSet::new());
        self.rep.say("what a backup captures, and how:");
        for c in &capture {
            self.rep
                .say(&format!("  {} ({}): {}", c.path, c.fstype, c.how.as_str()));
        }
        self.rep.say(&capture_line(&capture));
        self.rep.say(&format!(
            "rustic-bko's cache, {}, and the rescue images kept in {} are left out of the backup (the folders kept)",
            self.paths.cache.display(),
            crate::run::IMAGES
        ));
        capture
    }
}

/// Step 4, the target reached.
impl Steps<'_> {
    /// Where a local target is mounted, and the repository's place on the
    /// target.  LAYOUT: the dump of the recorded disks.
    fn reach(
        &mut self,
        inv: &Inventory,
        chosen: &Chosen,
        login: Option<&Login<'_>>,
        layout: &Value,
        identity: &mut Identity<'_>,
    ) -> Result<(Option<PathBuf>, Place), Stop> {
        // autorewritten
        match chosen {
            Chosen::Local {
                uuid, dev, disks, ..
            } => {
                let top = self.mount_drive(uuid, dev)?;
                self.say_drive(inv, uuid, dev, disks);
                let place = self.open_store(&top, layout, identity)?;
                Ok((Some(top), place))
            }
            Chosen::Rest { url } => {
                let repo = match login {
                    Some(login) => login.repo()?,
                    None => Repo::rest(url).map_err(|e| failed("target", e))?,
                };
                Ok((None, Place::At(repo)))
            }
        }
    }

    /// The drive with file system UUID (DEV) mounted: where.
    fn mount_drive(&mut self, uuid: &str, dev: &str) -> Result<PathBuf, Stop> {
        // autorewritten
        let mounted = self.h.mount_target(uuid, false, &mut |l| self.rep.say(l))?;
        let Some(top) = mounted else {
            return Err(Stop::new(
                Exit::Deferred,
                "target_absent",
                format!("the backup drive (file system UUID {uuid}) isn't plugged in"),
            ));
        };
        let fs_type = self.h.fs_type(&top);
        if !fs_type
            .as_deref()
            .is_some_and(|t| TARGET_TYPES.contains(&t))
        {
            return Err(Stop::new(
                Exit::Refused,
                "target_type",
                format!(
                    "the backup drive's file system ({dev}) is {}: one of {} is needed",
                    fs_type.as_deref().unwrap_or("of a type that can't be told"),
                    TARGET_TYPES.join(", ")
                ),
            ));
        }
        Ok(top)
    }

    /// How each backup's system.json names the drive (never by where it is
    /// mounted: BB10's proof, finding 1), and what a restore needs of it.
    fn say_drive(&mut self, inv: &Inventory, uuid: &str, dev: &str, disks: &[String]) {
        // autorewritten
        let drive = crate::system::Drive::new(uuid, self.h.drive_facts(uuid), "");
        self.rep.say(&format!(
            "the backup drive is {}: each backup's system.json names it by these, and the rescue stick finds it by them, read-only, wherever it is plugged in{}",
            drive.words(),
            if drive.luks_uuid.is_some() { " and unlocked" } else { "" }
        ));
        if let Some(luks) = &drive.luks_uuid {
            for l in offers::drive_luks_lines(&inv.full, luks) {
                self.rep.note(l);
            }
        }
        if waited_for_at(&inv.facts, dev).next().is_some() && on_internal(&inv.facts, disks) {
            self.rep.note(format!(
                "the backup drive's fstab line lacks nofail: the restored system would stop at boot waiting for {dev}: add nofail"
            ));
        }
    }

    /// The store on the drive mounted at TOP, and this machine's place in it.
    fn open_store(
        &mut self,
        top: &Path,
        layout: &Value,
        identity: &mut Identity<'_>,
    ) -> Result<Place, Stop> {
        // autorewritten
        let now = bko_holt::report::rfc3339(u64::try_from(self.h.now()).unwrap_or(0));
        let store = Store::open(top, &now).map_err(|e| failed("store", e))?;
        if identity.fresh {
            self.look_for_root_folder(&store, layout, identity)?;
        }
        let folder = store
            .machine_existing(&identity.id)
            .map_err(|e| failed("store", e))?;
        if let Some(folder) = folder {
            return Ok(Place::At(self.repo_in(&folder, &identity.id, top)?));
        }
        self.rep.say(&format!(
            "the store has no folder for {} yet: a new repository goes in it",
            identity.id
        ));
        Ok(Place::NoFolder {
            store,
            top: top.to_path_buf(),
        })
    }

    /// A machine set up for the first time may be one a stick backed up:
    /// its folder on the store is `root-<uuid>` (open question 18), and its
    /// install ID is then that.
    fn look_for_root_folder(
        &mut self,
        store: &Store,
        layout: &Value,
        identity: &mut Identity<'_>,
    ) -> Result<(), Stop> {
        // autorewritten
        if let Some(uuid) = root_uuid(layout) {
            let id =
                InstallId::parse(&format!("root-{uuid}")).map_err(|e| failed("install_id", e))?;
            let folder = store
                .machine_existing(&id)
                .map_err(|e| failed("store", e))?;
            if folder.is_some() {
                self.rep.note(format!(
                    "the store has a folder for this root file system ({id}, a stick backup's): taken as this machine's install ID"
                ));
                identity.id = id;
                identity.from_root = true;
            }
        } else {
            self.rep.say(
                "the root file system has no UUID to look for a stick backup's root-<uuid> folder by",
            );
        }
        self.rep.say("a plugged-in stick's root-<uuid> folder isn't looked for (bko-backup.md's open question 18: not built)");
        Ok(())
    }

    /// The repository's place in FOLDER, this machine's (ID's) on the drive
    /// mounted at TOP.
    fn repo_in(
        &mut self,
        folder: &store::Machine,
        id: &InstallId,
        top: &Path,
    ) -> Result<Repo, Stop> {
        // autorewritten
        self.rep.say(&format!(
            "the repository goes in {} on the backup drive (mounted at {} for now)",
            store::repo_from_top(id),
            top.display()
        ));
        let pinned = self.h.pin(folder).map_err(|e| failed("store", e))?;
        Repo::local(pinned).map_err(|e| failed("store", e))
    }
}

/// Step 5, and step 8's key.
impl Steps<'_> {
    /// Whether there is a repository at PLACE, once rustic-bko is one that
    /// setup can use.  A login typed again is LOGIN, and PLACE's, from then
    /// on.
    fn find_repository(
        &mut self,
        driver: &Driver<'_>,
        place: &mut Place,
        login: &mut Option<Login<'_>>,
    ) -> Result<bool, Stop> {
        // autorewritten
        let pw = probe_password(self.h);
        let pw_file = password_file(driver.work, "probe-password", &pw)?;
        let repo = match place {
            Place::At(repo) => repo.again(),
            // (None to look for: rustic-bko is asked its version only.)
            Place::NoFolder { .. } => {
                Repo::local(driver.work.join("no-repository")).map_err(|e| failed("rustic", e))?
            }
        };
        let mut probe = driver.on(pw_file.clone(), repo)?;
        let version = probe.gate().map_err(|e| failed("rustic_version", e))?;
        self.rep.say(&format!("rustic-bko: {version}"));
        let Place::At(repo) = place else {
            return Ok(false);
        };
        let shown = repo.shown();
        loop {
            match probe.probe() {
                Probe::WrongPassword | Probe::Opens(_) => return Ok(true),
                Probe::NoConfig => {}
                Probe::Unreachable(why) => {
                    return Err(Stop::new(
                        Exit::Deferred,
                        "target_absent",
                        format!("the server at {shown} can't be reached ({why})"),
                    ));
                }
                Probe::Failed(f) => return Err(failed("repository_failed", f)),
            }
            // rustic-bko can't tell a refused login from no repository: a
            // person is asked now, not told by a failed init once every
            // question is answered and the words written down.
            let Some(login) = login else {
                return Ok(false);
            };
            stopped(self.stop)?;
            if !(self.ask.interactive() && self.ask.login_again(&shown)?) {
                self.rep.note(format!(
                    "the server at {shown} has no repository there, or refused the login: a new repository is made there, which fails if it was the login"
                ));
                return Ok(false);
            }
            login.pw = self.ask.login_password(login.url)?;
            *repo = login.repo()?;
            probe = driver.on(pw_file.clone(), repo.again())?;
        }
    }

    /// The repository REPO opened with its password, asked for, and judged
    /// this machine's.
    fn adopt(
        &mut self,
        driver: &Driver<'_>,
        repo: &Repo,
        identity: &Identity<'_>,
        full: &Value,
    ) -> Result<(Opened, ask::Pw), Stop> {
        // autorewritten
        let shown = repo.shown();
        let (rustic, id, pw) = self.open_with_password(driver, repo)?;
        stopped(self.stop)?;
        let snaps = rustic.snapshots().map_err(|e| failed("snapshots", e))?;
        let newest = newest_system(&rustic, &snaps)?;
        decide::install_id_check(&newest, &identity.id)?;
        if identity.from_root {
            if let Some((theirs, ours)) = other_dmi(full, &newest) {
                return Err(Stop::new(
                    Exit::Refused,
                    "another_machine",
                    format!(
                        "the store's folder {} (this root file system's UUID) holds backups of a machine whose DMI system UUID is {theirs}; this one's is {ours}: a copy of that machine (a clone or one VM image)? `bko-backup setup --new-id` gives this one a folder of its own",
                        identity.id
                    ),
                ));
            }
        }
        if newest != decide::NewestSystem::NoSnapshot {
            self.rep.note(format!(
                "adopted the repository at {shown} ({id}): its newest backup is this machine's"
            ));
        } else if identity.left_unfinished(&id) {
            self.rep.note(format!(
                "the empty repository at {shown} ({id}) is the one an earlier setup made and didn't finish: taken"
            ));
        } else if self.ask.adopt_empty(&shown)? {
            self.rep
                .note(format!("adopted the empty repository at {shown} ({id})"));
        } else {
            return Err(Stop::new(
                Exit::Refused,
                "not_adopted",
                format!(
                    "the repository at {shown} has no backup yet and wasn't taken as this machine's: choose another target"
                ),
            ));
        }
        let opened = Opened {
            rustic,
            id,
            made: false,
        };
        Ok((opened, pw))
    }

    /// REPO's password, asked for until it opens it: rustic-bko on it, and
    /// its ID.
    fn open_with_password(
        &mut self,
        driver: &Driver<'_>,
        repo: &Repo,
    ) -> Result<(Rustic, String, ask::Pw), Stop> {
        // autorewritten
        let mut attempt = 0;
        loop {
            let pw = self.ask.password(attempt)?;
            let file = password_file(driver.work, "setup-password", pw.as_str())?;
            let rustic = driver.on(file, repo.again())?;
            match rustic.probe() {
                Probe::WrongPassword => attempt += 1,
                p => {
                    let rest = !matches!(repo, Repo::Local(_));
                    let config = decide::probe_result(p, &repo.shown(), rest)?;
                    return Ok((rustic, config.id, pw));
                }
            }
            stopped(self.stop)?;
        }
    }

    /// The repository to run on: the one found, or a new one; with the
    /// recovery key of WORDS added.
    fn open_with_key(
        &mut self,
        driver: &Driver<'_>,
        found: Found,
        identity: &Identity<'_>,
        passwords: &Passwords<'_>,
        words: Option<&bko_holt::recovery::Words>,
    ) -> Result<Opened, Stop> {
        // autorewritten
        stopped(self.stop)?;
        let opened = match found {
            Found::Adopted(opened) => opened,
            Found::New(place) => self.make_repository(driver, place, &identity.id, passwords)?,
        };
        if let Some(words) = words {
            self.add_key(driver, &opened, identity, words)
                .map_err(|e| opened.left_by(e))?;
        }
        Ok(opened)
    }

    /// A new repository at PLACE.
    fn make_repository(
        &mut self,
        driver: &Driver<'_>,
        place: Place,
        id: &InstallId,
        passwords: &Passwords<'_>,
    ) -> Result<Opened, Stop> {
        // autorewritten
        let repo = match place {
            Place::At(repo) => repo,
            Place::NoFolder { store, top } => {
                let folder = store.machine(id).map_err(|e| failed("store", e))?;
                self.repo_in(&folder, id, &top)?
            }
        };
        let shown = repo.shown();
        let file = password_file(driver.work, "setup-password", passwords.repository.as_str())?;
        let rustic = driver.on(file, repo)?;
        let made = rustic.init().map_err(|e| {
            // rustic-bko's own words name no login (see `find_repository`).
            failed(
                "init_failed",
                if passwords.login.is_some() {
                    format!(
                        "no repository could be made at {shown}: the server may have refused the login; check the user's name and its password, then run setup again ({e})"
                    )
                } else {
                    e.to_string()
                },
            )
        })?;
        // Setup again takes it, should anything below stop this one.
        self.mark(&Made {
            install_id: id.clone(),
            repository_id: made.id.clone(),
            recovery_key: false,
            made: true,
        })
        .map_err(|e| {
            failed(
                "state",
                format!("{e}; a new repository was made at {shown} ({})", made.id),
            )
        })?;
        self.rep
            .say(&format!("made a new repository at {shown} ({})", made.id));
        Ok(Opened {
            rustic,
            id: made.id,
            made: true,
        })
    }

    /// The recovery key of WORDS added to the repository.
    fn add_key(
        &mut self,
        driver: &Driver<'_>,
        opened: &Opened,
        identity: &Identity<'_>,
        words: &bko_holt::recovery::Words,
    ) -> Result<(), Stop> {
        // autorewritten
        add_recovery_key(
            &opened.rustic,
            driver.exe,
            driver.work,
            driver.stop,
            words,
            &opened.id,
            opened.repo(),
            self.rep,
        )?;
        // Setup again knows the key is there, should this one stop.
        let noted = self.mark(&Made {
            install_id: identity.id.clone(),
            repository_id: opened.id.clone(),
            recovery_key: true,
            made: opened.made || identity.left_unfinished(&opened.id),
        });
        if let Err(e) = noted {
            self.rep.note(format!(
                "setup couldn't note that it added a recovery key ({e}): if it stops before its end, the next setup doesn't know of the key and offers to make one; this key's 12 words open the repository all the same"
            ));
        }
        Ok(())
    }

    /// `state::SETUP_MADE` written.
    fn mark(&self, made: &Made) -> Result<(), String> {
        state::write_file(
            &self.paths.state,
            state::SETUP_MADE,
            made_json(made).as_bytes(),
        )
    }
}

/// Steps 6 to 10: the rest of the questions.
impl Steps<'_> {
    /// Step 6: the keyboard the password was typed on; FULL: the dump of all
    /// the disks.
    fn ask_keyboard(&mut self, full: &Value) -> Result<Keyboard, Stop> {
        let keyboard = self.ask.keyboard(&offers::keyboards(full))?;
        self.rep.say(&format!(
            "the password's keyboard: {}",
            offers::keyboard_shown(&keyboard)
        ));
        Ok(keyboard)
    }

    /// Step 7: the hint, asked until it gives neither password away.
    fn ask_hint(&mut self, passwords: &Passwords<'_>) -> Result<Option<String>, Stop> {
        // autorewritten
        loop {
            let typed = self.ask.hint()?;
            let mut hint = check_hint(typed.as_deref(), passwords.repository.as_str());
            if let Some(login) = &passwords.login {
                hint = hint.and_then(|h| check_hint(h.as_deref(), login.pw.as_str()));
            }
            match hint {
                Ok(hint) => {
                    if hint.is_some() {
                        self.rep.say(HINT_WARNING);
                    }
                    return Ok(hint);
                }
                Err(e) if self.ask.interactive() => self.ask.show(&e),
                Err(e) => return Err(bad_answer(e)),
            }
        }
    }

    /// Whether to make a recovery key; the file its words go to checked
    /// (TOP: where a local target is mounted).
    fn ask_recovery(&mut self, had_key: bool, top: Option<&Path>) -> Result<bool, Stop> {
        let make_key = self.ask.recovery(had_key)?;
        if make_key {
            if let Some(file) = self.ask.words_file() {
                check_words_file(&file, self.paths.work.parent(), top)?;
            }
        }
        Ok(make_key)
    }

    /// Step 9: the excludes; KEPT, config.json's, offered again.
    fn ask_excludes(&mut self, kept: &[String]) -> Result<Vec<String>, Stop> {
        // autorewritten
        let excludes = self.ask.excludes(kept)?;
        for e in &excludes {
            config::exclude_ok(e).map_err(bad_answer)?;
            self.rep.note(format!(
                "{e}'s contents are left out: a restore brings the folder back empty"
            ));
        }
        for k in kept.iter().filter(|k| !excludes.contains(k)) {
            self.rep
                .note(format!("config.json's exclude {k} is no longer kept"));
        }
        Ok(excludes)
    }

    /// That runs go to the repository NOW, when OLD, the earlier config.json,
    /// names another.
    fn say_other_repository(&mut self, old: Option<&Config>, now: &str) {
        if let Some(c) = old.filter(|c| c.repository_id != now) {
            self.rep.note(format!(
                "the repository is another than setup's earlier one ({}): runs go to {now} from now on",
                c.repository_id
            ));
        }
    }

    /// What opens the repository besides the password, and what opens the
    /// LUKS volumes of LAYOUT.
    fn say_keys(&mut self, opened: &Opened, had_key: bool, make_key: bool, layout: &Value) {
        // autorewritten
        match (had_key, make_key) {
            (false, true) => {}
            (true, true) => self.rep.note(
                "a new recovery key was added; the earlier one's words open the repository too",
            ),
            (true, false) => self
                .rep
                .say("no new recovery key: the earlier one's words still open the repository"),
            (false, false) if opened.made => self
                .rep
                .note("no recovery key: only the password opens the repository"),
            // An earlier setup may have added one and not have noted it.
            (false, false) => self.rep.note("no recovery key was made: only the password opens the repository, unless an earlier setup showed you 12 words for it, which then still open it"),
        }
        for l in offers::luks_lines(&offers::luks(layout)) {
            self.rep.say(&l);
        }
    }

    /// The databases running, an example for each server no hook covers, the
    /// hooks kept (of KEPT, config.json's) and added: none by setup itself.
    fn ask_hooks(
        &mut self,
        kept: &[Hook],
        covered: &Covered,
        excludes: &[String],
    ) -> Result<Vec<Hook>, Stop> {
        // autorewritten
        let (capture, left_out) = (&covered.capture, &covered.recorded.left_out);
        let dbs = self.h.databases();
        for d in &dbs {
            self.rep.say(&format!(
                "database running: {} ({}, {})",
                d.unit,
                d.kind.as_str(),
                if d.contained {
                    format!("in a container: {} there", d.path)
                } else {
                    d.path.clone()
                }
            ));
        }
        let h = &*self.h;
        let env = hook::ExampleEnv {
            have: &|tool| h.hook_tool(tool),
            postmaster_pid: &|data| h.postmaster_pid(data),
        };
        let (offers, no_offers) = hook::offers(&dbs, kept, &env);
        for why in no_offers {
            self.rep.note(why);
        }
        if !offers.is_empty() && !hook::backed_up(hook::DUMP_DIR, capture, excludes, left_out) {
            self.rep.note(format!(
                "{} isn't backed up on this machine (left out or excluded): the examples' dumps would be in no backup; give them another folder",
                hook::DUMP_DIR
            ));
        }
        let hooks = self.ask.hooks(kept, &offers)?;
        // Without a terminal, the examples for what the hooks still don't
        // cover go in the result (an answers file's `hooks` takes them).
        if !self.ask.interactive() {
            for o in hook::offers(&dbs, &hooks, &env).0 {
                self.rep.note(format!(
                    "an example hook for {} ({}): it dumps every database into {} before each backup; setup adds none by itself (an answers file's hooks):\n{}",
                    o.db.unit,
                    o.db.kind.as_str(),
                    hook::DUMP_DIR,
                    o.hook.to_json().pretty()
                ));
            }
        }
        self.say_hooks(kept, &hooks);
        let covers: Vec<String> = hooks.iter().flat_map(|k| k.covers.clone()).collect();
        for w in hook::warnings(&dbs, capture, &covers, &[], excludes, left_out) {
            self.rep.note(w);
        }
        Ok(hooks)
    }

    /// The HOOKS runs will run, those a run refuses, and those of KEPT,
    /// config.json's, that go.
    fn say_hooks(&mut self, kept: &[Hook], hooks: &[Hook]) {
        // autorewritten
        let command = |argv: Option<&[String]>| argv.map_or("none".to_string(), |a| a.join(" "));
        for k in hooks {
            self.rep.say(&format!(
                "hook {}: pre {}, post {}, covers {} (timeout {} s, on_fail {})",
                k.name,
                command(k.pre.as_deref()),
                command(k.post.as_deref()),
                if k.covers.is_empty() {
                    "nothing".to_string()
                } else {
                    k.covers.join(", ")
                },
                k.timeout_s,
                match k.on_fail {
                    config::OnFail::Fail => "fail",
                    config::OnFail::Warn => "warn",
                }
            ));
        }
        for l in hook::refused(hooks) {
            self.rep.note(format!("{l}; a run stops at it"));
        }
        for k in kept.iter().filter(|k| !hooks.contains(k)) {
            self.rep
                .note(format!("config.json's hook {} is no longer kept", k.name));
        }
        if hooks.is_empty() {
            self.rep.say("no hooks");
        }
    }
}

/// Steps 2 and 11: what setup leaves on the machine.
impl Steps<'_> {
    /// That the bundle may still go in its place.
    fn check_place(&self, running: &Running) -> Result<(), Stop> {
        stopped(self.stop)?;
        // (A package may have come since setup started.)
        running.places.for_setup(&running.exe)?;
        Ok(())
    }

    /// The state as one change: config.json, whose text is CONFIG, last; an
    /// earlier password and REST URL zeroed once replaced.
    fn write_state(
        &self,
        id: &InstallId,
        pw: &ask::Pw,
        repo: &Repo,
        config: &str,
    ) -> Result<(), Stop> {
        // autorewritten
        stopped(self.stop)?;
        let rest_url = repo.rest_url_bytes().map(Zeroed);
        let mut changes = state_changes(
            id,
            pw.as_str().as_bytes(),
            rest_url.as_ref().map(|u| u.as_slice()),
            config,
        );
        let secrets = [state::PASSWORD, state::REST_URL];
        let written = state::replace_all(&self.paths.state, &changes, &secrets);
        for (_, c) in &mut changes {
            if let state::Change::Write(b) = c {
                b.fill(0);
            }
        }
        written.map_err(|e| failed("state", e))
    }

    /// The state read as a run reads it, once the mark of a repository made
    /// and not finished is gone: this one is.  HELD: the LVs that an earlier
    /// `state::LVM_LIVE`, removed with that change, named.
    fn finish_state(&mut self, held: &[state::HeldLv]) -> Result<(), Stop> {
        // autorewritten
        let dir = &self.paths.state;
        if let Err(e) = state::remove_file(dir, state::SETUP_MADE) {
            self.rep.note(format!("{e} (setup again passes over it)"));
        }
        state::load(dir)?;
        self.rep.say(&format!("wrote {}", dir.display()));
        if !held.is_empty() {
            let lvs: Vec<String> = held
                .iter()
                .map(|l| format!("{} ({})", l.lv, l.path))
                .collect();
            self.rep.say(&format!(
                "removed {}: {} snapshotted again from the next run",
                dir.join(state::LVM_LIVE).display(),
                lvs.join(", ")
            ));
        }
        Ok(())
    }

    /// The timer or the cron line: it runs the bundle's own bko-backup, the
    /// file `bundle::verify` checks; the sbin link is for people to type.
    fn start_runs(
        &mut self,
        running: &Running,
        links: Option<&Links>,
        sched: &Scheduler,
        hooks: &[Hook],
    ) -> Result<(), Stop> {
        // autorewritten
        let exe = running.home().join(install::BACKUP);
        if running.kind == Kind::Package {
            if let Some(l) = links.and_then(|l| install::first_on_path(&l.sbin, &exe)) {
                self.rep.note(l);
            }
        }
        let seed = u32::from_le_bytes(self.h.random());
        stopped(self.stop)?;
        let stop_s = schedule::stop_timeout_s(hooks);
        for l in self.h.schedule(sched, &exe, seed, stop_s)? {
            self.rep.say(&l);
        }
        Ok(())
    }

    /// Whether the person wants a first run now.  A signal that came since
    /// the last step is no reason to undo setup, but no first run starts
    /// after it.
    fn ask_first_run(&mut self) -> Result<bool, Stop> {
        if stopped(self.stop).is_err() {
            self.rep.note("a signal came: no first run now");
            return Ok(false);
        }
        self.ask.first_run()
    }
}

/// What setup writes in the state, for `state::replace_all`.  Every name is
/// in it at each setup, an install ID that stays too: only a name that is in
/// it has a copy that an earlier setup left put back or removed.
fn state_changes(
    id: &InstallId,
    pw: &[u8],
    rest_url: Option<&[u8]>,
    config: &str,
) -> [(&'static str, state::Change); 5] {
    // autoreviewed: original kept
    use state::Change::{Remove, Write};
    [
        (state::INSTALL_ID, Write(format!("{id}\n").into_bytes())),
        (state::PASSWORD, Write(pw.to_vec())),
        (
            state::REST_URL,
            rest_url.map_or(Remove, |u| Write(u.to_vec())),
        ),
        // Setup again is the word that a thin pool a run stopped at has room.
        (state::LVM_LIVE, Remove),
        (state::CONFIG, Write(config.as_bytes().to_vec())),
    ]
}

/// A hint as setup keeps it: one line, at most `config::HINT_MAX`
/// bytes, and not the password, nor holding it (any case).
///
/// # Errors
///
/// Why not.
pub fn check_hint(hint: Option<&str>, pw: &str) -> Result<Option<String>, String> {
    // autorewritten
    let Some(kept) = hint.map(str::trim).filter(|h| !h.is_empty()) else {
        return Ok(None);
    };
    if kept.chars().any(char::is_control) {
        return Err("a hint is one line".into());
    }
    config::hint(kept)?;
    // Given away by the whole password in it, or by most of the password
    // (at least half, of one of 4 bytes or more).
    let (hint, pw) = (kept.to_lowercase(), pw.to_lowercase());
    let most = pw.len() >= 4 && hint.len() * 2 >= pw.len();
    if hint.contains(&pw) || (most && pw.contains(&hint)) {
        return Err("the hint gives the password away: anyone with the stick can read it".into());
    }
    Ok(Some(kept.to_string()))
}

/// Setup step 8: the recovery words W's password (already written down,
/// or in their file) a second repository key (`key add`, from a 0600 file
/// in the work folder, zeroed and removed after), then the repository
/// opened with it.
#[allow(
    clippy::too_many_arguments,
    reason = "the driver, the program, the work folder, the stop flag, the words, the repository's ID and place, the report"
)]
fn add_recovery_key(
    r: &Rustic,
    rustic_exe: &Program,
    work: &Path,
    stop: Option<&'static AtomicBool>,
    w: &bko_holt::recovery::Words,
    repository_id: &str,
    repo: &Repo,
    rep: &mut Report,
) -> Result<(), Stop> {
    // autorewritten
    let mut pw = bko_holt::recovery::password(w);
    let written = password_file(work, "recovery-password", &pw);
    bko_holt::recovery::zeroize_string(&mut pw);
    let file = written?;
    let added = (|| {
        r.key_add(&file).map_err(|e| failed("key_add", e))?;
        let driver = Driver {
            exe: rustic_exe,
            work,
            stop,
        };
        match driver.on(file.clone(), repo.again())?.probe() {
            Probe::Opens(c) if c.id == repository_id => Ok(()),
            p => Err(failed(
                "recovery_key",
                format!("the recovery key was added, but doesn't open the repository ({p:?})"),
            )),
        }
    })();
    // (Whatever is there: `zero_out` passes over all but a plain file.)
    if let Ok(m) = file.symlink_metadata() {
        crate::run::zero_file(&file, m.len());
    }
    let _ = std::fs::remove_file(&file);
    added?;
    rep.say("a recovery key was added to the repository: its 12 words open it without the password, and are stored nowhere");
    Ok(())
}

/// `bko-backup setup` on this machine.
///
/// # Errors
///
/// As `setup`; off Linux, refused.
pub fn on_this_machine(answers: Option<&str>, o: &Options, rep: &mut Report) -> Result<Done, Stop> {
    // autoreviewed: original kept
    #[cfg(target_os = "linux")]
    {
        let mut ask: Box<dyn Ask> = match answers {
            Some(f) => Box::new(ask::FromFile::new(answers::Answers::read(Path::new(f))?)),
            None => Box::new(ask::Terminal::open()?),
        };
        let mut h = crate::run::live::System::default();
        setup(&mut h, o, ask.as_mut(), rep)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (answers, o, rep);
        Err(Stop::new(
            Exit::Refused,
            "not_linux",
            "sets up the backup of a running Linux system only",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LeftOutId;
    use crate::run::Paths;
    use crate::{hook, store, tree::tests as layouts};
    use bko_holt::json::parse as json;
    use bko_holt::testutil::{TempDir, executable};
    use std::os::unix::fs::PermissionsExt;

    const NOTHING: Setup<'static> = Setup {
        left_out: &[],
        target_uuid: None,
    };
    const ID: &str = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0";
    /// The stand-in rustic-bko's repository.
    const REPO: &str = "5555555555555555555555555555555555555555555555555555555555555555";

    fn install_id(last: u8) -> InstallId {
        InstallId::parse(&format!("{}{last}", &ID[..35])).unwrap()
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    fn chmod(p: &Path, mode: u32) {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// A file at P for its owner alone, in a folder as closed; a second name
    /// of it, which still shows it once P is another file or gone.
    fn secret(p: &Path, text: &str) -> PathBuf {
        let dir = p.parent().unwrap();
        state::ensure_dir(dir).unwrap();
        std::fs::write(p, text).unwrap();
        chmod(p, 0o600);
        let other = p.with_extension("link");
        std::fs::hard_link(p, &other).unwrap();
        other
    }

    /// What F gives, and the lines it says, in order: `* ` before one that is
    /// noted (`Report::note`: setup's result carries it too).
    fn said<T>(f: impl FnOnce(&mut Report) -> T) -> (T, Vec<String>) {
        // autorewritten
        let t = TempDir::new("bkob-setup-said");
        let log = t.path().join("log");
        let mut rep = Report::default();
        rep.log_to(std::fs::File::create(&log).unwrap(), t.path().into());
        let r = f(&mut rep);
        let lines = read(&log)
            .lines()
            .map(|l| {
                let (_, l) = l.split_once(' ').unwrap();
                let noted = rep.said.iter().any(|n| n.lines().any(|n| n == l));
                format!("{}{l}", if noted { "* " } else { "" })
            })
            .collect();
        (r, lines)
    }

    fn left_out(ids: &[LeftOutId]) -> Vec<LeftOut> {
        ids.iter()
            .map(|id| LeftOut {
                id: id.clone(),
                path: None,
            })
            .collect()
    }

    fn ids(left_out: Vec<LeftOut>) -> Vec<LeftOutId> {
        left_out.into_iter().map(|l| l.id).collect()
    }

    fn uuid(u: &str) -> LeftOutId {
        LeftOutId::Uuid(u.into())
    }

    /// A config.json with the rest-server's URL and REST in it.
    fn config_with(url: &str, rest: &str) -> String {
        format!(
            r#"{{"format": "bko-backup-config", "schema": 1, "disks": ["SA"], "repository_id": "{REPO}",
                "target": {{"kind": "rest", "url": "{url}"}}{rest}}}"#
        )
    }

    fn needed() -> Vec<(String, String)> {
        vec![("vda".into(), "/ is on it".into())]
    }

    // ---- what an earlier setup left ----

    #[test]
    fn made_marks() {
        // autorewritten
        let m = Made {
            install_id: install_id(0),
            repository_id: REPO.into(),
            recovery_key: true,
            made: false,
        };
        let text = made_json(&m);
        assert_eq!(
            json(&text).unwrap(),
            json(&format!(
                r#"{{"install_id": "{ID}", "repository_id": "{REPO}", "recovery_key": true, "made": false}}"#
            ))
            .unwrap()
        );
        assert_eq!(parse_made(&text), Some(m.clone()));
        // An earlier version's, which marked only what it had made.
        let old = format!(r#"{{"install_id": "{ID}", "repository_id": "{REPO}"}}"#);
        let made = Made {
            recovery_key: false,
            made: true,
            ..m
        };
        assert_eq!(parse_made(&old), Some(made));
        for bad in [
            "{".to_string(),
            "{}".into(),
            old.replace(ID, "a b"),
            old.replace(REPO, "555"),
            old.replace("repository_id", "id"),
        ] {
            assert_eq!(parse_made(&bad), None, "{bad}");
        }
    }

    #[test]
    fn what_an_earlier_setup_left() {
        // autorewritten
        let t = TempDir::new("bkob-setup-previous");
        let d = t.path().join("state");
        let look = || said(|rep| previous(&d, rep));
        let (p, lines) = look();
        let p = p.unwrap();
        assert!(p.id.is_none() && p.config.is_none() && p.made.is_none() && p.lvm_live.is_empty());
        assert_eq!(lines, [""; 0]);

        let config = config_with("rest:http://nas/m", r#", "excludes": ["/srv/a"]"#);
        let lvm = r#"{"format": "bko-backup-lvm-live", "schema": 1, "lvs":
            [{"lv": "vg/root", "path": "/", "pool": "vg/pool", "run": "20261201-010203", "why": "95% full"}]}"#;
        let made = format!(r#"{{"install_id": "{ID}", "repository_id": "{REPO}"}}"#);
        for (name, text) in [
            (state::INSTALL_ID, format!("{ID}\n")),
            (state::CONFIG, config),
            (state::SETUP_MADE, made),
            (state::LVM_LIVE, lvm.into()),
        ] {
            state::write_file(&d, name, text.as_bytes()).unwrap();
        }
        let (p, lines) = look();
        let p = p.unwrap();
        assert_eq!(p.id, Some(install_id(0)));
        assert_eq!(p.config.unwrap().excludes, ["/srv/a"]);
        assert_eq!(p.made.unwrap().repository_id, REPO);
        assert_eq!(p.lvm_live[0].lv, "vg/root");
        assert_eq!(
            lines,
            [
                "* LVM vg/root (/) has been read live since run 20261201-010203 stopped at its thin pool vg/pool's ceiling (95% full): setup ends that, and the next runs snapshot it again while the pool has room"
            ]
        );

        // Files that don't parse are said, in turn, and passed over.
        for name in [state::CONFIG, state::SETUP_MADE, state::LVM_LIVE] {
            state::write_file(&d, name, b"{}").unwrap();
        }
        let (p, lines) = look();
        let p = p.unwrap();
        assert!(p.id.is_some() && p.config.is_none() && p.made.is_none() && p.lvm_live.is_empty());
        let at = d.display();
        assert!(lines[0].starts_with("the earlier config.json isn't read ("));
        assert!(lines[0].ends_with("): setup writes a new one"), "{lines:?}");
        assert_eq!(
            lines[1],
            format!("{at}/setup-made isn't read: setup passes over it")
        );
        assert!(lines[2].starts_with(&format!("{at}/lvm-live isn't read (")));
        assert!(lines[2].ends_with("): setup removes it") && lines.len() == 3);

        // An install ID that isn't one, or files others can read: refused.
        let refused = |why: &str| {
            let e = look().0.err().unwrap();
            assert_eq!((e.exit, e.code), (Exit::Usage, "bad_state"));
            assert!(e.text.contains(why), "{e:?}");
        };
        state::write_file(&d, state::INSTALL_ID, b"a b\n").unwrap();
        refused(&format!("{at}/install-id: "));
        state::write_file(&d, state::INSTALL_ID, ID.as_bytes()).unwrap();
        let files = ["config.json", "setup-made", "lvm-live"].map(|name| d.join(name));
        for p in files.iter().chain([&d]) {
            let was = std::fs::metadata(p).unwrap().permissions();
            chmod(p, 0o755);
            refused(&format!("{} is open to other users", p.display()));
            std::fs::set_permissions(p, was).unwrap();
        }
    }

    /// An earlier install ID that a stopped setup left as `install-id.old`
    /// goes at the next setup, though that one keeps the ID: a later setup
    /// that fails doesn't put it over the newer one.
    #[test]
    fn a_left_install_id_goes_at_the_next_setup() {
        // autorewritten
        let t = TempDir::new("bkob-setup-left-id");
        let d = t.path().join("backotter");
        let write = |changes: &[(&str, state::Change)]| {
            state::replace_all(&d, changes, &[state::PASSWORD, state::REST_URL])
        };
        // A setup with a new ID, killed before its password was in place.
        state::write_install_id(&d, &install_id(2)).unwrap();
        for (n, text) in [
            ("install-id.old", format!("{}\n", install_id(1))),
            (state::PASSWORD, "old horse".into()),
            (state::CONFIG, "{}".into()),
            ("config.json.staged", "{}".into()),
        ] {
            state::write_file(&d, n, text.as_bytes()).unwrap();
        }
        // The next reads that ID as the earlier one, and keeps it.
        write(&state_changes(&install_id(2), b"new horse", None, "{}")).unwrap();
        assert!(!d.join("install-id.old").exists());
        // A later one with another ID fails: config.json's place is a folder.
        std::fs::remove_file(d.join(state::CONFIG)).unwrap();
        std::fs::create_dir(d.join(state::CONFIG)).unwrap();
        let e = write(&state_changes(&install_id(3), b"third horse", None, "{}")).unwrap_err();
        assert!(e.contains(state::CONFIG), "{e}");
        assert_eq!(
            read(&d.join(state::INSTALL_ID)),
            format!("{}\n", install_id(2))
        );
        assert_eq!(read(&d.join(state::PASSWORD)), "new horse");
    }

    #[test]
    fn the_state_written() {
        // autorewritten
        use state::Change::{Remove, Write};
        let text = |c: &state::Change| match c {
            Write(b) => Some(String::from_utf8(b.clone()).unwrap()),
            Remove => None,
        };
        for url in [None, Some("rest:http://m:pw@nas/m\n")] {
            let changes = state_changes(&install_id(0), b"horse", url.map(str::as_bytes), "{}");
            // config.json last: with it the rest is good.
            assert_eq!(
                changes.each_ref().map(|(n, c)| (*n, text(c))),
                [
                    ("install-id", Some(format!("{ID}\n"))),
                    ("password", Some("horse".into())),
                    ("rest-url", url.map(str::to_string)),
                    ("lvm-live", None),
                    ("config.json", Some("{}".into())),
                ]
            );
        }
    }

    // ---- the target ----

    #[test]
    fn urls_shown() {
        // autorewritten
        for (url, shown) in [
            ("rest:http://nas:8000/m1", "rest:http://nas:8000/m1"),
            ("rest:https://m@nas/x", "rest:https://m@nas/x"),
            ("rest:https://m:pw@nas/x", "rest:https://m@nas/x"),
            ("rest:https://m:p/w@nas/x", "rest:https://m@nas/x"),
            ("rest:https://m/p?w#@@nas/x", "rest:https://m@nas/x"),
            ("rest:https://m:p://w@nas/x", "rest:https://m@nas/x"),
            ("rest:https://m?pw@nas/x", "rest:https://m@nas/x"),
            ("rest:https://m#pw@nas/x", "rest:https://m@nas/x"),
            ("m:pw@nas", "m:pw@nas"),
        ] {
            assert_eq!(url_shown(url), shown);
        }
    }

    #[test]
    fn targets_offered() {
        // autorewritten
        let mut f = disks::tests::facts();
        // One on two disks, a second mount, and one on no disk.
        f.disks_of
            .insert("vdd1".into(), vec!["vdd".into(), "vde".into()]);
        for _ in 0..2 {
            f.mounts
                .push(disks::tests::mount("/mnt", "ext4", "/dev/sdc1", "8:33"));
        }
        f.uuid_of.insert("nbd0".into(), "u-nbd0".into());
        // (/srv holds data by its mount alone, /data by fstab alone.)
        f.fstab.retain(|e| e.file != "/srv");
        let offers = |f: &Facts, needed: &[&str]| -> Vec<(String, String)> {
            let needed: Vec<_> = needed.iter().map(|d| (d.to_string(), "/".into())).collect();
            let offers = target_offers(f, &needed).into_iter();
            offers.map(|o| (o.uuid, o.shown)).collect()
        };
        let on_vdb = "vdb1, UUID u-vdb1, on vdb (M, 1 GiB, serial SB), mounted at /srv: its own files are then in no backup";
        assert_eq!(
            offers(&f, &["vda"]),
            [
                ("u-sdc1", "sdc1, UUID u-sdc1, on sdc (M, 1 GiB, serial SC), mounted at /media/usb, /mnt"),
                ("u-vdb1", on_vdb),
                ("u-vdb2", "vdb2, UUID u-vdb2, on vdb (M, 1 GiB, serial SB): its own files are then in no backup"),
                ("u-vdd1", "vdd1, UUID u-vdd1, on vdd (M, 1 GiB, serial SD), vde (M, 1 GiB)"),
            ]
            .map(|(u, s)| (u.to_string(), s.to_string()))
        );
        assert_eq!(offers(&f, &["vda", "vde", "sdc"])[0].1, on_vdb);
        assert_eq!(offers(&f, &["vda", "vde", "sdc"]).len(), 2);
    }

    /// Where a target's own files would be backed up from, were it not the
    /// target.
    #[test]
    fn files_in_no_backup() {
        // autorewritten
        use disks::tests::{fstab, mount};
        let mut f = disks::tests::facts();
        let holds = |f: &Facts, dev: &str, disk: &str| holds_data(f, dev, &[disk.to_string()]);
        // (/srv is mounted and in fstab: said once.)
        assert_eq!(holds(&f, "vdb1", "vdb").as_deref(), Some("/srv"));
        assert_eq!(holds(&f, "vdb2", "vdb").as_deref(), Some("fstab's /data"));
        assert_eq!(holds(&f, "vdd1", "vdd"), None);
        // A removable drive's are in no backup anyway, but where fstab has
        // the boot wait for it.
        assert_eq!(holds(&f, "sdc1", "sdc"), None);
        f.fstab.push(fstab("/dev/sdc1", "/usb", "ext4", "nofail"));
        assert_eq!(holds(&f, "sdc1", "sdc"), None);
        for _ in 0..2 {
            f.fstab.push(fstab("/dev/sdc1", "/usb", "ext4", "defaults"));
        }
        assert_eq!(holds(&f, "sdc1", "sdc").as_deref(), Some("fstab's /usb"));
        for (removable, usb, sd) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let d = f.disks.get_mut("vdb").unwrap();
            (d.removable, d.usb, d.sd) = (removable, usb, sd);
            assert_eq!(holds(&f, "vdb1", "vdb").as_deref(), Some("fstab's /srv"));
        }
        // One internal disk of its two is enough.
        let both = ["vdb".to_string(), "vdd".into()];
        assert_eq!(holds_data(&f, "vdb1", &both).as_deref(), Some("/srv"));
        // Setup's own mounts don't count, nor one twice; a mount is known by
        // its device number too, a block device's.
        f.resolve.insert("254:81".into(), "vdd1".into());
        f.resolve.insert("0:81".into(), "vdd1".into());
        for (at, source, devno) in [
            ("/run/bko-backup", "/dev/vdd1", "254:81"),
            ("/run/bko-backup/target", "/dev/vdd1", "254:81"),
            ("/run/bko-backups", "/dev/vdd1", "254:81"),
            ("/a", "/dev/root", "254:81"),
            ("/a", "/dev/root", "254:81"),
            ("/b", "other", "0:81"),
        ] {
            f.mounts.push(mount(at, "ext4", source, devno));
        }
        assert_eq!(
            holds(&f, "vdd1", "vdd").as_deref(),
            Some("/run/bko-backups, /a")
        );
    }

    #[test]
    fn targets_checked() {
        // autorewritten
        let types = "ext2 ext3 ext4 xfs btrfs f2fs vfat msdos exfat ntfs3";
        assert_eq!(TARGET_TYPES.join(" "), types);
        let mut f = disks::tests::facts();
        // (On two disks, the second one the system's.)
        f.disks_of
            .insert("vda2".into(), vec!["vdd".into(), "vda".into()]);
        let local = |u: &str, holds_data_ok| {
            let t = TargetAnswer::Local {
                uuid: u.into(),
                holds_data_ok,
            };
            match check_target(&t, &f, &needed()) {
                Ok(Chosen::Local {
                    uuid,
                    dev,
                    disks,
                    holds,
                    holds_data_ok,
                }) => Ok((uuid, dev, disks, holds, holds_data_ok)),
                Ok(Chosen::Rest { url }) => panic!("{url}"),
                Err(e) => Err((e.exit, e.code, e.text)),
            }
        };
        let chosen = |uuid: &str, dev: &str, disk: &str, holds: Option<&str>, ok| {
            let holds = holds.map(str::to_string);
            Ok((uuid.into(), dev.into(), vec![disk.into()], holds, ok))
        };
        assert_eq!(
            local("U-SDC1", false),
            chosen("u-sdc1", "sdc1", "sdc", None, false)
        );
        assert_eq!(
            local("u-vdb1", true),
            chosen("u-vdb1", "vdb1", "vdb", Some("/srv"), true)
        );
        assert_eq!(
            local("U-vda2", true),
            Err((
                Exit::Refused,
                "target_on_recorded_disk",
                "the file system with UUID u-vda2 is on vda (M, 1 GiB, serial SA), a disk the system needs (/ is on it): it would be in its own backup; choose a drive of its own".into()
            ))
        );
        assert_eq!(
            local("Nope", false),
            Err((
                Exit::Usage,
                "bad_answers",
                "no file system with UUID Nope here (is the backup drive plugged in, and unlocked if it is encrypted?)".into()
            ))
        );
    }

    /// The rest-server addresses setup takes are those bko-rescue opens (a
    /// table the test of its `place` reads too); a config.json with
    /// another is still read, and goes on backing up.
    #[test]
    fn rest_targets_bko_rescue_opens() {
        // autorewritten
        let check = |url: &str| -> Result<String, Stop> {
            let t = TargetAnswer::Rest {
                url: url.into(),
                login_password_file: None,
            };
            match check_target(&t, &disks::tests::facts(), &[])? {
                Chosen::Rest { url } => Ok(url),
                Chosen::Local { .. } => panic!("{url}"),
            }
        };
        let table = read(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../holt/tests/rest-addresses.txt"
        )));
        for l in table.lines().filter(|l| !l.starts_with('#')) {
            let (opens, url) = l.split_once(' ').unwrap();
            let url = url.trim_start();
            let expected = (opens == "yes").then(|| url.to_string());
            assert_eq!(check(url).ok(), expected, "{l}");
            assert!(Config::parse(&config_with(url, "")).is_ok(), "{l}");
        }
        let login = "rest:http://m@nas:8000/m1";
        assert_eq!(check(login).unwrap(), login);
        assert!(check("rest:http://nas:8000/").is_err());
        // A refused URL's password is never in the refusal.
        for pw in [
            "s3cret", "s3/cret", "s3?cret", "s3#cret", "s3\\cret", "s3@cret",
        ] {
            let e = check(&format!("rest:https://m:{pw}@nas/x")).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Usage, "bad_answers"));
            assert!(e.text.starts_with("rest:https://m@nas/x: "), "{pw}: {e:?}");
            assert!(!e.text.contains("s3") && !e.text.contains("cret"), "{e:?}");
        }
    }

    // ---- the disks ----

    /// `choose_disks` for SURVEY with TYPED at the terminal: the IDs
    /// recorded, what is left out, what is said, what is shown.
    fn choose(
        survey: &[disks::Disk],
        target: &str,
        before: &[LeftOutId],
        typed: &str,
    ) -> (Vec<String>, Vec<LeftOutId>, Vec<String>, String) {
        // autorewritten
        let before = left_out(before);
        let earlier = Setup {
            left_out: &before,
            target_uuid: None,
        };
        let ((r, shown), lines) = said(|rep| {
            ask::tests::at_terminal(typed, |t| {
                // (The target is on two disks.)
                choose_disks(survey, &["x".into(), target.into()], &earlier, t, rep)
            })
        });
        let r = r.unwrap();
        (r.ids, ids(r.left_out), lines, shown)
    }

    #[test]
    fn each_disk_recorded_or_left_out() {
        // autorewritten
        let mut f = disks::tests::facts();
        // (The USB drive is no target here: listed, removable.  Its file
        // system has no UUID, nor has vde's: they aren't the same one.)
        f.uuid_of.remove("sdc1");
        f.disks_of.insert("sdc2".into(), vec!["sdc".into()]);
        f.resolve.insert("/dev/sdc2".into(), "sdc2".into());
        f.uuid_of.insert("sdc2".into(), "u-sdc2".into());
        f.mounts
            .push(disks::tests::mount("/usb", "ext4", "/dev/sdc2", "8:34"));
        let survey = disks::survey(&f, &needed(), None);
        // vdb holds the target; vde's file system has no UUID.
        let (recorded, left, lines, shown) = choose(&survey, "vdb", &[], "r\nl\nr\nl\nr\n");
        assert_eq!(recorded, ["SA", "SD", "vde"]);
        assert_eq!(left, [uuid("u-vdb1"), uuid("u-vdb2")]);
        assert_eq!(
            lines,
            [
                "* /media/usb (ext4 /dev/sdc1) on sdc (M, 1 GiB, serial SC) (removable): not in the backup",
                "* /usb (ext4 /dev/sdc2) on sdc (M, 1 GiB, serial SC) (removable): not in the backup",
                "recorded: vda (M, 1 GiB, serial SA) (the system needs it: / is on it)",
                "* /srv (xfs /dev/vdb1) is left out: a restore doesn't bring it back",
                "* /srv's fstab line lacks nofail: the restored system will stop at boot waiting for it: add nofail",
                "* fstab's /data (ext4 UUID=u-vdb2) is left out: a restore doesn't bring it back",
                "* /data's fstab line lacks nofail: the restored system will stop at boot waiting for it: add nofail",
                "recorded: vdd (M, 1 GiB, serial SD)",
                "recorded: vde (M, 1 GiB)",
                "* vde (M, 1 GiB) has no serial: recorded by its kernel name vde, which can change when disks are added or moved (run setup again then)",
            ]
        );
        for why in [
            "vdb (M, 1 GiB, serial SB) holds the backup's target: it can't be recorded (it would be in its own backup); leave its file systems out",
            "/scratch on vde (M, 1 GiB) has no file system UUID to leave it out by: record the disk",
        ] {
            assert_eq!(shown.matches(why).count(), 1, "{shown}");
        }

        // A disk whose every file system is removable is nothing to record.
        let usb = survey.iter().filter(|d| d.name == "sdc").cloned();
        let e = ask::tests::at_terminal("", |t| {
            choose_disks(
                &usb.collect::<Vec<_>>(),
                &[],
                &NOTHING,
                t,
                &mut Report::default(),
            )
        });
        let e = e.0.err().unwrap();
        assert_eq!(
            (e.exit, e.code, e.text.as_str()),
            (
                Exit::Refused,
                "no_disk",
                "no disk to record: the root file system is on none of this machine's disks"
            )
        );
    }

    /// QA 22 and 46: a disk whose every file system config.json leaves out
    /// is offered so again; one with another on it is asked about anew.
    #[test]
    fn disks_left_out_before() {
        // autorewritten
        let mut f = disks::tests::facts();
        let survey = disks::survey(&f, &needed(), Some("u-sdc1"));
        let again = |survey: &[disks::Disk], before: &[LeftOutId], typed: &str| {
            let (recorded, left, _, shown) = choose(survey, "sdc", before, typed);
            (recorded, left, shown.matches("Say r or l.").count())
        };
        let tank = LeftOutId::Dataset("tank".into());
        // vdb (/srv and /data), the pool on vdd; vde's was recorded (it has
        // no UUID, so Enter doesn't leave it out).
        let all = [uuid("U-VDB1"), uuid("u-vdb2"), tank.clone()];
        let left = vec![uuid("u-vdb1"), uuid("u-vdb2"), tank.clone()];
        let vde = vec!["SA".to_string(), "vde".to_string()];
        assert_eq!(again(&survey, &all, "\n\n\nr\n"), (vde, left, 1));
        // /data is new.
        let (recorded, left, n) = again(&survey, &all[..1], "\nr\n\nl\nr\n");
        assert_eq!(recorded, ["SA", "SB", "vde"]);
        assert_eq!((left, n), (vec![tank.clone()], 2));
        // One with nothing on it was never left out.
        let mut empty = survey.clone();
        for d in empty.iter_mut().filter(|d| d.name == "vdd") {
            d.fss.clear();
        }
        assert_eq!(again(&empty, &all[..2], "\n\nr\nr\n").2, 1);
        // The pool by its GUID now: one left out by its name is offered so
        // again, and stays left out; another pool of its name isn't.
        f.pool_guids.insert("tank".into(), "77".into());
        let survey = disks::survey(&f, &needed(), Some("u-sdc1"));
        let pool = |guid: &str| LeftOutId::Pool {
            name: "tank".into(),
            guid: guid.into(),
        };
        let now = left_out(&[pool("77")]);
        let now = Setup {
            left_out: &now,
            target_uuid: None,
        };
        for (before, typed, asked, still) in [
            (tank, "r\n\nr\n", 0, true),
            (pool("77"), "r\n\nr\n", 0, true),
            (pool("78"), "r\n\nl\nr\n", 1, false),
        ] {
            let (_, left, n) = again(&survey, std::slice::from_ref(&before), typed);
            assert_eq!((left, n), (vec![pool("77")], asked), "{before:?}");
            let l = &left_out(&[before])[0];
            assert_eq!(
                still_left_out(l, &json("{}").unwrap(), &now),
                still,
                "{l:?}"
            );
        }
    }

    /// An answers file with REST in it.
    fn answers(rest: &str) -> ask::FromFile {
        let text = format!(
            r#"{{"format": "bko-backup-answers", "schema": 1, "keyboard": "ssh", "recovery_key": false,
                "target": {{"kind": "local", "uuid": "u-sdc1"}}, "password_file": "/pw", "disks": {{{rest}}}}}"#
        );
        ask::FromFile::new(answers::Answers::parse(&text).unwrap())
    }

    /// QA 8: a btrfs on two disks the system doesn't need is asked about
    /// with each, and is recorded on both or left out on both; with one on
    /// USB, what setup says of that disk isn't that the btrfs is in no
    /// backup.
    #[test]
    fn a_file_system_on_two_disks() {
        // autorewritten
        let mut f = disks::tests::facts();
        let raid = vec!["vdb1".to_string(), "vde1".to_string()];
        for d in &raid {
            f.members.insert(d.clone(), raid.clone());
        }
        f.uuid_of.insert("vde1".into(), "u-vdb1".into());
        f.mounts.retain(|m| m.target != "/scratch");
        for m in f.mounts.iter_mut().filter(|m| m.target == "/srv") {
            m.fstype = "btrfs".into();
        }
        let choose = |f: &Facts, rest: &str| {
            let survey = disks::survey(f, &needed(), Some("u-sdc1"));
            let (r, lines) =
                said(|rep| choose_disks(&survey, &[], &NOTHING, &mut answers(rest), rep));
            (r.map(|r| r.ids).map_err(|e| (e.exit, e.text)), lines)
        };
        // (vde holds nothing else; the pool on vdd is left out.)
        let both = [
            (
                r#""record": ["SB", "vde"], "leave_out": ["tank"]"#,
                &["SA", "SB", "vde"][..],
            ),
            (r#""leave_out": ["/srv", "/data", "tank"]"#, &["SA"]),
        ];
        for (rest, recorded) in both {
            assert_eq!(choose(&f, rest).0.unwrap(), recorded);
        }
        for (rest, why) in [
            (
                r#""record": ["SB"], "leave_out": ["/srv", "tank"]"#,
                "/srv is on vdb (M, 1 GiB, serial SB) too, which is recorded: record both disks or neither",
            ),
            (
                r#""record": ["vde"], "leave_out": ["/srv", "/data", "tank"]"#,
                "/srv is on vdb (M, 1 GiB, serial SB) too, whose file systems are left out: record both disks or neither",
            ),
        ] {
            assert_eq!(choose(&f, rest).0, Err((Exit::Usage, why.into())));
        }
        // Found on any of the other disks, and as any of the disk's own; two
        // without an ID aren't one.  (vda, vdb, vdd, vde.)
        let mut d = disks::survey(&f, &needed(), Some("u-sdc1"));
        d[1].fss.reverse();
        assert!(on_both(&d[3], &[&d[2], &d[1]], "").is_some());
        assert!(on_both(&d[1], &[&d[3]], "").is_some());
        for f in d.iter_mut().flat_map(|d| &mut d.fss) {
            f.id = None;
        }
        assert_eq!(on_both(&d[1], &[&d[3]], ""), None);
        // Not named with vde: setup says so.
        let (_, e) = choose(&f, r#""record": ["SB"], "leave_out": ["tank"]"#)
            .0
            .unwrap_err();
        assert!(
            e.contains("neither record vde") && e.contains("/srv"),
            "{e}"
        );
        // vde a USB disk.
        f.disks.get_mut("vde").unwrap().usb = true;
        f.fstab.retain(|e| e.file != "/srv");
        let (recorded, lines) = choose(&f, r#""record": ["SB"], "leave_out": ["tank"]"#);
        assert_eq!(recorded.unwrap(), ["SA", "SB"]);
        assert!(!lines.iter().any(|l| l.contains("/srv")), "{lines:#?}");
    }

    #[test]
    fn left_out_on_a_needed_disk() {
        // autorewritten
        // A pool across vda (needed) and vdd.
        let mut f = disks::tests::facts();
        f.pools
            .insert("tank".into(), vec!["vdd1".into(), "vda1".into()]);
        let survey = disks::survey(&f, &needed(), Some("u-sdc1"));
        let refused = |name: &str| {
            let d = survey.iter().find(|d| d.name == name).unwrap();
            let mut lo = left_out(&[uuid("none")]);
            lo.extend(disks::leave_out(d).unwrap().0);
            left_out_needed(&lo, &survey, d)
        };
        assert_eq!(
            refused("vdd").as_deref(),
            Some(
                "/tank is on vda (M, 1 GiB, serial SA) too, which the system needs: it can't be left out; record vdd (M, 1 GiB, serial SD)"
            )
        );
        assert_eq!(refused("vdb"), None);
        let r = choose_disks(
            &survey,
            &[],
            &NOTHING,
            &mut answers(r#""record": ["SB"], "leave_out": ["tank"]"#),
            &mut Report::default(),
        );
        assert_eq!(r.err().unwrap().text, refused("vdd").unwrap());
    }

    /// Debian's layout with PARTS more partitions (number, content), which
    /// nothing mounts.
    fn debian_with(parts: &[(u32, &str)]) -> Value {
        // autorewritten
        use layouts::{add, corpus, part};
        let mut l = corpus("debian13-4kn");
        for (n, content) in parts {
            let p = part(*n, "0fc63daf-8483-4772-8e79-3d69d8477de4", content, "");
            add(
                &mut l,
                &["storage", "disks", "0", "partitions"],
                &format!("[{p}]"),
            );
        }
        l
    }

    /// An ext4 on each of vda21 to vda23; the last two have the same UUID.
    fn three_more() -> Value {
        let fs = r#"{"type": "ext4", "usage": "filesystem", "uuid": "e-1"}"#;
        debian_with(&[(21, &fs.replace("e-1", "n-1")), (22, fs), (23, fs)])
    }

    fn partuuid(n: u32) -> String {
        format!("bc000000-0000-4000-8000-0000000000{n}")
    }

    /// What leaves out the ext4 with a UUID that another has too.
    fn held(partuuid: String) -> LeftOutId {
        LeftOutId::Held {
            partuuid,
            holds: "ext4 e-1".into(),
        }
    }

    /// `leave_out_uncovered` with BEFORE in config.json and LO left out
    /// already, TYPED at the terminal: whether one stays, what is left out
    /// then, what is shown.
    fn uncovered(
        l: &Value,
        before: &[LeftOut],
        mut lo: Vec<LeftOut>,
        typed: &str,
    ) -> (bool, Vec<LeftOut>, String) {
        // autorewritten
        let earlier = Setup {
            left_out: before,
            target_uuid: None,
        };
        let (stays, shown) = ask::tests::at_terminal(typed, |t| {
            leave_out_uncovered(l, None, &earlier, &mut lo, t)
        });
        (stays.unwrap(), lo, shown)
    }

    /// QA 22: each thing no backup would have is asked about, and those
    /// left out go into the config by a name that lasts; one that stays is
    /// refused.
    #[test]
    fn leave_out_asked_about() {
        // autorewritten
        let l = three_more();
        let ask = |leave: &[&str]| {
            let mut lo = Vec::new();
            let mut a = answers(&format!(r#""leave_out": {leave:?}"#));
            let stays = leave_out_uncovered(&l, None, &NOTHING, &mut lo, &mut a).unwrap();
            let now = Setup {
                left_out: &lo,
                target_uuid: None,
            };
            assert_eq!(stays, tree::plan(&l, &now).is_err());
            ids(lo)
        };
        assert_eq!(ask(&[]), []);
        assert_eq!(ask(&["n-1"]), [uuid("n-1")]);
        assert_eq!(
            ask(&["N-1", &partuuid(22), &partuuid(23)]),
            [uuid("n-1"), held(partuuid(22)), held(partuuid(23))]
        );
        // Where fstab has it goes in with it.
        let mut old = three_more();
        let line =
            r#"[{"file": "/old", "type": "ext4", "options": "nofail", "resolves_to": "vda21"}]"#;
        layouts::add(&mut old, &["storage", "fstab"], line);
        let (_, lo, shown) = uncovered(&old, &[], Vec::new(), "y\n\n");
        assert_eq!(
            (lo.len(), lo[0].path.as_deref()),
            (1, Some("/old")),
            "{shown}"
        );
        // Setup again: Enter alone keeps out what config.json leaves out,
        // and nothing else.
        let before = left_out(&[uuid("N-1"), held(partuuid(22).to_uppercase())]);
        let (stays, lo, _) = uncovered(&l, &before, Vec::new(), "\n\n\n");
        assert!(stays);
        assert_eq!(ids(lo), [uuid("n-1"), held(partuuid(22))]);
    }

    /// QA 22 and 46: what config.json left out on a partition that has
    /// something else on it now is asked about as new, Enter leaving nothing
    /// out; and it is still left out by whatever name it goes now.
    #[test]
    fn a_partition_left_out_before_and_formatted_since() {
        // autorewritten
        let l = three_more();
        let nothing_on = |n| left_out(&[LeftOutId::Partuuid(partuuid(n))]);
        let lo = left_out(&[uuid("n-1")]);
        let (stays, lo, shown) = uncovered(&l, &nothing_on(22), lo, "\n");
        assert!(stays && lo.len() == 1, "{shown}");
        assert!(shown.contains("Leave it out all the same?"), "{shown}");
        for (n, now, still) in [
            (22, held(partuuid(22)), true),
            (22, held(partuuid(23)), false),
            (21, uuid("N-1"), true),
            (21, uuid("e-1"), false),
            // (No such partition any more.)
            (24, uuid("n-1"), false),
        ] {
            let now = left_out(&[now]);
            let view = Setup {
                left_out: &now,
                target_uuid: None,
            };
            let was = &nothing_on(n)[0];
            assert_eq!(still_left_out(was, &l, &view), still, "{n} {now:?}");
        }
        // One that names two is left out only with both.
        for (now, still) in [(&[22][..], false), (&[22, 23], true)] {
            let now = left_out(&now.iter().map(|n| held(partuuid(*n))).collect::<Vec<_>>());
            let view = Setup {
                left_out: &now,
                target_uuid: None,
            };
            let was = &left_out(&[uuid("e-1")])[0];
            assert_eq!(still_left_out(was, &l, &view), still, "{now:?}");
        }
    }

    /// QA 9+22 and 46: Enter keeps out what load can't make, too, which stops
    /// setup only until it is left out.
    #[test]
    fn what_load_can_not_make_left_out_before() {
        // autorewritten
        for held in [
            r#"{"type": "geli", "usage": "crypto", "version": 7}"#,
            r#"{"type": "bcache", "usage": "other", "uuid": "c-1", "role": "backing"}"#,
            r#"{"type": "xfs", "usage": "filesystem", "uuid": "x-1", "realtime_blocks": 4096}"#,
        ] {
            let l = debian_with(&[(31, held)]);
            let before = layouts::leave_all_out(&l);
            let (stays, lo, shown) = uncovered(&l, &before, Vec::new(), "\n");
            assert!(!stays, "{shown}");
            assert_eq!((lo.len(), &lo), (1, &before), "{shown}");
            assert!(shown.contains("Still leave it out?"), "{shown}");
        }
    }

    #[test]
    fn root_uuids() {
        // autorewritten
        let root = |uuid: &str, at: &str| {
            let l = format!(
                r#"{{"storage": {{"disks": [{{"name": "vda", "partitions": [
                    {{"name": "vda1", "mounted_at": ["/boot"], "content": {{"type": "vfat", "uuid": "11-22"}}}},
                    {{"name": "vda2", "mounted_at": {at}, "content": {{"type": "ext4", "uuid": "{uuid}"}}}}]}}]}}}}"#
            );
            root_uuid(&json(&l).unwrap())
        };
        assert_eq!(root("AB-12", r#"["/srv", "/"]"#).as_deref(), Some("AB-12"));
        for (uuid, at) in [
            ("", r#"["/"]"#),
            ("AB/12", r#"["/"]"#),
            ("AB-12", r#"["/srv"]"#),
        ] {
            assert_eq!(root(uuid, at), None, "{uuid} {at}");
        }
    }

    // ---- the repository ----

    /// A stand-in rustic-bko in DIR: its answers are DIR's files (`login`: the
    /// URL without which its server shows no repository), and it writes its
    /// arguments, and the passwords it is given, in DIR/log.
    fn rustic_bko(dir: &Path) -> PathBuf {
        // autorewritten
        let exe = dir.join("rustic");
        let script = format!(
            r#"#!/bin/sh
cd '{}' || exit 9
line="rustic-bko" prev=
for a; do
	case $prev in
	-P | --password-file | --new-password-file) ;;
	*) case $a in -P | --password-file | --no-progress | --no-cache) ;; *) line="$line $a" ;; esac ;;
	esac
	case $prev in *password-file) read -r pw < "$a"; line="$line ($pw)" ;; esac
	prev=$a
done
echo "$line" >> log
case $line in
*--version) echo 'rustic 0.12.0+backotter.10' ;;
*--help) echo '--add-file' ;;
*" init") echo "$pw" > opens ;;
*" key add "*) [ -e key-lost ] || echo "$pw" >> opens; ln "$a" given; [ ! -e key-fails ] || exit 1 ;;
*" snapshots "*) cat snapshots ;;
*" cat config")
	[ -e opens ] && {{ [ ! -e login ] || grep -qxF "$RUSTIC_REPOSITORY" login; }} || {{ echo 'No repository config file found' >&2; exit 1; }}
	grep -qxF "$pw" opens || {{ echo 'No suitable key found for the given password' >&2; exit 1; }}
	echo '{{"version": 2, "id": "{REPO}"}}' ;;
*:/.bko-holt/system.json)
	f=${{a%%:*}}
	[ -e "$f" ] || {{ read -r why < "$f.fails"; echo "$why" >&2; exit 1; }}
	exec cat "$f" ;;
*) exit 1 ;;
esac
"#,
            dir.display()
        );
        std::fs::write(&exe, script).unwrap();
        executable(&exe);
        exe
    }

    fn driver(exe: &Path, work: &Path, password: &Path) -> Rustic {
        let repo = Repo::rest("rest:http://nas/m").unwrap();
        Rustic::new(exe, work, password, repo, Cache::None).unwrap()
    }

    /// As Run step 1 reads it: newest first, those tagged damaged last; an
    /// unchecked one that can't be read is passed over, and one whose tree
    /// is lost.
    #[test]
    fn the_newest_system_json() {
        // autorewritten
        let t = TempDir::new("bkob-setup-newest");
        let tp = t.path();
        let exe = rustic_bko(tp);
        secret(&tp.join("work/pw"), "horse");
        let r = driver(&exe, &tp.join("work"), &tp.join("work/pw"));
        // One snapshot to a letter of LIST, the oldest first; its case says
        // what its system.json is, TAGS what it is tagged.
        let newest = |list: &str| {
            let snaps: Vec<Snapshot> = list
                .split_whitespace()
                .enumerate()
                .map(|(n, s)| {
                    let id = format!("{n:064x}");
                    let (tag, holds) = s.split_once(':').unwrap();
                    let _ = std::fs::remove_file(tp.join(&id));
                    let (file, text) = match holds {
                        "none" => (
                            format!("{id}.fails"),
                            "Node `system.json` not found in tree.",
                        ),
                        "lost" => (format!("{id}.fails"), "blob x not found in index"),
                        "broken" => (format!("{id}.fails"), "something broke"),
                        "bytes" => (id.clone(), "\u{0}"),
                        _ => (id.clone(), "{}"),
                    };
                    std::fs::write(tp.join(file), text).unwrap();
                    if holds == "bytes" {
                        std::fs::write(tp.join(&id), b"\xff").unwrap();
                    }
                    Snapshot {
                        original: None,
                        tree: String::new(),
                        time: String::new(),
                        utc: (0, 0),
                        hostname: String::new(),
                        label: String::new(),
                        paths: vec![],
                        tags: vec![format!("bko-{tag}")],
                        error_count: 0,
                        id,
                    }
                })
                .collect();
            let short = |id: &str| usize::from_str_radix(id, 16).unwrap();
            match newest_system(&r, &snaps) {
                Ok(decide::NewestSystem::Doc(id, Ok(_))) => format!("{}", short(&id)),
                Ok(decide::NewestSystem::Doc(id, Err(e))) => format!("{}: {e}", short(&id)),
                Ok(decide::NewestSystem::Missing(id)) => format!("{} has none", short(&id)),
                Ok(decide::NewestSystem::NoSnapshot) => "no snapshot".into(),
                Err(e) => format!("{:?} {} {}", e.exit, e.code, e.text),
            }
        };
        let lost = "its tree is no longer in the repository's index";
        for (list, found) in [
            ("", "no snapshot".to_string()),
            ("backup:ok backup:ok", "1".into()),
            ("damaged:ok backup:ok damaged:ok damaged:ok", "1".into()),
            ("damaged:ok damaged:ok backup:lost", "1".into()),
            ("backup:ok backup:none", "1 has none".into()),
            ("backup:ok backup:bytes", "1: not UTF-8".into()),
            // Passed over: the newest such, when nothing better is found.
            ("backup:ok unchecked:none unchecked:bytes", "0".into()),
            ("unchecked:bytes unchecked:none", "1 has none".into()),
            ("unchecked:none backup:lost", "0 has none".into()),
            ("damaged:none unchecked:bytes", "0 has none".into()),
            ("backup:lost backup:lost", format!("1: {lost}")),
        ] {
            assert_eq!(newest(list), found, "{list}");
        }
        let e = newest("backup:ok backup:broken");
        assert!(e.starts_with("Failed snapshot_read "), "{e}");
        assert!(e.contains("something broke"), "{e}");
        // No more than 64 are read.
        std::fs::remove_file(tp.join("log")).unwrap();
        let many = format!("backup:ok {}", "unchecked:none ".repeat(64));
        assert_eq!(newest(&many), "64 has none");
        assert_eq!(read(&tp.join("log")).lines().count(), 64);
    }

    /// A password in a work folder: 0600, and the one before it zeroed, not
    /// only its name gone.
    #[test]
    fn password_files() {
        // autorewritten
        let t = TempDir::new("bkob-setup-pw");
        let work = t.path().join("work");
        let before = secret(&work.join("pw"), "blue hors");
        let p = password_file(&work, "pw", " blue horse ").unwrap();
        assert_eq!((&p, read(&p).as_str()), (&work.join("pw"), " blue horse "));
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read(before).unwrap(), [0; 9]);
        // What a link there leads to isn't touched.
        let other = t.path().join("other");
        std::fs::write(&other, "other").unwrap();
        std::os::unix::fs::symlink(&other, work.join("link")).unwrap();
        password_file(&work, "link", "blue horse").unwrap();
        assert_eq!(read(&other), "other");
        std::fs::create_dir(work.join("dir")).unwrap();
        let e = password_file(&work, "dir", "blue horse").unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "work"));
    }

    /// The recovery key opens the repository before setup says it was
    /// added, and its password is in no file after, whatever happened.
    #[test]
    fn recovery_keys() {
        // autorewritten
        static STOP: AtomicBool = AtomicBool::new(true);
        let words = bko_holt::recovery::from_entropy(&[7; 16]);
        let password = bko_holt::recovery::password(&words);
        let add = |id: &str, stop, file: &str| {
            let t = TempDir::new("bkob-setup-key");
            let tp = t.path();
            let exe = rustic_bko(tp);
            let work = tp.join("work");
            // (A second name of the file setup writes the password in: the
            // one from before is zeroed too.)
            let before = secret(&work.join("recovery-password"), "older words");
            secret(&work.join("pw"), "horse");
            std::fs::write(tp.join("opens"), "horse\n").unwrap();
            std::fs::write(tp.join(file), "").unwrap();
            let r = driver(&exe, &work, &work.join("pw"));
            let repo = Repo::rest("rest:http://nas/m").unwrap();
            let program = Program::from(exe.clone());
            let (done, lines) =
                said(|rep| add_recovery_key(&r, &program, &work, stop, &words, id, &repo, rep));
            assert!(!work.join("recovery-password").exists());
            assert_eq!(std::fs::read(before).unwrap(), [0; 11]);
            assert_eq!(
                std::fs::read(tp.join("given")).unwrap(),
                vec![0; password.len()]
            );
            let log = read(&tp.join("log")).replace(&password, "WORDS");
            (done.map_err(|e| (e.exit, e.code, e.text)), lines, log)
        };
        let (done, lines, log) = add(REPO, None, "x");
        assert_eq!(done, Ok(()));
        assert_eq!(
            lines,
            [
                "a recovery key was added to the repository: its 12 words open it without the password, and are stored nowhere"
            ]
        );
        assert_eq!(
            log,
            "rustic-bko (horse) key add --new-password-file (WORDS)\nrustic-bko (WORDS) cat config\n"
        );
        let (done, lines, _) = add("another", None, "x");
        let (exit, code, text) = done.unwrap_err();
        assert_eq!((exit, code), (Exit::Failed, "recovery_key"));
        assert!(
            text.starts_with("the recovery key was added, but doesn't open the repository (Opens(")
        );
        assert_eq!(lines, [""; 0]);
        for (stop, file, code, calls) in [
            (None, "key-fails", "key_add", 1),
            // The repository doesn't take the words, or a signal came.
            (None, "key-lost", "recovery_key", 2),
            (Some(&STOP), "x", "recovery_key", 1),
        ] {
            let (done, _, log) = add(REPO, stop, file);
            assert_eq!(done.unwrap_err().1, code, "{file}");
            assert_eq!(log.lines().count(), calls, "{log}");
        }
    }

    #[test]
    fn what_a_failure_leaves() {
        // autorewritten
        static STOP: AtomicBool = AtomicBool::new(false);
        let stop = || Stop::new(Exit::Refused, "x", "the reason");
        let e = with_made(stop(), None);
        assert_eq!(
            (e.exit, e.code, e.text.as_str()),
            (Exit::Refused, "x", "the reason")
        );
        let e = with_made(stop(), Some(("/drive/repo", REPO)));
        assert_eq!((e.exit, e.code), (Exit::Refused, "x"));
        assert_eq!(
            e.text,
            format!(
                "the reason; a new repository was made at /drive/repo ({REPO}): setup again takes it as this machine's"
            )
        );
        assert!(stopped(None).is_ok() && stopped(Some(&STOP)).is_ok());
        STOP.store(true, Ordering::SeqCst);
        for _ in 0..2 {
            let e = stopped(Some(&STOP)).unwrap_err();
            assert_eq!(
                (e.exit, e.code, e.text.as_str()),
                (Exit::Failed, "interrupted", "stopped by a signal")
            );
        }
        assert!(stopped(None).is_ok());
    }

    #[test]
    fn words_files() {
        // autorewritten
        let t = TempDir::new("bkob-setup-words");
        let tp = t.path();
        let (run, drive) = (tp.join("run"), tp.join("drive"));
        for d in [&run.join("work"), &drive.join("a"), &tp.join("runs")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::os::unix::fs::symlink(&run, tp.join("link")).unwrap();
        let check = |words: &str, top: Option<&Path>| {
            check_words_file(&tp.join(words), Some(&run), top).map_err(|e| {
                assert_eq!((e.exit, e.code), (Exit::Usage, "bad_answers"));
                let e = e.text.replace(&tp.display().to_string(), "");
                e.strip_prefix(&format!("recovery_words_file /{words}"))
                    .unwrap()
                    .to_string()
            })
        };
        for words in ["words", "runs/words"] {
            assert_eq!(check(words, Some(&drive)), Ok(()));
        }
        assert_eq!(check("drive/words", None), Ok(()));
        // (The run folder's path goes through a link, or the drive's.)
        let (link, words) = (Some(tp.join("link")), tp.join("run/words"));
        check_words_file(&words, link.as_deref(), None).unwrap_err();
        check_words_file(&words, None, link.as_deref()).unwrap_err();
        for words in ["run/words", "run/work/words", "link/words"] {
            assert_eq!(
                check(words, Some(&drive)).unwrap_err(),
                " is in setup's own folder, which is gone when setup ends: name a file elsewhere"
            );
            check_words_file(&tp.join(words), None, Some(&drive)).unwrap();
        }
        for words in ["drive/words", "drive/a/words"] {
            assert_eq!(
                check(words, Some(&drive)).unwrap_err(),
                " is on the backup drive: the words would lie in the clear beside the repository they open; name a file elsewhere"
            );
        }
        let e = check("none/words", None).unwrap_err();
        assert!(e.starts_with(": /none: No such file"), "{e}");
    }

    /// A mount is known by its device, wherever its files are seen.
    #[cfg(target_os = "linux")]
    #[test]
    fn words_files_on_a_mount() {
        // autorewritten
        let t = TempDir::new("bkob-setup-mount");
        let tp = t.path();
        check_words_file(Path::new("/proc/self/words"), None, Some(tp)).unwrap();
        check_words_file(
            Path::new("/proc/self/words"),
            None,
            Some(Path::new("/proc")),
        )
        .unwrap_err();
        check_words_file(&tp.join("words"), None, Some(Path::new("/proc"))).unwrap();
        check_words_file(Path::new("/proc/self/words"), None, Some(Path::new("/"))).unwrap();
    }

    /// A btrfs's subvolumes have device numbers of their own, but are one
    /// drive: a subvolume in the drive's own mount, and one mounted elsewhere.
    /// As root only, since it mounts: this test runs itself again in a mount
    /// namespace, with a small btrfs in a file.
    #[cfg(target_os = "linux")]
    #[test]
    fn words_files_on_a_btrfs() {
        const AT: &str = "BKO_BACKUP_BTRFS_TEST_AT";
        const MAKE: &str = r#"
            cd "$BKO_BACKUP_BTRFS_TEST_AT"
            mkdir drive data other
            truncate -s 200M img img2
            mkfs.btrfs -q img
            mkfs.btrfs -q img2
            mount -o loop img drive
            mount -o loop img2 other
            btrfs -q subvolume create drive/@data
            mkdir drive/folder
            mount -o subvol=@data "$(findmnt -no SOURCE drive)" data
            exec "$0" --exact setup::tests::words_files_on_a_btrfs --nocapture"#;
        if let Some(at) = std::env::var_os(AT) {
            let at = Path::new(&at);
            let check = |top: &str, words: &str| {
                check_words_file(&at.join(words), None, Some(&at.join(top))).map_err(|e| e.exit)
            };
            for words in ["drive/words", "drive/folder/words", "drive/@data/words"] {
                assert_eq!(check("drive", words), Err(Exit::Usage), "{words}");
            }
            assert_eq!(check("drive", "data/words"), Err(Exit::Usage));
            assert_eq!(check("data", "drive/words"), Err(Exit::Usage));
            // Another btrfs, and no btrfs.
            assert_eq!(check("drive", "other/words"), Ok(()));
            assert_eq!(check("drive", "words"), Ok(()));
            return println!("btrfs: looked at");
        }
        let there = |tool: &&str| crate::tool::which(tool).is_some();
        if bko_holt::sys::euid() != 0 || !["mkfs.btrfs", "btrfs", "unshare"].iter().all(there) {
            return eprintln!("not root, or no btrfs-progs: not tested on a btrfs");
        }
        let t = TempDir::new("bkob-setup-btrfs");
        let o = std::process::Command::new("unshare")
            .args(["-m", "sh", "-ec", MAKE])
            .arg(std::env::current_exe().unwrap())
            .env(AT, t.path())
            .env("PATH", crate::tool::PATH)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&o.stdout);
        assert!(
            o.status.success() && said.contains("btrfs: looked at"),
            "{o:?}"
        );
    }

    #[test]
    fn dmi_compared() {
        // autorewritten
        let full = |u: &str| {
            json(&format!(
                r#"{{"host": {{"dmi": {{"product_uuid": "{u}"}}}}}}"#
            ))
            .unwrap()
        };
        let doc = |u: &str| {
            let l = format!(r#"{{"machine": {{"dmi": {{"system_uuid": "{u}"}}}}}}"#);
            decide::NewestSystem::Doc("s".into(), Ok(json(&l).unwrap()))
        };
        assert_eq!(
            other_dmi(&full("AAAA"), &doc("bbbb")),
            Some(("bbbb".into(), "AAAA".into()))
        );
        for (ours, newest) in [
            ("AAAA", doc("aaaa")),
            ("AAAA", doc("")),
            ("", doc("BBBB")),
            ("AAAA", decide::NewestSystem::NoSnapshot),
            (
                "AAAA",
                decide::NewestSystem::Doc("s".into(), Err("no".into())),
            ),
        ] {
            assert_eq!(other_dmi(&full(ours), &newest), None, "{ours}");
        }
        assert_eq!(other_dmi(&json("{}").unwrap(), &doc("BBBB")), None);
    }

    #[test]
    fn hints() {
        // autorewritten
        let kept = |h: &str, pw: &str| check_hint(Some(h), pw).unwrap();
        assert_eq!(check_hint(None, "pw"), Ok(None));
        assert_eq!(kept(" \t ", "pw"), None);
        assert_eq!(
            kept(" the Blue notebook\n", "correct horse").as_deref(),
            Some("the Blue notebook")
        );
        let longest = "x".repeat(config::HINT_MAX);
        assert_eq!(kept(&longest, "pw"), Some(longest.clone()));
        let e = check_hint(Some(&format!("{longest}x")), "pw").unwrap_err();
        assert!(e.starts_with("password_hint: over"), "{e}");
        assert_eq!(
            check_hint(Some("a\tb"), "pw"),
            Err("a hint is one line".into())
        );
        // The password, or half of it and more; a shorter part of it, or
        // of a password of three letters, gives nothing away.
        for (hint, pw, away) in [
            ("it is Correct Horse!", "correct horse", true),
            ("it is correct horse", "CORRECT HORSE", true),
            ("Correct", "correct horse", true),
            ("correc", "correct horse", false),
            ("abc", "xABCxx", true),
            ("ab", "abcd", true),
            ("ab", "abcde", false),
            ("ab", "abc", false),
            ("abc", "abc", true),
        ] {
            let e = "the hint gives the password away: anyone with the stick can read it";
            assert_eq!(
                check_hint(Some(hint), pw).err().as_deref(),
                away.then_some(e),
                "{hint} {pw}"
            );
        }
    }

    // ---- setup, start to end ----

    /// A machine (the Debian layout; `disks::tests::facts`): everything lies
    /// in TP, and what it is asked to do is in TP/log, between setup's own
    /// lines and its rustic-bko's.
    struct Fake {
        tp: PathBuf,
        paths: Paths,
        /// When a signal comes: "databases" (looked for, for the hooks),
        /// "random" (once config.json is written) or "schedule"; with
        /// "start", setup is refused there.
        stop_at: &'static str,
        stop: &'static AtomicBool,
        layout: Result<String, bko_holt::DumpError>,
        /// vdb is there too, with the system's /srv and fstab's /data.
        vdb: bool,
    }

    /// The files of the work folder that hold a password at the end.
    const SECRETS: [&str; 2] = ["setup-password", "probe-password"];

    impl Fake {
        fn new(tp: &Path, stop_at: &'static str) -> Self {
            // autorewritten
            let layout = layouts::corpus("debian13-4kn").compact();
            let dmi = |to| format!(r#""product_uuid":{to}"#);
            Fake {
                tp: tp.into(),
                paths: Paths {
                    state: tp.join("state"),
                    logs: tp.join("logs"),
                    bundle: tp.join("lib"),
                    cache: tp.join("cache"),
                    work: tp.join("run/work"),
                    pin: tp.join("run/machine"),
                    hooks_pending: tp.join("run/pending"),
                },
                stop_at,
                stop: Box::leak(Box::new(AtomicBool::new(false))),
                layout: Ok(layout.replace(&dmi("null"), &dmi(r#""aaaa""#))),
                vdb: false,
            }
        }

        fn log(&self, line: &str) {
            use std::io::Write;
            let log = std::fs::File::options()
                .append(true)
                .create(true)
                .open(self.tp.join("log"));
            writeln!(log.unwrap(), "{line}").unwrap();
        }

        fn signal(&self, now: &str) {
            if self.stop_at == now {
                self.stop.store(true, Ordering::SeqCst);
            }
        }
    }

    impl Host for Fake {
        fn paths(&self) -> &Paths {
            &self.paths
        }
        fn start(&mut self, _: Start, _: &mut dyn FnMut(&str)) -> Result<(), Stop> {
            self.log("= start");
            if self.stop_at == "start" {
                return Err(failed("not_root", "not root"));
            }
            state::ensure_dir(&self.tp.join("run")).unwrap();
            state::ensure_dir(&self.paths.work).map_err(|e| failed("work", e))
        }
        fn databases(&mut self) -> Vec<hook::db::Db> {
            // (Second names in TP, to see what is in them after.)
            for f in SECRETS {
                let _ = std::fs::remove_file(self.tp.join(f));
                std::fs::hard_link(self.paths.work.join(f), self.tp.join(f)).unwrap();
            }
            self.signal("databases");
            vec![]
        }
        fn stop_flag(&self) -> Option<&'static AtomicBool> {
            Some(self.stop)
        }
        fn now(&self) -> i64 {
            1_700_000_000
        }
        fn mount_target(
            &mut self,
            uuid: &str,
            dry: bool,
            _: &mut dyn FnMut(&str),
        ) -> Result<Option<PathBuf>, Stop> {
            self.log(&format!("= mount {uuid} {dry}"));
            Ok(Some(self.tp.join("drive")))
        }
        fn pin(&mut self, m: &store::Machine) -> Result<PathBuf, String> {
            self.log("= pin");
            Ok(m.path().join("repo"))
        }
        fn busy(&mut self) -> Vec<String> {
            unreachable!()
        }
        fn hold_awake(&mut self, _: &mut dyn FnMut(&str)) {}
        fn dump(&mut self, r: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
            assert!(r.compact && r.keyboard_desktop && r.no_sizes);
            self.log(&format!("= dump {:?}", r.only));
            self.layout.clone()
        }
        fn special(&self) -> crate::special::Live {
            crate::special::Live::default()
        }
        fn others(&mut self, _: &Value, _: &Setup<'_>) -> Result<Vec<String>, Stop> {
            Ok(vec!["other disks: none".into()])
        }
        fn root_meta(&self) -> Result<Value, String> {
            unreachable!()
        }
        fn build_tree(&mut self, _: &tree::Plan, _: &mut dyn FnMut(&str)) -> Result<PathBuf, Stop> {
            unreachable!()
        }
        fn release_tree(&mut self) -> Vec<String> {
            unreachable!()
        }
    }

    impl SetupHost for Fake {
        fn host(&mut self) -> &mut dyn Host {
            self
        }
        fn facts(&mut self) -> Result<Facts, Stop> {
            let mut f = disks::tests::facts();
            f.uuid_of.insert("sdc1".into(), ID.into());
            f.pools.clear();
            f.fstab.retain(|_| self.vdb);
            f.mounts
                .retain(|m| m.source.starts_with("/dev/vda") || (self.vdb && m.target == "/srv"));
            Ok(f)
        }
        fn needed(&self, _: &[String]) -> Vec<(String, String)> {
            needed()
        }
        fn running(&self) -> Result<(PathBuf, Vec<u8>), Stop> {
            let exe = self.tp.join("bundle/bko-backup");
            Ok((exe.clone(), std::fs::read(exe).unwrap()))
        }
        fn links(&self) -> Option<Links> {
            None
        }
        fn places(&self) -> Places {
            Places {
                local: self.tp.join("lib"),
                package: self.tp.join("libexec"),
            }
        }
        fn fs_type(&self, _: &Path) -> Option<String> {
            Some("ext4".into())
        }
        fn scheduler(&mut self) -> Result<Scheduler, Stop> {
            Ok(Scheduler::Systemd)
        }
        fn schedule(
            &mut self,
            _: &Scheduler,
            exe: &Path,
            seed: u32,
            _: u64,
        ) -> Result<Vec<String>, Stop> {
            // autorewritten
            self.log(&format!("= schedule {} {seed}", exe.display()));
            self.signal("schedule");
            Ok(vec!["the timer is active".into()])
        }
        fn next_run(&self) -> Option<String> {
            unreachable!()
        }
        fn random(&self) -> [u8; 4] {
            if self.paths.state.join(state::CONFIG).exists() {
                self.signal("random");
            }
            [1, 2, 3, 4]
        }
    }

    #[test]
    fn what_setup_asks_the_machine() {
        // autorewritten
        let t = TempDir::new("bkob-setup-host");
        let mut h = Fake::new(t.path(), "");
        assert_eq!(probe_password(&h), "bko-backup-probe-040302016553f100");
        assert!(h.hook_tool("sh") && !h.hook_tool("bko-no-such-tool"));
        assert_eq!(h.lock_holder(), None);
        let data = t.path().to_str().unwrap();
        assert_eq!(h.postmaster_pid(data), None);
        std::fs::write(t.path().join("postmaster.pid"), "1234\n/data\n").unwrap();
        assert_eq!(h.postmaster_pid(data).as_deref(), Some("1234\n/data\n"));
        let layout = json(h.layout.as_ref().unwrap()).unwrap();
        assert_eq!(dump(&mut h, &["SA".into()]).unwrap(), layout);
        assert_eq!(read(&t.path().join("log")), "= dump [\"SA\"]\n");
        h.layout = Ok("{".into());
        let e = dump(&mut h, &[]).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "dump_failed"));
        assert!(e.text.starts_with("the dump: "), "{e:?}");
        h.layout = Err(bko_holt::DumpError {
            code: 3,
            message: "no".into(),
            usage: false,
            report_hint: false,
        });
        let e = dump(&mut h, &[]).unwrap_err();
        assert_eq!(
            (e.exit, e.code, e.text.as_str()),
            (Exit::Refused, "dump_refused", "bko-holt dump: no")
        );
    }

    /// (A local store is Linux's.)
    #[cfg(target_os = "linux")]
    mod start_to_end {
        use super::*;
        use crate::run::bundle;

        /// A folder, removed with this.
        struct Folder(PathBuf);

        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        /// What a setup starts from, for the test NAME: an unpacked tarball,
        /// whose every program is the stand-in, an empty drive and the
        /// password's file.  In /tmp when the tests' own folder isn't closed to
        /// others up to /, as a bundle's must be.
        fn unpacked(name: &str) -> Folder {
            // autorewritten
            let own = TempDir::new("bkob-setup-steps");
            let name = format!("bkob-setup-{name}-{}", std::process::id());
            let mut dirs = [own.path().parent().unwrap(), Path::new("/tmp")].into_iter();
            let closed = dirs.find_map(|d| {
                let d = Folder(d.join(&name));
                let _ = std::fs::remove_dir_all(&d.0);
                std::fs::create_dir(&d.0).unwrap();
                chmod(&d.0, 0o755);
                bundle::closed_dir(&d.0).is_ok().then_some(d)
            });
            let t = closed.unwrap();
            let tp = t.0.as_path();
            let rustic = std::fs::read(rustic_bko(tp)).unwrap();
            for d in ["bundle", "drive"] {
                std::fs::create_dir(tp.join(d)).unwrap();
                chmod(&tp.join(d), 0o755);
            }
            let mut sums = String::new();
            for name in ["bko-backup", "bko-holt", "rustic-bko"] {
                let p = tp.join("bundle").join(name);
                std::fs::write(&p, &rustic).unwrap();
                executable(&p);
                sums.extend([&bko_holt::bytes::sha256_hex(&rustic), "  ", name, "\n"]);
            }
            std::fs::write(tp.join("bundle/SHA256SUMS"), sums).unwrap();
            chmod(&tp.join("bundle/SHA256SUMS"), 0o644);
            std::fs::write(tp.join("snapshots"), "[]").unwrap();
            secret(&tp.join("own/pw"), "horse");
            t
        }

        const NO_KEY: &str = r#""recovery_key": false"#;

        /// An answers file with the target UUID, TP/own/pw and REST.
        fn answered(tp: &Path, uuid: &str, holds_data_ok: bool, rest: &str) -> ask::FromFile {
            let text = format!(
                r#"{{"format": "bko-backup-answers", "schema": 1, "keyboard": "ssh", "password_file": "{}/own/pw",
                    "target": {{"kind": "local", "uuid": "{uuid}", "holds_data_ok": {holds_data_ok}}}, {rest}}}"#,
                tp.display()
            );
            ask::FromFile::new(answers::Answers::parse(&text).unwrap())
        }

        /// MADE as the mark of a repository made and not finished.
        fn mark(tp: &Path, made: &Made) {
            let text = made_json(made);
            state::write_file(&tp.join("state"), state::SETUP_MADE, text.as_bytes()).unwrap();
        }

        /// What a setup of H with ASK gives, and TP/log without the times.  Its
        /// passwords are gone from the work folder then, zeroed.
        fn run(h: &mut Fake, ask: &mut dyn Ask) -> (Result<Done, Stop>, String) {
            // autorewritten
            let tp = h.tp.clone();
            std::fs::write(tp.join("log"), "").unwrap();
            let log = std::fs::File::options().append(true).open(tp.join("log"));
            let mut rep = Report::default();
            rep.log_to(log.unwrap(), tp.join("logs"));
            let done = setup(h, &Options::default(), ask, &mut rep);
            for f in SECRETS {
                assert!(!h.paths.work.join(f).exists(), "{f}");
                let was = std::fs::read(tp.join(f)).unwrap_or_default();
                assert!(was.iter().all(|b| *b == 0), "{f}");
            }
            let mut log = String::new();
            for l in read(&tp.join("log")).lines() {
                let timed = l.split_once("Z ").filter(|(time, _)| time.len() == 19);
                log.extend([timed.map_or(l, |(_, l)| l), "\n"]);
            }
            (done, log)
        }

        /// A setup that a signal stops once it has made its repository, and the
        /// next one, which takes that repository as this machine's: what each
        /// says and starts, in order.  Before them one refused at its start, after
        /// them one with a signal at its end.
        #[test]
        fn stopped_and_run_again() {
            // autorewritten
            let t = unpacked("steps");
            let tp = t.0.as_path();
            // What a setup gives, and its log, without the times and with words
            // for what differs from one test to the next.
            let set_up = |stop_at: &'static str| {
                let first = stop_at == "databases";
                let words = format!(r#", "recovery_words_file": "{}/words""#, tp.display());
                let words = if first { words.as_str() } else { "" };
                let rest = format!(
                    r#""password_hint": "four legs", "excludes": ["/srv/a"], "recovery_key": {first}{words}, "first_run": true"#
                );
                let ask = &mut answered(tp, ID, false, &rest);
                let (done, log) = run(&mut Fake::new(tp, stop_at), ask);
                let mut machines = std::fs::read_dir(tp.join("drive/backotter/machines")).unwrap();
                let id = machines.next().unwrap().unwrap().file_name();
                let log = log
                    .replace(tp.to_str().unwrap(), "TP")
                    .replace(id.to_str().unwrap(), "NEW")
                    .replace(REPO, "REPO")
                    .replace(read(&tp.join("words")).trim(), "WORDS");
                (done.map_err(|e| format!("{:?} {}", e.exit, e.code)), log)
            };

            // Refused before it started: the work folder isn't this setup's.
            let work = tp.join("run/work");
            state::ensure_dir(&tp.join("run")).unwrap();
            for f in WORK_FILES {
                state::write_file(&work, f, b"another's").unwrap();
            }
            let mut h = Fake::new(tp, "start");
            let (done, lines) =
                said(|rep| setup(&mut h, &Options::default(), &mut answers(""), rep));
            assert_eq!(done, Err(failed("not_root", "not root")));
            assert_eq!(lines, ["setup stopped: not root"]);
            assert!(
                WORK_FILES
                    .iter()
                    .all(|f| read(&work.join(f)) == "another's")
            );

            let (done, log) = set_up("databases");
            assert_eq!(done, Err("Failed interrupted".into()));
            let begun = "= start\nreading the layout (bko-holt dump)\n= dump []\nrecorded: vda (M,";
            assert!(log.starts_with(begun), "{log}");
            assert_eq!(log.split_once("= mount ").unwrap().1, FIRST_ONCE_COVERED);
            assert!(!tp.join("state/config.json").exists());
            let made = parse_made(&read(&tp.join("state/setup-made"))).unwrap();
            // (The password that is replaced is zeroed.)
            let old = secret(&tp.join("state/password"), "old horse");
            let (done, log) = set_up("");
            assert_eq!(std::fs::read(old).unwrap(), [0; 9]);
            assert!(done.unwrap().first_run);
            assert!(log.contains("\ninstall ID NEW: that of the repository (REPO) an earlier setup made and didn't finish\n"));
            assert_eq!(
                log.split_once("backotter.10\n").unwrap().1,
                SECOND_ONCE_PROBED
            );
            assert!(!tp.join("state/setup-made").exists());
            assert_eq!(read(&tp.join("state/password")), "horse");
            let c = Config::parse(&read(&tp.join("state/config.json"))).unwrap();
            assert_eq!(
                (c.disks, c.excludes),
                (vec!["SA".into()], vec!["/srv/a".into()])
            );
            assert_eq!(
                (c.repository_id.as_str(), c.password_hint.as_deref()),
                (REPO, Some("four legs"))
            );
            assert!(c.recovery_key && c.asked_all && c.keyboard_at_setup == Some(Keyboard::Ssh));

            // A signal at the end undoes nothing, but no first run starts.
            mark(tp, &made);
            let (done, log) = set_up("schedule");
            assert!(!done.unwrap().first_run && !tp.join("state/setup-made").exists());
            assert!(
                log.contains("\na signal came: no first run now\nset up: "),
                "{log}"
            );
        }

        /// Whose a repository is: in a stick's folder (`root-<uuid>`) the DMI
        /// tells, in this machine's own its install ID alone.
        #[test]
        fn another_machines_repository() {
            // autorewritten
            let t = unpacked("whose");
            let tp = t.0.as_path();
            std::fs::write(tp.join("opens"), "horse\n").unwrap();
            let root = root_uuid(&layouts::corpus("debian13-4kn")).unwrap();
            let root = InstallId::parse(&format!("root-{root}")).unwrap();
            let store = Store::open(&tp.join("drive"), "2026-12-30T00:00:00Z").unwrap();
            for id in [&root, &install_id(0)] {
                store.machine(id).unwrap();
            }
            let snap = "7".repeat(64);
            let list =
                r#"[{"id": "ID", "time": "2026-12-16T03:01:04Z", "paths": ["/"], "tags": []}]"#;
            std::fs::write(tp.join("snapshots"), list.replace("ID", &snap)).unwrap();
            // Setup on a machine whose DMI UUID is aaaa (`Fake::new`); ID's
            // machine, whose is bbbb, made the newest backup.
            let set_up = |id: &InstallId| {
                let doc = format!(
                    r#"{{"format": "{}", "machine": {{"install_id": "{}", "dmi": {{"system_uuid": "bbbb"}}}}}}"#,
                    crate::system::FORMAT,
                    crate::system::system_id(id)
                );
                std::fs::write(tp.join(&snap), doc).unwrap();
                run(&mut Fake::new(tp, ""), &mut answered(tp, ID, false, NO_KEY))
            };
            let refused = |id: &InstallId, why: &str| {
                let e = set_up(id).0.unwrap_err();
                assert_eq!((e.exit, e.code), (Exit::Refused, "another_machine"));
                assert!(e.text.contains(why), "{e:?}");
            };
            refused(&root, "DMI system UUID is bbbb; this one's is aaaa");
            let state = tp.join("state");
            state::write_install_id(&state, &install_id(0)).unwrap();
            refused(&install_id(1), "another machine's repository: ");
            // What an earlier config.json says of keep and room stays; its
            // recovery key was another repository's.
            let mut c = Config::parse(&config_with("rest:http://nas/m", "")).unwrap();
            c.repository_id = "6".repeat(64);
            (c.keep.daily, c.room.thin_start_pct, c.recovery_key) = (3, 60, true);
            let text = c.to_json().pretty();
            state::write_file(&state, state::CONFIG, text.as_bytes()).unwrap();
            let (done, log) = set_up(&install_id(0));
            assert_eq!(done.unwrap().install_id, install_id(0));
            assert!(log.contains("the repository is another than setup's earlier one (666"));
            let now = Config::parse(&read(&state.join(state::CONFIG))).unwrap();
            assert!(now.keep == c.keep && now.room == c.room && !now.recovery_key);
        }

        /// What setup leaves when it stops after it made the repository: the
        /// mark, by which only that repository is taken, and no words for a key
        /// that isn't there.
        #[test]
        fn a_repository_made_and_not_finished() {
            // autorewritten
            let t = unpacked("made");
            let tp = t.0.as_path();
            let (state, words) = (tp.join("state"), tp.join("words"));
            let key = r#""recovery_key": true, "recovery_words_file": "#;
            let key = format!("{key}{words:?}");
            let set_up = |stop_at, rest: &str| {
                let ask = &mut answered(tp, ID, false, rest);
                let (done, log) = run(&mut Fake::new(tp, stop_at), ask);
                let made = std::fs::read_to_string(state.join(state::SETUP_MADE));
                let made = parse_made(&made.unwrap_or_default());
                (done.unwrap_err(), log, made)
            };
            std::fs::write(tp.join("key-fails"), "").unwrap();
            let (e, _, made) = set_up("", &key);
            let made = made.unwrap();
            assert_eq!((e.code, words.exists()), ("key_add", false));
            assert!(e.text.contains("; a new repository was made at "), "{e:?}");
            assert_eq!((made.recovery_key, made.made), (false, true));
            std::fs::remove_file(tp.join("key-fails")).unwrap();
            let (e, _, made) = set_up("databases", &key);
            let made = made.unwrap();
            assert_eq!((e.code, words.exists()), ("interrupted", true));
            assert_eq!((made.recovery_key, made.made), (true, true));
            // Not its own: another repository, and one that it only found.
            let mut others = [made.clone(), made.clone()];
            others[0].repository_id = "6".repeat(64);
            others[1].made = false;
            state::write_install_id(&state, &made.install_id).unwrap();
            for other in &others {
                mark(tp, other);
                let e = set_up("", NO_KEY).0;
                assert_eq!((e.exit, e.code), (Exit::Refused, "not_adopted"));
            }
            // A signal once the state is written: nothing starts runs.
            mark(tp, &made);
            let (e, log, made) = set_up("random", NO_KEY);
            assert_eq!((e.code, made), ("interrupted", None));
            assert!(state.join(state::CONFIG).exists() && !log.contains("= schedule"));
        }

        #[test]
        fn answers_that_stop_setup() {
            // autorewritten
            let t = unpacked("answers");
            let tp = t.0.as_path();
            for (uuid, holds_data_ok, hint, why) in [
                ("u-vdb1", false, "x", "would be in no backup; "),
                ("u-vdb1", true, "x", "it can't be recorded"),
                (ID, false, "a Horse", "gives the password away"),
            ] {
                let mut h = Fake::new(tp, "");
                h.vdb = true;
                let rest = format!(
                    r#"{NO_KEY}, "password_hint": "{hint}", "disks": {{"record": ["SB"]}}"#
                );
                let ask = &mut answered(tp, uuid, holds_data_ok, &rest);
                let e = run(&mut h, ask).0.unwrap_err();
                assert_eq!((e.exit, e.code), (Exit::Usage, "bad_answers"));
                assert!(e.text.contains(why), "{e:?}");
            }
            let (o, rep) = (Options::default(), &mut Report::default());
            let e = on_this_machine(Some("/none/answers"), &o, rep).unwrap_err();
            assert_eq!(e.code, "bad_answers");
            // A signal while the password is asked (its file is a pipe, written
            // to once setup reads it): no repository is made.
            let mut h = Fake::new(tp, "");
            let (stop, pw) = (h.stop, tp.join("own/pw"));
            std::fs::remove_file(&pw).unwrap();
            let mut mkfifo = std::process::Command::new("mkfifo");
            mkfifo.arg("-m600").arg(&pw).status().unwrap();
            std::thread::spawn(move || {
                use std::io::Write;
                let mut pipe = std::fs::File::options().write(true).open(pw).unwrap();
                stop.store(true, Ordering::SeqCst);
                pipe.write_all(b"horse\n").unwrap();
            });
            let ask = &mut answered(tp, ID, false, NO_KEY);
            let (done, log) = run(&mut h, ask);
            assert_eq!(done.unwrap_err().code, "interrupted");
            assert!(!log.contains("= pin"), "{log}");
        }

        /// What a person answers wrong is said, and asked again.
        #[test]
        fn a_person_asked_again() {
            // autorewritten
            let t = unpacked("person");
            let tp = t.0.as_path();
            let mut h = Fake::new(tp, "");
            h.vdb = true;
            let mut set_up = |typed| ask::tests::at_terminal(typed, |t| run(&mut h, t).0);
            // The system's disk; one with data, not taken, then taken; that one
            // recorded, then left out.  (No password is typed.)
            let (done, shown) = set_up("u-vda2\nu-vdb1\nn\nu-vdb1\ny\nr\nl\n");
            assert_eq!(done.unwrap_err().code, "no_answer");
            for (line, times) in [
                ("in its own backup; choose a drive", 1),
                ("That file system is /srv: ", 2),
                ("target: it can't be recorded", 1),
                ("\nThe repository's password: ", 1),
            ] {
                assert_eq!(shown.matches(line).count(), times, "{line}: {shown}");
            }
            // A login typed wrong, then right; the repository's password too;
            // the login's as the hint.
            let url = "rest:http://m:goat@nas/m\n";
            std::fs::write(tp.join("login"), url).unwrap();
            std::fs::write(tp.join("opens"), "horse\n").unwrap();
            let typed = "rest:http://m@nas/m\ncow\nl\np\ngoat\npony\nhorse\ny\ns\ngoat\n\nn\n\nn\n";
            let (done, shown) = set_up(typed);
            assert!(!done.unwrap().first_run);
            assert_eq!(read(&tp.join("state/rest-url")), url);
            for line in ["take that password", "the hint gives the password away"] {
                assert_eq!(shown.matches(line).count(), 1, "{line}: {shown}");
            }
        }

        const FIRST_ONCE_COVERED: &str = "\
0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0 false
the backup drive is file system UUID 0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0: each backup's system.json names it by these, and the rescue stick finds it by them, read-only, wherever it is plugged in
a plugged-in stick's root-<uuid> folder isn't looked for (bko-backup.md's open question 18: not built)
the store has no folder for NEW yet: a new repository goes in it
install ID NEW
rustic-bko --version
rustic-bko backup --help
rustic-bko: rustic 0.12.0+backotter.10
the password's keyboard: over SSH
A password hint, if you want one: bko-rescue shows it after two wrong passwords, so anyone with the stick or a backup can read it. It must not give the password away.
/srv/a's contents are left out: a restore brings the folder back empty
the repository goes in backotter/machines/NEW/repo on the backup drive (mounted at TP/drive for now)
= pin
rustic-bko (horse) init
rustic-bko (horse) cat config
made a new repository at TP/drive/backotter/machines/NEW/repo (REPO)
rustic-bko (horse) key add --new-password-file (WORDS)
rustic-bko (WORDS) cat config
a recovery key was added to the repository: its 12 words open it without the password, and are stored nowhere
no hooks
setup stopped: stopped by a signal; a new repository was made at TP/drive/backotter/machines/NEW/repo (REPO): setup again takes it as this machine's
";

        const SECOND_ONCE_PROBED: &str = "\
rustic-bko (bko-backup-probe-040302016553f100) cat config
rustic-bko (horse) cat config
rustic-bko (horse) snapshots --json
the empty repository at TP/drive/backotter/machines/NEW/repo (REPO) is the one an earlier setup made and didn't finish: taken
the password's keyboard: over SSH
A password hint, if you want one: bko-rescue shows it after two wrong passwords, so anyone with the stick or a backup can read it. It must not give the password away.
/srv/a's contents are left out: a restore brings the folder back empty
no new recovery key: the earlier one's words still open the repository
no hooks
installed the bundle (bko-backup, bko-holt, rustic-bko) in TP/lib
wrote TP/state
= schedule TP/lib/bko-backup 67305985
the timer is active
set up: machine NEW, repository REPO
";
    }
}
