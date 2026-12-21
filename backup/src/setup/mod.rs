//! `bko-backup setup [--answers FILE] [--new-id]`
//! (docs/design/bko-backup.md, "Setup", build step BB7): what every run follows,
//! asked once (again to change it), over a `SetupHost` as the run's
//! sequence is over a `Host`, so the whole of it runs against a real
//! rustic-bko and a local store without root (`tests/setup_whole.rs`).
//!
//! In order: refused early (not root, not Linux, a container, a system
//! the dump or "Refused in v1" refuses, nothing to start runs with); the
//! bundle found and checked; the target asked (before the disks, so the
//! target's file system is never offered to be left out nor its disk to be
//! recorded); the disks recorded and the left-out list; the dry run's
//! checks on the layout as runs will dump it (a token-only LUKS volume
//! refused), and its capture table; the bundle installed; the target
//! mounted and the store opened, the install ID chosen;
//! the repository made, or adopted when its newest snapshot names this
//! install ID (an empty one only when the person says it is this
//! machine's; another machine's refused, exit 3); the keyboard as XKB
//! names; the hint; the recovery key; the LUKS listing; the excludes;
//! then `/var/lib/backotter/` written and the timer or cron file checked
//! live.  Each answer is checked here, whoever gave it (`ask.rs`).
//!
//! Left to later build steps, said or refused, never silent: database
//! hooks (BB9: an answers file with any is refused; config.json's own are
//! kept as they are, and runs refuse them); a plugged-in stick's
//! `root-<uuid>` folder (BB10: not looked for, said); a REST login (BB12:
//! refused); the snapshots' capture kinds (BB8: the capture table shows
//! every file system read live).

pub mod answers;
pub mod ask;
pub mod disks;
pub mod install;
pub mod offers;
pub mod schedule;

#[cfg(target_os = "linux")]
pub mod live;

use crate::config::{self, Config, Keep, Keyboard, LeftOut, Room, Target};
use crate::exit::{Exit, Stop};
use crate::installid::InstallId;
use crate::run::report::Report;
use crate::run::{Host, Start, decide};
use crate::rustic::{Cache, Dumped, Probe, Repo, Rustic, Snapshot};
use crate::state;
use crate::store::Store;
use crate::tree::{self, Setup, others::Facts};
use answers::TargetAnswer;
use ask::{Ask, TargetOffer};
use bko_holt::json::Value;
use disks::{Choice, Role};
use schedule::Scheduler;
use std::path::{Path, PathBuf};

/// What setup says of a password hint (rescue-screens.md: two wrong
/// passwords show it to whoever has the stick).
pub const HINT_WARNING: &str = "A password hint, if you want one: bko-rescue shows it after two wrong passwords, so anyone with the stick or a backup can read it. It must not give the password away.";

/// What setup asks of the machine, beyond a run's `Host`.
pub trait SetupHost: Host {
    /// Itself as a run's `Host` (no trait upcasting before Rust 1.86).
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
    /// Where `bko-backup` is linked to the installed bundle's
    /// (`/usr/local/sbin`); None: no link.
    fn sbin(&self) -> Option<PathBuf>;
    /// The type of the file system mounted at P (its mount's root).
    fn fs_type(&self, p: &Path) -> Option<String>;
    /// What starts runs here (Setup step 11).
    ///
    /// # Errors
    ///
    /// Exit 3: neither systemd nor a cron daemon that reads `/etc/cron.d`.
    fn scheduler(&mut self) -> Result<Scheduler, Stop>;
    /// The timer (enabled, started) or the cron file written for EXE,
    /// then checked live; the lines said.  SEED picks a cron file's time.
    ///
    /// # Errors
    ///
    /// Exit 1: it couldn't be written, or isn't live after.
    fn schedule(&mut self, s: &Scheduler, exe: &Path, seed: u32) -> Result<Vec<String>, Stop>;
    /// When the next run is due, as the scheduler says it (`status`).
    fn next_run(&self) -> Option<String>;
    /// Four random bytes.
    fn random(&self) -> [u8; 4];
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

fn failed(code: &'static str, e: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, e.to_string())
}

fn bad_answer(text: impl Into<String>) -> Stop {
    Stop::new(Exit::Usage, "bad_answers", text)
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
    let mut started = false;
    let done = steps(h, *o, ask, rep, &mut started);
    if started {
        let work = h.paths().work.clone();
        for f in WORK_FILES {
            let p = work.join(f);
            if let Ok(m) = p.symlink_metadata() {
                if m.is_file() {
                    crate::run::zero_file(&p, m.len());
                }
                let _ = std::fs::remove_file(&p);
            }
        }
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

/// What setup finds from an earlier setup: the install ID and config.
struct Previous {
    id: Option<InstallId>,
    config: Option<Config>,
}

fn previous(dir: &Path, rep: &mut Report) -> Result<Previous, Stop> {
    let bad = |e: String| Stop::new(Exit::Usage, "bad_state", e);
    if !state::check_dir(dir).map_err(bad)? {
        return Ok(Previous {
            id: None,
            config: None,
        });
    }
    let id = match state::read_state_file(dir, state::INSTALL_ID).map_err(bad)? {
        None => None,
        Some(t) => Some(
            InstallId::parse(&t)
                .map_err(|e| bad(format!("{}: {e}", dir.join(state::INSTALL_ID).display())))?,
        ),
    };
    let config = match state::read_state_file(dir, state::CONFIG).map_err(bad)? {
        None => None,
        Some(t) => match Config::parse(&t) {
            Ok(c) => Some(c),
            Err(e) => {
                rep.say(&format!(
                    "the earlier config.json isn't read ({e}): setup writes a new one"
                ));
                None
            }
        },
    };
    Ok(Previous { id, config })
}

/// The dump, as runs make it (step 3's request), of the disks ONLY (all
/// of them when empty).
fn dump(h: &mut dyn SetupHost, only: &[String]) -> Result<Value, Stop> {
    let req = bko_holt::DumpRequest {
        compact: true,
        only: only.to_vec(),
        keyboard_desktop: true,
        ..Default::default()
    };
    let text = h
        .dump(&req)
        .map_err(|e| decide::dump_stop(e.code, &e.message))?;
    bko_holt::json::parse(&text).map_err(|e| failed("dump_failed", format!("the dump: {e:?}")))
}

/// The file systems setup offers as a local target: every one with a UUID
/// that isn't on a disk the system needs.
fn target_offers(facts: &Facts, needed: &[(String, String)]) -> Vec<TargetOffer> {
    let mut out = Vec::new();
    for (dev, uuid) in &facts.uuid_of {
        let disks = facts.disks_of.get(dev).cloned().unwrap_or_default();
        if disks.is_empty() || disks.iter().any(|d| needed.iter().any(|(n, _)| n == d)) {
            continue;
        }
        let on: Vec<String> = disks.iter().map(|d| disks::shown(facts, d)).collect();
        out.push(TargetOffer {
            shown: format!("{dev}, UUID {uuid}, on {}", on.join(", ")),
            uuid: uuid.clone(),
        });
    }
    out
}

/// The target as asked, checked: a local file system the machine has
/// (its kernel name, its disks), not on a disk the system needs; or a
/// REST URL without a login.
enum Chosen {
    Local {
        uuid: String,
        dev: String,
        disks: Vec<String>,
    },
    Rest {
        url: String,
    },
}

fn check_target(
    t: &TargetAnswer,
    facts: &Facts,
    needed: &[(String, String)],
) -> Result<Chosen, Stop> {
    match t {
        TargetAnswer::Local { uuid } => {
            let Some((dev, u)) = facts
                .uuid_of
                .iter()
                .find(|(_, u)| u.eq_ignore_ascii_case(uuid))
            else {
                return Err(bad_answer(format!(
                    "no file system with UUID {uuid} here (is the backup drive plugged in?)"
                )));
            };
            let disks = facts.disks_of.get(dev).cloned().unwrap_or_default();
            if let Some((d, why)) = needed.iter().find(|(n, _)| disks.contains(n)) {
                return Err(Stop::new(
                    Exit::Refused,
                    "target_on_recorded_disk",
                    format!(
                        "the file system with UUID {u} is on {}, a disk the system needs ({why}): it would be in its own backup; choose a drive of its own",
                        disks::shown(facts, d)
                    ),
                ));
            }
            Ok(Chosen::Local {
                uuid: u.clone(),
                dev: dev.clone(),
                disks,
            })
        }
        TargetAnswer::Rest { url } => {
            config::rest_url_ok(url, false).map_err(|e| bad_answer(format!("{url}: {e}")))?;
            if state::has_login(url) {
                return Err(Stop::not_built("a REST target with a login", "BB12"));
            }
            Ok(Chosen::Rest { url: url.clone() })
        }
    }
}

/// The disks recorded (`--only-disk` IDs) and what is left out.
struct Recorded {
    ids: Vec<String>,
    left_out: Vec<LeftOut>,
}

fn choose_disks(
    disks: &[disks::Disk],
    target_disks: &[String],
    ask: &mut dyn Ask,
    rep: &mut Report,
) -> Result<Recorded, Stop> {
    let mut ids = Vec::new();
    let mut left_out: Vec<LeftOut> = Vec::new();
    let record = |d: &disks::Disk, rep: &mut Report, ids: &mut Vec<String>| {
        let (id, why) = disks::record_id(d);
        if let Some(w) = why {
            rep.note(w);
        }
        ids.push(id);
    };
    for d in disks {
        match &d.role {
            Role::Needed(why) => {
                rep.say(&format!(
                    "recorded: {} (the system needs it: {why})",
                    d.shown
                ));
                record(d, rep, &mut ids);
            }
            Role::Removable => {
                for f in &d.fss {
                    rep.note(format!(
                        "{} ({} {}) on {} (removable): not in the backup",
                        f.what, f.fstype, f.source, d.shown
                    ));
                }
            }
            Role::Ask => loop {
                let choice = ask.disk(d)?;
                let holds_target = target_disks.contains(&d.name);
                match choice {
                    Choice::Record if holds_target => {
                        let e = bad_answer(format!(
                            "{} holds the backup's target: it can't be recorded (it would be in its own backup); leave its file systems out",
                            d.shown
                        ));
                        if !ask.interactive() {
                            return Err(e);
                        }
                        ask.show(&e.text);
                    }
                    Choice::Record => {
                        rep.say(&format!("recorded: {}", d.shown));
                        record(d, rep, &mut ids);
                        break;
                    }
                    Choice::LeaveOut => match disks::leave_out(d) {
                        Ok((lo, said)) => {
                            for l in said {
                                rep.note(l);
                            }
                            left_out.extend(lo);
                            break;
                        }
                        Err(e) if ask.interactive() => ask.show(&e),
                        Err(e) => return Err(bad_answer(e)),
                    },
                }
            },
        }
    }
    ask.disks_done(disks)?;
    if ids.is_empty() {
        return Err(Stop::new(
            Exit::Refused,
            "no_disk",
            "no disk to record: the root file system is on none of this machine's disks",
        ));
    }
    Ok(Recorded { ids, left_out })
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
/// is missing or unreadable passed over.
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
            Err(e) if crate::run::parse_lost_from_index(&e) => continue,
            Err(e) => return Err(failed("snapshot_read", e)),
        };
        if decide::passes_over(s, &read) {
            passed.get_or_insert(read);
            continue;
        }
        return Ok(read);
    }
    Ok(passed.unwrap_or(decide::NewestSystem::NoSnapshot))
}

/// REPO again, for another driver (setup never holds a REST login's).
fn again(repo: &Repo) -> Repo {
    match repo {
        Repo::Local(p) => Repo::Local(p.clone()),
        Repo::Rest(u) => Repo::Rest(u.clone()),
        Repo::RestLogin(_) => Repo::Rest(repo.shown()),
    }
}

/// The password in the work folder's NAME (0600, in RAM), for rustic-bko.
fn password_file(work: &Path, name: &str, pw: &str) -> Result<PathBuf, Stop> {
    state::write_file(work, name, pw.as_bytes()).map_err(|e| failed("work", e))?;
    Ok(work.join(name))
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
    // A container, among the rest "Refused in v1" names: special::check.
    let sched = h.scheduler()?;
    let paths = h.paths().clone();
    let prev = previous(&paths.state, rep)?;
    rep.say("reading the layout (bko-holt dump)");
    let full = dump(h, &[])?;
    crate::special::check(&full, &h.special())?;
    // 2. The bundle: found and checked now, installed once nothing
    // refuses.
    let (exe, bytes) = h.running()?;
    let folder = ask
        .bundle()
        .or_else(|| exe.parent().map(Path::to_path_buf))
        .ok_or_else(|| failed("bundle", "the running program has no folder"))?;
    let src = install::find(&folder, install::arch())?;
    // The install ID: the earlier one, unless --new-id; else one made
    // now (a local store's `root-<uuid>` folder may yet be adopted).
    let mut install_id = match (&prev.id, o.new_id) {
        (Some(id), false) => {
            rep.say(&format!("install ID {id} (setup's earlier one)"));
            id.clone()
        }
        (Some(old), true) => {
            let id = InstallId::new_random().map_err(|e| failed("install_id", e))?;
            rep.note(format!("--new-id: install ID {id} replaces {old}"));
            id
        }
        (None, _) => InstallId::new_random().map_err(|e| failed("install_id", e))?,
    };
    // A machine set up for the first time may be one a stick backed up:
    // its folder on the store is `root-<uuid>` (open question 18).
    // --new-id is a machine that isn't the one backed up.
    let fresh_id = prev.id.is_none() && !o.new_id;
    // 4 (asked first). The target.
    let facts = h.facts()?;
    let all: Vec<String> = facts.disks.keys().cloned().collect();
    let needed = h.needed(&all);
    let offers = target_offers(&facts, &needed);
    let suggest = format!("/{install_id}");
    let chosen = loop {
        let t = ask.target(&offers, &suggest)?;
        match check_target(&t, &facts, &needed) {
            Ok(c) => break c,
            Err(e) if ask.interactive() && e.exit != Exit::Failed => ask.show(&e.text),
            Err(e) => return Err(e),
        }
    };
    let (target_uuid, target_disks) = match &chosen {
        Chosen::Local { uuid, disks, .. } => (Some(uuid.clone()), disks.clone()),
        Chosen::Rest { .. } => (None, Vec::new()),
    };
    // 3. What is backed up.
    let survey = disks::survey(&facts, &needed, target_uuid.as_deref());
    let rec = choose_disks(&survey, &target_disks, ask, rep)?;
    // The dry run's checks, on the layout as runs dump it.
    let layout = dump(h, &rec.ids)?;
    let setup_view = Setup {
        left_out: &rec.left_out,
        target_uuid: target_uuid.as_deref(),
    };
    // Decision 11, on the volumes runs will back up.
    let token_only = decide::token_only(&layout);
    if !token_only.is_empty() {
        return Err(decide::token_only_stop(&token_only));
    }
    let plan = tree::plan(&layout, &setup_view)?;
    for l in &plan.said {
        rep.note(l.clone());
    }
    for l in h.others(&layout, &setup_view)? {
        rep.note(l);
    }
    let capture = crate::run::capture(&plan);
    rep.say("what a backup captures, and how:");
    for c in &capture {
        rep.say(&format!("  {} ({}): {}", c.path, c.fstype, c.how.as_str()));
    }
    rep.say(&crate::run::report::capture_line(&capture));
    rep.note("snapshots are build step BB8: every file system is read live for now");
    rep.say(&format!(
        "rustic-bko's cache, {}, is left out of the backup (the folder kept)",
        paths.cache.display()
    ));
    // 2, now that nothing above refused.
    for l in install::install(&src, &paths.bundle, h.sbin().as_deref(), &bytes)? {
        rep.say(&l);
    }
    // 4. The target reached, the store opened.
    state::ensure_dir(&paths.work).map_err(|e| failed("work", e))?;
    let repo = match &chosen {
        Chosen::Local { uuid, dev, .. } => {
            let Some(top) = h.mount_target(uuid, false, &mut |l| rep.say(l))? else {
                return Err(Stop::new(
                    Exit::Deferred,
                    "target_absent",
                    format!("the backup drive (file system UUID {uuid}) isn't plugged in"),
                ));
            };
            match h.fs_type(&top) {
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
            let store = Store::open(&top, &now).map_err(|e| failed("store", e))?;
            if fresh_id {
                match root_uuid(&layout) {
                    Some(u) => {
                        let rid = InstallId::parse(&format!("root-{u}"))
                            .map_err(|e| failed("install_id", e))?;
                        if store
                            .machine_existing(&rid)
                            .map_err(|e| failed("store", e))?
                            .is_some()
                        {
                            rep.note(format!(
                                "the store has a folder for this root file system ({rid}, a stick backup's): taken as this machine's install ID"
                            ));
                            install_id = rid;
                        }
                    }
                    None => rep.say("the root file system has no UUID to look for a stick backup's root-<uuid> folder by"),
                }
                rep.say("a plugged-in stick's root-<uuid> folder isn't looked for: sticks are build step BB10");
            }
            let m = store.machine(&install_id).map_err(|e| failed("store", e))?;
            rep.say(&format!(
                "the repository goes in {}",
                m.path().join(crate::store::REPO).display()
            ));
            let pinned = h.pin(&m).map_err(|e| failed("store", e))?;
            Repo::local(pinned).map_err(|e| failed("store", e))?
        }
        Chosen::Rest { url } => Repo::rest(url).map_err(|e| failed("target", e))?,
    };
    let shown = repo.shown();
    let rest = matches!(chosen, Chosen::Rest { .. });
    rep.say(&format!("install ID {install_id}"));
    // 5. The repository.
    let rustic = |pwf: PathBuf, repo: Repo| -> Result<Rustic, Stop> {
        Rustic::new(paths.rustic(), &paths.work, pwf, repo, Cache::None)
            .map_err(|e| failed("rustic", e))
    };
    let probe_pw = probe_password(h);
    let probe = rustic(
        password_file(&paths.work, "probe-password", &probe_pw)?,
        again(&repo),
    )?;
    let version = probe.gate().map_err(|e| failed("rustic_version", e))?;
    rep.say(&format!("rustic-bko: {version}"));
    let there = match probe.probe() {
        Probe::WrongPassword | Probe::Opens(_) => true,
        Probe::NoConfig => false,
        Probe::Unreachable(why) => {
            return Err(Stop::new(
                Exit::Deferred,
                "target_absent",
                format!("the server at {shown} can't be reached ({why})"),
            ));
        }
        Probe::Failed(f) => return Err(failed("repository_failed", f)),
    };
    drop(probe);
    // The password, and an existing repository opened and judged, before
    // anything else is asked; a new one is made only once every question
    // is answered, so a setup that stops leaves none behind.
    let (opened, pw) = if there {
        let mut attempt = 0;
        let (r, pw, id) = loop {
            let pw = ask.password(attempt)?;
            let r = rustic(
                password_file(&paths.work, "setup-password", pw.as_str())?,
                again(&repo),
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
        };
        let snaps = r.snapshots().map_err(|e| failed("snapshots", e))?;
        let newest = newest_system(&r, &snaps)?;
        decide::install_id_check(&newest, &install_id)?;
        if newest == decide::NewestSystem::NoSnapshot {
            if !ask.adopt_empty(&shown)? {
                return Err(Stop::new(
                    Exit::Refused,
                    "not_adopted",
                    format!(
                        "the repository at {shown} has no backup yet and wasn't taken as this machine's: choose another target"
                    ),
                ));
            }
            rep.note(format!("adopted the empty repository at {shown} ({id})"));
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
        match check_hint(h_.as_deref(), pw.as_str()) {
            Ok(h_) => break h_,
            Err(e) if ask.interactive() => ask.show(&e),
            Err(e) => return Err(bad_answer(e)),
        }
    };
    if hint.is_some() {
        rep.say(HINT_WARNING);
    }
    // 8 (asked). A recovery key.
    let make_key = ask.recovery()?;
    // 9. Excludes.
    let excludes = ask.excludes()?;
    for e in &excludes {
        config::exclude_ok(e).map_err(bad_answer)?;
        rep.note(format!(
            "{e}'s contents are left out: a restore brings the folder back empty"
        ));
    }
    // 5, a new repository: made now.
    let (r, cfg_id) = if let Some(o) = opened {
        o
    } else {
        let r = rustic(
            password_file(&paths.work, "setup-password", pw.as_str())?,
            again(&repo),
        )?;
        let c = r.init().map_err(|e| failed("init_failed", e))?;
        rep.say(&format!("made a new repository at {shown} ({})", c.id));
        (r, c.id)
    };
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
    let mut recovery_key = same_repo && prev.config.as_ref().is_some_and(|c| c.recovery_key);
    if make_key {
        add_recovery_key(&r, &paths, ask, &cfg_id, &repo, rep)?;
        if recovery_key {
            rep.note(
                "a new recovery key was added; the earlier one's words open the repository too",
            );
        }
        recovery_key = true;
    } else if recovery_key {
        rep.say("no new recovery key: the earlier one's words still open the repository");
    } else {
        rep.note("no recovery key: only the password opens the repository");
    }
    for l in offers::luks_lines(&offers::luks(&layout)) {
        rep.say(&l);
    }
    // 10. Hooks: BB9.
    let hooks = prev
        .config
        .as_ref()
        .map(|c| c.hooks.clone())
        .unwrap_or_default();
    if hooks.is_empty() {
        rep.say("database hooks are build step BB9: none are set up");
    } else {
        rep.note(format!(
            "config.json's {} database hook(s) are kept as they are: runs refuse them until build step BB9",
            hooks.len()
        ));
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
        excludes,
        hooks,
        keyboard_at_setup: Some(keyboard),
        password_hint: hint,
        recovery_key,
        keep: prev.config.as_ref().map_or_else(Keep::default, |c| c.keep),
        room: prev.config.as_ref().map_or_else(Room::default, |c| c.room),
    };
    // The config as a run reads it.
    Config::parse(&cfg.to_json().pretty()).map_err(|e| failed("config", e))?;
    let sdir = &paths.state;
    state::ensure_dir(sdir).map_err(|e| failed("state", e))?;
    if prev.id.as_ref() != Some(&install_id) {
        state::write_install_id(sdir, &install_id).map_err(|e| failed("state", e))?;
    }
    state::write_file(sdir, state::PASSWORD, pw.as_str().as_bytes())
        .map_err(|e| failed("state", e))?;
    state::remove_file(sdir, state::REST_URL).map_err(|e| failed("state", e))?;
    state::write_config(sdir, &cfg).map_err(|e| failed("state", e))?;
    state::load(sdir)?;
    rep.say(&format!("wrote {}", sdir.display()));
    let run_exe = h.sbin().map_or_else(
        || paths.bundle.join(install::BACKUP),
        |s| s.join(install::BACKUP),
    );
    let seed = u32::from_le_bytes(h.random());
    for l in h.schedule(&sched, &run_exe, seed)? {
        rep.say(&l);
    }
    let first_run = ask.first_run()?;
    Ok(Done {
        install_id,
        repository_id: cfg_id,
        first_run,
    })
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

/// Setup step 8: a recovery key, its words shown and typed back, its
/// password a second repository key (`key add`, from a 0600 file in the
/// work folder, zeroed and removed after), then the repository opened
/// with it.
fn add_recovery_key(
    r: &Rustic,
    paths: &crate::run::Paths,
    ask: &mut dyn Ask,
    repository_id: &str,
    repo: &Repo,
    rep: &mut Report,
) -> Result<(), Stop> {
    let w = bko_holt::recovery::generate().map_err(|e| failed("recovery_key", e))?;
    ask.words(&w)?;
    let mut pw = bko_holt::recovery::password(&w);
    let written = password_file(&paths.work, "recovery-password", &pw);
    bko_holt::recovery::zeroize_string(&mut pw);
    let file = written?;
    let done = (|| {
        r.key_add(&file).map_err(|e| failed("key_add", e))?;
        let check = Rustic::new(
            paths.rustic(),
            &paths.work,
            file.clone(),
            again(repo),
            Cache::None,
        )
        .map_err(|e| failed("rustic", e))?;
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
        let local = |u: &str| TargetAnswer::Local { uuid: u.into() };
        let Ok(Chosen::Local { uuid, dev, disks }) = check_target(&local("U-SDC1"), &f, &needed)
        else {
            panic!("U-SDC1 is the USB drive's file system")
        };
        assert_eq!((uuid.as_str(), dev.as_str()), ("u-sdc1", "sdc1"));
        assert_eq!(disks, ["sdc"]);
        let e = check_target(&local("u-vda2"), &f, &needed).err().unwrap();
        assert_eq!((e.exit, e.code), (Exit::Refused, "target_on_recorded_disk"));
        let e = check_target(&local("nope"), &f, &needed).err().unwrap();
        assert_eq!(e.exit, Exit::Usage);
        let rest = |u: &str| TargetAnswer::Rest { url: u.into() };
        assert!(matches!(
            check_target(&rest("rest:http://nas:8000/m1"), &f, &needed),
            Ok(Chosen::Rest { .. })
        ));
        let e = check_target(&rest("rest:http://m@nas:8000/m1"), &f, &needed)
            .err()
            .unwrap();
        assert!(e.text.contains("BB12"), "{e:?}");
        let e = check_target(&rest("rest:http://nas:8000/"), &f, &needed)
            .err()
            .unwrap();
        assert_eq!(e.exit, Exit::Usage);
    }
}
