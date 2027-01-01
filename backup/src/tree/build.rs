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
//! back), so the snapshot's nodes for them are the source's.  Each copied one
//! is held from the start, so what is mounted on it since isn't touched.  A
//! staged directory that holds anything else (a file, a link, a device) is
//! refused (exit 3).  The directories of a file system are staged as soon as
//! it is in the tree, before anything is mounted under it: a stage made later
//! would hide that, and take its files for the directory's.
//!
//! A mount point that is there in the file system above and isn't empty:
//! for a live source, the running system's mount hides those entries too,
//! and they are said; for a hint's or a dataset nothing mounts, the
//! running system shows them and the mount would hide them, so it is
//! refused (exit 3, `tree_hidden`).

use super::{Entry, HINT_DIR, Origin, Plan, TREE_DIR, fs_shown, printable};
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
    /// path under it, each with the one made for it, held (another mount may
    /// be on it by now), and its metadata.
    dirs: Vec<(String, File, bko_holt::json::Value)>,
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
    let shown = printable(shown);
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
            let at = printable(&at);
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
/// with its metadata.
///
/// # Errors
///
/// Refused (`tree_stage`), why alone: the first entry that isn't a directory
/// or has a name that isn't UTF-8, or more than `STAGE_DIRS_MAX` directories.
/// Failed: one can't be read.
fn skeleton(dir: &File, shown: &str) -> Result<Vec<(String, bko_holt::json::Value)>, Stop> {
    // autorewritten
    let mut dirs = Vec::new();
    let top = dir.try_clone().map_err(|e| unread(shown, e))?;
    // The directories still to read, held: `` for DIR, then `a/`, `a/b/`.
    let mut todo = vec![(String::new(), top)];
    while let Some((rel, at)) = todo.pop() {
        let here = format!("{shown}/{rel}");
        let mut subs = Vec::new();
        for (name, kind) in sorted_entries(&at, &here)? {
            if !kind.is_dir() {
                return Err(cant_stage(&format!("{here}{name} isn't a directory")));
            }
            if dirs.len() >= STAGE_DIRS_MAX {
                return Err(cant_stage(&format!(
                    "{shown} holds more than {STAGE_DIRS_MAX} directories"
                )));
            }
            let path = format!("{here}{name}");
            let sub = hold(&format!("{}/{name}", fd_path(&at)), O_DIRECTORY)
                .map_err(|e| unread(&path, e))?
                .ok_or_else(|| failed(format!("{} went away", printable(&path))))?;
            // `/.`: the directory, not the link that its descriptor's path is.
            let meta = crate::rootmeta::root_meta(Path::new(&format!("{}/.", fd_path(&sub))))
                .map_err(|e| unread(&path, e))?;
            dirs.push((format!("{rel}{name}"), meta));
            subs.push((format!("{rel}{name}/"), sub));
        }
        // Depth first, in name order: every directory after its parent.
        todo.extend(subs.into_iter().rev());
    }
    Ok(dirs)
}

/// `skeleton`'s refusal, for WHY.
fn cant_stage(why: &str) -> Stop {
    refused("tree_stage", printable(why))
}

/// `skeleton`'s failure to read PATH.
fn unread(path: &str, e: impl std::fmt::Display) -> Stop {
    failed(printable(&format!("{path}: {e}")))
}

/// What the directory AT holds, by name; HERE is its path with a slash.
/// Its errors are `skeleton`'s.
fn sorted_entries(at: &File, here: &str) -> Result<Vec<(String, std::fs::FileType)>, Stop> {
    // autorewritten
    let mut all = Vec::new();
    for entry in std::fs::read_dir(fd_path(at)).map_err(|e| unread(here, e))? {
        let entry = entry.map_err(|e| unread(here, e))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|n| cant_stage(&format!("{here}: {n:?} isn't UTF-8")))?;
        let kind = entry
            .file_type()
            .map_err(|e| unread(&format!("{here}{name}"), e))?;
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
            let (shown, what) = (printable(path), fs_shown(path, fstype, source));
            // Read anew for each: a hint's mount is in it now.
            let table = mount_table()?;
            let src = top_at(&table, &from).ok_or_else(|| {
                failed(format!(
                    "{what}: nothing is mounted at {} now",
                    printable(&from)
                ))
            })?;
            check_source(entry, src, how)?;
            let hidden = Self::bind(entry, src, &tree)?;
            if hidden > 0 {
                say(&format!(
                    "tree: {shown}: {} the file system above has in its own {shown}, under the mount the running system has there too, {} in the backup",
                    entries(hidden),
                    if hidden == 1 { "isn't" } else { "aren't" }
                ));
            }
            say(&format!(
                "tree: {what} {}",
                printable(&bound_from(&entry.origin, src))
            ));
            self.built.push(Built {
                path: path.clone(),
                fstype: fstype.clone(),
                source: source.clone(),
                how,
            });
            self.stage_missing(path, &plan.entries[n + 1..], &tree)?;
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
    /// Refused as `walk` and `hidden_by` do.  Failed: its mount point is gone
    /// (`stage_missing` made one that wasn't there), a mount failed, or what
    /// is at TREE/PATH then isn't SRC's, read-only.
    fn bind(entry: &Entry, src: &Mount, tree: &str) -> Result<usize, Stop> {
        // autorewritten
        use sys::{MS_BIND, MS_NODEV, MS_NOEXEC, MS_NOSUID, MS_PRIVATE, MS_RDONLY, MS_REMOUNT};
        let path = &entry.path;
        let shown = printable(path);
        let comps = super::components(path);
        let (at, found) = walk(held_dir(tree)?, &comps, path)?;
        if found < comps.len() {
            return Err(failed(format!("{shown}: its mount point went away")));
        }
        // (T itself: no file system of the backup's is above it.)
        let hidden = if comps.is_empty() {
            0
        } else {
            hidden_by(entry, &at)?
        };
        let from = held_dir(&src.target)?;
        sys::mount(Some(&fd_path(&from)), &fd_path(&at), None, MS_BIND, None).map_err(|e| {
            let from = printable(&src.target);
            failed(format!("{shown}: can't bind {from} there: {e}"))
        })?;

        // AT is the directory under the bind; the way walked again leads to
        // the bind's own root.
        let want = if path == "/" {
            tree.to_string()
        } else {
            format!("{tree}{path}")
        };
        let want_shown = printable(&want);
        let (bound, found) = walk(held_dir(tree)?, &comps, path)?;
        if found < comps.len() {
            return Err(failed(format!("{want_shown} went away after its bind")));
        }
        let bound_path = fd_path(&bound);
        // A new bind mount takes its source's flags and ignores these, so a
        // second call sets them; MS_PRIVATE needs one of its own.
        let read_only = MS_REMOUNT | MS_BIND | MS_RDONLY | MS_NOSUID | MS_NODEV | MS_NOEXEC;
        sys::mount(None, &bound_path, None, read_only, None)
            .map_err(|e| failed(format!("{want_shown}: can't make its bind read-only: {e}")))?;
        sys::mount(None, &bound_path, None, MS_PRIVATE, None)
            .map_err(|e| failed(format!("{want_shown}: can't make its bind private: {e}")))?;

        let table = mount_table()?;
        let m = top_at(&table, &want)
            .ok_or_else(|| failed(format!("{want_shown}: no mount there after its bind")))?;
        if m.devno != src.devno || m.root != src.root || !has_opt(&m.options, "ro") {
            return Err(failed(printable(&format!(
                "{want}: the bind is of {} (device {}, root {}, {}), not of {} (device {}, root {})",
                m.source, m.devno, m.root, m.options, src.source, src.devno, src.root
            ))));
        }
        Ok(hidden)
    }

    /// The mount points made that the file system just bound at DIR lacks for
    /// those of LATER, the entries after it, that go in it (not in that of
    /// another of LATER): now, while nothing is mounted under it.
    fn stage_missing(&mut self, dir: &str, later: &[Entry], tree: &str) -> Result<(), Stop> {
        let is_under = |path: &str, dir: &str| {
            let below = path.strip_prefix(dir.trim_end_matches('/'));
            below.is_some_and(|rest| rest.starts_with('/'))
        };
        let mut missing = Vec::new();
        for Entry { path, .. } in later.iter().filter(|e| is_under(&e.path, dir)) {
            if later.iter().any(|e| is_under(path, &e.path)) {
                continue;
            }
            let comps = super::components(path);
            let (_, found) = walk(held_dir(tree)?, &comps, path)?;
            if found < comps.len() {
                missing.push((found, comps, path));
            }
        }
        // The highest directory first: its stage has those below it too.
        missing.sort_by_key(|(found, ..)| *found);
        for (_, comps, path) in missing {
            let (at, found) = walk(held_dir(tree)?, &comps, path)?;
            self.stage(at, &comps, found, path, tree)?;
        }
        Ok(())
    }

    /// The missing directories of COMPS made below AT (held), which is at
    /// COMPS[..FOUND].  They go in a stage: the one AT is in, else a new one
    /// over AT.  PATH is the entry's.
    fn stage(
        &mut self,
        at: File,
        comps: &[&str],
        found: usize,
        path: &str,
        tree: &str,
    ) -> Result<(), Stop> {
        // autorewritten
        let dev = at
            .metadata()
            .map_err(|e| failed(format!("{}: {e}", printable(&from_root(&comps[..found])))))?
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
            let shown = printable(&shown);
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
        Ok(())
    }

    /// The directory at COMPS (AT, held, on device DEV) staged: a tmpfs over
    /// it, with the directories it holds on its source.  The tmpfs's root,
    /// held.  PATH is the entry that needs it.
    ///
    /// # Errors
    ///
    /// Refused (`tree_stage`) when it holds anything but directories, or
    /// too many: the tmpfs would leave it out.  Failed: what it holds can't
    /// be read, or a step of the staging failed.
    fn new_stage(
        &mut self,
        at: &File,
        dev: u64,
        comps: &[&str],
        path: &str,
        tree: &str,
    ) -> Result<File, Stop> {
        // autorewritten
        let path_in_tree = from_root(comps);
        let (dir, path) = (printable(&path_in_tree), printable(path));
        let skeleton = skeleton(at, &path_in_tree).map_err(|mut stop| {
            if stop.exit == Exit::Refused {
                stop.text = format!(
                    "{path} isn't in the tree, and {dir}, where it would go, holds more than empty directories on its own file system (under what the running system mounts there: {}): the tree can't place it",
                    stop.text
                );
            }
            stop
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
        let (root, found) = walk(held_dir(tree)?, comps, &path_in_tree)?;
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
        let mut dirs = Vec::with_capacity(skeleton.len());
        for (r, meta) in skeleton {
            let p = format!("{}/{r}", fd_path(&held));
            let made = std::fs::create_dir(&p)
                .and_then(|()| {
                    hold(&p, O_DIRECTORY)?.ok_or_else(|| std::io::ErrorKind::NotFound.into())
                })
                .map_err(|e| {
                    let r = printable(&r);
                    failed(format!("{dir}/{r}: can't make it in its stage: {e}"))
                })?;
            dirs.push((r, made, meta));
        }
        self.staged.push(path_in_tree.clone());
        self.stages.push(Staged {
            path: path_in_tree,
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
    let shown = printable(p);
    hold(p, O_DIRECTORY)
        .map_err(|e| failed(format!("{shown}: {e}")))?
        .ok_or_else(|| failed(format!("{shown} isn't there")))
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
    let (shown, what) = (printable(path), fs_shown(path, fstype, source));
    let hidden = std::fs::read_dir(fd_path(at))
        .map_err(|e| failed(format!("{shown}: {e}")))?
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
                "{what}: the running system doesn't mount it, and the file system above has {} in its own {shown}, which the running system shows: mounted there for the backup, it would leave them out (move them, or mount it where the system does)",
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
            let (path, root) = (printable(&s.path), fd_path(&s.root));
            let above = path.trim_end_matches('/');
            // Each copied directory before its parent, the stage's root last;
            // `/.`: what is held, not what is mounted on it.
            for (r, made, meta) in s.dirs.iter().rev() {
                let shown = format!("{above}/{}", printable(r));
                put_meta(&shown, &format!("{}/.", fd_path(made)), meta, say)?;
            }
            put_meta(&path, &format!("{root}/."), &s.meta, say)?;
            sys::mount(
                None,
                &root,
                None,
                sys::MS_REMOUNT | sys::MS_RDONLY | sys::MS_NOSUID | sys::MS_NODEV | sys::MS_NOEXEC,
                None,
            )
            .map_err(|e| failed(format!("{path}: its stage can't be made read-only: {e}")))?;
            let dirs: Vec<_> = s.dirs.iter().map(|(r, ..)| printable(r)).collect();
            let copied = match &dirs[..] {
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
            return Err(failed(printable(&format!(
                "{path}: {} is a {} mount of {} now, not the {fstype} view of {} the run made",
                v.at, src.fstype, src.root, v.root
            ))));
        }
        return Ok(());
    }
    if src.fstype != *fstype {
        return Err(failed(printable(&format!(
            "{path}: {at} is a {} mount now, not the dump's {fstype}",
            src.fstype
        ))));
    }
    // A hint's mount may name its device otherwise.
    if how == "live" && src.source != *source {
        return Err(failed(printable(&format!(
            "{path}: {at} is mounted from {} now, not the dump's {source}",
            src.source
        ))));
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
            printable(&format!(
                "{path} ({fstype} {source}): {at} shows {} of it, not its root, so the backup would take that directory for the whole file system: mount its root there",
                src.root
            )),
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
    let path = printable(path);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Hint, View};
    use bko_holt::mounts::parse_mountinfo;
    use std::ffi::OsStr;
    use std::fs::{self, Permissions};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    /// The box's tree and hint folder.
    const T: &str = "/run/t";
    const H: &str = "/run/h";

    /// Runs TEST, the body of the test NAME, as root of its own user, mount and
    /// pid namespace, with an empty, shared tmpfs over /run.  The test program
    /// is its standard input there, wherever it is.
    fn boxed(name: &str, test: fn()) {
        const BOX: &str = r#"umask 022; mount -t tmpfs t /run && mount --make-shared /run &&
            cd / && exec /proc/self/fd/0 "$@""#;
        // The variable alone could be set outside too, where TEST would mount
        // over the machine's own /run; the box's program is its process 1.
        if std::env::var_os("BKO_TEST_BOX").is_some() && std::process::id() == 1 {
            return test();
        }
        let unshared = |script: &str| {
            let mut c = Command::new("timeout");
            c.args(["-k5", "60", "unshare", "-Urmpf", "--kill-child"]);
            c.args(["--mount-proc", "sh", "-c", script, "sh"]);
            c
        };
        let probe = unshared("mount -t tmpfs t /run").output();
        if !probe.as_ref().is_ok_and(|o| o.status.success()) {
            eprintln!("no namespaces: {name} not tested: {probe:?}");
            return;
        }
        let module = module_path!().split_once("::").unwrap().1;
        let ran = unshared(BOX)
            .arg(format!("{module}::{name}"))
            .args(["--exact", "--nocapture", "--test-threads=1"])
            .env("BKO_TEST_BOX", "1")
            .stdin(File::open("/proc/self/exe").unwrap())
            .output()
            .unwrap();
        let [out, err] = [ran.stdout, ran.stderr].map(|b| String::from_utf8_lossy(&b).into_owned());
        let passed = ran.status.success() && out.contains("1 passed");
        assert!(passed, "{}\n{out}\n{err}", ran.status);
    }

    fn sh(script: &str) {
        let done = Command::new("sh").args(["-ec", script]).status().unwrap();
        assert!(done.success(), "{script}");
    }

    /// The box's bko-holt: SCRIPT, $at its last argument; all go to /run/log.
    fn holt(script: &str) {
        let text = format!("#!/bin/sh\necho \"$@\" >>/run/log\nfor at; do :; done\n{script}\n");
        fs::write("/run/holt", text).unwrap();
        fs::set_permissions("/run/holt", Permissions::from_mode(0o755)).unwrap();
    }

    /// `PATH FSTYPE SOURCE live FROM`, `... hint|unmounted OPTIONS [COMMAND]`,
    /// or a view: `... snapshot|snapshot-lost|view|nested|nested-live AT ROOT`,
    /// `snapshot-lost` being that of a dataset nothing mounts.
    fn entry(line: &str) -> Entry {
        let w: Vec<String> = line.split_whitespace().map(String::from).collect();
        let [path, fstype, source, kind] = [0, 1, 2, 3].map(|n| w[n].clone());
        let view = |snapshot| View {
            at: w[4].clone(),
            root: w[5].clone(),
            snapshot,
            unmounted: kind == "snapshot-lost",
        };
        let hint = || Hint {
            device: "hinted".into(),
            fstype: fstype.clone(),
            options: w[4].clone(),
            command: w.get(5..).filter(|c| !c.is_empty()).map(<[_]>::to_vec),
        };
        let origin = match &*kind {
            "live" => Origin::Live { from: w[4].clone() },
            "hint" => Origin::Hint(hint()),
            "unmounted" => Origin::Unmounted(hint()),
            "snapshot" | "snapshot-lost" => Origin::View(view(true)),
            "view" => Origin::View(view(false)),
            "nested" => Origin::Nested(view(true)),
            "nested-live" => Origin::Nested(view(false)),
            _ => panic!("{kind}: {line}"),
        };
        Entry {
            path,
            fstype,
            source,
            device: None,
            subvol: None,
            origin,
        }
    }

    /// Nothing for Ok, else the error.
    fn error<V>(r: &Result<V, Stop>) -> String {
        let text = |e: &Stop| format!("{:?} {}: {}", e.exit, e.code, e.text);
        r.as_ref().err().map_or_else(String::new, text)
    }

    /// The tree of ENTRIES at DIR.
    fn build(dir: &Path, entries: &[&str], say: &mut dyn FnMut(&str)) -> Result<Tree, Stop> {
        let mut o = Options::new(PathBuf::from("/run/holt").into());
        (o.tree, o.hint_dir) = (dir.into(), H.into());
        let plan = Plan {
            entries: entries.iter().map(|line| entry(line)).collect(),
            said: vec![],
        };
        Tree::build(&plan, &o, say)
    }

    /// The tree of ENTRIES; what was said, and the error, a line each.
    fn told(entries: &[&str]) -> (Option<Tree>, String) {
        let mut said = String::new();
        let mut say = |l: &str| said = format!("{said}{l}\n");
        let built = build(Path::new(T), entries, &mut say);
        let why = error(&built);
        (built.ok(), said + &why)
    }

    /// The mounts at DIR and below it.
    fn mounts(dir: &str) -> Vec<Mount> {
        let mut all = mount_table().unwrap();
        all.retain(|m| Path::new(&m.target).starts_with(dir));
        all
    }

    /// What is left of the tree and the hints' folders.  (With anything still
    /// mounted on it a folder can't go.)
    fn left() -> Vec<PathBuf> {
        let hints = fs::read_dir(H).into_iter().flatten();
        let all = hints.map(|f| f.unwrap().path()).chain([T.into()]);
        all.filter(|p| p.exists()).collect()
    }

    /// The lines `CASE => WANT` of a table.
    fn cases(table: &'static str) -> impl Iterator<Item = (&'static str, &'static str)> {
        let split = |l: &'static str| l.split_once(" =>").unwrap();
        let lines = table.lines().skip(1).map(split);
        lines.map(|(case, want)| (case, want.trim_start()))
    }

    /// A directory's mode and mtime, a link not followed.
    fn meta(at: &str) -> (u32, i64, i64) {
        let m = fs::symlink_metadata(at).unwrap();
        (m.mode(), m.mtime(), m.mtime_nsec())
    }

    /// Tmpfs named as their folders in /run/s, one on a folder of `home` that
    /// isn't empty, and `part`, a folder of `other`.
    const FILE_SYSTEMS: &str = "
        for n in root home other; do mkdir -p /run/s/$n; mount -t tmpfs $n /run/s/$n; done
        cd /run/s/root; mkdir -p run/lock run/a/b home opt two view var/log void zfs deep/er
        ln -s opt link; touch opt/keep two/1 two/2 file deep/er/f
        chmod 751 run; chmod 1770 run/lock; chmod 700 run/a/b
        touch -d '2001-02-03 04:05:06.5' run/a/b; touch -d '2002-03-04 05:06:07' run/lock run
        cd ../home; mkdir -p nest/dir; mount -t tmpfs nest nest; echo home >f
        cd ../other; mkdir sub; echo sub >sub/f; echo other >f
        mkdir /run/s/part; mount --bind /run/s/other/sub /run/s/part";
    const ROOT: &str = "/ tmpfs root live /run/s/root";

    #[test]
    fn the_whole_way() {
        boxed("the_whole_way", || {
            sh(FILE_SYSTEMS);
            // A name that only begins as the tree's.
            sh("mkdir /run/t2; mount -t tmpfs t2 /run/t2");
            holt("mount -t tmpfs one $at; mount -t tmpfs two $at");
            let plan = [
                ROOT,
                "/home tmpfs home live /run/s/home",
                "/home/nest tmpfs n nested /run/s/part /sub",
                "/run/be/a tmpfs h hint ro",
                "/two tmpfs home live /run/s/home",
                "/var/x/y tmpfs u unmounted - bko-holt ro-mount -x hinted /mnt",
                "/run/be/b tmpfs home live /run/s/home",
                "/view tmpfs v snapshot /run/s/part /sub",
                "/zfs tmpfs z snapshot-lost /run/s/other /",
                "/var/x/z tmpfs l view /run/s/part /sub",
                "/void/n tmpfs m nested-live /run/s/other /",
            ];
            let (t, said) = told(&plan);
            let want = "tree: / (tmpfs root) bound from /run/s/root
tree: /home (tmpfs home) bound from /run/s/home
tree: /home/nest: 1 entry the file system above has in its own /home/nest, under the mount the running system has there too, isn't in the backup
tree: /home/nest (tmpfs n) bound from its snapshot (/sub), a nested subvolume's
tree: /run/be/a (tmpfs h) mounted read-only as the dump's hint says
tree: /two: 2 entries the file system above has in its own /two, under the mount the running system has there too, aren't in the backup
tree: /two (tmpfs home) bound from /run/s/home
tree: /var/x/y (tmpfs u) mounted read-only (nothing mounts it)
tree: /run/be/b (tmpfs home) bound from /run/s/home
tree: /view (tmpfs v) bound from its snapshot (/sub)
tree: /zfs (tmpfs z) bound from its snapshot (other)
tree: /var/x/z (tmpfs l) bound from its live subvolume (/sub)
tree: /void/n (tmpfs m) bound from the live subvolume (/), a nested subvolume's
tree: /run staged (a tmpfs with its metadata and the 3 directories it holds on its source: a, lock, a/b, for the mount points the running system has under it)
tree: /var staged (a tmpfs with its metadata and the directory it holds on its source: log, for the mount points the running system has under it)
tree: /void staged (a tmpfs with its metadata, for the mount points the running system has under it)
";
            assert_eq!(said, want);
            let mut t = t.unwrap();
            assert_eq!((t.dir.as_path(), t.built.len()), (Path::new(T), plan.len()));
            assert_eq!(t.staged, ["/run", "/var", "/void"]);
            for (b, line) in t.built.iter().zip(plan) {
                let start = format!("{} {} {} {}", b.path, b.fstype, b.source, b.how);
                assert!(line.starts_with(&start), "{start}: {line}");
            }

            // Each mount, in order, and what it is of; none from below a source.
            let of = |m: &Mount| format!("{}={}:{}", &m.target[T.len()..], m.source, m.root);
            let all: Vec<String> = mounts(T).iter().map(of).collect();
            let want = "=root:/ /run=bko-backup-stage:/ /var=bko-backup-stage:/ \
                /void=bko-backup-stage:/ /home=home:/ /home/nest=other:/sub \
                /run/be/a=hinted:/ /two=home:/ /var/x/y=two:/ /run/be/b=home:/ \
                /view=other:/sub /zfs=other:/ /var/x/z=other:/sub /void/n=other:/";
            assert_eq!(all.join(" "), want);
            let table = crate::ns::read_lossy("/proc/thread-self/mountinfo").unwrap();
            let tree = |l: &&str| l.contains(" /run/t ") || l.contains(" /run/t/");
            for line in table.lines().filter(tree) {
                let good = line.contains(" ro,nosuid,nodev,noexec,") && !line.contains("shared:");
                let sized = line.contains("size=1024k") == line.contains("bko-backup-stage");
                assert!(good && sized, "{line}");
            }
            // The stages: the source's metadata, and nothing made in the source,
            // which can still be written itself.
            for at in ["run", "run/a", "run/a/b", "run/lock", "var", "void"] {
                let [stage, source] = [T, "/run/s/root"].map(|top| meta(&format!("{top}/{at}")));
                assert_eq!(stage, source, "{at}");
            }
            assert_eq!(meta("/run/t/run/be").0, 0o40_755);
            assert!(fs::create_dir("/run/t/var/new").is_err());
            assert!(!Path::new("/run/s/root/run/be").exists());
            fs::write("/run/s/home/new", "").unwrap();
            // Files of each; the command's words, and its mount made read-only.
            let read = |f: PathBuf| fs::read_to_string(f).unwrap();
            assert_eq!(read("/run/log".into()), "ro-mount -x hinted /run/h/5\n");
            let files = ["run/be/b/f", "home/nest/f", "zfs/f"].map(|f| read(t.dir.join(f)));
            assert_eq!(files.concat(), "home\nsub\nother\n");
            let options = &mounts("/run/h/5")[1].options;
            assert!(has_opt(options, "ro"), "{options}");
            assert_eq!(meta(H).0, 0o40_700);

            assert_eq!((t.release(), left()), (vec![], vec![]));
            assert!(t.stages.is_empty());
            // Once only: what is mounted there later is another's.
            sh("mkdir /run/t; mount -t tmpfs t /run/t");
            assert_eq!(t.release(), [""; 0]);
            drop(t);
            assert_eq!(mounts(T).len(), 1);
            // What the folder itself has isn't in the file system above.
            sh("umount /run/t; mkdir /run/t/x");
            let (t, again) = told(&plan);
            assert_eq!(again, said);
            drop(t);
            assert_eq!((left(), mounts(T).len()), (vec![T.into()], 0));
            assert_eq!(mounts("/run/t2").len(), 1);
        });
    }

    /// A missing mount point between two that are there: what is mounted on
    /// those is no part of the stage, and neither hides the other.
    #[test]
    fn a_missing_one_beside_others() {
        boxed("a_missing_one_beside_others", || {
            sh(FILE_SYSTEMS);
            sh(
                "mkdir /run/s/root/pool /run/s/pool; mount -t tmpfs pool /run/s/pool
                cd /run/s/pool; mkdir -p a c/in top/low; chmod 710 a; chmod 1750 c top/low
                chmod 700 . top c/in; touch -d '2001-02-03 04:05:06.5' a c/in c top/low top .",
            );
            let open_files = || fs::read_dir("/proc/self/fd").unwrap().count();
            let before = open_files();
            let pool = [ROOT, "/pool tmpfs pool live /run/s/pool"];
            for (places, staged, all) in [
                (&["b", "c"][..], "/pool", &["", "a", "c", "c/in"][..]),
                (
                    &["a", "b", "c", "top/low/new", "top/new"],
                    "/pool",
                    &["", "top", "top/low", "a", "c", "c/in"],
                ),
                // The lower of two directories to stage comes first here.
                (
                    &["top/low/new", "top/new"],
                    "/pool/top",
                    &["top", "top/low"],
                ),
            ] {
                let line = |at: &&str| format!("/pool/{at} tmpfs home live /run/s/home");
                let below: Vec<String> = places.iter().map(line).collect();
                let plan: Vec<&str> = pool.into_iter().chain(below.iter().map(|l| &**l)).collect();
                let (t, said) = told(&plan);
                let mut t = t.expect(&said);
                assert_eq!(t.staged, [staged], "{said}");
                for at in places {
                    let f = fs::read_to_string(format!("{T}/pool/{at}/f"));
                    assert_eq!(f.unwrap(), "home\n", "{at}");
                }
                // (The copied directories under the others' mounts too.)
                for at in places.iter().filter(|at| matches!(**at, "a" | "c")) {
                    sh(&format!("umount {T}/pool/{at}"));
                }
                for at in all {
                    let [stage, source] =
                        [T, "/run/s"].map(|top| meta(&format!("{top}/pool/{at}")));
                    assert_eq!(stage, source, "{at}");
                }
                assert_eq!((t.release(), left()), (vec![], vec![]));
                // None is left that would keep a stage's tmpfs.
                assert_eq!(open_files(), before);
            }
            // A file under another's mount is the directory's own, and said so.
            sh("echo >/run/s/pool/a/own");
            let [a, b] = ["a", "b"].map(|at| format!("/pool/{at} tmpfs home live /run/s/home"));
            let why = told(&[pool[0], pool[1], &a, &b]).1;
            assert!(why.contains("Refused tree_stage: /pool/b isn't"), "{why}");
            assert!(why.contains("there: /pool/a/own isn't a dir"), "{why}");
            assert_eq!(left(), Vec::<PathBuf>::new());
        });
    }

    /// No path brings a control character into what is said.
    #[test]
    fn control_characters() {
        boxed("control_characters", || {
            sh(FILE_SYSTEMS);
            sh(
                "cd /run/s/root; e=$(printf '\\033'); mkdir run/$e two/$e home/$e; ln -s opt l$e
                mkdir zfs/$e; touch zfs/$e/$e; mkdir /run/s/$e; mount --bind /run/s/home /run/s/$e",
            );
            for (line, want) in [
                (
                    "/run/\x1b tmpfs home live /run/s/\x1b",
                    "bound from /run/s/\\u{1b}\n",
                ),
                (
                    "/run/x\x1b tmpfs home live /run/s/home",
                    "source: \\u{1b}, a, lock, a/b, for",
                ),
                (
                    "/home tmpfs \x1b live /run/s/home",
                    "not the dump's \\u{1b}",
                ),
                (
                    "/l\x1b tmpfs home live /run/s/home",
                    "/l\\u{1b} is a symbolic link",
                ),
                (
                    "/zfs/x\x1b tmpfs home live /run/s/home",
                    "/zfs/x\\u{1b} isn't in the tree",
                ),
                (
                    "/zfs/x tmpfs home live /run/s/home",
                    "/zfs/\\u{1b}/\\u{1b} isn't a dir",
                ),
                ("/two/\x1b tmpfs \x1b hint mode=x", "/two/\\u{1b}: `mount"),
                (
                    "/zfs/\x1b tmpfs \x1b hint ro",
                    "/zfs/\\u{1b} (tmpfs \\u{1b}): the running",
                ),
                (
                    "/two/\x1b tmpfs home live /none\x1b",
                    "mounted at /none\\u{1b} now",
                ),
            ] {
                let said = told(&[ROOT, line]).1;
                assert!(said.contains(want), "{said:?}");
                assert!(!said.contains('\x1b'), "{said:?}");
            }
        });
    }

    /// Each entry that comes after /, and the error (`*`: it goes on in the
    /// system's words).  `bko-holt rm` removes the box's bko-holt.
    const REFUSED: &str = "
/link tmpfs home live /run/s/home => Refused tree_link: /link is a symbolic link on the way to /link in the tree: refused, as a link could lead a mount elsewhere
/link/x tmpfs home live /run/s/home => Refused tree_link: /link is a symbolic link on the way to /link/x in the tree: refused, as a link could lead a mount elsewhere
/deep/er/f tmpfs home live /run/s/home => Refused tree_link: /deep/er/f isn't a directory, on the way to /deep/er/f in the tree
/LONG tmpfs home live /run/s/home => Failed tree: /LONG: File name too long (os error 36)
/var/x/LONG tmpfs home live /run/s/home => Failed tree: /var/x/LONG: File name too long (os error 36)
/none tmpfs home live /run/s/home => Refused tree_stage: /none isn't in the tree, and /, where it would go, holds more than empty directories on its own file system (under what the running system mounts there: //file isn't a directory): the tree can't place it
/deep/x tmpfs home live /run/s/home => Refused tree_stage: /deep/x isn't in the tree, and /deep, where it would go, holds more than empty directories on its own file system (under what the running system mounts there: /deep/er/f isn't a directory): the tree can't place it
/opt tmpfs h hint ro => Refused tree_hidden: /opt (tmpfs h): the running system doesn't mount it, and the file system above has 1 entry in its own /opt, which the running system shows: mounted there for the backup, it would leave them out (move them, or mount it where the system does)
/two tmpfs u unmounted ro => Refused tree_hidden: /two (tmpfs u): the running system doesn't mount it, and the file system above has 2 entries in its own /two, which the running system shows: mounted there for the backup, it would leave them out (move them, or mount it where the system does)
/two tmpfs z snapshot-lost /run/s/other / => Refused tree_hidden: /two (tmpfs z): the running system doesn't mount it, and the file system above has 2 entries in its own /two, which the running system shows: mounted there for the backup, it would leave them out (move them, or mount it where the system does)
/home tmpfs x live /run/s => Failed tree: /home (tmpfs x): nothing is mounted at /run/s now
/home tmpfs other live /run/s/part => Refused tree_partial: /home (tmpfs other): /run/s/part shows /sub of it, not its root, so the backup would take that directory for the whole file system: mount its root there
/home tmpfs v snapshot /run/s/part /old => Failed tree: /home: /run/s/part is a tmpfs mount of /sub now, not the tmpfs view of /old the run made
/home tmpfs x hint mode=x => Failed tree: /home: `mount -t tmpfs -o mode=x -- hinted /run/h/1` exited *
/home tmpfs x hint - bko-holt ro-mount /mnt => Failed tree: /home: `/run/holt ro-mount /run/h/1` exited 3: no key
/home tmpfs x hint - bko-holt rm a /mnt => Failed tree: /home: `/run/holt rm a /run/h/1` mounted nothing at /run/h/1
/home tmpfs x hint - bko-holt x /mnt => Failed tree: /home: /run/holt: /run/holt couldn't be started: No such file or directory (os error 2)";

    #[test]
    fn refusals() {
        boxed("refusals", || {
            const BOUND: &str = "tree: / (tmpfs root) bound from /run/s/root\n";
            sh(FILE_SYSTEMS);
            holt("[ $1 != rm ] || exec rm $0; mount -t tmpfs one $at; echo 'no key' >&2; exit 3");
            for (case, want) in cases(REFUSED) {
                let [line, want] = [case, want].map(|t| t.replace("LONG", &"x".repeat(256)));
                let mut got = told(&[ROOT, &line]).1.replacen(BOUND, "", 1);
                if let Some(start) = want.strip_suffix('*') {
                    got.replace_range(start.len().min(got.len()).., "*");
                }
                assert_eq!((got, left()), (want, vec![]), "{case}");
            }
            for plan in [&[][..], &["/home tmpfs home live /run/s/home"]] {
                let want = "Failed tree: the tree's first entry isn't /";
                assert_eq!((told(plan).1, left()), (want.into(), vec![]), "{plan:?}");
            }
            // A directory to stage that can't be read through isn't said to
            // hold more than it does: here the open files run out.
            sh("mkdir /run/s/root/many; cd /run/s/root/many; mkdir $(seq 99)");
            let limit = |n: u32| sh(&format!("prlimit --pid $PPID --nofile={n}:"));
            limit(64);
            let got = told(&[ROOT, "/many/new tmpfs home live /run/s/home"]).1;
            limit(1024);
            let why = got.strip_prefix(BOUND).unwrap_or(&got);
            assert!(why.starts_with("Failed tree: /many/"), "{got}");
            assert!(why.ends_with("Too many open files (os error 24)"), "{got}");
            assert_eq!(left(), Vec::<PathBuf>::new());
            // A stage that can't be finished: it is made read-only.
            let plan = [ROOT, "/run/be tmpfs home live /run/s/home"];
            let read_only = sys::MS_REMOUNT | sys::MS_RDONLY;
            let mut spoil = |_: &str| drop(sys::mount(None, "/run/t/run", None, read_only, None));
            let end = error(&build(Path::new(T), &plan, &mut spoil));
            let want = "Failed tree: /run/a/b: its own metadata can't be put on its stage";
            assert!(end.starts_with(want), "{end}");
            assert_eq!(left(), Vec::<PathBuf>::new());
            // Another's mount at the tree: refused, but taken away (an old
            // fault); one below it stays, as nothing is mounted at the tree.
            for (at, left) in [(T, 0), ("/run/t/x", 1)] {
                sh(&format!("mkdir -p {at}; mount -t tmpfs t {at}"));
                assert_eq!(told(&[ROOT]).1, "Failed tree: /run/t is mounted already");
                assert_eq!(mounts(T).len(), left, "{at}");
            }
            let odd = Path::new(OsStr::from_bytes(b"/run/\xe9"));
            let got = error(&build(odd, &[], &mut |_| ()));
            let want = "Failed tree: /run/\u{fffd} isn't UTF-8";
            assert_eq!((&*got, odd.exists()), (want, false));
        });
    }

    fn empty(dir: &str) -> Tree {
        Tree {
            dir: dir.into(),
            built: vec![],
            staged: vec![],
            hints: vec![],
            stages: vec![],
            released: false,
        }
    }

    /// The tree, and the mount that `bind` is told of: its target, device and
    /// root (that of /run/s/home is ID, `/`).
    const BINDS: &str = "
/run/t /run/s/home ID / =>
/run/t /run/s/home ID /x => /run/t: the bind is of home (device ID, root /, ro,nosuid,nodev,noexec,relatime), not of home (device ID, root /x)
/run/t /run/s/home 0:x / => /run/t: the bind is of home (device ID, root /, ro,nosuid,nodev,noexec,relatime), not of home (device 0:x, root /)
/run/t /run/none ID / => /run/none isn't there
/run/./t /run/s/home ID / => /run/./t: no mount there after its bind";

    /// What a whole run meets only in a race.
    #[test]
    fn a_bind_of_another_mount() {
        boxed("a_bind_of_another_mount", || {
            sh(FILE_SYSTEMS);
            let home = mounts("/run/s/home").remove(0);
            for (case, want) in cases(BINDS) {
                sh("mkdir -p /run/t");
                let [case, want] = [case, want].map(|t| t.replace("ID", &home.devno));
                let w: Vec<&str> = case.split(' ').collect();
                let mut src = home.clone();
                (src.target, src.devno, src.root) = (w[1].into(), w[2].into(), w[3].into());
                let got = error(&Tree::bind(&entry(ROOT), &src, w[0]));
                assert_eq!(got.trim_start_matches("Failed tree: "), want, "{case}");
            }
        });
    }

    /// A stage at PATH with its root at ROOT, its metadata and its directories'
    /// (owner, an attribute); what is said, `|` for a new line.  The box has no
    /// owner 5, no tmpfs takes the attributes, and /run/v/x isn't a mount's root.
    const STAGES: &str = "
/ /run/v 0,btrfs.x 0,btrfs.x => tree: /sub/in staged: WARNED|tree: /sub staged: WARNED|tree: / staged: WARNED|tree: / staged (a tmpfs with its metadata and the 2 directories it holds on its source: sub, sub/in, for the mount points the running system has under it)|
/v /run/v 5,bad.x 0,btrfs.x => tree: /v/sub/in staged: WARNED|tree: /v/sub staged: WARNED|Failed tree: /v: CANNOT
/v /run/v 0,btrfs.x 5,bad.x => Failed tree: /v/sub/in: CANNOT
/v /run/v/x 0,btrfs.x 0,btrfs.x => tree: /v/sub/in staged: WARNED|tree: /v/sub staged: WARNED|tree: /v staged: WARNED|Failed tree: /v: its stage can't be made read-only: Invalid argument (os error 22)";

    #[test]
    fn metadata_of_a_stage() {
        const WARNED: &str = "xattr btrfs.x: the target's file system doesn't take btrfs's properties (Operation not supported (os error 95)), so it isn't set";
        const CANNOT: &str = "its own metadata can't be put on its stage in the tree: owner 5:0: Invalid argument (os error 22); xattr bad.x: Operation not supported (os error 95)";
        boxed("metadata_of_a_stage", || {
            for (case, want) in cases(STAGES) {
                sh("mkdir -p /run/v; mount -t tmpfs t /run/v; cd /run/v; mkdir -p sub/in x/sub/in");
                // With the attributes that are there already: a security label stays.
                let there = crate::rootmeta::root_meta(Path::new("/run/v")).unwrap();
                let snapshot_root = |owner_xattr: &str| {
                    let (uid, name) = owner_xattr.split_once(',').unwrap();
                    let xattrs = format!(r#""xattrs":[{{"name":"{name}","hex":"78"}},"#);
                    let text = there.compact().replace(r#""xattrs":["#, &xattrs);
                    let text = text.replace(r#""uid":0"#, &format!(r#""uid":{uid}"#));
                    bko_holt::json::parse(&text.replace(",]", "]")).unwrap()
                };
                let w: Vec<&str> = case.split(' ').collect();
                let held = |p: &str| hold(p, O_DIRECTORY).unwrap().unwrap();
                let dirs = ["sub", "sub/in"].map(|d| {
                    (
                        d.into(),
                        held(&format!("{}/{d}", w[1])),
                        snapshot_root(w[3]),
                    )
                });
                let mut t = empty("/run/none");
                t.stages.push(Staged {
                    path: w[0].into(),
                    root: held(w[1]),
                    meta: snapshot_root(w[2]),
                    dirs: dirs.into(),
                });
                let mut said = String::new();
                let end = t.finish_stages(&mut |l| said = format!("{said}{l}\n"));
                let want = want.replace("WARNED", WARNED).replace("CANNOT", CANNOT);
                assert_eq!(said + &error(&end), want.replace('|', "\n"), "{case}");
            }
        });
    }

    /// An umount that fails is said, once, and the rest goes on; the last hint
    /// goes first, with all that is mounted on its folder.
    #[test]
    fn what_release_leaves() {
        boxed("what_release_leaves", || {
            sh("cd /run; mkdir -p u/x h1/x h10 a c/b s/b; mount -t tmpfs t u/x; mount -t tmpfs t h1/x
                mount -t tmpfs t h10; mount --bind s a; mount -t tmpfs t a/b; mount -t tmpfs t a/b");
            let mut t = empty("/run/u");
            let hints = ["/run/a", "/run/a/b", "/run/c/b", "/run/h1"];
            t.hints.extend(hints.map(PathBuf::from));
            let stuck = |p: &str| format!("{p}: Invalid argument (os error 22)");
            assert_eq!(t.release(), [stuck("/run/u"), stuck("/run/h1")]);
            for gone in ["/run/a", "/run/s/b", "/run/c/b"] {
                assert!(!Path::new(gone).exists(), "{gone}");
            }
            sh("umount /run/h1/x");
            assert_eq!(empty("/run/h1").release(), [""; 0]);
        });
    }

    /// A folder's mode once `make_dir_700` was asked for it.
    const FOLDERS: &str = "
/run/there 755 =>
/run/new/er 700 =>
/run/new 700 =>
/run/link 777 => Failed tree: /run/link isn't a directory
/run/file 644 => Failed tree: can't make /run/file: File exists (os error 17)";

    /// What is done in a folder of 256; what is wrong with it then.
    const FOLDERS_REFUSED: &str = r#"
mkdir c => /k holds more than 256 directories
rm -r b/*; touch a/x/w/f => /k/a/x/w/f isn't a directory
mkdir a/$(printf '\351') => /k/a/: "\xE9" isn't UTF-8"#;

    #[test]
    fn folders() {
        boxed("folders", || {
            sh("cd /run; mkdir -m 755 there; ln -s there link; echo >file");
            for (case, want) in cases(FOLDERS) {
                let (at, mode) = case.split_once(' ').unwrap();
                assert_eq!(error(&make_dir_700(Path::new(at))), want);
                assert_eq!(format!("{:o}", meta(at).0 & 0o7777), mode, "{at}");
            }
            // The most directories a stage may hold, then one more; then others.
            sh("mkdir /run/k; cd /run/k; mkdir -p b/y a/x/w a/v; mkdir b/$(seq -s ' b/' 250)");
            let names = || {
                let k = hold("/run/k", O_DIRECTORY).unwrap().unwrap();
                let all = skeleton(&k, "/k")?;
                Ok::<Vec<String>, Stop>(all.into_iter().map(|(r, _)| r).collect())
            };
            let all = names().unwrap();
            assert_eq!((all.len(), STAGE_DIRS_MAX), (256, 256));
            assert_eq!(all[..6], ["a", "b", "a/v", "a/x", "a/x/w", "b/1"]);
            for (case, want) in cases(FOLDERS_REFUSED) {
                sh(&format!("cd /run/k; {case}"));
                let want = format!("Refused tree_stage: {want}");
                assert_eq!(error(&names()), want);
            }
        });
    }

    /// An entry; what is mounted at /at: its root, type, source and options;
    /// the error.  An entry whose source is `@` has the subvolume `/@/`.
    const SOURCES: &str = "
/p ext4 dev live /at | / ext4 dev rw =>
/p ext4 dev live /at | / xfs dev rw => Failed tree: /p: /at is a xfs mount now, not the dump's ext4
/p ext4 dev live /at | / ext4 new rw => Failed tree: /p: /at is mounted from new now, not the dump's dev
/p ext4 dev live /at | /d ext4 new rw => Failed tree: /p: /at is mounted from new now, not the dump's dev
/p ext4 dev live /at | /d ext4 dev rw => PARTIAL
/p ext4 dev hint ro | / ext4 new rw =>
/p ext4 dev hint ro | / xfs dev rw => Failed tree: /p: /at is a xfs mount now, not the dump's ext4
/p zfs dev unmounted ro | /d zfs new rw => PARTIAL
/p btrfs @ live /at | /@ btrfs @ rw,subvol=/@ =>
/p btrfs @ live /at | / btrfs @ rw =>
/p btrfs @ live /at | /@/d btrfs @ rw,subvol=/@ => PARTIAL
/p btrfs @ live /at | /home btrfs @ rw,subvol=/home => PARTIAL
/p btrfs dev live /at | /home btrfs dev rw,subvol=/home =>
/p btrfs dev snapshot /v /s | /s btrfs new rw,subvol=/x =>
/p btrfs dev nested /v /s | / btrfs dev rw => Failed tree: /p: /v is a btrfs mount of / now, not the btrfs view of /s the run made
/p zfs dev snapshot-lost /v / | / xfs dev rw => Failed tree: /p: /v is a xfs mount of / now, not the zfs view of / the run made";

    #[test]
    fn sources() {
        const PARTIAL: &str = "Refused tree_partial: /p (FS): /at shows ROOT of it, not its root, so the backup would take that directory for the whole file system: mount its root there";
        for (case, want) in cases(SOURCES) {
            let (line, mount) = case.split_once(" | ").unwrap();
            let (root, mount) = mount.split_once(' ').unwrap();
            let table = parse_mountinfo(&format!("9 1 0:9 {root} /at ro - {mount}"));
            let mut e = entry(line);
            // Slashes at its ends don't count.
            e.subvol = (e.source == "@").then(|| "/@/".into());
            let how = line.split(' ').nth(3).unwrap();
            let fs = format!("{} {}", e.fstype, e.source);
            let partial = PARTIAL.replace("FS", &fs).replace("ROOT", root);
            let want = want.replace("PARTIAL", &partial);
            assert_eq!(error(&check_source(&e, &table[0], how)), want, "{case}");
        }
    }

    #[test]
    fn small_parts() {
        // (Whole options: ext4's `errors=remount-ro` isn't `ro`.)
        assert!(has_opt("x,ro", "ro") && !has_opt("rw,errors=remount-ro", "ro"));
        let o = Options::new(PathBuf::from("/b/holt").into());
        let paths = [&o.tree, &o.hint_dir, o.holt.name()].map(|p| p.to_str().unwrap());
        assert_eq!(paths, [TREE_DIR, HINT_DIR, "/b/holt"]);
        assert_eq!(HINT_TIMEOUT.as_secs(), 600);
    }
}
