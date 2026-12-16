//! Leftovers of a killed run (docs/design/bko-backup.md, Run step 1):
//! snapshots a run made and didn't remove (SIGKILL, a power cut), found by
//! their names and removed before anything else is made, each said and
//! logged.  The names are this module's (BB8 makes them with `snap_name`):
//!
//! - ZFS: `DS@bko-backup-<stamp>` (`zfs destroy`, never `-r`);
//! - LVM: an LV named `bko-backup-<stamp>`, tagged `bko-backup`, a snapshot
//!   (it has an origin) (`lvremove -y`);
//! - btrfs: `/.bko-backup-snap/<stamp>/<subvolid>` at a file system's top
//!   level (subvolid 5, mounted read-only in the namespace for the sweep,
//!   writable only where there is something to sweep), each a
//!   subvolume (`btrfs subvolume delete`), then the empty folders.
//!
//! `<stamp>` is a run's (`store::log_stamp`, `YYYYMMDD-HHMMSS`, maybe
//! `-N`); a name that isn't exactly so is never touched, so nothing the
//! user made is.  The mounts `bko-holt ro-mount` makes for a hint go with
//! the namespace, and their device-mapper snapshots are removed by the
//! kernel when the last user goes (deferred remove): nothing to sweep.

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

/// The run's ZFS snapshots in `zfs list -H -t snapshot -o name`'s OUT.
pub fn zfs_leftovers(out: &str) -> Vec<String> {
    out.lines()
        .map(str::trim)
        .filter(|l| {
            l.split_once('@')
                .is_some_and(|(ds, snap)| !ds.is_empty() && !ds.contains('@') && is_ours(snap))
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

/// The run's LVs (`VG/LV`) in OUT, `lvs LVS_ARGS`'s.
pub fn lv_leftovers(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.trim().split('|').map(str::trim).collect();
            let [vg, lv, tags, origin] = f.as_slice() else {
                return None;
            };
            (!vg.is_empty()
                && is_ours(lv)
                && tags.split(',').any(|t| t == LV_TAG)
                && !origin.is_empty())
            .then(|| format!("{vg}/{lv}"))
        })
        .collect()
}

/// What a sweep did, each line said and logged; and what it couldn't.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Swept {
    pub removed: Vec<String>,
    pub failed: Vec<String>,
}

#[cfg(target_os = "linux")]
pub use linux::sweep;

#[cfg(target_os = "linux")]
mod linux {
    use super::{BTRFS_DIR, LVS_ARGS, Swept, lv_leftovers, zfs_leftovers};
    use crate::ns::sys;
    use crate::store::is_log_name;
    use crate::tool;
    use std::collections::BTreeSet;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;
    use std::time::Duration;

    const T: Duration = Duration::from_secs(300);

    /// Removes every leftover, in this process's namespace (call
    /// `ns::enter` first: the btrfs top levels are mounted there, under
    /// `/run/bko-backup/sweep`).
    pub fn sweep() -> Swept {
        let mut s = Swept::default();
        zfs(&mut s);
        lvm(&mut s);
        btrfs(&mut s);
        s
    }

    fn zfs(s: &mut Swept) {
        if tool::which("zfs").is_none() {
            return;
        }
        let out = match tool::system("zfs", &["list", "-H", "-t", "snapshot", "-o", "name"], T) {
            Ok(o) if o.ok() => o,
            Ok(o) => {
                // No pool imported: nothing to sweep.
                if !o.stderr.contains("no datasets available") && !o.stdout.trim().is_empty() {
                    s.failed.push(o.why("zfs list -t snapshot"));
                }
                return;
            }
            Err(e) => return s.failed.push(e),
        };
        for snap in zfs_leftovers(&out.stdout) {
            match tool::system("zfs", &["destroy", &snap], T) {
                Ok(o) if o.ok() => s.removed.push(format!("ZFS snapshot {snap}")),
                Ok(o) => s.failed.push(o.why(&format!("zfs destroy {snap}"))),
                Err(e) => s.failed.push(e),
            }
        }
    }

    fn lvm(s: &mut Swept) {
        if tool::which("lvs").is_none() {
            return;
        }
        let out = match tool::system("lvs", LVS_ARGS, T) {
            Ok(o) if o.ok() => o,
            Ok(o) => return s.failed.push(o.why("lvs")),
            Err(e) => return s.failed.push(e),
        };
        for lv in lv_leftovers(&out.stdout) {
            match tool::system("lvremove", &["-y", &lv], T) {
                Ok(o) if o.ok() => s.removed.push(format!("LVM snapshot {lv}")),
                Ok(o) => s.failed.push(o.why(&format!("lvremove -y {lv}"))),
                Err(e) => s.failed.push(e),
            }
        }
    }

    /// Each btrfs file system the namespace has mounted, once: its
    /// top level mounted, its leftovers deleted, unmounted.
    fn btrfs(s: &mut Swept) {
        let Ok(info) = std::fs::read_to_string("/proc/thread-self/mountinfo") else {
            return;
        };
        let mut seen = BTreeSet::new();
        let mounts: Vec<_> = bko_holt::mounts::parse_mountinfo(&info)
            .into_iter()
            .filter(|m| {
                m.fstype == "btrfs"
                    && m.source.starts_with("/dev/")
                    && !m.target.starts_with("/run/bko-backup/")
                    && seen.insert(m.devno.clone())
            })
            .collect();
        if mounts.is_empty() {
            return;
        }
        let base = Path::new("/run/bko-backup/sweep");
        for (n, m) in mounts.iter().enumerate() {
            let dir = base.join(n.to_string());
            if let Err(e) = std::fs::create_dir_all(&dir) {
                s.failed.push(format!("{}: {e}", dir.display()));
                continue;
            }
            let d = dir.to_string_lossy().into_owned();
            let args = [
                "-t",
                "btrfs",
                "-o",
                "ro,subvolid=5,nodev,nosuid,noexec,noatime",
                "--",
                m.source.as_str(),
                d.as_str(),
            ];
            match tool::system("mount", &args, T) {
                Ok(o) if o.ok() => {
                    top_level(&dir, &m.source, s);
                    if let Err(e) = sys::umount2(&d, sys::MNT_DETACH) {
                        s.failed.push(format!("{d}: {e}"));
                    }
                }
                Ok(o) => s.failed.push(o.why(&tool::shown("mount", &args))),
                Err(e) => s.failed.push(e),
            }
            let _ = std::fs::remove_dir(&dir);
        }
        let _ = std::fs::remove_dir(base);
    }

    /// TOP's `.bko-backup-snap/<stamp>/<subvolid>` subvolumes deleted
    /// (TOP mounted read-only, made writable only when there is one),
    /// then the folders, when nothing else is in them.
    fn top_level(top: &Path, source: &str, s: &mut Swept) {
        let snaps = top.join(BTRFS_DIR);
        let Ok(meta) = std::fs::symlink_metadata(&snaps) else {
            return;
        };
        if !meta.is_dir() {
            s.failed.push(format!(
                "{source}: /{BTRFS_DIR} isn't a directory: left alone"
            ));
            return;
        }
        let t = top.to_string_lossy();
        if let Err(e) = sys::mount(
            None,
            &t,
            None,
            sys::MS_REMOUNT | sys::MS_BIND | sys::MS_NOSUID | sys::MS_NODEV | sys::MS_NOEXEC,
            None,
        ) {
            s.failed.push(format!(
                "{source}: its top level can't be made writable to sweep it: {e}"
            ));
            return;
        }
        for run in std::fs::read_dir(&snaps).into_iter().flatten().flatten() {
            let name = run.file_name().to_string_lossy().into_owned();
            let rp = run.path();
            if !is_log_name(&name) || !std::fs::symlink_metadata(&rp).is_ok_and(|m| m.is_dir()) {
                s.failed.push(format!(
                    "{source}: /{BTRFS_DIR}/{name} isn't a run's: left alone"
                ));
                continue;
            }
            for sub in std::fs::read_dir(&rp).into_iter().flatten().flatten() {
                let id = sub.file_name().to_string_lossy().into_owned();
                let sp = sub.path();
                let subvol =
                    std::fs::symlink_metadata(&sp).is_ok_and(|m| m.is_dir() && m.ino() == 256);
                if !(subvol && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())) {
                    s.failed.push(format!(
                        "{source}: /{BTRFS_DIR}/{name}/{id} isn't a run's snapshot: left alone"
                    ));
                    continue;
                }
                let p = sp.to_string_lossy().into_owned();
                match tool::system("btrfs", &["subvolume", "delete", "--", &p], T) {
                    Ok(o) if o.ok() => s.removed.push(format!(
                        "btrfs snapshot /{BTRFS_DIR}/{name}/{id} on {source}"
                    )),
                    Ok(o) => s.failed.push(o.why(&format!("btrfs subvolume delete {p}"))),
                    Err(e) => s.failed.push(e),
                }
            }
            let _ = std::fs::remove_dir(&rp);
        }
        if std::fs::remove_dir(&snaps).is_ok() {
            s.removed.push(format!("/{BTRFS_DIR} on {source}"));
        }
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
                   rpool/home@bko-backup-20261216-101500@x\n";
        assert_eq!(
            zfs_leftovers(out),
            [
                "rpool/ROOT/void@bko-backup-20261216-101500",
                "rpool/home@bko-backup-20261216-101500"
            ]
        );
    }

    #[test]
    fn lvs() {
        let out = "  vg|root||\n\
                   \x20 vg|bko-backup-20261216-101500|bko-backup|root\n\
                   \x20 vg|bko-backup-20261216-101501|other|root\n\
                   \x20 vg|bko-backup-20261216-101502|bko-backup,x|\n\
                   \x20 vg|snap1|bko-backup|root\n";
        assert_eq!(lv_leftovers(out), ["vg/bko-backup-20261216-101500"]);
    }
}
