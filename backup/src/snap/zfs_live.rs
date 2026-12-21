//! ZFS snapshots made and removed (Linux, as root, in the run's mount
//! namespace: `ns::enter` first), as zfs.rs listed them, per pool:
//!
//! 1. none of the names there yet (`zfs list -t snapshot -d 1 DS...`): a snapshot of
//!    this run's name that this run didn't make is never taken for its;
//! 2. one `zfs snapshot DS@bko-backup-<stamp> ...` naming every dataset
//!    (atomic across them);
//! 3. each snapshot mounted read-only at `/run/bko-backup/zfs/N` (`mount
//!    -n -t zfs -o ro,nodev,nosuid,noexec DS@SNAP`: the system's mount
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
use super::zfs::PoolPlan;
use crate::ns::sys;
use crate::tool;
use crate::tree::View;
use std::path::Path;
use std::time::Duration;

/// Where the snapshots are mounted.
pub const VIEW_DIR: &str = "/run/bko-backup/zfs";

const T: Duration = Duration::from_secs(300);

/// The mount options of a snapshot's view.
pub const VIEW_OPTIONS: &str = "ro,nodev,nosuid,noexec";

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

/// Whether DS is a plain dataset name `zfs` won't take for an option or a
/// snapshot.
fn plain(ds: &str) -> bool {
    !ds.is_empty()
        && !ds.starts_with(['-', '/'])
        && !ds.ends_with('/')
        && !ds.contains(['@', '#', '\0', '\n', '\t', ' '])
        && !ds.split('/').any(|c| c.is_empty() || c == "." || c == "..")
}

/// Which of NAMES (`DS@SNAP`, of the datasets DATASETS) are there: the
/// datasets' snapshots (`zfs list -H -t snapshot -o name -d 1 DS...`).
fn existing(datasets: &[String], names: &[String]) -> Result<Vec<String>, String> {
    let mut args = vec!["list", "-H", "-t", "snapshot", "-o", "name", "-d", "1"];
    args.extend(datasets.iter().map(String::as_str));
    let o = tool::system("zfs", &args, T)?;
    if !o.ok() {
        return Err(o.why(&tool::shown("zfs", &args)));
    }
    Ok(o.stdout
        .lines()
        .map(str::trim)
        .filter(|l| names.iter().any(|n| n == l))
        .map(str::to_string)
        .collect())
}

/// The facts zfs.rs plans from, for the datasets DATASETS (zfs.rs's
/// `wanted`): their pools' room and each dataset's `used`, `quota` and
/// `keystatus`.  What can't be read is left out (read live, said).
pub fn facts(datasets: &[String]) -> super::zfs::Facts {
    let mut f = super::zfs::Facts::default();
    if datasets.is_empty() || tool::which("zfs").is_none() {
        return f;
    }
    let pools = super::zfs::pools(datasets);
    let mut args = vec!["list", "-Hp", "-o", "name,size,free"];
    args.extend(pools.iter().map(String::as_str));
    if let Ok(o) = tool::system("zpool", &args, T) {
        f.pools = super::zfs::parse_pools(&o.stdout);
    }
    let mut args = vec![
        "get",
        "-Hp",
        "-o",
        "name,property,value",
        super::zfs::GET_PROPS,
    ];
    args.extend(datasets.iter().map(String::as_str));
    if let Ok(o) = tool::system("zfs", &args, T) {
        f.datasets = super::zfs::parse_get(&o.stdout);
    }
    f
}

/// One pool's part.
#[derive(Debug)]
struct MadePool {
    pool: String,
    /// The snapshot's name (`bko-backup-<stamp>`).
    snap: String,
    /// The snapshots this run made (`DS@SNAP`).
    made: Vec<String>,
    /// Its views made.
    viewed: bool,
}

/// What a run made, until it is released.
#[derive(Debug, Default)]
pub struct Made {
    pools: Vec<MadePool>,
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
        let shown = format!("ZFS pool {}", p.pool);
        let fail = |e: String| format!("{shown}: {e}");
        let snap = crate::sweep::snap_name(stamp);
        if !crate::sweep::is_ours(&snap) {
            return Err(fail(format!("{stamp:?} isn't a run's stamp")));
        }
        let datasets = p.names();
        if let Some(d) = datasets
            .iter()
            .find(|d| !plain(d) || crate::tree::sources::pool_of(d) != p.pool)
        {
            return Err(fail(format!("{d:?} isn't a dataset of the pool")));
        }
        let names: Vec<String> = datasets.iter().map(|d| format!("{d}@{snap}")).collect();
        // 1. None there yet.
        let there = existing(&datasets, &names).map_err(fail)?;
        if !there.is_empty() {
            return Err(fail(format!(
                "{} there already, not made by this run",
                there.join(", ")
            )));
        }
        self.pools.push(MadePool {
            pool: p.pool.clone(),
            snap: snap.clone(),
            made: Vec::new(),
            viewed: false,
        });
        let i = self.pools.len() - 1;
        // 2. One snapshot, atomic across the datasets.
        let mut args = vec!["snapshot"];
        args.extend(names.iter().map(String::as_str));
        let ran = tool::system("zfs", &args, T);
        // A clean failure made nothing (one ioctl for them all): what has
        // the run's name now is someone else's.  Else (a timeout, it
        // couldn't be waited for) what is there now is this run's.
        self.pools[i].made = match &ran {
            Ok(o) if !o.ok() && matches!(o.end, crate::rustic::exec::End::Exit(_)) => Vec::new(),
            _ => existing(&datasets, &names).unwrap_or_else(|_| names.clone()),
        };
        match ran {
            Ok(o) if o.ok() => {}
            Ok(o) => return Err(fail(o.why(&tool::shown("zfs", &args)))),
            Err(e) => return Err(fail(e)),
        }
        if self.pools[i].made.len() != names.len() {
            return Err(fail(format!(
                "`zfs snapshot` made {} of its {} snapshots",
                self.pools[i].made.len(),
                names.len()
            )));
        }
        say(&format!(
            "{shown}: one snapshot @{snap} of {} dataset{} ({})",
            names.len(),
            if names.len() == 1 { "" } else { "s" },
            super::zfs::shown(&p.paths())
        ));
        Ok(())
    }

    /// Step 3 for pool P, once `snap` made its snapshot: the views, put in
    /// TAKEN.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn views(&mut self, p: &PoolPlan, taken: &mut Taken) -> Result<(), String> {
        let shown = format!("ZFS pool {}", p.pool);
        let fail = |e: String| format!("{shown}: {e}");
        let Some(i) = self
            .pools
            .iter()
            .position(|m| m.pool == p.pool && !m.viewed)
        else {
            return Err(fail("its snapshot wasn't made".into()));
        };
        self.pools[i].viewed = true;
        let snap = self.pools[i].snap.clone();
        // 3. The views: one per entry.
        for d in &p.datasets {
            let name = format!("{}@{snap}", d.dataset);
            let at = format!("{VIEW_DIR}/{}", self.views.len());
            make_dir_700(Path::new(&at)).map_err(fail)?;
            self.views.push(at.clone());
            let args = ["-n", "-t", "zfs", "-o", VIEW_OPTIONS, "--", &name, &at];
            let o = tool::system("mount", &args, T).map_err(fail)?;
            if !o.ok() {
                return Err(fail(o.why(&tool::shown("mount", &args))));
            }
            sys::mount(None, &at, None, sys::MS_PRIVATE, None)
                .map_err(|e| fail(format!("{at} can't be made private: {e}")))?;
            match mount_at(&at).map_err(fail)? {
                Some(m)
                    if m.fstype == "zfs"
                        && m.source == name
                        && m.root == "/"
                        && m.options.split(',').any(|o| o == "ro") => {}
                m => return Err(fail(format!("{at}: the view of {name} is {m:?}"))),
            }
            taken.entries.insert(
                d.path.clone(),
                View {
                    at,
                    root: "/".into(),
                    snapshot: true,
                    unmounted: d.unmounted,
                },
            );
        }
        Ok(())
    }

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

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn plain_names() {
        for d in ["rpool", "rpool/ROOT/ubuntu_abc", "tank/a.b-c:d"] {
            assert!(plain(d), "{d}");
        }
        for d in ["", "-o", "/x", "a/", "a//b", "a@s", "a#b", "a/../b", "a b"] {
            assert!(!plain(d), "{d:?}");
        }
    }
}
