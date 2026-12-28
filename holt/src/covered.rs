//! Filesystems another mount hid when the dump was made: something was
//! mounted on one at the same place, or over a directory above it.  The
//! mount table lists it, but whoever reads its mount point reads what covers
//! it, so no backup of files has what is on it.  `dump` says so (`warn`) and
//! records what covers it in the mount's entry of `storage.mounts`
//! (`covered_by`), from which load says what a restore makes of the two
//! (load/covered.rs).  Nor is it one of `storage.backup_sources` there
//! (`is_source`).
//!
//! On a system whose backup is its own partitions, one of those under another
//! disk is more than a loss: the backup would have that disk's files as the
//! system's.  There the system's module refuses the dump (`OwnPlaces`), and
//! nothing more is said of it here.
//!
//! What isn't in the mount table of the dump, as it is no disk's (a memory
//! filesystem, an overlay), may be over a directory of one.  Where another mount
//! shows that directory's files (a btrfs's top level), `dump` and `load` warn that
//! they are to be restored from there by hand (`mounted_over`).  `dump` warns too of
//! the files under a second mount of a btrfs's subvolume, which no restore puts back,
//! unless fstab has both that mount and another that shows them.
//!
//! Nothing is said, as nothing is lost, of
//!   - one that is seen all the same, at another place or in what covers it:
//!     a bind of the same tree, systemd-sysext's overlay on a /usr of its own,
//!     a union (mergerfs) with the place as one of its branches
//!     (`mounts::shows`);
//!   - a btrfs's top level, where every subvolume that the dump lists is seen
//!     so, and it has no files outside them (`own_files`, report/btrfs.rs; an
//!     older dump can't tell);
//!   - what isn't on the dump's disks: a memory filesystem, a share, a disk
//!     left out with --only-disk or --exclude-disk, and a loop mount, whose
//!     file is on a filesystem that is in the backup or is said itself;
//!   - one that a backup mounts itself (a backup source with a `mount`); a
//!     raw partition, which it has an image of, isn't in `storage.mounts`;
//!   - Ubuntu's ZFS key store, left out on purpose
//!     (`report::runtime_keystores`);
//!   - one below /run in an installed system that the rescue stick opened:
//!     the stick's own /dev, /proc, /sys and /run are over the tree's for
//!     the dump alone (bko-stick-lib `chroot_dump`), and off again when the
//!     backup reads it.

use crate::blockdev::{self, BlockDev, Kind};
use crate::json::{Obj, Value};
use crate::load::commands::nobara_job_path;
use crate::load::layout::find_device;
use crate::load::shared::{Sub, is_snapshot, under_dir};
pub(crate) use crate::mounts::bare;
use crate::mounts::{self, Mount};
use crate::report::BackupSource;
use crate::sys::Sys;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::{Duration, Instant};

/// What of a hidden mount's files a backup has all the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    Nothing,
    /// What the mount over it shows of it: a directory of its own, or an
    /// overlay with layers in it.
    Part,
    /// Some of a btrfs's subvolumes, which are mounted elsewhere too.
    Subvolumes,
    /// All of them, at another place.
    All,
    /// All of them, in its own place or by a mount of the backup's own; or
    /// they aren't this dump's to say.
    Moot,
}

impl Seen {
    const WORDS: [(Self, &'static str); 4] = [
        (Self::Part, "part"),
        (Self::Subvolumes, "subvolumes"),
        (Self::All, "all"),
        (Self::Moot, "all"),
    ];

    /// Whether some of them are in no backup.
    pub(crate) fn lost(self) -> bool {
        !matches!(self, Self::All | Self::Moot)
    }
}

/// What hides a mount: the mount over it, named as `storage.mounts` does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cover {
    /// Its own mount point: the hidden mount's, or a directory above that.
    pub target: String,
    pub source: String,
    pub fstype: String,
    /// The dump's device; None where the dump has none for it.
    pub device: Option<String>,
    /// The directory of its filesystem that it shows (FSROOT).
    pub root: String,
    /// A btrfs mount's subvolume.
    pub subvol: Option<String>,
    /// What a backup has of the mount that it hides.
    pub seen: Seen,
}

impl Cover {
    fn of(c: &Mount, device: Option<&str>, seen: Seen) -> Self {
        Self {
            target: c.target.clone(),
            source: c.source.clone(),
            fstype: c.fstype.clone(),
            device: device.map(str::to_string),
            root: c.root.clone(),
            subvol: (c.fstype == "btrfs")
                .then(|| c.btrfs_subvol())
                .flatten()
                .map(|s| mounts::unescape(&s)),
            seen,
        }
    }

    /// E, an entry of `storage.mounts`, over a mount that was read at another
    /// place too.
    pub(crate) fn by(e: &Value) -> Self {
        let s = |k: &str| e.get_str(k).unwrap_or_default().to_string();
        Self {
            target: s("target"),
            source: s("source"),
            fstype: s("fstype"),
            device: e.get_str("device").map(str::to_string),
            root: s("root"),
            subvol: subvol(e).map(|sv| format!("/{sv}")),
            seen: Seen::All,
        }
    }

    /// Whether it is a view of the directory AT that it is mounted on, which
    /// shows what was mounted there before (a bindfs of /srv on /srv).
    pub(crate) fn is_view_of(&self, at: &str) -> bool {
        [&self.target, &self.source]
            .iter()
            .all(|p| trim(p) == trim(at))
    }

    /// Whether it is a union of directories with AT, which it is mounted on,
    /// among them.
    pub(crate) fn is_union_with(&self, at: &str) -> bool {
        let dirs = mounts::source_dirs(&self.fstype, &self.source);
        let is_at = |p: &str| trim(p) == trim(at);
        dirs.len() > 1 && is_at(&self.target) && dirs.into_iter().any(is_at)
    }

    fn to_json(&self) -> Value {
        let word = Seen::WORDS.iter().find(|(s, _)| *s == self.seen);
        Obj::new()
            .set("target", self.target.as_str())
            .set("source", self.source.as_str())
            .set("fstype", self.fstype.as_str())
            .set("device", self.device.clone())
            .set("root", self.root.as_str())
            .set_some("subvol", self.subvol.clone())
            .set_some("seen", word.map(|(_, w)| *w))
            .build()
    }

    fn from_json(v: &Value) -> Option<Self> {
        let s = |k: &str| v.get_str(k).map(str::to_string);
        let word = Seen::WORDS
            .iter()
            .find(|(_, w)| Some(*w) == v.get_str("seen"));
        Some(Self {
            target: s("target")?,
            source: s("source")?,
            fstype: s("fstype")?,
            device: s("device"),
            root: s("root").unwrap_or_else(|| "/".into()),
            subvol: s("subvol"),
            seen: word.map_or(Seen::Nothing, |(s, _)| *s),
        })
    }

    /// Its name in a message: the source, with its type, its label in dump
    /// V and, where it isn't a whole filesystem, what of it is mounted.
    pub(crate) fn name(&self, v: &Value) -> String {
        let dev = self.device.as_deref().and_then(|d| find_device(v, d));
        self.named(&dev.map(label).unwrap_or_default())
    }

    /// `name`, with its label as `label` writes it.
    fn named(&self, label: &str) -> String {
        if self.source == self.fstype {
            let an = if self.fstype.starts_with(['a', 'e', 'i', 'o', 'u']) {
                "an"
            } else {
                "a"
            };
            return format!("{an} {}", self.fstype);
        }
        let part = part(&self.fstype, &self.root, self.subvol.as_deref())
            .map(|p| format!(", {p}"))
            .unwrap_or_default();
        format!("{} ({}{label}{part})", self.source, self.fstype)
    }

    /// Where it is mounted, seen from the mount at AT that it hides.
    pub(crate) fn over(&self, at: &str) -> &str {
        if self.target == at {
            "it"
        } else {
            &self.target
        }
    }
}

/// The label of device D, quoted, with a space before it.
fn label(d: &Value) -> String {
    d.str_at(&["content", "label"])
        .map(|l| format!(" \"{l}\""))
        .unwrap_or_default()
}

/// The subvolume of E, a btrfs's entry of `storage.mounts` (whose options
/// have the kernel's `\040` for a space), without its slashes.
pub(crate) fn subvol(e: &Value) -> Option<String> {
    let o = e.get_str("super_options").unwrap_or_default();
    (e.get_str("fstype") == Some("btrfs"))
        .then(|| mounts::kernel_subvol(o))
        .flatten()
        .map(bare)
}

/// The other way round.  (`bare` needs no more escaped than this.)
pub(crate) fn as_kernel(subvol: &str) -> String {
    format!("/{}", subvol.trim_matches('/').replace('\\', "\\134"))
}

/// The subvolume of the btrfs that dump V says was mounted at AT, SAID in one of
/// its lists, without its slashes and escapes.  An older dump may have cut that at
/// a comma; the mount's own entry has all of it.
pub(crate) fn subvol_at(v: &Value, at: &str, said: &str) -> String {
    let said = bare(said);
    let here = v.arr_at(&["storage", "mounts"]).iter();
    let here = here.filter(|e| e.get_str("target").map(trim) == Some(trim(at)));
    let all: Vec<String> = here.filter_map(subvol).collect();
    let is_cut = |sv: &&String| sv.strip_prefix(&said).is_some_and(|x| x.starts_with(','));
    match all.iter().find(is_cut) {
        Some(whole) if !all.contains(&said) => whole.clone(),
        _ => said,
    }
}

/// `subvol_at` of S, a backup source of dump V.
pub(crate) fn source_subvol(v: &Value, s: &Value) -> Option<String> {
    let at = s.get_str("from").or(s.get_str("path")).unwrap_or_default();
    Some(subvol_at(v, at, s.get_str("subvol")?))
}

/// What of its filesystem a mount shows, where it isn't all of it: of a
/// btrfs, a subvolume; the directory ROOT.
fn part(fstype: &str, root: &str, subvol: Option<&str>) -> Option<String> {
    let root_of = root.trim_matches('/');
    let sv = subvol.unwrap_or_default().trim_matches('/');
    match (root_of == sv, sv.is_empty()) {
        (true, true) => None,
        (true, false) => Some(format!("subvolume {sv}")),
        // (An old kernel's btrfs mount doesn't say its subvolume.)
        (false, _) if fstype == "btrfs" && subvol.is_none() => Some(format!("subvolume {root_of}")),
        (false, _) => Some(format!("only its directory {root}")),
    }
}

/// The mounts of dump V that another one hides: their places in
/// `storage.mounts`, what covers each, and what of it a backup has all the
/// same.  MOUNTS are its mounts, in its order, of ALL the system's; only
/// those at PLACES are looked at.
fn find(
    v: &Value,
    all: &[Mount],
    mounts: &[&Mount],
    places: impl Fn(&str) -> bool,
) -> Vec<(usize, Cover)> {
    let entries = v.arr_at(&["storage", "mounts"]);
    let device = |c: &Mount| {
        let i = mounts.iter().position(|m| std::ptr::eq(*m, c))?;
        entries.get(i)?.get_str("device")
    };
    let mut out = Vec::new();
    for (i, (e, m)) in entries.iter().zip(mounts).enumerate() {
        if !places(&m.target) {
            continue;
        }
        if let Some(c) = mounts::covered_by(all, m) {
            let its = !on_the_disks(v, e) || is_for_the_dump(c) || is_keystore(v, &m.target);
            let seen = if its {
                Seen::Moot
            } else {
                seen(v, all, e, m, c)
            };
            out.push((i, Cover::of(c, device(c), seen)));
        }
    }
    out
}

/// Whether the filesystem of E, an entry of dump V's `storage.mounts`, is on
/// one of the dump's disks, and not in a file there (a loop mount).
pub(crate) fn on_the_disks(v: &Value, e: &Value) -> bool {
    // A LUKS container in a file is a mapped device on a loop device.
    fn device(v: &Value, name: &str, depth: usize) -> bool {
        let Some(d) = find_device(v, name) else {
            return false;
        };
        let members = d.arr_at(&["md", "members"]).iter();
        let on: Vec<&str> = members
            .filter_map(|m| m.get_str("device"))
            .chain(d.arr_at(&["slaves"]).iter().filter_map(Value::as_str))
            .collect();
        on.is_empty() || depth > 8 || on.iter().any(|x| device(v, x, depth + 1))
    }
    if e.get_str("fstype") != Some("zfs") {
        return e.get("backing_file").is_none()
            && e.get_str("device").is_some_and(|d| device(v, d, 0));
    }
    // A dataset, of a pool with labels there; not a snapshot.
    let dataset = e.get_str("source").unwrap_or_default();
    let pool = dataset.split('/').next();
    !dataset.contains('@')
        && v.arr_at(&["storage", "zfs", "pools_from_labels"])
            .iter()
            .any(|p| p.get_str("name") == pool)
}

/// Whether C is one of the kernel's and memory's filesystems that the rescue
/// stick binds over the tree of a system it opened while the dump runs.  A
/// running system mounts its own there before anything below them.
fn is_for_the_dump(c: &Mount) -> bool {
    ["/dev", "/proc", "/sys", "/run"].contains(&c.target.as_str()) && !mounts::is_layout_mount(c)
}

/// Whether AT is where dump V's system mounts a ZFS key store that a backup
/// leaves out on purpose.
fn is_keystore(v: &Value, at: &str) -> bool {
    let strs = |k: &str, f: &str| -> Vec<String> {
        let a = v.arr_at(&["storage", k]).iter();
        a.filter_map(|x| x.get_str(f).map(str::to_string)).collect()
    };
    let tools = v.at(&["storage", "zfs", "tools"]).unwrap_or(&Value::Null);
    let fstab = strs("fstab", "file");
    crate::report::runtime_keystores(&strs("mounts", "target"), tools, &fstab)
        .iter()
        .any(|p| p == at)
}

/// Whether M, one of ALL, is what a backup reads at its mount point, so that
/// it is one of `storage.backup_sources` there.  One that another mount hides
/// isn't, unless what is seen in its place shows files of it that no source has
/// elsewhere, and is none itself: an overlay with layers in it, or a directory
/// of its own.
pub(crate) fn is_source(all: &[Mount], m: &Mount) -> bool {
    let Some(c) = mounts::covered_by(all, m) else {
        return true;
    };
    // (A dump with no `/` among its sources is none that load takes.)
    if m.target == "/" || is_for_the_dump(c) {
        return true;
    }
    let Some(x) = mounts::seen_at(all, &m.target) else {
        return false;
    };
    let its_directory = mounts::alias_of(x, &[m]).is_some();
    let shows = |y: &Mount| mounts::shows(all, y, m);
    let its_view = !mounts::is_layout_mount(x) && (shows(x) || x.views_in(&m.target));
    let mut others = all.iter().filter(|y| y.id != m.id && y.id != x.id);
    let elsewhere = |y: &Mount| mounts::is_layout_mount(y) && shows(y) && !mounts::hidden(all, y);
    (its_directory || its_view) && !others.any(elsewhere)
}

/// What a backup reads of the files of M (E of dump V's `storage.mounts`),
/// hidden at its place by C, all the same: where one of the filesystem's own
/// sources shows them, or the backup mounts it itself.  One that is no source
/// (a data disk of a system whose backup is its own tree, or the place's
/// source is what covers it) counts as read where any mount shows it: then
/// the hidden mount isn't what keeps it out of the backup.
fn seen(v: &Value, all: &[Mount], e: &Value, m: &Mount, c: &Mount) -> Seen {
    let there = mounts::seen_at(all, &m.target).filter(|x| mounts::shows(all, x, m));
    match there {
        None => seen_apart(v, all, e, m, c),
        // (A union has the files of its other branches as well, so that load is
        // to know of one that was read at another place too.)
        Some(top) if top.is_union() && seen_apart(v, all, e, m, c) == Seen::All => Seen::All,
        Some(_) => Seen::Moot,
    }
}

/// The same, but for what is seen at its place.
fn seen_apart(v: &Value, all: &[Mount], e: &Value, m: &Mount, c: &Mount) -> Seen {
    let devs = devices(v, e);
    let sources = v.arr_at(&["storage", "backup_sources"]).iter();
    let its: Vec<&Value> = sources
        .filter(|s| match e.get_str("fstype") {
            Some("zfs") => {
                s.get_str("fstype") == Some("zfs") && s.get_str("source") == e.get_str("source")
            }
            _ => s.get_str("device").is_some_and(|d| devs.contains(&d)),
        })
        .collect();
    let from = its.iter().filter_map(|s| s.get_str("from"));
    let read: Vec<&Mount> = if its.is_empty() {
        all.iter().collect()
    } else {
        from.filter_map(|f| mounts::seen_at(all, f)).collect()
    };
    // (Asked last, as it takes all the mounts.)
    let is_seen = |x: &Mount| !its.is_empty() || !mounts::hidden(all, x);
    let sv = |s: Option<&str>| format!("/{}", bare(s.unwrap_or_default()));
    let itself =
        |s: &&&Value| s.get_str("from").is_none() && s.get("mount").is_some_and(|h| !h.is_null());
    let itself: Vec<String> = its
        .iter()
        .filter(itself)
        .map(|s| sv(s.get_str("subvol")))
        .collect();
    let is_itself = |m: &Mount| {
        let of = sv(m.btrfs_subvol().as_deref());
        itself.iter().any(|o| *o == of || mounts::below(o, &of))
    };
    if is_itself(m) {
        return Seen::Moot;
    }
    let is_read =
        |m: &Mount| read.iter().any(|x| mounts::shows(all, x, m) && is_seen(x)) || is_itself(m);
    if is_read(m) {
        return Seen::All;
    }
    // Of a btrfs, the subvolumes below what M shows of it.
    let mut inside = Vec::new();
    if m.fstype == "btrfs" {
        inside = subvolumes(v, &devs);
        inside.retain(|p| mounts::below(&m.root, p));
    }
    let read_inside = inside
        .iter()
        .filter(|p| {
            is_read(&Mount {
                root: (*p).clone(),
                super_options: format!("subvol={}", as_kernel(p)),
                ..m.clone()
            })
        })
        .count();
    // (A dump without their list has their mounts.)
    let inner = |x: &Mount| {
        x.fstype == "btrfs"
            && x.devno == m.devno
            && x.is_subvolume_root()
            && mounts::below(&m.root, &x.root)
            && is_seen(x)
    };
    let some = read_inside > 0 || read.iter().any(|x| inner(x));
    let own_files = btrfs(v, &devs).and_then(|f| f.at(&["top_level", "own_files"])?.as_bool());
    let has_more = own_files == Some(true) || read_inside < inside.len();
    let a_part = c.target == m.target
        && c.devno == m.devno
        && c.fstype == m.fstype
        && mounts::below(&m.root, &c.root);
    // (With a third between them at its place, a view shows that one.)
    let mut on_it = all.iter().filter(|x| x.parent == m.id && x.id != m.id);
    let on_it = on_it.find(|x| x.target == m.target);
    let is_viewed = on_it.is_none_or(|x| x.id == c.id) && c.views_in(&m.target);
    if m.root == "/" && read_inside > 0 && !has_more {
        Seen::All
    } else if some {
        Seen::Subvolumes
    } else if a_part || is_viewed {
        Seen::Part
    } else {
        Seen::Nothing
    }
}

/// The subvolumes that dump V lists of the btrfs on DEVS, from its top level.
pub(crate) fn subvolumes(v: &Value, devs: &[&str]) -> Vec<String> {
    btrfs(v, devs)
        .map(|f| f.arr_at(&["subvolumes"]))
        .unwrap_or_default()
        .iter()
        .filter_map(|s| s.get_str("path"))
        .map(|p| format!("/{}", p.trim_start_matches("<FS_TREE>/").trim_matches('/')))
        .collect()
}

/// Dump V's btrfs on one of DEVS.
pub(crate) fn btrfs<'a>(v: &'a Value, devs: &[&str]) -> Option<&'a Value> {
    v.arr_at(&["storage", "btrfs"]).iter().find(|f| {
        let on = f.arr_at(&["devices"]).iter().filter_map(Value::as_str);
        on.into_iter().any(|d| devs.contains(&d))
    })
}

/// The devices of the filesystem of E, an entry of dump V's
/// `storage.mounts`: its own, and a btrfs's others.
pub(crate) fn devices<'a>(v: &'a Value, e: &'a Value) -> Vec<&'a str> {
    let Some(dev) = e.get_str("device") else {
        return Vec::new();
    };
    let mut out = vec![dev];
    if e.get_str("fstype") == Some("btrfs") {
        let all = btrfs(v, &[dev]).map(|f| f.arr_at(&["devices"]));
        let all = all.unwrap_or_default().iter().filter_map(Value::as_str);
        out.extend(all.filter(|x| *x != dev));
    }
    out
}

/// The subvolume of dump V's btrfs on DEV that a mount with the options OPTS
/// shows, without its slashes ("": the top level).
pub(crate) fn subvol_by(v: &Value, dev: &str, opts: &str) -> String {
    if let Some(sv) = mounts::last_value(opts, "subvol=") {
        return sv.trim_matches('/').to_string();
    }
    let fs = btrfs(v, &[dev]).unwrap_or(&Value::Null);
    let id = mounts::last_value(opts, "subvolid=").and_then(|i| i.parse().ok());
    let id = id.or_else(|| fs.at(&["default_subvolume", "id"])?.as_u64());
    let mut all = fs.arr_at(&["subvolumes"]).iter();
    all.find(|s| s.get_u64("id") == id)
        .and_then(|s| s.get_str("path"))
        .map(|p| p.trim_start_matches("<FS_TREE>/").trim_matches('/'))
        .unwrap_or_default()
        .to_string()
}

/// Whether L, a line of dump V's fstab, mounts the filesystem of E, an entry
/// of its `storage.mounts` (of a btrfs, the subvolume).
pub(crate) fn names(v: &Value, l: &Value, e: &Value) -> bool {
    if e.get_str("fstype") == Some("zfs") {
        return l.get_str("spec").is_some() && l.get_str("spec") == e.get_str("source");
    }
    let opts = mounts::unescape(l.get_str("options").unwrap_or_default());
    l.get_str("resolves_to")
        .is_some_and(|r| devices(v, e).contains(&r))
        && subvol(e).is_none_or(|sv| {
            let dev = e.get_str("device").unwrap_or_default();
            subvol_by(v, dev, &opts) == sv
        })
}

/// PATH without its trailing slashes, `/` kept.
pub(crate) fn trim(p: &str) -> &str {
    match p.trim_end_matches('/') {
        "" => "/",
        t => t,
    }
}

/// What the restored system mounts at a hidden mount's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Nothing that dump V tells of: it was mounted by hand, or by a unit.
    Free,
    /// The hidden filesystem.
    Its,
    Anothers,
}

/// What dump V's system mounts at AT, where the filesystem of E (an entry of
/// `storage.mounts`) was hidden: a ZFS dataset with that mountpoint, mounted
/// after fstab's lines, or what the last of those for it names.
pub(crate) fn place(v: &Value, e: &Value, at: &str) -> Place {
    let here = |p: Option<&str>| p.map(trim) == Some(trim(at));
    let mounted = |d: &&Value| match d.get_str("canmount") {
        Some("off") => false,
        Some("noauto") => d.get_str("mounted") == Some("yes"),
        _ => true,
    };
    let sets = v.arr_at(&["storage", "zfs", "tools", "datasets"]).iter();
    let mut sets = sets.filter(|d| here(d.get_str("mountpoint")));
    if let Some(d) = sets.rfind(mounted) {
        let its = e.get_str("fstype") == Some("zfs") && d.get_str("name") == e.get_str("source");
        return if its { Place::Its } else { Place::Anothers };
    }
    let mut lines = v.arr_at(&["storage", "fstab"]).iter();
    match lines.rfind(|l| here(l.get_str("file"))) {
        None => Place::Free,
        Some(l) if names(v, l, e) => Place::Its,
        Some(_) => Place::Anothers,
    }
}

/// Whether a restore mounts it where whoever mounted it did: not a ZFS
/// dataset (SOURCE) with a mountpoint of its own.
pub(crate) fn by_hand(v: &Value, fstype: Option<&str>, source: Option<&str>) -> bool {
    let sets = v.arr_at(&["storage", "zfs", "tools", "datasets"]).iter();
    let mut its = sets.filter(|d| fstype == Some("zfs") && d.get_str("name") == source);
    its.all(|d| !d.get_str("mountpoint").is_some_and(|m| m.starts_with('/')))
}

/// What to do to have the filesystem that was hidden at each of AT (its
/// entries of dump V's `storage.mounts`, and what covers each) in the next
/// backup, and what hid it too, with nothing else hidden by that; None: there
/// is no simple way.
///
/// What a restore mounts at a place is what fstab names there, whatever was
/// seen there, and what was seen goes onto that.  Where fstab names nothing
/// it is what was mounted by hand (load/unlisted.rs).  And one that was hidden
/// at a place, but read at another, it mounts at that (load/elsewhere.rs).  So
/// the hidden one is to be seen
///
///   - at its own place, unless fstab names another there: then the other
///     would get its files.  Nor if another disk is there too, as it is what
///     would hide it next.  A disk that hides it isn't to be unmounted for
///     that, or it is in no backup itself, but to be mounted elsewhere; not
///     one over a directory above that has it there in fstab, though: the
///     system mounts it there again;
///   - or elsewhere.  Where fstab names it at its own place it is to stay
///     mounted there as well: else it would get the files that are seen there
///     now;
///   - or, where a restore needs it at its own place (one below /boot), there
///     once more, on top of what hides it.
pub(crate) fn ways(v: &Value, at: &[(&Value, &Cover)]) -> Option<String> {
    const UNMOUNT: &str = "unmount what hides it";
    const OTHER: &str = "mount what hides it elsewhere instead";
    let fstab = v.arr_at(&["storage", "fstab"]);
    let hand = crate::load::unlisted::follows_mounts(v);
    // (On ostree fstab has other paths; GNOME OS's isn't mounted.)
    let ostree = crate::load::ostree::of(v).is_some();
    let lines = crate::load::gnomeos::of(v).is_none();
    let entries = v.arr_at(&["storage", "mounts"]);
    let over = |e: &Value, c: &Cover| e.get_str("target") == Some(&c.target);
    // The disks but E's that are mounted at PLACE.
    let others = |e: &Value, place: &str| {
        let all = entries.iter().filter(|x| {
            x.get_str("target") == Some(place)
                && identity(x) != identity(e)
                && (x.get_str("device").is_some() || x.get_str("fstype") == Some("zfs"))
        });
        all.collect::<Vec<_>>()
    };
    let (mut here, mut elsewhere, mut too) = (true, hand, true);
    for (e, c) in at {
        let target = e.get_str("target").unwrap_or_default();
        let place = place(v, e, target);
        let its = place == Place::Its || ostree && fstab.iter().any(|l| names(v, l, e));
        let moves = by_hand(v, e.get_str("fstype"), e.get_str("source"));
        here &= (lines && its || hand && moves && place == Place::Free)
            && (over(e, c) || others(e, target).is_empty());
        let back = crate::load::elsewhere::puts_back(v, e);
        too &= back;
        // (Moved over it, what hides it is listed before it, and load takes
        // the hidden one for what is mounted there: `put_back`.)
        let is_last = last_at(entries, target).is_some_and(|x| identity(x) == identity(e));
        elsewhere &= moves && place != Place::Its && (back || over(e, c) && !is_last);
    }
    // The disks among what is over the mount E: unmounted, one of those is in
    // no backup itself.  (One directory of a disk that is mounted whole too
    // can go.)
    let whole_too = |x: &Value| {
        let mut whole = entries.iter().filter(|o| directory(o).is_empty());
        whole.any(|o| identity(o) == identity(x))
    };
    let disks = |e: &Value, c: &Cover| {
        let mut all = others(e, &c.target);
        all.retain(|x| directory(x).is_empty() || !whole_too(x));
        all
    };
    let one = |e: &Value, c: &Cover| {
        let all = disks(e, c);
        all.len() == 1
            && (c.device.is_some() || c.fstype == "zfs")
            && part(&c.fstype, &c.root, c.subvol.as_deref()).is_none_or(|p| !p.starts_with("only"))
            && by_hand(v, Some(&c.fstype), Some(&c.source))
            && (over(e, c) || place(v, all[0], &c.target) != Place::Its)
    };
    let clear = if at.iter().all(|(e, c)| disks(e, c).is_empty()) {
        Some(UNMOUNT)
    } else {
        at.iter().all(|(e, c)| one(e, c)).then_some(OTHER)
    };
    match (clear.filter(|_| here), elsewhere) {
        (Some(OTHER), true) if at.len() == 1 => {
            Some("mount one of the two elsewhere instead".into())
        }
        (Some(UNMOUNT), true) => Some(format!("{UNMOUNT} or mount it elsewhere")),
        (Some(w), false) => Some(w.to_string()),
        (_, true) => Some("mount it elsewhere".into()),
        (None, false) if too => Some("mount it elsewhere too".into()),
        (None, false) => match at {
            [(e, c)] if here && !over(e, c) => Some(format!(
                "mount it at {} again, over what hides it (which hides what is in that directory now)",
                e.get_str("target").unwrap_or_default()
            )),
            _ => None,
        },
    }
}

/// The last of ENTRIES (`storage.mounts`) mounted at AT, but one of a directory
/// of a filesystem that another of them shows whole.
fn last_at<'a>(entries: &'a [Value], at: &str) -> Option<&'a Value> {
    let here = |e: &&Value| e.get_str("target") == Some(at) && e.get("alias_of").is_none();
    entries.iter().rfind(here)
}

/// What tells the filesystem of E, an entry of `storage.mounts`, from others:
/// its device number, which Linux's dumps have; without it its device, or its
/// source.
pub(crate) fn filesystem(e: &Value) -> Option<&str> {
    let number = e.get_str("devno").filter(|n| !n.is_empty());
    let named = || e.get_str("device").or(e.get_str("source"));
    number.or_else(named)
}

/// What the entries of `storage.mounts` of one filesystem (of a btrfs, one
/// subvolume) have in common.
pub(crate) fn identity(e: &Value) -> (Option<&str>, Option<&str>, Option<String>) {
    (filesystem(e), e.get_str("fstype"), subvol(e))
}

/// The system of dump V, one whose backup is its own tree: its name, and what
/// that tree is.
pub(crate) fn tree_of(v: &Value) -> Option<(&'static str, &'static str)> {
    crate::load::unbacked::own_tree(v).or_else(|| {
        crate::load::steamos::of(v).map(|_| ("SteamOS", "the eight SteamOS partitions only"))
    })
}

/// The same, and whether the filesystem of E, an entry of dump V's
/// `storage.mounts`, is of that tree.
pub(crate) fn own_tree(v: &Value, e: &Value) -> Option<(&'static str, &'static str, bool)> {
    let (os, tree) = tree_of(v)?;
    let devs = devices(v, e);
    let of_it = v
        .arr_at(&["storage", "backup_sources"])
        .iter()
        .any(|s| s.get_str("device").is_some_and(|d| devs.contains(&d)));
    Some((os, tree, of_it))
}

/// The filesystem of E, an entry of dump V's `storage.mounts`, as the start
/// of a sentence on where it is mounted.
fn subject(v: &Value, e: &Value) -> String {
    let source = e.get_str("source").unwrap_or_default();
    if e.get_str("fstype") == Some("zfs") {
        return format!("The ZFS dataset {source} is");
    }
    let name = e.get_str("device").unwrap_or_default();
    let d = find_device(v, name);
    let ty = d
        .and_then(|d| d.str_at(&["content", "type"]))
        .or(e.get_str("fstype"))
        .unwrap_or_default();
    let dm = |k: &str| d.and_then(|d| d.str_at(&["dm", k]));
    let shown = match (dm("vg"), dm("lv"), dm("dm_name")) {
        // (As --accept-empty takes it.)
        (Some(vg), Some(lv), _) => format!("{vg}/{lv}"),
        (_, _, Some(m)) if m != name => format!("{name} ({m})"),
        _ => name.to_string(),
    };
    let label = d.map(label).unwrap_or_default();
    match subvol(e) {
        Some(sv) if !sv.is_empty() => {
            format!("{shown} holds {ty}{label} whose subvolume {sv} is")
        }
        _ => format!("{shown} holds {ty}{label} that is"),
    }
}

/// The warning of a filesystem of dump V, hidden at each of AT: its entries
/// of `storage.mounts`, and what covers each.
fn text(v: &Value, at: &[(&Value, &Cover)]) -> String {
    let e = at[0].0;
    let places: Vec<String> = at
        .iter()
        .map(|(e, c)| {
            let target = e.get_str("target").unwrap_or_default();
            format!(
                "mounted at {target}{} but hidden there by {}, which is mounted over {}",
                directory(e),
                c.name(v),
                c.over(target)
            )
        })
        .collect();
    let some = |s: Seen| at.iter().any(|(_, c)| c.seen == s);
    let (none, ways) = match own_tree(v, e) {
        None => (
            if some(Seen::Subvolumes) {
                "a backup of files has its subvolumes that are mounted by themselves, but none has"
            } else {
                "no backup of files has"
            },
            match ways(v, at) {
                Some(w) => format!(
                    "if it holds data, {w}, then dump and back up again, or back it up another way"
                ),
                None => "if it holds data, back it up another way".to_string(),
            },
        ),
        Some((_, _, true)) => (
            "a backup of files reads that instead, and none has",
            "unmount what hides it, then dump and back up again".to_string(),
        ),
        Some((os, tree, false)) => (
            "no backup of files has",
            format!(
                "if it holds data, back it up another way (the backup of {os} is its own tree, {tree})"
            ),
        ),
    };
    let what = if at.iter().any(|(_, c)| c.seen != Seen::Nothing) {
        "the rest of what is on it"
    } else {
        "what is on it"
    };
    let back = if is_esp(v, e) {
        "brings back at most the boot loader"
    } else {
        "won't bring it back"
    };
    format!(
        "{} {}: {none} {what}, and a restore {back}; {ways}",
        subject(v, e),
        places.join(", and ")
    )
}

/// Whether E, an entry of dump V's `storage.mounts`, is an ESP's: the boot
/// stage writes the boot loader into it.
pub(crate) fn is_esp(v: &Value, e: &Value) -> bool {
    e.get_str("device")
        .and_then(|d| find_device(v, d))
        .is_some_and(crate::load::unbacked::is_esp)
}

/// What of its filesystem E, an entry of `storage.mounts`, shows when that
/// is one directory, in brackets.
pub(crate) fn directory(e: &Value) -> String {
    let root = e.get_str("root").unwrap_or("/");
    let ty = e.get_str("fstype").unwrap_or_default();
    match part(ty, root, subvol(e).as_deref()) {
        Some(p) if p.starts_with("only") => format!(" ({p})"),
        _ => String::new(),
    }
}

/// The mounts of the filesystem on DEV that show only directories of it (of a
/// btrfs: of a subvolume), binds, where no mount of dump V shows what those are
/// in: a backup of files has nothing beside them.  None of what another mount
/// hid (HIDDEN, `groups`'), of an ESP, nor beside an own tree.  (An older dump
/// has no `backup_sources`: what was mounted is taken for one.)
pub(crate) fn only_parts<'a>(
    v: &'a Value,
    dev: &str,
    hidden: &[Vec<(&Value, &Cover)>],
) -> Vec<&'a Value> {
    let its = v.arr_at(&["storage", "mounts"]).iter();
    let its = its.filter(|e| devices(v, e).contains(&dev));
    let (whole, mut parts): (Vec<&Value>, Vec<&Value>) = its.partition(|e| directory(e).is_empty());
    let root = |e: &'a Value| e.get_str("root").unwrap_or_default();
    parts.retain(|e| !whole.iter().any(|w| under_dir(root(e), root(w))));
    let older = v.at(&["storage", "backup_sources"]).is_none();
    let from = v.arr_at(&["storage", "backup_sources"]).iter();
    let from: Vec<&str> = from.filter_map(|b| b.get_str("device")).collect();
    let read = |e: &Value| older || devices(v, e).iter().any(|d| from.contains(d));
    let first = parts.first().copied();
    if tree_of(v).is_some() || first.is_none_or(|e| is_esp(v, e) || !read(e)) {
        parts.clear();
    }
    parts.retain(|e| !hidden.iter().any(|g| identity(g[0].0) == identity(e)));
    parts
}

/// Where PARTS (`only_parts`) were mounted, and what each shows.
pub(crate) fn parts_at(parts: &[&Value]) -> String {
    let at = |e: &&Value| Some(format!("at {}{}", e.get_str("target")?, directory(e)));
    let at: Vec<String> = parts.iter().filter_map(at).collect();
    at.join(" and ")
}

/// A warning for each filesystem (of a btrfs, each subvolume) of dump V with
/// `only_parts` mounted.  (Most of them load refuses to make anew on their own
/// disk: load/unbacked.rs `partly_mounted`, `refusable`.)
pub(crate) fn part_warnings(v: &Value) -> Vec<String> {
    let entries = v.arr_at(&["storage", "mounts"]);
    let found = Hidden::of(v).found;
    let hidden = groups(entries, &found);
    let warning = |e: &Value| {
        let dev = e.get_str("device")?;
        let mut parts = only_parts(v, dev, &hidden);
        parts.retain(|p| identity(p) == identity(e));
        std::ptr::eq(*parts.first()?, e).then(|| format!(
            "{} mounted {}, and the files beside that nowhere: no backup of files has those, and a restore won't bring them back; if there are any, mount it whole, then dump and back up again, or back them up another way",
            subject(v, e),
            parts_at(&parts)
        ))
    };
    entries.iter().filter_map(warning).collect()
}

/// The subvolumes of dump V's btrfs on DEV that no mount shows: no backup of
/// files has what is in them, and load makes them empty.  Not one that the dump
/// knows to hold directories alone (`has_files`), nor, where it doesn't know,
/// one that holds a subvolume that is shown (openSUSE's @ has its mount points
/// alone); nor a snapshot (`is_snapshot`, nobara-updater's), nor what is said
/// already: what is in one that another mount hid (HIDDEN, `groups`') or that is
/// among `only_parts`; nor beside an own tree.
pub(crate) fn lost_subvolumes(
    v: &Value,
    dev: &str,
    hidden: &[Vec<(&Value, &Cover)>],
) -> Vec<String> {
    let Some(fs) = btrfs(v, &[dev]).filter(|_| tree_of(v).is_none()) else {
        return Vec::new();
    };
    let entries = fs.arr_at(&["subvolumes"]).iter();
    let subs = entries.filter_map(|x| Some((x, crate::load::space::sub_of(x)?)));
    let subs: Vec<(&Value, Sub)> = subs.collect();
    let all: Vec<Sub> = subs.iter().map(|(_, s)| s.clone()).collect();
    let on = fs.arr_at(&["devices"]);
    let on = |e: &Value| on.iter().any(|d| d.as_str() == e.get_str("device"));
    let mut said: Vec<String> = hidden
        .iter()
        .map(|g| g[0].0)
        .filter(|e| on(e))
        .filter_map(subvol)
        .collect();
    said.extend(only_parts(v, dev, hidden).into_iter().filter_map(subvol));
    // (Those that a backup mounts itself.)
    let itself =
        |b: &Value| b.get_str("from").is_none() && b.get("mount").is_some_and(|m| !m.is_null());
    let from = v.arr_at(&["storage", "backup_sources"]).iter();
    said.extend(
        from.filter(|b| on(b) && itself(b))
            .filter_map(|b| source_subvol(v, b)),
    );
    let within = |p: &str, dir: &str| dir.is_empty() || under_dir(p, dir);
    // (Null: no mount reaches it.)
    let shown = |x: &Value| x.get("properties").is_none_or(|p| !p.is_null());
    let is_spared = |x: &Value, s: &Sub| {
        let measured = x.at(&["space", "has_files"]).and_then(Value::as_bool);
        let holds_one = || {
            subs.iter()
                .any(|(y, o)| shown(y) && under_dir(&o.path, &s.path))
        };
        measured.map_or_else(holds_one, |files| !files)
    };
    let lost = subs.iter().filter(|(x, s)| {
        !shown(x)
            && !is_spared(x, s)
            && !said.iter().any(|dir| within(&s.path, dir))
            && !is_snapshot(s, &all)
            && nobara_job_path(&s.path).is_none()
    });
    lost.map(|(_, s)| s.path.clone()).collect()
}

/// SUBS, `lost_subvolumes`, each by its name within a sentence, and whether they
/// are several.
pub(crate) fn name_subvolumes(subs: &[String]) -> (String, bool) {
    let s = if subs.len() > 1 { "s" } else { "" };
    let names = format!("its subvolume{s} {}", subs.join(", "));
    (names, subs.len() > 1)
}

/// The same, short: the first five, and how many more.
pub(crate) fn first_subvolumes(subs: &[String]) -> String {
    let s = if subs.len() > 1 { "s" } else { "" };
    format!("its subvolume{s} {}", crate::report::btrfs::some_of(subs))
}

/// A warning for each btrfs of dump V with `lost_subvolumes`.
pub(crate) fn subvolume_warnings(v: &Value) -> Vec<String> {
    let found = Hidden::of(v).found;
    let hidden = groups(v.arr_at(&["storage", "mounts"]), &found);
    let warning = |fs: &Value| {
        let dev = fs.arr_at(&["devices"]).first()?.as_str()?;
        let subs = lost_subvolumes(v, dev, &hidden);
        subs.first()?;
        let names = first_subvolumes(&subs);
        let (was, it) = if subs.len() > 1 {
            ("were", "them")
        } else {
            ("was", "it")
        };
        let uuid = fs.get_str("uuid").unwrap_or_default();
        Some(format!(
            "btrfs {uuid}: {names} {was} mounted nowhere: no backup of files has what is in {it}, and a restore makes {it} empty; if there are files in {it}, mount {it}, then dump and back up again, or back {it} up another way"
        ))
    };
    let all = v.arr_at(&["storage", "btrfs"]).iter();
    all.filter_map(warning).collect()
}

/// Whether E, an entry of `storage.mounts`, shows what was mounted at its place
/// before it: a bindfs of that directory on itself, or a union (mergerfs) that
/// has it as a branch.
pub(crate) fn shows_its_place(e: &Value) -> bool {
    let of = |k: &str| e.get_str(k).unwrap_or_default();
    let dirs = mounts::source_dirs(of("fstype"), of("source"));
    dirs.iter().any(|d| trim(d) == trim(of("target")))
}

/// The places where a backup reads the partitions of a system whose backup is
/// its own tree, and what is mounted over them.  Another disk there would be
/// backed up as the system: its module asks `refusals`, or `refusal`, before
/// it reads anything there, and refuses the dump (the user, 2026-12-24).
pub struct OwnPlaces<'a> {
    sys: &'a Sys,
    /// All the system's mounts.
    mounts: &'a [Mount],
    /// The dump's device that a mount is of.
    device: &'a dyn Fn(&Mount) -> Option<String>,
    /// The label of one of the dump's devices.
    label: &'a dyn Fn(&str) -> Option<String>,
    /// Those asked for that are hidden.
    hidden: RefCell<Vec<OwnHidden>>,
}

/// A partition of an own tree that another mount hides at its place.
struct OwnHidden {
    dev: String,
    at: String,
    /// Where what hides it is mounted.
    by: String,
    /// It is another disk's.
    refused: bool,
}

impl<'a> OwnPlaces<'a> {
    pub(crate) fn new(
        sys: &'a Sys,
        mounts: &'a [Mount],
        device: &'a dyn Fn(&Mount) -> Option<String>,
        label: &'a dyn Fn(&str) -> Option<String>,
    ) -> Self {
        let hidden = RefCell::default();
        Self {
            sys,
            mounts,
            device,
            label,
            hidden,
        }
    }

    /// `refusal` of each of SOURCES, those of OS's own tree.
    pub(crate) fn refusals(&self, os: &str, sources: &[BackupSource]) -> Vec<String> {
        let mut out = Vec::new();
        for s in sources {
            if let (Some(dev), Some(at)) = (&s.device, &s.from) {
                out.extend(self.refusal(os, dev, at));
            }
        }
        out
    }

    /// Why the dump of OS is refused, whose backup reads its own partition DEV
    /// at AT: a filesystem of another disk is mounted over it there.  None
    /// where DEV is seen at AT, and where something else hides it (a memory
    /// filesystem, an overlay, a share, a ZFS dataset, a file, another
    /// partition of the same disk): `warn` says what is lost by that.
    pub(crate) fn refusal(&self, os: &str, dev: &str, at: &str) -> Option<String> {
        let mut hidden = None;
        for m in self.mounts.iter().filter(|m| m.target == at) {
            if (self.device)(m).as_deref() == Some(dev) {
                // (Mounted twice, it may be seen all the same.)
                hidden = Some((m, mounts::covered_by(self.mounts, m)?));
            }
        }
        let (m, c) = hidden?;
        // (All the disks: this dump may leave out the one that hides it.)
        let all = blockdev::scan(self.sys);
        let own = disks_of(&all, dev);
        let by = crate::report::devices_of(self.sys, &all, c);
        let mut by = by.iter().flat_map(|d| disks_of(&all, d));
        let another = by.any(|d| !own.contains(&d));
        self.hidden.borrow_mut().push(OwnHidden {
            dev: dev.to_string(),
            at: at.to_string(),
            by: c.target.clone(),
            refused: another,
        });
        // DECISION(disk-over-system-folder): the dump is refused while another disk is mounted over
        // a folder of the system's own partitions; for a tmpfs, an overlay or a share it only
        // warns. Alternative: always only warn. User, 2026-12-24.
        if !another {
            return None;
        }
        let label = |d: &str| {
            let label = (self.label)(d).filter(|l| !l.is_empty());
            label.map(|l| format!(" \"{l}\"")).unwrap_or_default()
        };
        let mapped = all.iter().find(|b| b.name == dev);
        let shown = match mapped.and_then(|b| b.dm_name.as_deref()) {
            Some(n) if n != dev => format!("{dev} ({n})"),
            _ => dev.to_string(),
        };
        let device = (self.device)(c);
        let cover = Cover::of(c, device.as_deref(), Seen::Nothing);
        Some(format!(
            "{os}: {shown} holds {}{} that is mounted at {at} but hidden there by {}, which is mounted over {}: a backup would have that disk's files as the system's own, and none of what is on {dev}; unmount {by} from {}, then dump and back up while it is unmounted (no backup of {os} has what is on {by}: back that up another way)",
            m.fstype,
            label(dev),
            cover.named(&device.map(|d| label(&d)).unwrap_or_default()),
            cover.over(at),
            c.target,
            by = c.source,
        ))
    }

    /// ESPS, the mounted ones and where each is, with the system's own first:
    /// on a disk of what is mounted at /, as gpt-auto has it, and of two there
    /// STARTED, the one that the boot loader says it was started from, else
    /// the one at gpt-auto's place.  Another's may be mounted anywhere, and
    /// before it.
    pub(crate) fn own_first(
        &self,
        mut esps: Vec<(String, String)>,
        started: Option<&str>,
    ) -> Vec<(String, String)> {
        if esps.len() < 2 {
            return esps;
        }
        let all = blockdev::scan(self.sys);
        let root = self.mounts.iter().rev().find(|m| m.target == "/");
        let root = root.and_then(|m| (self.device)(m));
        let own = root.map(|d| disks_of(&all, &d)).unwrap_or_default();
        esps.sort_by_key(|(dev, at)| {
            let beside = disks_of(&all, dev).iter().any(|d| own.contains(d));
            let place = ["/boot", "/efi"].contains(&at.as_str());
            (!beside, started != Some(dev.as_str()), !place)
        });
        esps
    }

    /// Whether one of the tree's partitions is hidden at AT, its own place:
    /// what is seen there is read by a backup, though it isn't of the tree.
    pub(crate) fn hides(&self, at: &str) -> bool {
        self.hidden
            .borrow()
            .iter()
            .any(|h| h.at == at && h.by == at)
    }

    /// Whether the dump is refused for E, an entry of `storage.mounts`.
    fn refuses(&self, e: &Value) -> bool {
        self.hidden.borrow().iter().any(|h| {
            h.refused && e.get_str("device") == Some(&h.dev) && e.get_str("target") == Some(&h.at)
        })
    }
}

/// The disks that the block device NAME, one of ALL, is on: none for a file, a
/// memory disk or a CD.
fn disks_of(all: &[BlockDev], name: &str) -> Vec<String> {
    let mut on = crate::load::release::bases(all, name);
    on.retain(|n| {
        let mut b = all.iter().filter(|b| b.name == *n);
        b.any(|b| matches!(b.kind, Kind::Disk | Kind::Nbd))
    });
    on
}

/// A warning for each filesystem of dump V that was mounted, but hidden, so
/// that files of it are in no backup (`find`), and `covered_by`, what hides
/// it, in the entries of its mounts, also where its files are read at another
/// place: load restores it from there.  Of two mounts at one place each entry
/// has it, null for one that is seen, so that load needn't guess which was on
/// top; and so has one that load would take for hidden without it.  `RECORDED` is
/// there in any case.  MOUNTS are those of `storage.mounts`, in its order, of
/// ALL the system's.  None for what the dump is refused for (OWN).
pub(crate) fn warn(
    sys: &Sys,
    all: &[Mount],
    mounts: &[&Mount],
    own: &OwnPlaces<'_>,
    v: &mut Value,
) {
    let found = find(v, all, mounts, |_| true);
    let entries = v.arr_at(&["storage", "mounts"]);
    for group in groups(entries, &found) {
        if !group.iter().any(|(e, _)| own.refuses(e)) {
            sys.warn(text(v, &group));
        }
    }
    let mut found: BTreeMap<usize, Cover> = found.into_iter().collect();
    let places = places(entries);
    let mut record = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let shared = e.get_str("target").is_some_and(|t| places[t] > 1);
        match found.remove(&i) {
            Some(c) if shared || c.seen != Seen::Moot => record.push((i, c.to_json())),
            None if shared => record.push((i, Value::Null)),
            _ => {}
        }
    }
    // (Without `RECORDED`, load goes by the order of the mounts, and by their
    // sizes.  The backup sources that it takes for hidden were seen: `mount
    // --move` brought one there, or only the rescue stick's /run hid it.)
    if record.is_empty() {
        let seen = crate::load::elsewhere::taken_for_hidden(v).into_iter();
        record.extend(seen.map(|i| (i, Value::Null)));
    }
    if let Some(Value::Arr(entries)) = v.at_mut(&["storage", "mounts"]) {
        for (i, by) in record {
            entries[i].put("covered_by", by);
        }
    }
    let is_twice = |m: &Mount| {
        let is_it = |x: &&Mount| x.devno == m.devno && x.root == m.root && x.fstype == m.fstype;
        mounts::is_layout_mount(m) && all.iter().filter(is_it).count() > 1
    };
    let is_any_twice = all.iter().any(is_twice);
    let (under, only) = mounted_over(sys, all, v, is_any_twice);
    for (at, ty, views) in under.iter().map(over) {
        sys.warn(format!(
            "{at}: {ty} is mounted over the disk's own files there: a backup of what is seen at {at} doesn't have them; if it has {}, they are in that, and `bko-holt load` may leave it to you to restore them from there by hand",
            views.join(" or ")
        ));
    }
    if let Some(storage) = v.at_mut(&["storage"]) {
        storage.put(RECORDED, true);
        if is_any_twice {
            storage.put(ONLY_SEEN_AT, only);
        }
        if !under.is_empty() {
            storage.put(MOUNTED_OVER, under);
        }
    }
}

/// In `storage`: `mounted_over`'s.
pub(crate) const MOUNTED_OVER: &str = "mounted_over";

/// In `storage`: where two mounts show the same directory, but one of them had
/// another there that `mounts` doesn't have, so that what is seen at `seen_at`
/// isn't seen at `target`, or may not be, and `MOUNTED_OVER` doesn't have it
/// (docs/design/holt-json.md says when).  With none in `seen_at`: the directory
/// under the mount at `target` is empty.  In every dump that has looked and has
/// one directory mounted at two places.
pub(crate) const ONLY_SEEN_AT: &str = "only_seen_at";

/// Where what is under a memory filesystem or an overlay is stale by nature, or
/// the kernel's and the boot's to make.
const STALE: [&str; 8] = [
    "/tmp",
    "/var/tmp",
    "/run",
    "/var/run",
    "/var/lock",
    "/dev",
    "/proc",
    "/sys",
];

/// Whether PATH is at or below one of those, as a directory of what is mounted at
/// ON.  (A disk's at /run/media/USB isn't.)
pub(crate) fn is_stale(path: &str, on: &str) -> bool {
    let is_in = |path: &str, dir: &str| path == dir || mounts::below(dir, path);
    STALE.iter().any(|d| is_in(path, d) && is_in(d, on))
}

/// Those that `storage.mounts` leaves out though they have files of their own.
const WITH_FILES: [&str; 4] = ["tmpfs", "ramfs", "overlay", "squashfs"];

/// `MOUNTED_OVER`: the mounts of ALL that are no disk's (a memory filesystem, an
/// overlay), over a directory with files of one that a backup of dump V reads:
/// with the places where other mounts show that directory, as the top level of a
/// btrfs does.  Without any the dump can't see it, and nothing is said.  Not an
/// overlay with layers in the directory: what is seen there may be its files.
/// And `ONLY_SEEN_AT`, for which it looks under the disks' mounts too if `is_twice`:
/// then it warns of files under a second place, as well.
fn mounted_over(sys: &Sys, all: &[Mount], v: &Value, is_twice: bool) -> (Vec<Value>, Vec<Value>) {
    let sources = v.arr_at(&["storage", "backup_sources"]).iter();
    let sources = sources.filter(|s| s.get_str("from") == s.get_str("path"));
    let sources: Vec<&str> = sources.filter_map(|s| s.get_str("from")).collect();
    let is_read = |m: &Mount| {
        mounts::is_layout_mount(m) && sources.contains(&&m.target[..]) && !mounts::hidden(all, m)
    };
    let on = |m: &Mount| all.iter().find(|p| p.id == m.parent && p.id != m.id);
    let lines = v.arr_at(&["storage", "fstab"]).iter();
    let lines: Vec<&str> = lines.filter_map(|l| l.get_str("file")).map(trim).collect();
    // Whether what M mounts is a btrfs's subvolume that another place has as well:
    // fstab's, or else the first by path.
    let is_line = |m: &Mount| lines.contains(&&m.target[..]);
    let rank = |m: &Mount| (!is_line(m), m.target.clone());
    let is_second = |m: &Mount| {
        let is_it = |x: &Mount| x.devno == m.devno && x.root == m.root && is_read(x);
        m.fstype == "btrfs" && is_read(m) && all.iter().any(|x| is_it(x) && rank(x) < rank(m))
    };
    // (A directory that was mounted by itself is no source.)
    let is_part = |m: &Mount| mounts::is_layout_mount(m) && !mounts::hidden(all, m);
    let found = |at: &str| sys.look_within(at, None, holds);
    let record = |at: &str, ty: &str, views: Vec<String>| {
        let one = Obj::new().set("target", at).set("fstype", ty);
        one.set("seen_at", views).build()
    };
    let may_have_files = |at: &str| {
        found(at) != Some(Holds::Nothing) && sys.look_within(at, None, Path::is_file) != Some(true)
    };
    let (mut out, mut only) = (Vec::new(), Vec::new());
    // For the looks under all second places together.
    let mut left = Duration::from_secs(5);
    for m in all {
        let is_listed = mounts::is_layout_mount(m);
        if is_listed && !is_twice || mounts::hidden(all, m) {
            continue;
        }
        // (Two may be stacked there.)
        let under: Vec<&Mount> = std::iter::successors(on(m), |b| on(b)).collect();
        let Some(i) = under.iter().position(|b| b.target != m.target) else {
            continue;
        };
        let below = under[i];
        if !(is_read(below) || is_twice && is_part(below)) {
            continue;
        }
        let is_a_disks = !is_listed && !under[..i].iter().any(|b| mounts::is_layout_mount(b));
        let is_stale = is_stale(&m.target, "/");
        let is_unsure = is_stale || m.fstype == "autofs" || m.views_in(&m.target);
        let rest = from(&m.target, &below.target).unwrap_or(&m.target);
        let dir = below.root.trim_end_matches('/').to_string() + rest;
        let may_have_own = WITH_FILES.contains(&&m.fstype[..]) && !is_stale && below.target != "/";
        let (mut views, mut unsure) = (Vec::new(), Vec::new());
        let (mut is_empty, mut has_any, mut is_back) = (false, false, false);
        for x in all.iter().filter(|x| x.id != below.id && is_part(x)) {
            if x.devno != below.devno || x.fstype != below.fstype {
                continue;
            }
            let Some(rest) = from(&dir, &x.root) else {
                // (It may show only a part of the directory.)
                let part = from(&x.root, &dir).filter(|_| is_a_disks);
                if let Some(rest) = part.filter(|_| found(&x.target) != Some(Holds::Nothing)) {
                    let at = m.target.clone() + rest;
                    only.push(record(&at, &m.fstype, vec![x.target.clone()]));
                }
                continue;
            };
            let at = format!("{}{rest}", x.target.trim_end_matches('/'));
            let mut on_it = all.iter().filter(|n| n.parent == x.id);
            let is_same = |n: &Mount| n.devno == m.devno && n.root == m.root;
            let is_there_too = mounts::seen_at(all, &at).is_some_and(is_same);
            if may_have_own && !is_there_too && may_have_files(&m.target) {
                only.push(record(&at, &m.fstype, vec![m.target.clone()]));
            }
            if !(is_a_disks || is_twice)
                || on_it.any(|n| n.target == at || mounts::below(&n.target, &at))
            {
                continue;
            }
            let is_sure = !is_unsure && is_read(below) && is_read(x);
            match found(&at) {
                // (One that isn't there tells nothing.)
                Some(Holds::Nothing) => {
                    is_empty |= sys.look_within(&at, None, Path::is_dir) == Some(true);
                }
                _ if !is_a_disks => {
                    has_any = true;
                    // (Load mounts both, and what X shows of it goes back there.)
                    is_back |= is_line(m) && is_line(x) && is_read(x);
                }
                Some(Holds::Files) if is_sure => views.push(at),
                _ => unsure.push(at),
            }
        }
        // (What lies on a second place itself, as in a chroot, hides what the first does.)
        let is_itself = below.devno == m.devno && dir == m.root;
        let is_second = is_second(m) && !is_second(below) && !is_itself;
        if is_second && is_read(below) && !is_stale && !is_back {
            // (The count stops in time for its answer.)
            let count = |left: Duration| {
                let end = Instant::now() + left * 9 / 10;
                sys.look_beneath(&m.target, left, move |dir| files(dir, end))
            };
            if let Some(files) = in_time(&mut left, count).flatten() {
                sys.warn(format!(
                    "{} has {files} hidden under a mount. Unmount it and back up again.",
                    m.target
                ));
            }
        }
        // (Another may have got files since that look.)
        is_empty &= !has_any && views.is_empty();
        if !views.is_empty() {
            out.push(record(&m.target, &m.fstype, views));
        }
        if !unsure.is_empty() || is_empty {
            only.push(record(&m.target, &m.fstype, unsure));
        }
    }
    (out, only)
}

/// LOOK's answer, given the time LEFT, less then by what it took; None once it is up.
fn in_time<T>(left: &mut Duration, look: impl FnOnce(Duration) -> Option<T>) -> Option<T> {
    let start = Instant::now();
    let found = (!left.is_zero()).then(|| look(*left)).flatten();
    *left = left.saturating_sub(start.elapsed());
    found
}

/// How many files DIR has, at any depth, if any (a directory is none): it stops at 1000,
/// or at END.
fn files(dir: &Path, end: Instant) -> Option<String> {
    let (mut n, mut dirs) = (0, vec![dir.to_path_buf()]);
    while let Some(d) = dirs.pop() {
        for e in d.read_dir().into_iter().flatten().flatten() {
            if n == 1000 || Instant::now() > end {
                return (n > 0).then(|| format!("{n} or more files"));
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => dirs.push(e.path()),
                Ok(_) => n += 1,
                Err(_) => {}
            }
        }
    }
    (n > 0).then(|| format!("{n} file{}", if n == 1 { "" } else { "s" }))
}

/// The path P from the directory DIR on, if it is there or below.
fn from<'a>(p: &'a str, dir: &str) -> Option<&'a str> {
    let rest = p.strip_prefix(dir.trim_end_matches('/'))?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// What a directory has in it, at any depth.
#[derive(PartialEq, Eq)]
enum Holds {
    Nothing,
    /// No more than directories, as far as they can be read.
    Dirs,
    Files,
}

fn holds(dir: &Path) -> Holds {
    if has_files(dir) {
        return Holds::Files;
    }
    match dir.read_dir().map(|mut all| all.next().is_none()) {
        Ok(true) => Holds::Nothing,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Holds::Nothing,
        _ => Holds::Dirs,
    }
}

/// Whether DIR has anything but directories in it, at any depth.
fn has_files(dir: &Path) -> bool {
    let all = dir.read_dir().into_iter().flatten().flatten();
    all.into_iter().any(|e| match e.file_type() {
        Ok(ty) if ty.is_dir() => has_files(&e.path()),
        ty => ty.is_ok(),
    })
}

/// Of M, one of those: the place, what was mounted there, and where else
/// its files were seen.
pub(crate) fn over(m: &Value) -> (&str, String, Vec<&str>) {
    let ty = m.get_str("fstype").unwrap_or_default();
    let a = if ty.starts_with(['a', 'e', 'i', 'o']) {
        "an"
    } else {
        "a"
    };
    let views = m.arr_at(&["seen_at"]).iter().filter_map(Value::as_str);
    (
        m.get_str("target").unwrap_or_default(),
        format!("{a} {ty}"),
        views.collect(),
    )
}

/// In `storage`, true: the dump has looked for hidden mounts (`warn`), so that
/// one without `covered_by` wasn't hidden, or nothing of it is lost.
pub(crate) const RECORDED: &str = "covered_by_recorded";

/// Whether V is a dump from before `covered_by` was recorded: it doesn't tell
/// whether any of its mounts was hidden.
pub(crate) fn is_older(v: &Value) -> bool {
    let mut entries = v.arr_at(&["storage", "mounts"]).iter();
    v.at(&["storage", RECORDED]).is_none() && entries.all(|e| e.get("covered_by").is_none())
}

/// How many of ENTRIES (`storage.mounts`) are mounted at each place.
fn places(entries: &[Value]) -> HashMap<&str, usize> {
    let mut out = HashMap::new();
    for at in entries.iter().filter_map(|e| e.get_str("target")) {
        *out.entry(at).or_default() += 1;
    }
    out
}

/// FOUND (`find`'s) by filesystem, less those that nothing is lost of: the
/// mounts of each among ENTRIES (`storage.mounts`), and what covers them.
pub(crate) fn groups<'a>(
    entries: &'a [Value],
    found: &'a [(usize, Cover)],
) -> Vec<Vec<(&'a Value, &'a Cover)>> {
    let mut out: Vec<Vec<(&Value, &Cover)>> = Vec::new();
    for (i, c) in found.iter().filter(|(_, c)| c.seen.lost()) {
        let e = &entries[*i];
        match out.iter_mut().find(|g| identity(g[0].0) == identity(e)) {
            Some(g) => g.push((e, c)),
            None => out.push(vec![(e, c)]),
        }
    }
    out
}

/// In a claim (`put_back`), what the dump itself has at that place: a source,
/// or null.
pub(crate) const INSTEAD: &str = "instead";

/// Puts the hidden mounts of dump V back among its `storage.backup_sources`,
/// in load's own copy of it.  A dump lists none of them (`is_source`), but
/// load mounts by that list what has no line in fstab, and did so when dumps
/// had each at its mount point: the last mounted, of two there.  Where a
/// hidden one's files are in the backup at another place, load/elsewhere.rs
/// takes the claim away again.
pub(crate) fn put_back(v: &mut Value) {
    let hidden = |e: &Value| e.get("covered_by").is_some_and(|c| !c.is_null());
    let entries = v.arr_at(&["storage", "mounts"]);
    if !entries.iter().any(hidden) || tree_of(v).is_some() {
        return;
    }
    let mut last = BTreeMap::new();
    for e in entries.iter().filter(|e| e.get("alias_of").is_none()) {
        last.insert(e.get_str("target").unwrap_or_default(), e);
    }
    let ostree = crate::load::ostree::of(v).is_some();
    let mut sources = v.arr_at(&["storage", "backup_sources"]).to_vec();
    for (at, e) in last.into_iter().filter(|(_, e)| hidden(e)) {
        let of = |k: &str| e.get_str(k).unwrap_or_default();
        let zfs = of("fstype") == "zfs";
        let is_it = |s: &Value| {
            s.get_str("device") == e.get_str("device") && s.get_str("source") == Some(of("source"))
        };
        // (One left out with its disk, a key store, or a dataset, of which a
        // dump has one place, never were there.)
        if e.get_str("device").is_none() && of("source").starts_with("/dev/")
            || is_keystore(v, at)
            || zfs && sources.iter().any(is_it)
        {
            continue;
        }
        let mut lines = v.arr_at(&["storage", "fstab"]).iter();
        let line = lines.find(|l| ostree && names(v, l, e));
        let path = trim(line.and_then(|l| l.get_str("file")).unwrap_or(at));
        let here = sources.iter().position(|s| s.get_str("path") == Some(path));
        let instead = here.map(|i| sources[i].clone());
        let its = |s: &Value| is_it(s) && source_subvol(v, s) == subvol(e);
        if instead.as_ref().is_some_and(|s| ostree || its(s)) {
            continue;
        }
        let claim = Obj::new()
            .set("path", path)
            .set("from", at)
            .set("device", e.get_str("device"))
            .set("fstype", of("fstype"))
            .set("source", of("source"))
            .set("subvol", subvol(e).map(|sv| as_kernel(&sv)))
            .set(INSTEAD, instead)
            .build();
        if let Some(i) = here {
            sources[i] = claim;
        } else {
            let i = sources.partition_point(|s| s.get_str("path") < Some(path));
            sources.insert(i, claim);
        }
    }
    if let Some(list) = v.at_mut(&["storage", "backup_sources"]) {
        *list = Value::Arr(sources);
    }
}

/// The hidden mounts of a Linux dump, as load has them.
#[derive(Debug, Default)]
pub(crate) struct Hidden {
    /// Their places in `storage.mounts`, and what covers each.  (One that
    /// nothing is lost of, `Seen::Moot`, only where another mount is at its
    /// place.)
    pub found: Vec<(usize, Cover)>,
    /// By mount point, the place there of the one that was seen at it; None
    /// where the dump can't tell which of two that is.
    seen: BTreeMap<String, Option<usize>>,
    /// The dump is an older one, which records none: they are told by the
    /// order of its mounts.
    pub guessed: bool,
}

impl Hidden {
    /// Those that dump V records.  One made before it recorded any has no
    /// mount IDs: there, of two mounts at one place the later is on top (as
    /// `backup_sources` has it), and a covered parent can't be told.
    pub(crate) fn of(v: &Value) -> Self {
        // (Another family's dump has no such order; one without
        // `backup_sources` can't tell what of it is read elsewhere.)
        if crate::other::Family::of_layout(v).is_some()
            || v.at(&["storage", "backup_sources"]).is_none()
        {
            return Self::default();
        }
        let entries = v.arr_at(&["storage", "mounts"]);
        let places = places(entries);
        let guessed = is_older(v) && places.values().any(|n| *n > 1);
        let found = if guessed {
            let all = by_order(entries);
            let mounts: Vec<&Mount> = all.iter().collect();
            let shared = |at: &str| places.get(at).is_some_and(|n| *n > 1);
            find(v, &all, &mounts, shared)
        } else {
            let by = |e: &Value| Cover::from_json(e.get("covered_by")?);
            let all = entries.iter().enumerate();
            all.filter_map(|(i, e)| Some((i, by(e)?))).collect()
        };
        let mut seen = BTreeMap::new();
        let mut hidden = found.iter().map(|(i, _)| *i).peekable();
        for (i, e) in entries.iter().enumerate() {
            if let (None, Some(at)) = (hidden.next_if_eq(&i), e.get_str("target")) {
                let one = seen.entry(at.to_string()).or_insert(Some(i));
                *one = one.filter(|x| *x == i);
            }
        }
        Self {
            found,
            seen,
            guessed,
        }
    }

    /// Records them in V, a copy of their dump, where that is an older one: so
    /// they stay known when it loses some of its mounts (`again`).
    pub(crate) fn record(&self, v: &mut Value) {
        if let (true, Some(Value::Arr(entries))) = (self.guessed, v.at_mut(&["storage", "mounts"]))
        {
            for (i, c) in &self.found {
                entries[*i].put("covered_by", c.to_json());
            }
        }
    }

    /// Those of V, such a copy.
    pub(crate) fn again(&self, v: &Value) -> Self {
        Self {
            guessed: self.guessed,
            ..Self::of(v)
        }
    }

    /// Whether a filesystem on DEVS was the one seen where dump V's backup
    /// reads one of its sources.
    pub(crate) fn has_read(&self, v: &Value, devs: &[String]) -> bool {
        let entries = v.arr_at(&["storage", "mounts"]);
        v.arr_at(&["storage", "backup_sources"])
            .iter()
            .filter_map(|b| self.seen_at(entries, b.get_str("from")?))
            .filter_map(|e| e.get_str("device"))
            .any(|d| devs.iter().any(|x| x == d))
    }

    /// Whether dump V's backup has files of a filesystem on DEVS: one of its
    /// sources was read from it, or is a part of it that the backup mounts
    /// itself.
    pub(crate) fn has_any(&self, v: &Value, devs: &[&str]) -> bool {
        let itself = |b: &Value| {
            b.get_str("from").is_none()
                && b.get("mount").is_some_and(|m| !m.is_null())
                && b.get_str("device").is_some_and(|d| devs.contains(&d))
        };
        let names: Vec<String> = devs.iter().map(ToString::to_string).collect();
        let sources = v.arr_at(&["storage", "backup_sources"]);
        self.has_read(v, &names) || sources.iter().any(itself)
    }

    /// The mount of ENTRIES (`storage.mounts`) that was seen at the mount
    /// point AT; None: none of them was (a memory filesystem, or what is
    /// mounted above AT), or the dump can't tell which.
    pub(crate) fn seen_at<'v>(&self, entries: &'v [Value], at: &str) -> Option<&'v Value> {
        entries.get((*self.seen.get(at)?)?)
    }
}

/// ENTRIES (`storage.mounts`) as a mount table with IDs, each mount on the
/// one before it at its place, else on the last at the nearest directory
/// above it.
fn by_order(entries: &[Value]) -> Vec<Mount> {
    let id = |i: usize| u32::try_from(i + 1).unwrap_or(0);
    let targets = entries
        .iter()
        .map(|e| e.get_str("target").unwrap_or_default());
    let last: HashMap<&str, usize> = targets.enumerate().map(|(i, at)| (at, i)).collect();
    let mut before: HashMap<&str, usize> = HashMap::new();
    entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let at = e.get_str("target").unwrap_or_default();
            let above = || {
                let mut dirs = Path::new(at).ancestors().skip(1);
                dirs.find_map(|d| last.get(d.to_str()?).copied())
            };
            let on = before.insert(at, i).or_else(above);
            let s = |k: &str| e.get_str(k).unwrap_or_default().to_string();
            Mount {
                id: id(i),
                parent: on.map_or(0, id),
                devno: filesystem(e).unwrap_or_default().to_string(),
                root: s("root"),
                target: at.to_string(),
                options: s("options"),
                fstype: s("fstype"),
                source: s("source"),
                super_options: s("super_options"),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{files, in_time};
    use std::time::{Duration, Instant};

    /// The looks under all mounts have one time together, and a count ends with it.
    #[test]
    fn all_looks_have_one_time() {
        let (whole, nap) = (Duration::from_secs(60), Duration::from_millis(20));
        let mut given = Vec::new();
        let mut look = |left: &mut Duration| {
            in_time(left, |left| {
                given.push(left);
                std::thread::sleep(nap);
                Some(())
            })
        };
        let mut left = whole;
        assert!(look(&mut left).is_some() && left <= whole - nap);
        let second = left;
        assert!(look(&mut left).is_some() && left <= second - nap);
        left = nap / 2;
        assert!(look(&mut left).is_some() && left.is_zero());
        assert!(look(&mut left).is_none());
        assert_eq!(given, [whole, second, nap / 2]);

        let t = crate::testutil::Tree::new("covered-files");
        t.file("/d/a/f", "");
        let now = Instant::now();
        assert_eq!(files(&t.p("/d"), now), None);
        let later = now + Duration::from_secs(600);
        assert_eq!(files(&t.p("/d"), later), Some("1 file".into()));
    }
}
