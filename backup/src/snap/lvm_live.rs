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

impl Made {
    /// The watch asked for: from the first snapshot made on (now, when
    /// there is one), checking every EVERY each snapshot made so far: a
    /// thin pool at `STOP_PCT`, a classic snapshot overflowed.
    pub fn watch(&mut self, stop_pct: u64, every: Duration) {
        if self.armed.is_none() {
            self.armed = Some((stop_pct, every));
        }
        self.start_watch();
    }

    /// The watch's thread started, once it is asked for and a snapshot is
    /// there.
    fn start_watch(&mut self) {
        let Some((stop_pct, every)) = self.armed else {
            return;
        };
        if self.lvs.is_empty() || self.watch.is_some() {
            return;
        }
        let quit = Arc::new(AtomicBool::new(false));
        let found = Arc::new(Mutex::new(Found::default()));
        let lvs = Arc::clone(&self.watched);
        let (q, fd) = (Arc::clone(&quit), Arc::clone(&found));
        let thread = std::thread::Builder::new()
            .name("bko-lvm-watch".into())
            .spawn(move || {
                let tick = Duration::from_millis(100).min(every);
                'watch: loop {
                    let from = Instant::now();
                    while from.elapsed() < every {
                        if q.load(Ordering::SeqCst) {
                            break 'watch;
                        }
                        std::thread::sleep(tick);
                    }
                    let now: Vec<MadeLv> = lock_watched(&lvs).clone();
                    let mut f = lock_found(&fd);
                    let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        check(&now, stop_pct, &mut f)
                    }));
                    match checked {
                        Ok(true) => HALT.store(true, Ordering::SeqCst),
                        Ok(false) => {}
                        Err(_) => {
                            // Nothing watches from here: nothing may be read.
                            HALT.store(true, Ordering::SeqCst);
                            f.faults.said.push(
                                "the LVM snapshots' watch stopped (it panicked): the backup was stopped"
                                    .into(),
                            );
                            break 'watch;
                        }
                    }
                }
            });
        match thread {
            Ok(t) => {
                self.watch = Some(Watch {
                    quit,
                    found,
                    thread: Some(t),
                });
            }
            Err(e) => {
                // No watch: nothing may be read meanwhile.
                HALT.store(true, Ordering::SeqCst);
                lock_found(&found)
                    .faults
                    .said
                    .push(format!("the watch couldn't be started: {e}"));
                self.watch = Some(Watch {
                    quit,
                    found,
                    thread: None,
                });
            }
        }
    }

    /// The watch ended, and the classic snapshots checked once more
    /// (before they are removed, Run step 10): what was found.
    pub fn faults(&mut self) -> Faults {
        let mut f = self.watch.take().map(|mut w| w.end()).unwrap_or_default();
        let classic: Vec<&MadeLv> = self
            .lvs
            .iter()
            .filter(|l| matches!(l.how, How::Classic { .. }))
            .collect();
        if classic.is_empty() {
            return f;
        }
        let mut vgs: Vec<&str> = classic.iter().map(|l| l.vg.as_str()).collect();
        vgs.sort_unstable();
        vgs.dedup();
        let facts = read_lvs(&vgs, T).map(|(_, l)| l);
        for l in classic {
            let s = match &facts {
                Some(lvs)
                    if lvs
                        .get(&lvm::key(&l.vg, &l.name))
                        .is_some_and(|s| !s.overflowed()) =>
                {
                    continue;
                }
                Some(_) => l.shown(),
                None => format!("{} (whether it overflowed couldn't be read)", l.shown()),
            };
            if !f.overflowed.contains(&s) && !f.overflowed.contains(&l.shown()) {
                f.overflowed.push(s);
            }
        }
        f
    }

    /// Everything taken away (the tree released first: nothing may hold a
    /// view); what is said.  Again: nothing.
    #[allow(
        clippy::too_many_lines,
        reason = "the views, the throwaways, then each LV"
    )]
    pub fn release(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(mut w) = self.watch.take() {
            let _ = w.end();
        }
        self.armed = None;
        lock_watched(&self.watched).clear();
        for at in self.views.drain(..).rev() {
            while mount_at(&at).ok().flatten().is_some() {
                // A plain unmount first: a lazy one could leave the
                // snapshot open for its removal.
                if sys::umount2(&at, 0).is_ok() {
                    continue;
                }
                if let Err(e) = sys::umount2(&at, sys::MNT_DETACH) {
                    out.push(format!("{at}: {e}"));
                    break;
                }
            }
            let _ = std::fs::remove_dir(&at);
        }
        let _ = std::fs::remove_dir(VIEW_DIR);
        if !self.lvs.is_empty() {
            // A bko-holt ro-mount killed mid-replay leaves its throwaway
            // snapshot holding the LV snapshot open: removed first.
            let mut sw = crate::sweep::Swept::default();
            crate::sweep::holt_snapshots(&mut sw);
            out.extend(sw.removed.iter().map(|r| format!("removed {r}")));
            out.extend(sw.failed);
        }
        let mut removed = 0;
        for l in self.lvs.drain(..).rev() {
            // Never anything but an LV of the run's name and tag.
            if !crate::sweep::is_our_lv(&l.name) || !plain(&l.vg) {
                continue;
            }
            let at = lvm::key(&l.vg, &l.name);
            match lv_tagged_retry(&l.vg, &l.name) {
                Ok(Some(true)) => {}
                Ok(None) => continue,
                Ok(Some(false)) => {
                    out.push(format!(
                        "{}: it isn't tagged {} any more: left alone",
                        l.shown(),
                        crate::sweep::LV_TAG
                    ));
                    self.left.push(at);
                    continue;
                }
                Err(e) => {
                    out.push(format!(
                        "{}: its tag can't be read ({e}): the next run sweeps it",
                        l.shown()
                    ));
                    self.left.push(at);
                    continue;
                }
            }
            let mut tries = 0;
            loop {
                // Never SIGKILLed, as lvcreate.
                match tool::system_term_only("lvremove", &["-y", &at], T) {
                    Ok(o) if o.ok() => {
                        removed += 1;
                        break;
                    }
                    Ok(o) if o.stderr.contains("in use") && tries < 20 => {
                        tries += 1;
                        std::thread::sleep(Duration::from_millis(500));
                    }
                    Ok(o) if o.stderr.contains("not found") => break,
                    Ok(o) => {
                        out.push(format!(
                            "{}: {}: the next run sweeps it",
                            l.shown(),
                            o.why(&format!("lvremove -y {at}"))
                        ));
                        self.left.push(at);
                        break;
                    }
                    Err(e) => {
                        out.push(format!(
                            "{}: can't be removed ({e}): the next run sweeps it",
                            l.shown()
                        ));
                        self.left.push(at);
                        break;
                    }
                }
            }
        }
        if removed > 0 {
            out.push(format!(
                "LVM: {removed} snapshot{} removed",
                if removed == 1 { "" } else { "s" }
            ));
        }
        out
    }
}

/// The LVs the watch reads, poisoned or not.
fn lock_watched(w: &Mutex<Vec<MadeLv>>) -> std::sync::MutexGuard<'_, Vec<MadeLv>> {
    match w.lock() {
        Ok(v) => v,
        Err(p) => p.into_inner(),
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::{dm_name, plain};

    #[test]
    fn names() {
        for n in ["vg", "rl_host-1", "bko-backup-20261221-101500.0", "a+b"] {
            assert!(plain(n), "{n}");
        }
        for n in ["", "-x", ".", "..", "a/b", "a b", "a\n"] {
            assert!(!plain(n), "{n:?}");
        }
        assert_eq!(
            dm_name("rl_host-1", "bko-backup-20261221-101500.0"),
            "rl_host--1-bko--backup--20261221--101500.0"
        );
    }
}
