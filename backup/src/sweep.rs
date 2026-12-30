//! What a killed run (SIGKILL, a power cut) left behind: its snapshots,
//! found by their names and removed before a run makes anything else, each
//! said and logged (docs/design/bko-backup.md, Run step 1).
//!
//! The names are this module's (BB8 makes them with `snap_name` and
//! `lv_name`).  `<stamp>` is a run's (`store::log_stamp`,
//! `YYYYMMDD-HHMMSS`, maybe `-N`); a name that isn't exactly so is never
//! touched, so nothing the user made is.
//!
//! - ZFS: `DS@bko-backup-<stamp>` (`zfs destroy`, never `-r`).
//! - A hint's throwaway snapshot: `bko-holt ro-mount` makes a
//!   device-mapper snapshot `bko-holt-<pid>-<tag>` over a loop device on
//!   `/run/bko-holt/bko-holt-<pid>-<tag>.cow`, and lets the kernel remove
//!   it (deferred remove) once its mount is made.  A bko-holt killed in
//!   between (the hint's timeout, the run killed) leaves it on the system,
//!   holding its origin open.  One whose bko-holt is gone, that nothing has
//!   open and whose table is a snapshot's is removed (`dmsetup remove`),
//!   then a loop device on such a file, then the file.  They go before the
//!   LVs, which they may hold open.
//! - LVM: an LV named `bko-backup-<stamp>.<n>` (or `bko-backup-<stamp>`),
//!   tagged `bko-backup`, that is a snapshot (it has an origin)
//!   (`lvremove -y`).
//! - btrfs: `/.bko-backup-snap/<stamp>/<subvolid>` at a file system's top
//!   level, each a subvolume, then the empty folders.  The top level
//!   (subvolid 5) is mounted read-only in the run's namespace for the sweep,
//!   and made writable only when there is a `/.bko-backup-snap` of root's
//!   alone.  That and each `<stamp>` must be root's, not writable by group
//!   or others (BB8 makes them so), and no link: nobody else can change them
//!   while they are walked.  They are walked by held descriptors, and each
//!   subvolume is deleted by its name in its held folder
//!   (`BTRFS_IOC_SNAP_DESTROY`), never by a path a link could lead
//!   elsewhere.
//!
//! What another user can cause doesn't fail the run (it would turn the
//! machine's backups off): it is said (`Swept::left`), and that pool or file
//! system is read live (`zfs_live`, `btrfs_live`).  So it is with a busy ZFS
//! leftover (a process in its `.zfs/snapshot` automount), a btrfs whose top
//! level's root is open to other users, and one whose `.bko-backup-snap`
//! isn't a run's.

use crate::store::is_log_name;

/// The prefix of every snapshot a run makes.
pub const PREFIX: &str = "bko-backup-";
/// The LVM tag on every LV a run makes.
pub const LV_TAG: &str = "bko-backup";
/// The folder at a btrfs file system's top level that holds a run's
/// snapshots.
pub const BTRFS_DIR: &str = ".bko-backup-snap";

/// A run's snapshot name for STAMP.
pub fn snap_name(stamp: &str) -> String {
    format!("{PREFIX}{stamp}")
}

/// Whether NAME is a run's snapshot name.
pub fn is_ours(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(is_log_name)
}

/// The name of a run's Nth LVM snapshot (LV names are per volume group,
/// and one VG may hold several of the run's snapshots).
pub fn lv_name(stamp: &str, n: usize) -> String {
    format!("{PREFIX}{stamp}.{n}")
}

/// Whether NAME is a run's LVM snapshot name: `lv_name`'s, its number as
/// that writes it and at most 9999, or a plain `snap_name`.
pub fn is_our_lv(name: &str) -> bool {
    let Some((snap, number)) = name.rsplit_once('.') else {
        return is_ours(name);
    };
    is_ours(snap)
        && number
            .parse::<u16>()
            .is_ok_and(|n| n <= 9999 && n.to_string() == number)
}

/// The run's ZFS snapshots in `zfs list -H -t snapshot -o name`'s OUT (each
/// line a name as it is: ZFS allows spaces in one, at its end too).
pub fn zfs_leftovers(out: &str) -> Vec<String> {
    out.lines()
        .filter(|line| {
            line.split_once('@')
                .is_some_and(|(ds, snap)| !ds.is_empty() && is_ours(snap))
        })
        .map(str::to_string)
        .collect()
}

/// `lvs`'s arguments for `lv_leftovers`.
pub const LVS_ARGS: &[&str] = &[
    "--noheadings",
    "--separator",
    "|",
    "-o",
    "vg_name,lv_name,lv_tags,origin",
];

/// The run's LVs (`VG/LV`) in OUT, `lvs LVS_ARGS`'s: by the name, the tag
/// and that there is an origin, all three.
pub fn lv_leftovers(out: &str) -> Vec<String> {
    // autorewritten
    out.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('|').map(str::trim).collect();
            let &[vg, lv, tags, origin] = fields.as_slice() else {
                return None;
            };
            let tagged = tags.split(',').any(|tag| tag == LV_TAG);
            let ours = !vg.is_empty() && is_our_lv(lv) && tagged && !origin.is_empty();
            ours.then(|| format!("{vg}/{lv}"))
        })
        .collect()
}

/// The pid in a name `bko-holt-<pid>-<tag>` (a device-mapper device's,
/// or with `.cow`, a file's), when it is one.
pub fn holt_pid(name: &str) -> Option<u32> {
    let (pid, tag) = name.strip_prefix("bko-holt-")?.split_once('-')?;
    // `parse` alone would take a `+`.
    let digits = pid.bytes().all(|b| b.is_ascii_digit());
    if digits && !tag.is_empty() {
        pid.parse().ok()
    } else {
        None
    }
}

/// Whether NAME is a `bko-holt-<pid>-<tag>` whose pid isn't ALIVE.
fn is_stale(name: &str, alive: &dyn Fn(u32) -> bool) -> bool {
    holt_pid(name).is_some_and(|pid| !alive(pid))
}

/// `dmsetup info`'s arguments for `stale_dm`.
pub const DM_INFO_ARGS: &[&str] = &[
    "info",
    "-c",
    "--noheadings",
    "--separator",
    "|",
    "-o",
    "name,open",
];

/// The devices in `dmsetup info DM_INFO_ARGS`'s OUT that a killed
/// `bko-holt ro-mount` left: named `bko-holt-<pid>-<tag>`, open nowhere,
/// their pid not ALIVE.
pub fn stale_dm(out: &str, alive: &dyn Fn(u32) -> bool) -> Vec<String> {
    out.lines()
        .filter_map(|line| line.trim().split_once('|'))
        .filter(|(name, open)| open.trim() == "0" && is_stale(name, alive))
        .map(|(name, _)| name.to_string())
        .collect()
}

/// Whether `dmsetup table`'s OUT is one snapshot target's.
pub fn is_snapshot_table(out: &str) -> bool {
    let mut targets = out.lines().filter(|line| !line.trim().is_empty());
    // A target's line: its start, its length, its type, the type's own.
    let first = targets.next().and_then(|t| t.split_whitespace().nth(2));
    first == Some("snapshot") && targets.next().is_none()
}

/// Where bko-holt keeps a throwaway snapshot's file (holt's `RUN_DIR`).
pub const HOLT_RUN_DIR: &str = "/run/bko-holt";

/// `losetup`'s arguments for `stale_loops`.
pub const LOSETUP_ARGS: &[&str] = &["-n", "-l", "--raw", "-O", "NAME,BACK-FILE"];

/// The loop devices in `losetup LOSETUP_ARGS`'s OUT on a file
/// `HOLT_RUN_DIR/bko-holt-<pid>-<tag>.cow` (maybe deleted) whose pid isn't
/// ALIVE.
pub fn stale_loops(out: &str, alive: &dyn Fn(u32) -> bool) -> Vec<String> {
    // autorewritten
    out.lines()
        .filter_map(|line| {
            let (dev, file) = line.trim().split_once(' ')?;
            let name = file
                .trim()
                .trim_end_matches(" (deleted)")
                .strip_prefix(HOLT_RUN_DIR)?
                .strip_prefix('/')?
                .strip_suffix(".cow")?;
            // With a `/` it is a file in a folder below.
            let stale =
                dev.starts_with("/dev/loop") && !name.contains('/') && is_stale(name, alive);
            stale.then(|| dev.to_string())
        })
        .collect()
}

/// What a sweep did, each line said and logged; and what it couldn't.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Swept {
    pub removed: Vec<String>,
    /// What couldn't be removed and fails the run.
    pub failed: Vec<String>,
    /// What is left, said, that doesn't fail the run: the file system or
    /// pool it is on is read live instead (`btrfs_live`, `zfs_live`).
    pub left: Vec<String>,
    /// btrfs file systems (UUID, lower case) the run reads live, why: the
    /// top level open to other users, or a `.bko-backup-snap` there that
    /// isn't a run's (an ordinary user can't turn the backups off).
    pub btrfs_live: std::collections::BTreeMap<String, String>,
    /// ZFS pools the run reads live, why: a leftover snapshot that is busy
    /// (a user's process in its `.zfs/snapshot` automount).
    pub zfs_live: std::collections::BTreeMap<String, String>,
}

#[cfg(target_os = "linux")]
pub use linux::{holt_snapshots, sweep};

#[cfg(target_os = "linux")]
mod linux {
    use super::{
        BTRFS_DIR, DM_INFO_ARGS, HOLT_RUN_DIR, LOSETUP_ARGS, LVS_ARGS, Swept, is_snapshot_table,
        is_stale, lv_leftovers, stale_dm, stale_loops, zfs_leftovers,
    };
    use crate::ns::sys;
    use crate::store::is_log_name;
    use crate::tool;
    use std::collections::BTreeSet;
    use std::fs::File;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;
    use std::time::Duration;

    /// How long each tool may take.
    const T: Duration = Duration::from_secs(300);

    /// Removes every leftover, in this process's namespace (call
    /// `ns::enter` first: the btrfs top levels are mounted there, under
    /// `/run/bko-backup/sweep`).
    pub fn sweep() -> Swept {
        let mut s = Swept::default();
        zfs(&mut s);
        // A killed bko-holt's throwaway holds the LV snapshot it replayed
        // open: removed before the LVs.
        holt_snapshots(&mut s);
        lvm(&mut s);
        btrfs(&mut s);
        s
    }

    /// Notes what came of a removal: WHAT is gone once the tool ended well,
    /// else why COMMAND didn't.
    fn note(s: &mut Swept, ran: Result<tool::Out, String>, command: &str, what: String) {
        match ran {
            Ok(o) if o.ok() => s.removed.push(what),
            Ok(o) => s.failed.push(o.why(command)),
            Err(e) => s.failed.push(e),
        }
    }

    fn zfs(s: &mut Swept) {
        // autorewritten
        if tool::which("zfs").is_none() {
            return;
        }
        let list = match tool::system("zfs", &["list", "-H", "-t", "snapshot", "-o", "name"], T) {
            Ok(o) if o.ok() => o.stdout,
            // No pool imported.  Any other failure that lists nothing is taken
            // for that too.
            Ok(o) if o.stderr.contains("no datasets available") || o.stdout.trim().is_empty() => {
                return;
            }
            Ok(o) => return s.failed.push(o.why("zfs list -t snapshot")),
            Err(e) => return s.failed.push(e),
        };
        for snap in zfs_leftovers(&list) {
            match tool::system("zfs", &["destroy", &snap], T) {
                Ok(o) if !o.ok() && o.stderr.contains("busy") => zfs_busy(s, &snap),
                ran => {
                    let command = format!("zfs destroy {snap}");
                    note(s, ran, &command, format!("ZFS snapshot {snap}"));
                }
            }
        }
    }

    /// Something holds SNAP (a user's process in its `.zfs/snapshot`
    /// automount, which the run can't unmount): its pool is read live until
    /// it is gone.
    fn zfs_busy(s: &mut Swept, snap: &str) {
        let pool = crate::tree::sources::pool_of(snap);
        s.left.push(format!(
            "ZFS snapshot {snap} is busy (something holds it, as a process in its .zfs/snapshot folder does): left; the pool {pool} is read live until it is gone"
        ));
        s.zfs_live.entry(pool.to_string()).or_insert_with(|| {
            format!("a run's leftover snapshot {snap} is busy and couldn't be destroyed")
        });
    }

    fn lvm(s: &mut Swept) {
        // autorewritten
        if tool::which("lvs").is_none() {
            return;
        }
        let list = match tool::system("lvs", LVS_ARGS, T) {
            Ok(o) if o.ok() => o.stdout,
            Ok(o) => return s.failed.push(o.why("lvs")),
            Err(e) => return s.failed.push(e),
        };
        for lv in lv_leftovers(&list) {
            // Never SIGKILLed (lvremove may hold a device suspended).
            let ran = tool::system_term_only("lvremove", &["-y", &lv], T);
            let command = format!("lvremove -y {lv}");
            note(s, ran, &command, format!("LVM snapshot {lv}"));
        }
    }

    /// A killed `bko-holt ro-mount`'s device-mapper snapshots, loop devices
    /// and files (the sweep's, and a run's release before it removes its
    /// LVs: such a throwaway holds the LV snapshot it replayed open).  In
    /// that order, as each holds the next.
    pub fn holt_snapshots(s: &mut Swept) {
        dm_devices(s);
        loop_devices(s);
        cow_files(s);
    }

    fn dm_devices(s: &mut Swept) {
        // autorewritten
        if tool::which("dmsetup").is_none() {
            return;
        }
        let info = match tool::system("dmsetup", DM_INFO_ARGS, T) {
            Ok(o) if o.ok() => o.stdout,
            // No device-mapper (no dm module loaded): nothing to sweep.
            _ => return,
        };
        for name in stale_dm(&info, &alive) {
            let is_snapshot = tool::system("dmsetup", &["table", &name], T)
                .is_ok_and(|o| o.ok() && is_snapshot_table(&o.stdout));
            if is_snapshot {
                let ran = tool::system("dmsetup", &["remove", &name], T);
                let command = format!("dmsetup remove {name}");
                let what = format!("device-mapper snapshot {name} (a killed bko-holt ro-mount's)");
                note(s, ran, &command, what);
            }
        }
    }

    fn loop_devices(s: &mut Swept) {
        // autorewritten
        if tool::which("losetup").is_none() {
            return;
        }
        // However it ended: the devices it did list are looked at.
        let Ok(list) = tool::system("losetup", LOSETUP_ARGS, T) else {
            return;
        };
        for dev in stale_loops(&list.stdout, &alive) {
            let ran = tool::system("losetup", &["-d", &dev], T);
            let command = format!("losetup -d {dev}");
            let what = format!("loop device {dev} (a killed bko-holt ro-mount's)");
            note(s, ran, &command, what);
        }
    }

    fn cow_files(s: &mut Swept) {
        // autorewritten
        let Ok(dir) = std::fs::read_dir(HOLT_RUN_DIR) else {
            return;
        };
        for entry in dir.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stale = name
                .strip_suffix(".cow")
                .is_some_and(|name| is_stale(name, &alive));
            if !stale || !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let file = format!("{HOLT_RUN_DIR}/{name}");
            match std::fs::remove_file(entry.path()) {
                Ok(()) => s
                    .removed
                    .push(format!("{file} (a killed bko-holt ro-mount's)")),
                Err(e) => s.failed.push(format!("{file}: {e}")),
            }
        }
    }

    /// Whether process PID is there.
    fn alive(pid: u32) -> bool {
        Path::new(&format!("/proc/{pid}")).exists()
    }

    /// Where the top levels are mounted, each in a folder of its own.
    const TOPS: &str = "/run/bko-backup/sweep";

    /// Each btrfs file system the namespace has mounted, once: its
    /// top level mounted, its leftovers deleted, unmounted.
    fn btrfs(s: &mut Swept) {
        // autorewritten
        let Ok(info) = crate::ns::read_lossy("/proc/thread-self/mountinfo") else {
            return;
        };
        let mut seen = BTreeSet::new();
        let sources: Vec<String> = bko_holt::mounts::parse_mountinfo(&info)
            .into_iter()
            .filter(|m| {
                m.fstype == "btrfs"
                    && m.source.starts_with("/dev/")
                    && !m.target.starts_with("/run/bko-backup/")
                    && seen.insert(m.devno.clone())
            })
            .map(|m| m.source)
            .collect();
        if sources.is_empty() {
            return;
        }
        for (n, source) in sources.iter().enumerate() {
            let top = format!("{TOPS}/{n}");
            if let Err(e) = private_dirs(&top) {
                s.failed.push(format!("{top}: {e}"));
                continue;
            }
            mount_and_sweep(s, source, &top);
            let _ = std::fs::remove_dir(&top);
        }
        let _ = std::fs::remove_dir(TOPS);
    }

    /// TOP, a folder in `TOPS`, made with the folders above it, 0700 (the
    /// BB5 review: where the sweep mounts a top level is root's and closed
    /// to every other user).  It and `TOPS`, which may have been there, are
    /// checked to be so, never through a link.
    fn private_dirs(top: &str) -> Result<(), String> {
        // autorewritten
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(top)
            .map_err(|e| e.to_string())?;
        for dir in [top, TOPS] {
            let m = std::fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
            if !m.is_dir() || m.uid() != 0 || m.mode() & 0o077 != 0 {
                return Err(format!(
                    "{dir} isn't a folder of root's closed to others (owner {}, mode {:o})",
                    m.uid(),
                    m.mode() & 0o7777
                ));
            }
        }
        Ok(())
    }

    /// The top level of the btrfs on SOURCE mounted read-only at TOP, swept
    /// and unmounted.
    fn mount_and_sweep(s: &mut Swept, source: &str, top: &str) {
        // autorewritten
        let options = "ro,subvolid=5,nodev,nosuid,noexec,noatime";
        let args = ["-t", "btrfs", "-o", options, "--", source, top];
        match tool::system("mount", &args, T) {
            Ok(o) if o.ok() => {
                top_level(s, source, top);
                if let Err(e) = sys::umount2(top, sys::MNT_DETACH) {
                    s.failed.push(format!("{top}: {e}"));
                }
            }
            Ok(o) => s.failed.push(o.why(&tool::shown("mount", &args))),
            Err(e) => s.failed.push(e),
        }
    }

    /// The runs' snapshots in the file system of SOURCE, whose top level is
    /// mounted read-only at TOP, deleted, and their folders.  TOP is made
    /// writable only when there is a `.bko-backup-snap` of root's alone.
    fn top_level(s: &mut Swept, source: &str, top: &str) {
        // autorewritten
        let top_dir = match open_dir(top) {
            Ok(f) => f,
            Err(e) => return s.failed.push(format!("{source}: its top level: {e}")),
        };
        let uuid = sys::fs_uuid(top_dir.as_raw_fd()).ok();
        // What another user can do there turns that file system's
        // snapshots off (read live, said), never the run.  Its leftovers go
        // all the same.
        if let Some(why) = open_to_others(&top_dir) {
            read_live(s, source, uuid.as_deref(), why);
        }
        let snaps = match snaps_folder(&top_dir) {
            Ok(Some(f)) => f,
            Ok(None) => return,
            Err(why) => return read_live(s, source, uuid.as_deref(), why),
        };
        // A remount sets these flags anew: all but read-only are given again
        // (the kernel keeps noatime by itself).
        let writable =
            sys::MS_REMOUNT | sys::MS_BIND | sys::MS_NOSUID | sys::MS_NODEV | sys::MS_NOEXEC;
        if let Err(e) = sys::mount(None, top, None, writable, None) {
            return s.failed.push(format!(
                "{source}: its top level can't be made writable to sweep it: {e}"
            ));
        }
        for name in names(&snaps) {
            match open_in(&snaps, &name) {
                Ok(run) if is_log_name(&name) && roots_alone(&run) => {
                    delete_snapshots(s, source, &name, &run);
                    // Closed before its folder goes.
                    drop(run);
                    // Only when it is empty, as with the one it is in.
                    let _ = std::fs::remove_dir(path_in(&snaps, &name));
                }
                _ => s.left.push(format!(
                    "{source}: /{BTRFS_DIR}/{name} isn't a run's (a folder of root's alone): left alone"
                )),
            }
        }
        drop(snaps);
        if std::fs::remove_dir(path_in(&top_dir, BTRFS_DIR)).is_ok() {
            s.removed.push(format!("/{BTRFS_DIR} on {source}"));
        }
    }

    /// Notes that the file system of SOURCE is read live, and WHY: the first
    /// reason stands.  Without its UUID the run can't know it again: that
    /// fails the run.
    fn read_live(s: &mut Swept, source: &str, uuid: Option<&str>, why: String) {
        s.left
            .push(format!("{source}: {why}: left alone; read live"));
        if let Some(uuid) = uuid {
            s.btrfs_live.entry(uuid.to_ascii_lowercase()).or_insert(why);
        } else {
            s.failed
                .push(format!("{source}: its UUID couldn't be read"));
        }
    }

    /// Why others than root could change what is in TOP, a top level's root
    /// directory, if they could.
    fn open_to_others(top: &File) -> Option<String> {
        // autorewritten
        if roots_alone(top) {
            return None;
        }
        Some(match top.metadata() {
            Ok(m) => format!(
                "its top level's root directory is open to other users (owner {}, mode {:o}): the run's /{BTRFS_DIR} there could be changed by them",
                m.uid(),
                m.mode() & 0o7777
            ),
            Err(e) => format!("its top level can't be read ({e})"),
        })
    }

    /// The runs' folder in TOP, if there is one; or why what is there isn't
    /// theirs.
    fn snaps_folder(top: &File) -> Result<Option<File>, String> {
        // autorewritten
        match open_in(top, BTRFS_DIR) {
            Ok(f) if roots_alone(&f) => Ok(Some(f)),
            Ok(_) => Err(format!(
                "its /{BTRFS_DIR} isn't root's alone (owned by root, not writable by group or others), so not a run's"
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!(
                "its /{BTRFS_DIR} isn't a directory ({e}), so not a run's"
            )),
        }
    }

    /// Deletes the snapshots in RUN, the folder NAME of a run on SOURCE.
    fn delete_snapshots(s: &mut Swept, source: &str, name: &str, run: &File) {
        // autorewritten
        for id in names(run) {
            let snap = format!("/{BTRFS_DIR}/{name}/{id}");
            if !is_subvolume(run, &id) {
                s.failed.push(format!(
                    "{source}: {snap} isn't a run's snapshot: left alone"
                ));
                continue;
            }
            match sys::snap_destroy(run.as_raw_fd(), &id) {
                Ok(()) => s.removed.push(format!("btrfs snapshot {snap} on {source}")),
                Err(e) => s
                    .failed
                    .push(format!("{source}: {snap} can't be deleted: {e}")),
            }
        }
    }

    /// Whether ID in the folder RUN holds is named by a number, as a run
    /// names a snapshot, and is a subvolume's root directory.
    fn is_subvolume(run: &File, id: &str) -> bool {
        id.bytes().all(|b| b.is_ascii_digit())
            && open_in(run, id)
                .and_then(|f| f.metadata())
                .is_ok_and(|m| m.ino() == sys::BTRFS_SUBVOL_ROOT_INO)
    }

    /// PATH opened as a directory; not when its last part is a link.
    fn open_dir(path: &str) -> std::io::Result<File> {
        // autorewritten
        // O_DIRECTORY | O_NOFOLLOW, which Arm numbers its own way.
        const FLAGS: i32 = if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
            0o40_000 | 0o100_000
        } else {
            0o200_000 | 0o400_000
        };
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FLAGS)
            .open(path)
    }

    /// NAME in the folder DIR holds, opened as `open_dir` does.
    fn open_in(dir: &File, name: &str) -> std::io::Result<File> {
        open_dir(&path_in(dir, name))
    }

    /// The path of NAME in the folder DIR holds, wherever that is by now.
    fn path_in(dir: &File, name: &str) -> String {
        format!("/proc/self/fd/{}/{name}", dir.as_raw_fd())
    }

    /// The names in the folder DIR holds; none when it can't be read.
    fn names(dir: &File) -> Vec<String> {
        std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }

    /// Whether F is a directory of root's that only root can change.
    fn roots_alone(f: &File) -> bool {
        f.metadata()
            .is_ok_and(|m| m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(snap_name("20261216-101500"), "bko-backup-20261216-101500");
        assert!(is_ours("bko-backup-20261216-101500"));
        assert!(is_ours("bko-backup-20261216-101500-2"));
        for n in [
            "bko-backup-",
            "bko-backup-x",
            "bko-backup-20261216",
            "my-bko-backup-20261216-101500",
            "bko-backup-20261216-101500-x",
        ] {
            assert!(!is_ours(n), "{n}");
        }
    }

    #[test]
    fn zfs_list() {
        let out = "rpool/ROOT/void@bko-backup-20261216-101500\n\
                   rpool/home@bko-backup-20261216-101500\n\
                   rpool/home@autosnap_2026-12-16\n\
                   rpool/home@bko-backup-latest\n\
                   rpool/home@bko-backup-20261216-101500@x\n\
                   rpool/My Data@bko-backup-20261216-101500\n\
                   rpool/ odd @bko-backup-20261216-101500\n\
                   rpool/home@bko-backup-20261216-101500 \n";
        assert_eq!(
            zfs_leftovers(out),
            [
                "rpool/ROOT/void@bko-backup-20261216-101500",
                "rpool/home@bko-backup-20261216-101500",
                "rpool/My Data@bko-backup-20261216-101500",
                "rpool/ odd @bko-backup-20261216-101500"
            ]
        );
    }

    #[test]
    fn holt_leftovers() {
        assert_eq!(holt_pid("bko-holt-1234-xfs-home"), Some(1234));
        for n in [
            "bko-holt-",
            "bko-holt-12",
            "bko-holt-x-y",
            "bko-holt-12-",
            "luks-x",
        ] {
            assert_eq!(holt_pid(n), None, "{n}");
        }
        let alive = |p: u32| p == 7;
        let info =
            "bko-holt-5-xfs|0\nbko-holt-6-ext4|1\nbko-holt-7-xfs|0\nluks-abc|0\nbko-holt-x-y|0\n";
        assert_eq!(stale_dm(info, &alive), ["bko-holt-5-xfs"]);
        assert!(is_snapshot_table("0 16384 snapshot 253:0 7:7 N 8\n"));
        assert!(!is_snapshot_table("0 16384 linear 8:1 0\n"));
        assert!(!is_snapshot_table(""));
        let lo = "/dev/loop7 /run/bko-holt/bko-holt-5-xfs.cow (deleted)\n\
                  /dev/loop8 /run/bko-holt/bko-holt-7-xfs.cow\n\
                  /dev/loop9 /var/lib/x.img\n\
                  /dev/loop10 /run/bko-holt/sub/bko-holt-5-x.cow\n";
        assert_eq!(stale_loops(lo, &alive), ["/dev/loop7"]);
    }

    #[test]
    fn lvs() {
        let out = "  vg|root||\n\
                   \x20 vg|bko-backup-20261216-101500|bko-backup|root\n\
                   \x20 vg|bko-backup-20261216-101501|other|root\n\
                   \x20 vg|bko-backup-20261216-101502|bko-backup,x|\n\
                   \x20 vg|snap1|bko-backup|root\n\
                   \x20 vg|bko-backup-20261216-101500.3|bko-backup|home\n\
                   \x20 vg|bko-backup-20261216-101500.03|bko-backup|home\n";
        assert_eq!(
            lv_leftovers(out),
            [
                "vg/bko-backup-20261216-101500",
                "vg/bko-backup-20261216-101500.3"
            ]
        );
        assert_eq!(
            lv_name("20261216-101500", 2),
            "bko-backup-20261216-101500.2"
        );
        assert!(is_our_lv("bko-backup-20261216-101500-2.0"));
        for n in [
            "bko-backup-20261216-101500.",
            "bko-backup-20261216-101500.x",
            "bko-backup-20261216-101500.12345",
            "bko-backup-x.1",
            "home.1",
        ] {
            assert!(!is_our_lv(n), "{n}");
        }
    }
}
