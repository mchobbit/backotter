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
use super::btrfs::{FsPlan, TOP_ID};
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
    top_at: String,
    mounted: bool,
    top: Option<File>,
    snaps: Option<File>,
    stamp: String,
    stamp_dir: Option<File>,
    /// The snapshots made, by their name (the source's subvolume ID).
    made: Vec<u64>,
    /// Its views made.
    viewed: bool,
}

/// What a run made, until it is released.
#[derive(Debug, Default)]
pub struct Made {
    fss: Vec<MadeFs>,
    views: Vec<String>,
}

impl Made {
    /// Whether anything is left to release.
    pub fn is_empty(&self) -> bool {
        self.fss.is_empty() && self.views.is_empty()
    }

    /// Group K's snapshots (P) made for the run STAMP, and its views put
    /// in TAKEN; each step said.  What it made stays held here for
    /// `release`, whatever it returns.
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
        self.snap(k, p, stamp, say)?;
        self.views(p, taken)
    }

    /// Steps 1 to 4 for group K (P) of the run STAMP: its snapshots.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    #[allow(
        clippy::too_many_lines,
        reason = "the steps of the module doc, in order"
    )]
    pub fn snap(
        &mut self,
        k: usize,
        p: &FsPlan,
        stamp: &str,
        say: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        let shown = format!("btrfs {}", p.uuid);
        let fail = |e: String| format!("{shown}: {e}");
        if !crate::sweep::is_ours(&crate::sweep::snap_name(stamp)) {
            return Err(fail(format!("{stamp:?} isn't a run's stamp")));
        }
        let top_at = format!("{TOP_DIR}/{k}");
        make_dir_700(Path::new(&top_at)).map_err(fail)?;
        self.fss.push(MadeFs {
            uuid: p.uuid.clone(),
            top_at: top_at.clone(),
            mounted: false,
            top: None,
            snaps: None,
            stamp: stamp.to_string(),
            stamp_dir: None,
            made: Vec::new(),
            viewed: false,
        });
        let i = self.fss.len() - 1;
        // 1. The top level.
        sys::mount(
            Some(&p.device),
            &top_at,
            Some("btrfs"),
            sys::MS_NODEV | sys::MS_NOSUID | sys::MS_NOEXEC | sys::MS_NOATIME,
            Some("subvolid=5"),
        )
        .map_err(|e| {
            fail(format!(
                "its top level (subvolid 5 of {}) can't be mounted: {e}",
                p.device
            ))
        })?;
        self.fss[i].mounted = true;
        let top = open_dir(&top_at)
            .map_err(|e| fail(format!("{top_at}: {e}")))?
            .ok_or_else(|| fail(format!("{top_at} isn't there")))?;
        let uuid = sys::fs_uuid(top.as_raw_fd()).map_err(|e| fail(format!("{top_at}: {e}")))?;
        let id = sys::subvol_id(top.as_raw_fd()).map_err(|e| fail(format!("{top_at}: {e}")))?;
        if !uuid.eq_ignore_ascii_case(&p.uuid) || id != TOP_ID {
            return Err(fail(format!(
                "{} mounted there is btrfs {uuid}'s subvolume {id}, not its top level",
                p.device
            )));
        }
        match mount_at(&top_at).map_err(fail)? {
            Some(m) if m.fstype == "btrfs" && m.root == "/" => {}
            m => return Err(fail(format!("{top_at}: the mount there is {m:?}"))),
        }
        // 2. A top-level source's root directory, before anything is made.
        let top_times = if p.top_sources.is_empty() {
            None
        } else {
            let m = top.metadata().map_err(|e| fail(e.to_string()))?;
            Some((m.accessed(), m.modified()))
        };
        // 3. The folders.
        let snaps =
            match open_in(&top, BTRFS_DIR).map_err(|e| fail(format!("/{BTRFS_DIR}: {e}")))? {
                Some(f) => {
                    // Left by an earlier run and not swept: only a folder of
                    // root's alone is used.
                    closed(&f).map_err(|e| fail(format!("/{BTRFS_DIR}: {e}")))?;
                    f
                }
                None => make_private(&top, BTRFS_DIR).map_err(fail)?,
            };
        self.fss[i].top = Some(top.try_clone().map_err(|e| fail(e.to_string()))?);
        let stamp_dir =
            make_private(&snaps, stamp).map_err(|e| fail(format!("/{BTRFS_DIR}/{e}")))?;
        self.fss[i].snaps = Some(snaps);
        self.fss[i].stamp_dir = Some(stamp_dir.try_clone().map_err(|e| fail(e.to_string()))?);
        // 4. The snapshots, one after another.
        for s in &p.snapshots {
            let src = subvolume(&top, &s.path, s.id).map_err(fail)?;
            let name = s.id.to_string();
            let top_level = s.id == TOP_ID;
            sys::snap_create(stamp_dir.as_raw_fd(), &name, src.as_raw_fd(), !top_level).map_err(
                |e| {
                    fail(format!(
                        "subvolume {} ({}) can't be snapshotted: {e}",
                        s.id,
                        if s.path.is_empty() {
                            "<top level>"
                        } else {
                            &s.path
                        }
                    ))
                },
            )?;
            self.fss[i].made.push(s.id);
            let snap = open_in(&stamp_dir, &name)
                .map_err(|e| fail(format!("its snapshot of {}: {e}", s.id)))?
                .ok_or_else(|| fail(format!("its snapshot of {} isn't there", s.id)))?;
            if top_level {
                if let Some((a, m)) = &top_times {
                    let mut t = std::fs::FileTimes::new();
                    if let Ok(a) = a {
                        t = t.set_accessed(*a);
                    }
                    if let Ok(m) = m {
                        t = t.set_modified(*m);
                    }
                    snap.set_times(t).map_err(|e| {
                        fail(format!(
                            "the top level's snapshot: its root's times can't be put back: {e}"
                        ))
                    })?;
                }
                sys::set_readonly(snap.as_raw_fd()).map_err(|e| {
                    fail(format!(
                        "the top level's snapshot can't be made read-only: {e}"
                    ))
                })?;
            }
            let m = snap.metadata().map_err(|e| fail(e.to_string()))?;
            if m.ino() != sys::BTRFS_SUBVOL_ROOT_INO {
                return Err(fail(format!("its snapshot of {} isn't a subvolume", s.id)));
            }
        }
        say(&format!(
            "{shown}: {} read-only snapshot{} made in /{BTRFS_DIR}/{stamp} ({})",
            p.snapshots.len(),
            if p.snapshots.len() == 1 { "" } else { "s" },
            p.entries.join(", ")
        ));
        Ok(())
    }

    /// Step 5 for P, once `snap` made its snapshots: the views, put in
    /// TAKEN.
    ///
    /// # Errors
    ///
    /// Why a step failed.
    pub fn views(&mut self, p: &FsPlan, taken: &mut Taken) -> Result<(), String> {
        let shown = format!("btrfs {}", p.uuid);
        let fail = |e: String| format!("{shown}: {e}");
        let Some(i) = self.fss.iter().position(|f| f.uuid == p.uuid && !f.viewed) else {
            return Err(fail("its snapshots weren't made".into()));
        };
        self.fss[i].viewed = true;
        let (Some(top), Some(stamp_dir)) = (
            self.fss[i].top.as_ref().and_then(|f| f.try_clone().ok()),
            self.fss[i]
                .stamp_dir
                .as_ref()
                .and_then(|f| f.try_clone().ok()),
        ) else {
            return Err(fail("its top level isn't held".into()));
        };
        let stamp = self.fss[i].stamp.clone();
        // 5. The views: one per subvolume, shared by its binds.
        let mut views: std::collections::BTreeMap<(u64, bool), View> =
            std::collections::BTreeMap::new();
        for b in &p.binds {
            if b.entry && !b.snapshot {
                continue;
            }
            let v = if let Some(v) = views.get(&(b.id, b.snapshot)) {
                v.clone()
            } else {
                let (from, root) = if b.snapshot {
                    let f = open_in(&stamp_dir, &b.id.to_string())
                        .map_err(|e| fail(e.to_string()))?
                        .ok_or_else(|| fail(format!("its snapshot of {} isn't there", b.id)))?;
                    (f, format!("/{BTRFS_DIR}/{stamp}/{}", b.id))
                } else {
                    (
                        subvolume(&top, &b.subvol, b.id).map_err(fail)?,
                        format!("/{}", b.subvol),
                    )
                };
                let at = format!("{VIEW_DIR}/{}", self.views.len());
                make_dir_700(Path::new(&at)).map_err(fail)?;
                sys::mount(Some(&fd_path(&from)), &at, None, sys::MS_BIND, None)
                    .map_err(|e| fail(format!("{at}: {e}")))?;
                self.views.push(at.clone());
                sys::mount(
                    None,
                    &at,
                    None,
                    sys::MS_REMOUNT
                        | sys::MS_BIND
                        | sys::MS_RDONLY
                        | sys::MS_NOSUID
                        | sys::MS_NODEV
                        | sys::MS_NOEXEC,
                    None,
                )
                .map_err(|e| fail(format!("{at} can't be made read-only: {e}")))?;
                sys::mount(None, &at, None, sys::MS_PRIVATE, None)
                    .map_err(|e| fail(format!("{at} can't be made private: {e}")))?;
                match mount_at(&at).map_err(fail)? {
                    Some(m)
                        if m.fstype == "btrfs"
                            && m.root == root
                            && m.options.split(',').any(|o| o == "ro") => {}
                    m => {
                        return Err(fail(format!("{at}: the view of {root} is {m:?}")));
                    }
                }
                let v = View {
                    at,
                    root,
                    snapshot: b.snapshot,
                    unmounted: false,
                };
                views.insert((b.id, b.snapshot), v.clone());
                v
            };
            if b.entry {
                taken.entries.insert(b.path.clone(), v);
            } else {
                taken.nested.push((b.path.clone(), v));
            }
        }
        Ok(())
    }

    /// Everything taken away (the tree released first: nothing may hold a
    /// view); what is said.  Again: nothing.
    pub fn release(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for at in self.views.drain(..).rev() {
            while mount_at(&at).ok().flatten().is_some() {
                if let Err(e) = sys::umount2(&at, sys::MNT_DETACH) {
                    out.push(format!("{at}: {e}"));
                    break;
                }
            }
            let _ = std::fs::remove_dir(&at);
        }
        let _ = std::fs::remove_dir(VIEW_DIR);
        for mut f in self.fss.drain(..).rev() {
            let shown = format!("btrfs {}", f.uuid);
            let mut removed = 0;
            if let Some(dir) = &f.stamp_dir {
                for id in f.made.drain(..).rev() {
                    let name = id.to_string();
                    let mut tries = 0;
                    loop {
                        match sys::snap_destroy(dir.as_raw_fd(), &name) {
                            Ok(()) => {
                                removed += 1;
                                break;
                            }
                            Err(e) if e.raw_os_error() == Some(16) && tries < 10 => {
                                tries += 1;
                                std::thread::sleep(std::time::Duration::from_millis(500));
                            }
                            Err(e) => {
                                out.push(format!(
                                    "{shown}: its snapshot /{BTRFS_DIR}/{}/{name} can't be deleted ({e}): the next run sweeps it",
                                    f.stamp
                                ));
                                break;
                            }
                        }
                    }
                }
            }
            f.stamp_dir = None;
            if let Some(s) = &f.snaps {
                let _ = std::fs::remove_dir(format!("{}/{}", fd_path(s), f.stamp));
            }
            f.snaps = None;
            if let Some(t) = &f.top {
                let _ = std::fs::remove_dir(format!("{}/{BTRFS_DIR}", fd_path(t)));
            }
            f.top = None;
            if removed > 0 {
                out.push(format!(
                    "{shown}: {removed} snapshot{} removed",
                    if removed == 1 { "" } else { "s" }
                ));
            }
            if f.mounted {
                if let Err(e) = sys::umount2(&f.top_at, sys::MNT_DETACH) {
                    out.push(format!("{}: {e}", f.top_at));
                }
            }
            let _ = std::fs::remove_dir(&f.top_at);
        }
        let _ = std::fs::remove_dir(TOP_DIR);
        out
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
