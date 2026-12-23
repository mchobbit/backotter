//! Filesystems another mount hid when the dump was made: something was
//! mounted on one at the same place, or over a directory above it.  The
//! mount table lists it, but whoever reads its mount point reads what covers
//! it, so no backup of files has what is on it.  `dump` says so (`warn`) and
//! records what covers it in the mount's entry of `storage.mounts`
//! (`covered_by`), from which load says what a restore makes of the two
//! (load/covered.rs).  `storage.backup_sources` goes by path, and doesn't
//! tell.
//!
//! Nothing is said, as nothing is lost, of
//!   - one that is seen all the same, at another place or in what covers it:
//!     a bind of the same tree, systemd-sysext's overlay on a /usr of its own
//!     (`mounts::shows`);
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

use crate::json::{Obj, Value};
use crate::load::layout::find_device;
use crate::mounts::{self, Mount};
use crate::sys::Sys;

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
}

impl Cover {
    fn of(c: &Mount, device: Option<&str>) -> Self {
        Self {
            target: c.target.clone(),
            source: c.source.clone(),
            fstype: c.fstype.clone(),
            device: device.map(str::to_string),
            root: c.root.clone(),
            subvol: (c.fstype == "btrfs").then(|| c.btrfs_subvol()).flatten(),
        }
    }

    fn to_json(&self) -> Value {
        Obj::new()
            .set("target", self.target.as_str())
            .set("source", self.source.as_str())
            .set("fstype", self.fstype.as_str())
            .set("device", self.device.clone())
            .set("root", self.root.as_str())
            .set_some("subvol", self.subvol.clone())
            .build()
    }

    fn from_json(v: &Value) -> Option<Self> {
        let s = |k: &str| v.get_str(k).map(str::to_string);
        Some(Self {
            target: s("target")?,
            source: s("source")?,
            fstype: s("fstype")?,
            device: s("device"),
            root: s("root").unwrap_or_else(|| "/".into()),
            subvol: s("subvol"),
        })
    }

    /// Its name in a message: the source, with its type, its label in dump
    /// V and, where it isn't a whole filesystem, what of it is mounted.
    pub(crate) fn name(&self, v: &Value) -> String {
        if self.source == self.fstype {
            let an = if self.fstype.starts_with(['a', 'e', 'i', 'o', 'u']) {
                "an"
            } else {
                "a"
            };
            return format!("{an} {}", self.fstype);
        }
        let dev = self.device.as_deref().and_then(|d| find_device(v, d));
        let label = dev.map(label).unwrap_or_default();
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

    /// Whether it shows a directory of the filesystem it hides, the mount E
    /// of `storage.mounts`, at that one's own place.
    pub(crate) fn part_of(&self, e: &Value) -> bool {
        self.device.is_some()
            && self.device.as_deref() == e.get_str("device")
            && self.subvol.as_deref() == subvol(e)
            && e.get_str("target") == Some(self.target.as_str())
    }
}

/// The label of device D, quoted, with a space before it.
fn label(d: &Value) -> String {
    d.str_at(&["content", "label"])
        .map(|l| format!(" \"{l}\""))
        .unwrap_or_default()
}

/// The subvolume of E, a btrfs's entry of `storage.mounts`.
pub(crate) fn subvol(e: &Value) -> Option<&str> {
    let o = e.get_str("super_options").unwrap_or_default();
    (e.get_str("fstype") == Some("btrfs"))
        .then(|| o.split(',').find_map(|x| x.strip_prefix("subvol=")))
        .flatten()
}

/// What of its filesystem a mount shows, where it isn't all of it: of a
/// btrfs, a subvolume; the directory ROOT.
fn part(fstype: &str, root: &str, subvol: Option<&str>) -> Option<String> {
    let bare = |p: &str| p.trim_matches('/').to_string();
    let sv = subvol.map(bare).unwrap_or_default();
    match (bare(root) == sv, sv.is_empty()) {
        (true, true) => None,
        (true, false) => Some(format!("subvolume {sv}")),
        // (An old kernel's btrfs mount doesn't say its subvolume.)
        (false, _) if fstype == "btrfs" && subvol.is_none() => {
            Some(format!("subvolume {}", bare(root)))
        }
        (false, _) => Some(format!("only its directory {root}")),
    }
}

/// The hidden mounts of dump V whose files no backup has: their places in
/// `storage.mounts`, and what covers each.  MOUNTS are its mounts, in its
/// order, of ALL the system's.
fn find(v: &Value, all: &[Mount], mounts: &[&Mount]) -> Vec<(usize, Cover)> {
    let entries = v.arr_at(&["storage", "mounts"]);
    let device = |c: &Mount| {
        let i = mounts.iter().position(|m| std::ptr::eq(*m, c))?;
        entries.get(i)?.get_str("device")
    };
    let mut out = Vec::new();
    for (i, (e, m)) in entries.iter().zip(mounts).enumerate() {
        let Some(c) = mounts::covered_by(all, m) else {
            continue;
        };
        if on_the_disks(v, e)
            && !is_for_the_dump(c)
            && !is_keystore(v, &m.target)
            && !is_read(v, all, e, m)
        {
            out.push((i, Cover::of(c, device(c))));
        }
    }
    out
}

/// Whether the filesystem of E, an entry of dump V's `storage.mounts`, is on
/// one of the dump's disks, and not in a file there (a loop mount).
fn on_the_disks(v: &Value, e: &Value) -> bool {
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

/// Whether a backup reads the files of M (E of dump V's `storage.mounts`),
/// hidden at its place, all the same: one of the filesystem's own sources
/// shows them, or the backup mounts it itself.  One that is no source (a
/// data disk of a system whose backup is its own tree, or the place's source
/// is what covers it) counts as read where any mount shows it: then the
/// hidden mount isn't what keeps it out of the backup.
fn is_read(v: &Value, all: &[Mount], e: &Value, m: &Mount) -> bool {
    let devs = devices(v, e);
    let sources = v.arr_at(&["storage", "backup_sources"]);
    let mut its = sources
        .iter()
        .filter(|s| match e.get_str("fstype") {
            Some("zfs") => {
                s.get_str("fstype") == Some("zfs") && s.get_str("source") == e.get_str("source")
            }
            _ => s.get_str("device").is_some_and(|d| devs.contains(&d)),
        })
        .peekable();
    if its.peek().is_none() {
        return all
            .iter()
            .any(|x| !mounts::hidden(all, x) && mounts::shows(all, x, m));
    }
    let sv = |s: Option<&str>| format!("/{}", s.unwrap_or_default().trim_matches('/'));
    its.any(|s| {
        if let Some(from) = s.get_str("from") {
            return mounts::seen_at(all, from).is_some_and(|x| mounts::shows(all, x, m));
        }
        let (of, its) = (sv(s.get_str("subvol")), sv(subvol(e)));
        s.get("mount").is_some_and(|h| !h.is_null()) && (of == its || mounts::below(&of, &its))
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
        for f in v.arr_at(&["storage", "btrfs"]) {
            let d: Vec<&str> = f
                .arr_at(&["devices"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if d.contains(&dev) {
                out.extend(d.into_iter().filter(|x| *x != dev));
            }
        }
    }
    out
}

/// Whether A and B, entries of `storage.mounts`, are mounts of one
/// filesystem (of a btrfs, one subvolume).
pub(crate) fn same(a: &Value, b: &Value) -> bool {
    let k = |x: &'_ Value, k: &str| x.get_str(k).map(str::to_string);
    k(a, "devno") == k(b, "devno") && k(a, "fstype") == k(b, "fstype") && subvol(a) == subvol(b)
}

/// On a system whose backup is its own tree: its name, what that tree is,
/// and whether the filesystem of E, an entry of dump V's `storage.mounts`,
/// is of it.
pub(crate) fn own_tree(v: &Value, e: &Value) -> Option<(&'static str, &'static str, bool)> {
    let (os, tree) = crate::load::unbacked::own_tree(v).or_else(|| {
        crate::load::steamos::of(v).map(|_| ("SteamOS", "the eight SteamOS partitions only"))
    })?;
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
    let shown = match d.and_then(|d| d.str_at(&["dm", "dm_name"])) {
        Some(m) if m != name => format!("{name} ({m})"),
        _ => name.to_string(),
    };
    let label = d.map(label).unwrap_or_default();
    match subvol(e).map(|s| s.trim_matches('/')) {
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
    let what = if at.iter().any(|(e, c)| c.part_of(e)) {
        "the rest of what is on it"
    } else {
        "what is on it"
    };
    let (none, ways) = match own_tree(v, e) {
        None => (
            "no backup of files has",
            "if it holds data, unmount what hides it or mount it elsewhere, then dump and back up again, or back it up another way".to_string(),
        ),
        Some((_, _, true)) => (
            "a backup of files reads that instead, and none has",
            "unmount what hides it, then dump and back up again".to_string(),
        ),
        Some((os, tree, false)) => (
            "no backup of files has",
            format!("if it holds data, back it up another way (the backup of {os} is its own tree, {tree})"),
        ),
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
    match part(e.get_str("fstype").unwrap_or_default(), root, subvol(e)) {
        Some(p) if p.starts_with("only") => format!(" ({p})"),
        _ => String::new(),
    }
}

/// A warning for each filesystem of dump V that was mounted, but hidden
/// (`find`), and `covered_by`, what hides it, in the entries of its mounts.
/// MOUNTS are those of `storage.mounts`, in its order, of ALL the system's.
pub(crate) fn warn(sys: &Sys, all: &[Mount], mounts: &[&Mount], v: &mut Value) {
    let found = find(v, all, mounts);
    let entries = v.arr_at(&["storage", "mounts"]);
    for group in groups(entries, &found) {
        sys.warn(text(v, &group));
    }
    if let Some(Value::Arr(entries)) = v.at_mut(&["storage", "mounts"]) {
        for (i, c) in found {
            entries[i].put("covered_by", c.to_json());
        }
    }
}

/// FOUND (`find`'s) by filesystem: the mounts of each among ENTRIES
/// (`storage.mounts`), and what covers them.
pub(crate) fn groups<'a>(
    entries: &'a [Value],
    found: &'a [(usize, Cover)],
) -> Vec<Vec<(&'a Value, &'a Cover)>> {
    let mut out: Vec<Vec<(&Value, &Cover)>> = Vec::new();
    for (i, c) in found {
        let e = &entries[*i];
        match out.iter_mut().find(|g| same(g[0].0, e)) {
            Some(g) => g.push((e, c)),
            None => out.push(vec![(e, c)]),
        }
    }
    out
}

/// The hidden mounts of the Linux dump V whose files no backup has, as
/// `find` gives them: those it records.  A dump made before it recorded any
/// has no mount IDs: there, of two mounts at one place the later is on top
/// (as `backup_sources` has it), and a covered parent can't be told.
pub(crate) fn of_dump(v: &Value) -> Vec<(usize, Cover)> {
    let entries = v.arr_at(&["storage", "mounts"]);
    let recorded: Vec<(usize, Cover)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| Some((i, Cover::from_json(e.get("covered_by")?)?)))
        .collect();
    let mut at: Vec<&str> = entries.iter().filter_map(|e| e.get_str("target")).collect();
    at.sort_unstable();
    if !recorded.is_empty() || !at.windows(2).any(|w| w[0] == w[1]) {
        return recorded;
    }
    let all = by_order(entries);
    let mounts: Vec<&Mount> = all.iter().collect();
    find(v, &all, &mounts)
}

/// ENTRIES (`storage.mounts`) as a mount table with IDs, each mount on the
/// one before it at its place, else on the last at the nearest directory
/// above it.
fn by_order(entries: &[Value]) -> Vec<Mount> {
    let target = |e: &Value| e.get_str("target").unwrap_or_default().to_string();
    let id = |i: usize| u32::try_from(i + 1).unwrap_or(0);
    entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let at = target(e);
            let on = entries[..i]
                .iter()
                .rposition(|x| target(x) == at)
                .or_else(|| {
                    (0..entries.len())
                        .filter(|j| mounts::below(&target(&entries[*j]), &at))
                        .max_by_key(|j| (target(&entries[*j]).len(), *j))
                });
            let s = |k: &str| e.get_str(k).unwrap_or_default().to_string();
            Mount {
                id: id(i),
                parent: on.map_or(0, id),
                devno: s("devno"),
                root: s("root"),
                target: at,
                options: s("options"),
                fstype: s("fstype"),
                source: s("source"),
                super_options: s("super_options"),
            }
        })
        .collect()
}
