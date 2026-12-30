//! btrfs snapshots made and removed (Linux, as root, in the run's mount
//! namespace: `ns::enter` first), as btrfs.rs listed them:
//!
//! 1. the file system's top level (subvolid 5) mounted at
//!    `/run/bko-backup/btrfs/N` (`nodev,nosuid,noexec,noatime`), checked by
//!    its UUID (`BTRFS_IOC_FS_INFO`) and subvolume ID;
//! 2. a top-level source's root directory stat'ed, before anything is made
//!    in it;
//! 3. `/.bko-backup-snap` (when missing) and `/.bko-backup-snap/<stamp>`
//!    made 0700, root's, and each checked to be so: closed to every other
//!    user (the sweep leaves alone any that others could change);
//! 4. each subvolume's snapshot, one after another, read-only (`btrfs
//!    subvolume snapshot -r`: `BTRFS_IOC_SNAP_CREATE_V2`), as `<subvolid>`
//!    in that folder; each source subvolume reached from the top level one
//!    component at a time, never through a link, and checked by its ID
//!    before it is snapshotted.  The top level's own snapshot is made
//!    writable, its root directory given back the atime and mtime of step 2
//!    (the run's `mkdir` changed it), then made read-only;
//! 5. a view for each subvolume bound: the snapshot (or, for a subvolume
//!    holding a swap file, the live subvolume) bound read-only at
//!    `/run/bko-backup/snap/N`, checked in the mount table (btrfs, the
//!    snapshot's root).
//!
//! `release` undoes all of it that is held, whatever the run reached: the
//! views unmounted, each snapshot deleted by its name in its held folder
//! (`BTRFS_IOC_SNAP_DESTROY`), the folders removed, the top level
//! unmounted.  A run killed before that leaves the snapshots to the next
//! run's sweep (sweep.rs), which knows them by these names.

use super::Taken;
use super::btrfs::{Bind, FsPlan, Subvol, TOP_ID};
use crate::ns::sys;
use crate::sweep::BTRFS_DIR;
use crate::tree::View;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

/// Where each btrfs's top level is mounted for the run.
pub const TOP_DIR: &str = "/run/bko-backup/btrfs";
/// Where the views are.
pub const VIEW_DIR: &str = "/run/bko-backup/snap";

/// `O_DIRECTORY | O_NOFOLLOW`, which Arm numbers its own way.
const DIR_NOT_LINK: i32 = if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
    0o40_000 | 0o100_000
} else {
    0o200_000 | 0o400_000
};

/// A path to what F holds, wherever that is by now.
fn fd_path(f: &File) -> String {
    format!("/proc/self/fd/{}", f.as_raw_fd())
}

/// P opened as a directory, never through a link; None when nothing is
/// there.
fn open_dir(p: &str) -> std::io::Result<Option<File>> {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(DIR_NOT_LINK)
        .open(p);
    match opened {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        opened => opened.map(Some),
    }
}

/// NAME in the folder DIR holds, as `open_dir` opens it.
fn open_in(dir: &File, name: &str) -> std::io::Result<Option<File>> {
    open_dir(&format!("{}/{name}", fd_path(dir)))
}

/// The subvolume at PATH (from the top level, held as TOP), reached one
/// component at a time, checked to be subvolume ID's root.
fn subvolume(top: &File, path: &str, id: u64) -> Result<File, String> {
    // autorewritten
    let failed = |e: std::io::Error| format!("{path}: {e}");
    let mut dir = top.try_clone().map_err(|e| e.to_string())?;
    for name in path.split('/').filter(|name| !name.is_empty()) {
        dir = open_in(&dir, name)
            .map_err(failed)?
            .ok_or_else(|| format!("{path} isn't there"))?;
    }
    // Any directory tells the ID of the subvolume it is in: only the root's
    // inode number says that it is the subvolume itself.
    let inode = dir.metadata().map_err(failed)?.ino();
    let have = sys::subvol_id(dir.as_raw_fd()).map_err(failed)?;
    if inode != sys::BTRFS_SUBVOL_ROOT_INO || have != id {
        return Err(format!(
            "/{path} is subvolume {have} (inode {inode}) now, not the dump's subvolume {id}"
        ));
    }
    Ok(dir)
}

/// A folder NAME made in DIR: 0700, root's; Err when it is there.
fn make_private(dir: &File, name: &str) -> Result<File, String> {
    // autorewritten
    let failed = |e: std::io::Error| format!("{name}: {e}");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(format!("{}/{name}", fd_path(dir)))
        .map_err(failed)?;
    let made = open_in(dir, name)
        .map_err(failed)?
        .ok_or_else(|| format!("{name} went away"))?;
    closed(&made).map_err(|e| format!("{name}: {e}"))?;
    Ok(made)
}

/// Whether F is a folder root owns that no other user can enter or change.
fn closed(f: &File) -> Result<(), String> {
    // autoreviewed: original kept
    let m = f.metadata().map_err(|e| e.to_string())?;
    if !m.is_dir() || m.uid() != 0 || m.mode() & 0o077 != 0 {
        return Err(format!(
            "not a folder of root's closed to others (owner {}, mode {:o})",
            m.uid(),
            m.mode() & 0o7777
        ));
    }
    Ok(())
}

/// The folder D, and its parents that are missing, made 0700; one that is
/// there stays as it is.
fn make_dir_700(d: &Path) -> Result<(), String> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(d)
        .map_err(|e| format!("{}: {e}", d.display()))
}

/// The mount on top at exactly AT in this namespace.
fn mount_at(at: &str) -> Result<Option<bko_holt::mounts::Mount>, String> {
    // This thread's own table: /proc/self is the thread-group leader's.
    let table = crate::ns::read_lossy("/proc/thread-self/mountinfo")
        .map_err(|e| format!("mountinfo: {e}"))?;
    let mounts = bko_holt::mounts::parse_mountinfo(&table);
    Ok(mounts.into_iter().rfind(|m| m.target == at))
}

/// One file system's part.
#[derive(Debug)]
struct MadeFs {
    uuid: String,
    /// Where its top level is mounted, once `mounted`.
    top_at: String,
    mounted: bool,
    /// Its top level, held once `/.bko-backup-snap` is there and good.
    top: Option<File>,
    /// `/.bko-backup-snap`, held once this run's folder is made in it.
    snaps: Option<File>,
    stamp: String,
    /// This run's folder, `/.bko-backup-snap/<stamp>`.
    stamp_dir: Option<File>,
    /// The snapshots made, by their name (the source's subvolume ID).
    made: Vec<u64>,
    /// `views` had its turn with it, whatever came of that.
    viewed: bool,
}

/// What a run made, until it is released.
#[derive(Debug, Default)]
pub struct Made {
    fss: Vec<MadeFs>,
    /// The views' mount points.
    views: Vec<String>,
}

impl Made {
    /// Whether anything is left to release.
    pub fn is_empty(&self) -> bool {
        self.fss.is_empty() && self.views.is_empty()
    }

    /// Group K's snapshots (P) made for the run STAMP, and said; its views
    /// put in TAKEN.  What it made stays held here for `release`, whatever it
    /// returns.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn take(
        &mut self,
        k: usize,
        p: &FsPlan,
        stamp: &str,
        taken: &mut Taken,
        say: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        // autoreviewed: original kept
        self.snap(k, p, stamp, say)?;
        self.views(p, taken)
    }

    /// Steps 1 to 4 for group K (P) of the run STAMP: its snapshots.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn snap(
        &mut self,
        k: usize,
        p: &FsPlan,
        stamp: &str,
        say: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        // autorewritten
        let shown = format!("btrfs {}", p.uuid);
        self.make_snapshots(k, p, stamp)
            .map_err(|e| format!("{shown}: {e}"))?;
        let n = p.snapshots.len();
        say(&format!(
            "{shown}: {n} read-only snapshot{} made in /{BTRFS_DIR}/{stamp} ({})",
            if n == 1 { "" } else { "s" },
            p.entries.join(", ")
        ));
        Ok(())
    }

    /// `snap`'s steps, noted in a `MadeFs` as they go: `release` goes by what
    /// is noted there.
    fn make_snapshots(&mut self, k: usize, p: &FsPlan, stamp: &str) -> Result<(), String> {
        // autorewritten
        // The sweep would never remove a folder of another name.
        if !crate::sweep::is_ours(&crate::sweep::snap_name(stamp)) {
            return Err(format!("{stamp:?} isn't a run's stamp"));
        }
        let top_at = format!("{TOP_DIR}/{k}");
        make_dir_700(Path::new(&top_at))?;
        let fs = self.fss.push_mut(MadeFs {
            uuid: p.uuid.clone(),
            top_at,
            mounted: false,
            top: None,
            snaps: None,
            stamp: stamp.to_string(),
            stamp_dir: None,
            made: Vec::new(),
            viewed: false,
        });
        // 1. The top level.
        mount_top(&p.device, &fs.top_at)?;
        fs.mounted = true;
        let top = open_top(&fs.top_at, p)?;
        // 2. A top-level source's root directory, before anything is made.
        let root_before = if p.top_sources.is_empty() {
            None
        } else {
            Some(top.metadata().map_err(|e| e.to_string())?)
        };
        // 3. The folders.
        let snaps = snaps_folder(&top)?;
        let top = fs.top.insert(top);
        let stamp_dir = make_private(&snaps, stamp).map_err(|e| format!("/{BTRFS_DIR}/{e}"))?;
        fs.snaps = Some(snaps);
        let stamp_dir = fs.stamp_dir.insert(stamp_dir);
        // 4. The snapshots, one after another.
        for s in &p.snapshots {
            create_snapshot(top, s, stamp_dir)?;
            // Before it is checked: `release` deletes it, sound or not.
            fs.made.push(s.id);
            finish_snapshot(stamp_dir, s.id, root_before.as_ref())?;
        }
        Ok(())
    }
}

/// The top level of the btrfs on DEVICE mounted at `TOP_AT`.
fn mount_top(device: &str, top_at: &str) -> Result<(), String> {
    sys::mount(
        Some(device),
        top_at,
        Some("btrfs"),
        sys::MS_NODEV | sys::MS_NOSUID | sys::MS_NOEXEC | sys::MS_NOATIME,
        Some("subvolid=5"),
    )
    .map_err(|e| format!("its top level (subvolid 5 of {device}) can't be mounted: {e}"))
}

/// What is mounted at `TOP_AT`, checked to be the top level of P's file
/// system.
fn open_top(top_at: &str, p: &FsPlan) -> Result<File, String> {
    // autorewritten
    let failed = |e: std::io::Error| format!("{top_at}: {e}");
    let top = open_dir(top_at)
        .map_err(failed)?
        .ok_or_else(|| format!("{top_at} isn't there"))?;
    let uuid = sys::fs_uuid(top.as_raw_fd()).map_err(failed)?;
    let id = sys::subvol_id(top.as_raw_fd()).map_err(failed)?;
    if !uuid.eq_ignore_ascii_case(&p.uuid) || id != TOP_ID {
        return Err(format!(
            "{} mounted there is btrfs {uuid}'s subvolume {id}, not its top level",
            p.device
        ));
    }
    match mount_at(top_at)? {
        Some(m) if m.fstype == "btrfs" && m.root == "/" => Ok(top),
        m => Err(format!("{top_at}: the mount there is {m:?}")),
    }
}

/// `/.bko-backup-snap` in TOP, made when it is missing.
fn snaps_folder(top: &File) -> Result<File, String> {
    let failed = |e: String| format!("/{BTRFS_DIR}: {e}");
    let Some(snaps) = open_in(top, BTRFS_DIR).map_err(|e| failed(e.to_string()))? else {
        return make_private(top, BTRFS_DIR);
    };
    // Left by an earlier run and not swept: only a folder of root's alone
    // is used.
    closed(&snaps).map_err(failed)?;
    Ok(snaps)
}

/// The snapshot of S, a subvolume under TOP, made in `STAMP_DIR`: read-only,
/// but the top level's, which `finish_snapshot` has yet to change.
fn create_snapshot(top: &File, s: &Subvol, stamp_dir: &File) -> Result<(), String> {
    // autorewritten
    let source = subvolume(top, &s.path, s.id)?;
    sys::snap_create(
        stamp_dir.as_raw_fd(),
        &s.id.to_string(),
        source.as_raw_fd(),
        s.id != TOP_ID,
    )
    .map_err(|e| {
        let path = if s.path.is_empty() {
            "<top level>"
        } else {
            &s.path
        };
        format!("subvolume {} ({path}) can't be snapshotted: {e}", s.id)
    })
}

/// The snapshot of subvolume ID in `STAMP_DIR` checked to be one.  The top
/// level's is first given its root directory's times in `ROOT_BEFORE`, and
/// made read-only.
fn finish_snapshot(
    stamp_dir: &File,
    id: u64,
    root_before: Option<&std::fs::Metadata>,
) -> Result<(), String> {
    // autorewritten
    let snap = open_in(stamp_dir, &id.to_string())
        .map_err(|e| format!("its snapshot of {id}: {e}"))?
        .ok_or_else(|| format!("its snapshot of {id} isn't there"))?;
    if id == TOP_ID {
        if let Some(before) = root_before {
            put_times_back(&snap, before).map_err(|e| {
                format!("the top level's snapshot: its root's times can't be put back: {e}")
            })?;
        }
        sys::set_readonly(snap.as_raw_fd())
            .map_err(|e| format!("the top level's snapshot can't be made read-only: {e}"))?;
    }
    if snap.metadata().map_err(|e| e.to_string())?.ino() != sys::BTRFS_SUBVOL_ROOT_INO {
        return Err(format!("its snapshot of {id} isn't a subvolume"));
    }
    Ok(())
}

/// The atime and mtime in BEFORE put on DIR, each if it could be read.
fn put_times_back(dir: &File, before: &std::fs::Metadata) -> std::io::Result<()> {
    let mut times = std::fs::FileTimes::new();
    if let Ok(atime) = before.accessed() {
        times = times.set_accessed(atime);
    }
    if let Ok(mtime) = before.modified() {
        times = times.set_modified(mtime);
    }
    dir.set_times(times)
}

impl Made {
    /// Step 5 for P, once `snap` made its snapshots: the views, put in
    /// TAKEN.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn views(&mut self, p: &FsPlan, taken: &mut Taken) -> Result<(), String> {
        self.make_views(p, taken)
            .map_err(|e| format!("btrfs {}: {e}", p.uuid))
    }

    fn make_views(&mut self, p: &FsPlan, taken: &mut Taken) -> Result<(), String> {
        // autorewritten
        use std::collections::btree_map::{BTreeMap, Entry};
        let fs = self
            .fss
            .iter_mut()
            .find(|f| f.uuid == p.uuid && !f.viewed)
            .ok_or("its snapshots weren't made")?;
        fs.viewed = true;
        let (Some(top), Some(stamp_dir)) = (&fs.top, &fs.stamp_dir) else {
            return Err("its top level isn't held".into());
        };
        // One per subvolume, shared by its binds.
        let mut views = BTreeMap::new();
        for b in &p.binds {
            // An entry read live is bound from its own mount.
            if b.entry && !b.snapshot {
                continue;
            }
            let view = match views.entry((b.id, b.snapshot)) {
                Entry::Occupied(made) => made.into_mut(),
                Entry::Vacant(missing) => {
                    let (from, root) = bind_source(top, stamp_dir, &fs.stamp, b)?;
                    let at = bind_view(&mut self.views, &from, &root)?;
                    missing.insert(View {
                        at,
                        root,
                        snapshot: b.snapshot,
                        unmounted: false,
                    })
                }
            };
            if b.entry {
                taken.entries.insert(b.path.clone(), view.clone());
            } else {
                taken.nested.push((b.path.clone(), view.clone()));
            }
        }
        Ok(())
    }
}

/// What B is to show, and its path from the top level: the subvolume's
/// snapshot in `STAMP_DIR` (the run STAMP's), or itself, live, under TOP.
fn bind_source(
    top: &File,
    stamp_dir: &File,
    stamp: &str,
    b: &Bind,
) -> Result<(File, String), String> {
    // autorewritten
    if !b.snapshot {
        let live = subvolume(top, &b.subvol, b.id)?;
        return Ok((live, format!("/{}", b.subvol)));
    }
    let snap = open_in(stamp_dir, &b.id.to_string())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("its snapshot of {} isn't there", b.id))?;
    Ok((snap, format!("/{BTRFS_DIR}/{stamp}/{}", b.id)))
}

/// The next view, noted in VIEWS once it is mounted: the subvolume FROM
/// holds, ROOT in its file system, bound read-only and private.  Returns
/// its place.
fn bind_view(views: &mut Vec<String>, from: &File, root: &str) -> Result<String, String> {
    // autorewritten
    let at = format!("{VIEW_DIR}/{}", views.len());
    make_dir_700(Path::new(&at))?;
    sys::mount(Some(&fd_path(from)), &at, None, sys::MS_BIND, None)
        .map_err(|e| format!("{at}: {e}"))?;
    views.push(at.clone());
    // A second call: a new bind mount ignores these flags.
    let restrict = sys::MS_REMOUNT
        | sys::MS_BIND
        | sys::MS_RDONLY
        | sys::MS_NOSUID
        | sys::MS_NODEV
        | sys::MS_NOEXEC;
    sys::mount(None, &at, None, restrict, None)
        .map_err(|e| format!("{at} can't be made read-only: {e}"))?;
    sys::mount(None, &at, None, sys::MS_PRIVATE, None)
        .map_err(|e| format!("{at} can't be made private: {e}"))?;
    match mount_at(&at)? {
        Some(m)
            if m.fstype == "btrfs" && m.root == root && m.options.split(',').any(|o| o == "ro") =>
        {
            Ok(at)
        }
        m => Err(format!("{at}: the view of {root} is {m:?}")),
    }
}

impl Made {
    /// Everything taken away (the tree released first: nothing may hold a
    /// view); what is said.  Again: nothing.
    pub fn release(&mut self) -> Vec<String> {
        // autorewritten
        let mut out = Vec::new();
        for at in self.views.drain(..).rev() {
            // Whatever is stacked there, to the last.
            while let Ok(Some(_)) = mount_at(&at) {
                if let Err(e) = sys::umount2(&at, sys::MNT_DETACH) {
                    out.push(format!("{at}: {e}"));
                    break;
                }
            }
            let _ = std::fs::remove_dir(&at);
        }
        let _ = std::fs::remove_dir(VIEW_DIR);
        for fs in self.fss.drain(..).rev() {
            fs.release(&mut out);
        }
        let _ = std::fs::remove_dir(TOP_DIR);
        out
    }
}

impl MadeFs {
    /// Its snapshots deleted, their folders removed, its top level
    /// unmounted; what is said put in OUT.  Each folder held is closed as
    /// soon as it is done with: the top level is unmounted lazily, and a
    /// descriptor still open would keep the file system mounted.
    fn release(self, out: &mut Vec<String>) {
        // autorewritten
        let shown = format!("btrfs {}", self.uuid);
        let mut removed = 0;
        if let Some(stamp_dir) = self.stamp_dir {
            for id in self.made.iter().rev() {
                match delete_snapshot(&stamp_dir, &id.to_string()) {
                    Ok(()) => removed += 1,
                    Err(e) => out.push(format!(
                        "{shown}: its snapshot /{BTRFS_DIR}/{}/{id} can't be deleted ({e}): the next run sweeps it",
                        self.stamp
                    )),
                }
            }
        }
        // A folder goes only when it is empty: a snapshot left in it is the
        // next run's to sweep, and anything else there isn't this run's.
        if let Some(snaps) = self.snaps {
            let _ = std::fs::remove_dir(format!("{}/{}", fd_path(&snaps), self.stamp));
        }
        if let Some(top) = self.top {
            let _ = std::fs::remove_dir(format!("{}/{BTRFS_DIR}", fd_path(&top)));
        }
        if removed > 0 {
            out.push(format!(
                "{shown}: {removed} snapshot{} removed",
                if removed == 1 { "" } else { "s" }
            ));
        }
        if self.mounted {
            if let Err(e) = sys::umount2(&self.top_at, sys::MNT_DETACH) {
                out.push(format!("{}: {e}", self.top_at));
            }
        }
        let _ = std::fs::remove_dir(&self.top_at);
    }
}

/// The snapshot NAME in the folder DIR holds deleted; while it is busy, ten
/// more tries, half a second apart.
fn delete_snapshot(dir: &File, name: &str) -> std::io::Result<()> {
    // autorewritten
    const EBUSY: i32 = 16;
    let mut tries_left = 10;
    loop {
        match sys::snap_destroy(dir.as_raw_fd(), name) {
            Err(e) if e.raw_os_error() == Some(EBUSY) && tries_left > 0 => {
                tries_left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            done => return done,
        }
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// None of these may mount anything or touch a snapshot, whoever runs them,
/// on a btrfs or not: a run's stamp never goes to `snap`, no bind here has
/// what its view would show, and no `MadeFs` has a mount or a snapshot.
#[cfg(test)]
mod tests {
    use super::super::btrfs::{Bind, Subvol};
    use super::*;
    use bko_holt::testutil::TempDir;
    use std::os::unix::fs::{PermissionsExt, symlink};

    const STAMP: &str = "20261221-101500";
    const NOT_A_DIR: &str = "Not a directory (os error 20)";

    fn text(p: &Path) -> String {
        p.display().to_string()
    }

    fn hold(p: &Path) -> File {
        open_dir(&text(p)).unwrap().unwrap()
    }

    fn chmod(p: &Path, mode: u32) {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(p: &Path) -> u32 {
        std::fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    fn inode(p: &Path) -> u64 {
        std::fs::symlink_metadata(p).unwrap().ino()
    }

    fn held_inode(f: &File) -> u64 {
        f.metadata().unwrap().ino()
    }

    fn not_closed(uid: u32, mode: u32) -> String {
        format!("not a folder of root's closed to others (owner {uid}, mode {mode:o})")
    }

    /// What `closed` says of a folder of UID's whose MODE is good: only
    /// root's will do.
    fn closed_if_root(uid: u32, mode: u32) -> Result<(), String> {
        if uid == 0 {
            return Ok(());
        }
        Err(not_closed(uid, mode))
    }

    fn plan(binds: Vec<Bind>) -> FsPlan {
        // autorewritten
        FsPlan {
            uuid: "u-1".into(),
            device: "/dev/none".into(),
            snapshots: vec![Subvol {
                id: 256,
                path: "home".into(),
            }],
            binds,
            entries: vec!["/home".into()],
            top_sources: vec![],
            said: vec![],
        }
    }

    fn bind(id: u64, subvol: &str, entry: bool, snapshot: bool) -> Bind {
        Bind {
            path: format!("/{subvol}"),
            id,
            subvol: subvol.into(),
            entry,
            snapshot,
        }
    }

    /// A file system's part with nothing held, its top level to be mounted at
    /// `top_at`.
    fn part(uuid: &str, top_at: &Path) -> MadeFs {
        // autorewritten
        MadeFs {
            uuid: uuid.into(),
            top_at: text(top_at),
            mounted: false,
            top: None,
            snaps: None,
            stamp: STAMP.into(),
            stamp_dir: None,
            made: vec![],
            viewed: false,
        }
    }

    /// The same with the run's folders made in TOP, and held.
    fn part_held(uuid: &str, top_at: &Path, top: &Path) -> MadeFs {
        let snaps = top.join(BTRFS_DIR);
        std::fs::create_dir_all(snaps.join(STAMP)).unwrap();
        MadeFs {
            top: Some(hold(top)),
            stamp_dir: Some(hold(&snaps.join(STAMP))),
            snaps: Some(hold(&snaps)),
            ..part(uuid, top_at)
        }
    }

    /// Which parts `views` had its turn with.
    fn viewed(made: &Made) -> Vec<bool> {
        made.fss.iter().map(|fs| fs.viewed).collect()
    }

    #[test]
    fn only_a_directory_is_opened() {
        // autorewritten
        let t = TempDir::new("bkob-open");
        let at = |name: &str| t.path().join(name);
        std::fs::create_dir(at("d")).unwrap();
        std::fs::write(at("file"), "").unwrap();
        symlink("d", at("link")).unwrap();
        symlink("none", at("dangling")).unwrap();
        let dir = hold(t.path());
        for (name, want) in [
            ("d", Ok(Some(inode(&at("d"))))),
            ("none", Ok(None)),
            ("file", Err(NOT_A_DIR)),
            ("link", Err(NOT_A_DIR)),
            ("dangling", Err(NOT_A_DIR)),
            ("file/x", Err(NOT_A_DIR)),
        ] {
            let want = want.map_err(str::to_string);
            for opened in [open_dir(&text(&at(name))), open_in(&dir, name)] {
                let got = opened
                    .map(|f| f.as_ref().map(held_inode))
                    .map_err(|e| e.to_string());
                assert_eq!(got, want, "{name}");
            }
        }
    }

    #[test]
    fn a_held_folder_is_used_wherever_it_went() {
        // autorewritten
        let t = TempDir::new("bkob-held");
        let [old, new] = ["old", "new"].map(|n| t.path().join(n));
        std::fs::create_dir_all(old.join("mine")).unwrap();
        let mine = inode(&old.join("mine"));
        let dir = hold(&old);
        std::fs::rename(&old, &new).unwrap();
        for name in ["mine", "other"] {
            std::fs::create_dir_all(old.join(name)).unwrap();
        }
        let path = std::fs::canonicalize(fd_path(&dir)).unwrap();
        assert_eq!(path, new.canonicalize().unwrap());
        assert_eq!(held_inode(&open_in(&dir, "mine").unwrap().unwrap()), mine);
        assert!(open_in(&dir, "other").unwrap().is_none());
        let _ = make_private(&dir, "made");
        assert_eq!([&new, &old].map(|d| d.join("made").exists()), [true, false]);
    }

    #[test]
    fn subvolume_never_reached_through_a_link() {
        // autorewritten
        let t = TempDir::new("bkob-way");
        std::fs::create_dir_all(t.path().join("a/b")).unwrap();
        std::fs::write(t.path().join("a/file"), "").unwrap();
        symlink("a", t.path().join("link")).unwrap();
        let top = hold(t.path());
        for (path, why) in [
            ("none", "none isn't there"),
            ("a/none/b", "a/none/b isn't there"),
            ("/a//none/", "/a//none/ isn't there"),
            ("link", "link: Not a directory (os error 20)"),
            ("link/b", "link/b: Not a directory (os error 20)"),
            ("a/file", "a/file: Not a directory (os error 20)"),
            ("a/file/b", "a/file/b: Not a directory (os error 20)"),
        ] {
            assert_eq!(subvolume(&top, path, 256).unwrap_err(), why);
        }
    }

    #[test]
    fn a_plain_directory_is_no_subvolume() {
        // autorewritten
        let t = TempDir::new("bkob-plain");
        std::fs::create_dir_all(t.path().join("a/b")).unwrap();
        let top = hold(t.path());
        for (path, at, id) in [("", "", 7), ("a/b", "a/b", 257), ("/a//b/", "a/b", 257)] {
            let inode = inode(&t.path().join(at));
            let not_it = format!(" (inode {inode}) now, not the dump's subvolume {id}");
            let e = subvolume(&top, path, id).unwrap_err();
            // Off btrfs it has no subvolume ID; on one it has its subvolume's,
            // which may be the very one asked for: its inode tells.
            let on_btrfs = e.starts_with(&format!("/{path} is subvolume ")) && e.ends_with(&not_it);
            assert!(on_btrfs || e.starts_with(&format!("{path}: ")), "{e}");
        }
    }

    #[test]
    fn only_a_folder_of_roots_alone_is_closed() {
        // autorewritten
        let t = TempDir::new("bkob-closed");
        let [d, file] = ["d", "file"].map(|n| t.path().join(n));
        std::fs::create_dir(&d).unwrap();
        std::fs::write(&file, "").unwrap();
        let uid = std::fs::metadata(&d).unwrap().uid();
        let refused = |p: &Path, mode: u32| {
            chmod(p, mode);
            assert_eq!(closed(&File::open(p).unwrap()), Err(not_closed(uid, mode)));
        };
        for mode in [0o755, 0o750, 0o740, 0o720, 0o710, 0o704, 0o702, 0o701] {
            refused(&d, mode);
        }
        refused(&d, 0o1777);
        refused(&file, 0o700);
        for mode in [0o500, 0o1700, 0o700] {
            chmod(&d, mode);
            assert_eq!(closed(&hold(&d)), closed_if_root(uid, mode));
        }
    }

    #[test]
    fn private_folder_made_once() {
        // autorewritten
        let t = TempDir::new("bkob-private");
        let d = t.path().join("d");
        let dir = hold(t.path());
        let made = make_private(&dir, "d").map(|f| held_inode(&f));
        // Whoever isn't root is refused only once it is made.
        let m = std::fs::metadata(&d).unwrap();
        let want = closed_if_root(m.uid(), 0o700).map(|()| m.ino());
        assert_eq!(made, want.map_err(|e| format!("d: {e}")));
        assert_eq!(mode(&d), 0o700);
        // What is there already is never taken for it.
        chmod(&d, 0o755);
        std::fs::write(t.path().join("file"), "").unwrap();
        symlink("d", t.path().join("link")).unwrap();
        for name in ["d", "file", "link"] {
            let again = make_private(&dir, name).unwrap_err();
            assert_eq!(again, format!("{name}: File exists (os error 17)"));
        }
        assert_eq!(mode(&d), 0o755, "one already there was changed");
        let below = make_private(&dir, "none/d").unwrap_err();
        assert_eq!(below, "none/d: No such file or directory (os error 2)");
    }

    #[test]
    fn missing_folders_made_0700() {
        // autorewritten
        let t = TempDir::new("bkob-dirs");
        let [a, b, file] = ["a", "a/b", "file"].map(|n| t.path().join(n));
        make_dir_700(&b).unwrap();
        assert_eq!([mode(&a), mode(&b)], [0o700, 0o700]);
        chmod(&b, 0o755);
        assert_eq!(make_dir_700(&b), Ok(()));
        assert_eq!(mode(&b), 0o755, "one already there was changed");
        std::fs::write(&file, "").unwrap();
        let below = file.join("x");
        let want = format!("{}: {NOT_A_DIR}", below.display());
        assert_eq!(make_dir_700(&below), Err(want));
    }

    #[test]
    fn mount_found_only_at_its_very_place() {
        let m = mount_at("/proc").unwrap().unwrap();
        assert_eq!((&*m.target, &*m.fstype), ("/proc", "proc"));
        let t = TempDir::new("bkob-mount");
        for at in ["/proc/", "proc", "/proc/self", "", &text(t.path())] {
            assert_eq!(mount_at(at), Ok(None), "{at:?}");
        }
    }

    #[test]
    fn nothing_made_for_a_stamp_that_isnt_a_runs() {
        // autorewritten
        let t = TempDir::new("bkob-stamp");
        for (stamp, shown) in [
            ("", r#""""#),
            ("20261221", r#""20261221""#),
            ("20261221-101500/..", r#""20261221-101500/..""#),
            (
                "bko-backup-20261221-101500",
                r#""bko-backup-20261221-101500""#,
            ),
            ("20261221-101500\n", r#""20261221-101500\n""#),
        ] {
            let want = Err(format!("btrfs u-1: {shown} isn't a run's stamp"));
            let mut say = |said: &str| panic!("said {said}");
            let mut made = Made::default();
            assert_eq!(made.snap(0, &plan(vec![]), stamp, &mut say), want);
            assert!(made.is_empty());
            // `take` ends there: the views aren't tried.
            made.fss.push(part("u-1", &t.path().join("none")));
            let mut taken = Taken::default();
            let took = made.take(0, &plan(vec![]), stamp, &mut taken, &mut say);
            assert_eq!(took, want);
            assert_eq!(viewed(&made), [false]);
        }
    }

    #[test]
    fn views_need_what_snap_holds() {
        // autorewritten
        let t = TempDir::new("bkob-unheld");
        let none = t.path().join("none");
        let mut taken = Taken::default();
        let mut views = |made: &mut Made| made.views(&plan(vec![]), &mut taken);
        let not_made = || Err("btrfs u-1: its snapshots weren't made".to_string());
        let not_held = || Err("btrfs u-1: its top level isn't held".to_string());
        assert_eq!(views(&mut Made::default()), not_made());

        // Another file system's part, and three of this one's: without the top
        // level, whole, and with the top level alone.
        let mut no_top = part_held("u-1", &none, t.path());
        no_top.top = None;
        let mut only_top = part("u-1", &none);
        only_top.top = Some(hold(t.path()));
        let mut made = Made {
            fss: vec![
                part_held("U-1", &none, t.path()),
                no_top,
                part_held("u-1", &none, t.path()),
                only_top,
            ],
            views: vec![],
        };
        // Each has its turn once, whatever came of it, and never another's.
        for (want, had) in [
            (not_held(), [false, true, false, false]),
            (Ok(()), [false, true, true, false]),
            (not_held(), [false, true, true, true]),
            (not_made(), [false, true, true, true]),
        ] {
            assert_eq!(views(&mut made), want);
            assert_eq!(viewed(&made), had);
        }
    }

    #[test]
    fn no_view_without_its_subvolume() {
        // autorewritten
        let t = TempDir::new("bkob-views");
        let none = t.path().join("none");
        let snaps = t.path().join(BTRFS_DIR).join(STAMP);
        std::fs::create_dir_all(&snaps).unwrap();
        std::fs::write(snaps.join("300"), "").unwrap();
        // It leads nowhere: followed, it would still not be mounted.
        symlink("nowhere", snaps.join("301")).unwrap();
        let views = |binds| {
            let mut made = Made {
                fss: vec![part_held("u-1", &none, t.path())],
                views: vec![],
            };
            let mut taken = Taken::default();
            let r = made.views(&plan(binds), &mut taken);
            assert_eq!(made.views, [""; 0]);
            assert_eq!(taken, Taken::default());
            r
        };
        assert_eq!(views(vec![]), Ok(()));
        // An entry read live has its own mount: its subvolume isn't looked for.
        let live_entry = || bind(256, "home", true, false);
        assert_eq!(views(vec![live_entry()]), Ok(()));
        for (b, why) in [
            (
                bind(256, "home", true, true),
                "its snapshot of 256 isn't there",
            ),
            (
                bind(257, "home/c", false, true),
                "its snapshot of 257 isn't there",
            ),
            (bind(300, "srv", true, true), NOT_A_DIR),
            (bind(301, "srv", true, true), NOT_A_DIR),
            (bind(258, "swap", false, false), "swap isn't there"),
        ] {
            let want = Err(format!("btrfs u-1: {why}"));
            assert_eq!(views(vec![live_entry(), b]), want);
        }
    }

    #[test]
    fn released_once_the_last_made_first() {
        // autorewritten
        let t = TempDir::new("bkob-release");
        let at = |name: &str| t.path().join(name);
        // Each is in the one before it, so only this order removes them all.
        std::fs::create_dir_all(at("top0/top1/view0/view1")).unwrap();
        std::fs::create_dir(at("fs")).unwrap();
        let mut made = Made {
            fss: vec![
                part_held("u-1", &at("top0"), &at("fs")),
                part("u-2", &at("top0/top1")),
            ],
            views: ["top0/top1/view0", "top0/top1/view0/view1"]
                .map(|v| text(&at(v)))
                .to_vec(),
        };
        assert!(!made.is_empty());
        assert_eq!(made.release(), [""; 0]);
        assert!(made.is_empty());
        let left = ["top0", "fs", "fs/.bko-backup-snap"].map(|p| at(p).exists());
        assert_eq!(left, [false, true, false]);
        assert_eq!(made.release(), [""; 0]);
    }

    #[test]
    fn either_part_left_is_something_to_release() {
        let t = TempDir::new("bkob-left");
        let none = t.path().join("none");
        let mut fs = Made::default();
        fs.fss.push(part("u-1", &none));
        let mut view = Made::default();
        view.views.push(text(&none));
        let empty = [Made::default(), fs, view].map(|made| made.is_empty());
        assert_eq!(empty, [true, false, false]);
    }

    #[test]
    fn folders_not_held_or_not_empty_are_left() {
        // autorewritten
        type Change = fn(&mut MadeFs, &Path);
        let t = TempDir::new("bkob-kept");
        let cases: [(&str, Change, [bool; 2]); 5] = [
            // What is left: the runs' folder, this run's in it.
            ("top", |fs, _| fs.top = None, [true, false]),
            ("snaps", |fs, _| fs.snaps = None, [true, true]),
            (
                // The run's folder was there already: another's, not held.
                "there",
                |fs, _| (fs.snaps, fs.stamp_dir) = (None, None),
                [true, true],
            ),
            (
                "used",
                |_, snaps| std::fs::write(snaps.join(STAMP).join("x"), "").unwrap(),
                [true, true],
            ),
            (
                "another",
                |_, snaps| std::fs::create_dir(snaps.join("20261220-101500")).unwrap(),
                [true, false],
            ),
        ];
        for (name, change, left) in cases {
            let top = t.path().join(name);
            let snaps = top.join(BTRFS_DIR);
            std::fs::create_dir(&top).unwrap();
            let mut fs = part_held("u-1", &t.path().join("none"), &top);
            change(&mut fs, &snaps);
            let mut made = Made::default();
            made.fss.push(fs);
            assert_eq!(made.release(), [""; 0], "{name}");
            assert_eq!([snaps.exists(), snaps.join(STAMP).exists()], left, "{name}");
        }
    }

    #[test]
    fn released_wherever_it_is_moved() {
        // autorewritten
        let t = TempDir::new("bkob-moved");
        let [none, old, new] = ["none", "old", "new"].map(|n| t.path().join(n));
        let mut made = Made {
            fss: vec![part_held("u-1", &none, &old)],
            views: vec![],
        };
        std::fs::rename(&old, &new).unwrap();
        // Another's folders take the place of the run's.
        let others = old.join(BTRFS_DIR).join(STAMP);
        std::fs::create_dir_all(&others).unwrap();
        assert_eq!(made.release(), [""; 0]);
        let left = [&new, &new.join(BTRFS_DIR), &others].map(|p| p.exists());
        assert_eq!(left, [true, false, true]);
    }

    #[test]
    fn dropped_is_released() {
        // autorewritten
        let t = TempDir::new("bkob-drop");
        let [view, top_at, fs] = ["view", "top", "fs"].map(|n| t.path().join(n));
        for d in [&view, &top_at, &fs] {
            std::fs::create_dir(d).unwrap();
        }
        drop(Made {
            fss: vec![part_held("u-1", &top_at, &fs)],
            views: vec![text(&view)],
        });
        let left = [&view, &top_at, &fs.join(BTRFS_DIR)].map(|p| p.exists());
        assert_eq!(left, [false; 3]);
    }
}
