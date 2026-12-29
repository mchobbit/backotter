//! A read-only look at an XFS that isn't mounted, whose log may be dirty
//! (Tiny Hat never unmounts THDATA cleanly at poweroff,
//! docs/design/tinyhat.md, TH6): what is read is the file system's current
//! state, and nothing is written to its device.
//!
//! Neither usual read-only mount does both.  `ro,norecovery` writes nothing
//! but leaves out every change still only in the log (stale files and
//! times); `ro` alone replays the log into the device (a write to the
//! source, and on a write-blocked device the mount fails).  So it depends on
//! the log:
//!
//! - Clean (`xfs_logprint -t`, which only reads, says `state: <CLEAN>`):
//!   nothing is in the log, so the device is mounted `ro,norecovery`.
//! - Dirty, or not known: the kernel replays the log into a throwaway
//!   device-mapper snapshot of the device, and that is mounted.  The
//!   snapshot target only reads its origin; its copy-on-write space is a
//!   sparse file under `RUN_DIR` (RAM on the rescue system), unlinked once
//!   its loop device has it.
//! - The kernel has the XFS already (`/sys/fs/xfs/NAME`: mounted, or a mount
//!   detached but still in use): mounted as if clean, since a second mount
//!   takes the kernel's own, and replays nothing.
//!
//! Without a snapshot to be had (no dmsetup or losetup, no dm-snapshot), the
//! caller refuses rather than read stale state or write the source.
//!
//! The snapshot goes away by itself with its mount: its loop device is
//! detached at once (the kernel then lets it go when device-mapper does)
//! and the snapshot is removed `--deferred` once mounted, so a plain
//! `umount DIR` leaves nothing behind.
//!
//! `bko-holt xfs-mount DEVICE DIR` (not in the usage; README.md; the dump's
//! `storage.backup_sources` hint names it for such an XFS) is a backup's
//! mount of one, the same way.  Exit status: 0 mounted, 1 refused or
//! failed, 2 bad arguments or not Linux.

use crate::sys::{RUN_DIR, Sys};

/// The options of a read-only mount that replays nothing: for a clean log
/// (or an XFS the kernel has already).  nouuid: every Tiny Hat disk's
/// TINYHAT has the same UUID, and a restore's has its source's.
pub const CLEAN_OPTIONS: &str = "ro,norecovery,nouuid,nodev,nosuid,noexec";
/// The options of the read-only mount of a snapshot, whose log the kernel
/// replays into the snapshot.
pub const REPLAY_OPTIONS: &str = "ro,nouuid,nodev,nosuid,noexec";

const USAGE: &str = "usage: bko-holt xfs-mount DEVICE DIR";

/// What an XFS's log needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Log {
    /// The kernel has the file system already (`/sys/fs/xfs/NAME`).
    Active,
    /// `xfs_logprint -t`: `state: <CLEAN>`.
    Clean,
    /// `xfs_logprint -t`: `state: <DIRTY>`.
    Dirty,
    /// Not known (why): handled as dirty.
    Unknown(String),
}

impl Log {
    /// Whether a mount with `CLEAN_OPTIONS` reads the current state.
    pub fn plain(&self) -> bool {
        matches!(self, Self::Active | Self::Clean)
    }
}

/// Whether `xfs_logprint -t`'s output says the log is clean; None when it
/// says neither clean nor dirty.
pub fn parse_logprint(out: &str) -> Option<bool> {
    let (_, rest) = out.split_once("state: <")?;
    match rest.split_once('>')?.0 {
        "CLEAN" => Some(true),
        "DIRTY" => Some(false),
        _ => None,
    }
}

/// What the log of the XFS on DEV (kernel name KNAME) needs.
pub fn state(sys: &Sys, dev: &str, kname: &str) -> Log {
    // autorewritten
    if crate::sys::safe_name(kname, b"-_") && sys.is_dir(&format!("/sys/fs/xfs/{kname}")) {
        return Log::Active;
    }
    if !sys.installed("xfs_logprint") {
        return Log::Unknown("no xfs_logprint".into());
    }
    let out = sys.run_any("xfs_logprint", &["-t", dev]);
    match out.as_deref().and_then(parse_logprint) {
        Some(true) => Log::Clean,
        Some(false) => Log::Dirty,
        None => Log::Unknown(format!("xfs_logprint -t {dev} gave no state")),
    }
}

/// Why LOG needs a replay, for a message.
pub fn why_replay(log: &Log) -> String {
    match log {
        Log::Unknown(why) => format!("whether its log is clean isn't known ({why})"),
        _ => "its log is dirty (not cleanly unmounted)".into(),
    }
}

/// A throwaway snapshot of a device (device-mapper's `snapshot` target),
/// at `dev`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub name: String,
    pub dev: String,
}

/// A throwaway snapshot of DEV, named for TAG.
///
/// # Errors
///
/// Why none could be made (a tool missing, no dm-snapshot), with what was
/// made undone.
pub fn snapshot(sys: &Sys, dev: &str, tag: &str) -> Result<Snapshot, String> {
    // autorewritten
    for tool in ["blockdev", "losetup", "dmsetup"] {
        if !sys.installed(tool) {
            return Err(format!("no {tool}"));
        }
    }
    let sectors: u64 = sys
        .run("blockdev", &["--getsz", dev])
        .and_then(|s| s.trim().parse().ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| format!("`blockdev --getsz {dev}` failed"))?;
    let name = format!("bko-holt-{}-{tag}", std::process::id());
    if !crate::sys::safe_name(&name, b"-_") {
        return Err(format!("{name}: not a name for a device-mapper device"));
    }
    let cow = format!("{RUN_DIR}/{name}.cow");
    make_cow(sys, &cow, sectors * 512).map_err(|e| format!("{cow}: {e}"))?;
    let created = map_snapshot(sys, &name, dev, sectors, &cow);
    // Made or not, the file's name goes; its pages go with the loop device.
    let _ = std::fs::remove_file(sys.p(&cow));
    created?;
    Ok(Snapshot {
        dev: format!("/dev/mapper/{name}"),
        name,
    })
}

/// The copy-on-write file at COW: new, private, sparse, LEN bytes.
fn make_cow(sys: &Sys, cow: &str, len: u64) -> std::io::Result<()> {
    // autoreviewed: original kept
    use std::os::unix::fs::OpenOptionsExt;
    // Where no command runs (dump's --sysroot) no snapshot can be made,
    // and nothing is made in the tree the dump describes.
    if !sys.runs_commands() {
        return Err(std::io::Error::other("no command runs here"));
    }
    std::fs::create_dir_all(sys.p(RUN_DIR))?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(sys.p(cow))?
        .set_len(len)
}

/// Creates the device-mapper device NAME: DEV's SECTORS, with what is
/// written to them kept in the file COW, through a loop device.
fn map_snapshot(sys: &Sys, name: &str, dev: &str, sectors: u64, cow: &str) -> Result<(), String> {
    // autorewritten
    let lo = sys
        .run("losetup", &["--find", "--show", cow])
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("/dev/"))
        .ok_or_else(|| format!("`losetup --find --show {cow}` failed"))?;
    let table = format!("0 {sectors} snapshot {dev} {lo} N 8");
    let created = sys.run("dmsetup", &["create", name, "--table", &table]);
    // Detached at once, created or not: a device-mapper device has it open,
    // and the kernel detaches it once that lets go (autoclear).
    let _ = sys.run("losetup", &["-d", &lo]);
    created.map(drop).ok_or_else(|| {
        format!("`dmsetup create {name} --table '{table}'` failed (no dm-snapshot?)")
    })
}

/// S, now mounted, goes away by itself once unmounted.
pub fn release_when_unmounted(sys: &Sys, s: &Snapshot) -> bool {
    sys.run("dmsetup", &["remove", "--deferred", &s.name]).is_some()
}

/// S, not mounted, removed now.
pub fn remove(sys: &Sys, s: &Snapshot) -> bool {
    sys.run("dmsetup", &["remove", "--retry", &s.name]).is_some()
}

/// A read-only mount to make: the device, its options and the snapshot made
/// for it (to release once mounted, or remove if the mount fails).
pub type How = (String, &'static str, Option<Snapshot>);

/// How to mount the XFS on DEV (kernel name KNAME) read-only, with what the
/// log needed; why not, when it needs a replay and no snapshot can be made.
pub fn ready(sys: &Sys, dev: &str, kname: &str, tag: &str) -> (Log, Result<How, String>) {
    let log = state(sys, dev, kname);
    let how = if log.plain() {
        Ok((dev.to_string(), CLEAN_OPTIONS, None))
    } else {
        snapshot(sys, dev, tag).map(|s| (s.dev.clone(), REPLAY_OPTIONS, Some(s)))
    };
    (log, how)
}

/// Mounts the XFS on DEV at DIR read-only as `ready` says: what was done.
///
/// # Errors
///
/// Why not: no snapshot for a log that needs a replay, or the mount failed
/// (and its snapshot is removed).
pub fn mount(sys: &Sys, dev: &str, kname: &str, dir: &str) -> Result<String, String> {
    // autorewritten
    let (log, how) = ready(sys, dev, kname, "mount");
    let (from, opts, snap) = how.map_err(|e| {
        format!(
            "{dev}: {}, and no throwaway snapshot to replay it into could be made ({e}): \
             not mounted, as a mount without the log would read stale files and one with it \
             would write {dev}",
            why_replay(&log)
        )
    })?;
    if sys.run("mount", &["-t", "xfs", "-o", opts, &from, dir]).is_none() {
        if let Some(s) = &snap {
            remove(sys, s);
        }
        return Err(format!("`mount -t xfs -o {opts} {from} {dir}` failed"));
    }
    let done = match (&log, snap) {
        (Log::Active, _) => {
            "the kernel had it mounted already; mounted read-only from that".to_string()
        }
        (_, None) => "its log is clean; mounted read-only without recovery".to_string(),
        (_, Some(s)) => {
            let undo = if release_when_unmounted(sys, &s) {
                format!("`umount {dir}` removes the snapshot too")
            } else {
                format!("`umount {dir}`, then `dmsetup remove {}`", s.name)
            };
            format!(
                "{}: replayed into a throwaway snapshot ({}), {dev} not written; {undo}",
                why_replay(&log),
                s.dev
            )
        }
    };
    Ok(format!("{dev} at {dir}: {done}"))
}

/// DIR as a mount point: absolute, not `/`, no `.` or `..`.
fn plain_dir(dir: &str) -> Option<String> {
    let d = dir.trim_end_matches('/');
    let mut parts = d.strip_prefix('/')?.split('/');
    parts
        .all(|c| !matches!(c, "" | "." | ".."))
        .then(|| d.to_string())
}

/// The command's arguments: DEVICE and DIR.
fn parse_args(args: &[String]) -> Result<(String, String), String> {
    device_and_dir(args, USAGE)
}

/// ARGS as DEVICE and DIR (a device under /dev, a mount point), or why
/// not, ending with USAGE: `xfs-mount`'s and `ro-mount`'s
/// (`crate::rolog`).
pub(crate) fn device_and_dir(args: &[String], usage: &str) -> Result<(String, String), String> {
    let [dev, dir] = args else {
        return Err(usage.to_string());
    };
    if args.iter().any(|a| a.contains('\0')) {
        return Err(format!("a NUL in an argument\n{usage}"));
    }
    if !dev.starts_with("/dev/") || dev.len() == "/dev/".len() {
        return Err(format!("{dev:?} isn't a device (/dev/...)\n{usage}"));
    }
    let dir = plain_dir(dir).ok_or_else(|| {
        format!(
            "{dir:?} isn't a directory to mount on (an absolute path other than /, without . or ..)\n{usage}"
        )
    })?;
    Ok((dev.clone(), dir))
}

/// `bko-holt xfs-mount DEVICE DIR`.
pub fn main(args: &[String]) -> u8 {
    let (dev, dir) = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("bko-holt xfs-mount: {e}");
            return 2;
        }
    };
    if !cfg!(target_os = "linux") {
        eprintln!("bko-holt xfs-mount: Linux only");
        return 2;
    }
    let sys = Sys::host();
    if !sys.privileged {
        eprintln!("bko-holt xfs-mount: run it as root");
        return 1;
    }
    let kname = match std::fs::canonicalize(&dev) {
        Ok(p) => p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        Err(e) => {
            eprintln!("bko-holt xfs-mount: {dev}: {e}");
            return 1;
        }
    };
    match mount(&sys, &dev, &kname, &dir) {
        Ok(what) => {
            eprintln!("bko-holt xfs-mount: {what}");
            0
        }
        Err(e) => {
            eprintln!("bko-holt xfs-mount: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const CLEAN: &str = "    data device: 0xfd03\n    log device: 0xfd03 daddr: 1048608 length: 8192\n\n    log tail: 26 head: 26 state: <CLEAN>\n";
    const DIRTY: &str = "    data device: 0xfd03\n    log device: 0xfd03 daddr: 1048608 length: 8192\n\n    log tail: 26 head: 58 state: <DIRTY>\n";

    #[test]
    fn logprint_states() {
        assert_eq!(parse_logprint(CLEAN), Some(true));
        assert_eq!(parse_logprint(DIRTY), Some(false));
        assert_eq!(parse_logprint("xfs_logprint: unknown log operation type\n"), None);
        assert_eq!(parse_logprint("state: <WHAT>"), None);
        assert_eq!(parse_logprint("state: <CLEAN"), None);
    }

    fn sys(t: &Tree, r: FakeRunner) -> (Sys, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
        let calls = r.calls.clone();
        (Sys::new(t.root(), Box::new(r), true), calls)
    }

    fn snap_runner(dev: &str, tag: &str) -> (FakeRunner, String) {
        let name = format!("bko-holt-{}-{tag}", std::process::id());
        let r = FakeRunner::default()
            .with(&format!("blockdev --getsz {dev}"), "16384\n")
            .with(
                &format!("losetup --find --show {RUN_DIR}/{name}.cow"),
                "/dev/loop7\n",
            )
            .with(
                &format!("dmsetup create {name} --table 0 16384 snapshot {dev} /dev/loop7 N 8"),
                "",
            )
            .with("losetup -d /dev/loop7", "");
        (r, name)
    }

    #[test]
    fn states() {
        let t = Tree::new("xfslog-states");
        let r = FakeRunner::default()
            .with("xfs_logprint -t /dev/sdb2", CLEAN)
            .with("xfs_logprint -t /dev/sdb3", DIRTY);
        let (s, _) = sys(&t, r);
        assert_eq!(state(&s, "/dev/sdb2", "sdb2"), Log::Clean);
        assert_eq!(state(&s, "/dev/sdb3", "sdb3"), Log::Dirty);
        assert!(matches!(state(&s, "/dev/sdb4", "sdb4"), Log::Unknown(_)));
        // The kernel has it: nothing is asked of the log.
        t.dir("/sys/fs/xfs/sdb3");
        assert_eq!(state(&s, "/dev/sdb3", "sdb3"), Log::Active);
        let (s, _) = sys(&t, FakeRunner::default().without("xfs_logprint"));
        assert_eq!(
            state(&s, "/dev/sdb2", "sdb2"),
            Log::Unknown("no xfs_logprint".into())
        );
    }

    /// A clean log: mounted without recovery, no snapshot.
    #[test]
    fn clean_mounts_without_recovery() {
        let t = Tree::new("xfslog-clean");
        let r = FakeRunner::default()
            .with("xfs_logprint -t /dev/sdb2", CLEAN)
            .with(&format!("mount -t xfs -o {CLEAN_OPTIONS} /dev/sdb2 /mnt/x"), "");
        let (s, calls) = sys(&t, r);
        let what = mount(&s, "/dev/sdb2", "sdb2", "/mnt/x").unwrap();
        assert!(what.contains("its log is clean"), "{what}");
        assert!(!calls.borrow().iter().any(|c| c.starts_with("dmsetup")));
    }

    /// A dirty log: replayed into a snapshot, which goes with its mount;
    /// the device itself is never mounted.
    #[test]
    fn dirty_mounts_a_snapshot() {
        let t = Tree::new("xfslog-dirty");
        let (r, name) = snap_runner("/dev/sdb3", "mount");
        let r = r
            .with("xfs_logprint -t /dev/sdb3", DIRTY)
            .with(
                &format!("mount -t xfs -o {REPLAY_OPTIONS} /dev/mapper/{name} /mnt/x"),
                "",
            )
            .with(&format!("dmsetup remove --deferred {name}"), "");
        let (s, calls) = sys(&t, r);
        let what = mount(&s, "/dev/sdb3", "sdb3", "/mnt/x").unwrap();
        assert!(what.contains("replayed into a throwaway snapshot"), "{what}");
        assert!(what.contains("removes the snapshot too"), "{what}");
        let calls = calls.borrow();
        let at = |p: &str| calls.iter().position(|c| c.starts_with(p)).unwrap();
        assert!(at("dmsetup create") < at("losetup -d") && at("losetup -d") < at("mount "));
        assert!(at("mount ") < at("dmsetup remove --deferred"));
        assert!(!calls.iter().any(|c| c.starts_with("mount") && c.contains("/dev/sdb3")));
        // The copy-on-write file is unlinked (the loop device keeps it).
        assert!(!s.exists(&format!("{RUN_DIR}/{name}.cow")));
    }

    /// Not known whether clean: handled as dirty.  A mount that fails
    /// removes the snapshot.
    #[test]
    fn unknown_is_replayed_and_a_failed_mount_undone() {
        let t = Tree::new("xfslog-unknown");
        let (r, name) = snap_runner("/dev/sdb3", "mount");
        let r = r
            .without("xfs_logprint")
            .with(&format!("dmsetup remove --retry {name}"), "");
        let (s, calls) = sys(&t, r);
        let e = mount(&s, "/dev/sdb3", "sdb3", "/mnt/x").unwrap_err();
        assert!(e.contains("failed"), "{e}");
        assert!(calls.borrow().iter().any(|c| *c == format!("dmsetup remove --retry {name}")));
    }

    /// No device-mapper: refused, nothing mounted, the file gone.
    #[test]
    fn dirty_without_dm_is_refused() {
        let t = Tree::new("xfslog-nodm");
        let (r, name) = snap_runner("/dev/sdb3", "mount");
        let r = r.with("xfs_logprint -t /dev/sdb3", DIRTY).without("dmsetup");
        let (s, calls) = sys(&t, r);
        let e = mount(&s, "/dev/sdb3", "sdb3", "/mnt/x").unwrap_err();
        assert!(e.contains("its log is dirty") && e.contains("no dmsetup"), "{e}");
        assert!(!calls.borrow().iter().any(|c| c.starts_with("mount")));
        // dm-snapshot missing: dmsetup create fails; the loop device and
        // the file are let go.
        let (r, _) = snap_runner("/dev/sdb3", "mount");
        let mut r = r.with("xfs_logprint -t /dev/sdb3", DIRTY);
        r.answers.retain(|k, _| !k.starts_with("dmsetup create"));
        let (s, calls) = sys(&t, r);
        let e = mount(&s, "/dev/sdb3", "sdb3", "/mnt/x").unwrap_err();
        assert!(e.contains("no dm-snapshot"), "{e}");
        let calls = calls.borrow();
        assert!(calls.iter().any(|c| c == "losetup -d /dev/loop7"));
        assert!(!calls.iter().any(|c| c.starts_with("mount")));
        assert!(!s.exists(&format!("{RUN_DIR}/{name}.cow")));
    }

    #[test]
    fn arguments() {
        let a = |v: &[&str]| parse_args(&v.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!(
            a(&["/dev/vdb3", "/run/x/persist/"]),
            Ok(("/dev/vdb3".into(), "/run/x/persist".into()))
        );
        for bad in [
            &[][..],
            &["/dev/vdb3"],
            &["vdb3", "/mnt"],
            &["/dev/", "/mnt"],
            &["/dev/vdb3", "/"],
            &["/dev/vdb3", "mnt"],
            &["/dev/vdb3", "/mnt/../x"],
            &["/dev/vdb3", "/mnt", "x"],
            &["/dev/vdb\u{0}3", "/mnt"],
        ] {
            assert!(a(bad).unwrap_err().ends_with(USAGE), "{bad:?}");
        }
    }
}
