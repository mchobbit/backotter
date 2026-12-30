//! ZFS snapshots made and removed (Linux, as root, in the run's mount
//! namespace: `ns::enter` first), as zfs.rs listed them, per pool:
//!
//! 1. none of the names there yet (`zfs list -t snapshot -d 1 DS...`): a
//!    snapshot of this run's name that this run didn't make is never taken
//!    for its own;
//! 2. one `zfs snapshot DS@bko-backup-<stamp> ...` naming every dataset
//!    (atomic across them);
//! 3. each snapshot mounted read-only at `/run/bko-backup/zfs/N` (`mount
//!    -n -t zfs -o ro,nodev,nosuid,noexec -- DS@SNAP AT`: the system's mount
//!    helper, as the system mounts its datasets, so a dataset's `SELinux`
//!    `context` properties apply as they do to its live mount; snapshots
//!    mount as legacy datasets do, without `zfsutil`), made private, and
//!    checked in the mount table (zfs, that snapshot, its root, `ro`).
//!
//! `release` undoes all of it, whatever the run reached: the views
//! unmounted, then each snapshot this run made destroyed by its name
//! (`zfs destroy DS@SNAP`, never `-r`; retried while busy).  A run killed
//! before that leaves them to the next run's sweep (sweep.rs).

use super::Taken;
use super::zfs::{PoolPlan, plain};
use crate::ns::sys;
use crate::tool;
use crate::tree::View;
use std::path::Path;
use std::time::Duration;

/// Where the snapshots are mounted.
pub const VIEW_DIR: &str = "/run/bko-backup/zfs";

/// How long one command may take.
const T: Duration = Duration::from_secs(300);

/// The mount options of a snapshot's view.
pub const VIEW_OPTIONS: &str = "ro,nodev,nosuid,noexec";

/// A command's arguments: FIRST, then NAMES.
fn with_names<'a>(first: &[&'a str], names: &'a [String]) -> Vec<&'a str> {
    let names = names.iter().map(String::as_str);
    first.iter().copied().chain(names).collect()
}

/// What the system's tool NAME prints, run with ARGS; Err: why it failed.
fn must_run(name: &str, args: &[&str]) -> Result<String, String> {
    let o = tool::system(name, args, T)?;
    if o.ok() {
        Ok(o.stdout)
    } else {
        Err(o.why(&tool::shown(name, args)))
    }
}

/// D made, and what is missing above it, closed to every other user (what is
/// there already stays as it is).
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
    // The last one listed is on top.
    Ok(bko_holt::mounts::parse_mountinfo(&table)
        .into_iter()
        .rfind(|m| m.target == at))
}

/// Which of NAMES (`DS@SNAP`, of the datasets DATASETS) are there, by the
/// list of the datasets' own snapshots (`-d 1`: none of a dataset below).
fn existing(datasets: &[String], names: &[String]) -> Result<Vec<String>, String> {
    let list = ["list", "-H", "-t", "snapshot", "-o", "name", "-d", "1"];
    Ok(must_run("zfs", &with_names(&list, datasets))?
        .lines()
        .filter(|line| names.iter().any(|name| name == line))
        .map(str::to_string)
        .collect())
}

/// The facts zfs.rs plans from, for the datasets DATASETS (zfs.rs's
/// `wanted`): their pools' room and what `GET_PROPS` tells of each dataset.
/// What can't be read is left out (read live, said).
pub fn facts(datasets: &[String]) -> super::zfs::Facts {
    // autorewritten
    if datasets.is_empty() || tool::which("zfs").is_none() {
        return super::zfs::Facts::default();
    }
    // One that fails over one name has still printed the others'.
    let printed =
        |name, args: &[&str]| tool::system(name, args, T).map_or(String::new(), |o| o.stdout);
    let list = ["list", "-Hp", "-o", "name,size,free"];
    let room = printed("zpool", &with_names(&list, &super::zfs::pools(datasets)));
    let get = [
        "get",
        "-Hp",
        "-o",
        "name,property,value",
        super::zfs::GET_PROPS,
    ];
    let properties = printed("zfs", &with_names(&get, datasets));
    super::zfs::Facts {
        pools: super::zfs::parse_pools(&room),
        datasets: super::zfs::parse_get(&properties),
        ..Default::default()
    }
}

/// One pool's part.
#[derive(Debug)]
struct MadePool {
    pool: String,
    /// The snapshot's name (`bko-backup-<stamp>`).
    snap: String,
    /// The snapshots this run made (`DS@SNAP`).
    made: Vec<String>,
    /// `views` was called for it, whatever that reached.
    viewed: bool,
}

/// What a run made, until it is released.
#[derive(Debug, Default)]
pub struct Made {
    pools: Vec<MadePool>,
    /// The views' mount points, made in this order.
    views: Vec<String>,
}

impl Made {
    /// Whether anything is left to release.
    pub fn is_empty(&self) -> bool {
        self.pools.is_empty() && self.views.is_empty()
    }

    /// Pool P's snapshot made for the run STAMP (`snap`), and its views
    /// put in TAKEN (`views`); each step said.  What it made stays held
    /// here for `release`, whatever it returns.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn take(
        &mut self,
        p: &PoolPlan,
        stamp: &str,
        taken: &mut Taken,
        say: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        self.snap(p, stamp, say)?;
        self.views(p, taken)
    }

    /// Steps 1 and 2 for pool P (the run STAMP's): its one snapshot.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn snap(
        &mut self,
        p: &PoolPlan,
        stamp: &str,
        say: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        // autorewritten
        let fail = |e: String| format!("ZFS pool {}: {e}", p.pool);
        let datasets = p.names();
        let snap = checked_name(stamp, &p.pool, &datasets).map_err(fail)?;
        self.make(&p.pool, &datasets, &snap).map_err(fail)?;
        say(&format!(
            "ZFS pool {}: one snapshot @{snap} of {} dataset{} ({})",
            p.pool,
            datasets.len(),
            if datasets.len() == 1 { "" } else { "s" },
            super::zfs::shown(&p.paths())
        ));
        Ok(())
    }

    /// The snapshot SNAP of POOL's DATASETS made, none of them there yet.
    fn make(&mut self, pool: &str, datasets: &[String], snap: &str) -> Result<(), String> {
        // autorewritten
        let names: Vec<String> = datasets.iter().map(|d| format!("{d}@{snap}")).collect();
        // 1. None there yet.
        let there = existing(datasets, &names)?;
        if !there.is_empty() {
            let there = there.join(", ");
            return Err(format!("{there} there already, not made by this run"));
        }
        // 2. One snapshot, atomic across the datasets.
        let args = with_names(&["snapshot"], &names);
        let ran = tool::system("zfs", &args, T);
        let made = match &ran {
            // A clean failure made nothing (one ioctl for them all): what has
            // the run's name now is someone else's.
            Ok(o) if !o.ok() && matches!(o.end, crate::rustic::exec::End::Exit(_)) => Vec::new(),
            // Else, after a timeout too, or when it couldn't be waited for,
            // what is there now is this run's.  If that can't be listed, it
            // may be any of them: `release` passes over one that isn't there.
            _ => existing(datasets, &names).unwrap_or_else(|_| names.clone()),
        };
        let count = made.len();
        // Held before any error is returned.
        self.pools.push(MadePool {
            pool: pool.to_string(),
            snap: snap.to_string(),
            made,
            viewed: false,
        });
        let o = ran?;
        if !o.ok() {
            return Err(o.why(&tool::shown("zfs", &args)));
        }
        if count != names.len() {
            return Err(format!(
                "`zfs snapshot` made {count} of its {} snapshots",
                names.len()
            ));
        }
        Ok(())
    }
}

/// The name of the run STAMP's snapshot.  Err: STAMP isn't a run's, or one of
/// DATASETS is `refused` or isn't in POOL.
fn checked_name(stamp: &str, pool: &str, datasets: &[String]) -> Result<String, String> {
    // autorewritten
    let snap = crate::sweep::snap_name(stamp);
    if !crate::sweep::is_ours(&snap) {
        return Err(format!("{stamp:?} isn't a run's stamp"));
    }
    for d in datasets {
        if let Some(why) = super::zfs::refused(d) {
            return Err(format!("{d:?}: {why}"));
        }
        if crate::tree::sources::pool_of(d) != pool {
            return Err(format!("{d:?} isn't a dataset of the pool"));
        }
    }
    Ok(snap)
}

impl Made {
    /// Step 3 for pool P, once `snap` made its snapshot: the views, one per
    /// entry, put in TAKEN.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn views(&mut self, p: &PoolPlan, taken: &mut Taken) -> Result<(), String> {
        // autorewritten
        let fail = |e: String| format!("ZFS pool {}: {e}", p.pool);
        let mut unviewed = self.pools.iter_mut().filter(|m| !m.viewed);
        let Some(made) = unviewed.find(|m| m.pool == p.pool) else {
            return Err(fail("its snapshot wasn't made".into()));
        };
        made.viewed = true;
        for d in &p.datasets {
            let name = format!("{}@{}", d.dataset, made.snap);
            let at = mount_view(&name, &mut self.views).map_err(fail)?;
            let view = View {
                at,
                root: "/".into(),
                snapshot: true,
                unmounted: d.unmounted,
            };
            taken.entries.insert(d.path.clone(), view);
        }
        Ok(())
    }
}

/// The snapshot NAME mounted in the next folder of `VIEW_DIR`, private and
/// checked; where that is.  It is added to VIEWS, for `release`.
fn mount_view(name: &str, views: &mut Vec<String>) -> Result<String, String> {
    // autorewritten
    let at = format!("{VIEW_DIR}/{}", views.len());
    make_dir_700(Path::new(&at))?;
    // Held before it is mounted: a mount that fails may still have mounted
    // it, and the folder is there in any case.
    views.push(at.clone());
    let args = ["-n", "-t", "zfs", "-o", VIEW_OPTIONS, "--", name, &at];
    must_run("mount", &args)?;
    sys::mount(None, &at, None, sys::MS_PRIVATE, None)
        .map_err(|e| format!("{at} can't be made private: {e}"))?;
    match mount_at(&at)? {
        Some(m)
            if m.fstype == "zfs"
                && m.source == name
                && m.root == "/"
                && m.options.split(',').any(|o| o == "ro") =>
        {
            Ok(at)
        }
        other => Err(format!("{at}: the view of {name} is {other:?}")),
    }
}

impl Made {
    /// Everything taken away (the tree released first: nothing may hold a
    /// view); what is said.  Again: nothing.
    pub fn release(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for at in self.views.drain(..).rev() {
            while mount_at(&at).ok().flatten().is_some() {
                // A plain unmount first: a lazy one could leave the
                // snapshot busy for its destroy.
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
        for p in self.pools.drain(..).rev() {
            let mut removed = 0;
            for name in p.made.iter().rev() {
                // Never anything but a snapshot of this run's name.
                if !name
                    .split_once('@')
                    .is_some_and(|(d, s)| plain(d) && crate::sweep::is_ours(s))
                {
                    continue;
                }
                let mut tries = 0;
                loop {
                    match tool::system("zfs", &["destroy", name], T) {
                        Ok(o) if o.ok() => {
                            removed += 1;
                            break;
                        }
                        Ok(o) if o.stderr.contains("busy") && tries < 10 => {
                            tries += 1;
                            std::thread::sleep(Duration::from_millis(500));
                        }
                        // Something holds it (a process in its
                        // `.zfs/snapshot` automount, outside the run's
                        // namespace): the next run's sweep tries again and
                        // reads the pool live until it is gone.
                        Ok(o) if o.stderr.contains("busy") => {
                            out.push(format!(
                                "ZFS pool {}: {name} is busy (something holds it, as a process in its .zfs/snapshot folder does): left; the next run sweeps it, and reads the pool live until it is gone",
                                p.pool
                            ));
                            break;
                        }
                        Ok(o) if o.stderr.contains("could not find") => break,
                        Ok(o) => {
                            out.push(format!(
                                "ZFS pool {}: {}: the next run sweeps it",
                                p.pool,
                                o.why(&format!("zfs destroy {name}"))
                            ));
                            break;
                        }
                        Err(e) => {
                            out.push(format!(
                                "ZFS pool {}: {name} can't be destroyed ({e}): the next run sweeps it",
                                p.pool
                            ));
                            break;
                        }
                    }
                }
            }
            if removed > 0 {
                out.push(format!(
                    "ZFS pool {}: {removed} snapshot{} removed",
                    p.pool,
                    if removed == 1 { "" } else { "s" }
                ));
            }
        }
        out
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
