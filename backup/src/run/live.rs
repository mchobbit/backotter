//! The running machine as the run sequence's `Host` (Linux, as root): the
//! lock, the namespace and the signals (Run step 0), automounts, the sweep
//! and Solus's ESP (step 1), the target drive found by its file system's
//! UUID and mounted in the namespace when the system hasn't, the busy
//! checks, logind's inhibitor (step 2), the dump in-process (step 3), the
//! other disks (step 4), the snapshots' facts, the btrfs snapshots, the
//! listings and package marks (steps 6, 10: snap/) and the live tree
//! (steps 8, 10).

use super::bundle::{self, Programs};
use super::place::Places;
use super::{Host, Paths, Start, TargetRoom, busy};
use crate::exit::{Exit, Stop};
use crate::program::Program;
use crate::store::Machine;
use crate::tree::{Plan, Setup, build, coverage, facts, others, prepare};
use crate::{lock, ns, rootmeta, snap, special, sweep, tool};
use bko_holt::json::{Obj, Value};
use bko_holt::mounts::Mount;
use bko_holt::sys::Sys;
use std::os::raw::c_int;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Set by SIGTERM, SIGINT and SIGHUP (Run step 0).
static STOP: AtomicBool = AtomicBool::new(false);

const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

const SIGKILL: i32 = 9;

/// The handler that stands for a signal's default action.
const SIG_DFL: usize = 0;

// SAFETY: signal(2) has this signature on Linux: a handler is
// pointer-sized (SIG_DFL 0, SIG_ERR all ones).  kill(2), syncfs(2) and
// getpid(2) take integers and no pointer; write(2) a buffer and its length.
unsafe extern "C" {
    fn signal(sig: c_int, handler: usize) -> usize;
    safe fn kill(pid: c_int, sig: c_int) -> c_int;
    safe fn syncfs(fd: c_int) -> c_int;
    safe fn getpid() -> c_int;
    fn write(fd: c_int, buf: *const u8, n: usize) -> isize;
}

/// The handler of the signals that stop a run: async-signal-safe calls
/// only.
extern "C" fn on_stop(sig: c_int) {
    // autorewritten
    STOP.store(true, Ordering::SeqCst);
    // A person waiting at a prompt, setup's or `stick repair`'s (a read of
    // the terminal, which SA_RESTART would only start again): ended now, as
    // the signal's default ends a program, the terminal's echo put back
    // first.  Nothing is written while a prompt waits.
    if crate::setup::ask::interrupted_at_prompt() {
        const MSG: &[u8] = b"\nbko-backup: stopped at the prompt\n";
        // SAFETY: write(2) is async-signal-safe; MSG is a static buffer.
        let _ = unsafe { write(2, MSG.as_ptr(), MSG.len()) };
        // SAFETY: signal(2) is async-signal-safe; SIG_DFL names the default
        // action, no address that would be called.
        unsafe { signal(sig, SIG_DFL) };
        // SIG is blocked while this handler runs, so it is delivered, with
        // its default action, once the handler returns.
        kill(getpid(), sig);
    } else {
        catch(sig);
    }
}

/// Has SIG handled by `on_stop`, which calls this too.
fn catch(sig: c_int) {
    let handler = on_stop as extern "C" fn(c_int) as usize;
    // SAFETY: signal(2) is async-signal-safe; on_stop lives as long as the
    // program, and makes async-signal-safe calls only.
    unsafe { signal(sig, handler) };
}

fn catch_signals() {
    for sig in [SIGTERM, SIGINT, SIGHUP] {
        catch(sig);
    }
}

/// The machine.
pub struct System {
    paths: Paths,
    /// The bundle's programs, once `open_bundle` checked them.
    programs: Option<Programs>,
    /// The rescue sticks' machinery, made at its first use (after `start`:
    /// in the namespace).  Before the lock and the namespace, so that its
    /// mount goes first.
    stick: Option<crate::stick::live::Live>,
    lock: Option<lock::Lock>,
    namespace: Option<ns::Namespace>,
    tree: Option<build::Tree>,
    /// The snapshots made (step 6), until step 10 takes them away.
    snaps: snap::btrfs_live::Made,
    zfs_snaps: snap::zfs_live::Made,
    lvm_snaps: snap::lvm_live::Made,
    /// The inhibitor (step 2), in a process group of its own, and the
    /// write end of its standard input: it ends at EOF, however this
    /// process ends (the end is close-on-exec, so no other child holds it).
    awake: Option<(std::process::Child, std::process::ChildStdin)>,
    /// Where the local target's file system is mounted (synced at the end).
    target: Option<PathBuf>,
    /// What the sweep left that the run reads live (`snap_facts`).
    swept: sweep::Swept,
}

impl Default for System {
    fn default() -> Self {
        // autoreviewed: original kept
        System {
            paths: Paths::system(),
            programs: None,
            stick: None,
            lock: None,
            namespace: None,
            tree: None,
            snaps: snap::btrfs_live::Made::default(),
            zfs_snaps: snap::zfs_live::Made::default(),
            lvm_snaps: snap::lvm_live::Made::default(),
            awake: None,
            target: None,
            swept: sweep::Swept::default(),
        }
    }
}

impl Drop for System {
    /// The tree first: it binds from the snapshots' views.  The LVM
    /// snapshots' own drop takes them away.
    fn drop(&mut self) {
        // autorewritten
        if let Some(tree) = &mut self.tree {
            tree.release();
        }
        let _ = self.snaps.release();
        let _ = self.zfs_snaps.release();
        if let Some((mut inhibitor, stdin)) = self.awake.take() {
            drop(stdin);
            // The whole group: systemd-inhibit and the shell it runs.
            if let Ok(pid) = i32::try_from(inhibitor.id()) {
                kill(-pid, SIGKILL);
            }
            let _ = inhibitor.wait();
        }
    }
}

/// This program, whatever is at its path now: its bytes.  For its path,
/// `own_path`.
pub(crate) const SELF_EXE: &str = "/proc/self/exe";

/// This program's path, read once, before the first `ns::enter`: the mount
/// it was started from stays the earlier namespace's.  When this was the
/// only process there (a unit with `PrivateTmp=yes`, say), that namespace
/// ends with `enter`, and the kernel then tells the path from that mount's
/// root (`/lib/backotter/bko-backup` where `/usr/local` is a mount).  Once
/// a process, not a `System`: setup's first run has one of its own, after
/// setup's namespace.
pub(crate) fn own_path() -> Result<PathBuf, Stop> {
    static PATH: std::sync::LazyLock<Result<PathBuf, String>> = std::sync::LazyLock::new(|| {
        std::fs::read_link(SELF_EXE).map_err(|e| format!("{SELF_EXE}: {e}"))
    });
    PATH.clone()
        .map_err(|e| Stop::new(Exit::Failed, "bundle", e))
}

impl System {
    /// The bundle's bko-holt, as `open_bundle` checked it.
    fn holt(&self) -> Result<Program, Stop> {
        match &self.programs {
            Some(p) => Ok(p.holt.clone()),
            None => Err(Stop::new(
                Exit::Failed,
                "internal",
                "the bundle wasn't checked",
            )),
        }
    }
}

/// Where the run mounts the target drive when the system hasn't.
pub const TARGET_DIR: &str = "/run/bko-backup/target";

/// The mount of the file system on device DEV (its node's `rdev`, and
/// path) at its root, among TABLE: where it is and whether it is
/// read-write.
///
/// The device number is the kernel's own; the source is only what the
/// mount was given (a FUSE mount's is whatever its user chose, `-o
/// fsname=/dev/sdb1`), so a match by the source alone is taken only for
/// btrfs, which needs it (its device number is an anonymous `0:N`).  A
/// mount that another covers is passed over: its path is the file system
/// on top.  USABLE says whether the run can use a mount: its folders above
/// closed to other users (`closed_above`; one that isn't could be moved
/// while the run uses it) and the folder there on the drive (`on_drive`).
/// None: the run mounts the drive itself instead.
pub fn mounted_at(
    table: &[Mount],
    dev: &str,
    rdev: (u32, u32),
    usable: &dyn Fn(&Mount) -> bool,
) -> Option<(String, bool)> {
    // autorewritten
    let devno = format!("{}:{}", rdev.0, rdev.1);
    let the_drive = |m: &Mount| m.devno == devno || (m.fstype == "btrfs" && m.source == dev);
    // Of the mounts in the run's own folder, only the target's, which needs
    // no look.
    let ours = |m: &Mount| m.target == TARGET_DIR;
    let other = |m: &Mount| !m.target.starts_with(ns::RUN_DIR) && usable(m);
    let m = table.iter().find(|m| {
        m.root == "/"
            && the_drive(m)
            && !bko_holt::mounts::hidden(table, m)
            && (ours(m) || other(m))
    })?;
    Some((m.target.clone(), m.options.split(',').any(|o| o == "rw")))
}

/// Whether the folder at M's mount point, opened now, is on the device
/// whose node's number is RDEV (the backup drive's), so that nothing is
/// written to another file system.  A btrfs's folders have anonymous
/// numbers of their own, a bcachefs's that of any of its disks: for these
/// the mount table alone tells.
fn on_drive(m: &Mount, rdev: u64) -> bool {
    matches!(m.fstype.as_str(), "btrfs" | "bcachefs")
        || std::fs::metadata(&m.target).is_ok_and(|f| f.dev() == rdev)
}

/// Whether every folder above the mount point AT (not AT itself, which the
/// mount covers) is root's and no other user can write it: no one else can
/// move AT.  (A drive mounted below /tmp or a user's folder is mounted
/// again by the run, in its namespace.)  False too for a mount point that
/// isn't UTF-8: AT, from the mount table, is another path (`exact`).
pub fn closed_above(at: &Path) -> bool {
    let closed = |d: &Path| {
        std::fs::symlink_metadata(d)
            .is_ok_and(|m| m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0)
    };
    crate::tree::exact(&at.to_string_lossy()) && at.ancestors().skip(1).all(closed)
}

/// The major number in DEV, a device number as stat(2) gives it.
fn major(dev: u64) -> u32 {
    u32::try_from(((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff)).unwrap_or(u32::MAX)
}

/// The minor number in DEV, as `major`.
fn minor(dev: u64) -> u32 {
    u32::try_from(((dev >> 12) & 0xffff_ff00) | (dev & 0xff)).unwrap_or(u32::MAX)
}

/// This thread's mounts now, in the run's namespace.
fn mounts_now() -> std::io::Result<Vec<Mount>> {
    let info = ns::read_lossy("/proc/thread-self/mountinfo")?;
    Ok(bko_holt::mounts::parse_mountinfo(&info))
}

/// `mounts_now` for `mount_target`, which can't go on without them.
fn mounts_or_stop() -> Result<Vec<Mount>, Stop> {
    mounts_now().map_err(|e| Stop::new(Exit::Failed, "target", format!("mountinfo: {e}")))
}

/// Mounts DEV, whose node's number is RDEV, at `TARGET_DIR`, and checks
/// that the folder there is on it.  DRY: read-only.
fn mount_at_target_dir(dev: &str, rdev: u64, dry: bool) -> Result<(), Stop> {
    // autorewritten
    let failed = |e: String| Stop::new(Exit::Failed, "target", e);
    let not_mounted = |why: String| Stop::new(Exit::Failed, "target_mount_failed", why);
    crate::state::ensure_dir(Path::new(TARGET_DIR)).map_err(failed)?;
    let opts = if dry {
        "ro,nosuid,nodev,noexec"
    } else {
        "nosuid,nodev,noexec"
    };
    let o = tool::system(
        "mount",
        &["-o", opts, "--", dev, TARGET_DIR],
        Duration::from_secs(300),
    )
    .map_err(failed)?;
    if !o.ok() {
        let shown = tool::shown("mount", &["-o", opts, dev, TARGET_DIR]);
        return Err(not_mounted(o.why(&shown)));
    }
    // The last there is the one on top.
    let own = mounts_or_stop()?
        .into_iter()
        .rfind(|m| m.target == TARGET_DIR);
    if own.is_some_and(|m| on_drive(&m, rdev)) {
        Ok(())
    } else {
        Err(not_mounted(format!(
            "{dev} was mounted at {TARGET_DIR}, but the folder there isn't on it"
        )))
    }
}

/// The lock, or why not: another run holds it (exit 4), or it can't be
/// taken (exit 1).
fn take_lock() -> Result<lock::Lock, Stop> {
    use lock::{LOCK_DIR, LOCK_FILE};
    lock::take(Path::new(LOCK_DIR), LOCK_FILE)
        .map_err(|e| Stop::new(Exit::Failed, "lock_failed", e))?
        .ok_or_else(|| {
            let held = format!("another bko-backup run holds {LOCK_DIR}/{LOCK_FILE}");
            Stop::new(Exit::Deferred, "busy", held)
        })
}

fn enter_namespace() -> Result<ns::Namespace, Stop> {
    ns::enter().map_err(|e| Stop::new(Exit::Failed, "namespace_failed", e))
}

/// Takes a killed run's leftovers away, each said.  One that couldn't be
/// removed stops the run.
fn sweep_leftovers(say: &mut dyn FnMut(&str)) -> Result<sweep::Swept, Stop> {
    // autorewritten
    let swept = sweep::sweep();
    for s in &swept.removed {
        say(&format!("swept a killed run's leftover: {s}"));
    }
    for s in &swept.left {
        say(&format!("sweep: {s}"));
    }
    if swept.failed.is_empty() {
        return Ok(swept);
    }
    let failed = swept.failed.join("; ");
    Err(Stop::new(
        Exit::Failed,
        "sweep_failed",
        format!("a killed run's leftovers couldn't be removed: {failed}"),
    ))
}

/// INHIBIT (systemd-inhibit or elogind's) holding sleep, idle and the lid
/// switch off for as long as the shell it runs lives.  The shell reads its
/// standard input, a pipe whose write end only this process holds: EOF
/// ends it (and the inhibitor) however this process ends, a kill -9
/// included, with no PID to outlive.
fn start_inhibitor(inhibit: &Path) -> std::io::Result<std::process::Child> {
    // autorewritten
    use std::process::Stdio;
    std::process::Command::new(inhibit)
        .args([
            "--what=sleep:idle:handle-lid-switch",
            "--mode=block",
            "--who=bko-backup",
            "--why=a backup is running",
            "sh",
            "-c",
            "while read -r _; do :; done",
            "bko-backup-awake",
        ])
        .env_clear()
        .env("PATH", tool::PATH)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
}

impl Host for System {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn start(&mut self, how: Start, say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        // autorewritten
        if bko_holt::sys::euid() != 0 {
            return Err(Stop::new(Exit::Refused, "not_root", "run it as root"));
        }
        // Read now, for the calls after `ns::enter`.
        own_path()?;
        if how == Start::Status {
            self.namespace = Some(enter_namespace()?);
            return Ok(());
        }
        self.lock = Some(take_lock()?);
        // Before the namespace, so that what they mount is in it too.
        if matches!(how, Start::Run { .. }) {
            prepare::walk_automounts(say);
        }
        let n = enter_namespace()?;
        say(&format!(
            "in a private mount namespace ({}; init's {}), {} a tmpfs of its own",
            n.id,
            n.init,
            n.run_dir.display()
        ));
        self.namespace = Some(n);
        catch_signals();
        Ok(())
    }

    fn sweep(&mut self, dry: bool, say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        if dry {
            say("dry run: a killed run's snapshots aren't swept");
        } else {
            self.swept = sweep_leftovers(say)?;
        }
        prepare::solus_esp(say)?;
        Ok(())
    }

    fn open_bundle(&mut self, say: &mut dyn FnMut(&str)) -> Result<Programs, Stop> {
        // autorewritten
        let exe = own_path()?;
        let (dir, own) = Places::default().for_command(&exe)?;
        let programs = bundle::open(&dir, &self.paths.work)?;
        let running = bko_holt::bytes::sha256_file(Path::new(SELF_EXE))
            .map_err(|e| Stop::new(Exit::Failed, "bundle", format!("{SELF_EXE}: {e}")))?;
        if own {
            bundle::same_round(&programs, &running)?;
        } else if programs.backup.as_ref() != Some(&running) {
            say(&format!(
                "{} is another version than the BackOtter installed in {}, whose bko-holt and rustic-bko it uses",
                exe.display(),
                dir.display()
            ));
        }
        self.paths.bundle = dir;
        self.programs = Some(programs.clone());
        Ok(programs)
    }

    fn databases(&mut self) -> Vec<crate::hook::db::Db> {
        crate::hook::db::scan()
    }

    fn stop_flag(&self) -> Option<&'static AtomicBool> {
        Some(&STOP)
    }

    fn now(&self) -> i64 {
        std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }

    fn mount_target(
        &mut self,
        uuid: &str,
        dry: bool,
        say: &mut dyn FnMut(&str),
    ) -> Result<Option<PathBuf>, Stop> {
        // autorewritten
        // A name in by-uuid, no path out of it.
        if uuid.is_empty() || uuid.contains('/') || uuid.starts_with('.') {
            return Err(Stop::new(
                Exit::Usage,
                "bad_config",
                format!("config.json's target UUID {uuid:?}"),
            ));
        }
        let Ok(node) = std::fs::canonicalize(Path::new("/dev/disk/by-uuid").join(uuid)) else {
            return Ok(None);
        };
        let Ok(meta) = std::fs::metadata(&node) else {
            return Ok(None);
        };
        let (dev, rdev) = (node.display().to_string(), meta.rdev());
        let usable = |m: &Mount| closed_above(Path::new(&m.target)) && on_drive(m, rdev);
        let number = (major(rdev), minor(rdev));
        let at = match mounted_at(&mounts_or_stop()?, &dev, number, &usable) {
            Some((at, false)) if !dry => {
                return Err(Stop::new(
                    Exit::Failed,
                    "target_read_only",
                    format!("the backup drive ({dev}) is mounted read-only at {at}"),
                ));
            }
            Some((at, _)) => {
                say(&format!("the backup drive {dev} is mounted at {at}"));
                PathBuf::from(at)
            }
            None => {
                mount_at_target_dir(&dev, rdev, dry)?;
                say(&format!(
                    "the backup drive {dev} mounted at {TARGET_DIR} (in this run's namespace only)"
                ));
                PathBuf::from(TARGET_DIR)
            }
        };
        self.target = Some(at.clone());
        Ok(Some(at))
    }

    fn drive_facts(&mut self, uuid: &str) -> crate::system::DriveFacts {
        // autorewritten
        let mut f = crate::drive::facts(Path::new("/"), uuid);
        // No udev record of its type: the mount's own.
        if f.fstype.is_none() {
            let at = self.target.as_ref().and_then(|p| p.to_str());
            if let (Ok(mounts), Some(at)) = (mounts_now(), at) {
                f.fstype = mounts
                    .iter()
                    .rfind(|m| m.target == at && m.root == "/")
                    .map(|m| crate::drive::lsblk_type(&m.fstype))
                    .filter(|t| !t.is_empty());
            }
        }
        f
    }

    fn pin(&mut self, m: &Machine) -> Result<PathBuf, String> {
        m.pin(&self.paths.pin)
    }

    fn busy(&mut self) -> Vec<String> {
        busy::busy()
    }

    fn hold_awake(&mut self, say: &mut dyn FnMut(&str)) {
        // autorewritten
        let Some(inhibit) =
            tool::which("systemd-inhibit").or_else(|| tool::which("elogind-inhibit"))
        else {
            say(
                "no systemd-inhibit or elogind-inhibit: nothing holds sleep off (an idle desktop's power manager could suspend the machine)",
            );
            return;
        };
        let shown = inhibit.display();
        let listed = tool::run(
            &inhibit.as_path().into(),
            &["--list".into()],
            Duration::from_secs(30),
        );
        if !listed.is_ok_and(|o| o.ok()) {
            say(&format!(
                "{shown} can't reach logind: nothing holds sleep off"
            ));
            return;
        }
        match start_inhibitor(&inhibit) {
            Ok(mut child) => {
                say(&format!(
                    "holding sleep, idle and the lid switch off while this runs ({shown}, pid {})",
                    child.id()
                ));
                if let Some(stdin) = child.stdin.take() {
                    self.awake = Some((child, stdin));
                } else {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
            Err(e) => say(&format!(
                "{shown} didn't start ({e}): nothing holds sleep off"
            )),
        }
    }

    fn dump(&mut self, req: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
        let text = bko_holt::dump_layout(req);
        // One held back while LVs were active, which ended the dump.
        if bko_holt::sys::stop_signal().is_some() {
            STOP.store(true, Ordering::SeqCst);
        }
        text
    }

    fn special(&self) -> special::Live {
        special::live()
    }

    fn blank(&mut self, dev: &str) -> bool {
        crate::tree::blank::zeros(Path::new(dev))
    }

    fn others(&mut self, layout: &Value, setup: &Setup<'_>) -> Result<Vec<String>, Stop> {
        let f = facts::gather().map_err(|e| Stop::new(Exit::Failed, "facts", e))?;
        let (said, refused) = others::check(&coverage::recorded_disks(layout), setup, &f);
        other_disk(&refused)?;
        Ok(said)
    }

    fn root_meta(&self) -> Result<Value, String> {
        rootmeta::root_meta(Path::new("/"))
    }

    fn build_tree(&mut self, plan: &Plan, say: &mut dyn FnMut(&str)) -> Result<PathBuf, Stop> {
        let tree = build::Tree::build(plan, &build::Options::new(self.holt()?), say)?;
        let dir = tree.dir.clone();
        self.tree = Some(tree);
        Ok(dir)
    }

    fn release_tree(&mut self) -> Vec<String> {
        match self.tree.take() {
            Some(mut tree) => tree.release(),
            None => Vec::new(),
        }
    }

    fn snap_facts(&mut self, layout: &Value, tree: &Plan) -> snap::Facts {
        // autorewritten
        let mut zfs = snap::zfs_live::facts(&snap::zfs::wanted(&tree.entries));
        zfs.held.clone_from(&self.swept.zfs_live);
        let btrfs = snap::btrfs::filesystems(layout)
            .into_iter()
            .map(|f| {
                let facts = snap::btrfs::Facts {
                    usage: btrfs_usage(&f.uuid),
                    carriers: carriers(&f.uuid),
                    held: self.swept.btrfs_live.get(&f.uuid).cloned(),
                };
                (f.uuid, facts)
            })
            .collect();
        snap::Facts {
            btrfs,
            swap_files: swap_files(),
            zfs,
            lvm: snap::lvm_live::facts(&snap::lvm_vgs(layout, &tree.entries)),
        }
    }

    fn take_snapshots(
        &mut self,
        sp: &snap::SnapPlan,
        stamp: &str,
        say: &mut dyn FnMut(&str),
    ) -> Result<snap::Taken, Stop> {
        // autoreviewed: original kept
        // The watch from the first LVM snapshot made on.
        self.lvm_snaps
            .watch(sp.thin_stop_pct, snap::lvm_live::WATCH_EVERY);
        // Every snapshot first (the views after the busy check: Run step
        // 6), so the root's snapshot and that check are close together.
        for (k, g) in sp.groups.iter().enumerate() {
            match g {
                snap::Group::Btrfs(p) => self.snaps.snap(k, p, stamp, say),
                snap::Group::Zfs(p) => self.zfs_snaps.snap(p, stamp, say),
                snap::Group::Lvm(p) => self.lvm_snaps.snap(p, stamp, say),
            }
            .map_err(|e| snapshot_failed(&e))?;
        }
        Ok(snap::Taken::default())
    }

    fn take_views(
        &mut self,
        sp: &snap::SnapPlan,
        say: &mut dyn FnMut(&str),
    ) -> Result<snap::Taken, Stop> {
        // autorewritten
        let _ = say;
        let holt = self.holt()?;
        let mut taken = snap::Taken::default();
        for g in &sp.groups {
            match g {
                snap::Group::Btrfs(p) => self.snaps.views(p, &mut taken),
                snap::Group::Zfs(p) => self.zfs_snaps.views(p, &mut taken),
                snap::Group::Lvm(p) => self.lvm_snaps.views(p, &holt, &mut taken),
            }
            .map_err(|e| snapshot_failed(&e))?;
        }
        Ok(taken)
    }

    fn snapshots_left(&self) -> Vec<String> {
        self.lvm_snaps.left()
    }

    fn still_ro(&mut self, from: &str) -> bool {
        let Ok(info) = ns::read_lossy("/proc/thread-self/mountinfo") else {
            return false;
        };
        // The last there is the one on top.
        bko_holt::mounts::parse_mountinfo(&info)
            .iter()
            .rfind(|m| m.target == from)
            .is_some_and(|m| m.super_options.split(',').next() == Some("ro"))
    }

    fn release_snapshots(&mut self) -> Vec<String> {
        let mut said = self.lvm_snaps.release();
        said.extend(self.zfs_snaps.release());
        said.extend(self.snaps.release());
        said
    }

    fn watch_flag(&self) -> Option<&'static AtomicBool> {
        Some(&snap::lvm_live::HALT)
    }

    fn snapshot_faults(&mut self) -> snap::lvm::Faults {
        self.lvm_snaps.faults()
    }

    fn listing(&mut self, from: &str) -> Result<snap::listing::Listing, String> {
        snap::listing::list(Path::new(from), snap::listing::LISTING_MAX)
    }

    fn package_marks(&mut self, paths: &[String]) -> std::collections::BTreeMap<String, String> {
        snap::listing::package_marks(Path::new("/"), paths)
    }

    fn stick_media(&mut self) -> Option<&mut dyn crate::stick::Media> {
        Some(self.stick.get_or_insert_default())
    }

    fn target_room(&self) -> Option<TargetRoom> {
        let at = self.target.as_ref()?.to_string_lossy();
        let (size, free, _) = Sys::host().statvfs(&at)?;
        Some(TargetRoom { size, free })
    }

    /// As bko-holt's dump reads them.
    fn host_facts(&self) -> Value {
        let sys = Sys::host();
        let uuid = sys.read_trim("/sys/class/dmi/id/product_uuid");
        let hostname = sys.read_trim("/proc/sys/kernel/hostname");
        let dmi = Obj::new().set("product_uuid", uuid);
        let host = Obj::new().set("hostname", hostname).set("dmi", dmi);
        Obj::new().set("host", host).build()
    }

    fn sync_target(&self) -> Option<String> {
        // autorewritten
        use std::os::fd::AsRawFd;
        let at = self.target.as_ref()?;
        let synced = std::fs::File::open(at).and_then(|top| match syncfs(top.as_raw_fd()) {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        });
        let e = synced.err()?;
        Some(format!(
            "the backup drive at {} couldn't be synced: {e}",
            at.display()
        ))
    }
}

/// Ok when step 4's check of the other disks REFUSED nothing.
fn other_disk(refused: &[String]) -> Result<(), Stop> {
    if refused.is_empty() {
        Ok(())
    } else {
        Err(Stop::new(Exit::Refused, "other_disk", refused.join("\n")))
    }
}

/// A snapshot or a view that couldn't be made: exit 1, nothing saved.
fn snapshot_failed(e: &str) -> Stop {
    Stop::new(
        Exit::Failed,
        "snapshot_failed",
        format!("{e}: nothing saved"),
    )
}

/// A sysfs number.
fn sys_u64(p: &Path) -> Option<u64> {
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

/// A mounted btrfs's room from `/sys/fs/btrfs/UUID` (raw bytes): its
/// devices' sizes, less what its chunks hold, and its data chunks' free
/// space.  None: something couldn't be read.
fn btrfs_usage(uuid: &str) -> Option<snap::btrfs::Usage> {
    // autorewritten
    let base = Path::new("/sys/fs/btrfs").join(uuid);
    let mut size = 0u64;
    for device in std::fs::read_dir(base.join("devices")).ok()? {
        let sectors = sys_u64(&device.ok()?.path().join("size"))?;
        // In sectors of 512 bytes, whatever the device's own are.
        size = size.checked_add(sectors.checked_mul(512)?)?;
    }
    let chunks = |kind: &str, what: &str| sys_u64(&base.join("allocation").join(kind).join(what));
    let mut allocated = 0u64;
    for kind in ["data", "metadata", "system"] {
        allocated = allocated.checked_add(chunks(kind, "disk_total")?)?;
    }
    let data_free = chunks("data", "disk_total")?.saturating_sub(chunks("data", "disk_used")?);
    (size > 0).then_some(snap::btrfs::Usage {
        size,
        unallocated: size.saturating_sub(allocated),
        data_free,
    })
}

/// The block devices (kernel names) that carry UUID, probed (`blkid -c
/// /dev/null`: the devices themselves, not a cache).  None: blkid
/// couldn't tell.
fn carriers(uuid: &str) -> Option<Vec<String>> {
    // autorewritten
    use crate::rustic::exec::End;
    let tag = format!("UUID={uuid}");
    let o = tool::system(
        "blkid",
        &["-c", "/dev/null", "-o", "device", "-t", &tag],
        Duration::from_secs(60),
    )
    .ok()?;
    // 2: none found.
    if !matches!(o.end, End::Exit(0 | 2)) {
        return None;
    }
    o.stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|node| {
            let device = std::fs::canonicalize(node).ok()?;
            Some(device.file_name()?.to_string_lossy().into_owned())
        })
        .collect()
}

/// The active swap files (`/proc/swaps`'s `file` lines).
fn swap_files() -> Vec<String> {
    // autorewritten
    ns::read_lossy("/proc/swaps")
        .unwrap_or_default()
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut fields = l.split_whitespace();
            let (name, kind) = (fields.next()?, fields.next()?);
            (kind == "file").then(|| name.replace("\\040", " "))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_target_s_mount() {
        let info = "\
22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw
40 22 8:17 /sub /mnt/sub rw shared:2 - ext4 /dev/sdb1 rw
41 22 8:17 / /media/usb ro,relatime shared:3 - ext4 /dev/sdb1 ro
42 22 0:45 / /media/b rw shared:4 - btrfs /dev/sdc1 rw
";
        let t = bko_holt::mounts::parse_mountinfo(info);
        let yes = |_: &bko_holt::mounts::Mount| true;
        assert_eq!(
            mounted_at(&t, "/dev/sdb1", (8, 17), &yes),
            Some(("/media/usb".into(), false))
        );
        assert_eq!(
            mounted_at(&t, "/dev/sdc1", (8, 33), &yes),
            Some(("/media/b".into(), true))
        );
        assert_eq!(mounted_at(&t, "/dev/sdd1", (8, 49), &yes), None);
        // A mount point under a folder others can write: not taken.
        assert_eq!(mounted_at(&t, "/dev/sdb1", (8, 17), &|_| false), None);
    }

    /// Where another mount covers the drive's, its path is the file system
    /// on top: that mount is passed over, for one nothing covers or for
    /// the run's own.
    #[test]
    fn a_covered_mount_is_passed_over() {
        let at = |lines: &[&str]| {
            let root = "22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw";
            let info = [&[root], lines].concat().join("\n");
            let t = bko_holt::mounts::parse_mountinfo(&info);
            mounted_at(&t, "/dev/sdb1", (8, 17), &|_| true)
        };
        let found = |at: &str, rw: bool| Some((at.to_string(), rw));
        let usb = "40 22 8:17 / /mnt/usb rw shared:2 - ext4 /dev/sdb1 rw";
        assert_eq!(at(&[usb]), found("/mnt/usb", true));
        // Another file system at the same place, or on a folder above it.
        let over = "41 40 8:5 / /mnt/usb rw shared:3 - ext4 /dev/sda5 rw";
        assert_eq!(at(&[usb, over]), None);
        let above = "42 22 8:5 / /mnt rw shared:3 - ext4 /dev/sda5 rw";
        assert_eq!(at(&[usb, above]), None);
        // Beside it or below it: nothing covered.
        let beside = "43 22 8:5 / /mnt/usb2 rw shared:3 - ext4 /dev/sda5 rw";
        let below = "44 40 8:5 / /mnt/usb/x rw shared:3 - ext4 /dev/sda5 rw";
        assert_eq!(at(&[usb, beside, below]), found("/mnt/usb", true));
        // Mounted twice, one of them free: on top again, or elsewhere, read
        // only there as it is.
        let again = "45 42 8:17 / /mnt/usb rw shared:2 - ext4 /dev/sdb1 rw";
        assert_eq!(at(&[usb, above, again]), found("/mnt/usb", true));
        let free = "46 22 8:17 / /media/usb rw shared:2 - ext4 /dev/sdb1 rw";
        assert_eq!(at(&[usb, over, free]), found("/media/usb", true));
        let ro = "47 22 8:17 / /media/ro ro shared:2 - ext4 /dev/sdb1 rw";
        assert_eq!(at(&[usb, over, ro]), found("/media/ro", false));
        // A read-only mount that is covered stops nothing.
        let ro_over = "48 47 8:5 / /media/ro rw shared:3 - ext4 /dev/sda5 rw";
        assert_eq!(at(&[ro, ro_over]), None);
        assert_eq!(at(&[ro, ro_over, free]), found("/media/usb", true));
        // A folder of the drive's bound over it (the same device), or alone.
        let bound = "49 40 8:17 /old /mnt/usb rw shared:2 - ext4 /dev/sdb1 rw";
        assert_eq!(at(&[usb, bound]), None);
        let folder = "50 22 8:17 /old /srv rw shared:2 - ext4 /dev/sdb1 rw";
        assert_eq!(at(&[folder]), None);
        assert_eq!(at(&[folder, usb]), found("/mnt/usb", true));
        // btrfs, known by its source.
        let btrfs = "51 22 0:45 / /mnt/usb rw shared:4 - btrfs /dev/sdb1 rw";
        assert_eq!(at(&[btrfs]), found("/mnt/usb", true));
        assert_eq!(at(&[btrfs, above]), None);
    }

    /// A FUSE mount that names the drive as its source isn't the drive
    /// (nor is a tmpfs); fuseblk (ntfs-3g) is, by its device number.
    #[test]
    fn a_fuse_mount_named_for_the_drive() {
        let info = "\
22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw
50 22 0:61 / /home/u/fake rw,nosuid,nodev shared:5 - fuse.sshfs /dev/sdb1 rw,user_id=1000
51 22 0:62 / /home/u/fake2 rw,nosuid,nodev shared:6 - fuse /dev/sdb1 rw,user_id=1000
53 22 0:63 / /srv/fake3 rw shared:8 - tmpfs /dev/sdb1 rw
";
        let t = bko_holt::mounts::parse_mountinfo(info);
        let yes = |_: &bko_holt::mounts::Mount| true;
        assert_eq!(mounted_at(&t, "/dev/sdb1", (8, 17), &yes), None);
        let info = "\
22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw
52 22 8:17 / /media/ntfs rw shared:7 - fuseblk /dev/sdb1 rw,user_id=0
";
        let t = bko_holt::mounts::parse_mountinfo(info);
        assert_eq!(
            mounted_at(&t, "/dev/sdb1", (8, 17), &yes),
            Some(("/media/ntfs".into(), true))
        );
    }

    /// The folder opened has the drive's device number, but on a file
    /// system with numbers of its own.
    #[test]
    fn the_folder_is_on_the_drive() {
        let t = bko_holt::testutil::TempDir::new("bkob-on-drive");
        let dev = std::fs::metadata(t.path()).unwrap().dev();
        let mount = |fstype: &str, target: &Path| bko_holt::mounts::Mount {
            target: target.display().to_string(),
            fstype: fstype.into(),
            ..Default::default()
        };
        assert!(on_drive(&mount("ext4", t.path()), dev));
        assert!(!on_drive(&mount("ext4", t.path()), dev + 1));
        assert!(!on_drive(&mount("ext4", &t.path().join("gone")), dev));
        for own in ["btrfs", "bcachefs"] {
            assert!(on_drive(&mount(own, t.path()), dev + 1), "{own}");
        }
    }

    #[test]
    fn folders_above_a_mount_point() {
        // / and /proc are root's, closed to others.
        assert!(closed_above(Path::new("/proc/self")));
        // A mount point that isn't UTF-8: where it is isn't known.
        assert!(!closed_above(Path::new("/proc/caf\u{fffd}")));
        let t = bko_holt::testutil::TempDir::new("bkob-closed");
        let d = t.path().join("open");
        std::fs::create_dir(&d).unwrap();
        std::fs::set_permissions(
            &d,
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o777),
        )
        .unwrap();
        assert!(!closed_above(&d.join("mnt")));
    }
}
