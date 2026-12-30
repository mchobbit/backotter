//! The tree itself (docs/design/bko-backup.md, Run step 8), in the tool's
//! mount namespace (`ns::enter` first: every mount here is the tool's
//! alone and goes with it): each entry, parents first, bound read-only,
//! non-recursively, at `T/PATH`, from its live mount point, from the
//! read-only mount the run made of its snapshot or live subvolume (a
//! `View`), or from the one its hint makes (`HINT_DIR/N`); `release` takes
//! it all away again.
//!
//! Nothing is reached by a path a link could redirect.  The way to
//! `T/PATH` is walked one component at a time, each held `O_PATH |
//! O_NOFOLLOW`; a symbolic link on it refuses the run (exit 3), and every
//! mount is made onto the descriptor held (`/proc/self/fd/N`).  Each bind
//! is then checked in the mount table: a mount at exactly `T/PATH`, of
//! the source mount's device and root, read-only.  So a bind that a
//! changed directory led elsewhere is caught, whatever happened on the
//! source's side.  A live source must be its file system's root (a
//! btrfs subvolume's own root): a bind of a directory of one would back up
//! that directory as the whole file system.
//!
//! A mount point the tree hasn't (a hint's `/run/bko-be/NAME` under the
//! root file system's own `/run`; a file system the system mounts
//! under a tmpfs): the deepest directory on the way that is there is
//! staged.  It may hold only directories on its source (none at all, or
//! empty ones such as the `run/lock` of Void's root file system tarball,
//! up to `STAGE_DIRS_MAX` of them); a tmpfs is mounted over it in the
//! tree, those directories made again in it, then the missing ones (0755
//! under the umask 022, root), and the directory's own metadata and each
//! copied one's (mode, owner, times, extended attributes, the security
//! label and ACLs among them, inode flags) put on them once the tree is
//! whole (`load/rootmeta.rs`'s `apply`, as a restore puts a snapshot's root
//! back), so the snapshot's nodes for them are the source's.  A staged
//! directory that holds anything else (a file, a link, a device) is
//! refused (exit 3).
//!
//! A mount point that is there in the file system above and isn't empty:
//! for a live source, the running system's mount hides those entries too,
//! and they are said; for a hint's or a dataset nothing mounts, the
//! running system shows them and the mount would hide them, so it is
//! refused (exit 3, `tree_hidden`).

use super::{Entry, HINT_DIR, Origin, Plan, TREE_DIR};
use crate::exit::{Exit, Stop};
use crate::ns::sys;
use crate::program::Program;
use bko_holt::json::Obj;
use bko_holt::mounts::Mount;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

// open(2)'s flags; Arm has its own numbers for two of them.
const O_PATH: i32 = 0o10_000_000;
#[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
const O_NOFOLLOW: i32 = 0o100_000;
#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
const O_NOFOLLOW: i32 = 0o400_000;
#[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
const O_DIRECTORY: i32 = 0o40_000;
#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
const O_DIRECTORY: i32 = 0o200_000;

/// How long a hint's mount may take (a log replayed into a throwaway
/// snapshot by `bko-holt ro-mount`).
pub const HINT_TIMEOUT: Duration = Duration::from_secs(600);

/// Where things go, and the bundle's bko-holt, which runs a hint's command
/// (decision 4).
#[derive(Debug, Clone)]
pub struct Options {
    pub tree: PathBuf,
    pub hint_dir: PathBuf,
    pub holt: Program,
}

impl Options {
    /// The machine's own places, and HOLT.
    pub fn new(holt: Program) -> Self {
        Options {
            tree: PathBuf::from(TREE_DIR),
            hint_dir: PathBuf::from(HINT_DIR),
            holt,
        }
    }
}

/// One entry, in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub path: String,
    pub fstype: String,
    pub source: String,
    /// `live`, `hint`, `unmounted`, `snapshot` (a btrfs snapshot's view),
    /// `view` (a live subvolume's view) or `nested` (a nested subvolume's).
    pub how: &'static str,
}

/// The most directories a staged directory may hold on its source (each
/// made again in its tmpfs).
pub const STAGE_DIRS_MAX: usize = 256;

/// A staged directory: a tmpfs over it in the tree.
#[derive(Debug)]
struct Staged {
    /// Its path in the snapshot.
    path: String,
    /// Its own root, held.
    root: File,
    /// The source directory's metadata (`snapshot_root`'s form).
    meta: bko_holt::json::Value,
    /// The directories it holds on its source, parents first, by their
    /// path under it, each with its metadata.
    dirs: Vec<(String, bko_holt::json::Value)>,
}

/// The tree, built.
#[derive(Debug)]
pub struct Tree {
    pub dir: PathBuf,
    pub built: Vec<Built>,
    /// Every staged directory, by its path in the snapshot.
    pub staged: Vec<String>,
    hints: Vec<PathBuf>,
    stages: Vec<Staged>,
    released: bool,
}

fn failed(e: impl Into<String>) -> Stop {
    Stop::new(Exit::Failed, "tree", e)
}

fn refused(code: &'static str, e: impl Into<String>) -> Stop {
    Stop::new(Exit::Refused, code, e)
}

/// The mount table of this thread's namespace (/proc/self is the
/// thread-group leader's).
fn mount_table() -> Result<Vec<Mount>, Stop> {
    crate::ns::read_lossy("/proc/thread-self/mountinfo")
        .map(|t| bko_holt::mounts::parse_mountinfo(&t))
        .map_err(|e| failed(format!("/proc/thread-self/mountinfo: {e}")))
}

/// The mount on top at exactly TARGET.
fn top_at<'a>(mounts: &'a [Mount], target: &str) -> Option<&'a Mount> {
    mounts.iter().rev().find(|m| m.target == target)
}

/// Whether O is one of OPTIONS (`ro,nosuid`), whole.
fn has_opt(options: &str, o: &str) -> bool {
    options.split(',').any(|x| x == o)
}

/// A path to what F holds, whatever is mounted over it or renamed since.
fn fd_path(f: &File) -> String {
    format!("/proc/self/fd/{}", f.as_raw_fd())
}

/// P held `O_PATH | O_NOFOLLOW` (FLAGS added), so a link is held itself;
/// None when nothing is there.
fn hold(p: &str, flags: i32) -> std::io::Result<Option<File>> {
    // autoreviewed: original kept
    match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH | O_NOFOLLOW | flags)
        .open(p)
    {
        Ok(f) => Ok(Some(f)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// `1 entry`, `N entries`.
fn entries(n: usize) -> String {
    if n == 1 {
        "1 entry".into()
    } else {
        format!("{n} entries")
    }
}

fn path_str(p: &Path) -> Result<String, Stop> {
    p.to_str()
        .map(str::to_string)
        .ok_or_else(|| failed(format!("{} isn't UTF-8", p.display())))
}

/// D and its missing parents made, mode 0700; one that is there already
/// keeps its mode.  D itself must be a directory, not a link to one (a
/// parent may be a link).
fn make_dir_700(d: &Path) -> Result<(), Stop> {
    // autorewritten
    use std::os::unix::fs::DirBuilderExt;
    let shown = d.display();
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(d)
        .map_err(|e| failed(format!("can't make {shown}: {e}")))?;
    // A link to a directory was good enough for `create`.
    let m = std::fs::symlink_metadata(d).map_err(|e| failed(format!("{shown}: {e}")))?;
    if m.is_dir() {
        Ok(())
    } else {
        Err(failed(format!("{shown} isn't a directory")))
    }
}

/// The walk from DIR (held) down COMPS: the deepest directory there is, and
/// how many components were found.  SHOWN is where it is to lead.
///
/// # Errors
///
/// A component is a link or not a directory (refused), or can't be read.
fn walk(dir: File, comps: &[&str], shown: &str) -> Result<(File, usize), Stop> {
    // autorewritten
    let unread = |e: std::io::Error| failed(format!("{shown}: {e}"));
    let mut cur = dir;
    for (i, c) in comps.iter().enumerate() {
        let Some(next) = hold(&format!("{}/{c}", fd_path(&cur)), 0).map_err(unread)? else {
            return Ok((cur, i));
        };
        // Of what is held, so nothing can take its place after the check.
        let kind = next.metadata().map_err(unread)?.file_type();
        if !kind.is_dir() {
            let at = comps[..=i].join("/");
            let why = if kind.is_symlink() {
                format!(
                    "/{at} is a symbolic link on the way to {shown} in the tree: refused, as a link could lead a mount elsewhere"
                )
            } else {
                format!("/{at} isn't a directory, on the way to {shown} in the tree")
            };
            return Err(refused("tree_link", why));
        }
        cur = next;
    }
    Ok((cur, comps.len()))
}

/// The directories under DIR (held), each after its parent (`a`, `a/b`),
/// with its metadata; an error naming the first entry that isn't a
/// directory, or saying there are more than `STAGE_DIRS_MAX`.
fn skeleton(dir: &File, shown: &str) -> Result<Vec<(String, bko_holt::json::Value)>, String> {
    // autorewritten
    let mut dirs = Vec::new();
    let top = dir.try_clone().map_err(|e| format!("{shown}: {e}"))?;
    // The directories still to read, held: `` for DIR, then `a/`, `a/b/`.
    let mut todo = vec![(String::new(), top)];
    while let Some((rel, at)) = todo.pop() {
        let here = format!("{shown}/{rel}");
        let mut subs = Vec::new();
        for (name, kind) in sorted_entries(&at, &here)? {
            if !kind.is_dir() {
                return Err(format!("{here}{name} isn't a directory"));
            }
            if dirs.len() >= STAGE_DIRS_MAX {
                return Err(format!(
                    "{shown} holds more than {STAGE_DIRS_MAX} directories"
                ));
            }
            let sub = hold(&format!("{}/{name}", fd_path(&at)), O_DIRECTORY)
                .map_err(|e| format!("{here}{name}: {e}"))?
                .ok_or_else(|| format!("{here}{name} went away"))?;
            // `/.`: the directory, not the link that its descriptor's path is.
            let meta = crate::rootmeta::root_meta(Path::new(&format!("{}/.", fd_path(&sub))))
                .map_err(|e| format!("{here}{name}: {e}"))?;
            dirs.push((format!("{rel}{name}"), meta));
            subs.push((format!("{rel}{name}/"), sub));
        }
        // Depth first, in name order: every directory after its parent.
        todo.extend(subs.into_iter().rev());
    }
    Ok(dirs)
}

/// What the directory AT holds, by name; HERE is its path with a slash.
fn sorted_entries(at: &File, here: &str) -> Result<Vec<(String, std::fs::FileType)>, String> {
    // autorewritten
    let mut all = Vec::new();
    for entry in std::fs::read_dir(fd_path(at)).map_err(|e| format!("{here}: {e}"))? {
        let entry = entry.map_err(|e| format!("{here}: {e}"))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|n| format!("{here}: {n:?} isn't UTF-8"))?;
        let kind = entry
            .file_type()
            .map_err(|e| format!("{here}{name}: {e}"))?;
        all.push((name, kind));
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(all)
}

impl Tree {
    /// The tree for PLAN, made in this process's mount namespace (call
    /// `ns::enter` first), each step said to SAY.
    ///
    /// # Errors
    ///
    /// Refused (3): a link or a file on a mount point's way, a live source
    /// that is a directory of its file system, a staged directory that holds
    /// more than directories, a mount that would hide files the running
    /// system shows.  Failed (1): a mount failed, a source is no longer
    /// mounted where the dump saw it, a bind isn't what was asked for.  What
    /// was mounted is taken away again before it returns.
    pub fn build(plan: &Plan, o: &Options, say: &mut dyn FnMut(&str)) -> Result<Self, Stop> {
        // autorewritten
        let mut t = Tree {
            dir: o.tree.clone(),
            built: Vec::new(),
            staged: Vec::new(),
            hints: Vec::new(),
            stages: Vec::new(),
            released: false,
        };
        // On an error T is dropped here, and `Drop` releases it.
        t.make(plan, o, say)?;
        Ok(t)
    }

    fn make(&mut self, plan: &Plan, o: &Options, say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        // autorewritten
        let tree = path_str(&self.dir)?;
        let in_tree = |m: &Mount| {
            let rest = m.target.strip_prefix(&tree);
            rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
        };
        if mount_table()?.iter().any(in_tree) {
            return Err(failed(format!("{tree} is mounted already")));
        }
        make_dir_700(&self.dir)?;
        make_dir_700(&o.hint_dir)?;
        if plan.entries.first().is_none_or(|entry| entry.path != "/") {
            return Err(failed("the tree's first entry isn't /"));
        }
        for (n, entry) in plan.entries.iter().enumerate() {
            let Entry {
                path,
                fstype,
                source,
                ..
            } = entry;
            let (from, how) = match &entry.origin {
                Origin::Live { from } => (from.clone(), "live"),
                Origin::View(v) if v.snapshot => (v.at.clone(), "snapshot"),
                Origin::View(v) => (v.at.clone(), "view"),
                Origin::Nested(v) => (v.at.clone(), "nested"),
                Origin::Hint(h) => (self.mounted_hint(h, n, path, o)?, "hint"),
                Origin::Unmounted(h) => (self.mounted_hint(h, n, path, o)?, "unmounted"),
            };
            // Read anew for each: a hint's mount is in it now.
            let table = mount_table()?;
            let src = top_at(&table, &from).ok_or_else(|| {
                failed(format!(
                    "{path} ({fstype} {source}): nothing is mounted at {from} now"
                ))
            })?;
            check_source(entry, src, how)?;
            let hidden = self.bind(entry, src, &tree)?;
            if hidden > 0 {
                say(&format!(
                    "tree: {path}: {} the file system above has in its own {path}, under the mount the running system has there too, {} in the backup",
                    entries(hidden),
                    if hidden == 1 { "isn't" } else { "aren't" }
                ));
            }
            say(&format!(
                "tree: {path} ({fstype} {source}) {}",
                bound_from(&entry.origin, src)
            ));
            self.built.push(Built {
                path: path.clone(),
                fstype: fstype.clone(),
                source: source.clone(),
                how,
            });
        }
        self.finish_stages(say)
    }

    /// The mount hint H makes for PATH, the plan's entry N: its mount point.
    fn mounted_hint(
        &mut self,
        h: &super::Hint,
        n: usize,
        path: &str,
        o: &Options,
    ) -> Result<String, Stop> {
        // autorewritten
        let dir = o.hint_dir.join(n.to_string());
        make_dir_700(&dir)?;
        let dir = path_str(&dir)?;
        // Before the mount: what a hint that fails left there is released too.
        self.hints.push(PathBuf::from(&dir));
        mount_hint(h, &dir, &o.holt, path)?;
        Ok(dir)
    }
}

/// What is said of an entry of ORIGIN once it is in the tree: what it was
/// bound from (SRC is its mount), or why it was mounted read-only.
fn bound_from(origin: &Origin, src: &Mount) -> String {
    // autorewritten
    match origin {
        Origin::Live { from } => format!("bound from {from}"),
        // A btrfs snapshot's root is its path; a ZFS one's `/`, its source
        // the snapshot's name.
        Origin::View(v) if v.snapshot && src.root == "/" => {
            format!("bound from its snapshot ({})", src.source)
        }
        Origin::View(v) if v.snapshot => format!("bound from its snapshot ({})", src.root),
        Origin::View(_) => format!("bound from its live subvolume ({})", src.root),
        Origin::Nested(v) => {
            let of = if v.snapshot {
                "its snapshot"
            } else {
                "the live subvolume"
            };
            format!("bound from {of} ({}), a nested subvolume's", src.root)
        }
        Origin::Hint(_) => "mounted read-only as the dump's hint says".into(),
        Origin::Unmounted(_) => "mounted read-only (nothing mounts it)".into(),
    }
}

impl Tree {
    /// ENTRY bound from SRC's mount (its top at its target) at TREE/PATH;
    /// how many entries the file system above has in its directory there,
    /// which the bind hides (as the running system's mount hides them).
    ///
    /// # Errors
    ///
    /// Refused as `walk`, `stage` and `hidden_by` do.  Failed: a mount
    /// failed, or what is at TREE/PATH then isn't SRC's, read-only.
    fn bind(&mut self, entry: &Entry, src: &Mount, tree: &str) -> Result<usize, Stop> {
        // autorewritten
        use sys::{MS_BIND, MS_NODEV, MS_NOEXEC, MS_NOSUID, MS_PRIVATE, MS_RDONLY, MS_REMOUNT};
        let path = &entry.path;
        let comps = super::components(path);
        let (mut at, found) = walk(held_dir(tree)?, &comps, path)?;
        let mut hidden = 0;
        if found < comps.len() {
            at = self.stage(at, &comps, found, path, tree)?;
        } else if !comps.is_empty() {
            // (T itself: no file system of the backup's is above it.)
            hidden = hidden_by(entry, &at)?;
        }
        let from = held_dir(&src.target)?;
        sys::mount(Some(&fd_path(&from)), &fd_path(&at), None, MS_BIND, None)
            .map_err(|e| failed(format!("{path}: can't bind {} there: {e}", src.target)))?;

        // AT is the directory under the bind; the way walked again leads to
        // the bind's own root.
        let want = if path == "/" {
            tree.to_string()
        } else {
            format!("{tree}{path}")
        };
        let (bound, found) = walk(held_dir(tree)?, &comps, path)?;
        if found < comps.len() {
            return Err(failed(format!("{want} went away after its bind")));
        }
        let bound_path = fd_path(&bound);
        // A new bind mount takes its source's flags and ignores these, so a
        // second call sets them; MS_PRIVATE needs one of its own.
        let read_only = MS_REMOUNT | MS_BIND | MS_RDONLY | MS_NOSUID | MS_NODEV | MS_NOEXEC;
        sys::mount(None, &bound_path, None, read_only, None)
            .map_err(|e| failed(format!("{want}: can't make its bind read-only: {e}")))?;
        sys::mount(None, &bound_path, None, MS_PRIVATE, None)
            .map_err(|e| failed(format!("{want}: can't make its bind private: {e}")))?;

        let table = mount_table()?;
        let m = top_at(&table, &want)
            .ok_or_else(|| failed(format!("{want}: no mount there after its bind")))?;
        if m.devno != src.devno || m.root != src.root || !has_opt(&m.options, "ro") {
            return Err(failed(format!(
                "{want}: the bind is of {} (device {}, root {}, {}), not of {} (device {}, root {})",
                m.source, m.devno, m.root, m.options, src.source, src.devno, src.root
            )));
        }
        Ok(hidden)
    }

    /// The missing directories of COMPS made below AT (held), which is at
    /// COMPS[..FOUND], and the last of them, held.  They go in a stage: the
    /// one AT is in, else a new one over AT.  PATH is the entry's.
    fn stage(
        &mut self,
        at: File,
        comps: &[&str],
        found: usize,
        path: &str,
        tree: &str,
    ) -> Result<File, Stop> {
        // autorewritten
        let dev = at
            .metadata()
            .map_err(|e| failed(format!("{}: {e}", from_root(&comps[..found]))))?
            .dev();
        let ours = self
            .stages
            .iter()
            .any(|s| s.root.metadata().is_ok_and(|m| m.dev() == dev));
        let mut cur = at;
        if !ours {
            cur = self.new_stage(&cur, dev, &comps[..found], path, tree)?;
        }
        for i in found..comps.len() {
            let shown = from_root(&comps[..=i]);
            let p = format!("{}/{}", fd_path(&cur), comps[i]);
            // One that is there by now will do, if it is a directory: `hold` tells.
            if let Err(e) = std::fs::create_dir(&p)
                && e.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(failed(format!("{shown}: {e}")));
            }
            cur = hold(&p, O_DIRECTORY)
                .map_err(|e| failed(format!("{shown}: {e}")))?
                .ok_or_else(|| failed(format!("{shown} went away")))?;
        }
        Ok(cur)
    }

    /// The directory at COMPS (AT, held, on device DEV) staged: a tmpfs over
    /// it, with the directories it holds on its source.  The tmpfs's root,
    /// held.  PATH is the entry that needs it.
    ///
    /// # Errors
    ///
    /// Refused (`tree_stage`) when it holds anything but directories, or
    /// too many: the tmpfs would leave it out.
    fn new_stage(
        &mut self,
        at: &File,
        dev: u64,
        comps: &[&str],
        path: &str,
        tree: &str,
    ) -> Result<File, Stop> {
        // autorewritten
        let dir = from_root(comps);
        let dirs = skeleton(at, &dir).map_err(|why| {
            refused(
                "tree_stage",
                format!(
                    "{path} isn't in the tree, and {dir}, where it would go, holds more than empty directories on its own file system (under what the running system mounts there: {why}): the tree can't place it"
                ),
            )
        })?;
        let meta = crate::rootmeta::root_meta(Path::new(&format!("{}/.", fd_path(at))))
            .map_err(|e| failed(format!("{dir}: {e}")))?;
        sys::mount(
            Some("bko-backup-stage"),
            &fd_path(at),
            Some("tmpfs"),
            sys::MS_NOSUID | sys::MS_NODEV | sys::MS_NOEXEC,
            Some("mode=0755,size=1m"),
        )
        .map_err(|e| failed(format!("{dir}: can't stage it: {e}")))?;

        // AT is the directory under the tmpfs; the way walked again leads to
        // the tmpfs's root, which is on another device.
        let (root, found) = walk(held_dir(tree)?, comps, &dir)?;
        if found < comps.len() || root.metadata().is_ok_and(|m| m.dev() == dev) {
            return Err(failed(format!("{dir}: its stage isn't there")));
        }
        // For `stages`, beside the one returned.  No O_NOFOLLOW: /proc's path
        // to a descriptor is a link.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(O_PATH | O_DIRECTORY)
            .open(fd_path(&root))
            .map_err(|e| failed(format!("{dir}: {e}")))?;
        for (r, _) in &dirs {
            std::fs::create_dir(format!("{}/{r}", fd_path(&held)))
                .map_err(|e| failed(format!("{dir}/{r}: can't make it in its stage: {e}")))?;
        }
        self.staged.push(dir.clone());
        self.stages.push(Staged {
            path: dir,
            root: held,
            meta,
            dirs,
        });
        Ok(root)
    }
}

/// COMPS as a path in the snapshot.
fn from_root(comps: &[&str]) -> String {
    format!("/{}", comps.join("/"))
}

/// The directory at P (the tree, or a source's mount point), held.
fn held_dir(p: &str) -> Result<File, Stop> {
    hold(p, O_DIRECTORY)
        .map_err(|e| failed(format!("{p}: {e}")))?
        .ok_or_else(|| failed(format!("{p} isn't there")))
}

/// How many entries the directory AT, which ENTRY is to be bound over, has.
///
/// # Errors
///
/// Refused (`tree_hidden`) when there are any and the running system
/// doesn't mount ENTRY (a hint's, or a dataset nothing mounts): it shows
/// those files, and the bind would leave them out.
fn hidden_by(entry: &Entry, at: &File) -> Result<usize, Stop> {
    // autorewritten
    let Entry {
        path,
        fstype,
        source,
        ..
    } = entry;
    let hidden = std::fs::read_dir(fd_path(at))
        .map_err(|e| failed(format!("{path}: {e}")))?
        .count();
    // A snapshot's view or a nested subvolume's stands where the running
    // system's mount is: what it hides, the system's hides.  A dataset
    // nothing mounts read from its snapshot is still one the running system
    // doesn't mount.
    let unmounted = match &entry.origin {
        Origin::Hint(_) | Origin::Unmounted(_) => true,
        Origin::View(v) => v.unmounted,
        Origin::Live { .. } | Origin::Nested(_) => false,
    };
    if hidden > 0 && unmounted {
        return Err(refused(
            "tree_hidden",
            format!(
                "{path} ({fstype} {source}): the running system doesn't mount it, and the file system above has {} in its own {path}, which the running system shows: mounted there for the backup, it would leave them out (move them, or mount it where the system does)",
                entries(hidden)
            ),
        ));
    }
    Ok(hidden)
}

impl Tree {
    /// Each staged directory's own metadata put on its tmpfs's root, and
    /// that of the directories copied from its source on theirs, once
    /// nothing more is made in it; then the tmpfs made read-only.
    fn finish_stages(&self, say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        // autorewritten
        for s in &self.stages {
            let (path, root) = (&s.path, fd_path(&s.root));
            let above = path.trim_end_matches('/');
            // Each copied directory before its parent, the stage's root last.
            for (r, meta) in s.dirs.iter().rev() {
                put_meta(&format!("{above}/{r}"), &format!("{root}/{r}"), meta, say)?;
            }
            put_meta(path, &format!("{root}/."), &s.meta, say)?;
            sys::mount(
                None,
                &root,
                None,
                sys::MS_REMOUNT | sys::MS_RDONLY | sys::MS_NOSUID | sys::MS_NODEV | sys::MS_NOEXEC,
                None,
            )
            .map_err(|e| failed(format!("{path}: its stage can't be made read-only: {e}")))?;
            let dirs: Vec<&str> = s.dirs.iter().map(|(r, _)| r.as_str()).collect();
            let copied = match dirs[..] {
                [] => String::new(),
                [dir] => format!(" and the directory it holds on its source: {dir}"),
                _ => format!(
                    " and the {} directories it holds on its source: {}",
                    dirs.len(),
                    dirs.join(", ")
                ),
            };
            say(&format!(
                "tree: {path} staged (a tmpfs with its metadata{copied}, for the mount points the running system has under it)"
            ));
        }
        Ok(())
    }

    /// Takes the tree away: the tree and everything under it, then the
    /// hint mounts (a throwaway snapshot `bko-holt ro-mount` made goes
    /// with its mount).  Said, not failed: what is left goes with the
    /// namespace.  Only the first call does anything.
    pub fn release(&mut self) -> Vec<String> {
        // autorewritten
        if std::mem::replace(&mut self.released, true) {
            return Vec::new();
        }
        // A descriptor held in a stage would keep its tmpfs after the umount.
        self.stages.clear();
        let mut left = Vec::new();
        // The tree's umount takes all that is under it along.
        if let Some(t) = self.dir.to_str()
            && mounted_in(t)
            && let Err(e) = sys::umount2(t, sys::MNT_DETACH)
        {
            left.push(format!("{t}: {e}"));
        }
        for h in self.hints.iter().rev() {
            if let Some(p) = h.to_str() {
                // A hint's command may have mounted more than one there.
                while mounted_in(p) {
                    if let Err(e) = sys::umount2(p, sys::MNT_DETACH) {
                        left.push(format!("{p}: {e}"));
                        break;
                    }
                }
            }
            // One that is still mounted, or not empty, stays.
            let _ = std::fs::remove_dir(h);
        }
        let _ = std::fs::remove_dir(&self.dir);
        left
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.release();
    }
}

/// Whether anything is mounted at DIR or below it (no, when the mount table
/// can't be read).
fn mounted_in(dir: &str) -> bool {
    let within = |m: &Mount| {
        let rest = m.target.strip_prefix(dir);
        rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    mount_table().is_ok_and(|t| t.iter().any(within))
}

/// META (`snapshot_root`'s form) put on the directory AT, SHOWN in what is
/// said; an error when any of it can't be.
fn put_meta(
    shown: &str,
    at: &str,
    meta: &bko_holt::json::Value,
    say: &mut dyn FnMut(&str),
) -> Result<(), Stop> {
    // autorewritten
    use bko_holt::load::rootmeta::{KEY, RootMeta};
    let layout = Obj::new().set(KEY, meta.clone()).build();
    let m = RootMeta::of_layout(&layout)
        .map_err(|e| failed(format!("{shown}: {e}")))?
        .ok_or_else(|| failed(format!("{shown}: no metadata")))?;
    let report = apply(at, &m);
    for w in &report.warnings {
        say(&format!("tree: {shown} staged: {w}"));
    }
    if report.failed.is_empty() {
        Ok(())
    } else {
        Err(failed(format!(
            "{shown}: its own metadata can't be put on its stage in the tree: {}",
            report.failed.join("; ")
        )))
    }
}

#[cfg(target_pointer_width = "64")]
fn apply(p: &str, m: &bko_holt::load::rootmeta::RootMeta) -> bko_holt::load::rootmeta::Report {
    bko_holt::load::rootmeta::apply(Path::new(p), m, &mut bko_holt::load::rootmeta::Real)
}

#[cfg(not(target_pointer_width = "64"))]
fn apply(p: &str, _: &bko_holt::load::rootmeta::RootMeta) -> bko_holt::load::rootmeta::Report {
    bko_holt::load::rootmeta::Report {
        failed: vec![format!("{p}: not on a 32-bit system")],
        ..Default::default()
    }
}

/// The mount SRC is the whole of ENTRY's file system: its root, a btrfs
/// subvolume's own root (the dump's `subvol`), a ZFS dataset's root.  Its
/// type is the dump's, and a live one's source too (HOW, `Built`'s, is
/// `live`); a view's root is the one the run made it of.
///
/// # Errors
///
/// Failed: another type or source is mounted there now, or a view has
/// another root.  Refused (`tree_partial`): the mount shows a directory of
/// the file system, or another btrfs subvolume than the dump's.
fn check_source(entry: &Entry, src: &Mount, how: &str) -> Result<(), Stop> {
    // autorewritten
    let Entry {
        path,
        fstype,
        source,
        ..
    } = entry;
    let at = &src.target;
    // A view the run made: its file system's type, and exactly the root
    // (the snapshot, or the live subvolume) it was made of.
    if let Origin::View(v) | Origin::Nested(v) = &entry.origin {
        if src.fstype != *fstype || src.root != v.root {
            return Err(failed(format!(
                "{path}: {} is a {} mount of {} now, not the {fstype} view of {} the run made",
                v.at, src.fstype, src.root, v.root
            )));
        }
        return Ok(());
    }
    if src.fstype != *fstype {
        return Err(failed(format!(
            "{path}: {at} is a {} mount now, not the dump's {fstype}",
            src.fstype
        )));
    }
    // A hint's mount may name its device otherwise.
    if how == "live" && src.source != *source {
        return Err(failed(format!(
            "{path}: {at} is mounted from {} now, not the dump's {source}",
            src.source
        )));
    }
    let whole = if src.fstype == "btrfs" {
        // The dump's subvolume, where both are known.
        let known = entry.subvol.as_deref().zip(src.btrfs_subvol());
        src.is_subvolume_root()
            && known.is_none_or(|(want, have)| want.trim_matches('/') == have.trim_matches('/'))
    } else {
        // A dataset's own mount shows its root, `/`, as any other's.
        src.root == "/"
    };
    if !whole {
        return Err(refused(
            "tree_partial",
            format!(
                "{path} ({fstype} {source}): {at} shows {} of it, not its root, so the backup would take that directory for the whole file system: mount its root there",
                src.root
            ),
        ));
    }
    Ok(())
}

/// The read-only mount H makes, at DIR, for the entry at PATH: its command
/// (the bundle's bko-holt, its last word DIR), or the system's mount.
///
/// # Errors
///
/// It couldn't be run, failed or took too long, mounted nothing at DIR, or
/// what it mounted can't be made read-only.
fn mount_hint(h: &super::Hint, dir: &str, holt: &Program, path: &str) -> Result<(), Stop> {
    // autorewritten
    use crate::tool;
    let (ran, shown) = if let Some(c) = &h.command {
        // The command is `bko-holt SUB ARG... MOUNTPOINT` (sources.rs): the
        // bundle's bko-holt runs SUB with its arguments, DIR for MOUNTPOINT.
        // No `--archiver`: ro-mount and xfs-mount run no archiver and take none.
        let mut args = c[1..c.len() - 1].to_vec();
        args.push(dir.to_string());
        let shown = format!("{} {}", holt.name().display(), args.join(" "));
        (tool::run(holt, &args, HINT_TIMEOUT), shown)
    } else {
        let args = ["-t", &h.fstype, "-o", &h.options, "--", &h.device, dir];
        let shown = tool::shown("mount", &args);
        (tool::system("mount", &args, HINT_TIMEOUT), shown)
    };
    let ran = ran.map_err(|e| failed(format!("{path}: {e}")))?;
    if !ran.ok() {
        return Err(failed(format!("{path}: {}", ran.why(&shown))));
    }
    let table = mount_table()?;
    let m = top_at(&table, dir)
        .ok_or_else(|| failed(format!("{path}: `{shown}` mounted nothing at {dir}")))?;
    if !has_opt(&m.options, "ro") {
        let read_only = sys::MS_REMOUNT | sys::MS_BIND | sys::MS_RDONLY;
        sys::mount(None, dir, None, read_only, None).map_err(|e| {
            failed(format!(
                "{path}: its mount at {dir} isn't read-only and can't be made so: {e}"
            ))
        })?;
    }
    Ok(())
}
