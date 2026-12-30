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

/// How many times more a busy snapshot's destroy is tried: what holds it may
/// be gone in a moment.
const BUSY_RETRIES: u32 = 10;

/// The wait before each of them.
const BUSY_WAIT: Duration = Duration::from_millis(500);

impl Made {
    /// Everything taken away (the tree released first: nothing may hold a
    /// view); what is said.  Again: nothing.
    pub fn release(&mut self) -> Vec<String> {
        // autorewritten
        let mut said = Vec::new();
        for at in self.views.drain(..).rev() {
            said.extend(unmount(&at).err());
            let _ = std::fs::remove_dir(&at);
        }
        let _ = std::fs::remove_dir(VIEW_DIR);
        for MadePool { pool, made, .. } in self.pools.drain(..).rev() {
            let mut removed = 0;
            for name in made.iter().rev() {
                match destroy(name) {
                    Ok(true) => removed += 1,
                    Ok(false) => {}
                    Err(e) => said.push(format!("ZFS pool {pool}: {e}")),
                }
            }
            if removed > 0 {
                let s = if removed == 1 { "" } else { "s" };
                said.push(format!("ZFS pool {pool}: {removed} snapshot{s} removed"));
            }
        }
        said
    }
}

/// Every mount at AT unmounted, the one on top first.
fn unmount(at: &str) -> Result<(), String> {
    while let Ok(Some(_)) = mount_at(at) {
        // A plain unmount first: a lazy one could leave the snapshot busy for
        // its destroy.
        if sys::umount2(at, 0).is_err() {
            sys::umount2(at, sys::MNT_DETACH).map_err(|e| format!("{at}: {e}"))?;
        }
    }
    Ok(())
}

/// The snapshot NAME destroyed.  False: it isn't there, or NAME isn't a plain
/// dataset's with a run's snapshot name (never tried).  Err: why it is left.
fn destroy(name: &str) -> Result<bool, String> {
    // autorewritten
    // Never anything but a snapshot of a run's name.
    let ours = |(ds, snap)| plain(ds) && crate::sweep::is_ours(snap);
    if !name.split_once('@').is_some_and(ours) {
        return Ok(false);
    }
    for tried in 0..=BUSY_RETRIES {
        if tried > 0 {
            std::thread::sleep(BUSY_WAIT);
        }
        let o = tool::system("zfs", &["destroy", name], T)
            .map_err(|e| format!("{name} can't be destroyed ({e}): the next run sweeps it"))?;
        if o.ok() {
            return Ok(true);
        }
        // Anywhere in what it says: a dataset's name with "busy" in it counts
        // too, whatever went wrong.
        if o.stderr.contains("busy") {
            continue;
        }
        if o.stderr.contains("could not find") {
            return Ok(false);
        }
        let why = o.why(&format!("zfs destroy {name}"));
        return Err(format!("{why}: the next run sweeps it"));
    }
    // Something holds it (a process in its `.zfs/snapshot` automount, outside
    // the run's namespace): the next run's sweep tries again and reads the
    // pool live until it is gone.
    Err(format!(
        "{name} is busy (something holds it, as a process in its .zfs/snapshot folder does): left; the next run sweeps it, and reads the pool live until it is gone"
    ))
}

impl Drop for Made {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    // They start no command, and make and remove folders only in their own
    // TempDir (`release` also removes VIEW_DIR, if it is there and empty).
    // A pool's name begins with a letter: those here begin with a digit or
    // worse, so that no pool can have them, whatever a fault lets through.
    // What the commands do is tested in tests/zfs_root.rs.

    use super::{Made, MadePool, T, Taken, VIEW_DIR, VIEW_OPTIONS, facts, make_dir_700, mount_at};
    use crate::snap::zfs::{Ds, Facts, PoolPlan};
    use bko_holt::mounts::parse_mountinfo;
    use bko_holt::testutil::TempDir;
    use std::fs;
    use std::io::Error;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;
    use std::time::Duration;

    const STAMP: &str = "20261216-101500";

    /// POOL's plan: DATASETS, each at a path of its own.
    fn plan(pool: &str, datasets: &[&str]) -> PoolPlan {
        let ds = |(n, name): (usize, &&str)| Ds {
            path: format!("/{n}"),
            dataset: name.to_string(),
            unmounted: false,
        };
        PoolPlan {
            pool: pool.into(),
            datasets: datasets.iter().enumerate().map(ds).collect(),
        }
    }

    /// POOL as `snap` leaves it, with the snapshots MADE.
    fn made_pool(pool: &str, made: &[&str]) -> MadePool {
        MadePool {
            pool: pool.into(),
            snap: format!("bko-backup-{STAMP}"),
            made: made.iter().map(ToString::to_string).collect(),
            viewed: false,
        }
    }

    fn mode(at: &Path) -> u32 {
        fs::metadata(at).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_constants() {
        assert_eq!(VIEW_DIR, "/run/bko-backup/zfs");
        assert_eq!(VIEW_OPTIONS, "ro,nodev,nosuid,noexec");
        assert_eq!(T, Duration::from_secs(300));
    }

    #[test]
    fn a_folder_for_its_owner_alone() {
        // autorewritten
        let t = TempDir::new("bkob-zfs-live-dir");
        let t = t.path();
        fs::create_dir(t.join("there")).unwrap();
        let there = mode(&t.join("there"));
        if there & 0o700 != 0o700 {
            // A umask that takes the owner's own rights away: TempDir couldn't
            // look in it.
            fs::remove_dir(t.join("there")).unwrap();
            return;
        }
        make_dir_700(&t.join("a/b/c")).unwrap();
        for made in ["a", "a/b", "a/b/c"] {
            assert_eq!(mode(&t.join(made)), 0o700, "{made}");
        }
        // One that is there stays as it is.
        make_dir_700(&t.join("there")).unwrap();
        assert_eq!(mode(&t.join("there")), there);

        fs::write(t.join("file"), "").unwrap();
        symlink("none", t.join("dangling")).unwrap();
        for (name, errno) in [("file", 17), ("dangling", 17), ("file/below", 20)] {
            let at = t.join(name);
            let want = format!("{}: {}", at.display(), Error::from_raw_os_error(errno));
            assert_eq!(make_dir_700(&at), Err(want));
        }
    }

    #[test]
    fn the_mount_on_top() {
        // autorewritten
        let t = TempDir::new("bkob-zfs-live-mount");
        let folder = t.path().display().to_string();
        for at in ["", "proc", "//", &folder] {
            assert_eq!(mount_at(at), Ok(None), "{at:?}");
        }
        let table = || fs::read("/proc/thread-self/mountinfo").unwrap();
        // Other programs may mount and unmount meanwhile: then once more.
        for _ in 0..50 {
            let before = table();
            let mounts = parse_mountinfo(&String::from_utf8_lossy(&before));
            let some = || mounts.iter().rev().take(20).map(|m| &m.target);
            let got: Vec<_> = some()
                .map(|at| (mount_at(at).unwrap(), mount_at(&format!("{at}/")).unwrap()))
                .collect();
            if table() != before {
                continue;
            }
            for (at, (exact, slash)) in some().zip(got) {
                let top = mounts.iter().rfind(|m| m.target == *at);
                assert_eq!(exact.as_ref(), top, "{at}");
                assert_eq!(slash, None, "{at}/");
            }
            return;
        }
    }

    #[test]
    fn no_facts_of_no_datasets() {
        assert_eq!(facts(&[]), Facts::default());
    }

    #[test]
    fn nothing_made() {
        let mut made = Made::default();
        assert!(made.is_empty());
        assert_eq!(format!("{made:?}"), "Made { pools: [], views: [] }");
        assert!(made.release().is_empty());
        assert!(made.is_empty());
    }

    #[test]
    fn either_is_something_to_release() {
        // autorewritten
        let mut made = Made::default();
        made.pools.push(made_pool("1", &[]));
        assert!(!made.is_empty());
        assert_eq!(
            format!("{made:?}"),
            "Made { pools: [MadePool { pool: \"1\", snap: \"bko-backup-20261216-101500\", made: [], viewed: false }], views: [] }"
        );
        // A pool nothing was made in: nothing to say.
        assert!(made.release().is_empty());
        assert!(made.is_empty());
        let t = TempDir::new("bkob-zfs-live-either");
        made.views.push(t.path().join("none").display().to_string());
        assert!(!made.is_empty());
        assert!(made.release().is_empty());
        assert!(made.is_empty());
    }

    /// Refused before the first command, by `snap` and by `take`, which then
    /// makes no views either.
    #[test]
    fn what_is_never_snapshotted() {
        // autorewritten
        let long = format!("1/{}", "a".repeat(224));
        let name = "its name isn't one `zfs` can be given";
        let length = "its name is too long for a snapshot of it (ZFS takes 255 bytes)";
        let other = |ds: &str| format!("{ds:?} isn't a dataset of the pool");
        let stamp = |stamp: &str| format!("{stamp:?} isn't a run's stamp");
        for (given, datasets, want) in [
            ("", &["1/a"][..], stamp("")),
            ("20261216", &["1/a"], stamp("20261216")),
            ("20261216-101500 ", &["1/a"], stamp("20261216-101500 ")),
            ("20261216-101500-0", &["1/a"], stamp("20261216-101500-0")),
            ("20261216-101500-100", &[], stamp("20261216-101500-100")),
            ("20261216-101500\n", &[], stamp("20261216-101500\n")),
            // The stamp is looked at first, a name before its pool.
            ("x\"", &["-r"], stamp("x\"")),
            (STAMP, &["-r"], format!("\"-r\": {name}")),
            (STAMP, &[""], format!("\"\": {name}")),
            (STAMP, &["1/a@b"], format!("\"1/a@b\": {name}")),
            (STAMP, &["2//a"], format!("\"2//a\": {name}")),
            (STAMP, &["1/a\nb"], format!("\"1/a\\nb\": {name}")),
            (STAMP, &[&long], format!("{long:?}: {length}")),
            (STAMP, &["2"], other("2")),
            (STAMP, &["2/1"], other("2/1")),
            (STAMP, &["10/a"], other("10/a")),
            (STAMP, &[" 1/a"], other(" 1/a")),
            // One is enough, and the first is told.
            (STAMP, &["1", "1/a", "1/a", "2/a", "-r"], other("2/a")),
            (STAMP, &["1/a", "-r", "2/a"], format!("\"-r\": {name}")),
        ] {
            let p = plan("1", datasets);
            let want = Err(format!("ZFS pool 1: {want}"));
            let mut said = Vec::new();
            let mut say = |line: &str| said.push(line.to_string());
            let mut made = Made::default();
            assert_eq!(made.snap(&p, given, &mut say), want);
            assert!(made.is_empty(), "{want:?}");

            // Had `take` gone on to `views`, the error would be another: it
            // has no snapshot of the pool, and so mounts nothing.
            let mut taken = Taken::default();
            assert_eq!(made.take(&p, given, &mut taken, &mut say), want);
            assert!(made.is_empty(), "{want:?}");
            assert_eq!(taken, Taken::default());
            assert!(said.is_empty(), "{said:?}");
        }
        // Nor does it view an earlier snapshot of the pool.  (Only with a plan
        // of no datasets: `views` would mount those of any other.)
        let mut made = Made::default();
        made.pools.push(made_pool("1", &[]));
        let took = made.take(&plan("1", &[]), "", &mut Taken::default(), &mut |_| ());
        assert_eq!(took, Err(format!("ZFS pool 1: {}", stamp(""))));
        assert!(!made.pools[0].viewed);
    }

    /// Each snapshot's views are made once, in the order the snapshots were.
    /// The plans have no datasets, so nothing is mounted.
    #[test]
    fn which_snapshot_is_viewed() {
        // autorewritten
        let mut made = Made::default();
        made.pools = ["1", "2", "1"].map(|pool| made_pool(pool, &[])).into();
        let not_made = |pool: &str| Err(format!("ZFS pool {pool}: its snapshot wasn't made"));
        for (pool, want, viewed) in [
            ("3", not_made("3"), [false, false, false]),
            ("", not_made(""), [false, false, false]),
            ("1", Ok(()), [true, false, false]),
            ("1", Ok(()), [true, false, true]),
            ("1", not_made("1"), [true, false, true]),
            ("2", Ok(()), [true, true, true]),
            ("2", not_made("2"), [true, true, true]),
        ] {
            let mut taken = Taken::default();
            assert_eq!(made.views(&plan(pool, &[]), &mut taken), want);
            let got: Vec<bool> = made.pools.iter().map(|p| p.viewed).collect();
            assert_eq!(got, viewed, "{pool:?}");
            assert_eq!(taken, Taken::default());
            assert!(made.views.is_empty());
        }
    }

    #[test]
    fn the_views_folders_go() {
        // autorewritten
        let t = TempDir::new("bkob-zfs-live-views");
        let Some(folder) = t.path().to_str() else {
            return; // A view's mount point is a String.
        };
        let at = |name: &str| format!("{folder}/{name}");
        let there = |name: &str| Path::new(&at(name)).exists();
        for name in ["a", "a/b", "a/b/c", "full", "full/kept"] {
            fs::create_dir(at(name)).unwrap();
            // Whatever the umask.
            fs::set_permissions(at(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(at("file"), "").unwrap();
        let mut made = Made::default();
        // The last one first: "a" is empty only once the others are gone.
        made.views = ["a", "a/b", "none", "full", "file", "a/b/c"].map(at).into();
        assert!(made.release().is_empty());
        assert!(made.is_empty());
        assert!(!there("a"));
        // Nothing but an empty folder, and no word of it.
        assert!(there("full/kept") && there("file"));

        // They are let go: again nothing goes.
        fs::create_dir(at("a")).unwrap();
        assert!(made.release().is_empty());
        assert!(there("a"));

        // What is dropped is released.
        made.views.push(at("a"));
        drop(made);
        assert!(!there("a"));
    }

    /// Had one been given to `zfs destroy`, that would be said: no pool can
    /// have it, or there is no `zfs`.
    #[test]
    fn what_is_never_destroyed() {
        // autorewritten
        let mut made = Made::default();
        let odd = [
            // No snapshot, or none of a run's name.
            "",
            "-r",
            "1",
            "1/a",
            "1/bko-backup-20261216-101500",
            "1/a@",
            "1/a@mine",
            "1/a@bko-backup-",
            "1/a@bko-backup-20261216",
            "1/a@bko-backup-20261216-101500 ",
            "1/a@bko-backup-20261216-101500-0",
            "1/a@bko-backup-20261216-101500.1",
            "1/a@bko-backup-20261216-101500@x",
            "1/a@x@bko-backup-20261216-101500",
            "1/a@Bko-backup-20261216-101500",
            "1/a@xbko-backup-20261216-101500",
            "1/a@bko-backup-20261216-101500,mine",
            "1/a@%bko-backup-20261216-101500",
            "1/a@bko-backup-20261216-101500%",
            // Not of a plain dataset.
            "@bko-backup-20261216-101500",
            "-r@bko-backup-20261216-101500",
            "/1@bko-backup-20261216-101500",
            "1/@bko-backup-20261216-101500",
            "1//a@bko-backup-20261216-101500",
            "1/../a@bko-backup-20261216-101500",
            "1/a#b@bko-backup-20261216-101500",
            "1/a\tb@bko-backup-20261216-101500",
            "1/a\nb@bko-backup-20261216-101500",
        ];
        made.pools = vec![made_pool("1", &odd), made_pool("-r", &odd)];
        let said = made.release();
        assert!(said.is_empty(), "{said:?}");
        assert!(made.is_empty());
    }
}
