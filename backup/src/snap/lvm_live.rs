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
//!    the mount table (its type, root `/`, `ro`).
//!
//! Once the groups are made, a thread watches them every `WATCH_EVERY`
//! (`lvs`): a thin pool at `room.thin_stop_pct` of its data or metadata
//! (a full pool errors the running system's writes to every thin LV in
//! it), a classic snapshot that overflowed (invalid: its reads fail), or
//! the room unreadable `UNREAD_MAX` times in a row sets `HALT`, which
//! stops rustic-bko (nothing saved).  `faults` ends the watch and checks
//! the classic snapshots once more, before they are removed (Run step
//! 10).  `release` undoes the rest, whatever the run reached: the views
//! unmounted, each LV this run made removed by its name (`lvremove -y
//! VG/NAME`, retried while in use).  A run killed before that leaves them
//! to the next run's sweep (sweep.rs).

use super::Taken;
use super::lvm::{self, Ceiling, Faults, How, VgPlan};
use crate::ns::sys;
use crate::tool;
use crate::tree::View;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where the snapshots are mounted.
pub const VIEW_DIR: &str = "/run/bko-backup/lvm";

/// How often the watch reads the snapshots' room.
pub const WATCH_EVERY: Duration = Duration::from_secs(10);

/// How many reads of the room in a row may fail before the watch stops
/// the backup (it can't tell the pool isn't filling).
pub const UNREAD_MAX: u32 = 3;

/// Set by the watch to stop rustic-bko (`Host::watch_flag`).
pub static HALT: AtomicBool = AtomicBool::new(false);

const T: Duration = Duration::from_secs(300);
/// `bko-holt ro-mount` may replay a log.
const MOUNT_T: Duration = Duration::from_secs(600);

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
    let t = std::fs::read_to_string("/proc/thread-self/mountinfo")
        .map_err(|e| format!("mountinfo: {e}"))?;
    Ok(bko_holt::mounts::parse_mountinfo(&t)
        .into_iter()
        .rev()
        .find(|m| m.target == at))
}

/// Whether N is a VG or LV name LVM takes, and no option.
pub fn plain(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 127
        && !n.starts_with('-')
        && n != "."
        && n != ".."
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'_' | b'.' | b'-'))
}

/// The device-mapper name of VG's LV (each `-` doubled, then joined by
/// one).
pub fn dm_name(vg: &str, lv: &str) -> String {
    format!("{}-{}", vg.replace('-', "--"), lv.replace('-', "--"))
}

/// `lvs`' facts of the volume groups VGS: their extents, their LVs'.
/// Nothing when lvs isn't there or fails (read live, said).
pub fn facts(vgs: &[String]) -> lvm::Facts {
    let mut f = lvm::Facts::default();
    let vgs: Vec<&str> = vgs
        .iter()
        .map(String::as_str)
        .filter(|v| plain(v))
        .collect();
    if vgs.is_empty() || tool::which("lvs").is_none() {
        return f;
    }
    if let Some((v, l)) = read_lvs(&vgs) {
        f.vgs = v;
        f.lvs = l;
    }
    f
}

type LvsFacts = (
    BTreeMap<String, lvm::VgFacts>,
    BTreeMap<String, lvm::LvFacts>,
);

fn read_lvs(vgs: &[&str]) -> Option<LvsFacts> {
    let mut args: Vec<&str> = lvm::LVS_ARGS.to_vec();
    args.extend(vgs);
    let o = tool::system("lvs", &args, T).ok()?;
    o.ok().then(|| lvm::parse_lvs(&o.stdout))
}

/// The LV names of VG (`lvs -a`: hidden ones too).
fn names_in(vg: &str) -> Result<Vec<String>, String> {
    let args = ["--noheadings", "-a", "-o", "lv_name", vg];
    let o = tool::system("lvs", &args, T)?;
    if !o.ok() {
        return Err(o.why(&tool::shown("lvs", &args)));
    }
    Ok(o.stdout
        .lines()
        .map(|l| l.trim().trim_matches(['[', ']']).to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

/// Whether VG/NAME is there with the run's tag.
fn ours_there(vg: &str, name: &str) -> bool {
    let at = lvm::key(vg, name);
    let args = ["--noheadings", "-o", "lv_tags", at.as_str()];
    tool::system("lvs", &args, T).is_ok_and(|o| {
        o.ok()
            && o.stdout
                .trim()
                .split(',')
                .any(|t| t.trim() == crate::sweep::LV_TAG)
    })
}

/// DEV, once it is there and is the device-mapper device NAME (up to 10 s:
/// udev may still be making it).
fn wait_device(dev: &str, name: &str) -> Result<(), String> {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let found = std::fs::canonicalize(dev).ok().and_then(|p| {
            let k = p.file_name()?.to_str()?.to_string();
            let n = std::fs::read_to_string(format!("/sys/block/{k}/dm/name")).ok()?;
            Some(n.trim() == name)
        });
        match found {
            Some(true) => return Ok(()),
            Some(false) => return Err(format!("{dev} isn't the device-mapper device {name}")),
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
    path: String,
    how: How,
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
    unread: u32,
    pools_said: Vec<String>,
}

/// The watch's thread.
struct Watch {
    quit: Arc<AtomicBool>,
    found: Arc<Mutex<Found>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch").finish_non_exhaustive()
    }
}

impl Watch {
    fn end(&mut self) -> Faults {
        self.quit.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.found
            .lock()
            .map(|f| f.faults.clone())
            .unwrap_or_default()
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
    let mut vgs: Vec<&str> = lvs.iter().map(|l| l.vg.as_str()).collect();
    vgs.sort_unstable();
    vgs.dedup();
    let Some((_, facts)) = read_lvs(&vgs) else {
        found.unread += 1;
        if found.unread < UNREAD_MAX {
            return false;
        }
        // The pools can't be told not to be filling: stop as at the
        // ceiling.
        let mut halt = false;
        for l in lvs {
            if let How::Thin { pool } = &l.how {
                if !found.pools_said.contains(pool) {
                    found.pools_said.push(pool.clone());
                }
                if !found
                    .faults
                    .ceiling
                    .iter()
                    .any(|c| c.lv == lvm::key(&l.vg, &l.origin))
                {
                    found.faults.ceiling.push(Ceiling {
                        lv: lvm::key(&l.vg, &l.origin),
                        path: l.path.clone(),
                        pool: pool.clone(),
                        why: format!("its room couldn't be read {UNREAD_MAX} times in a row"),
                    });
                }
                halt = true;
            }
        }
        if !halt && found.unread == UNREAD_MAX {
            found.faults.said.push(format!(
                "the LVM snapshots' room couldn't be read {UNREAD_MAX} times in a row: their overflow is checked again before they are removed"
            ));
        }
        return halt;
    };
    found.unread = 0;
    let mut halt = false;
    for l in lvs {
        match &l.how {
            How::Thin { pool } => {
                let p = facts.get(pool);
                let why = match p {
                    Some(p) => lvm::at_ceiling(p.data, p.meta, stop_pct),
                    None => Some("it isn't there".to_string()),
                };
                if let Some(why) = why {
                    let lv = lvm::key(&l.vg, &l.origin);
                    if !found.faults.ceiling.iter().any(|c| c.lv == lv) {
                        found.faults.ceiling.push(Ceiling {
                            lv,
                            path: l.path.clone(),
                            pool: pool.clone(),
                            why,
                        });
                    }
                    halt = true;
                }
            }
            How::Classic { .. } => {
                let s = facts.get(&lvm::key(&l.vg, &l.name));
                if s.is_none_or(lvm::LvFacts::overflowed) {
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

/// What a run made, until it is released.
#[derive(Debug, Default)]
pub struct Made {
    lvs: Vec<MadeLv>,
    views: Vec<String>,
    /// The next snapshot's number (`sweep::lv_name`).
    next: usize,
    watch: Option<Watch>,
}

impl Made {
    /// Whether anything is left to release.
    pub fn is_empty(&self) -> bool {
        self.lvs.is_empty() && self.views.is_empty() && self.watch.is_none()
    }

    /// Volume group P's snapshots made for the run STAMP, each mounted by
    /// HOLT's `ro-mount`, their views put in TAKEN; each step said.  What
    /// it made stays held here for `release`, whatever it returns.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    #[allow(clippy::too_many_lines, reason = "each LV's steps in turn")]
    pub fn take(
        &mut self,
        p: &VgPlan,
        stamp: &str,
        holt: &Path,
        taken: &mut Taken,
        say: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        if self.is_empty() {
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
            let fail = |e: String| format!("LVM {} ({}): {e}", lvm::key(&p.vg, &s.lv), s.path);
            if !plain(&s.lv) {
                return Err(fail("its name isn't one lvcreate is given".into()));
            }
            if !lvm::FS_TYPES.contains(&s.fstype.as_str()) {
                return Err(fail(format!("{} isn't snapshotted", s.fstype)));
            }
            let name = crate::sweep::lv_name(stamp, self.next);
            self.next += 1;
            if names.contains(&name) {
                return Err(fail(format!(
                    "{} there already, not made by this run",
                    lvm::key(&p.vg, &name)
                )));
            }
            // 2. The snapshot.
            let extents;
            let origin = lvm::key(&p.vg, &s.lv);
            let mut args: Vec<&str> = vec!["--snapshot"];
            if let How::Classic { extents: n } = &s.how {
                extents = n.to_string();
                args.extend(["--extents", extents.as_str()]);
            }
            args.extend([
                "--name",
                name.as_str(),
                "--addtag",
                crate::sweep::LV_TAG,
                "--setactivationskip",
                "y",
                "--ignoreactivationskip",
                "--permission",
                "r",
                origin.as_str(),
            ]);
            let ran = tool::system("lvcreate", &args, T);
            // Whatever it said (a timeout), one there now is this run's.
            if ours_there(&p.vg, &name) {
                self.lvs.push(MadeLv {
                    vg: p.vg.clone(),
                    name: name.clone(),
                    origin: s.lv.clone(),
                    path: s.path.clone(),
                    how: s.how.clone(),
                });
            }
            match ran {
                Ok(o) if o.ok() => {}
                Ok(o) => return Err(fail(o.why(&tool::shown("lvcreate", &args)))),
                Err(e) => return Err(fail(e)),
            }
            if self
                .lvs
                .last()
                .is_none_or(|l| l.name != name || l.vg != p.vg)
            {
                return Err(fail(format!(
                    "lvcreate made no {} tagged {}",
                    lvm::key(&p.vg, &name),
                    crate::sweep::LV_TAG
                )));
            }
            say(&match &s.how {
                How::Classic { extents } => format!(
                    "LVM {origin} ({}): snapshot {} of {extents} extent{}",
                    s.path,
                    lvm::key(&p.vg, &name),
                    if *extents == 1 { "" } else { "s" }
                ),
                How::Thin { pool } => format!(
                    "LVM {origin} ({}): thin snapshot {} in {pool}",
                    s.path,
                    lvm::key(&p.vg, &name)
                ),
            });
            // 3. Its view.
            let dm = dm_name(&p.vg, &name);
            let dev = format!("/dev/mapper/{dm}");
            wait_device(&dev, &dm).map_err(fail)?;
            let at = format!("{VIEW_DIR}/{}", self.views.len());
            make_dir_700(Path::new(&at)).map_err(fail)?;
            self.views.push(at.clone());
            let margs: Vec<String> = ["ro-mount", "-t", &s.fstype, &dev, &at]
                .iter()
                .map(|a| (*a).to_string())
                .collect();
            let o = tool::run(holt, &margs, MOUNT_T).map_err(fail)?;
            if !o.ok() {
                return Err(fail(o.why(&format!(
                    "{} {}",
                    holt.display(),
                    margs.join(" ")
                ))));
            }
            sys::mount(None, &at, None, sys::MS_PRIVATE, None)
                .map_err(|e| fail(format!("{at} can't be made private: {e}")))?;
            match mount_at(&at).map_err(fail)? {
                Some(m)
                    if m.fstype == s.fstype
                        && m.root == "/"
                        && m.options.split(',').any(|o| o == "ro")
                        && (m.source == dev
                            || m.source
                                .strip_prefix("/dev/mapper/")
                                .is_some_and(|n| crate::sweep::holt_pid(n).is_some())) => {}
                m => return Err(fail(format!("{at}: the view of {dev} is {m:?}"))),
            }
            taken.entries.insert(
                s.path.clone(),
                View {
                    at,
                    root: "/".into(),
                    snapshot: true,
                    unmounted: false,
                },
            );
        }
        Ok(())
    }

    /// The watch started over the snapshots made (none: nothing), checking
    /// every EVERY: a thin pool at `STOP_PCT`, a classic snapshot
    /// overflowed.
    pub fn watch(&mut self, stop_pct: u64, every: Duration) {
        if self.lvs.is_empty() || self.watch.is_some() {
            return;
        }
        let quit = Arc::new(AtomicBool::new(false));
        let found = Arc::new(Mutex::new(Found::default()));
        let lvs = self.lvs.clone();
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
                    let mut f = match fd.lock() {
                        Ok(f) => f,
                        Err(p) => p.into_inner(),
                    };
                    if check(&lvs, stop_pct, &mut f) {
                        HALT.store(true, Ordering::SeqCst);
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
                if let Ok(mut f) = found.lock() {
                    f.faults
                        .said
                        .push(format!("the watch couldn't be started: {e}"));
                }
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
        let facts = read_lvs(&vgs).map(|(_, l)| l);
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
    pub fn release(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(mut w) = self.watch.take() {
            let _ = w.end();
        }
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
        let mut removed = 0;
        for l in self.lvs.drain(..).rev() {
            // Never anything but an LV of the run's name.
            if !crate::sweep::is_our_lv(&l.name) || !plain(&l.vg) {
                continue;
            }
            let at = lvm::key(&l.vg, &l.name);
            let mut tries = 0;
            loop {
                match tool::system("lvremove", &["-y", &at], T) {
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
                        break;
                    }
                    Err(e) => {
                        out.push(format!(
                            "{}: can't be removed ({e}): the next run sweeps it",
                            l.shown()
                        ));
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
