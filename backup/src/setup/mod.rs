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

use crate::config::{self, Config, Keep, Keyboard, LeftOut, Room, Target};
use crate::exit::{Exit, Stop};
use crate::installid::InstallId;
use crate::program::Program;
use crate::run::bundle;
use crate::run::place::{Kind, Places};
use crate::run::report::Report;
use crate::run::{Host, Start, Zeroed, decide};
use crate::rustic::{Cache, Dumped, Probe, Repo, Rustic, Snapshot};
use crate::state;
use crate::store::Store;
use crate::tree::{self, Setup, others::Facts};
use answers::TargetAnswer;
use ask::{Ask, TargetOffer};
use bko_holt::json::Value;
use disks::{Choice, Role};
use install::Links;
use schedule::Scheduler;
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
        crate::hook::exec::resolve(name).is_ok()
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

/// Each of `WORK_FILES` in WORK zeroed and removed.
fn remove_work_files(work: &Path) {
    for name in WORK_FILES {
        let p = work.join(name);
        zero_out(&p);
        let _ = std::fs::remove_file(&p);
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
/// such is the answer (`Missing`), never "no snapshot": the repository
/// holds snapshots, possibly another machine's.
fn newest_system(r: &Rustic, snaps: &[Snapshot]) -> Result<decide::NewestSystem, Stop> {
    let order: Vec<&Snapshot> = snaps
        .iter()
        .rev()
        .filter(|s| !s.has_tag(decide::DAMAGED_TAG))
        .chain(
            snaps
                .iter()
                .rev()
                .filter(|s| s.has_tag(decide::DAMAGED_TAG)),
        )
        .collect();
    let mut passed = None;
    let mut lost: Option<String> = None;
    for s in order.into_iter().take(64) {
        let read = match r.dump(
            &s.id,
            crate::run::SYSTEM_JSON_AT,
            bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX,
        ) {
            Ok(Dumped::NotInTree) => decide::NewestSystem::Missing(s.id.clone()),
            Ok(Dumped::Bytes(b)) => decide::NewestSystem::Doc(
                s.id.clone(),
                String::from_utf8(b)
                    .map_err(|_| "not UTF-8".to_string())
                    .and_then(|t| bko_holt::json::parse(&t).map_err(|e| format!("{e:?}"))),
            ),
            Err(e) if crate::run::parse_lost_from_index(&e) => {
                lost.get_or_insert_with(|| s.id.clone());
                continue;
            }
            Err(e) => return Err(failed("snapshot_read", e)),
        };
        if decide::passes_over(s, &read) {
            passed.get_or_insert(read);
            continue;
        }
        return Ok(read);
    }
    Ok(passed
        .or_else(|| {
            lost.map(|id| {
                decide::NewestSystem::Doc(
                    id,
                    Err("its tree is no longer in the repository's index".into()),
                )
            })
        })
        .unwrap_or(decide::NewestSystem::NoSnapshot))
}

/// The password in the work folder's NAME (0600, in RAM), for rustic-bko;
/// the one an earlier try left there zeroed first (it is often the
/// password but for a letter).
fn password_file(work: &Path, name: &str, pw: &str) -> Result<PathBuf, Stop> {
    let p = work.join(name);
    if let Ok(m) = p.symlink_metadata() {
        if m.is_file() {
            crate::run::zero_file(&p, m.len());
        }
    }
    state::write_file(work, name, pw.as_bytes()).map_err(|e| failed("work", e))?;
    Ok(p)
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
    match stop {
        Some(f) if f.load(Ordering::SeqCst) => Err(Stop::new(
            Exit::Failed,
            "interrupted",
            "stopped by a signal",
        )),
        _ => Ok(()),
    }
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
    use std::os::unix::fs::MetadataExt;
    let dir = words.parent().unwrap_or(Path::new("/"));
    let real = std::fs::canonicalize(dir).map_err(|e| {
        bad_answer(format!(
            "recovery_words_file {}: {}: {e}",
            words.display(),
            dir.display()
        ))
    })?;
    let under = |base: &Path| std::fs::canonicalize(base).is_ok_and(|b| real.starts_with(b));
    if run.is_some_and(under) {
        return Err(bad_answer(format!(
            "recovery_words_file {} is in setup's own folder, which is gone when setup ends: name a file elsewhere",
            words.display()
        )));
    }
    if let Some(top) = top {
        // A mount's root: its file system by device; else (a test's
        // folder) by path.
        let dev = |p: &Path| std::fs::metadata(p).map(|m| m.dev()).ok();
        let mount_root = dev(top).is_some() && top.parent().and_then(dev) != dev(top);
        let on_target = if mount_root {
            dev(&real) == dev(top)
        } else {
            under(top)
        };
        if on_target {
            return Err(bad_answer(format!(
                "recovery_words_file {} is on the backup drive: the words would lie in the clear beside the repository they open; name a file elsewhere",
                words.display()
            )));
        }
    }
    Ok(())
}

/// This machine's DMI system UUID and the one the newest snapshot's
/// system.json NEWEST names, when both are known and differ.
fn other_dmi(full: &Value, newest: &decide::NewestSystem) -> Option<(String, String)> {
    let decide::NewestSystem::Doc(_, Ok(v)) = newest else {
        return None;
    };
    let ours = full
        .str_at(&["host", "dmi", "product_uuid"])
        .filter(|s| !s.is_empty())?;
    let theirs = v
        .str_at(&["machine", "dmi", "system_uuid"])
        .filter(|s| !s.is_empty())?;
    (!ours.eq_ignore_ascii_case(theirs)).then(|| (theirs.to_string(), ours.to_string()))
}

#[allow(
    clippy::too_many_lines,
    reason = "Setup's steps, one after another, as the spec lists them"
)]
fn steps(
    h: &mut dyn SetupHost,
    o: Options,
    ask: &mut dyn Ask,
    rep: &mut Report,
    started: &mut bool,
) -> Result<Done, Stop> {
    // 1. Refused early, before anything is written.
    h.start(Start::Setup, &mut |l| rep.say(l))?;
    *started = true;
    let stop = h.stop_flag();
    // One bundle on a machine: which, before anything else.
    let (exe, bytes) = h.running()?;
    let places = h.places();
    let kind = places.for_setup(&exe)?;
    let home = places.folder(kind).to_path_buf();
    // A container, among the rest "Refused in v1" names: special::check.
    let sched = h.scheduler()?;
    let paths = h.paths().clone();
    let prev = previous(&paths.state, rep)?;
    rep.say("reading the layout (bko-holt dump)");
    let full = dump(h, &[])?;
    crate::special::check(&full, &h.special())?;
    // 2. The bundle: found, checked, and where it goes closed to others,
    // now; installed once the repository is judged.  The package's is
    // where it stays.
    let named = ask.bundle();
    let from = if kind == Kind::Package {
        if let Some(b) = named.filter(|b| places.kind_of(&b.join(install::BACKUP)) != Some(kind)) {
            return Err(bad_answer(format!(
                "the answers' `bundle` is {}, but this is the package's bko-backup, whose bundle is {}: leave `bundle` out",
                b.display(),
                home.display()
            )));
        }
        Origin::Package(install::in_place(&home, &bytes)?)
    } else {
        let folder = named
            .or_else(|| exe.parent().map(Path::to_path_buf))
            .ok_or_else(|| failed("bundle", "the running program has no folder"))?;
        let src = install::find(&folder, install::arch())?;
        install::check_places(&home, h.links().as_ref())?;
        Origin::Tarball(src)
    };
    let links = h.links();
    let link_in = links.as_ref().filter(|_| kind == Kind::Local);
    // The install ID: the earlier one, unless --new-id; that of the
    // repository an earlier setup made and didn't finish; else one made
    // now (a local store's `root-<uuid>` folder may yet be adopted).
    let made = prev
        .made
        .as_ref()
        .filter(|m| m.made)
        .filter(|m| o.new_id || prev.id.as_ref().is_none_or(|p| *p == m.install_id));
    let mut install_id = match (&prev.id, o.new_id, made) {
        (p, _, Some(m)) if p.as_ref() != Some(&m.install_id) => {
            rep.note(format!(
                "install ID {}: that of the repository ({}) an earlier setup made and didn't finish",
                m.install_id, m.repository_id
            ));
            m.install_id.clone()
        }
        (Some(id), false, _) => {
            rep.say(&format!("install ID {id} (setup's earlier one)"));
            id.clone()
        }
        (Some(old), true, _) => {
            let id = InstallId::new_random().map_err(|e| failed("install_id", e))?;
            rep.note(format!("--new-id: install ID {id} replaces {old}"));
            id
        }
        (None, _, _) => InstallId::new_random().map_err(|e| failed("install_id", e))?,
    };
    // A machine set up for the first time may be one a stick backed up:
    // its folder on the store is `root-<uuid>` (open question 18).
    // --new-id is a machine that isn't the one backed up.
    let fresh_id = prev.id.is_none() && !o.new_id && made.is_none();
    let mut from_root = false;
    // 4 (asked first). The target.
    let facts = h.facts()?;
    let all: Vec<String> = facts.disks.keys().cloned().collect();
    let needed = h.needed(&all);
    let offers = target_offers(&facts, &needed);
    let suggest = format!("/{install_id}");
    let chosen = loop {
        let answer = ask.target(&offers, &suggest)?;
        let e = match check_target(&answer, &facts, &needed) {
            Ok(picked) => {
                let held = match &picked {
                    Chosen::Local {
                        holds: Some(at),
                        holds_data_ok: false,
                        ..
                    } => Some(at.clone()),
                    _ => None,
                };
                let Some(at) = held else {
                    break picked;
                };
                if !ask.interactive() {
                    return Err(bad_answer(format!(
                        "the target's file system is {at}: its own files would be in no backup; target.holds_data_ok true takes it all the same"
                    )));
                }
                if ask.confirm(&format!(
                    "That file system is {at}: as the backup's target, its own files are in no backup. Take it all the same?"
                ))? {
                    break picked;
                }
                continue;
            }
            Err(e) => e,
        };
        if ask.interactive() && e.exit != Exit::Failed {
            ask.show(&e.text);
        } else {
            return Err(e);
        }
    };
    // A rest-server's login: its password, asked for apart from the URL.
    let mut login = match &chosen {
        Chosen::Rest { url } if state::has_login(url) => Some(ask.login_password(url)?),
        _ => None,
    };
    let (target_uuid, target_disks) = match &chosen {
        Chosen::Local { uuid, disks, .. } => (Some(uuid.clone()), disks.clone()),
        Chosen::Rest { .. } => (None, Vec::new()),
    };
    if let Chosen::Local {
        holds: Some(at), ..
    } = &chosen
    {
        rep.note(format!(
            "the target's file system is {at}: its own files are in no backup"
        ));
    }
    // 3. What is backed up.
    let survey = disks::survey(&facts, &needed, target_uuid.as_deref());
    let earlier = Setup {
        left_out: prev.config.as_ref().map_or(&[], |c| &c.left_out),
        target_uuid: None,
    };
    let mut rec = choose_disks(&survey, &target_disks, &earlier, ask, rep)?;
    // The dry run's checks, on the layout as runs dump it.
    let layout = dump(h, &rec.ids)?;
    // Decision 11, on the volumes runs will back up.
    let token_only = decide::token_only(&layout);
    if !token_only.is_empty() {
        return Err(decide::token_only_stop(&token_only));
    }
    let layout = tree::blank::marked(layout, &mut |dev| h.blank(dev));
    let stays = leave_out_uncovered(
        &layout,
        target_uuid.as_deref(),
        &earlier,
        &mut rec.left_out,
        ask,
    )?;
    let setup_view = Setup {
        left_out: &rec.left_out,
        target_uuid: target_uuid.as_deref(),
    };
    // A pool or array with a removable disk too, which can't be recorded, is
    // `others`'s to judge: load refuses half of one, and setup only says so.
    let recorded = tree::coverage::recorded_disks(&layout);
    let planned = if tree::others::in_part(&recorded, &facts) {
        tree::plan(&layout, &setup_view)
    } else {
        tree::plan_restorable(&layout, &setup_view)
    };
    let plan = planned.map_err(|mut e| {
        if stays && !ask.interactive() {
            e.text.push_str(
                "\n(disks.leave_out in the answers takes the UUID, PARTUUID or ZFS dataset)",
            );
        }
        e
    })?;
    ask.disks_done(&survey)?;
    for l in earlier.left_out {
        if !still_left_out(l, &layout, &setup_view) {
            rep.note(format!(
                "config.json left out {}: it is no longer left out",
                l.shown()
            ));
        }
    }
    for l in &plan.said {
        rep.note(l.clone());
    }
    for l in h.others(&layout, &setup_view)? {
        rep.note(l);
    }
    // As a run would list its snapshots now (a listed file system read
    // live shown as it must come out).
    let snap_facts = h.snap_facts(&layout, &plan);
    let sp = crate::snap::plan(&layout, &plan, &snap_facts, &Room::default());
    for l in &sp.said {
        rep.note(l.clone());
    }
    let capture = crate::snap::capture(&sp, None, &std::collections::BTreeSet::new());
    rep.say("what a backup captures, and how:");
    for c in &capture {
        rep.say(&format!("  {} ({}): {}", c.path, c.fstype, c.how.as_str()));
    }
    rep.say(&crate::run::report::capture_line(&capture));
    rep.say(&format!(
        "rustic-bko's cache, {}, and the rescue images kept in {} are left out of the backup (the folders kept)",
        paths.cache.display(),
        crate::run::IMAGES
    ));
    // 2. The bundle written beside the installed one and checked: setup
    // runs its rustic-bko; it goes in place once the repository is judged
    // and made (dropped before then: removed).  Setup runs a copy of its
    // rustic-bko, as checked here.
    let staged = match from {
        Origin::Tarball(src) => install::stage(&src, &home, link_in, &bytes)?,
        Origin::Package(staged) => staged,
    };
    let programs = bundle::open(staged.dir(), &paths.work)?;
    if kind == Kind::Package {
        // (It may have been upgraded since it was checked above.)
        bundle::same_round(&programs, &bko_holt::bytes::sha256_hex(&bytes))?;
    }
    let rustic_exe = programs.rustic;
    // 4. The target reached, the store opened.  This machine's folder on a
    // store is made only when its repository is.
    let mut store: Option<Store> = None;
    let mut top: Option<PathBuf> = None;
    let mut repo: Option<Repo> = match &chosen {
        Chosen::Local { uuid, dev, .. } => {
            let Some(at) = h.mount_target(uuid, false, &mut |l| rep.say(l))? else {
                return Err(Stop::new(
                    Exit::Deferred,
                    "target_absent",
                    format!("the backup drive (file system UUID {uuid}) isn't plugged in"),
                ));
            };
            match h.fs_type(&at) {
                Some(t) if TARGET_TYPES.contains(&t.as_str()) => {}
                t => {
                    return Err(Stop::new(
                        Exit::Refused,
                        "target_type",
                        format!(
                            "the backup drive's file system ({dev}) is {}: one of {} is needed",
                            t.as_deref().unwrap_or("of a type that can't be told"),
                            TARGET_TYPES.join(", ")
                        ),
                    ));
                }
            }
            // How each backup's system.json names the drive (never by
            // where it is mounted: BB10's proof, finding 1).
            let drive = crate::system::Drive::new(uuid, h.drive_facts(uuid), "");
            rep.say(&format!(
                "the backup drive is {}: each backup's system.json names it by these, and the rescue stick finds it by them, read-only, wherever it is plugged in{}",
                drive.words(),
                if drive.luks_uuid.is_some() { " and unlocked" } else { "" }
            ));
            if let Some(luks) = &drive.luks_uuid {
                for l in offers::drive_luks_lines(&full, luks) {
                    rep.note(l);
                }
            }
            if facts
                .fstab
                .iter()
                .any(|e| tree::others::waited_for(e) && facts.resolve.get(&e.spec) == Some(dev))
                && target_disks.iter().any(|d| {
                    facts
                        .disks
                        .get(d)
                        .is_some_and(|x| !(x.removable || x.usb || x.sd))
                })
            {
                rep.note(format!(
                    "the backup drive's fstab line lacks nofail: the restored system would stop at boot waiting for {dev}: add nofail"
                ));
            }
            let now = bko_holt::report::rfc3339(u64::try_from(h.now()).unwrap_or(0));
            let s = Store::open(&at, &now).map_err(|e| failed("store", e))?;
            if fresh_id {
                match root_uuid(&layout) {
                    Some(u) => {
                        let rid = InstallId::parse(&format!("root-{u}"))
                            .map_err(|e| failed("install_id", e))?;
                        if s.machine_existing(&rid)
                            .map_err(|e| failed("store", e))?
                            .is_some()
                        {
                            rep.note(format!(
                                "the store has a folder for this root file system ({rid}, a stick backup's): taken as this machine's install ID"
                            ));
                            install_id = rid;
                            from_root = true;
                        }
                    }
                    None => rep.say("the root file system has no UUID to look for a stick backup's root-<uuid> folder by"),
                }
                rep.say("a plugged-in stick's root-<uuid> folder isn't looked for (bko-backup.md's open question 18: not built)");
            }
            let existing = s
                .machine_existing(&install_id)
                .map_err(|e| failed("store", e))?;
            let r = if let Some(m) = existing {
                rep.say(&format!(
                    "the repository goes in {} on the backup drive (mounted at {} for now)",
                    crate::store::repo_from_top(&install_id),
                    at.display()
                ));
                let pinned = h.pin(&m).map_err(|e| failed("store", e))?;
                Some(Repo::local(pinned).map_err(|e| failed("store", e))?)
            } else {
                rep.say(&format!(
                    "the store has no folder for {install_id} yet: a new repository goes in it"
                ));
                None
            };
            store = Some(s);
            top = Some(at);
            r
        }
        Chosen::Rest { url } => Some(
            match &login {
                Some(pw) => Repo::rest_with_password(url, pw.as_str()),
                None => Repo::rest(url),
            }
            .map_err(|e| failed("target", e))?,
        ),
    };
    let mut shown = repo.as_ref().map(Repo::shown).unwrap_or_default();
    let rest = matches!(chosen, Chosen::Rest { .. });
    rep.say(&format!("install ID {install_id}"));
    // 5. The repository.
    let rustic = |pwf: PathBuf, repo: Repo| -> Result<Rustic, Stop> {
        let mut r = Rustic::new(rustic_exe.clone(), &paths.work, pwf, repo, Cache::None)
            .map_err(|e| failed("rustic", e))?;
        if let Some(f) = stop {
            r.stop_on(f);
        }
        Ok(r)
    };
    let probe_pw = probe_password(h);
    let probe_file = password_file(&paths.work, "probe-password", &probe_pw)?;
    let mut probe = rustic(
        probe_file.clone(),
        repo.as_ref().map_or_else(
            || Repo::local(paths.work.join("no-repository")).map_err(|e| failed("rustic", e)),
            |r| Ok(r.again()),
        )?,
    )?;
    let version = probe.gate().map_err(|e| failed("rustic_version", e))?;
    rep.say(&format!("rustic-bko: {version}"));
    let there = repo.is_some()
        && loop {
            break match probe.probe() {
                Probe::WrongPassword | Probe::Opens(_) => true,
                Probe::NoConfig => {
                    // rustic-bko can't tell a refused login from no repository:
                    // a person is asked now, not told by a failed init once
                    // every question is answered and the words written down.
                    if let (Some(_), Chosen::Rest { url }) = (&login, &chosen) {
                        stopped(stop)?;
                        if ask.interactive() && ask.login_again(&shown)? {
                            let pw = ask.login_password(url)?;
                            let again = Repo::rest_with_password(url, pw.as_str())
                                .map_err(|e| failed("target", e))?;
                            probe = rustic(probe_file.clone(), again.again())?;
                            repo = Some(again);
                            login = Some(pw);
                            continue;
                        }
                        rep.note(format!(
                        "the server at {shown} has no repository there, or refused the login: a new repository is made there, which fails if it was the login"
                    ));
                    }
                    false
                }
                Probe::Unreachable(why) => {
                    return Err(Stop::new(
                        Exit::Deferred,
                        "target_absent",
                        format!("the server at {shown} can't be reached ({why})"),
                    ));
                }
                Probe::Failed(f) => return Err(failed("repository_failed", f)),
            };
        };
    drop(probe);
    let rest_url = repo.as_ref().and_then(Repo::rest_url_bytes).map(Zeroed);
    // The password, and an existing repository opened and judged, before
    // anything else is asked; a new one is made only once every question
    // is answered and the recovery words are written down.
    let (opened, pw) = if let (true, Some(rp)) = (there, repo.as_ref()) {
        let mut attempt = 0;
        let (r, pw, id) = loop {
            let pw = ask.password(attempt)?;
            let r = rustic(
                password_file(&paths.work, "setup-password", pw.as_str())?,
                rp.again(),
            )?;
            match r.probe() {
                Probe::Opens(c) => break (r, pw, c.id),
                Probe::WrongPassword => attempt += 1,
                p => {
                    return Err(decide::probe_result(p, &shown, rest)
                        .err()
                        .unwrap_or_else(|| failed("repository_failed", "the repository")));
                }
            }
            stopped(stop)?;
        };
        stopped(stop)?;
        let snaps = r.snapshots().map_err(|e| failed("snapshots", e))?;
        let newest = newest_system(&r, &snaps)?;
        decide::install_id_check(&newest, &install_id)?;
        if from_root {
            if let Some((theirs, ours)) = other_dmi(&full, &newest) {
                return Err(Stop::new(
                    Exit::Refused,
                    "another_machine",
                    format!(
                        "the store's folder {install_id} (this root file system's UUID) holds backups of a machine whose DMI system UUID is {theirs}; this one's is {ours}: a copy of that machine (a clone or one VM image)? `bko-backup setup --new-id` gives this one a folder of its own"
                    ),
                ));
            }
        }
        if newest == decide::NewestSystem::NoSnapshot {
            if made.is_some_and(|m| m.install_id == install_id && m.repository_id == id) {
                rep.note(format!(
                    "the empty repository at {shown} ({id}) is the one an earlier setup made and didn't finish: taken"
                ));
            } else if !ask.adopt_empty(&shown)? {
                return Err(Stop::new(
                    Exit::Refused,
                    "not_adopted",
                    format!(
                        "the repository at {shown} has no backup yet and wasn't taken as this machine's: choose another target"
                    ),
                ));
            } else {
                rep.note(format!("adopted the empty repository at {shown} ({id})"));
            }
        } else {
            rep.note(format!(
                "adopted the repository at {shown} ({id}): its newest backup is this machine's"
            ));
        }
        (Some((r, id)), pw)
    } else {
        (None, ask.new_password()?)
    };
    // 6. The keyboard the password was typed on.
    let kb_offers = offers::keyboards(&full);
    let keyboard: Keyboard = ask.keyboard(&kb_offers)?;
    rep.say(&format!(
        "the password's keyboard: {}",
        offers::keyboard_shown(&keyboard)
    ));
    // 7. The hint.
    let hint = loop {
        let h_ = ask.hint()?;
        let hint = check_hint(h_.as_deref(), pw.as_str()).and_then(|x| match &login {
            Some(l) => check_hint(x.as_deref(), l.as_str()),
            None => Ok(x),
        });
        match hint {
            Ok(h_) => break h_,
            Err(e) if ask.interactive() => ask.show(&e),
            Err(e) => return Err(bad_answer(e)),
        }
    };
    if hint.is_some() {
        rep.say(HINT_WARNING);
    }
    // 8 (asked). A recovery key; setup's earlier one on this repository
    // makes another one no longer the default.
    let has_key = opened.as_ref().is_some_and(|(_, id)| {
        prev.config
            .as_ref()
            .is_some_and(|c| c.repository_id == *id && c.recovery_key)
            || prev
                .made
                .as_ref()
                .is_some_and(|m| m.repository_id == *id && m.recovery_key)
    });
    let make_key = ask.recovery(has_key)?;
    if make_key {
        if let Some(w) = ask.words_file() {
            check_words_file(&w, paths.work.parent(), top.as_deref())?;
        }
    }
    // 9. Excludes.
    let kept = prev
        .config
        .as_ref()
        .map(|c| c.excludes.clone())
        .unwrap_or_default();
    let excludes = ask.excludes(&kept)?;
    for e in &excludes {
        config::exclude_ok(e).map_err(bad_answer)?;
        rep.note(format!(
            "{e}'s contents are left out: a restore brings the folder back empty"
        ));
    }
    for k in kept.iter().filter(|k| !excludes.contains(k)) {
        rep.note(format!("config.json's exclude {k} is no longer kept"));
    }
    // 8. The recovery words, shown and typed back (or written to their
    // file), before a new repository is made: one that fails here leaves
    // none behind.
    let words = if make_key {
        let w = bko_holt::recovery::generate().map_err(|e| failed("recovery_key", e))?;
        ask.words(&w)?;
        Some(w)
    } else {
        None
    };
    // 5, a new repository: made now; then the recovery key added.
    let keyed = (|| -> Result<(Rustic, String, bool), Stop> {
        stopped(stop)?;
        let (r, cfg_id, made_new) = if let Some((r, id)) = opened {
            (r, id, false)
        } else {
            let rp = if let Some(rp) = repo.take() {
                rp
            } else {
                let s = store.as_ref().ok_or_else(|| failed("store", "no store"))?;
                let m = s.machine(&install_id).map_err(|e| failed("store", e))?;
                rep.say(&format!(
                    "the repository goes in {} on the backup drive{}",
                    crate::store::repo_from_top(&install_id),
                    top.as_ref()
                        .map(|t| format!(" (mounted at {} for now)", t.display()))
                        .unwrap_or_default()
                ));
                let pinned = h.pin(&m).map_err(|e| failed("store", e))?;
                Repo::local(pinned).map_err(|e| failed("store", e))?
            };
            shown = rp.shown();
            let r = rustic(
                password_file(&paths.work, "setup-password", pw.as_str())?,
                rp.again(),
            )?;
            repo = Some(rp);
            let c = r.init().map_err(|e| {
                // rustic-bko's own words name no login (see the probe above).
                failed(
                    "init_failed",
                    if login.is_some() {
                        format!(
                            "no repository could be made at {shown}: the server may have refused the login; check the user's name and its password, then run setup again ({e})"
                        )
                    } else {
                        e.to_string()
                    },
                )
            })?;
            // Setup again takes it, should anything below stop this one.
            let mark = Made {
                install_id: install_id.clone(),
                repository_id: c.id.clone(),
                recovery_key: false,
                made: true,
            };
            state::write_file(&paths.state, state::SETUP_MADE, made_json(&mark).as_bytes())
                .map_err(|e| {
                    failed(
                        "state",
                        format!("{e}; a new repository was made at {shown} ({})", c.id),
                    )
                })?;
            rep.say(&format!("made a new repository at {shown} ({})", c.id));
            (r, c.id, true)
        };
        let made_now = made_new.then_some((shown.as_str(), cfg_id.as_str()));
        if let (Some(w), Some(rp)) = (&words, repo.as_ref()) {
            add_recovery_key(&r, &rustic_exe, &paths.work, stop, w, &cfg_id, rp, rep)
                .map_err(|e| with_made(e, made_now))?;
            // Setup again knows the key is there, should this one stop.
            let mark = Made {
                install_id: install_id.clone(),
                repository_id: cfg_id.clone(),
                recovery_key: true,
                made: made_new
                    || made
                        .is_some_and(|m| m.install_id == install_id && m.repository_id == cfg_id),
            };
            if let Err(e) =
                state::write_file(&paths.state, state::SETUP_MADE, made_json(&mark).as_bytes())
            {
                rep.note(format!(
                    "setup couldn't note that it added a recovery key ({e}): if it stops before its end, the next setup doesn't know of the key and offers to make one; this key's 12 words open the repository all the same"
                ));
            }
        }
        Ok((r, cfg_id, made_new))
    })();
    let (_r, cfg_id, made_new) = match keyed {
        Ok(k) => k,
        Err(e) => {
            ask.words_unused();
            return Err(e);
        }
    };
    drop(words);
    let made_here = made_new.then(|| (shown.clone(), cfg_id.clone()));
    let made_ref = made_here.as_ref().map(|(s, i)| (s.as_str(), i.as_str()));
    let same_repo = prev
        .config
        .as_ref()
        .is_some_and(|c| c.repository_id == cfg_id);
    if let Some(c) = prev.config.as_ref().filter(|_| !same_repo) {
        rep.note(format!(
            "the repository is another than setup's earlier one ({}): runs go to {cfg_id} from now on",
            c.repository_id
        ));
    }
    // 8. Keys.
    let mut recovery_key = has_key;
    if make_key {
        if recovery_key {
            rep.note(
                "a new recovery key was added; the earlier one's words open the repository too",
            );
        }
        recovery_key = true;
    } else if recovery_key {
        rep.say("no new recovery key: the earlier one's words still open the repository");
    } else if made_new {
        rep.note("no recovery key: only the password opens the repository");
    } else {
        // An earlier setup may have added one and not have noted it.
        rep.note("no recovery key was made: only the password opens the repository, unless an earlier setup showed you 12 words for it, which then still open it");
    }
    for l in offers::luks_lines(&offers::luks(&layout)) {
        rep.say(&l);
    }
    // 10. Hooks: the databases running, an example for each server no
    // hook covers, the hooks kept and added (none by setup itself).
    let kept = prev
        .config
        .as_ref()
        .map(|c| c.hooks.clone())
        .unwrap_or_default();
    let dbs = h.databases();
    for d in &dbs {
        rep.say(&format!(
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
    let have = |t: &str| h.hook_tool(t);
    let pid_file = |d: &str| h.postmaster_pid(d);
    let env = crate::hook::ExampleEnv {
        have: &have,
        postmaster_pid: &pid_file,
    };
    let (hook_offers, no_offers) = crate::hook::offers(&dbs, &kept, &env);
    for n in no_offers {
        rep.note(n);
    }
    let dump_kept =
        crate::hook::backed_up(crate::hook::DUMP_DIR, &capture, &excludes, &rec.left_out);
    if !hook_offers.is_empty() && !dump_kept {
        rep.note(format!(
            "{} isn't backed up on this machine (left out or excluded): the examples' dumps would be in no backup; give them another folder",
            crate::hook::DUMP_DIR
        ));
    }
    let hooks = ask.hooks(&kept, &hook_offers)?;
    // Without a terminal, the examples for what the hooks still don't
    // cover go in the result (an answers file's `hooks` takes them).
    if !ask.interactive() {
        for o in crate::hook::offers(&dbs, &hooks, &env).0 {
            rep.note(format!(
                "an example hook for {} ({}): it dumps every database into {} before each backup; setup adds none by itself (an answers file's hooks):\n{}",
                o.db.unit,
                o.db.kind.as_str(),
                crate::hook::DUMP_DIR,
                o.hook.to_json().pretty()
            ));
        }
    }
    for k in &hooks {
        rep.say(&format!(
            "hook {}: pre {}, post {}, covers {} (timeout {} s, on_fail {})",
            k.name,
            k.pre
                .as_ref()
                .map_or_else(|| "none".to_string(), |a| a.join(" ")),
            k.post
                .as_ref()
                .map_or_else(|| "none".to_string(), |a| a.join(" ")),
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
    for l in crate::hook::refused(&hooks) {
        rep.note(format!("{l}; a run stops at it"));
    }
    for k in kept.iter().filter(|k| !hooks.contains(k)) {
        rep.note(format!("config.json's hook {} is no longer kept", k.name));
    }
    if hooks.is_empty() {
        rep.say("no hooks");
    }
    let would_cover: Vec<String> = hooks.iter().flat_map(|k| k.covers.clone()).collect();
    for w in crate::hook::warnings(&dbs, &capture, &would_cover, &[], &excludes, &rec.left_out) {
        rep.note(w);
    }
    // 11. The state, then what starts runs.
    let cfg = Config {
        target: match &chosen {
            Chosen::Local { uuid, .. } => Target::Local { uuid: uuid.clone() },
            Chosen::Rest { url } => Target::Rest { url: url.clone() },
        },
        repository_id: cfg_id.clone(),
        disks: rec.ids.clone(),
        left_out: rec.left_out.clone(),
        asked_all: true,
        excludes,
        hooks,
        keyboard_at_setup: Some(keyboard),
        password_hint: hint,
        recovery_key,
        keep: prev.config.as_ref().map_or_else(Keep::default, |c| c.keep),
        room: prev.config.as_ref().map_or_else(Room::default, |c| c.room),
    };
    // The config as a run reads it.
    Config::parse(&cfg.to_json().pretty()).map_err(|e| with_made(failed("config", e), made_ref))?;
    // 2. The bundle in place, now that the repository is judged and made.
    // (A package may have come since setup started.)
    stopped(stop).map_err(|e| with_made(e, made_ref))?;
    places.for_setup(&exe).map_err(|e| with_made(e, made_ref))?;
    for l in staged.commit(link_in).map_err(|e| with_made(e, made_ref))? {
        rep.say(&l);
    }
    // The state as one change: config.json last, an earlier password and
    // REST URL zeroed once replaced.
    stopped(stop).map_err(|e| with_made(e, made_ref))?;
    let sdir = &paths.state;
    let mut changes = state_changes(
        &install_id,
        pw.as_str().as_bytes(),
        rest_url.as_ref().map(|u| u.as_slice()),
        &cfg.to_json().pretty(),
    );
    let written = state::replace_all(sdir, &changes, &[state::PASSWORD, state::REST_URL]);
    for (_, c) in &mut changes {
        if let state::Change::Write(b) = c {
            b.fill(0);
        }
    }
    written.map_err(|e| with_made(failed("state", e), made_ref))?;
    // The mark of a repository made and not finished: this one is.
    if let Err(e) = state::remove_file(sdir, state::SETUP_MADE) {
        rep.note(format!("{e} (setup again passes over it)"));
    }
    state::load(sdir)?;
    rep.say(&format!("wrote {}", sdir.display()));
    if !prev.lvm_live.is_empty() {
        rep.say(&format!(
            "removed {}: {} snapshotted again from the next run",
            sdir.join(state::LVM_LIVE).display(),
            prev.lvm_live
                .iter()
                .map(|l| format!("{} ({})", l.lv, l.path))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    // The timer and the cron line run the bundle's own bko-backup, the
    // file `bundle::verify` checks; the sbin link is for people to type.
    let run_exe = home.join(install::BACKUP);
    if kind == Kind::Package {
        if let Some(l) = links.and_then(|l| install::first_on_path(&l.sbin, &run_exe)) {
            rep.note(l);
        }
    }
    let seed = u32::from_le_bytes(h.random());
    stopped(stop)?;
    let stop_s = schedule::stop_timeout_s(&cfg.hooks);
    for l in h.schedule(&sched, &run_exe, seed, stop_s)? {
        rep.say(&l);
    }
    // A signal that came since is no reason to undo setup, but no first
    // run starts after it.
    let first_run = if stopped(stop).is_err() {
        rep.note("a signal came: no first run now");
        false
    } else {
        ask.first_run()?
    };
    Ok(Done {
        install_id,
        repository_id: cfg_id,
        first_run,
    })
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
    let Some(h) = hint.map(str::trim).filter(|h| !h.is_empty()) else {
        return Ok(None);
    };
    if h.chars().any(char::is_control) {
        return Err("a hint is one line".into());
    }
    config::hint(h)?;
    let (hl, pl) = (h.to_lowercase(), pw.to_lowercase());
    if hl.contains(&pl) || (pl.len() >= 4 && pl.contains(&hl) && hl.len() * 2 >= pl.len()) {
        return Err("the hint gives the password away: anyone with the stick can read it".into());
    }
    Ok(Some(h.to_string()))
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
    let mut pw = bko_holt::recovery::password(w);
    let written = password_file(work, "recovery-password", &pw);
    bko_holt::recovery::zeroize_string(&mut pw);
    let file = written?;
    let done = (|| {
        r.key_add(&file).map_err(|e| failed("key_add", e))?;
        let mut check = Rustic::new(
            rustic_exe.clone(),
            work,
            file.clone(),
            repo.again(),
            Cache::None,
        )
        .map_err(|e| failed("rustic", e))?;
        if let Some(f) = stop {
            check.stop_on(f);
        }
        match check.probe() {
            Probe::Opens(c) if c.id == repository_id => Ok(()),
            p => Err(failed(
                "recovery_key",
                format!("the recovery key was added, but doesn't open the repository ({p:?})"),
            )),
        }
    })();
    if let Ok(m) = file.symlink_metadata() {
        crate::run::zero_file(&file, m.len());
    }
    let _ = std::fs::remove_file(&file);
    done?;
    rep.say("a recovery key was added to the repository: its 12 words open it without the password, and are stored nowhere");
    Ok(())
}

/// `bko-backup setup` on this machine.
///
/// # Errors
///
/// As `setup`; off Linux, refused.
pub fn on_this_machine(answers: Option<&str>, o: &Options, rep: &mut Report) -> Result<Done, Stop> {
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

    const NOTHING: Setup<'static> = Setup {
        left_out: &[],
        target_uuid: None,
    };

    #[test]
    fn hints() {
        assert_eq!(check_hint(None, "pw"), Ok(None));
        assert_eq!(check_hint(Some("  "), "pw"), Ok(None));
        assert_eq!(
            check_hint(Some(" the blue notebook "), "correct horse"),
            Ok(Some("the blue notebook".into()))
        );
        assert!(check_hint(Some("it is Correct Horse!"), "correct horse").is_err());
        assert!(check_hint(Some("correct hor"), "correct horse").is_err());
        assert!(check_hint(Some("a\tb"), "x").is_err());
        assert!(check_hint(Some(&"x".repeat(config::HINT_MAX + 1)), "pw").is_err());
        // A short word the password holds is no giveaway.
        assert!(check_hint(Some("cor"), "correct horse").is_ok());
    }

    /// Debian's layout with an ext4 on each of three more partitions, vda21
    /// to vda23, that nothing mounts; the last two have the same UUID.
    fn three_more() -> Value {
        use crate::tree::tests::{add, corpus, part};
        const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
        let mut l = corpus("debian13-4kn");
        let fs = r#"{"type": "ext4", "usage": "filesystem", "uuid": "e-1"}"#;
        add(
            &mut l,
            &["storage", "disks", "0", "partitions"],
            &format!(
                "[{},{},{}]",
                part(21, LINUX, &fs.replace("e-1", "n-1"), ""),
                part(22, LINUX, fs, ""),
                part(23, LINUX, fs, "")
            ),
        );
        l
    }

    /// An earlier install ID that a stopped setup left as `install-id.old`
    /// goes at the next setup, though that one keeps the ID: a later setup
    /// that fails doesn't put it over the newer one.
    #[test]
    fn a_left_install_id_goes_at_the_next_setup() {
        let t = bko_holt::testutil::TempDir::new("bkob-setup-left-id");
        let d = t.path().join("backotter");
        let id =
            |n: u8| InstallId::parse(&format!("0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f{n}")).unwrap();
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap();
        let secrets = [state::PASSWORD, state::REST_URL];
        // A setup with a new ID, killed before its password was in place.
        state::write_install_id(&d, &id(2)).unwrap();
        for (n, b) in [
            ("install-id.old", format!("{}\n", id(1))),
            (state::PASSWORD, "old horse".into()),
            (state::CONFIG, "{}".into()),
            ("config.json.staged", "{}".into()),
        ] {
            state::write_file(&d, n, b.as_bytes()).unwrap();
        }
        // The next reads that ID as the earlier one, and keeps it.
        state::replace_all(
            &d,
            &state_changes(&id(2), b"new horse", None, "{}"),
            &secrets,
        )
        .unwrap();
        assert!(!d.join("install-id.old").exists());
        // A later one with another ID fails: config.json's place is a folder.
        std::fs::remove_file(d.join(state::CONFIG)).unwrap();
        std::fs::create_dir(d.join(state::CONFIG)).unwrap();
        let e = state::replace_all(
            &d,
            &state_changes(&id(3), b"third horse", None, "{}"),
            &secrets,
        )
        .unwrap_err();
        assert!(e.contains(state::CONFIG), "{e}");
        assert_eq!(read(state::INSTALL_ID), format!("{}\n", id(2)));
        assert_eq!(read(state::PASSWORD), "new horse");
    }

    fn partuuid(n: u32) -> String {
        format!("bc000000-0000-4000-8000-0000000000{n}")
    }

    /// What leaves out the ext4 with a UUID that another has too.
    fn held(partuuid: String) -> config::LeftOutId {
        config::LeftOutId::Held {
            partuuid,
            holds: "ext4 e-1".into(),
        }
    }

    /// QA 22: each thing no backup would have is asked about, and those
    /// left out go into the config by a name that lasts; one that stays is
    /// refused.
    #[test]
    fn leave_out_asked_about() {
        use crate::config::LeftOutId;
        use answers::Answers;
        use ask::FromFile;
        let l = three_more();
        let ask = |leave: &[&str]| {
            let names: Vec<String> = leave.iter().map(|x| format!("{x:?}")).collect();
            let a = Answers::parse(&format!(
                r#"{{"format": "bko-backup-answers", "schema": 1, "keyboard": "ssh", "recovery_key": false,
                    "target": {{"kind": "local", "uuid": "u"}}, "password_file": "/pw",
                    "disks": {{"leave_out": [{}]}}}}"#,
                names.join(",")
            ))
            .unwrap();
            let mut lo = Vec::new();
            let stays =
                leave_out_uncovered(&l, None, &NOTHING, &mut lo, &mut FromFile::new(a)).unwrap();
            let r = tree::plan(
                &l,
                &Setup {
                    left_out: &lo,
                    target_uuid: None,
                },
            );
            assert_eq!(stays, r.is_err());
            lo.into_iter().map(|l| l.id).collect::<Vec<_>>()
        };
        assert_eq!(ask(&[]), []);
        assert_eq!(
            ask(&["N-1", &partuuid(22), &partuuid(23)]),
            [
                LeftOutId::Uuid("n-1".into()),
                held(partuuid(22)),
                held(partuuid(23))
            ]
        );
        assert_eq!(ask(&["n-1"]), [LeftOutId::Uuid("n-1".into())]);
        // Setup again: Enter alone keeps out what config.json leaves out,
        // and nothing else.
        let before = [
            LeftOutId::Uuid("N-1".into()),
            held(partuuid(22).to_uppercase()),
        ]
        .map(|id| LeftOut { id, path: None });
        let earlier = Setup {
            left_out: &before,
            target_uuid: None,
        };
        let mut lo = Vec::new();
        let (stays, _) = ask::tests::at_terminal("\n\n\n", |t| {
            leave_out_uncovered(&l, None, &earlier, &mut lo, t)
        });
        assert!(stays.unwrap());
        let ids: Vec<LeftOutId> = lo.into_iter().map(|l| l.id).collect();
        assert_eq!(ids, [LeftOutId::Uuid("n-1".into()), held(partuuid(22))]);
    }

    /// QA 22 and 46: what config.json left out on a partition that has
    /// something else on it now is asked about as new, Enter leaving nothing
    /// out; and it is still left out by whatever name it goes now.
    #[test]
    fn a_partition_left_out_before_and_formatted_since() {
        use crate::config::LeftOutId;
        let l = three_more();
        let entry = |id| [LeftOut { id, path: None }];
        let nothing_on = |n| entry(LeftOutId::Partuuid(partuuid(n)));
        let earlier = nothing_on(22);
        let earlier = Setup {
            left_out: &earlier,
            target_uuid: None,
        };
        let mut lo = entry(LeftOutId::Uuid("n-1".into())).to_vec();
        let (stays, shown) = ask::tests::at_terminal("\n", |t| {
            leave_out_uncovered(&l, None, &earlier, &mut lo, t)
        });
        assert!(stays.unwrap() && lo.len() == 1, "{shown}");
        assert!(shown.contains("Leave it out all the same?"), "{shown}");
        for (n, now, still) in [
            (22, held(partuuid(22)), true),
            (22, held(partuuid(23)), false),
            (21, LeftOutId::Uuid("N-1".into()), true),
            (21, LeftOutId::Uuid("e-1".into()), false),
        ] {
            let left_out = entry(now);
            let now = Setup {
                left_out: &left_out,
                target_uuid: None,
            };
            let was = &nothing_on(n)[0];
            assert_eq!(still_left_out(was, &l, &now), still, "{n} {left_out:?}");
        }
    }

    /// QA 9+22 and 46: Enter keeps out what load can't make, too, which stops
    /// setup only until it is left out.
    #[test]
    fn what_load_can_not_make_left_out_before() {
        use crate::tree::tests::{add, corpus, leave_all_out, part};
        for held in [
            r#"{"type": "geli", "usage": "crypto", "version": 7}"#,
            r#"{"type": "bcache", "usage": "other", "uuid": "c-1", "role": "backing"}"#,
            r#"{"type": "xfs", "usage": "filesystem", "uuid": "x-1", "realtime_blocks": 4096}"#,
        ] {
            let mut l = corpus("debian13-4kn");
            let p = part(31, "0fc63daf-8483-4772-8e79-3d69d8477de4", held, "");
            add(
                &mut l,
                &["storage", "disks", "0", "partitions"],
                &format!("[{p}]"),
            );
            let before = leave_all_out(&l);
            let earlier = Setup {
                left_out: &before,
                target_uuid: None,
            };
            let mut lo = Vec::new();
            let (stays, shown) = ask::tests::at_terminal("\n", |t| {
                leave_out_uncovered(&l, None, &earlier, &mut lo, t)
            });
            assert!(!stays.unwrap(), "{shown}");
            assert_eq!((lo.len(), &lo), (1, &before), "{shown}");
            assert!(shown.contains("Still leave it out?"), "{shown}");
        }
    }

    /// QA 22 and 46: a disk whose every file system config.json leaves out
    /// is offered so again; one with another on it is asked about anew.
    #[test]
    fn disks_left_out_before() {
        use crate::config::LeftOutId;
        let needed = vec![("vda".to_string(), "/".to_string())];
        let facts = disks::tests::facts();
        let survey = disks::survey(&facts, &needed, Some("u-sdc1"));
        let choose_of = |survey: &[disks::Disk], before: &[LeftOutId], typed: &str| {
            let before: Vec<LeftOut> = before
                .iter()
                .map(|id| LeftOut {
                    id: id.clone(),
                    path: None,
                })
                .collect();
            let earlier = Setup {
                left_out: &before,
                target_uuid: None,
            };
            let mut rep = Report::default();
            let (r, shown) = ask::tests::at_terminal(typed, |t| {
                choose_disks(survey, &[], &earlier, t, &mut rep)
            });
            let r = r.unwrap();
            let left: Vec<LeftOutId> = r.left_out.into_iter().map(|l| l.id).collect();
            (r.ids, left, shown.matches("Say r or l.").count())
        };
        let choose = |before: &[LeftOutId], typed: &str| choose_of(&survey, before, typed);
        let uuid = |u: &str| LeftOutId::Uuid(u.into());
        let tank = LeftOutId::Dataset("tank".into());
        // vdb (/srv and /data), the pool on vdd; vde's was recorded.
        let all = [uuid("U-VDB1"), uuid("u-vdb2"), tank.clone()];
        assert_eq!(
            choose(&all, "\n\nr\n"),
            (
                vec!["SA".to_string(), "vde".to_string()],
                vec![uuid("u-vdb1"), uuid("u-vdb2"), tank.clone()],
                0
            )
        );
        // /data is new.
        let (ids, left, again) = choose(&all[..1], "\nr\n\nl\nr\n");
        assert_eq!(ids, ["SA", "SB", "vde"]);
        assert_eq!((left, again), (vec![tank.clone()], 2));
        // The pool by its GUID now: one left out by its name is offered so
        // again, and stays left out; another pool of its name isn't.
        let mut by_guid = facts;
        by_guid.pool_guids.insert("tank".into(), "77".into());
        let survey = disks::survey(&by_guid, &needed, Some("u-sdc1"));
        let pool = |guid: &str| LeftOutId::Pool {
            name: "tank".into(),
            guid: guid.into(),
        };
        for (before, typed, again) in [
            (tank.clone(), "r\n\nr\n", 0),
            (pool("77"), "r\n\nr\n", 0),
            (pool("78"), "r\n\nl\nr\n", 1),
        ] {
            let (_, left, n) = choose_of(&survey, std::slice::from_ref(&before), typed);
            assert_eq!((left, n), (vec![pool("77")], again), "{before:?}");
        }
        let now = [LeftOut {
            id: pool("77"),
            path: None,
        }];
        let now = Setup {
            left_out: &now,
            target_uuid: None,
        };
        let none = bko_holt::json::parse("{}").unwrap();
        for (id, still) in [(tank, true), (pool("77"), true), (pool("78"), false)] {
            let l = LeftOut { id, path: None };
            assert_eq!(still_left_out(&l, &none, &now), still, "{l:?}");
        }
    }

    #[test]
    fn root_uuids() {
        let l = bko_holt::json::parse(
            r#"{"storage": {"disks": [{"name": "vda", "partitions": [
                {"name": "vda2", "mounted_at": ["/"], "content": {"type": "ext4", "uuid": "AB-12"}}]}]}}"#,
        )
        .unwrap();
        assert_eq!(root_uuid(&l).as_deref(), Some("AB-12"));
        let l = bko_holt::json::parse(r#"{"storage": {"disks": []}}"#).unwrap();
        assert_eq!(root_uuid(&l), None);
    }

    #[test]
    fn targets_offered_and_checked() {
        let f = disks::tests::facts();
        let needed = vec![("vda".to_string(), "/".to_string())];
        let o = target_offers(&f, &needed);
        assert!(o.iter().all(|x| !x.uuid.starts_with("u-vda")), "{o:?}");
        assert!(o.iter().any(|x| x.uuid == "u-sdc1"));
        let local = |u: &str| TargetAnswer::Local {
            uuid: u.into(),
            holds_data_ok: false,
        };
        let Ok(Chosen::Local {
            uuid,
            dev,
            disks,
            holds,
            ..
        }) = check_target(&local("U-SDC1"), &f, &needed)
        else {
            panic!("U-SDC1 is the USB drive's file system")
        };
        assert_eq!((uuid.as_str(), dev.as_str()), ("u-sdc1", "sdc1"));
        assert_eq!(disks, ["sdc"]);
        assert_eq!(holds, None, "a USB drive's files are in no backup anyway");
        // An internal disk's file system mounted at /srv (fstab names it):
        // its files would be backed up, as the target they are in none.
        let Ok(Chosen::Local { holds, .. }) = check_target(&local("u-vdb1"), &f, &needed) else {
            panic!("u-vdb1")
        };
        assert_eq!(holds.as_deref(), Some("/srv"));
        let Ok(Chosen::Local { holds, .. }) = check_target(&local("u-vdb2"), &f, &needed) else {
            panic!("u-vdb2")
        };
        assert_eq!(holds.as_deref(), Some("fstab's /data"));
        let vdb1 = o.iter().find(|x| x.uuid == "u-vdb1").unwrap();
        assert!(
            vdb1.shown.contains("mounted at /srv") && vdb1.shown.contains("in no backup"),
            "{vdb1:?}"
        );
        let sdc1 = o.iter().find(|x| x.uuid == "u-sdc1").unwrap();
        assert!(sdc1.shown.ends_with("mounted at /media/usb"), "{sdc1:?}");
        let e = check_target(&local("u-vda2"), &f, &needed).err().unwrap();
        assert_eq!((e.exit, e.code), (Exit::Refused, "target_on_recorded_disk"));
        let e = check_target(&local("nope"), &f, &needed).err().unwrap();
        assert_eq!(e.exit, Exit::Usage);
        assert!(e.text.contains("unlocked if it is encrypted"), "{e:?}");
        let rest = |u: &str| TargetAnswer::Rest {
            url: u.into(),
            login_password_file: None,
        };
        assert!(matches!(
            check_target(&rest("rest:http://nas:8000/m1"), &f, &needed),
            Ok(Chosen::Rest { .. })
        ));
        assert!(matches!(
            check_target(&rest("rest:http://m@nas:8000/m1"), &f, &needed),
            Ok(Chosen::Rest { .. })
        ));
        let e = check_target(&rest("rest:http://nas:8000/"), &f, &needed)
            .err()
            .unwrap();
        assert_eq!(e.exit, Exit::Usage);
        // A refused URL's password is never in the refusal.
        for url in [
            "rest:https://m:s3cret@nas/x",
            "rest:https://m:s3/cret@nas/x",
            "rest:https://m:s3?cret@nas/x",
            "rest:https://m:s3#cret@nas/x",
            "rest:https://m:s3\\cret@nas/x",
            "rest:https://m:s3@cret@nas/x",
        ] {
            let e = check_target(&rest(url), &f, &needed).err().unwrap();
            assert!(!e.text.contains("s3"), "{url}: {}", e.text);
            assert!(e.text.contains("m@"), "{url}: {}", e.text);
        }
    }

    /// The rest-server addresses setup takes are those bko-rescue opens (a
    /// table the test of its `place` reads too); a config.json with
    /// another is still read, and goes on backing up.
    #[test]
    fn rest_targets_bko_rescue_opens() {
        let f = disks::tests::facts();
        let table = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../holt/tests/rest-addresses.txt"
        ))
        .unwrap();
        for l in table.lines().filter(|l| !l.starts_with('#')) {
            let (opens, url) = l.split_once(' ').unwrap();
            let url = url.trim_start();
            let t = TargetAnswer::Rest {
                url: url.into(),
                login_password_file: None,
            };
            assert_eq!(check_target(&t, &f, &[]).is_ok(), opens == "yes", "{l}");
            let kept = format!(
                r#"{{"format": "bko-backup-config", "schema": 1, "disks": ["SA"], "repository_id": "{}",
                    "target": {{"kind": "rest", "url": "{url}"}}}}"#,
                "0".repeat(64)
            );
            assert!(Config::parse(&kept).is_ok(), "{l}");
        }
    }

    #[test]
    fn urls_shown() {
        assert_eq!(
            url_shown("rest:http://nas:8000/m1"),
            "rest:http://nas:8000/m1"
        );
        assert_eq!(url_shown("rest:https://m:pw@nas/x"), "rest:https://m@nas/x");
        assert_eq!(
            url_shown("rest:https://m:p/w@nas/x"),
            "rest:https://m@nas/x"
        );
        assert_eq!(url_shown("rest:https://m@nas/x"), "rest:https://m@nas/x");
    }

    #[test]
    fn left_out_on_a_needed_disk() {
        use crate::config::LeftOutId;
        // A pool across vda (needed) and vdd.
        let mut f = disks::tests::facts();
        f.pools
            .insert("tank".into(), vec!["vdd1".into(), "vda1".into()]);
        let needed = vec![("vda".to_string(), "/".to_string())];
        let survey = disks::survey(&f, &needed, Some("u-sdc1"));
        let vdd = survey.iter().find(|d| d.name == "vdd").unwrap();
        let (lo, _) = disks::leave_out(vdd).unwrap();
        assert_eq!(lo[0].id, LeftOutId::Dataset("tank".into()));
        let e = left_out_needed(&lo, &survey, vdd).unwrap();
        assert!(
            e.contains("which the system needs") && e.contains("record vdd"),
            "{e}"
        );
        let vdb = survey.iter().find(|d| d.name == "vdb").unwrap();
        let (lo, _) = disks::leave_out(vdb).unwrap();
        assert_eq!(left_out_needed(&lo, &survey, vdb), None);
    }

    /// QA 8: a btrfs on two disks the system doesn't need is asked about
    /// with each, and is recorded on both or left out on both; with one on
    /// USB, what setup says of that disk isn't that the btrfs is in no
    /// backup.
    #[test]
    fn a_file_system_on_two_disks() {
        use answers::Answers;
        use ask::FromFile;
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
        let needed = vec![("vda".to_string(), "/".to_string())];
        let ask = |f: &Facts, record: &str, leave: &str| {
            let survey = disks::survey(f, &needed, Some("u-sdc1"));
            let a = Answers::parse(&format!(
                r#"{{"format": "bko-backup-answers", "schema": 1, "keyboard": "ssh", "recovery_key": false,
                    "target": {{"kind": "local", "uuid": "u-sdc1"}}, "password_file": "/pw",
                    "disks": {{"record": [{record}], "leave_out": [{leave}]}}}}"#
            ))
            .unwrap();
            let mut rep = Report::default();
            let r = choose_disks(&survey, &[], &NOTHING, &mut FromFile::new(a), &mut rep);
            (r.map(|r| r.ids).map_err(|e| e.text), rep.said)
        };
        // vde holds nothing else; the pool on vdd left out.
        let (ids, _) = ask(&f, r#""SB", "vde""#, r#""tank""#);
        assert_eq!(ids.unwrap(), ["SA", "SB", "vde"]);
        let (ids, _) = ask(&f, "", r#""/srv", "/data", "tank""#);
        assert_eq!(ids.unwrap(), ["SA"]);
        // One of the two.
        let (e, _) = ask(&f, r#""SB""#, r#""/srv", "tank""#);
        let e = e.unwrap_err();
        assert!(
            e.contains("/srv is on vdb (M, 1 GiB, serial SB) too, which is recorded: record both disks or neither"),
            "{e}"
        );
        let (e, _) = ask(&f, r#""vde""#, r#""/srv", "/data", "tank""#);
        let e = e.unwrap_err();
        assert!(
            e.contains("/srv is on vdb (M, 1 GiB, serial SB) too, whose file systems are left out: record both disks or neither"),
            "{e}"
        );
        // Not named with vde: setup says so.
        let (e, _) = ask(&f, r#""SB""#, r#""tank""#);
        let e = e.unwrap_err();
        assert!(
            e.contains("neither record vde") && e.contains("/srv"),
            "{e}"
        );
        // vde a USB disk.
        f.disks.get_mut("vde").unwrap().usb = true;
        f.fstab.retain(|e| e.file != "/srv");
        let (ids, notes) = ask(&f, r#""SB""#, r#""tank""#);
        assert_eq!(ids.unwrap(), ["SA", "SB"]);
        assert!(!notes.iter().any(|n| n.contains("/srv")), "{notes:#?}");
    }

    #[test]
    fn words_files() {
        let t = bko_holt::testutil::TempDir::new("bkob-words");
        let tp = t.path();
        let run = tp.join("run");
        let drive = tp.join("drive");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::create_dir_all(&drive).unwrap();
        check_words_file(&tp.join("words"), Some(&run), Some(&drive)).unwrap();
        check_words_file(&tp.join("words"), Some(&run), None).unwrap();
        let e = check_words_file(&run.join("words"), Some(&run), Some(&drive)).unwrap_err();
        assert!(e.text.contains("setup's own folder"), "{e:?}");
        let e = check_words_file(&drive.join("words"), Some(&run), Some(&drive)).unwrap_err();
        assert!(e.text.contains("backup drive"), "{e:?}");
        let e = check_words_file(&tp.join("none/words"), Some(&run), None).unwrap_err();
        assert_eq!(e.exit, Exit::Usage);
    }

    #[test]
    fn made_marks() {
        let m = Made {
            install_id: InstallId::parse("0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0").unwrap(),
            repository_id: "a".repeat(64),
            recovery_key: true,
            made: false,
        };
        assert_eq!(parse_made(&made_json(&m)), Some(m));
        assert_eq!(parse_made("{}"), None);
        assert_eq!(
            parse_made(r#"{"install_id": "x", "repository_id": "y"}"#),
            None
        );
    }

    #[test]
    fn dmi_compared() {
        let full = bko_holt::json::parse(r#"{"host": {"dmi": {"product_uuid": "AAAA"}}}"#).unwrap();
        let doc = |u: &str| {
            decide::NewestSystem::Doc(
                "s".into(),
                Ok(bko_holt::json::parse(&format!(
                    r#"{{"machine": {{"dmi": {{"system_uuid": "{u}"}}}}}}"#
                ))
                .unwrap()),
            )
        };
        assert_eq!(other_dmi(&full, &doc("aaaa")), None);
        assert_eq!(
            other_dmi(&full, &doc("BBBB")),
            Some(("BBBB".into(), "AAAA".into()))
        );
        assert_eq!(other_dmi(&full, &doc("")), None);
        assert_eq!(other_dmi(&full, &decide::NewestSystem::NoSnapshot), None);
    }
}
