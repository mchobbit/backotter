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
                Ok(o) if !o.ok() && says_busy(&o.stderr) => zfs_busy(s, &snap),
                ran => {
                    let command = format!("zfs destroy {snap}");
                    note(s, ran, &command, format!("ZFS snapshot {snap}"));
                }
            }
        }
    }

    /// Whether zfs's STDERR says that what it was to destroy is busy: `cannot
    /// destroy snapshot tank/a@s: dataset is busy`, or `pool or dataset is
    /// busy`.  By how such a line begins and ends, as a name in it, or on a line
    /// of its own (a clone's), may have those words too.
    fn says_busy(stderr: &str) -> bool {
        stderr.lines().any(|line| {
            let why = match line.rsplit_once(": ") {
                Some((what, why)) if what.starts_with("cannot ") => why,
                _ => line,
            };
            ["dataset is busy", "pool or dataset is busy"].contains(&why.trim_end())
        })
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
    use super::{
        Swept, holt_pid, is_our_lv, is_ours, is_snapshot_table, lv_leftovers, lv_name, snap_name,
        stale_dm, stale_loops, zfs_leftovers,
    };

    const STAMP: &str = "20261216-101500";
    /// What no run has for a stamp.
    const NOT_STAMPS: &str = ",x,latest,20261216,20261216-10150,20261216-1015000,20261216_101500,\
        20261216-101500-,20261216-101500-x,20261216-101500-0, 20261216-101500,20261216-101500 ";

    /// What STALE finds in OUT when the pids 0 and 7 are alive, and which it
    /// asks about.
    fn asking(
        stale: fn(&str, &dyn Fn(u32) -> bool) -> Vec<String>,
        out: &str,
    ) -> (Vec<String>, Vec<u32>) {
        // autorewritten
        let asked = std::cell::RefCell::new(Vec::new());
        let found = stale(out, &|pid| {
            asked.borrow_mut().push(pid);
            pid == 7 || pid == 0
        });
        (found, asked.into_inner())
    }

    #[test]
    fn swept_apart() {
        // autorewritten
        let fills: [fn(&mut Swept); 5] = [
            |s| s.removed.push("x".into()),
            |s| s.failed.push("x".into()),
            |s| s.left.push("x".into()),
            |s| drop(s.btrfs_live.insert("x".into(), "x".into())),
            |s| drop(s.zfs_live.insert("x".into(), "x".into())),
        ];
        for fill in fills {
            let mut s = Swept::default();
            fill(&mut s);
            assert_ne!(s, Swept::default());
            assert_eq!(s, s.clone());
        }
    }

    #[test]
    fn names() {
        // autorewritten
        assert_eq!(snap_name(STAMP), "bko-backup-20261216-101500");
        assert_eq!(lv_name(STAMP, 2), "bko-backup-20261216-101500.2");
        for stamp in [STAMP, "20261216-101500-2", "20261216-101500-99"] {
            let name = snap_name(stamp);
            assert!(is_ours(&name) && is_our_lv(&name), "{name}");
            for n in [0, 1, 9, 10, 100, 1000, 9999] {
                let name = lv_name(stamp, n);
                assert!(is_our_lv(&name) && !is_ours(&name), "{name}");
            }
        }
        for stamp in NOT_STAMPS.split(',') {
            let name = snap_name(stamp);
            assert!(!is_ours(&name) && !is_our_lv(&name), "{name:?}");
            assert!(!is_our_lv(&lv_name(stamp, 1)), "{name:?}");
        }
        for n in ",x,1x,x1,01,03,00,0000,10000,12345,65537,+1,-1, 1,1 ,1.,1.1,\u{661}".split(',') {
            let name = format!("{}.{n}", snap_name(STAMP));
            assert!(!is_our_lv(&name), "{name:?}");
        }
        for name in ",.,.1,home.1,bko-backup,20261216-101500,20261216-101500.1,\
            my-bko-backup-20261216-101500,bko-backup-bko-backup-20261216-101500,\
            BKO-BACKUP-20261216-101500,bko-holt-20261216-101500"
            .split(',')
        {
            assert!(!is_ours(name) && !is_our_lv(name), "{name}");
        }
    }

    #[test]
    fn zfs_list() {
        // autorewritten
        let ours = [
            "rpool@bko-backup-20261216-101500",
            "rpool/ROOT/void@bko-backup-20261216-101500-3",
            "rpool/My Data@bko-backup-20261216-101500",
            "rpool/ odd @bko-backup-20261216-101500",
            " rpool@bko-backup-20261216-101500",
        ];
        // Whatever another line is, these count, in their order.
        for other in ",rpool,bko-backup-20261216-101500,@bko-backup-20261216-101500,\
            rpool/home@autosnap_2026-12-16,rpool/home@bko-backup-latest,\
            rpool/home@my-bko-backup-20261216-101500,rpool/home@bko-backup-20261216-101500@x,\
            rpool/home@x@bko-backup-20261216-101500,rpool/home@bko-backup-20261216-101500 ,\
            rpool/home@bko-backup-20261216-101500.1,rpool/home#bko-backup-20261216-101500"
            .split(',')
        {
            let out = format!("{other}\n{}\n{other}", ours.join(&format!("\n{other}\n")));
            assert_eq!(zfs_leftovers(&out), ours, "{other:?}");
            assert_eq!(zfs_leftovers(&out.replace('\n', "\r\n")), ours);
        }
    }

    #[test]
    fn lvs() {
        // autorewritten
        // The first three and the last are a run's.  Those between have, in
        // turn, another's name or number, another tag or none, no origin, no
        // volume group, a field too few or too many.
        let out = "\
  vg|bko-backup-20261216-101500|bko-backup|root
vg2|bko-backup-20261216-101500-2.0|a,bko-backup,b|[pool]
 my-vg | bko-backup-20261216-101500.10 | bko-backup | home \n
|||
  vg|root||
  vg|snap1|bko-backup|root
  vg|bko-backup-20261216-101500.03|bko-backup|home
  vg|bko-backup-20261216-101501|other|root
  vg|bko-backup-20261216-101501||root
  vg|bko-backup-20261216-101501|bko-backup2,my-bko-backup|root
  vg|bko-backup-20261216-101502|bko-backup,x|
  vg|bko-backup-20261216-101502|bko-backup|  \n\
  |bko-backup-20261216-101503|bko-backup|root
  vg|bko-backup-20261216-101503|bko-backup
  vg|bko-backup-20261216-101503|bko-backup|root|
  vg|bko-backup-20261216-101500.3|bko-backup|home";
        assert_eq!(
            lv_leftovers(out),
            [
                "vg/bko-backup-20261216-101500",
                "vg2/bko-backup-20261216-101500-2.0",
                "my-vg/bko-backup-20261216-101500.10",
                "vg/bko-backup-20261216-101500.3",
            ]
        );
    }

    #[test]
    fn pids() {
        // autorewritten
        for (name, pid) in [
            ("bko-holt-1234-xfs-home", 1234),
            ("bko-holt-0-x", 0),
            ("bko-holt-5--", 5),
            ("bko-holt-5-x.cow", 5),
            ("bko-holt-4294967295-x", u32::MAX),
        ] {
            assert_eq!(holt_pid(name), Some(pid), "{name}");
        }
        for name in ",bko-holt-,bko-holt-12,bko-holt-12-,bko-holt--x,bko-holt--5-x,bko-holt-+5-x,\
            bko-holt-x-y,bko-holt-5x-y,bko-holt- 5-x,bko-holt-4294967296-x,my-bko-holt-5-x,\
            bko-backup-5-x,luks-x,5-x"
            .split(',')
        {
            assert_eq!(holt_pid(name), None, "{name}");
        }
    }

    #[test]
    fn devices() {
        // autorewritten
        let out = "\
bko-holt-5-xfs|0
  bko-holt-6-ext4-home| 0 \n\
bko-holt-5-open|1
bko-holt-5-open|10
bko-holt-5-open|00
bko-holt-5-open|
bko-holt-5-open
bko-holt-5-open|0|0
bko-holt-7-alive|0
bko-holt-x-y|0
luks-abc|0
my-bko-holt-5-xfs|0

bko-holt-8-last|0";
        let (found, asked) = asking(stale_dm, out);
        assert_eq!(
            found,
            ["bko-holt-5-xfs", "bko-holt-6-ext4-home", "bko-holt-8-last"]
        );
        assert_eq!(asked, [5, 6, 7, 8]);
    }

    #[test]
    fn tables() {
        // autorewritten
        for (table, is) in [
            ("0 16384 snapshot 253:0 7:7 N 8\n", true),
            ("\n  0  16384\tsnapshot 253:0 7:7 P 8\n \n", true),
            ("0 16384 snapshot", true),
            ("", false),
            ("\n", false),
            ("snapshot", false),
            ("0 snapshot 16384", false),
            ("0 16384 linear 8:1 0\n", false),
            ("0 16384 linear snapshot 0\n", false),
            ("0 16384 snapshot-origin 8:1\n", false),
            ("0 16384 snapshot-merge 253:0 7:7 N 8\n", false),
            ("0 8 snapshot 8:1 7:7 N 8\n8 8 snapshot 8:1 7:8 N 8", false),
            ("0 8 snapshot 8:1 7:7 N 8\n8 8 linear 8:1 0\n", false),
            ("0 8 linear 8:1 0\n8 8 snapshot 8:1 7:7 N 8\n", false),
        ] {
            assert_eq!(is_snapshot_table(table), is, "{table:?}");
        }
    }

    #[test]
    fn loops() {
        // autorewritten
        let out = "\
/dev/loop7 /run/bko-holt/bko-holt-5-xfs.cow (deleted)
/dev/loop8 /run/bko-holt/bko-holt-7-alive.cow
/dev/loop9 /var/lib/x.img
/dev/loop10 /run/bko-holt/sub/bko-holt-5-x.cow
/dev/loop11 /run/bko-holt/bko-holt-5-sub/x.cow
/dev/loop12 /run/bko-holt/bko-holt-5-xfs
/dev/loop13 /run/bko-holt/bko-holt-5-xfs.cow.bak
/dev/loop14 /run/bko-holtbko-holt-5-xfs.cow
/dev/loop15 /mnt/run/bko-holt/bko-holt-5-xfs.cow
/dev/loop16 /run/bko-holt/bko-holt-5-.cow
/dev/loop17 /run/bko-holt/other.cow
/dev/loop18
/dev/sda /run/bko-holt/bko-holt-5-xfs.cow
loop19 /run/bko-holt/bko-holt-5-xfs.cow

  /dev/loop20   /run/bko-holt/bko-holt-6-a b.cow  \n\
/dev/loop21 /run/bko-holt/bko-holt-8-x.cow (deleted) (deleted)";
        let (found, asked) = asking(stale_loops, out);
        assert_eq!(found, ["/dev/loop7", "/dev/loop20", "/dev/loop21"]);
        assert_eq!(asked, [5, 7, 6, 8]);
    }

    /// The sweep itself.  It destroys snapshots, LVs and loop devices, so it
    /// runs only in a process of namespaces of its own (`confined`), with a
    /// /run of its own, nothing in /dev but null, and, where the tools are
    /// looked for, stand-ins: scripts that note how they were called and
    /// answer as the test says.  `sweep` and `holt_snapshots` are here the
    /// module's own, which check all that before each call of the real ones;
    /// the tests above don't import those.
    ///
    /// Not tested, as no btrfs can be mounted here: `btrfs_live` filled in,
    /// and a subvolume really deleted (testvm/bko-backup-proof's fault SW
    /// does that on a guest).  Nor are the tools' timeouts, and that no
    /// SIGKILL ends lvremove.
    #[cfg(target_os = "linux")]
    mod confined {
        use super::super::{self as code, Swept};
        use crate::ns::{mount_at, sys};
        use crate::tool;
        use bko_holt::mounts::parse_mountinfo;
        use std::collections::BTreeSet;
        use std::ffi::OsString;
        use std::fs::{File, Permissions, metadata, read_to_string, set_permissions, write};
        use std::io::Error;
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStringExt;
        use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt, symlink};
        use std::path::{Path, PathBuf};
        use std::process::Command;
        use std::sync::mpsc::TryRecvError;

        /// Has, in the process that a test runs itself again in, the
        /// namespaces of the first one.
        const OUTSIDE: &str = "BKO_TEST_SWEEP";
        /// The source of the test's own tmpfs.
        const OURS: &str = "bko-test";
        /// Bound over the mount table that the sweep reads.
        const TABLE: &str = "/run/mountinfo";
        /// Where the sweep mounts top levels, and the first.
        const TOPS: &str = "/run/bko-backup/sweep";
        const TOP: &str = "/run/bko-backup/sweep/0";

        const TOOLS: &str = "zfs lvs lvremove dmsetup losetup mount";
        /// `$a` is the last argument.
        const STAND_IN: &str = r#"#!/run/real/sh
call=${0##*/}
for a; do call="$call|$a"; done
printf '%s\n' "$call" >>/run/asked
. /run/answers
"#;
        /// A tool that can't be started.
        const BROKEN: &str = "#!/nowhere\n";
        /// What an answer can do: break its tool from the next call on; as
        /// mount, put the `top` for its device where it is asked to.
        const DOES: &str = r#"
breaks() { echo '#!/nowhere' >"$0"; }
move() { /run/real/mount -n -o move "$1" "$2"; }
top() { source=${call%|*}; move "/run/tops/${source##*/}" "$a"; }
"#;

        const ZFS: &str = "zfs|list|-H|-t|snapshot|-o|name";
        const LVS: &str = "lvs|--noheadings|--separator|||-o|vg_name,lv_name,lv_tags,origin";
        const DM: &str = "dmsetup|info|-c|--noheadings|--separator|||-o|name,open";
        const LOOPS: &str = "losetup|-n|-l|--raw|-O|NAME,BACK-FILE";

        /// Runs TEST, all of a test function, in namespaces of its own: the
        /// test program is run there again for that function alone.
        fn confined(test: impl Fn()) {
            // autorewritten
            if std::env::var_os(OUTSIDE).is_some() {
                set_up();
                return test();
            }
            // CRATE::MODULE::FUNCTION::{{closure}}.  Were it another, no test
            // would run there, and this one fail.
            let name = std::any::type_name_of_val(&test);
            let (_, name) = name.split_once("::").unwrap();
            let name = name.trim_end_matches("::{{closure}}");
            let ran = Command::new("unshare")
                .args(["-Urmpf", "--mount-proc", "sh", "-c"])
                .arg(format!(
                    r#"mount -t tmpfs {OURS} /run && test -x "$0" && echo ready && exec "$0" "$@""#
                ))
                .arg(std::env::current_exe().unwrap())
                .args([name, "--exact", "--nocapture"])
                .env(OUTSIDE, namespaces().join(" "))
                .output();
            let ran = match ran {
                Ok(ran) => ran,
                Err(e) => return eprintln!("{name}: not tested, no unshare: {e}"),
            };
            let [out, err] = [&ran.stdout, &ran.stderr].map(|b| String::from_utf8_lossy(b));
            if !out.starts_with("ready") {
                return eprintln!("{name}: not tested, no namespaces: {err}");
            }
            let passed = ran.status.success() && out.contains(" 1 passed;");
            assert!(passed, "{out}\n{err}");
            // What it couldn't test.
            eprint!("{err}");
        }

        /// This process's user and mount namespaces.
        fn namespaces() -> [String; 2] {
            ["user", "mnt"].map(|ns| {
                let link = std::fs::read_link(format!("/proc/self/ns/{ns}")).unwrap();
                link.into_os_string().into_string().unwrap()
            })
        }

        /// Stops the test unless its process is one that `confined` started.
        fn check_namespaces() {
            let outside = std::env::var(OUTSIDE).unwrap();
            let outside: Vec<&str> = outside.split(' ').collect();
            let [user, mnt] = namespaces();
            assert!(matches!(outside[..], [u, m] if u != user && m != mnt));
            assert_eq!(std::process::id(), 1);
        }

        /// The folders that a tmpfs of the test's must be over.
        fn covered() -> BTreeSet<PathBuf> {
            let dirs = ["/run", "/dev"].iter().chain(tool::DIRS);
            dirs.filter_map(|d| std::fs::canonicalize(d).ok()).collect()
        }

        /// Stops the test unless nothing of the machine's can be reached.
        fn check() {
            // autorewritten
            check_namespaces();
            let mounts = parse_mountinfo(&read_to_string("/proc/self/mountinfo").unwrap());
            for dir in covered() {
                let m = mount_at(&mounts, &dir).unwrap();
                assert_eq!(Path::new(&m.target), dir);
                assert_eq!((&*m.fstype, &*m.source), ("tmpfs", OURS), "{dir:?}");
            }
            assert_eq!(tree("/dev"), ["null"]);
            assert!(metadata("/dev/null").unwrap().file_type().is_char_device());
            for exe in TOOLS.split(' ').filter_map(tool::which) {
                let script = read_to_string(exe).unwrap();
                assert!([STAND_IN, BROKEN].contains(&&*script));
            }
            let table = read_to_string("/proc/thread-self/mountinfo").unwrap();
            assert_eq!(table, read_to_string(TABLE).unwrap());
        }

        fn set_up() {
            // autorewritten
            check_namespaces();
            dir("/run/real", 0o755);
            for name in ["sh", "mount"] {
                let real = tool::which(name).unwrap();
                std::fs::copy(real, format!("/run/real/{name}")).unwrap();
            }
            for file in ["/run/null", TABLE] {
                write(file, "").unwrap();
            }
            bind("/dev/null", "/run/null");
            bind(TABLE, "/proc/thread-self/mountinfo");
            for dir in covered().iter().filter(|d| *d != Path::new("/run")) {
                tmpfs(dir.to_str().unwrap());
            }
            write("/dev/null", "").unwrap();
            bind("/run/null", "/dev/null");
            tools("");
        }

        fn tmpfs(at: &str) {
            sys::mount(Some(OURS), at, Some("tmpfs"), sys::MS_NOATIME, None).unwrap();
        }

        fn bind(from: &str, to: &str) {
            sys::mount(Some(from), to, None, sys::MS_BIND, None).unwrap();
        }

        fn chmod(path: &str, mode: u32) {
            set_permissions(path, Permissions::from_mode(mode)).unwrap();
        }

        /// The folder PATH, of this MODE from now on.
        fn dir(path: &str, mode: u32) {
            std::fs::create_dir_all(path).unwrap();
            chmod(path, mode);
        }

        /// PATH with a byte that isn't UTF-8 where it has the sign that such
        /// a one is shown as.
        fn raw(path: &str) -> PathBuf {
            let parts: Vec<&[u8]> = path.split('\u{fffd}').map(str::as_bytes).collect();
            OsString::from_vec(parts.join(&b"\xff"[..])).into()
        }

        fn there(path: &str) -> bool {
            raw(path).symlink_metadata().is_ok()
        }

        /// All that is below DIR, by its path there as it is shown, sorted.
        fn tree(dir: &str) -> Vec<String> {
            // autorewritten
            let mut all = Vec::new();
            for entry in std::fs::read_dir(dir).unwrap().map(Result::unwrap) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.file_type().unwrap().is_dir() {
                    let below = tree(&format!("{dir}/{name}"));
                    all.extend(below.iter().map(|b| format!("{name}/{b}")));
                }
                all.push(name);
            }
            all.sort();
            all
        }

        /// From now on there are these tools alone, stand-ins.
        fn tools(names: &str) {
            for name in TOOLS.split(' ') {
                let is_there = names.split(' ').any(|n| n == name);
                tool_is(name, STAND_IN, if is_there { 0o755 } else { 0o644 });
            }
        }

        fn tool_is(name: &str, script: &str, mode: u32) {
            check();
            let path = format!("/usr/bin/{name}");
            write(&path, script).unwrap();
            chmod(&path, mode);
        }

        /// What the system says of its error N.
        fn errno(n: i32) -> Error {
            Error::from_raw_os_error(n)
        }

        /// What is said of the tool NAME when it is `BROKEN`.
        fn broken(name: &str) -> String {
            let exe = tool::which(name).unwrap();
            let exe = exe.display();
            format!("failed: {exe}: {exe} couldn't be started: {}", errno(2))
        }

        /// What SWEEP said and what it asked of the tools, whose ANSWERS are
        /// the branches of a shell's `case` on `NAME|ARGUMENT...`.
        fn checked(answers: &str, sweep: impl FnOnce() -> Swept) -> [Vec<String>; 2] {
            // autorewritten
            let answers = format!("{DOES}case $call in\n{answers}\nesac\n");
            write("/run/answers", answers).unwrap();
            write("/run/asked", "").unwrap();
            check();
            let s = sweep();
            let lists = [
                ("removed", s.removed),
                ("failed", s.failed),
                ("left", s.left),
            ];
            let maps = [("btrfs_live", s.btrfs_live), ("zfs_live", s.zfs_live)];
            let mut said = Vec::new();
            for (what, list) in lists {
                said.extend(list.iter().map(|line| format!("{what}: {line}")));
            }
            for (what, map) in maps {
                said.extend(map.iter().map(|(k, why)| format!("{what}: {k}: {why}")));
            }
            let asked = read_to_string("/run/asked").unwrap();
            [said, asked.lines().map(str::to_string).collect()]
        }

        fn sweep(answers: &str) -> [Vec<String>; 2] {
            checked(answers, code::sweep)
        }

        /// `holt_snapshots`, with something said before it.
        fn holt_snapshots(answers: &str) -> [Vec<String>; 2] {
            let mut s = Swept::default();
            s.removed.push("before".into());
            s.failed.push("before".into());
            checked(answers, || {
                code::holt_snapshots(&mut s);
                s
            })
        }

        /// The sweep, so answered, says SAID and asks ASKED.
        #[track_caller]
        fn sweeps(answers: &str, said: &[&str], asked: &[&str]) {
            let [s, a] = sweep(answers);
            assert_eq!(s, said);
            assert_eq!(a, asked);
        }

        #[test]
        fn nothing_to_sweep() {
            // autorewritten
            confined(|| {
                sweeps("", &[], &[]);
                tools(TOOLS);
                sweeps("", &[], &[ZFS, DM, LOOPS, LVS]);
                assert!(!there("/run/bko-backup"));
                // With no btrfs mounted, what is there isn't touched.
                dir(TOPS, 0o700);
                sweeps("", &[], &[ZFS, DM, LOOPS, LVS]);
                assert!(there(TOPS));
            });
        }

        /// A leftover of each kind.
        #[test]
        fn order() {
            // autorewritten
            confined(|| {
                tools(TOOLS);
                dir("/run/bko-holt", 0o700);
                write("/run/bko-holt/bko-holt-4194305-xfs.cow", "").unwrap();
                btrfs_on(&["/dev/a".into()]);
                let held = top("a", &[(SNAPS, Dir(0o700)), (RUN, Dir(0o700))]);
                let answers = r"
                    'zfs|list|'*) printf 'tank/my data@bko-backup-20261216-101500\ntank@mine\n' ;;
                    'dmsetup|info|'*) printf 'bko-holt-4194305-xfs|0\nbko-holt-1-xfs|0\n' ;;
                    'dmsetup|table|'*) echo '0 8 snapshot 253:0 7:7 N 8' ;;
                    'losetup|-n|'*) echo '/dev/loop7 /run/bko-holt/bko-holt-4194305-xfs.cow' ;;
                    'losetup|-d|'*) echo /run/bko-holt/* >>/run/asked ;;
                    'lvs|'*) echo '  vg|bko-backup-20261216-101500.0|bko-backup|root' ;;
                    'lvremove|'*) echo /run/bko-holt/* >>/run/asked ;;
                    'mount|'*) top ;;";
                sweeps(
                    answers,
                    &[
                        "removed: ZFS snapshot tank/my data@bko-backup-20261216-101500",
                        "removed: device-mapper snapshot bko-holt-4194305-xfs (a killed bko-holt ro-mount's)",
                        "removed: loop device /dev/loop7 (a killed bko-holt ro-mount's)",
                        "removed: /run/bko-holt/bko-holt-4194305-xfs.cow (a killed bko-holt ro-mount's)",
                        "removed: LVM snapshot vg/bko-backup-20261216-101500.0",
                        "removed: /.bko-backup-snap on /dev/a",
                    ],
                    &[
                        ZFS,
                        "zfs|destroy|tank/my data@bko-backup-20261216-101500",
                        DM,
                        "dmsetup|table|bko-holt-4194305-xfs",
                        "dmsetup|remove|bko-holt-4194305-xfs",
                        LOOPS,
                        "losetup|-d|/dev/loop7",
                        "/run/bko-holt/bko-holt-4194305-xfs.cow",
                        LVS,
                        "lvremove|-y|vg/bko-backup-20261216-101500.0",
                        "/run/bko-holt/*",
                        &mount_call("/dev/a", 0),
                    ],
                );
                assert!(held.tree().is_empty());
            });
        }

        #[test]
        fn zfs() {
            // autorewritten
            confined(|| {
                // It lists nothing, or fails: then what it lists isn't gone by.
                tools("zfs lvs");
                let snap = "echo tank@bko-backup-20261216-101500;";
                let none = "echo 'no datasets available' >&2; exit 1";
                for (does, said) in [
                    (none, None),
                    (&format!("{snap} {none}"), None),
                    ("echo oops >&2; exit 1", None),
                    ("echo ' '; echo oops >&2; exit 1", None),
                    (
                        &format!("{snap} echo oops >&2; exit 2"),
                        Some("failed: `zfs list -t snapshot` exited 2: oops"),
                    ),
                ] {
                    let answers = format!("'zfs|list|'*) {does} ;;");
                    sweeps(&answers, said.as_slice(), &[ZFS, LVS]);
                }

                // One that stays doesn't keep the next.
                let answers = "
                    'zfs|list|'*) for ds in tank/a tank/b pool tank/c tank/d tank/e tank/f tank/g; do
                        echo $ds@bko-backup-20261216-101500
                    done ;;
                    *'|tank/a@'* | *'|tank/b@'* | *'|pool@'*)
                        echo 'cannot destroy: dataset is busy' >&2; exit 1 ;;
                    *'|tank/c@'*) echo busy; echo denied >&2; exit 3 ;;
                    *'|tank/d@'*) echo 'busy, but done' >&2 ;;
                    *'|tank/e@'*) breaks ;;";
                let [said, asked] = sweep(answers);
                let left = |ds: &str, pool: &str| {
                    format!(
                        "left: ZFS snapshot {ds}@bko-backup-20261216-101500 is busy (something holds it, as a process in its .zfs/snapshot folder does): left; the pool {pool} is read live until it is gone"
                    )
                };
                let want = [
                    "removed: ZFS snapshot tank/d@bko-backup-20261216-101500",
                    "removed: ZFS snapshot tank/e@bko-backup-20261216-101500",
                    "failed: `zfs destroy tank/c@bko-backup-20261216-101500` exited 3: denied",
                    &broken("zfs"),
                    &broken("zfs"),
                    &left("tank/a", "tank"),
                    &left("tank/b", "tank"),
                    &left("pool", "pool"),
                    "zfs_live: pool: a run's leftover snapshot pool@bko-backup-20261216-101500 is busy and couldn't be destroyed",
                    "zfs_live: tank: a run's leftover snapshot tank/a@bko-backup-20261216-101500 is busy and couldn't be destroyed",
                ];
                assert_eq!(said, want);
                let destroyed = ["tank/a", "tank/b", "pool", "tank/c", "tank/d", "tank/e"]
                    .map(|ds| format!("zfs|destroy|{ds}@bko-backup-20261216-101500"));
                assert_eq!(asked[1..7], destroyed);
                assert_eq!(asked[7..], [LVS]);
                sweeps("", &[&broken("zfs")], &[LVS]);
            });
        }

        /// A snapshot is busy where zfs's words are that, not where a name in
        /// them is.
        #[test]
        fn a_zfs_snapshot_is_busy_by_zfss_own_words() {
            confined(|| {
                tools("zfs lvs");
                let [said, _] = sweep(
                    r#"
                    'zfs|list|'*) for ds in tank/busybox tank/base 'a/x: dataset is busy' b/held c/held; do
                        echo "$ds@bko-backup-20261216-101500"
                    done ;;
                    *'|tank/base@'*) echo "cannot destroy 'tank/base@s': snapshot has dependent clones
use '-R' to destroy the following datasets:
tank/busy
tank/y: dataset is busy" >&2; exit 1 ;;
                    *'|b/held@'*) echo 'cannot destroy snapshot b/held@s: dataset is busy' >&2; exit 1 ;;
                    *'|c/held@'*) echo "cannot destroy 'c/held@s': pool or dataset is busy" >&2; exit 1 ;;
                    'zfs|destroy|tank/busybox@'*) echo 'cannot destroy snapshot tank/busybox@s: permission denied' >&2; exit 1 ;;
                    'zfs|destroy|'*) echo 'cannot destroy snapshot a/x: dataset is busy@s: permission denied' >&2; exit 1 ;;"#,
                );
                let failed = |ds: &str, why: &str| {
                    format!("failed: `zfs destroy {ds}@bko-backup-20261216-101500` exited 1: {why}")
                };
                let left = |ds: &str, pool: &str| {
                    format!(
                        "left: ZFS snapshot {ds}@bko-backup-20261216-101500 is busy (something holds it, as a process in its .zfs/snapshot folder does): left; the pool {pool} is read live until it is gone"
                    )
                };
                let live = |ds: &str, pool: &str| {
                    format!(
                        "zfs_live: {pool}: a run's leftover snapshot {ds}@bko-backup-20261216-101500 is busy and couldn't be destroyed"
                    )
                };
                let want = [
                    failed(
                        "tank/busybox",
                        "cannot destroy snapshot tank/busybox@s: permission denied",
                    ),
                    // (The last three lines of it.)
                    failed(
                        "tank/base",
                        "use '-R' to destroy the following datasets: / tank/busy / tank/y: dataset is busy",
                    ),
                    failed(
                        "a/x: dataset is busy",
                        "cannot destroy snapshot a/x: dataset is busy@s: permission denied",
                    ),
                    left("b/held", "b"),
                    left("c/held", "c"),
                    live("b/held", "b"),
                    live("c/held", "c"),
                ];
                assert_eq!(said, want);
            });
        }

        #[test]
        fn lvm() {
            // autorewritten
            confined(|| {
                tools("lvs lvremove");
                let list = "for n in 0 1; do echo \"vg|bko-backup-20261216-101500.$n|bko-backup|root\"; done";
                sweeps(
                    &format!("'lvs|'*) {list} ;;\n*.0) echo why >&2; exit 5 ;;"),
                    &[
                        "removed: LVM snapshot vg/bko-backup-20261216-101500.1",
                        "failed: `lvremove -y vg/bko-backup-20261216-101500.0` exited 5: why",
                    ],
                    &[
                        LVS,
                        "lvremove|-y|vg/bko-backup-20261216-101500.0",
                        "lvremove|-y|vg/bko-backup-20261216-101500.1",
                    ],
                );
                // What a failed list says isn't gone by.
                let answers = format!("'lvs|'*) {list}; echo oops >&2; exit 5 ;;");
                sweeps(&answers, &["failed: `lvs` exited 5: oops"], &[LVS]);
                tools("lvs");
                let none = "failed: lvremove isn't installed (in /usr/sbin:/usr/bin:/sbin:/bin)";
                sweeps(&format!("*) {list} ;;"), &[none; 2], &[LVS]);
                tool_is("lvs", BROKEN, 0o755);
                sweeps("", &[&broken("lvs")], &[]);
            });
        }

        #[test]
        fn throwaway_devices() {
            // autorewritten
            confined(|| {
                tools("dmsetup losetup zfs lvs");
                let list =
                    "for t in linear fails held last; do echo \"bko-holt-4194305-$t|0\"; done
                    echo 'bko-holt-4194305-open|1'";
                let answers = format!(
                    r"
                    'dmsetup|info|'*) {list} ;;
                    'dmsetup|table|'*-linear) echo '0 8 linear 8:1 0' ;;
                    'dmsetup|table|'*-fails) echo '0 8 snapshot a'; exit 1 ;;
                    'dmsetup|table|'*) echo '0 8 snapshot a' ;;
                    'dmsetup|remove|'*-held) echo why >&2; exit 1 ;;"
                );
                let [said, asked] = holt_snapshots(&answers);
                let want = [
                    "removed: before",
                    "removed: device-mapper snapshot bko-holt-4194305-last (a killed bko-holt ro-mount's)",
                    "failed: before",
                    "failed: `dmsetup remove bko-holt-4194305-held` exited 1: why",
                ];
                assert_eq!(said, want);
                let want = [
                    DM,
                    "dmsetup|table|bko-holt-4194305-linear",
                    "dmsetup|table|bko-holt-4194305-fails",
                    "dmsetup|table|bko-holt-4194305-held",
                    "dmsetup|remove|bko-holt-4194305-held",
                    "dmsetup|table|bko-holt-4194305-last",
                    "dmsetup|remove|bko-holt-4194305-last",
                    LOOPS,
                ];
                assert_eq!(asked, want);

                // A list that failed: nothing said, and the loop devices next.
                let answers = format!("'dmsetup|'*) {list}; exit 1 ;;");
                sweeps(&answers, &[], &[ZFS, DM, LOOPS, LVS]);
                tools("dmsetup");
                let answers = "
                    'dmsetup|info|'*) echo 'bko-holt-4194305-x|0' ;;
                    *) echo '0 8 snapshot a'; breaks ;;";
                let asked = [DM, "dmsetup|table|bko-holt-4194305-x"];
                sweeps(answers, &[&broken("dmsetup")], &asked);
                sweeps("", &[], &[]);
            });
        }

        #[test]
        fn throwaway_loops() {
            // autorewritten
            confined(|| {
                tools("losetup");
                // What it lists counts, however it ends.
                let answers = "
                    'losetup|-n|'*) for n in 1 2 3 4; do
                        echo /dev/loop$n /run/bko-holt/bko-holt-4194305-$n.cow '(deleted)'
                    done
                    echo /dev/loop5 /run/bko-holt/bko-holt-1-x.cow
                    exit 1 ;;
                    *loop1) echo held >&2; exit 1 ;;
                    *loop3) breaks ;;";
                sweeps(
                    answers,
                    &[
                        "removed: loop device /dev/loop2 (a killed bko-holt ro-mount's)",
                        "removed: loop device /dev/loop3 (a killed bko-holt ro-mount's)",
                        "failed: `losetup -d /dev/loop1` exited 1: held",
                        &broken("losetup"),
                    ],
                    &[
                        LOOPS,
                        "losetup|-d|/dev/loop1",
                        "losetup|-d|/dev/loop2",
                        "losetup|-d|/dev/loop3",
                    ],
                );
                sweeps("", &[], &[]);
            });
        }

        #[test]
        fn throwaway_files() {
            // autorewritten
            confined(|| {
                dir("/run/bko-holt", 0o700);
                let path = |name: &str| format!("/run/bko-holt/bko-holt-{name}.cow");
                let gone = ["4194305-a", "4194305-b c", "4194305-\u{fffd}"].map(path);
                let [held, folder, link] =
                    ["4194305-held", "4194305-dir", "4194305-link"].map(path);
                let mut stay = vec![
                    path("1-a"),
                    path("4194305-"),
                    "/run/bko-holt/bko-holt-4194305-a".into(),
                    "/run/bko-holt/bko-holt-4194305-a.cow.x".into(),
                    "/run/bko-holt/my-bko-holt-4194305-a.cow".into(),
                    "/run/bko-holt/x.cow".into(),
                    held.clone(),
                ];
                for file in stay.iter().chain(&gone) {
                    write(raw(file), "").unwrap();
                }
                bind(TABLE, &held);
                dir(&folder, 0o700);
                symlink(TABLE, &link).unwrap();
                stay.extend([folder, link]);
                let [mut said, _] = sweep("");
                said.sort();
                // Another mount is on that one.
                let mut want = vec![format!("failed: {held}: {}", errno(16))];
                want.extend(
                    gone.each_ref()
                        .map(|file| format!("removed: {file} (a killed bko-holt ro-mount's)")),
                );
                assert_eq!(said, want);
                assert!(stay.iter().all(|path| there(path)));
                assert!(!gone.iter().any(|path| there(path)));
            });
        }

        // ---- btrfs ----

        const SNAPS: &str = ".bko-backup-snap";
        const RUN: &str = ".bko-backup-snap/20261216-101500";
        const RUN_2: &str = ".bko-backup-snap/20261216-101500-2";

        /// A folder of /proc that is another user's: nobody's, or the
        /// machine's root's, who is root here when the tests are root's.
        const THEIRS: &str = "/proc/tty";

        fn is_theirs() -> bool {
            metadata(THEIRS).unwrap().uid() != 0
        }

        /// The mount table is a btrfs on each of SOURCES.
        fn btrfs_on(sources: &[String]) {
            let line = |(n, source)| format!("36 1 0:{n} / /mnt rw - btrfs {source} rw\n");
            let table: String = sources.iter().enumerate().map(line).collect();
            write(TABLE, table).unwrap();
        }

        /// How the top level of SOURCE is asked for, the Nth.
        fn mount_call(source: &str, n: usize) -> String {
            format!(
                "mount|-t|btrfs|-o|ro,subvolid=5,nodev,nosuid,noexec,noatime|--|{source}|{TOPS}/{n}"
            )
        }

        /// What is at a path in a top level.
        enum Is<'a> {
            Dir(u32),
            Empty,
            Link(&'a str),
            /// A folder with this one bound over it.
            Bound(&'a str),
        }
        use Is::{Bound, Dir, Empty, Link};

        /// A top level, held open: only a lazy unmount takes it away, and it
        /// can be looked at afterwards.
        struct Top(File);

        /// The top level of /dev/NAME, a tmpfs that HOLDS these, mounted as
        /// the sweep asks for it, that the stand-in mount puts in place.
        fn top(name: &str, holds: &[(&str, Is<'_>)]) -> Top {
            // autorewritten
            let at = format!("/run/tops/{name}");
            dir(&at, 0o755);
            tmpfs(&at);
            chmod(&at, 0o755);
            for (path, is) in holds {
                let path = format!("{at}/{path}");
                match is {
                    Dir(mode) => dir(&path, *mode),
                    Empty => write(raw(&path), "").unwrap(),
                    Link(to) => symlink(to, path).unwrap(),
                    Bound(from) => {
                        dir(&path, 0o755);
                        bind(from, &path);
                    }
                }
            }
            let flags = sys::MS_RDONLY | sys::MS_NOSUID | sys::MS_NODEV | sys::MS_NOEXEC;
            let flags = flags | sys::MS_REMOUNT | sys::MS_BIND;
            sys::mount(None, &at, None, flags, None).unwrap();
            Top(File::open(at).unwrap())
        }

        impl Top {
            fn path(&self) -> String {
                format!("/proc/self/fd/{}", self.0.as_raw_fd())
            }

            fn tree(&self) -> Vec<String> {
                tree(&self.path())
            }

            fn was_made_writable(&self) -> bool {
                std::fs::create_dir(format!("{}/new", self.path())).is_ok()
            }
        }

        /// What is said, sorted, of the `top`s for the devices NAMES.
        fn sweep_tops(names: &[impl std::fmt::Display]) -> Vec<String> {
            tools("mount");
            let sources: Vec<String> = names.iter().map(|n| format!("/dev/{n}")).collect();
            btrfs_on(&sources);
            let [mut said, asked] = sweep("*) top ;;");
            assert_eq!(asked.len(), names.len());
            assert_tidy();
            said.sort();
            said
        }

        /// Nothing is mounted where the sweep did, and its folder is gone.
        #[track_caller]
        fn assert_tidy() {
            let mounts = read_to_string("/proc/self/mountinfo").unwrap();
            assert!(!mounts.contains(" /run/bko-backup"), "{mounts}");
            assert_eq!(tree("/run/bko-backup"), [""; 0]);
            assert_eq!(metadata("/run/bko-backup").unwrap().mode() & 0o7777, 0o700);
        }

        /// Each file system once, how and where; and on after one that fails.
        #[test]
        fn mounts() {
            // autorewritten
            confined(|| {
                tools("mount");
                // 0:30 and 0:31 are seen first where they don't count.
                let table = r"36 1 8:1 / / rw - ext4 /dev/ext4 rw
36 1 0:30 / /run/bko-backup/t rw - btrfs /dev/own rw
36 1 0:31 / /a rw - btrfs nothing rw
36 1 0:32 / /b rw - btrfs /mnt/dev/x rw
36 1 0:33 / /run/bko-backup2 rw - btrfs /dev/a rw
36 1 0:33 / /home rw - btrfs /dev/a2 rw
36 1 0:30 / /d rw - btrfs /dev/fails rw
36 1 0:31 / /e rw - btrfs /dev/my\040disk rw
36 1 0:33 / /f rw - btrfs /dev/a rw
36 1 0:34 / /g rw - btrfs /dev/b rw
";
                write(TABLE, table).unwrap();
                let _held = ["a", "my disk", "b"].map(|name| top(name, &[]));
                let fails = mount_call("/dev/fails", 1);
                let failed = format!("failed: `{}` exited 32: why", fails.replace('|', " "));
                let asked = [
                    &mount_call("/dev/a", 0),
                    &*fails,
                    &mount_call("/dev/my disk", 2),
                    &mount_call("/dev/b", 3),
                ];
                let answers = "*'|/dev/fails|'*) echo why >&2; exit 32 ;;\n*) top ;;";
                sweeps(answers, &[&failed], &asked);
                assert_tidy();
                tool_is("mount", BROKEN, 0o755);
                sweeps("", &[&*broken("mount"); 4], &[]);
                assert_tidy();
            });
        }

        /// Nothing is mounted in a folder that others could be in.
        #[test]
        fn private_folders() {
            // autorewritten
            confined(|| {
                tools("mount");
                btrfs_on(&["/dev/a", "/dev/b"].map(String::from));
                let _held = ["a", "b"].map(|name| top(name, &[]));
                let second = format!("{TOPS}/1");
                let isnt = |dir: &str, uid: u32, mode: u32| {
                    format!(
                        "{dir} isn't a folder of root's closed to others (owner {uid}, mode {mode:o})"
                    )
                };
                let both = |why: &str| {
                    let said = [TOP, &second].map(|at| format!("failed: {at}: {why}"));
                    sweeps("*) top ;;", &[&said[0], &said[1]], &[]);
                };
                // The folder they are both in; how open that one's own is isn't
                // looked at.
                dir("/run/bko-backup", 0o755);
                for mode in [0o755, 0o710, 0o701, 0o1720] {
                    dir(TOPS, mode);
                    both(&isnt(TOPS, 0, mode));
                }
                std::fs::remove_dir_all(TOPS).unwrap();
                dir("/run/elsewhere", 0o700);
                symlink("/run/elsewhere", TOPS).unwrap();
                both(&isnt(TOPS, 0, 0o777));
                std::fs::remove_file(TOPS).unwrap();
                write(TOPS, "").unwrap();
                both(&errno(20).to_string());
                std::fs::remove_file(TOPS).unwrap();

                // Its own is looked at first; when that alone is open, the other
                // has its turn.
                dir(TOP, 0o750);
                chmod(TOPS, 0o755);
                let first = format!("failed: {TOP}: {}", isnt(TOP, 0, 0o750));
                let other = format!("failed: {second}: {}", isnt(TOPS, 0, 0o755));
                sweeps("*) top ;;", &[&first, &other], &[]);
                chmod(TOPS, 0o700);
                std::fs::remove_dir(&second).unwrap();
                sweeps("*) top ;;", &[&first], &[&mount_call("/dev/b", 1)]);
                assert_eq!(tree(TOPS), ["0"]);
                if is_theirs() {
                    // Closed, but another user's.
                    let theirs = "/proc/tty/driver";
                    let m = metadata(theirs).unwrap();
                    assert_eq!(m.mode() & 0o7777, 0o500);
                    bind(theirs, TOP);
                    btrfs_on(&["/dev/a".into()]);
                    let said = format!("failed: {TOP}: {}", isnt(TOP, m.uid(), 0o500));
                    sweeps("*) top ;;", &[&said], &[]);
                    sys::umount2(TOP, sys::MNT_DETACH).unwrap();
                }
                // One that was there does when it is private.
                chmod(TOP, 0o700);
                btrfs_on(&["/dev/a".into()]);
                sweeps("*) top ;;", &[], &[&mount_call("/dev/a", 0)]);
                chmod("/run/bko-backup", 0o700);
                assert_tidy();
            });
        }

        /// mount says that it did, and there is no mount, or another.
        #[test]
        fn not_mounted() {
            // autorewritten
            confined(|| {
                tools("mount");
                btrfs_on(&["/dev/a".into()]);
                let asked = mount_call("/dev/a", 0);
                let not_mounted = format!("failed: {TOP}: {}", errno(22));
                sweeps("", &[&not_mounted], &[&asked]);
                assert_tidy();

                // It can't be made writable then, and all that is there stays.
                let run = format!("{TOP}/{RUN}");
                for at in [&*run, &format!("{TOP}/{SNAPS}"), TOP, TOPS] {
                    dir(at, 0o700);
                }
                let not_writable = format!(
                    "failed: /dev/a: its top level can't be made writable to sweep it: {}",
                    errno(22)
                );
                sweeps("", &[&not_writable, &not_mounted], &[&asked]);
                // Nor is it looked at when mount fails.
                let failed = format!("failed: `{}` exited 32", asked.replace('|', " "));
                sweeps("*) exit 32 ;;", &[&failed], &[&asked]);
                assert!(there(&run));

                // The folder has become a link: it isn't followed.
                dir("/run/links", 0o700);
                tmpfs("/run/links");
                symlink(format!("/run/elsewhere/{SNAPS}"), "/run/links/0").unwrap();
                dir(&format!("/run/elsewhere/{RUN}"), 0o700);
                let a_link = format!("failed: /dev/a: its top level: {}", errno(20));
                let answers = format!("*) move /run/links {TOPS} ;;");
                sweeps(&answers, &[&a_link, &not_mounted], &[&asked]);
                assert!(there(&format!("/run/elsewhere/{RUN}")));
            });
        }

        /// What is a run's goes, and nothing else.
        #[test]
        fn runs_folders() {
            // autorewritten
            confined(|| {
                // A tmpfs of its own counts its inodes from 1 on; that of a
                // kernel before 5.9 doesn't.
                dir("/run/inodes", 0o755);
                tmpfs("/run/inodes");
                let subvolume = (0..300).find_map(|n| {
                    let at = format!("/run/inodes/{n}");
                    dir(&at, 0o755);
                    (metadata(&at).unwrap().ino() == 256).then_some(at)
                });
                let Some(subvolume) = &subvolume else {
                    return eprintln!("not tested: no folder has inode number 256");
                };
                dir("/run/elsewhere", 0o755);

                let runs = || [(SNAPS, Dir(0o755)), (RUN, Dir(0o755)), (RUN_2, Dir(0o700))];
                let empty = top("empty", &runs());
                let none = top("none", &[("20261216-101500", Dir(0o755))]);
                let theirs = if is_theirs() { Bound(THEIRS) } else { Empty };
                let mixed = [
                    (".bko-backup-snap", Dir(0o755)),
                    (".bko-backup-snap/.hidden", Empty),
                    (".bko-backup-snap/20261216-101500", Dir(0o755)),
                    (".bko-backup-snap/20261216-101500-2", Dir(0o755)),
                    (".bko-backup-snap/20261216-101500-2/257", Dir(0o755)),
                    (".bko-backup-snap/20261216-101500/+256", Bound(subvolume)),
                    (".bko-backup-snap/20261216-101500/.hidden", Empty),
                    (".bko-backup-snap/20261216-101500/256", Bound(subvolume)),
                    (".bko-backup-snap/20261216-101500/256x", Bound(subvolume)),
                    (".bko-backup-snap/20261216-101500/258", Empty),
                    (".bko-backup-snap/20261216-101500/259", Link(subvolume)),
                    (".bko-backup-snap/20261216-101500/x256", Bound(subvolume)),
                    (".bko-backup-snap/20261216-101500/\u{fffd}", Empty),
                    (".bko-backup-snap/20261216-101501", Dir(0o775)),
                    (".bko-backup-snap/20261216-101502", Dir(0o757)),
                    (".bko-backup-snap/20261216-101503", Empty),
                    (".bko-backup-snap/20261216-101504", Link("/run/elsewhere")),
                    (".bko-backup-snap/20261216-101505", theirs),
                    (".bko-backup-snap/mine", Dir(0o755)),
                    (".bko-backup-snap/\u{fffd}", Empty),
                ];
                let held = top("mixed", &mixed);
                // The file system itself is read-only, and stays so.
                let whole = top("whole", &runs());
                let read_only = sys::MS_REMOUNT | sys::MS_RDONLY;
                sys::mount(Some(OURS), "/run/tops/whole", None, read_only, None).unwrap();

                let mut want = vec!["removed: /.bko-backup-snap on /dev/empty".to_string()];
                let runs_own = [SNAPS, RUN, RUN_2];
                for (path, _) in mixed.iter().filter(|(path, _)| !runs_own.contains(path)) {
                    want.push(if path.ends_with("/256") {
                        let why = errno(25);
                        format!("failed: /dev/mixed: /{path} can't be deleted: {why}")
                    } else if path.matches('/').count() == 2 {
                        format!("failed: /dev/mixed: /{path} isn't a run's snapshot: left alone")
                    } else {
                        format!(
                            "left: /dev/mixed: /{path} isn't a run's (a folder of root's alone): left alone"
                        )
                    });
                }
                want.sort();
                assert_eq!(sweep_tops(&["empty", "none", "mixed", "whole"]), want);
                assert_eq!(empty.tree(), [""; 0]);
                assert_eq!(none.tree(), ["20261216-101500"]);
                assert!(!none.was_made_writable());
                assert_eq!(held.tree(), mixed.map(|(path, _)| path));
                assert_eq!(whole.tree(), runs().map(|(path, _)| path));
            });
        }

        /// What other users could have made: the file system is read live, by
        /// its UUID, which a tmpfs has none of.
        #[test]
        fn others() {
            // autorewritten
            confined(|| {
                dir(&format!("/run/elsewhere/{RUN}"), 0o755);
                let elsewhere = format!("/run/elsewhere/{SNAPS}");
                let not_a_dir = &*format!(
                    "its /.bko-backup-snap isn't a directory ({}), so not a run's",
                    errno(20)
                );
                let not_alone = "its /.bko-backup-snap isn't root's alone (owned by root, not writable by group or others), so not a run's";
                let open = |uid: u32, mode: u32| {
                    format!(
                        "its top level's root directory is open to other users (owner {uid}, mode {mode:o}): the run's /.bko-backup-snap there could be changed by them"
                    )
                };
                let m = metadata(THEIRS).unwrap();
                // The root, the runs' folder in it, and why it is read live.
                let mut cases = vec![
                    (Dir(0o755), Empty, vec![not_a_dir.to_string()]),
                    (Dir(0o755), Link(&elsewhere), vec![not_a_dir.into()]),
                    (Dir(0o755), Dir(0o775), vec![not_alone.into()]),
                    (Dir(0o755), Dir(0o757), vec![not_alone.into()]),
                    (
                        Dir(0o1777),
                        Dir(0o777),
                        vec![open(0, 0o1777), not_alone.into()],
                    ),
                    // Its leftovers go all the same.
                    (Dir(0o775), Dir(0o755), vec![open(0, 0o775)]),
                ];
                let goes = cases.len() - 1;
                if is_theirs() {
                    cases.push((Dir(0o755), Bound(THEIRS), vec![not_alone.into()]));
                    cases.push((Bound(THEIRS), Empty, vec![open(m.uid(), m.mode() & 0o7777)]));
                }
                let mut want = vec![format!("removed: /.bko-backup-snap on /dev/{goes}")];
                let mut held = Vec::new();
                for (n, (root, snaps, whys)) in cases.into_iter().enumerate() {
                    for why in whys {
                        want.push(format!("failed: /dev/{n}: its UUID couldn't be read"));
                        want.push(format!("left: /dev/{n}: {why}: left alone; read live"));
                    }
                    held.push(top(&n.to_string(), &[(SNAPS, snaps), ("", root)]));
                }
                want.sort();
                let names: Vec<String> = (0..held.len()).map(|n| n.to_string()).collect();
                assert_eq!(sweep_tops(&names), want);
                for (n, top) in held.iter().enumerate() {
                    assert_eq!(top.was_made_writable(), n == goes, "{n}");
                }
                assert!(held[goes].tree().iter().eq(["new"]));
                assert!(there(&format!("/run/elsewhere/{RUN}")));
            });
        }

        /// What the top level is mounted with once it is made writable.  It
        /// is seen only while it is swept, so there is much to go through; and
        /// it is swept again when it wasn't seen.
        #[test]
        fn options() {
            // autorewritten
            confined(|| {
                let names: Vec<String> = (0..2000).map(|n| format!("{SNAPS}/{n}")).collect();
                let mut holds = vec![(SNAPS, Dir(0o755))];
                holds.extend(names.iter().map(|name| (&**name, Empty)));
                let read_only = "ro,nosuid,nodev,noexec,noatime";
                let seen = (0..50).find_map(|_| {
                    let _held = top("a", &holds);
                    // Closed once it is swept, or the test has failed.
                    let (sweeping, swept) = std::sync::mpsc::channel::<()>();
                    let look = move || {
                        while swept.try_recv() == Err(TryRecvError::Empty) {
                            let mounts = read_to_string("/proc/self/mountinfo").unwrap();
                            let seen = parse_mountinfo(&mounts)
                                .into_iter()
                                .find(|m| m.target == TOP && m.options != read_only);
                            if seen.is_some() {
                                return seen;
                            }
                        }
                        None
                    };
                    let looking = std::thread::spawn(look);
                    assert_eq!(sweep_tops(&["a"]).len(), names.len());
                    drop(sweeping);
                    looking.join().unwrap()
                });
                assert_eq!(seen.unwrap().options, "rw,nosuid,nodev,noexec,noatime");
            });
        }
    }
}
