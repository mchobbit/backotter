//! LVM snapshots made, watched and removed (Linux, as root, in the run's
//! mount namespace: `ns::enter` first), as lvm.rs listed them, per volume
//! group, each LV in turn:
//!
//! 1. its name (`sweep::lv_name`: `bko-backup-<stamp>.<n>`) not in the VG
//!    yet: an LV of this run's name that this run didn't make is never
//!    taken for its;
//! 2. `lvcreate --snapshot [--extents N] --name NAME --addtag bko-backup
//!    --setactivationskip y --ignoreactivationskip --permission r VG/LV`:
//!    lvcreate suspends the origin with its file system frozen for the
//!    snapshot; read-only, so nothing (no log replay) writes it; skipped
//!    by activation, so a boot with it left over doesn't activate it and
//!    mount it by its file system's UUID;
//! 3. its device (`/dev/mapper/VG-NAME`, checked by its device-mapper
//!    name) mounted at `/run/bko-backup/lvm/N` by `bko-holt ro-mount -t
//!    TYPE` (a log to replay goes into a throwaway snapshot of it, which
//!    goes with the mount; XFS mounted `nouuid`), made private, checked in
//!    the mount table (its type, root `/`, `ro`, its device or such a
//!    throwaway).
//!
//! Every LV's snapshot is made first (`snap`, for every group: the run
//! checks the system isn't busy between them and the views, `views`).
//! lvcreate and lvremove are never `SIGKILL`ed (a timeout sends SIGTERM and
//! waits: lvcreate holds the origin suspended in its critical section);
//! after an lvcreate that failed, a device of its left suspended is
//! resumed.  An LV of the run's name is the run's when lvs says it has the
//! run's tag, or when lvs can't tell and lvcreate didn't fail cleanly.
//!
//! From the first snapshot made on, a thread watches them every
//! `WATCH_EVERY` (one `lvs`, at most `WATCH_T`), once `watch` asked for it.
//! It sets `HALT`, which stops rustic-bko (nothing saved), for:
//!
//! - a thin pool at `room.thin_stop_pct` of its data or metadata (a full
//!   pool errors the running system's writes to every thin LV in it) or
//!   gone, or its room unreadable `UNREAD_MAX` times in a row (with classic
//!   snapshots alone that is only said);
//! - a classic snapshot that overflowed (invalid: its reads fail) or is
//!   gone;
//! - the watch itself failing.
//!
//! `faults` ends the watch and checks the classic snapshots once more,
//! before they are removed (Run step 10).  `release` undoes the rest,
//! whatever the run reached: the views unmounted, a killed `bko-holt
//! ro-mount`'s throwaway removed (it would hold an LV snapshot open), each
//! LV this run made removed by its name once its tag is checked again
//! (`lvremove -y VG/NAME`, retried while in use).  A run killed before that
//! leaves them to the next run's sweep (sweep.rs).

use super::Taken;
use super::lvm::{self, Ceiling, Faults, How, VgPlan};
use crate::ns::sys;
use crate::program::Program;
use crate::rustic::exec::End;
use crate::tool;
use crate::tree::View;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Where the snapshots are mounted.
pub const VIEW_DIR: &str = "/run/bko-backup/lvm";

/// How often the watch reads the snapshots' room.
pub const WATCH_EVERY: Duration = Duration::from_secs(10);

/// How many failed reads of the room in a row make the watch stop a backup
/// with a thin LV in it (it can't tell the pool isn't filling).
pub const UNREAD_MAX: u32 = 3;

/// Set by the watch to stop rustic-bko (`Host::watch_flag`).
pub static HALT: AtomicBool = AtomicBool::new(false);

/// How long an LVM or device-mapper tool may take, unless said otherwise.
const T: Duration = Duration::from_secs(300);
/// The watch's own `lvs`: one that hangs (the VG's lock held, a PV
/// suspended) counts as a read that failed.
const WATCH_T: Duration = Duration::from_secs(20);
/// `bko-holt ro-mount` may replay a log.
const MOUNT_T: Duration = Duration::from_secs(600);

/// The folder D made, and those above it that aren't there: each new one for
/// root alone.
fn make_dir_700(d: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(d)
        .map_err(|e| format!("{}: {e}", d.display()))
}

/// The mount on top at exactly AT in this namespace.
fn mount_at(at: &str) -> Result<Option<bko_holt::mounts::Mount>, String> {
    let table = crate::ns::read_lossy("/proc/thread-self/mountinfo")
        .map_err(|e| format!("mountinfo: {e}"))?;
    let mounts = bko_holt::mounts::parse_mountinfo(&table);
    Ok(mounts.into_iter().rfind(|m| m.target == at))
}

/// Whether N is a VG or LV name LVM takes, and no option.
pub fn plain(n: &str) -> bool {
    !matches!(n, "" | "." | "..")
        && n.len() <= 127
        && !n.starts_with('-')
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+_.-".contains(&b))
}

/// The device-mapper name of VG's LV (each `-` doubled, then joined by
/// one).
pub fn dm_name(vg: &str, lv: &str) -> String {
    format!("{}-{}", vg.replace('-', "--"), lv.replace('-', "--"))
}

/// `lvs`' facts of the volume groups VGS: their extents, their LVs'.
/// None of either when lvs isn't there or fails (read live, said).
pub fn facts(vgs: &[String]) -> lvm::Facts {
    // autorewritten
    let vgs: Vec<&str> = vgs
        .iter()
        .map(String::as_str)
        .filter(|v| plain(v))
        .collect();
    // Without a VG named, lvs would list them all.
    if vgs.is_empty() || tool::which("lvs").is_none() {
        return lvm::Facts::default();
    }
    let (vgs, lvs) = read_lvs(&vgs, T).unwrap_or_default();
    lvm::Facts {
        vgs,
        lvs,
        thin_autoextend: autoextend(),
        ..lvm::Facts::default()
    }
}

/// What the tool NAME wrote, in at most T; None: it couldn't be run or it
/// failed.
fn output(name: &str, args: &[&str], t: Duration) -> Option<String> {
    let o = tool::system(name, args, t).ok()?;
    o.ok().then_some(o.stdout)
}

/// lvm.conf's `activation/thin_pool_autoextend_threshold` (its default
/// too); None: it couldn't be read.
fn autoextend() -> Option<u64> {
    let args = [
        "--typeconfig",
        "full",
        "activation/thin_pool_autoextend_threshold",
    ];
    lvm::parse_autoextend(&output("lvmconfig", &args, Duration::from_secs(60))?)
}

/// The volume groups' facts by name, their LVs' by `VG/LV`.
type LvsFacts = (
    BTreeMap<String, lvm::VgFacts>,
    BTreeMap<String, lvm::LvFacts>,
);

/// The facts of VGS, from an `lvs` of at most T; None: it couldn't tell.
fn read_lvs(vgs: &[&str], t: Duration) -> Option<LvsFacts> {
    let args = [lvm::LVS_ARGS, vgs].concat();
    output("lvs", &args, t).map(|o| lvm::parse_lvs(&o))
}

/// The LV names of VG (`lvs -a`: hidden ones too, which it shows in
/// brackets).
fn names_in(vg: &str) -> Result<Vec<String>, String> {
    // autorewritten
    let args = ["--noheadings", "-a", "-o", "lv_name", vg];
    let o = tool::system("lvs", &args, T)?;
    if !o.ok() {
        return Err(o.why(&tool::shown("lvs", &args)));
    }
    Ok(o.stdout
        .lines()
        .map(|l| l.trim().trim_matches(['[', ']']).to_string())
        .filter(|name| !name.is_empty())
        .collect())
}

/// The device-mapper name of the device DEV leads to; None: there is none.
fn dm_name_of(dev: &str) -> Option<String> {
    let node = std::fs::canonicalize(dev).ok()?;
    let kernel_name = node.file_name()?.to_str()?;
    let name = std::fs::read_to_string(format!("/sys/block/{kernel_name}/dm/name")).ok()?;
    Some(name.trim().to_string())
}

/// DEV, once it is there and is the device-mapper device NAME (up to 10 s:
/// udev may still be making it).
fn wait_device(dev: &str, name: &str) -> Result<(), String> {
    // autorewritten
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        match dm_name_of(dev) {
            Some(found) if found == name => return Ok(()),
            Some(_) => return Err(format!("{dev} isn't the device-mapper device {name}")),
            None if Instant::now() >= until => return Err(format!("{dev} isn't there")),
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// One LV the run made.
#[derive(Debug, Clone)]
struct MadeLv {
    vg: String,
    name: String,
    /// The origin LV's name.
    origin: String,
    /// The origin's path in the tree.
    path: String,
    fstype: String,
    how: How,
    /// Its view made, or tried.
    viewed: bool,
}

impl MadeLv {
    fn shown(&self) -> String {
        format!(
            "LVM snapshot {} of {} ({})",
            lvm::key(&self.vg, &self.name),
            lvm::key(&self.vg, &self.origin),
            self.path
        )
    }
}

/// What the watch found so far.
#[derive(Debug, Default)]
struct Found {
    faults: Faults,
    /// How many reads of the room have failed in a row.
    unread: u32,
    /// The thin pools whose room couldn't be read `UNREAD_MAX` times in a row.
    pools_said: Vec<String>,
}

impl Found {
    /// L's thin pool POOL counts as at its ceiling, WHY is the reason: noted
    /// once for each origin.
    fn note_ceiling(&mut self, l: &MadeLv, pool: &str, why: String) {
        // autorewritten
        let lv = lvm::key(&l.vg, &l.origin);
        if self.faults.ceiling.iter().any(|c| c.lv == lv) {
            return;
        }
        self.faults.ceiling.push(Ceiling {
            lv,
            path: l.path.clone(),
            pool: pool.to_string(),
            why,
        });
    }
}

/// The watch's thread.
struct Watch {
    quit: Arc<AtomicBool>,
    found: Arc<Mutex<Found>>,
    /// None: it couldn't be started, or it was waited for.
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch").finish_non_exhaustive()
    }
}

/// FOUND, poisoned or not.
fn lock_found(found: &Mutex<Found>) -> std::sync::MutexGuard<'_, Found> {
    found.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Watch {
    /// The thread told to stop and waited for: what it found.
    fn end(&mut self) -> Faults {
        // autorewritten
        self.quit.store(true, Ordering::SeqCst);
        let panicked = self.thread.take().is_some_and(|t| t.join().is_err());
        let mut found = lock_found(&self.found);
        if panicked {
            // (A panic in `check` is caught in the thread; this is what is
            // left.)
            HALT.store(true, Ordering::SeqCst);
            let said = "the LVM snapshots' watch ended abnormally";
            found.faults.said.push(said.into());
        }
        found.faults.clone()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

/// One check of LVS (the snapshots made) against `STOP_PCT`: what is
/// found goes in FOUND; whether the backup must stop.
fn check(lvs: &[MadeLv], stop_pct: u64, found: &mut Found) -> bool {
    // autorewritten
    if lvs.is_empty() {
        return false;
    }
    let vgs: BTreeSet<&str> = lvs.iter().map(|l| l.vg.as_str()).collect();
    let vgs: Vec<&str> = vgs.into_iter().collect();
    if let Some((_, facts)) = read_lvs(&vgs, WATCH_T) {
        found.unread = 0;
        check_room(lvs, &facts, stop_pct, found)
    } else {
        found.unread += 1;
        found.unread >= UNREAD_MAX && room_unread(lvs, found)
    }
}

/// `check` when `lvs` gave FACTS: each thin snapshot's pool against
/// `STOP_PCT`, each classic snapshot for an overflow.  A pool that is gone
/// counts as full, a snapshot that is gone as overflowed.
fn check_room(
    lvs: &[MadeLv],
    facts: &BTreeMap<String, lvm::LvFacts>,
    stop_pct: u64,
    found: &mut Found,
) -> bool {
    // autorewritten
    let mut halt = false;
    for l in lvs {
        match &l.how {
            How::Thin { pool } => {
                let why = match facts.get(pool) {
                    Some(p) => lvm::at_ceiling(p.data, p.meta, stop_pct),
                    None => Some("it isn't there".to_string()),
                };
                if let Some(why) = why {
                    found.note_ceiling(l, pool, why);
                    halt = true;
                }
            }
            How::Classic { .. } => {
                let snapshot = facts.get(&lvm::key(&l.vg, &l.name));
                if snapshot.is_none_or(lvm::LvFacts::overflowed) {
                    let shown = l.shown();
                    if !found.faults.overflowed.contains(&shown) {
                        found.faults.overflowed.push(shown);
                    }
                    halt = true;
                }
            }
        }
    }
    halt
}

/// `check` when the room couldn't be read `UNREAD_MAX` times in a row or
/// more.  The thin pools can't be told not to be filling: stop as at the
/// ceiling.  A classic snapshot's overflow harms only the backup, and
/// `faults` looks for it again: with those alone the backup goes on, and
/// that the room couldn't be read is said at the `UNREAD_MAX`th time only.
fn room_unread(lvs: &[MadeLv], found: &mut Found) -> bool {
    // autorewritten
    let mut halt = false;
    for l in lvs {
        if let How::Thin { pool } = &l.how {
            if !found.pools_said.contains(pool) {
                found.pools_said.push(pool.clone());
            }
            let why = format!("its room couldn't be read {UNREAD_MAX} times in a row");
            found.note_ceiling(l, pool, why);
            halt = true;
        }
    }
    if !halt && found.unread == UNREAD_MAX {
        found.faults.said.push(format!(
            "the LVM snapshots' room couldn't be read {UNREAD_MAX} times in a row: their overflow is checked again before they are removed"
        ));
    }
    halt
}

/// Whether VG/NAME has the run's tag; None when there is no such LV; Err
/// when `lvs` can't tell.
fn lv_tagged(vg: &str, name: &str) -> Result<Option<bool>, String> {
    // autorewritten
    let at = lvm::key(vg, name);
    let args = ["--noheadings", "-o", "lv_tags", &at];
    let o = tool::system("lvs", &args, T)?;
    if o.ok() {
        let mut tags = o.stdout.split(',').map(str::trim);
        Ok(Some(tags.any(|t| t == crate::sweep::LV_TAG)))
    } else if o.stderr.contains("Failed to find") || o.stderr.contains("not found") {
        Ok(None)
    } else {
        Err(o.why(&tool::shown("lvs", &args)))
    }
}

/// `lv_tagged`, asked up to 3 times while `lvs` can't tell (a lock held
/// a moment).
fn lv_tagged_retry(vg: &str, name: &str) -> Result<Option<bool>, String> {
    for _ in 0..2 {
        if let Ok(tagged) = lv_tagged(vg, name) {
            return Ok(tagged);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    lv_tagged(vg, name)
}

/// The device-mapper devices an lvcreate of NAME (a snapshot of VG's LV,
/// thin in its pool or classic) suspends, lower ones first.
fn suspended_by(vg: &str, lv: &str, name: &str, how: &How) -> Vec<String> {
    // autorewritten
    let (origin, snapshot) = (dm_name(vg, lv), dm_name(vg, name));
    let [lowest, lower] = match how {
        How::Thin { pool } => {
            // POOL is `VG/POOL`.
            let pool = pool.split_once('/').map_or(pool.as_str(), |(_, p)| p);
            let pool = dm_name(vg, pool);
            [format!("{pool}-tpool"), pool]
        }
        How::Classic { .. } => [format!("{origin}-real"), format!("{snapshot}-cow")],
    };
    vec![lowest, lower, snapshot, origin]
}

/// After an lvcreate that failed or was stopped: any of its devices
/// (`suspended_by`) left suspended resumed (the origin suspended would
/// hang every write to it), each said.
fn resume_left(devices: &[String]) -> Vec<String> {
    // autorewritten
    let args = [
        "info",
        "-c",
        "--noheadings",
        "--separator",
        "|",
        "-o",
        "name,suspended",
    ];
    // However it ended: the devices it did list are looked at.
    let Ok(info) = tool::system("dmsetup", &args, T) else {
        return vec!["whether lvcreate left a device suspended couldn't be read (dmsetup)".into()];
    };
    let suspended: Vec<&str> = info
        .stdout
        .lines()
        .filter_map(|l| l.split_once('|'))
        .filter(|(_, state)| state.trim() == "Suspended")
        .map(|(name, _)| name.trim())
        .collect();
    let mut out = Vec::new();
    for d in devices.iter().filter(|d| suspended.contains(&d.as_str())) {
        let command = format!("dmsetup resume {d}");
        out.push(match succeeded(tool::system("dmsetup", &["resume", d], T), &command) {
            Ok(()) => format!("lvcreate left {d} suspended: resumed"),
            Err(why) => format!(
                "lvcreate left {d} suspended and it couldn't be resumed ({why}): writes to it hang until `{command}`"
            ),
        });
    }
    out
}

/// Err: why COMMAND, which gave RAN, couldn't be run or failed.
fn succeeded(ran: Result<tool::Out, String>, command: &str) -> Result<(), String> {
    let o = ran?;
    if o.ok() { Ok(()) } else { Err(o.why(command)) }
}

/// WHAT, said of the LV that S is a snapshot of, in VG.
fn about(vg: &str, s: &lvm::Snap, what: &str) -> String {
    format!("LVM {} ({}): {what}", lvm::key(vg, &s.lv), s.path)
}

/// Whether M is the view of DEV: its file system, a FSTYPE, whole and
/// read-only, from DEV or from the throwaway snapshot that `ro-mount` makes
/// of one with a log to replay.
fn is_view(m: &bko_holt::mounts::Mount, dev: &str, fstype: &str) -> bool {
    let throwaway = || {
        let name = m.source.strip_prefix("/dev/mapper/");
        name.is_some_and(|n| crate::sweep::holt_pid(n).is_some())
    };
    m.fstype == fstype
        && m.root == "/"
        && m.options.split(',').any(|o| o == "ro")
        && (m.source == dev || throwaway())
}

/// What a run made, until it is released.
#[derive(Debug, Default)]
pub struct Made {
    lvs: Vec<MadeLv>,
    /// What the watch reads: each LV as soon as it is made.
    watched: Arc<Mutex<Vec<MadeLv>>>,
    /// The folders the views are mounted on.
    views: Vec<String>,
    /// The next snapshot's number (`sweep::lv_name`).
    next: usize,
    /// The watch's ceiling and period, once asked for (`watch`).
    armed: Option<(u64, Duration)>,
    watch: Option<Watch>,
    /// What `release` couldn't remove.
    left: Vec<String>,
}

impl Made {
    /// Whether anything is left to release.
    pub fn is_empty(&self) -> bool {
        self.lvs.is_empty() && self.views.is_empty() && self.watch.is_none()
    }

    /// The LVs `release` couldn't remove (the next run's sweep does).
    pub fn left(&self) -> Vec<String> {
        self.left.clone()
    }

    /// Volume group P's snapshots made for the run STAMP (`snap`), each
    /// mounted by HOLT's `ro-mount` and its view put in TAKEN (`views`);
    /// each step said.  What it made stays held here for `release`,
    /// whatever it returns.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn take(
        &mut self,
        p: &VgPlan,
        stamp: &str,
        holt: &Program,
        taken: &mut Taken,
        say: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        // autoreviewed: original kept
        self.snap(p, stamp, say)?;
        self.views(p, holt, taken)
    }

    /// Steps 1 and 2 for volume group P (the run STAMP's): each LV's
    /// snapshot, watched as soon as it is made once `watch` was asked.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn snap(
        &mut self,
        p: &VgPlan,
        stamp: &str,
        say: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        // autorewritten
        if self.is_empty() {
            // Nothing is held yet: an earlier run's watch set it, if any did.
            HALT.store(false, Ordering::SeqCst);
        }
        let fail = |e: String| format!("LVM volume group {}: {e}", p.vg);
        if !crate::sweep::is_ours(&crate::sweep::snap_name(stamp)) {
            return Err(fail(format!("{stamp:?} isn't a run's stamp")));
        }
        if !plain(&p.vg) {
            return Err(fail("its name isn't one lvcreate is given".into()));
        }
        let names = names_in(&p.vg).map_err(fail)?;
        for s in &p.snaps {
            let mut say_of_it = |what: &str| say(&about(&p.vg, s, what));
            self.snap_lv(&p.vg, s, stamp, &names, &mut say_of_it)
                .map_err(|e| about(&p.vg, s, &e))?;
        }
        Ok(())
    }

    /// Steps 1 and 2 for the LV of S in VG, whose LVs were NAMES before the
    /// run made any there; what SAY is told is about it.  A snapshot that is
    /// the run's is held for `release` even when this fails.
    fn snap_lv(
        &mut self,
        vg: &str,
        s: &lvm::Snap,
        stamp: &str,
        names: &[String],
        say: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        // autorewritten
        use crate::sweep::LV_TAG;
        if !plain(&s.lv) {
            return Err("its name isn't one lvcreate is given".into());
        }
        if !lvm::FS_TYPES.contains(&s.fstype.as_str()) {
            return Err(format!("{} isn't snapshotted", s.fstype));
        }

        // 1. Its name.
        let name = crate::sweep::lv_name(stamp, self.next);
        self.next += 1;
        let at = lvm::key(vg, &name);
        if names.contains(&name) {
            return Err(format!("{at} there already, not made by this run"));
        }

        // 2. The snapshot.
        let origin = lvm::key(vg, &s.lv);
        let extents;
        let mut args = vec!["--snapshot"];
        if let How::Classic { extents: n } = &s.how {
            extents = n.to_string();
            args.extend(["--extents", &extents]);
        }
        args.extend(["--name", &name, "--addtag", LV_TAG]);
        args.extend(["--setactivationskip", "y", "--ignoreactivationskip"]);
        args.extend(["--permission", "r", &origin]);
        // Never SIGKILLed: lvcreate holds the origin suspended (its file
        // system frozen) in its critical section.
        let ran = tool::system_term_only("lvcreate", &args, T);
        let ok = ran.as_ref().is_ok_and(tool::Out::ok);
        if !ok {
            for line in resume_left(&suspended_by(vg, &s.lv, &name, &s.how)) {
                say(&line);
            }
        }

        // Whatever it said (a timeout), one there now with the run's tag is
        // this run's.  The name was proven free just before and only the run
        // makes it, so when lvs can't tell, it is the run's unless lvcreate
        // failed cleanly (it made nothing).
        let tagged = lv_tagged_retry(vg, &name);
        let failed_cleanly = !ok
            && matches!(
                ran,
                Ok(tool::Out {
                    end: End::Exit(_),
                    ..
                })
            );
        let ours = match &tagged {
            Ok(tagged) => *tagged == Some(true),
            Err(_) => !failed_cleanly,
        };
        if ours {
            self.hold(MadeLv {
                vg: vg.to_string(),
                name: name.clone(),
                origin: s.lv.clone(),
                path: s.path.clone(),
                fstype: s.fstype.clone(),
                how: s.how.clone(),
                viewed: false,
            });
        }

        succeeded(ran, &tool::shown("lvcreate", &args))?;
        match tagged {
            Ok(Some(true)) => {}
            Ok(_) => return Err(format!("lvcreate made no {at} tagged {LV_TAG}")),
            Err(e) => return Err(format!("whether lvcreate made {at} couldn't be read ({e})")),
        }
        say(&match &s.how {
            How::Classic { extents: 1 } => format!("snapshot {at} of 1 extent"),
            How::Classic { extents } => format!("snapshot {at} of {extents} extents"),
            How::Thin { pool } => format!("thin snapshot {at} in {pool}"),
        });
        Ok(())
    }

    /// L held for `release`, and watched.
    fn hold(&mut self, l: MadeLv) {
        lock_watched(&self.watched).push(l.clone());
        self.lvs.push(l);
        self.start_watch();
    }

    /// Step 3 for volume group P, once `snap` made its snapshots: each
    /// mounted by HOLT's `ro-mount`, its view put in TAKEN.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn views(&mut self, p: &VgPlan, holt: &Program, taken: &mut Taken) -> Result<(), String> {
        // autorewritten
        for s in &p.snaps {
            let at = self
                .view(&p.vg, &s.path, holt)
                .map_err(|e| about(&p.vg, s, &e))?;
            let view = View {
                at,
                root: "/".into(),
                snapshot: true,
                unmounted: false,
            };
            taken.entries.insert(s.path.clone(), view);
        }
        Ok(())
    }

    /// Step 3 for the snapshot in VG of what the tree has at PATH: where it
    /// is mounted.
    fn view(&mut self, vg: &str, path: &str, holt: &Program) -> Result<String, String> {
        // autorewritten
        let l = self
            .lvs
            .iter_mut()
            .find(|l| l.vg == vg && l.path == path && !l.viewed)
            .ok_or("its snapshot wasn't made")?;
        l.viewed = true;
        let dm = dm_name(vg, &l.name);
        let dev = format!("/dev/mapper/{dm}");
        wait_device(&dev, &dm)?;

        let at = format!("{VIEW_DIR}/{}", self.views.len());
        make_dir_700(Path::new(&at))?;
        // Held for `release` before anything is mounted there.
        self.views.push(at.clone());
        let args = ["ro-mount", "-t", &l.fstype, &dev, &at].map(String::from);
        let command = format!("{} {}", holt.name().display(), args.join(" "));
        succeeded(tool::run(holt, &args, MOUNT_T), &command)?;
        sys::mount(None, &at, None, sys::MS_PRIVATE, None)
            .map_err(|e| format!("{at} can't be made private: {e}"))?;

        match mount_at(&at)? {
            Some(m) if is_view(&m, &dev, &l.fstype) => Ok(at),
            m => Err(format!("{at}: the view of {dev} is {m:?}")),
        }
    }
}

/// How often the lvremove of an LV in use is tried again.
const BUSY_TRIES: u32 = 20;
/// How long after.
const BUSY_WAIT: Duration = Duration::from_millis(500);

impl Made {
    /// The watch asked for: from the first snapshot made on (now, when
    /// there is one), checking every EVERY each snapshot made so far: a
    /// thin pool at `STOP_PCT`, a classic snapshot overflowed.
    pub fn watch(&mut self, stop_pct: u64, every: Duration) {
        self.armed.get_or_insert((stop_pct, every));
        self.start_watch();
    }

    /// The watch's thread started, once it is asked for and a snapshot is
    /// there.
    fn start_watch(&mut self) {
        // autorewritten
        let Some((stop_pct, every)) = self.armed else {
            return;
        };
        if self.lvs.is_empty() || self.watch.is_some() {
            return;
        }
        let quit = Arc::new(AtomicBool::new(false));
        let found = Arc::new(Mutex::new(Found::default()));
        let (its_quit, its_found) = (Arc::clone(&quit), Arc::clone(&found));
        let lvs = Arc::clone(&self.watched);
        let thread = std::thread::Builder::new()
            .name("bko-lvm-watch".into())
            .spawn(move || keep_watch(&lvs, stop_pct, every, &its_quit, &its_found));
        if let Err(e) = &thread {
            // No watch: nothing may be read meanwhile.
            HALT.store(true, Ordering::SeqCst);
            let said = format!("the watch couldn't be started: {e}");
            lock_found(&found).faults.said.push(said);
        }
        self.watch = Some(Watch {
            quit,
            found,
            thread: thread.ok(),
        });
    }

    /// The watch ended, and the classic snapshots checked once more
    /// (before they are removed, Run step 10): what was found.
    pub fn faults(&mut self) -> Faults {
        // autorewritten
        let mut f = self.watch.take().map(|mut w| w.end()).unwrap_or_default();
        let classic: Vec<&MadeLv> = self
            .lvs
            .iter()
            .filter(|l| matches!(l.how, How::Classic { .. }))
            .collect();
        if classic.is_empty() {
            return f;
        }
        let vgs: BTreeSet<&str> = classic.iter().map(|l| l.vg.as_str()).collect();
        let vgs: Vec<&str> = vgs.into_iter().collect();
        let facts = read_lvs(&vgs, T).map(|(_, lvs)| lvs);
        for l in classic {
            let shown = l.shown();
            // Not again what the watch found.
            if f.overflowed.contains(&shown) {
                continue;
            }
            match &facts {
                None => f
                    .overflowed
                    .push(format!("{shown} (whether it overflowed couldn't be read)")),
                Some(lvs) => {
                    // One that is gone counts as overflowed.
                    let snapshot = lvs.get(&lvm::key(&l.vg, &l.name));
                    if snapshot.is_none_or(lvm::LvFacts::overflowed) {
                        f.overflowed.push(shown);
                    }
                }
            }
        }
        f
    }

    /// Everything taken away (the tree released first: nothing may hold a
    /// view); what is said.  Again: nothing.  In this order, as each may
    /// hold the next open: the views, a killed `bko-holt ro-mount`'s
    /// throwaway snapshots, the LVs; the last made first.
    pub fn release(&mut self) -> Vec<String> {
        // autorewritten
        let mut out = Vec::new();
        // The watch first: it would take a snapshot removed for a lost one.
        if let Some(mut w) = self.watch.take() {
            let _ = w.end();
        }
        self.armed = None;
        lock_watched(&self.watched).clear();

        for at in self.views.drain(..).rev() {
            if let Err(e) = unmount(&at) {
                out.push(format!("{at}: {e}"));
            }
            let _ = std::fs::remove_dir(&at);
        }
        let _ = std::fs::remove_dir(VIEW_DIR);

        if !self.lvs.is_empty() {
            // A bko-holt ro-mount killed mid-replay leaves its throwaway
            // snapshot holding the LV snapshot open.
            let mut swept = crate::sweep::Swept::default();
            crate::sweep::holt_snapshots(&mut swept);
            out.extend(swept.removed.iter().map(|r| format!("removed {r}")));
            out.extend(swept.failed);
        }

        let mut removed = 0;
        for l in self.lvs.drain(..).rev() {
            match remove_lv(&l) {
                Ok(true) => removed += 1,
                Ok(false) => {}
                Err(why) => {
                    out.push(format!("{}: {why}", l.shown()));
                    self.left.push(lvm::key(&l.vg, &l.name));
                }
            }
        }
        match removed {
            0 => {}
            1 => out.push("LVM: 1 snapshot removed".into()),
            n => out.push(format!("LVM: {n} snapshots removed")),
        }
        out
    }
}

/// The watch's thread, until QUIT: every EVERY a `check` of the LVS made by
/// then, what it finds put in FOUND, `HALT` set when the backup must stop.
fn keep_watch(
    lvs: &Mutex<Vec<MadeLv>>,
    stop_pct: u64,
    every: Duration,
    quit: &AtomicBool,
    found: &Mutex<Found>,
) {
    // autorewritten
    // Short sleeps: `Watch::end` waits for the one, or the check, under way.
    let tick = Duration::from_millis(100).min(every);
    loop {
        let from = Instant::now();
        while from.elapsed() < every {
            if quit.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(tick);
        }
        // A copy: lvs may hang, and `snap` adds to them meanwhile.
        let now = lock_watched(lvs).clone();
        let mut found = lock_found(found);
        let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            check(&now, stop_pct, &mut found)
        }));
        match checked {
            Ok(false) => {}
            Ok(true) => HALT.store(true, Ordering::SeqCst),
            Err(_) => {
                // Nothing watches from here: nothing may be read.
                HALT.store(true, Ordering::SeqCst);
                let said = "the LVM snapshots' watch stopped (it panicked): the backup was stopped";
                found.faults.said.push(said.into());
                return;
            }
        }
    }
}

/// Every mount at AT unmounted.  A plain unmount first: a lazy one could
/// leave the snapshot open for its removal.
fn unmount(at: &str) -> std::io::Result<()> {
    while let Ok(Some(_)) = mount_at(at) {
        sys::umount2(at, 0).or_else(|_| sys::umount2(at, sys::MNT_DETACH))?;
    }
    Ok(())
}

/// L's LV removed, never one without the run's name and tag: whether it was
/// removed here; Err: why it is left.
fn remove_lv(l: &MadeLv) -> Result<bool, String> {
    // autorewritten
    if !crate::sweep::is_our_lv(&l.name) || !plain(&l.vg) {
        return Ok(false);
    }
    match lv_tagged_retry(&l.vg, &l.name) {
        Ok(Some(true)) => {}
        Ok(None) => return Ok(false),
        Ok(Some(false)) => {
            let tag = crate::sweep::LV_TAG;
            return Err(format!("it isn't tagged {tag} any more: left alone"));
        }
        Err(e) => {
            return Err(format!(
                "its tag can't be read ({e}): the next run sweeps it"
            ));
        }
    }
    let at = lvm::key(&l.vg, &l.name);
    let mut tries = 0;
    loop {
        // Never SIGKILLed, as lvcreate.
        match tool::system_term_only("lvremove", &["-y", &at], T) {
            Ok(o) if o.ok() => return Ok(true),
            Ok(o) if o.stderr.contains("in use") && tries < BUSY_TRIES => {
                tries += 1;
                std::thread::sleep(BUSY_WAIT);
            }
            // Gone meanwhile.
            Ok(o) if o.stderr.contains("not found") => return Ok(false),
            Ok(o) => {
                let why = o.why(&format!("lvremove -y {at}"));
                return Err(format!("{why}: the next run sweeps it"));
            }
            Err(e) => return Err(format!("can't be removed ({e}): the next run sweeps it")),
        }
    }
}

/// The LVs the watch reads, poisoned or not.
fn lock_watched(w: &Mutex<Vec<MadeLv>>) -> std::sync::MutexGuard<'_, Vec<MadeLv>> {
    w.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Made {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// All that starts a tool or mounts runs in a process of namespaces of its
/// own (`confined`), where the folders of the system's tools hold stand-ins
/// alone: scripts that log how they were called and answer as the test says.
///
/// Not tested: the tools' time limits, that no SIGKILL ends lvcreate and
/// lvremove, `wait_device` giving up and the last lvremove (10 s each), a
/// watch whose thread can't be started, a poisoned lock.
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, create_dir_all, read_to_string, write};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    /// Has, in the process that a test runs itself again in, the namespaces
    /// of the first one.
    const OUTSIDE: &str = "BKO_TEST_LVM_LIVE";
    /// Covers every folder where the machine could be reached with a tmpfs of
    /// its own, then runs its arguments, the test program.  All after `ready`
    /// must work.
    const BOX: &str = r#"set -e; mkdir -p /sys
        dirs=$(readlink -f /dev /sys /usr/sbin /usr/bin /sbin /bin | sort -u); mount -t tmpfs bko-test-lvm /run; echo ready; mkdir /run/real
        for t in sh mount mkdir env; do cp "$(command -v $t)" /run/real/; done
        : >/run/log >/run/real/null; mount --bind /dev/null /run/real/null
        for d in $dirs; do /run/real/mount -t tmpfs bko-test-lvm "$d"; done
        : >/dev/null; /run/real/mount --bind /run/real/null /dev/null; /run/real/mkdir /dev/mapper; exec "$@""#;
    const TOOLS: &str = "lvs lvcreate lvremove lvmconfig dmsetup losetup holt";
    /// What answers can use: `$n`, this is the Nth such call; `note`, the call
    /// goes into the log; `lv VG/LV ATTR DATA% METADATA%`, a line of the room;
    /// `fail WHY`.
    const STAND_IN: &str = r#"#!/run/real/sh
        call="${0##*/} $*" n=1
        while read -r past; do [ "$past" != "$call" ] || n=$((n+1)); done </run/calls
        echo "$call" >>/run/calls
        note() { echo "$call" >>/run/log; }; fail() { echo "$*" >&2; exit 5; }
        lv() { echo "  ${1%/*}|${1#*/}|100|x||$2|$3|$4|4|20|"; }
        . /run/answers"#;
    /// The answers when all goes well: what changes something is noted.  A call
    /// that isn't written so fails.
    const USUAL: &str = r#""NAMES "*) echo "  home"; echo "  [pool_tdata]";;
        "TAGS "*) echo "  mine,bko-backup";;
        "holt ro-mount "*) note; [ -e "$4" ] || fail no device; /run/real/mount -t tmpfs -o ro "$4" "$5";;
        "lvremove -y "*) note; [ ! -e /run/bko-backup/lvm ] || fail a view is left;;
        "lvcreate "*|"dmsetup resume "*) note;; "dmsetup info "*|"losetup -n "*) ;;
        *) fail "not expected: $call";;"#;
    /// How the tests write what is long, one on each line: the starts of the
    /// tools' calls, and a run's name, as a device-mapper name has it too.
    const SHORT: &str = "CLASSIC --snapshot --extents 7 --name bko-backup-20260101-000000.0 --addtag bko-backup --setactivationskip y --ignoreactivationskip --permission r
NAMES lvs --noheadings -a -o lv_name
TAGS lvs --noheadings -o lv_tags
ROOM lvs --noheadings --nosuffix --units b --separator | -o vg_name,lv_name,lv_size,segtype,pool_lv,lv_attr,data_percent,metadata_percent,vg_extent_size,vg_free_count,lv_profile
DMRUN bko--backup--20260101--000000
RUN bko-backup-20260101-000000";

    fn long(text: &str) -> String {
        let shorts = SHORT.lines().map(|l| l.split_once(' ').unwrap());
        shorts.fold(text.into(), |t, (short, long)| t.replace(short, long))
    }

    /// Runs TEST, all of a test function, in namespaces of its own: the test
    /// program is run there again for that function alone, by the command BY
    /// if one is given.
    fn confined(by: &str, test: impl Fn()) {
        // autorewritten
        if let Ok(outside) = std::env::var(OUTSIDE) {
            check_confined(&outside);
            TOOLS.split(' ').for_each(|name| put_tool(name, STAND_IN));
            tools("");
            return test();
        }
        // CRATE::MODULE::FUNCTION::{{closure}}.  Were it another, no test
        // would run there, and this one fail.
        let name = std::any::type_name_of_val(&test).trim_end_matches("::{{closure}}");
        let name = name.split_once("::").unwrap().1;
        let ran = std::process::Command::new("timeout")
            .args("-k5 60 unshare -Urmpf --kill-child sh -c".split(' '))
            .args([BOX, "sh"])
            .args(by.split_whitespace())
            .arg(std::env::current_exe().unwrap())
            .args([name, "--exact", "--nocapture", "--test-threads=1"])
            .env(OUTSIDE, namespaces().concat())
            .output()
            .unwrap();
        if !ran.stdout.starts_with(b"ready") {
            return eprintln!("{name}: not tested, no namespaces: {ran:?}");
        }
        let [out, err] = [&ran.stdout, &ran.stderr].map(|b| String::from_utf8_lossy(b));
        let passed = ran.status.success() && out.contains(" 1 passed;");
        assert!(passed, "{}\n{out}\n{err}", ran.status);
    }

    /// This process's namespaces of users and of mounts, each `KIND:[NUMBER]`.
    fn namespaces() -> [String; 2] {
        let links = ["/proc/self/ns/user", "/proc/self/ns/mnt"];
        links.map(|l| fs::read_link(l).unwrap().display().to_string())
    }

    /// Stops the test unless its namespaces are others than OUTSIDE, no mount
    /// is shared with another one, and a tmpfs of `BOX`'s is over every folder
    /// where the machine's tools and devices are, those of the tools empty.
    fn check_confined(outside: &str) {
        // autorewritten
        let is_new = |own: &String| !outside.contains(own);
        assert!(outside.starts_with("user:[") && namespaces().iter().all(is_new));
        let table = read_to_string("/proc/thread-self/mountinfo").unwrap();
        assert_eq!(crate::ns::propagated(&table), [""; 0], "shared");
        let mounts = bko_holt::mounts::parse_mountinfo(&table);
        for dir in ["/run", "/dev", "/sys"].iter().chain(tool::DIRS) {
            let at = fs::canonicalize(dir).unwrap();
            let m = crate::ns::mount_at(&mounts, &at).unwrap();
            let is = (Path::new(&m.target), &*m.fstype, &*m.source);
            assert_eq!(is, (&*at, "tmpfs", "bko-test-lvm"));
            let empty = fs::read_dir(&at).unwrap().next().is_none();
            assert!(empty || !tool::DIRS.contains(dir), "{dir} has tools");
        }
    }

    fn put_tool(name: &str, script: &str) {
        let at = format!("/usr/sbin/{name}");
        write(&at, script).unwrap();
        fs::set_permissions(at, PermissionsExt::from_mode(0o755)).unwrap();
    }

    /// From now on the tools answer so, and have had no call: ANSWERS, branches
    /// of a shell's `case` on the call, before the `USUAL` ones.
    fn tools(answers: &str) {
        let text = long(&format!("case $call in\n{answers}\n{USUAL}\nesac\n"));
        // At once: the watch may be asking.
        write("/run/answers.new", text).unwrap();
        fs::rename("/run/answers.new", "/run/answers").unwrap();
        write("/run/calls", "").unwrap();
    }

    /// Adds LINES, each `WHAT: LINE`, to the log, where the tools' calls are too.
    fn log(what: &str, lines: impl IntoIterator<Item = impl std::fmt::Display>) {
        let mut f = fs::File::options().append(true).open("/run/log").unwrap();
        let lines = lines.into_iter().map(|l| format!("{what}: {l}\n"));
        std::io::Write::write_all(&mut f, lines.collect::<String>().as_bytes()).unwrap();
    }

    fn log_faults(f: &Faults) {
        let ceiling = |c: &Ceiling| format!("{} ({}) in {}: {}", c.lv, c.path, c.pool, c.why);
        log("ceiling", f.ceiling.iter().map(ceiling));
        log("overflowed", &f.overflowed);
        log("said", &f.said);
    }

    /// The log since it was last read must have WANT's lines.
    #[track_caller]
    fn logged(want: &str) {
        let log = read_to_string("/run/log").unwrap();
        write("/run/log", "").unwrap();
        let mut got = log.lines();
        for wanted in long(want).lines().map(str::trim) {
            assert_eq!(got.next(), Some(wanted), "in\n{log}");
        }
        assert_eq!(got.next(), None, "in\n{log}");
    }

    /// LVS of vg (else `VG/LVS`), each `LV:EXTENTS` for a classic snapshot (`LV`:
    /// of 7) or `LV:thin`, with `:FSTYPE` if it isn't ext4.
    fn plan(lvs: &str) -> VgPlan {
        // autorewritten
        let (vg, lvs) = lvs.split_once('/').unwrap_or(("vg", lvs));
        let snap = |s: &str| {
            let parts: Vec<&str> = s.split(':').collect();
            let (how, pool) = (*parts.get(1).unwrap_or(&"7"), format!("{vg}/pool"));
            let classic = how.parse().ok().map(|extents| How::Classic { extents });
            lvm::Snap {
                path: format!("/{}", parts[0]),
                lv: parts[0].into(),
                fstype: (*parts.get(2).unwrap_or(&"ext4")).into(),
                how: classic.unwrap_or(How::Thin { pool }),
            }
        };
        let (vg, snaps) = (vg.into(), lvs.split(' ').map(snap).collect());
        VgPlan { vg, snaps }
    }

    const STAMP: &str = "20260101-000000";

    /// The snapshots of PLANS (a `, ` between them), made: RUN.0, RUN.1...  As
    /// if of tmpfs, since ext4 can't be mounted here.
    fn made(plans: &str) -> Made {
        let mut m = Made::default();
        for lvs in plans.split(", ") {
            m.snap(&plan(lvs), STAMP, &mut |_| {}).unwrap();
        }
        m.lvs.iter_mut().for_each(|l| l.fstype = "tmpfs".into());
        write("/run/log", "").unwrap();
        m
    }

    /// `take` for each of PLANS, which fails: logs what is said, and why it
    /// failed (of a mount not all: its numbers are never the same).
    fn take(plans: &str) {
        for lvs in plans.split(", ") {
            let mut m = Made::default();
            let (mut say, holt) = (|l: &str| log("said", [l]), "/usr/sbin/holt".into());
            let end = m.take(&plan(lvs), STAMP, &holt, &mut Taken::default(), &mut say);
            // (Drained: its release would take as long again.)
            let held = format!("{} held", m.lvs.drain(..).len());
            log(&held, end.unwrap_err().split(" is Some(").take(1));
        }
    }

    /// Waits until F comes true, for as long as a busy machine may need.
    #[track_caller]
    fn soon(f: impl Fn() -> bool) {
        let from = Instant::now();
        while !f() {
            assert!(from.elapsed() < Duration::from_secs(10), "it never came");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The device-mapper device NAME.  Its link in /dev/mapper leads right to its
    /// folder in /sys: only that folder's name counts.
    fn put_device(name: &str) {
        let at = long(&format!("/sys/block/{name}.dm"));
        create_dir_all(format!("{at}/dm")).unwrap();
        write(format!("{at}/dm/name"), long(name) + "\n").unwrap();
        symlink(at, long(&format!("/dev/mapper/{name}"))).unwrap();
    }

    fn mount_tmpfs(source: &str, at: &str) {
        create_dir_all(at).unwrap();
        sys::mount(Some(&long(source)), at, Some("tmpfs"), 0, None).unwrap();
    }

    #[test]
    fn names() {
        let names = ",vg,h_1-x,-x,a+b,.,..,...,a/b,a b,a\n,é".split(',');
        let plain_ones: Vec<&str> = names.filter(|n| plain(n)).collect();
        assert_eq!(plain_ones, ["vg", "h_1-x", "a+b", "..."]);
        assert!(plain(&"a".repeat(127)) && !plain(&"a".repeat(128)));
        assert_eq!(dm_name("rl_host-1", "a--b.0"), "rl_host--1-a----b.0");
    }

    #[test]
    fn reads() {
        // autorewritten
        confined("", || {
            // The threshold can't be read the third time.
            tools("'ROOM vg b') lv vg/a;; 'ROOM broken') lv broken/a; exit 5;;
                'lvmconfig --typeconfig full activation/thin_pool_autoextend_threshold') echo thin_pool_autoextend_threshold=70; [ $n != 3 ] || exit 5;;");
            for (vgs, want) in [
                ("vg -x b", r#"["vg"] ["vg/a"] Some(70)"#),
                ("broken", "[] [] Some(70)"),
                ("-x", "[] [] None"),
                ("vg b", r#"["vg"] ["vg/a"] None"#),
            ] {
                let f = facts(&vgs.split(' ').map(String::from).collect::<Vec<_>>());
                let (vgs, lvs, threshold) = (f.vgs.keys(), f.lvs.keys(), f.thin_autoextend);
                assert_eq!(format!("{vgs:?} {lvs:?} {threshold:?}"), want);
            }

            mount_tmpfs("below", "/run/a/b");
            mount_tmpfs("on-top", "/run/a/b");
            assert_eq!(mount_at("/run/a/b").unwrap().unwrap().source, "on-top");
            assert!(mount_at("/run/a").unwrap().is_none());

            put_device("other");
            let why = wait_device("/dev/mapper/other", "x").unwrap_err();
            assert_eq!(why, "/dev/mapper/other isn't the device-mapper device x");

            // An lvs that can tell is asked once, and nothing is waited for (on
            // a busy machine one try may be slow, not all).
            tools("'TAGS vg/x') echo bko-backup2,x;; 'TAGS vg/gone') fail it is not found;;");
            let at_once = |_| {
                let from = Instant::now();
                let tagged = ["ours", "x", "gone"].map(|lv| lv_tagged_retry("vg", lv).unwrap());
                assert_eq!(tagged, [Some(true), Some(false), None]);
                from.elapsed() < Duration::from_secs(1)
            };
            assert!((0..5).any(at_once));
        });
    }

    /// The first LV can't be viewed: its file system is none that can be
    /// mounted here.  An `lvs` that can't tell is asked three times.
    #[test]
    fn takes() {
        // autorewritten
        confined("", || {
            put_device("vg-DMRUN.0");
            take("home:7 srv:thin one:1");
            logged("lvcreate CLASSIC vg/home
                said: LVM vg/home (/home): snapshot vg/RUN.0 of 7 extents
                lvcreate --snapshot --name RUN.1 --addtag bko-backup --setactivationskip y --ignoreactivationskip --permission r vg/srv
                said: LVM vg/srv (/srv): thin snapshot vg/RUN.1 in vg/pool
                lvcreate --snapshot --extents 1 --name RUN.2 --addtag bko-backup --setactivationskip y --ignoreactivationskip --permission r vg/one
                said: LVM vg/one (/one): snapshot vg/RUN.2 of 1 extent
                holt ro-mount -t ext4 /dev/mapper/vg-DMRUN.0 /run/bko-backup/lvm/0
                3 held: LVM vg/home (/home): /run/bko-backup/lvm/0: the view of /dev/mapper/vg-DMRUN.0");
            tools("'NAMES none') fail no VG;; 'NAMES taken') echo ' [RUN.0]';; lvcreate*killed/a) kill -9 $$;;
                'TAGS other/'*) echo bko-backup2,x;; 'TAGS made/'*|'TAGS killed/'*) fail locked $n;;");
            take("-v/a, none/a, vg/-l b, vg/a:7:btrfs b, taken/a b, other/a b, made/a, killed/a");
            logged("0 held: LVM volume group -v: its name isn't one lvcreate is given
                0 held: LVM volume group none: `NAMES none` exited 5: no VG
                0 held: LVM vg/-l (/-l): its name isn't one lvcreate is given
                0 held: LVM vg/a (/a): btrfs isn't snapshotted
                0 held: LVM taken/a (/a): taken/RUN.0 there already, not made by this run
                lvcreate CLASSIC other/a
                0 held: LVM other/a (/a): lvcreate made no other/RUN.0 tagged bko-backup
                lvcreate CLASSIC made/a
                1 held: LVM made/a (/a): whether lvcreate made made/RUN.0 couldn't be read (`TAGS made/RUN.0` exited 5: locked 3)
                1 held: LVM killed/a (/a): `lvcreate CLASSIC killed/a` was killed by signal 9");
            let end = Made::default().snap(&plan("a"), "today", &mut |_| {});
            assert!(end.unwrap_err().ends_with("today\" isn't a run's stamp"));
        });
    }

    /// The devices left suspended are listed in another order than they must be
    /// resumed in, with another's and one that isn't suspended.
    #[test]
    fn takes_after_a_failed_lvcreate() {
        // autorewritten
        confined("", || {
            tools("lvcreate*) fail full;; 'TAGS clean/'*) fail locked;; 'TAGS late/'*) [ $n = 2 ] || fail locked; echo bko-backup;;
                'TAGS '*) fail it is not found;; 'dmsetup resume c-DMRUN.0') fail busy;;
                'dmsetup info -c --noheadings --separator | -o name,suspended') echo 't-a|Active'
                    for d in c-a ' c-DMRUN.0 ' c-x c-DMRUN.0-cow c-a-real t-pool t-pool-tpool; do echo \"$d|Suspended \"; done;;");
            take("clean/a, late/a, c/a, t/a:thin");
            put_tool("dmsetup", "#!/nowhere");
            take("c/a");
            logged("0 held: LVM clean/a (/a): `lvcreate CLASSIC clean/a` exited 5: full
                1 held: LVM late/a (/a): `lvcreate CLASSIC late/a` exited 5: full
                dmsetup resume c-a-real
                dmsetup resume c-DMRUN.0-cow
                dmsetup resume c-a
                said: LVM c/a (/a): lvcreate left c-a-real suspended: resumed
                said: LVM c/a (/a): lvcreate left c-DMRUN.0-cow suspended: resumed
                said: LVM c/a (/a): lvcreate left c-DMRUN.0 suspended and it couldn't be resumed (`dmsetup resume c-DMRUN.0` exited 5: busy): writes to it hang until `dmsetup resume c-DMRUN.0`
                said: LVM c/a (/a): lvcreate left c-a suspended: resumed
                0 held: LVM c/a (/a): `lvcreate CLASSIC c/a` exited 5: full
                dmsetup resume t-pool-tpool
                dmsetup resume t-pool
                said: LVM t/a (/a): lvcreate left t-pool-tpool suspended: resumed
                said: LVM t/a (/a): lvcreate left t-pool suspended: resumed
                0 held: LVM t/a (/a): `lvcreate --snapshot --name RUN.0 --addtag bko-backup --setactivationskip y --ignoreactivationskip --permission r t/a` exited 5: full
                said: LVM c/a (/a): whether lvcreate left a device suspended couldn't be read (dmsetup)
                0 held: LVM c/a (/a): `lvcreate CLASSIC c/a` exited 5: full");
        });
    }

    #[test]
    fn views() {
        // autorewritten
        confined("", || {
            // What is mounted in /run is shared (MS_SHARED), until it is made
            // private.
            sys::mount(None, "/run", None, 1 << 20, None).unwrap();
            put_device("vg-DMRUN.0");
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                put_device("vg-DMRUN.1");
            });
            let (mut m, p) = (made("a:7 b:thin"), plan("b:thin a:7"));
            let (mut taken, holt) = (Taken::default(), "/usr/sbin/holt".into());
            m.views(&p, &holt, &mut taken).unwrap();
            let why = m.views(&p, &holt, &mut taken).unwrap_err();
            assert_eq!(why, "LVM vg/b (/b): its snapshot wasn't made");
            let v = &taken.entries["/a"];
            assert_eq!((&*v.at, &*v.root), ("/run/bko-backup/lvm/1", "/"));
            assert!(v.snapshot && !v.unmounted && taken.entries.contains_key("/b"));
            let shared = crate::ns::propagated(&read_to_string("/proc/self/mountinfo").unwrap());
            assert_eq!(shared, ["/run"]);
            assert_eq!(fs::metadata("/run/bko-backup").unwrap().mode(), 0o40_700);
            // One mounted over, one held open: both go, before the LVs do.
            mount_tmpfs("x", "/run/bko-backup/lvm/0");
            let _open = fs::File::open("/run/bko-backup/lvm/1").unwrap();
            assert_eq!(m.release(), ["LVM: 2 snapshots removed"]);

            // Whatever isn't the snapshot, whole and read-only, is no view of it.
            // VOLUME GROUP: what bko-holt does => what comes of it.
            let cases = "replayed: $m -t tmpfs -o ro /dev/mapper/bko-holt-12-x $5 => Ok(())
                other: $m -t tmpfs -o ro /dev/mapper/bko-holt-x $5 => lvm/0: the view of /dev/mapper/other-
                writable: $m -t tmpfs $4 $5 => lvm/0: the view of /dev/mapper/writable-
                type: $m -t ramfs -o ro $4 $5 => lvm/0: the view of /dev/mapper/type-
                part: $m -t tmpfs $4 $5; /run/real/mkdir $5/a; $m --bind $5/a $5; $m -o remount,bind,ro $5 => lvm/0: the view of /dev/mapper/part-
                failed: $m -t tmpfs -o ro $4 $5; fail bad => /run/bko-backup/lvm/0` exited 5: bad
                none: : => LVM none/a (/a): /run/bko-backup/lvm/0 can't be made private: ";
            for case in cases.lines() {
                let (vg, case) = case.trim_start().split_once(": ").unwrap();
                let (does, want) = case.split_once(" => ").unwrap();
                put_device(&format!("{vg}-DMRUN.0"));
                let lvs = format!("{vg}/a");
                m = made(&lvs);
                assert!(!m.is_empty());
                tools(&format!("holt*) m=/run/real/mount; {does};;"));
                let end = format!("{:?}", m.views(&plan(&lvs), &holt, &mut taken));
                assert!(end.contains(want), "{vg}: {end}");
                assert_eq!(m.release(), ["LVM: 1 snapshot removed"], "{vg}");
            }
        });
    }

    #[test]
    fn checks() {
        // autorewritten
        confined("", || {
            let m = made("wg/z, vg/a:thin c");
            let look = |stops: bool, room: &str| {
                tools(&format!("'ROOM vg wg') {room};;"));
                let mut found = Found::default();
                // Again: nothing more is said.
                let both = [(); 2].map(|()| check(&m.lvs, 90, &mut found));
                assert_eq!(both, [stops; 2], "{room}");
                log_faults(&found.faults);
            };
            let fine = "lv wg/RUN.0 swi-aos--- 99.99; lv vg/RUN.2 swi-aos--- 99.99; lv vg/pool twi-aotz-- 89.99 89.99";
            look(false, fine);
            look(true, &format!("{fine}; lv vg/pool twi-aotz-- 90.00 1.00"));
            look(true, &format!("{fine}; lv vg/pool twi-aotz-- 1.00 91.20"));
            look(true, &format!("{fine}; lv wg/RUN.0 swi-I-s--- 5.00"));
            look(true, "echo");
            // All of them, then a classic one alone.  Only the third read
            // succeeds: it has the count start anew.
            for (lvs, stops) in [(&m.lvs[..], true), (&m.lvs[..1], false)] {
                tools(&format!("'ROOM '*) [ $n = 3 ] || fail locked; {fine};;"));
                let mut found = Found::default();
                let stopped: Vec<bool> = (0..7).map(|_| check(lvs, 90, &mut found)).collect();
                assert_eq!(stopped, [false, false, false, false, false, stops, stops]);
                log_faults(&found.faults);
            }
            logged("ceiling: vg/a (/a) in vg/pool: its data is 90.00% full
                ceiling: vg/a (/a) in vg/pool: its metadata is 91.20% full
                overflowed: LVM snapshot wg/RUN.0 of wg/z (/z)
                ceiling: vg/a (/a) in vg/pool: it isn't there
                overflowed: LVM snapshot wg/RUN.0 of wg/z (/z)
                overflowed: LVM snapshot vg/RUN.2 of vg/c (/c)
                ceiling: vg/a (/a) in vg/pool: its room couldn't be read 3 times in a row
                said: the LVM snapshots' room couldn't be read 3 times in a row: their overflow is checked again before they are removed");
            // With none there nothing is asked, by the last look neither.
            tools("");
            assert!(!check(&[], 90, &mut Found::default()));
            assert!(Made::default().faults().is_empty());
            assert_eq!(read_to_string("/run/calls").unwrap(), "");
        });
    }

    #[test]
    fn watches() {
        // autorewritten
        confined("", || {
            let halted = || HALT.load(Ordering::SeqCst);
            // Until two whole checks have been made since the last `tools`.
            let checked = || {
                let calls = || read_to_string("/run/calls").unwrap();
                soon(|| calls().matches(&long("ROOM")).count() >= 3);
            };
            let snap = |m: &mut Made, lvs: &str| m.snap(&plan(lvs), STAMP, &mut |_| {});
            // An earlier run's.
            HALT.store(true, Ordering::SeqCst);
            let mut m = Made::default();
            m.watch(90, Duration::from_millis(20));
            // The first one asked for stands.
            m.watch(1, WATCH_EVERY);
            tools("'ROOM '*) lv vg/pool x 50.00;;");
            snap(&mut m, "a:thin").unwrap();
            checked();
            assert!(!halted());
            tools("'ROOM '*) lv vg/pool x 95.00;;");
            soon(halted);
            // Nothing takes it back: no better room, no other snapshot.
            tools("'ROOM '*) lv vg/pool x 50.00;;");
            snap(&mut m, "-").unwrap_err();
            checked();
            assert!(halted());
            // One made since is watched too: it has overflowed.
            snap(&mut m, "b").unwrap();
            tools("'ROOM '*) lv vg/pool x 50.00; lv vg/RUN.1 swi-I-s---;;");
            checked();
            let found = lock_found(&m.watch.as_ref().unwrap().found).faults.clone();
            // The last look finds it too, and doesn't say it again.
            assert_eq!(m.faults().overflowed, found.overflowed);
            assert!(m.watch.is_none() && !m.release().is_empty());
            assert!(m.armed.is_none() && lock_watched(&m.watched).is_empty());
            // The last look alone.
            let mut last = made("a:thin fine full gone");
            log_faults(&found);
            tools("'ROOM vg') lv vg/RUN.1 swi-aos--- 1.00; lv vg/RUN.2 swi-I-s--- 1.00;;");
            log_faults(&last.faults());
            tools("'ROOM vg') fail locked;;");
            last.lvs.truncate(2);
            log_faults(&last.faults());
            logged("ceiling: vg/a (/a) in vg/pool: its data is 95.00% full
                overflowed: LVM snapshot vg/RUN.1 of vg/b (/b)
                overflowed: LVM snapshot vg/RUN.2 of vg/full (/full)
                overflowed: LVM snapshot vg/RUN.3 of vg/gone (/gone)
                overflowed: LVM snapshot vg/RUN.1 of vg/fine (/fine) (whether it overflowed couldn't be read)");
        });
    }

    /// std's `Command` panics when a program can't be started and the child that
    /// was to run it can't be waited for, as where SIGCHLD is ignored.
    #[test]
    fn a_check_that_panics() {
        // autorewritten
        confined("/run/real/env --ignore-signal=CHLD", || {
            put_tool("lvs", "#!/nowhere");
            let l = MadeLv {
                vg: "vg".into(),
                name: "x".into(),
                origin: "a".into(),
                path: "/a".into(),
                fstype: "ext4".into(),
                how: How::Classic { extents: 1 },
                viewed: false,
            };
            let mut m = Made::default();
            lock_watched(&m.watched).push(l.clone());
            m.lvs.push(l);
            m.watch(90, Duration::from_millis(20));
            soon(|| HALT.load(Ordering::SeqCst));
            // No tool can be used for a last look, or for the release.
            m.lvs.clear();
            let said = "the LVM snapshots' watch stopped (it panicked): the backup was stopped";
            assert_eq!(m.faults().said, [said]);
        });
    }

    /// Each volume group's LV has another end.
    #[test]
    fn releases() {
        // autorewritten
        confined("", || {
            let mut m = made("fine/a, home/a, untagged/a, gone/a, locked/a, busy/a, lost/a, bad/a");
            // Another's.
            m.lvs[1].name = "home".into();
            // A killed ro-mount left two loop devices.
            tools("'losetup -n '*) for n in 7 8; do echo /dev/loop$n /run/bko-holt/bko-holt-4194999-x.cow; done;;
                'losetup -d /dev/loop7') note;; 'losetup -d /dev/loop8') fail busy;;
                'TAGS untagged/'*) echo x;; 'TAGS gone/'*) fail Failed to find it;; 'TAGS locked/'*) fail locked $n;;
                'lvremove -y busy/'*) [ $n = 3 ] || fail it is in use;;
                'lvremove -y lost/'*) fail it is not found;; 'lvremove -y bad/'*) fail bad;;");
            log("said", m.release());
            log("left", [m.left().join(" ")]);
            logged("losetup -d /dev/loop7
                lvremove -y fine/RUN.0
                said: removed loop device /dev/loop7 (a killed bko-holt ro-mount's)
                said: `losetup -d /dev/loop8` exited 5: busy
                said: LVM snapshot bad/RUN.7 of bad/a (/a): `lvremove -y bad/RUN.7` exited 5: bad: the next run sweeps it
                said: LVM snapshot locked/RUN.4 of locked/a (/a): its tag can't be read (`TAGS locked/RUN.4` exited 5: locked 3): the next run sweeps it
                said: LVM snapshot untagged/RUN.2 of untagged/a (/a): it isn't tagged bko-backup any more: left alone
                said: LVM: 2 snapshots removed
                left: bad/RUN.7 locked/RUN.4 untagged/RUN.2");
            tools("");
            assert_eq!(m.release(), [""; 0], "again");
            assert_eq!(read_to_string("/run/calls").unwrap(), "", "again");
            // Dropped, it is released too; and the watch, which sleeps by then,
            // ends soon all the same.
            m = made("a");
            m.watch(90, WATCH_EVERY);
            std::thread::sleep(Duration::from_millis(50));
            let from = Instant::now();
            drop(m);
            assert!(from.elapsed() < WATCH_EVERY / 2);
            logged("lvremove -y vg/RUN.0");
            // An lvremove that can't be started.
            m = made("a");
            put_tool("lvremove", "#!/nowhere");
            assert!(m.release()[0].contains("): can't be removed (/usr/sbin/lvremove"));
        });
    }
}
