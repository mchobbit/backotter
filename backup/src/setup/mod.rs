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
/// folder) by its path.
fn is_on_target(real: &Path, top: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &Path| std::fs::metadata(p).map(|m| m.dev()).ok();
    let mount_root = dev(top).is_some() && top.parent().and_then(dev) != dev(top);
    if mount_root {
        dev(real) == dev(top)
    } else {
        is_under(real, top)
    }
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
