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

/// The mount on top at `TARGET_DIR`, if there is one.
fn own_mount() -> Result<Option<Mount>, Stop> {
    // The last there is the one on top.
    Ok(mounts_or_stop()?
        .into_iter()
        .rfind(|m| m.target == TARGET_DIR))
}

/// How often a mount for writing is tried again while the drive is in use,
/// and the time between two tries.  `status`, the one command that mounts the
/// drive without the lock, takes some seconds.
const BUSY_TRIES: u32 = 30;
const BUSY_PAUSE: Duration = Duration::from_secs(1);

/// Whether mount(8), which ended as O, was refused with EBUSY.  Its exit
/// status doesn't tell, so its words do: util-linux's, or `BusyBox`'s, which
/// are glibc's or musl's.
fn refused_as_busy(o: &tool::Out) -> bool {
    let said = |words: &str| o.stderr.contains(words);
    !o.ok() && (said("already mounted") || said("esource busy"))
}

/// The mount just made at `TARGET_DIR` made read-only (the mount alone, not
/// its file system), and checked.  One that can't be is taken away.
fn make_read_only() -> Result<(), String> {
    use ns::sys::{MS_BIND, MS_NODEV, MS_NOEXEC, MS_NOSUID, MS_RDONLY, MS_REMOUNT};
    let flags = MS_REMOUNT | MS_BIND | MS_RDONLY | MS_NOSUID | MS_NODEV | MS_NOEXEC;
    let done = ns::sys::mount(None, TARGET_DIR, None, flags, None)
        .map_err(|e| e.to_string())
        .and_then(|()| match own_mount() {
            Ok(Some(m)) if m.options.split(',').any(|o| o == "ro") => Ok(()),
            Ok(_) => Err("the mount table doesn't show it read-only".into()),
            Err(e) => Err(e.text),
        });
    if done.is_err() {
        let _ = ns::sys::umount2(TARGET_DIR, ns::sys::MNT_DETACH);
    }
    done
}

/// Mounts DEV, whose node's number is RDEV, at `TARGET_DIR`, and checks
/// that the folder there is on it.  DRY: read-only.
///
/// A file system mounted elsewhere, as in another bko-backup's namespace, is
/// only mounted again the same way: Linux refuses one read-only and one
/// read-write mount of it (EBUSY; not of a btrfs).  So:
///
/// - DRY, and a run has it read-write: mounted read-write too, and that mount
///   made read-only before anything is opened on it.  Nobody else can reach
///   it meanwhile: it is in this namespace, which has this one thread.
/// - Not DRY, and a `status` has it read-only: tried again every PAUSE,
///   `BUSY_TRIES` times, then put off.
fn mount_at_target_dir(
    dev: &str,
    rdev: u64,
    dry: bool,
    pause: Duration,
    say: &mut dyn FnMut(&str),
) -> Result<(), Stop> {
    const READ_ONLY: &str = "ro,nosuid,nodev,noexec";
    const WRITABLE: &str = "nosuid,nodev,noexec";
    let failed = |e: String| Stop::new(Exit::Failed, "target", e);
    let not_mounted = |why: String| Stop::new(Exit::Failed, "target_mount_failed", why);
    crate::state::ensure_dir(Path::new(TARGET_DIR)).map_err(failed)?;
    // None: mounted.  Some: busy, and what mount(8) said.
    let mount = |opts: &str| -> Result<Option<String>, Stop> {
        let o = tool::system(
            "mount",
            &["-o", opts, "--", dev, TARGET_DIR],
            Duration::from_secs(300),
        )
        .map_err(failed)?;
        if o.ok() {
            return Ok(None);
        }
        let why = o.why(&tool::shown("mount", &["-o", opts, dev, TARGET_DIR]));
        if refused_as_busy(&o) {
            Ok(Some(why))
        } else {
            Err(not_mounted(why))
        }
    };
    if dry {
        // Read-only once more right before the other way: the run may have
        // ended, and then the other way would be what makes the file system
        // read-write.
        if mount(READ_ONLY)?.is_some() && mount(READ_ONLY)?.is_some() {
            if let Some(why) = mount(WRITABLE)? {
                return Err(not_mounted(why));
            }
            make_read_only().map_err(|e| {
                not_mounted(format!(
                    "{dev}, mounted at {TARGET_DIR}, couldn't be made read-only: {e}"
                ))
            })?;
        }
    } else {
        let mut tries = 0;
        while let Some(why) = mount(WRITABLE)? {
            if STOP.load(Ordering::SeqCst) {
                let text = "stopped by a signal";
                return Err(Stop::new(Exit::Failed, "interrupted", text));
            }
            if tries == BUSY_TRIES {
                // DECISION(drive-in-use-puts-off): a run whose drive stays in use is put off
                // (exit 4), as for a busy system. Alternative: it fails (exit 1). Default, not
                // asked.
                return Err(Stop::new(
                    Exit::Deferred,
                    "target_busy",
                    format!(
                        "the backup drive ({dev}) is in use, so it can't be mounted for writing ({why}): try again later"
                    ),
                ));
            }
            if tries == 0 {
                say(&format!(
                    "the backup drive {dev} is in use (by `bko-backup status`?): waiting for it, {} s at most",
                    (pause * BUSY_TRIES).as_secs()
                ));
            }
            tries += 1;
            std::thread::sleep(pause);
        }
    }
    if own_mount()?.is_some_and(|m| on_drive(&m, rdev)) {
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
                mount_at_target_dir(&dev, rdev, dry, BUSY_PAUSE, say)?;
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
    use bko_holt::json::parse;
    use bko_holt::mounts::{Mount, parse_mountinfo};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::Command;

    /// Makes a small system of its own root on /tmp, with the host's libraries,
    /// few of its tools, and /proc, /sys, /etc and /run for the test to fill,
    /// and runs the test program there: its standard input, which needs no
    /// path.  The host's own /proc is /host/proc.
    const BOX: &str = r#"
        set -e
        umask 022
        mount -t tmpfs -o mode=755 box /tmp
        cd /tmp
        mkdir -p dev/disk/by-uuid etc host/usr host/proc proc/self proc/thread-self \
            proc/1/ns run/bko-backup small sys tmp usr/bin usr/sbin
        mount -t tmpfs -o size=1m small small
        for d in /usr/lib /usr/lib[!e]* /lib*; do
            if [ -L "$d" ]; then cp -P "$d" ".$d"
            elif [ -d "$d" ]; then mkdir ".$d"; mount --rbind "$d" ".$d"; fi
        done
        mount --rbind /usr host/usr
        mount --rbind /proc host/proc
        for t in sh cat cp env readlink rm sleep; do
            ln -s "/host$(readlink -f "$(command -v $t)")" usr/bin/$t
        done
        ln -s usr/bin bin
        : >dev/null; mount --bind /dev/null dev/null
        PATH=$PATH:/usr/sbin:/sbin chroot . /host/proc/self/fd/0 "$@"
        exit $?
    "#;

    /// Runs TEST, the body of the test NAME, in a `BOX`.
    fn boxed(name: &str, test: fn()) {
        // autorewritten
        if std::env::var_os("BKO_TEST_BOX").is_some() {
            return test();
        }
        let unshared = |what: &[&str]| {
            let mut c = Command::new("timeout");
            c.args(["-k5", "120", "unshare", "-Urmpf", "--kill-child"]);
            c.args(what);
            c
        };
        let probe = unshared(&["mount", "-t", "tmpfs", "t", "/tmp"]).output();
        if !probe.as_ref().is_ok_and(|o| o.status.success()) {
            eprintln!("no namespaces: {name} not tested: {probe:?}");
            return;
        }
        let ran = unshared(&["sh", "-c", BOX, "sh"])
            .args(only(name))
            .env("BKO_TEST_BOX", "1")
            .stdin(std::fs::File::open("/proc/self/exe").unwrap())
            .output()
            .unwrap();
        let [out, err] = [ran.stdout, ran.stderr].map(|b| String::from_utf8_lossy(&b).into_owned());
        let passed = ran.status.success() && out.contains("1 passed");
        assert!(passed, "{}\n{out}\n{err}", ran.status);
    }

    /// The arguments that run the test NAME alone, in the program's one thread.
    fn only(name: &str) -> [String; 4] {
        let module = module_path!().split_once("::").unwrap().1;
        let test = format!("{module}::{name}");
        [&test, "--exact", "--nocapture", "--test-threads=1"].map(String::from)
    }

    /// TEXT as the file AT, its folders made.
    fn put(at: &str, text: &str) {
        std::fs::create_dir_all(Path::new(at).parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }

    fn mode(at: &str, mode: u32) {
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// The box's tool NAME: a shell script.
    fn tool(name: &str, script: &str) {
        let at = format!("/usr/sbin/{name}");
        put(&at, &format!("#!/bin/sh\n{script}\n"));
        mode(&at, 0o755);
    }

    /// What the box's tools wrote to /run/log since the last call.
    fn log() -> String {
        let log = std::fs::read_to_string("/run/log").unwrap_or_default();
        put("/run/log", "");
        log
    }

    /// A mount table: `/`, then ROWS.
    fn table(rows: &[&str]) -> String {
        let root = "22 1 8:2 / / rw,relatime - ext4 /dev/sda2 rw";
        [&[root], rows].concat().join("\n")
    }

    /// The box's mount table.
    fn mounts(rows: &[&str]) {
        put("/proc/thread-self/mountinfo", &table(rows));
    }

    const NO_PLAN: Plan = Plan {
        entries: vec![],
        said: vec![],
    };

    /// A line for each that F says, and one for how it ends.
    fn told<T: std::fmt::Debug>(f: impl FnOnce(&mut dyn FnMut(&str)) -> Result<T, Stop>) -> String {
        let mut lines = Vec::new();
        let end = f(&mut |l| lines.push(l.to_string()));
        let failed = |e: Stop| format!("{:?} {}: {}", e.exit, e.code, e.text);
        lines.push(end.map_or_else(failed, |v| format!("{v:?}")));
        lines.join("\n")
    }

    /// Whether F comes true, given the time a busy machine needs.
    fn soon(f: impl Fn() -> bool) -> bool {
        (0..3000).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            f()
        })
    }

    /// Each signal sets the flag, again and again; at a prompt it ends the
    /// program, as the signal would, with a line.
    #[test]
    fn signals() {
        // autorewritten
        if std::env::var_os("BKO_TEST_SIGNALS").is_some() {
            let mut s = System::default();
            let flag = s.stop_flag().unwrap();
            // (A dump refused at once.)
            let mut dump = bko_holt::DumpRequest::default();
            (dump.keyboard_desktop, dump.disks) = (true, vec!["x".into()]);
            assert!(s.dump(&dump).is_err() && !flag.load(Ordering::SeqCst));
            catch_signals();
            for sig in [2, 1, 15, 2, 1, 15] {
                assert_eq!(kill(getpid(), sig), 0);
                assert!(soon(|| flag.swap(false, Ordering::SeqCst)), "{sig}");
            }
            // At a prompt, in a process of one thread, as the program has then.
            let mut child = Command::new("true");
            let ask = || {
                let _at = crate::setup::ask::at_prompt();
                kill(getpid(), 2);
                Ok(())
            };
            // SAFETY: ASK takes no lock and allocates nothing.
            unsafe { child.pre_exec(ask) };
            eprint!("{}", child.status().unwrap());
            // One that bko-holt held back during a dump.
            assert!(bko_holt::sys::catch_stop_signals());
            assert_eq!(kill(getpid(), 15), 0);
            assert!(soon(|| bko_holt::sys::stop_signal().is_some()));
            assert!(s.dump(&dump).is_err() && flag.load(Ordering::SeqCst));
            return;
        }
        // Two seconds of processor time: a handler that never ends is ended.
        let ran = Command::new("sh")
            .args(["-c", "ulimit -t 2; exec \"$@\"", "sh"])
            .arg(std::env::current_exe().unwrap())
            .args(only("signals"))
            .env("BKO_TEST_SIGNALS", "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&ran.stderr[..ran.stderr.len().min(200)]);
        assert_eq!(
            said,
            "\nbko-backup: stopped at the prompt\nsignal: 2 (SIGINT)"
        );
        assert!(ran.status.success());
    }

    #[test]
    fn small_answers() {
        // autorewritten
        let dev = 0x1234_59ab_cde6_78f0;
        assert_eq!((major(dev), minor(dev)), (0x1234_5678, 0x9abc_def0));
        let mut s = System::default();
        let clock = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        assert!((clock..clock + 60).contains(&u64::try_from(s.now()).unwrap()));
        let halt = &raw const snap::lvm_live::HALT;
        assert!(std::ptr::eq(s.watch_flag().unwrap(), halt));
        assert!(s.stick_media().is_some() && s.release_tree().is_empty());
        let unchecked = "Failed internal: the bundle wasn't checked";
        let views = told(|say| s.take_views(&snap::SnapPlan::default(), say));
        assert_eq!(views, unchecked);
        let tree = told(|say| s.build_tree(&NO_PLAN, say));
        assert_eq!(tree, unchecked);
        let two = told(|_| other_disk(&["b".into(), "c".into()]));
        assert_eq!(two, "Refused other_disk: b\nc");
        if bko_holt::sys::euid() != 0 {
            let refused = "Refused not_root: run it as root";
            assert_eq!(told(|say| s.start(Start::Check, say)), refused);
        }
    }

    /// The drive is /dev/sdb1, 8:17; a mount below /open can't be used.
    #[test]
    fn the_drive_among_the_mounts() {
        // autorewritten
        let usb = "40 22 8:17 / /mnt/usb rw,nosuid shared:2 - ext4 /dev/sdb1 rw";
        let free = "46 22 8:17 / /media/usb nosuid,rw - ext4 /dev/sdb1 rw";
        let ro = "47 22 8:17 / /media/ro ro,norw - ext4 /dev/sdb1 rw";
        let open = "48 22 8:17 / /open/usb rw - ext4 /dev/sdb1 rw";
        let folder = "49 22 8:17 /old /srv rw - ext4 /dev/sdb1 rw";
        let ours = "50 22 8:17 / /run/bko-backup/target ro - ext4 /dev/sdb1 rw";
        let sweeps = "51 22 8:17 / /run/bko-backup/sweep/0 rw - ext4 /dev/sdb1 rw";
        let btrfs = "52 22 0:45 / /mnt/usb rw - btrfs /dev/sdb1 rw";
        // Another disk's over it, or over the folder above it.
        let over = "60 40 8:5 / /mnt/usb rw - ext4 /dev/sda5 rw";
        let above = "61 22 8:5 / /mnt rw - ext4 /dev/sda5 rw";
        let over_ours = "66 50 8:5 / /run/bko-backup/target rw - ext4 /dev/sda5 rw";
        // Another disk's, and what only calls itself /dev/sdb1.
        let other = "70 22 8:33 / /mnt/c rw - btrfs /dev/sdc1 rw";
        let fuse = "71 22 0:61 / /home/u/a rw - fuse.sshfs /dev/sdb1 rw";
        let ntfs = "74 22 8:17 / /media/ntfs rw - fuseblk /dev/sdb1 rw";
        let cases: &[(&[&str], &str)] = &[
            (&[usb], "/mnt/usb true"),
            (&[free, usb], "/media/usb true"),
            (&[ro, usb], "/media/ro false"),
            (&[open, usb], "/mnt/usb true"),
            (&[folder, usb], "/mnt/usb true"),
            (&[ours, usb], "/run/bko-backup/target false"),
            (&[sweeps], "none"),
            (&[btrfs], "/mnt/usb true"),
            (&[btrfs, above], "none"),
            (&[usb, above], "none"),
            (&[ours, over_ours], "none"),
            (&[usb, over, free], "/media/usb true"),
            (&[other, fuse], "none"),
            (&[fuse, ntfs], "/media/ntfs true"),
        ];
        let find = |rows: &[&str], usable: &dyn Fn(&Mount) -> bool| {
            let found = mounted_at(&parse_mountinfo(&table(rows)), "/dev/sdb1", (8, 17), usable);
            found.map_or("none".into(), |(at, rw)| format!("{at} {rw}"))
        };
        for (rows, want) in cases {
            let got = find(rows, &|m| !m.target.starts_with("/open/"));
            assert_eq!(got, *want, "{rows:#?}");
        }
        // Only one that could be it is looked at, and the run's own never.
        let asked = std::cell::RefCell::new(Vec::new());
        find(&[sweeps, folder, fuse, other, open, ro, ours, free], &|m| {
            asked.borrow_mut().push(m.target.clone());
            false
        });
        assert_eq!(asked.into_inner(), ["/open/usb", "/media/ro"]);
    }

    /// The folder opened has the drive's device number, but on a file
    /// system with numbers of its own.
    #[test]
    fn the_folder_is_on_the_drive() {
        let dev = std::fs::metadata("/proc").unwrap().dev();
        let on = |fstype: &str, target: &str, dev| {
            let row = format!("40 22 8:17 / {target} rw - {fstype} /dev/sdb1 rw");
            on_drive(&parse_mountinfo(&row)[0], dev)
        };
        assert!(on("ext4", "/proc", dev) && !on("ext4", "/proc", dev + 1));
        assert!(!on("ext4", "/proc/gone", dev));
        assert!(on("btrfs", "/proc", dev + 1) && on("bcachefs", "/proc", dev + 1));
    }

    #[test]
    fn folders_above_a_mount_point() {
        // autorewritten
        boxed("folders_above_a_mount_point", || {
            let closed = |at: &str| closed_above(Path::new(at));
            put("/a/b/at/x", "");
            put("/a/b/file", "");
            symlink("/a/b", "/link").unwrap();
            // The mount point itself may be open to all, or not there.
            mode("/a/b/at", 0o777);
            assert!(closed("/") && closed("/a/b/at") && closed("/a/b/gone"));
            // Not UTF-8; no folder; a link; another user's (the host's root is
            // one here, unless root runs the test).
            assert!(!closed("/a/b/caf\u{fffd}") && !closed("/a/gone/at") && !closed("/a/b/file/x"));
            assert!(!closed("/link/at"));
            let host = std::fs::metadata("/usr/lib").unwrap().uid();
            assert_eq!(closed("/usr/lib/x"), host == 0);
            for (folder, open) in [("/a/b", 0o775), ("/a", 0o757), ("/", 0o1777)] {
                mode(folder, open);
                assert!(!closed("/a/b/at"), "{folder} {open:o}");
                mode(folder, 0o755);
            }
        });
    }

    /// With a file as the drive's node N (its device number is 0:0), and a
    /// mount(8) that puts /run/after in place of the mount table.
    #[test]
    fn the_target_mounted() {
        // autorewritten
        boxed("the_target_mounted", || {
            let mount = |uuid: &str, dry: bool| {
                let mut s = System::default();
                let mut at = None;
                let told = told(|say| s.mount_target(uuid, dry, say).inspect(|p| at.clone_from(p)));
                assert_eq!(s.target, at, "kept for the end of the run");
                log() + &told.replace("/run/bko-backup/target", "TARGET")
            };
            for bad in ["", ".", "../x", "a/b", ".hidden"] {
                let want = format!("Usage bad_config: config.json's target UUID {bad:?}");
                assert_eq!(mount(bad, false), want);
            }
            put("/N", "");
            put("/media/usb", "");
            symlink("/N", "/dev/disk/by-uuid/U").unwrap();
            symlink("/gone", "/dev/disk/by-uuid/dangling").unwrap();
            let unplugged = ["none", "dangling"].map(|uuid| mount(uuid, false));
            assert_eq!(unplugged, ["None", "None"]);
            let gone = "Failed target: mountinfo: No such file or directory (os error 2)";
            assert_eq!(mount("U", false), gone);

            // Mounted by the system.
            let script = "echo \"$*\" >>/run/log\ncp /run/after /proc/thread-self/mountinfo";
            tool("mount", script);
            let usb = "40 22 0:45 / /media/usb rw - btrfs /N rw";
            let is_at = "the backup drive /N is mounted at /media/usb\nSome(\"/media/usb\")";
            mounts(&[usb]);
            assert_eq!(mount("U", false), is_at);
            mounts(&[&usb.replace("rw -", "ro -")]);
            assert_eq!(mount("U", true), is_at);
            let ro = "is mounted read-only at /media/usb";
            let ro = format!("Failed target_read_only: the backup drive (/N) {ro}");
            assert_eq!(mount("U", false), ro);

            // By the run: it isn't, or not where it can be used (below an open
            // folder, or the folder there isn't on the drive).
            let ours = "50 22 0:45 / /run/bko-backup/target rw - btrfs /N rw";
            let under = "49 22 0:0 / /run/bko-backup/target rw - ext4 /N rw";
            let by_run = "-o nosuid,nodev,noexec -- /N TARGET\nthe backup drive /N mounted at TARGET (in this run's namespace only)\nSome(\"TARGET\")";
            let run = |dry| mount("U", dry).replace("/N /run/bko-backup/target", "/N TARGET");
            put("/open/usb", "");
            mode("/open", 0o777);
            put("/run/after", &table(&[under, ours]));
            let open = usb.replace("media", "open");
            let not_on_it = usb.replace("0:45", "0:0").replace("btrfs", "ext4");
            for rows in [vec![], vec![open.as_str()], vec![not_on_it.as_str()]] {
                mounts(&rows);
                assert_eq!(run(false), by_run, "{rows:?}");
            }
            mounts(&[]);
            assert_eq!(run(true), by_run.replace("-o ", "-o ro,"));
            let made = std::fs::metadata(TARGET_DIR).unwrap();
            assert_eq!(made.mode() & 0o7777, 0o700);

            // mount(8) says it did, but the drive isn't what is on top there.
            for after in [vec![], vec![usb], vec![ours, under]] {
                mounts(&[]);
                put("/run/after", &table(&after));
                let why = "Failed target_mount_failed: /N was mounted at TARGET, but the folder there isn't on it";
                assert_eq!(run(false).split_once('\n').unwrap().1, why, "{after:?}");
            }
            mounts(&[]);
            tool("mount", "echo bad superblock >&2\nexit 32");
            let why = "Failed target_mount_failed: `mount -o nosuid,nodev,noexec /N TARGET` exited 32: bad superblock";
            assert_eq!(run(false), why);
            std::fs::remove_file("/usr/sbin/mount").unwrap();
            assert!(run(false).starts_with("Failed target: mount isn't installed"));
            std::fs::remove_dir_all("/run/bko-backup").unwrap();
            assert!(run(false).starts_with("Failed target: can't make TARGET"));

            // By its node's number (/dev/null's), whatever the source is called.
            symlink("/dev/null", "/dev/disk/by-uuid/R").unwrap();
            mounts(&["40 22 1:3 / /media/usb rw - btrfs x rw"]);
            assert_eq!(mount("R", false), is_at.replace("/N", "/dev/null"));
        });
    }

    /// The drive in use, mounted the other way elsewhere (`tests/target_root.rs`
    /// has the kernel's own answers), as in `the_target_mounted`.
    #[test]
    fn the_target_in_use() {
        boxed("the_target_in_use", || {
            put("/N", "");
            symlink("/N", "/dev/disk/by-uuid/U").unwrap();
            let ours = "50 22 0:45 / /run/bko-backup/target rw - btrfs /N rw";
            let run = |dry| {
                let mut s = System::default();
                let told = told(|say| s.mount_target("U", dry, say));
                log() + &told.replace(TARGET_DIR, "TARGET")
            };
            // The first TRIES get EBUSY, in these WORDS.
            let busy = |tries: u32, words: &str| {
                put("/run/busy", &"x\n".repeat(tries as usize));
                mounts(&[]);
                tool(
                    "mount",
                    &format!(
                        "echo \"$2\" >>/run/log\nif read -r x; then cat >/run/left; cat /run/left >/run/busy; echo '{words}' >&2; exit 32; fi </run/busy\ncp /run/after /proc/thread-self/mountinfo"
                    ),
                );
            };
            let words = "mount: TARGET: /N already mounted or mount point busy.";
            let (read_only, writable) = ("ro,nosuid,nodev,noexec\n", "nosuid,nodev,noexec\n");
            let mounted = "the backup drive /N mounted at TARGET (in this run's namespace only)\nSome(\"TARGET\")";
            let waits = "the backup drive /N is in use (by `bko-backup status`?): waiting for it, 30 s at most\n";
            put("/run/after", &table(&[ours]));
            busy(1, words);
            let again = format!("{writable}{writable}{waits}{mounted}");
            assert_eq!(run(false), again);
            // The run ended after the first try: read-only, as ever.
            busy(1, words);
            assert_eq!(run(true), format!("{read_only}{read_only}{mounted}"));
            // What the kernel does to the mount is a file system of the
            // test's own: only this mount is read-only after it.
            let top = || {
                let flags = ns::sys::MS_NOSUID;
                let data = Some("mode=0700");
                ns::sys::mount(Some("t"), TARGET_DIR, Some("tmpfs"), flags, data).unwrap();
            };
            let in_it = format!("{TARGET_DIR}/file");
            let tried = format!("{read_only}{read_only}{writable}");
            for words in [
                words,
                "mount: mounting /N on TARGET failed: Device or resource busy",
                "mount: mounting /N on TARGET failed: Resource busy",
            ] {
                top();
                put(
                    "/run/after",
                    &table(&[&ours.replace("rw -", "ro,nosuid -")]),
                );
                busy(2, words);
                assert_eq!(run(true), format!("{tried}{mounted}"), "{words}");
                let e = std::fs::write(&in_it, "").unwrap_err();
                assert_eq!(e.kind(), std::io::ErrorKind::ReadOnlyFilesystem);
                ns::sys::umount2(TARGET_DIR, 0).unwrap();
            }
            // Not shown read-only: it doesn't stay.
            top();
            put("/run/after", &table(&[ours]));
            busy(2, words);
            let why =
                "Failed target_mount_failed: /N, mounted at TARGET, couldn't be made read-only: ";
            let table_says = "the mount table doesn't show it read-only";
            assert_eq!(run(true), format!("{tried}{why}{table_says}"));
            assert!(ns::sys::umount2(TARGET_DIR, 0).is_err());
            // (No mount there at all.)
            busy(2, words);
            assert!(run(true).starts_with(&format!("{tried}{why}Invalid argument")));
            // Busy for another reason, and for anything but EBUSY no more tries.
            busy(3, words);
            let refused = format!(
                "Failed target_mount_failed: `mount -o nosuid,nodev,noexec /N TARGET` exited 32: {words}"
            );
            assert_eq!(run(true), format!("{tried}{refused}"));
            busy(1, "bad superblock");
            let bad = refused.replace(words, "bad superblock");
            assert_eq!(
                run(true),
                format!("{read_only}{}", bad.replace("-o ", "-o ro,"))
            );
            // For good: put off.  A signal ends the wait.
            busy(100, words);
            let quick = || {
                let target = |say: &mut dyn FnMut(&str)| {
                    mount_at_target_dir("/N", 0, false, Duration::ZERO, say)
                };
                let told = told(target).replace(TARGET_DIR, "TARGET");
                (log().lines().count(), told)
            };
            let why = refused.split_once(": ").unwrap().1;
            let off = format!(
                "Deferred target_busy: the backup drive (/N) is in use, so it can't be mounted for writing ({why}): try again later"
            );
            let waits = waits.replace("30 s", "0 s");
            assert_eq!(quick(), (31, format!("{waits}{off}")));
            STOP.store(true, Ordering::SeqCst);
            assert_eq!(
                quick(),
                (1, "Failed interrupted: stopped by a signal".into())
            );
            STOP.store(false, Ordering::SeqCst);
        });
    }

    #[test]
    fn the_target_told_of() {
        // autorewritten
        boxed("the_target_told_of", || {
            let mut s = System::default();
            assert!(s.sync_target().is_none() && s.target_room().is_none());
            put("/dev/node", "");
            symlink("/dev/node", "/dev/disk/by-uuid/U").unwrap();
            // The type of the last mounted there, but of a folder's.
            let row = |fstype: &str| {
                let own = format!("41 22 0:45 / /media/usb rw - {fstype} x rw");
                let first = "40 22 0:44 / /media/usb rw - xfs x rw";
                let folder = "42 22 0:46 /old /media/usb rw - xfs x rw";
                mounts(&[first, &own, folder, "43 22 0:47 / /b rw - xfs x rw"]);
            };
            row("ntfs3");
            assert_eq!(s.drive_facts("U").fstype, None, "no target yet");
            s.target = Some("/media/usb".into());
            assert_eq!(s.drive_facts("U").fstype.as_deref(), Some("ntfs"));
            row("");
            assert_eq!(s.drive_facts("U").fstype, None);
            // udev's record of it is asked first.
            put("/sys/class/block/node/dev", "8:17\n");
            put("/run/udev/data/b8:17", "E:ID_FS_TYPE=exfat\n");
            row("ntfs3");
            assert_eq!(s.drive_facts("U").fstype.as_deref(), Some("exfat"));

            put("/small/file", &"x".repeat(64 << 10));
            s.target = Some("/small".into());
            let room = s.target_room().unwrap();
            assert_eq!((room.size, room.free), (1 << 20, (1 << 20) - (64 << 10)));
            assert_eq!(s.sync_target(), None);
            s.target = Some("/gone".into());
            let why = "the backup drive at /gone couldn't be synced: No such file or directory (os error 2)";
            assert_eq!(s.sync_target().as_deref(), Some(why));
        });
    }

    #[test]
    fn starts() {
        // autorewritten
        boxed("starts", || {
            let start = |s: &mut System, how| told(|say| s.start(how, say));
            // Which of the signals 1, 2 and 15 this program catches.
            let caught = || {
                let status = std::fs::read_to_string("/host/proc/self/status").unwrap();
                let mask = status.lines().find_map(|l| l.strip_prefix("SigCgt:"));
                u64::from_str_radix(mask.unwrap().trim(), 16).unwrap() & 0x4003
            };
            symlink("/opt/first", "/proc/self/exe").unwrap();
            put("/proc/self/status", "Threads:\t1\n");
            let run_dir = "41 22 0:2 / /run/bko-backup rw - tmpfs x rw";
            mounts(&["40 22 0:1 / /run rw - tmpfs x rw", run_dir]);
            symlink("/host/proc/thread-self/ns", "/proc/thread-self/ns").unwrap();
            symlink("mnt:[1]", "/proc/1/ns/mnt").unwrap();
            // One that can't be read is said, by who walks into automounts.
            std::fs::create_dir("/etc/fstab").unwrap();

            // `status` holds nothing up and catches nothing.
            let mut s = System::default();
            assert_eq!(start(&mut s, Start::Status), "()");
            assert!(s.namespace.is_some() && s.lock.is_none());
            assert!(caught() == 0 && !Path::new("/run/backotter").exists());

            let mut run = System::default();
            let lines = start(&mut run, Start::Run { dry_run: false });
            let id = &run.namespace.as_ref().unwrap().id;
            let entered = format!(
                "in a private mount namespace ({id}; init's mnt:[1]), /run/bko-backup a tmpfs of its own\n()"
            );
            let (walked, rest) = lines.split_once('\n').unwrap();
            assert!(walked.contains("/etc/fstab") && rest == entered, "{lines}");
            assert_eq!(caught(), 0x4003);

            // One at a time; then no namespace, in a process of two threads.
            let mut s = System::default();
            let held = "Deferred busy: another bko-backup run holds /run/backotter/bko-backup.lock";
            assert_eq!(start(&mut s, Start::Check), held);
            drop(run);
            put("/proc/self/status", "Threads:\t2\n");
            for (how, locked) in [(Start::Status, false), (Start::Check, true)] {
                assert!(start(&mut s, how).starts_with("Failed namespace_failed: 2 threads"));
                assert_eq!((s.lock.is_some(), s.namespace.is_some()), (locked, false));
            }
            mode("/run/backotter", 0o777);
            let refused = start(&mut System::default(), Start::Setup);
            assert!(refused.starts_with("Failed lock_failed: "), "{refused}");
            // The path it was started from, whatever /proc says later.
            std::fs::remove_file("/proc/self/exe").unwrap();
            assert_eq!(own_path(), Ok("/opt/first".into()));
        });
    }

    const BUNDLE: &str = "/usr/libexec/backotter";

    /// The package's bundle, its sums naming a bko-backup that holds BACKUP.
    fn bundle(backup: &str) {
        // autorewritten
        let mut sums = String::new();
        for (name, text) in [
            ("bko-holt", "h"),
            ("rustic-bko", "r"),
            ("bko-backup", backup),
        ] {
            put(&format!("{BUNDLE}/{name}"), text);
            let sum = bko_holt::bytes::sha256_hex(text.as_bytes());
            sums.extend([&sum, "  ", name, "\n"]);
        }
        put(&format!("{BUNDLE}/SHA256SUMS"), &sums);
    }

    /// What the program EXE tells of `bundle(BACKUP)`, which it keeps if it
    /// takes it.
    fn opened(exe: &str, backup: &str) -> String {
        // autorewritten
        bundle(backup);
        let _ = std::fs::remove_file("/proc/self/exe");
        symlink(exe, "/proc/self/exe").unwrap();
        let mut s = System::default();
        let told = told(|say| s.open_bundle(say).map(|p| p.dir));
        let taken = told.ends_with("\"/usr/libexec/backotter\"");
        let holt = Path::new(BUNDLE).join("bko-holt");
        assert_eq!(s.holt().is_ok_and(|p| p.name() == holt), taken);
        assert_eq!(s.paths().bundle == Path::new(BUNDLE), taken);
        told
    }

    #[test]
    fn its_own_bundle() {
        boxed("its_own_bundle", || {
            let own = "/usr/libexec/backotter/bko-backup";
            assert_eq!(opened(own, "me"), "\"/usr/libexec/backotter\"");
            // Replaced since it started: /proc/self/exe holds other bytes than
            // the sums name.  The path is still the bundle's, being read once.
            put("/before", "me");
            assert!(opened("/before", "newer").starts_with("Deferred upgraded: "));
        });
    }

    #[test]
    fn another_s_bundle() {
        boxed("another_s_bundle", || {
            put("/opt/bko-backup", "me");
            let taken = "\"/usr/libexec/backotter\"";
            assert_eq!(opened("/opt/bko-backup", "me"), taken);
            let other = "/opt/bko-backup is another version than the BackOtter installed in /usr/libexec/backotter, whose bko-holt and rustic-bko it uses";
            let both = format!("{other}\n{taken}");
            assert_eq!(opened("/opt/bko-backup", "newer"), both);
        });
    }

    #[test]
    fn sleep_held_off() {
        // autorewritten
        boxed("sleep_held_off", || {
            let hold = || {
                let mut s = System::default();
                let lines = told(|say| {
                    s.hold_awake(say);
                    Ok(())
                });
                (lines, s)
            };
            let none = "no systemd-inhibit or elogind-inhibit: nothing holds sleep off (an idle desktop's power manager could suspend the machine)\n()";
            assert_eq!(hold().0, none);
            // It goes once it said that logind is there.
            tool("elogind-inhibit", "rm /usr/sbin/elogind-inhibit");
            let gone = "/usr/sbin/elogind-inhibit didn't start (No such file or directory (os error 2)): nothing holds sleep off\n()";
            assert_eq!(hold().0, gone);
            tool("elogind-inhibit", "exit 1");
            let lost = "/usr/sbin/elogind-inhibit can't reach logind: nothing holds sleep off\n()";
            assert_eq!(hold().0, lost);

            // systemd's comes before elogind's.  This one logs how it was
            // started, then runs the command as the real one does.
            tool(
                "systemd-inhibit",
                r#"[ "$*" = --list ] && exit 0
                if [ -e /run/stubborn ]; then trap '' TERM; sleep 1000 & fi
                exec 3>&1
                read -r pid _ _ _ group _ </host/proc/self/stat
                {
                    [ "$pid" = "$group" ] && echo leader
                    readlink /host/proc/self/fd/3 /host/proc/self/fd/2
                    printf '[%s]\n' "$@"
                    env -u PWD -u OLDPWD -u SHLVL -u _
                    echo .
                } >>/run/log
                [ ! -e /run/stubborn ] || sleep 10
                shift 4
                "$@"
                echo ended >>/run/log"#,
            );
            let (line, mut s) = hold();
            let (mut child, stdin) = s.awake.take().unwrap();
            let held = "holding sleep, idle and the lid switch off while this runs (/usr/sbin/systemd-inhibit, pid";
            assert_eq!(line, format!("{held} {})\n()", child.id()));
            let logged = || std::fs::read_to_string("/run/log").unwrap_or_default();
            assert!(soon(|| logged().ends_with("\n.\n")));
            let want = "leader\n/dev/null\n/dev/null\n[--what=sleep:idle:handle-lid-switch]\n[--mode=block]\n[--who=bko-backup]\n[--why=a backup is running]\n[sh]\n[-c]\n[while read -r _; do :; done]\n[bko-backup-awake]\nPATH=/usr/sbin:/usr/bin:/sbin:/bin\n.\n";
            assert_eq!(log(), want);
            // It ends when its holder does, however that ends, and not before.
            std::thread::sleep(Duration::from_millis(100));
            assert!(child.try_wait().unwrap().is_none());
            drop(stdin);
            assert!(child.wait().unwrap().success() && log() == "ended\n");

            // One that goes on is killed with its holder at once (it would end
            // by itself in 10 s), its whole group.
            put("/run/stubborn", "");
            let (_, s) = hold();
            assert!(soon(|| logged().ends_with("\n.\n")));
            let group = -i32::try_from(s.awake.as_ref().unwrap().0.id()).unwrap();
            drop(s);
            assert!(!logged().contains("ended"));
            assert!(soon(|| kill(group, 0) != 0));
        });
    }

    #[test]
    fn a_killed_run_s_leftovers() {
        // autorewritten
        boxed("a_killed_run_s_leftovers", || {
            let sweep = |s: &mut System, dry| told(|say| s.sweep(dry, say));
            let zfs = r#"case "$*" in
                list*) echo tank@bko-backup-20260101-000000; echo pool@bko-backup-20260101-000000;;
                *pool*) echo dataset is busy >&2; exit 1;;
            esac"#;
            tool("zfs", zfs);
            let mut s = System::default();
            let dry = "dry run: a killed run's snapshots aren't swept\n";
            assert_eq!(sweep(&mut s, true), format!("{dry}()"));
            let lines = sweep(&mut s, false);
            let swept = "swept a killed run's leftover: ZFS snapshot tank@bko-backup-20260101-000000\nsweep: ZFS snapshot pool@bko-backup-20260101-000000 is busy ";
            assert!(lines.starts_with(swept), "{lines}");
            assert!(s.swept.zfs_live.contains_key("pool"));

            // Solus's ESP can't be mounted, with a sweep before it or none.
            tool("clr-boot-manager", "exit 1");
            assert!(sweep(&mut s, true).starts_with(&format!("{dry}Failed solus_esp: ")));
            assert!(sweep(&mut s, false).contains("\nFailed solus_esp: "));
            let lv = "echo 'vg|bko-backup-20260101-000000|bko-backup|home'";
            tool("lvremove", "exit 5");
            tool("lvs", lv);
            let mut s = System::default();
            let why = "Failed sweep_failed: a killed run's leftovers couldn't be removed: `lvremove -y vg/bko-backup-20260101-000000` exited 5";
            assert!(sweep(&mut s, false).ends_with(why));
            tool("lvs", &format!("{lv}; {lv}"));
            let again = why.rsplit(": ").next().unwrap();
            assert!(sweep(&mut s, false).ends_with(&format!("{why}; {again}")));
            assert_eq!(s.swept, sweep::Swept::default());
        });
    }

    #[test]
    fn what_the_machine_tells() {
        // autorewritten
        boxed("what_the_machine_tells", || {
            let mut s = System::default();
            let no_exe = "Failed bundle: /proc/self/exe: No such file or directory (os error 2)";
            assert_eq!(told(|say| s.start(Start::Check, say)), no_exe);
            let none = Setup {
                left_out: &[],
                target_uuid: None,
            };
            let others = |s: &mut System| told(|_| s.others(&Value::Null, &none));
            assert!(others(&mut s).starts_with("Failed facts: "));
            assert!(!s.still_ro("/a"), "no mount table");
            mounts(&[
                "30 22 0:5 / /a rw - ext4 x rw",
                "31 30 0:6 / /a rw - ext4 x ro,discard",
                "32 22 0:7 / /b ro - ext4 x rw,ro",
            ]);
            assert!(s.still_ro("/a") && !s.still_ro("/b") && !s.still_ro("/c"));
            assert_eq!(others(&mut s), "[]");
            // An internal disk that setup didn't record.
            put("/sys/class/block/sdb/device/type", "0\n");
            put("/dev/sdb", "");
            mounts(&["33 22 8:16 / /mnt rw - ext4 /dev/sdb rw"]);
            let refused = others(&mut s);
            assert!(refused.starts_with("Refused other_disk: "), "{refused}");

            assert_eq!(swap_files(), Vec::<String>::new());
            let swaps = "Name file\n/sda3 partition 8\n/my\\040swap file 8\n\n/odd\n/x other\n/s2\tfile\t8\n";
            put("/proc/swaps", swaps);
            assert_eq!(swap_files(), ["/my swap", "/s2"]);
            put("/sys/class/dmi/id/product_uuid", "03-02\n");
            put("/proc/sys/kernel/hostname", "otter\n");
            let host = r#"{"host": {"hostname": "otter", "dmi": {"product_uuid": "03-02"}}}"#;
            assert_eq!(s.host_facts(), parse(host).unwrap());

            put("/data/zeros", "\0\0");
            put("/data/text", "\0x");
            assert!(s.blank("/data/zeros") && !s.blank("/data/text"));
            let marks = s.package_marks(&["/etc".into(), "/data".into()]);
            let marked: Vec<_> = marks.keys().collect();
            assert_eq!(marked, ["/data", "/data/text", "/data/zeros", "/etc"]);
            (0..999).for_each(|n| put(&format!("/data/{n}"), ""));
            // (With `.`, the folder's own.)
            assert_eq!(s.listing("/data").unwrap().entries.len(), 1002);
            mode("/", 0o711);
            assert_eq!(s.root_meta(), rootmeta::root_meta(Path::new("/")));
            assert!(s.databases().is_empty() && s.busy().is_empty());
            put("/proc/77/comm", "mariadbd\n");
            put("/proc/77/cgroup", "0::/system.slice/mariadb.service\n");
            symlink("/var/lib/mysql", "/proc/77/cwd").unwrap();
            put("/var/lib/pacman/db.lck", "");
            assert_eq!((s.databases().len(), s.busy().len()), (1, 1));
        });
    }

    #[test]
    fn a_btrfs_s_room_and_devices() {
        // autorewritten
        boxed("a_btrfs_s_room_and_devices", || {
            let set = |f: &str, n: &str| put(&format!("/sys/fs/btrfs/U/{f}"), n);
            let room = || btrfs_usage("U").map(|u| (u.size, u.unallocated, u.data_free));
            let files = [
                ("devices/sda/size", "1000\n"),
                ("devices/sdb/size", "3000\n"),
                ("allocation/data/disk_total", "900000\n"),
                ("allocation/data/disk_used", "200000\n"),
                ("allocation/metadata/disk_total", "40000\n"),
                ("allocation/system/disk_total", "8000\n"),
            ];
            for (f, n) in files {
                assert_eq!(room(), None, "no {f}");
                set(f, n);
            }
            assert_eq!(room(), Some((2_048_000, 1_100_000, 700_000)));
            for (f, n) in files {
                set(f, "?");
                assert_eq!(room(), None, "{f}");
                set(f, n);
            }
            // More than there is, by numbers read one after another.
            set("allocation/data/disk_used", "900001");
            set("allocation/system/disk_total", "9000000");
            assert_eq!(room(), Some((2_048_000, 0, 0)));
            // Too many bytes for one device, for both, and none.
            for (sda, sdb) in [(u64::MAX / 512 + 2, 0), (u64::MAX / 512, 2), (0, 0)] {
                set("devices/sda/size", &sda.to_string());
                set("devices/sdb/size", &sdb.to_string());
                assert_eq!(room(), None, "{sda} {sdb}");
            }

            assert_eq!(carriers("U"), None, "no blkid");
            put("/dev/dm-3", "");
            put("/dev/sdb1", "");
            symlink("/dev/dm-3", "/dev/luks").unwrap();
            let two = "echo /dev/luks; echo; echo ' /dev/sdb1 '";
            for (script, want) in [
                (two, Some(&["dm-3", "sdb1"][..])),
                ("exit 2", Some(&[])),
                ("echo /dev/sdb1; exit 4", None),
                ("echo /dev/sdb1; kill -9 $$", None),
                ("echo /dev/sdb1; echo /dev/gone", None),
            ] {
                tool("blkid", &format!("echo \"$*\" >>/run/log\n{script}"));
                let want = want.map(|w| w.iter().map(ToString::to_string).collect());
                assert_eq!(carriers("U"), want, "{script}");
                assert_eq!(log(), "-c /dev/null -o device -t UUID=U\n");
            }

            // All of it for a run, with why the sweep has some read live.
            tool("blkid", "exit 2");
            put("/proc/swaps", "\n/swap file\n");
            set("devices/sda/size", "1");
            std::fs::rename("/sys/fs/btrfs/U", "/sys/fs/btrfs/u").unwrap();
            let mut s = System::default();
            s.swept.btrfs_live.insert("u".into(), "open".into());
            s.swept.zfs_live.insert("pool".into(), "busy".into());
            let layout = parse(r#"{"storage": {"btrfs": [{"uuid": "U"}]}}"#).unwrap();
            let f = s.snap_facts(&layout, &NO_PLAN);
            let u = &f.btrfs["u"];
            assert!(u.usage.is_some() && u.usage == btrfs_usage("u"));
            assert_eq!(
                (&u.carriers, u.held.as_deref()),
                (&Some(vec![]), Some("open"))
            );
            assert!(f.swap_files == ["/swap"] && f.zfs.held["pool"] == "busy");
        });
    }

    /// Each group in turn, by the run's stamp, until one fails; and taken
    /// away, by a run that ends there too.
    #[test]
    fn snapshots_made_and_taken_away() {
        // autorewritten
        boxed("snapshots_made_and_taken_away", || {
            use snap::{Group, SnapPlan, btrfs, lvm, zfs};
            mounts(&[]);
            let zfs = r#"[ "$1" = list ] || echo "$*" >>/run/log
            case "$1" in
                list) [ ! -e /run/zfs ] || cat /run/zfs;;
                snapshot) echo "$2" >/run/zfs;;
                destroy) rm /run/zfs;;
            esac"#;
            tool("zfs", zfs);
            tool("lvs", "[ $3 = lv_tags ] && echo bko-backup || echo home");
            tool("lvcreate", "echo lvcreate >>/run/log");
            tool("lvremove", "echo \"lvremove $*\" >>/run/log; exit 5");
            let datasets = vec![zfs::Ds {
                path: "/".into(),
                dataset: "tank/root".into(),
                unmounted: false,
            }];
            let snaps = vec![lvm::Snap {
                path: "/home".into(),
                lv: "home".into(),
                fstype: "ext4".into(),
                how: lvm::How::Classic { extents: 9 },
            }];
            let (pool, vg) = ("tank".into(), "vg".into());
            let tank = Group::Zfs(zfs::PoolPlan { pool, datasets });
            let lvm = Group::Lvm(lvm::VgPlan { vg, snaps });
            // Its device isn't there.
            let gone = Group::Btrfs(btrfs::FsPlan {
                uuid: "U".into(),
                device: "/dev/gone".into(),
                snapshots: vec![],
                binds: vec![],
                entries: vec![],
                top_sources: vec![],
                said: vec![],
            });
            let mut s = System::default();
            let mut both = SnapPlan::default();
            both.groups.extend([tank.clone(), lvm.clone()]);
            let lines = told(|say| s.take_snapshots(&both, "20260101-000000", say));
            assert!(lines.starts_with("ZFS pool tank: one snapshot"), "{lines}");
            assert!(lines.contains("\nLVM vg/home (/home): "), "{lines}");
            let made = "snapshot tank/root@bko-backup-20260101-000000\n";
            assert_eq!(log(), format!("{made}lvcreate\n"));
            // (This lvs tells nothing of an overflow.)
            assert_eq!(s.snapshot_faults().overflowed.len(), 1);

            bundle("");
            s.programs = Some(bundle::open(Path::new(BUNDLE), &s.paths.work).unwrap());
            let no_mount = "Failed snapshot_failed: ZFS pool tank: mount isn't installed (in /usr/sbin:/usr/bin:/sbin:/bin): nothing saved";
            assert_eq!(told(|say| s.take_views(&both, say)), no_mount);

            let lines = s.release_snapshots();
            assert_eq!(lines[1..], ["ZFS pool tank: 1 snapshot removed"]);
            let left = "vg/bko-backup-20260101-000000.0";
            let destroyed = made.replace("snapshot", "destroy");
            assert_eq!(log(), format!("lvremove -y {left}\n{destroyed}"));
            assert_eq!(s.snapshots_left(), [left]);

            let mut s = System::default();
            let mut three = SnapPlan::default();
            three.groups.extend([tank, gone, lvm]);
            let lines = told(|say| s.take_snapshots(&three, "20260101-000000", say));
            let end = lines.lines().last().unwrap();
            let why = "Failed snapshot_failed: btrfs U: ";
            assert!(end.starts_with(why) && end.ends_with(": nothing saved"));
            // Its place by its number among the groups.
            assert!(Path::new("/run/bko-backup/btrfs/1").exists());
            drop(s);
            assert_eq!(log(), format!("{made}{destroyed}"));
        });
    }
}
