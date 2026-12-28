//! Snapshots (docs/design/bko-backup.md, "Consistency model", Run steps 6
//! and 10; build step BB8): how each file system of the tree is read,
//! decided before anything is made, and the capture table it comes to.
//!
//! - `plan`: each tree entry is read from its kind's group (`snapshot`),
//!   `quiescent` (a hint's, a dataset nothing mounts, a file system whose
//!   superblock is read-only) or `live` (why, when it is of a kind that
//!   snapshots).  One read from the system's mount is listed before and
//!   after when it is a boot file system, which must not change, or under
//!   `SMALL_MAX`: read live, it is `live-unchanged` when its listing didn't
//!   change.
//! - Each kind is a `Group` with a planner (pure, from the dump and
//!   `Facts`) and a maker (Linux) giving back `View`s for `apply`: btrfs
//!   (btrfs.rs, made by `btrfs_live.rs`; BB8's first part), ZFS (zfs.rs,
//!   made by `zfs_live.rs`; its second) and LVM (lvm.rs, made and watched
//!   by `lvm_live.rs`; its third).
//! - `apply`: the tree's plan with each snapshotted entry bound from its
//!   view, and each nested subvolume's view bound at its path.
//! - `capture`: the capture table, as system.json says it (written before
//!   the backup: a boot file system listed is `live-unchanged`, since the
//!   run fails otherwise; any other listed one `live` until its second
//!   listing), and as the result says it once step 10 has compared.
//! - shape.rs: the layout comparisons; listing.rs: the listings and the
//!   package databases.

pub mod btrfs;
pub mod listing;
pub mod lvm;
pub mod shape;
pub mod zfs;

#[cfg(target_os = "linux")]
pub mod btrfs_live;
#[cfg(target_os = "linux")]
pub mod lvm_live;
#[cfg(target_os = "linux")]
pub mod zfs_live;

use crate::config::Room;
use crate::system::{Capture, How};
use crate::tree::{Entry, Origin, Plan, View};
use bko_holt::json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// A file system under this size read live is listed (`live-unchanged`).
pub const SMALL_MAX: u64 = 2 << 30;

/// The paths that are boot file systems whatever the dump's ESP list says.
pub const BOOT_PATHS: &[&str] = &["/boot", "/efi", "/boot/efi"];

/// The kinds of snapshot (Consistency model).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Btrfs,
    Zfs,
    Lvm,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Btrfs => "btrfs",
            Kind::Zfs => "ZFS",
            Kind::Lvm => "LVM",
        }
    }
}

/// How an entry is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// From its group's snapshot.
    Snapshot { group: usize },
    /// Nothing writes it during the run.
    Quiescent,
    /// Live; a kind that could have been snapshotted says why it wasn't.
    Live {
        kind: Option<Kind>,
        why: Option<String>,
    },
}

/// Whether an entry read from the system's mount is listed before and
/// after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listed {
    No,
    /// A boot file system: it must come out `live-unchanged`.
    Boot,
    /// Under `SMALL_MAX`: `live-unchanged` when it did.
    Small,
}

/// One tree entry's reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRead {
    pub path: String,
    pub fstype: String,
    /// Where the running system mounts it (a live entry's `from`).
    pub from: Option<String>,
    pub read: Read,
    pub listed: Listed,
    /// What the third dump compares for it when it is read live
    /// (`shape`'s scope: its btrfs, pool or volume group).
    pub scope: Option<String>,
}

/// A group of snapshots made together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Group {
    /// One btrfs's subvolumes, one after another.
    Btrfs(btrfs::FsPlan),
    /// One pool's datasets, in one `zfs snapshot`.
    Zfs(zfs::PoolPlan),
    /// One volume group's LVs, one `lvcreate` each.
    Lvm(lvm::VgPlan),
}

impl Group {
    pub fn kind(&self) -> Kind {
        match self {
            Group::Btrfs(_) => Kind::Btrfs,
            Group::Zfs(_) => Kind::Zfs,
            Group::Lvm(_) => Kind::Lvm,
        }
    }

    /// What is said when it is made.
    pub fn shown(&self) -> String {
        // autorewritten
        match self {
            Group::Btrfs(p) => format!(
                "btrfs {} ({}): {}",
                p.uuid,
                p.entries.join(", "),
                counted(p.snapshots.len(), "subvolume snapshot")
            ),
            Group::Zfs(p) => format!(
                "ZFS pool {} ({}): one snapshot of {}",
                p.pool,
                zfs::shown(&p.paths()),
                counted(p.names().len(), "dataset")
            ),
            Group::Lvm(p) => {
                let is_thin = |s: &&lvm::Snap| matches!(s.how, lvm::How::Thin { .. });
                let thin = p.snaps.iter().filter(is_thin).count();
                let classic = p.snaps.len() - thin;
                let made: Vec<String> = [(classic, "snapshot"), (thin, "thin snapshot")]
                    .into_iter()
                    .filter(|(n, _)| *n > 0)
                    .map(|(n, what)| counted(n, what))
                    .collect();
                format!(
                    "LVM volume group {} ({}): {}",
                    p.vg,
                    zfs::shown(&p.paths()),
                    made.join(" and ")
                )
            }
        }
    }
}

/// N of WHAT: `1 dataset`, `2 datasets`.
fn counted(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// The run's snapshots, listed before anything is made.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapPlan {
    /// The tree's entries, in its order.
    pub entries: Vec<EntryRead>,
    pub groups: Vec<Group>,
    /// Said in every result: what is read live and why.
    pub said: Vec<String>,
    /// The thin pools' ceiling the run's watch stops the backup at
    /// (`room.thin_stop_pct`).
    pub thin_stop_pct: u64,
}

/// What the machine tells that the plan needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// Each btrfs's, by UUID (lower case).
    pub btrfs: BTreeMap<String, btrfs::Facts>,
    /// The active swap files' paths (`/proc/swaps`).
    pub swap_files: Vec<String>,
    /// The pools' and datasets' room and keys.
    pub zfs: zfs::Facts,
    /// The volume groups' and LVs' room, and the LVs held live (state's
    /// `lvm-live`, put in by the run).
    pub lvm: lvm::Facts,
}

/// What the snapshots made gave the tree: each snapshotted entry's view,
/// and each nested subvolume's, by its path in the tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    pub entries: BTreeMap<String, View>,
    pub nested: Vec<(String, View)>,
}

/// The layout's mount at TARGET (the last, the one on top).
fn mount_at<'a>(layout: &'a Value, target: &str) -> Option<&'a Value> {
    layout
        .arr_at(&["storage", "mounts"])
        .iter()
        .rev()
        .find(|m| m.get_str("target") == Some(target))
}

/// Whether the entry at PATH is a boot file system: `/boot`, `/efi`,
/// `/boot/efi`, or an ESP the dump found mounted there (its `mounted_at`
/// is one path or a list).
pub fn is_boot(layout: &Value, path: &str) -> bool {
    let is_path = |v: &Value| v.as_str() == Some(path);
    BOOT_PATHS.contains(&path)
        || layout.arr_at(&["boot", "esps"]).iter().any(|esp| {
            esp.get("mounted_at").is_some_and(is_path)
                || esp.arr_at(&["mounted_at"]).iter().any(is_path)
        })
}

/// Whether the system's mount at FROM has its superblock read-only.
fn ro_super(layout: &Value, from: &str) -> bool {
    mount_at(layout, from)
        .and_then(|m| m.get_str("super_options"))
        .is_some_and(|o| o.split(',').next() == Some("ro"))
}

/// The entry's device, when it is a device-mapper one.
fn dm_device<'a>(layout: &'a Value, e: &Entry) -> Option<&'a Value> {
    let name = e.device.as_deref()?;
    layout
        .arr_at(&["storage", "dm_devices"])
        .iter()
        .find(|d| d.get_str("name") == Some(name))
}

/// The LVM volume group and LV of the entry's device, when it is an LV.
fn lv_of(layout: &Value, e: &Entry) -> Option<(String, String)> {
    let d = dm_device(layout, e)?;
    Some((
        d.str_at(&["dm", "vg"])?.to_string(),
        d.str_at(&["dm", "lv"])?.to_string(),
    ))
}

/// The options of the system's mount at FROM, then its superblock's.
fn mount_opts<'a>(layout: &'a Value, from: &str) -> impl Iterator<Item = &'a str> {
    let mount = mount_at(layout, from);
    ["options", "super_options"]
        .into_iter()
        .filter_map(move |k| mount?.get_str(k))
        .flat_map(|o| o.split(','))
}

const IDMAPPED: &str =
    "its mount is idmapped (owners read through a mapping a snapshot's mount wouldn't have)";

/// Why the system's mount of ZFS entry E at FROM reads differently from
/// its snapshot's, or None: a legacy dataset's mount options (fstab's,
/// which the snapshot's mount doesn't get; its properties it does), an
/// idmapped mount.
fn zfs_differs(layout: &Value, e: &Entry, from: &str) -> Option<String> {
    if zfs_legacy(layout, &e.source) {
        return view_differs(layout, e, from, false);
    }
    mount_opts(layout, from)
        .any(|o| o == "idmapped")
        .then(|| IDMAPPED.into())
}

/// Whether dataset DS is `mountpoint=legacy` in the dump.
fn zfs_legacy(layout: &Value, ds: &str) -> bool {
    layout
        .arr_at(&["storage", "zfs", "tools", "datasets"])
        .iter()
        .any(|d| d.get_str("name") == Some(ds) && d.get_str("mountpoint") == Some("legacy"))
}

/// Why a snapshot's own mount (a new superblock, mounted with the run's
/// options) would read the entry differently from the system's mount at
/// FROM, or None:
///
/// - an `SELinux` context option (`context=`, `fscontext=`, `defcontext=`,
///   `rootcontext=`): the labels read are the mount's;
/// - an idmapped mount: owners are read through its mapping;
/// - with ALL, `noacl` or `nouser_xattr`: ACLs or xattrs are hidden live;
/// - with ALL, ext4's fscrypt (`encrypt`): the keys are the live
///   superblock's.
///
/// ALL is false for ZFS: the rest are its dataset's properties, which a
/// snapshot's mount takes too.
pub fn view_differs(layout: &Value, e: &Entry, from: &str, all: bool) -> Option<String> {
    // autorewritten
    for o in mount_opts(layout, from) {
        let name = o.split_once('=').map_or(o, |(name, _)| name);
        if matches!(name, "context" | "fscontext" | "defcontext" | "rootcontext") {
            return Some(format!(
                "its mount has the SELinux option {o}, which a snapshot's mount wouldn't carry (its labels would read differently)"
            ));
        }
        if o == "idmapped" {
            return Some(IDMAPPED.into());
        }
        if all && matches!(o, "noacl" | "nouser_xattr") {
            return Some(format!(
                "its mount has {o}, which a snapshot's mount wouldn't carry (it would show what the live mount hides)"
            ));
        }
    }
    let encrypted = |d: &Value| {
        d.arr_at(&["content", "features"])
            .iter()
            .any(|f| f.as_str() == Some("encrypt"))
    };
    (all && e.fstype == "ext4" && dm_device(layout, e).is_some_and(encrypted)).then(|| {
        "its ext4 has fscrypt encryption (`encrypt`): the keys are its live mount's, so a snapshot's mount would show encrypted names"
            .into()
    })
}

/// The tree's entries an LVM snapshot could be made of: on an LV
/// directly, not btrfs, mounted whole and read-write by the system; each with why it
/// is read live all the same, when its mount reads differently from a
/// snapshot's (`view_differs`).
fn lvm_candidates<'a>(layout: &Value, entries: &'a [Entry]) -> Vec<lvm::Candidate<'a>> {
    // autoreviewed: original kept
    entries
        .iter()
        .filter(|e| e.fstype != "btrfs" && e.fstype != "zfs")
        .filter_map(|e| {
            let Origin::Live { from } = &e.origin else {
                return None;
            };
            // (A bind of a directory: the snapshot would show all of it there.
            // The tree refuses it, `tree_partial`.)
            let dir = mount_at(layout, from).and_then(|m| m.get_str("root"));
            if ro_super(layout, from) || dir.is_some_and(|r| r != "/") {
                return None;
            }
            let (vg, lv) = lv_of(layout, e)?;
            Some(lvm::Candidate {
                entry: e,
                vg,
                lv,
                live: view_differs(layout, e, from, true),
            })
        })
        .collect()
}

/// The volume groups whose facts a plan of the tree's ENTRIES needs.
pub fn lvm_vgs(layout: &Value, entries: &[Entry]) -> Vec<String> {
    let mut out: Vec<String> = lvm_candidates(layout, entries)
        .into_iter()
        .map(|c| c.vg)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The run's snapshots for the tree's PLAN: each entry's reading, each
/// group to make, what is said.  Pure: FACTS are the machine's.
#[allow(
    clippy::too_many_lines,
    reason = "each kind's decision, then each entry's reading"
)]
pub fn plan(layout: &Value, tree: &Plan, facts: &Facts, room: &Room) -> SnapPlan {
    // autoreviewed: original kept
    let mut sp = SnapPlan::default();
    let decisions = btrfs::plan(
        layout,
        &tree.entries,
        &facts.btrfs,
        &facts.swap_files,
        room.btrfs_free_pct,
    );
    let mut btrfs_read: BTreeMap<String, Read> = BTreeMap::new();
    let mut btrfs_scope: BTreeMap<String, String> = BTreeMap::new();
    for d in decisions {
        match d {
            btrfs::Decision::Snapshot(p) => {
                let g = sp.groups.len();
                for path in &p.entries {
                    btrfs_scope.insert(path.clone(), shape::btrfs_scope(&p.uuid));
                    let read = if p.snapshots_entry(path) {
                        Read::Snapshot { group: g }
                    } else {
                        Read::Live {
                            kind: Some(Kind::Btrfs),
                            why: Some("it holds an active swap file".into()),
                        }
                    };
                    btrfs_read.insert(path.clone(), read);
                }
                sp.said.extend(p.said.iter().cloned());
                sp.groups.push(Group::Btrfs(p));
            }
            btrfs::Decision::Live { uuid, entries, why } => {
                sp.said.push(format!(
                    "btrfs{} ({}): read live: {why}",
                    uuid.as_ref().map_or_else(String::new, |u| format!(" {u}")),
                    entries.join(", ")
                ));
                for path in entries {
                    if let Some(u) = &uuid {
                        btrfs_scope.insert(path.clone(), shape::btrfs_scope(u));
                    }
                    btrfs_read.insert(
                        path,
                        Read::Live {
                            kind: Some(Kind::Btrfs),
                            why: Some(why.clone()),
                        },
                    );
                }
            }
        }
    }
    // ZFS: the system's read-write mounts and the datasets nothing mounts;
    // a mount a snapshot's wouldn't read the same read live, said.
    let mut zfs_held: BTreeMap<String, String> = BTreeMap::new();
    let zfs_entries: Vec<&Entry> = tree
        .entries
        .iter()
        .filter(|e| {
            e.fstype == "zfs"
                && match &e.origin {
                    Origin::Unmounted(_) => true,
                    Origin::Live { from } if !ro_super(layout, from) => {
                        match zfs_differs(layout, e, from) {
                            Some(why) => {
                                sp.said.push(format!(
                                    "ZFS dataset {} ({}): read live: {why}",
                                    e.source, e.path
                                ));
                                zfs_held.insert(e.path.clone(), why);
                                false
                            }
                            None => true,
                        }
                    }
                    _ => false,
                }
        })
        .collect();
    let zp = zfs::plan(
        &zfs_entries,
        &facts.zfs,
        room.zfs_free_pct,
        room.quota_left_pct,
    );
    let zfs_base = sp.groups.len();
    sp.said.extend(zp.said.iter().cloned());
    sp.groups.extend(zp.groups.iter().cloned().map(Group::Zfs));
    let zfs_read = |e: &Entry| -> Option<Read> {
        if let Some(why) = zfs_held.get(&e.path) {
            return Some(Read::Live {
                kind: Some(Kind::Zfs),
                why: Some(why.clone()),
            });
        }
        Some(match zp.reads.get(&e.path)? {
            zfs::Decision::Snapshot(k) => Read::Snapshot {
                group: zfs_base + k,
            },
            // BB5's read-only mount of it: nothing writes it meanwhile.
            zfs::Decision::Live(_) if matches!(e.origin, Origin::Unmounted(_)) => Read::Quiescent,
            zfs::Decision::Live(why) => Read::Live {
                kind: Some(Kind::Zfs),
                why: Some(why.clone()),
            },
        })
    };
    // LVM: the LVs holding a file system directly.
    let cands = lvm_candidates(layout, &tree.entries);
    let lp = lvm::plan(&cands, &facts.lvm, room.thin_start_pct);
    let lvm_base = sp.groups.len();
    sp.said.extend(lp.said.iter().cloned());
    sp.groups.extend(lp.groups.iter().cloned().map(Group::Lvm));
    sp.thin_stop_pct = room.thin_stop_pct;
    let lvm_vg: BTreeMap<&str, &str> = cands
        .iter()
        .map(|c| (c.entry.path.as_str(), c.vg.as_str()))
        .collect();
    for e in &tree.entries {
        let from = match &e.origin {
            Origin::Live { from } => Some(from.clone()),
            _ => None,
        };
        let mut scope = None;
        if e.fstype == "zfs" {
            scope = Some(shape::zfs_scope(crate::tree::sources::pool_of(&e.source)));
        }
        let read = match &e.origin {
            Origin::Unmounted(_) => zfs_read(e).unwrap_or(Read::Quiescent),
            Origin::Hint(_) => Read::Quiescent,
            Origin::View(_) | Origin::Nested(_) => Read::Live {
                kind: None,
                why: None,
            },
            Origin::Live { from } => {
                if let Some(r) = btrfs_read.get(&e.path) {
                    scope = btrfs_scope.get(&e.path).cloned();
                    r.clone()
                } else if ro_super(layout, from) {
                    Read::Quiescent
                } else if let Some(r) = zfs_read(e) {
                    r
                } else if let Some(d) = lp.reads.get(&e.path) {
                    if let Some(vg) = lvm_vg.get(e.path.as_str()) {
                        scope = Some(shape::vg_scope(vg));
                    }
                    match d {
                        lvm::Decision::Snapshot(k) => Read::Snapshot {
                            group: lvm_base + k,
                        },
                        lvm::Decision::Live(why) => Read::Live {
                            kind: Some(Kind::Lvm),
                            why: Some(why.clone()),
                        },
                    }
                } else {
                    Read::Live {
                        kind: None,
                        why: None,
                    }
                }
            }
        };
        // A system's read-only mount is listed as a live read is: nothing
        // stops it being remounted read-write during the run (a boot file
        // system mounted `ro` that a kernel install remounts).
        let listed = match (&read, &from) {
            (Read::Live { .. } | Read::Quiescent, Some(f)) => {
                if is_boot(layout, &e.path) {
                    Listed::Boot
                } else if mount_at(layout, f)
                    .and_then(|m| m.get_u64("size_bytes"))
                    .is_some_and(|s| s < SMALL_MAX)
                {
                    Listed::Small
                } else {
                    Listed::No
                }
            }
            _ => Listed::No,
        };
        sp.entries.push(EntryRead {
            path: e.path.clone(),
            fstype: e.fstype.clone(),
            from,
            read,
            listed,
            scope,
        });
    }
    sp
}

impl SnapPlan {
    /// The entries listed before the snapshots and after the backup.
    pub fn listed(&self) -> impl Iterator<Item = &EntryRead> {
        self.entries.iter().filter(|e| e.listed != Listed::No)
    }

    /// The btrfs file systems snapshotted.
    fn btrfs_groups(&self) -> impl Iterator<Item = &btrfs::FsPlan> {
        self.groups.iter().filter_map(|g| match g {
            Group::Btrfs(p) => Some(p),
            Group::Zfs(_) | Group::Lvm(_) => None,
        })
    }

    /// The tree's paths that are a btrfs's top level, snapshotted: its
    /// snapshot holds the run's `.bko-backup-snap` folder (excluded).
    pub fn top_level_paths(&self) -> Vec<String> {
        self.btrfs_groups()
            .flat_map(|p| p.top_sources.iter().cloned())
            .collect()
    }

    /// The third dump's scopes: the btrfs, pools and volume groups of a
    /// kind that snapshots, read live, and each btrfs with a nested
    /// subvolume read live (a swap file).  Empty: no third dump.
    pub fn live_scopes(&self) -> BTreeSet<String> {
        // autorewritten
        let of_entries = self
            .entries
            .iter()
            .filter(|e| matches!(e.read, Read::Live { kind: Some(_), .. }))
            .filter_map(|e| e.scope.clone());
        let of_nested = self
            .btrfs_groups()
            .filter(|p| !p.live().is_empty())
            .map(|p| shape::btrfs_scope(&p.uuid));
        of_entries.chain(of_nested).collect()
    }

    /// Whether an entry is read from the system's own mount (live, or a
    /// read-only mount of the system's: `quiescent` only while it stays
    /// so).
    fn read_from_system(e: &EntryRead) -> bool {
        match e.read {
            Read::Live { .. } => true,
            Read::Quiescent => e.from.is_some(),
            Read::Snapshot { .. } => false,
        }
    }

    /// The package databases (`listing::PACKAGE_DBS`) read from the
    /// system's mount: the deepest place each is under, an entry or a
    /// nested subvolume's view, is read live (or from a read-only mount of
    /// the system's).
    pub fn package_paths(&self) -> Vec<String> {
        // autorewritten
        let entries = self
            .entries
            .iter()
            .map(|e| (e.path.as_str(), Self::read_from_system(e)));
        let nested = self
            .btrfs_groups()
            .flat_map(|p| &p.binds)
            .filter(|b| !b.entry)
            .map(|b| (b.path.as_str(), !b.snapshot));
        let places: Vec<(&str, bool)> = entries.chain(nested).collect();
        let from_system = |db: &str| {
            places
                .iter()
                .filter(|(at, _)| btrfs::under(db, at))
                .max_by_key(|(at, _)| crate::tree::components(at).len())
                .is_some_and(|(_, from_system)| *from_system)
        };
        listing::PACKAGE_DBS
            .iter()
            .filter(|db| from_system(db))
            .map(|db| (*db).to_string())
            .collect()
    }

    /// The entries read from a read-only mount of the system's
    /// (`quiescent` while it stays read-only: steps 6 and 10 check it).
    pub fn system_ro(&self) -> impl Iterator<Item = &EntryRead> {
        self.entries
            .iter()
            .filter(|e| e.read == Read::Quiescent && e.from.is_some())
    }
}

/// The tree's PLAN with what TAKEN gave: each snapshotted entry bound from
/// its view (a dataset nothing mounts too, in place of its read-only
/// mount), each nested subvolume's view an entry of its own (not a file
/// system of the capture table), parents first.
pub fn apply(plan: &Plan, taken: &Taken) -> Plan {
    // autorewritten
    let mut entries = plan.entries.clone();
    for e in &mut entries {
        if let (Origin::Live { .. } | Origin::Unmounted(_), Some(view)) =
            (&e.origin, taken.entries.get(&e.path))
        {
            e.origin = Origin::View(view.clone());
        }
    }
    entries.extend(taken.nested.iter().map(|(path, view)| {
        let parent = plan
            .entries
            .iter()
            .filter(|e| btrfs::under(path, &e.path))
            .max_by_key(|e| crate::tree::components(&e.path).len());
        Entry {
            path: path.clone(),
            fstype: "btrfs".into(),
            source: parent.map_or_else(String::new, |p| p.source.clone()),
            device: parent.and_then(|p| p.device.clone()),
            subvol: None,
            origin: Origin::Nested(view.clone()),
        }
    }));
    crate::tree::sources::sort_parents_first(&mut entries);
    Plan {
        entries,
        said: plan.said.clone(),
    }
}

/// The capture table: each entry's row, then a row for each nested
/// subvolume read live.  UNCHANGED: the entries whose listings matched
/// (None: system.json's table, written before the second listing);
/// REMOUNTED: the system's read-only mounts found read-write at step 6 or
/// 10 (read live: `live`, or `live-unchanged` when listed and unchanged).
pub fn capture(
    sp: &SnapPlan,
    unchanged: Option<&BTreeSet<String>>,
    remounted: &BTreeSet<String>,
) -> Vec<Capture> {
    // autorewritten
    let entry_row = |e: &EntryRead| Capture {
        path: e.path.clone(),
        fstype: e.fstype.clone(),
        how: how(e, unchanged, remounted),
    };
    let nested_row = |b: &btrfs::Bind| Capture {
        path: b.path.clone(),
        fstype: "btrfs".into(),
        how: How::Live,
    };
    let mut rows: Vec<Capture> = sp.entries.iter().map(entry_row).collect();
    for g in &sp.groups {
        if let Group::Btrfs(p) = g {
            rows.extend(p.live().into_iter().map(nested_row));
        }
    }
    rows
}

/// How E was captured (`capture`'s UNCHANGED and REMOUNTED, which say
/// nothing of a snapshot; UNCHANGED nothing of an entry that isn't listed).
fn how(e: &EntryRead, unchanged: Option<&BTreeSet<String>>, remounted: &BTreeSet<String>) -> How {
    // autorewritten
    let listed = e.listed != Listed::No;
    match (&e.read, unchanged) {
        (Read::Snapshot { .. }, _) => How::Snapshot,
        (Read::Quiescent, None) => How::Quiescent,
        // The run fails if a boot file system changes.
        (Read::Live { .. }, None) if e.listed == Listed::Boot => How::LiveUnchanged,
        // Something wrote it, whatever its mount is by the end.
        (_, Some(same)) if listed && !same.contains(&e.path) => How::Live,
        (Read::Quiescent, Some(_)) if !remounted.contains(&e.path) => How::Quiescent,
        (_, Some(_)) if listed => How::LiveUnchanged,
        (Read::Quiescent | Read::Live { .. }, _) => How::Live,
    }
}

#[cfg(test)]
#[allow(clippy::many_single_char_names, reason = "short-lived test values")]
mod tests {
    use super::*;
    use crate::tree::Hint;
    use bko_holt::json::parse as json;

    fn corpus(name: &str) -> Value {
        let p = format!(
            "{}/../holt/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        json(&std::fs::read_to_string(&p).unwrap()).unwrap()
    }

    /// The layout in TEXT (compact JSON) with its first FROM made TO.
    fn edited(text: &str, from: &str, to: &str) -> Value {
        assert!(text.contains(from), "no {from}");
        json(&text.replacen(from, to, 1)).unwrap()
    }

    fn tree(l: &Value) -> Plan {
        let setup = crate::tree::Setup {
            left_out: &[],
            target_uuid: None,
        };
        crate::tree::plan(l, &setup).unwrap()
    }

    /// The plan of L's own tree, with the default margins.
    fn planned(l: &Value, f: &Facts) -> SnapPlan {
        plan(l, &tree(l), f, &Room::default())
    }

    /// A btrfs with UNALLOCATED of 100 bytes, no copy of it anywhere.
    fn btrfs_facts(unallocated: u64) -> btrfs::Facts {
        // autorewritten
        btrfs::Facts {
            usage: Some(btrfs::Usage {
                size: 100,
                unallocated,
                data_free: 0,
            }),
            carriers: Some(Vec::new()),
            held: None,
        }
    }

    /// Every dataset of TREE's (and above) unencrypted and under no quota
    /// (QUOTA 0) or 95 used of QUOTA; its pools FREE of 100.
    fn zfs_facts(tree: &Plan, free: u64, quota: u64) -> zfs::Facts {
        // autorewritten
        let datasets = zfs::wanted(&tree.entries);
        let room = zfs::PoolRoom { size: 100, free };
        let ds = zfs::DsFacts {
            used: 95,
            quota,
            key_loaded: true,
            refreservation: 0,
            referenced: 0,
        };
        zfs::Facts {
            pools: zfs::pools(&datasets)
                .into_iter()
                .map(|p| (p, room))
                .collect(),
            datasets: datasets.into_iter().map(|d| (d, ds)).collect(),
            held: BTreeMap::new(),
        }
    }

    /// Room for every btrfs and ZFS snapshot; nothing known of LVM.
    fn facts(l: &Value) -> Facts {
        Facts {
            btrfs: btrfs::filesystems(l)
                .into_iter()
                .map(|f| (f.uuid, btrfs_facts(90)))
                .collect(),
            zfs: zfs_facts(&tree(l), 50, 0),
            ..Facts::default()
        }
    }

    /// `lvs`' lines OUT as the facts.
    fn lvm_facts(out: &str) -> Facts {
        // autorewritten
        let (vgs, lvs) = lvm::parse_lvs(out);
        Facts {
            lvm: lvm::Facts {
                vgs,
                lvs,
                ..lvm::Facts::default()
            },
            ..Facts::default()
        }
    }

    /// Gentoo's two LVs, their volume group with FREE extents.
    fn gentoo_facts(free: u64) -> Facts {
        lvm_facts(&format!(
            "  vg0|root|10737418240|linear||-wi-ao----|||4194304|{free}\n\
             \x20 vg0|home|3221225472|linear||-wi-ao----|||4194304|{free}\n"
        ))
    }

    fn entry(path: &str, fstype: &str, source: &str, origin: Origin) -> Entry {
        Entry {
            path: path.into(),
            fstype: fstype.into(),
            source: source.into(),
            device: None,
            subvol: None,
            origin,
        }
    }

    /// An entry the system mounts at its own path, on DEVICE.
    fn mounted(path: &str, fstype: &str, device: &str) -> Entry {
        let origin = Origin::Live { from: path.into() };
        Entry {
            device: Some(device.into()),
            ..entry(path, fstype, &format!("/dev/{device}"), origin)
        }
    }

    /// A dataset the system mounts at its own path.
    fn dataset(path: &str, ds: &str) -> Entry {
        entry(path, "zfs", ds, Origin::Live { from: path.into() })
    }

    fn hint(ds: &str) -> Hint {
        Hint {
            device: ds.into(),
            fstype: "zfs".into(),
            options: "ro".into(),
            command: None,
        }
    }

    fn view(at: &str) -> View {
        View {
            at: at.into(),
            root: "/".into(),
            snapshot: true,
            unmounted: false,
        }
    }

    fn plan_of(entries: Vec<Entry>) -> Plan {
        Plan {
            entries,
            said: vec!["said by the tree".into()],
        }
    }

    fn set(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|p| (*p).to_string()).collect()
    }

    fn table(rows: &[Capture]) -> Vec<String> {
        rows.iter()
            .map(|c| format!("{} {} {}", c.path, c.fstype, c.how.as_str()))
            .collect()
    }

    /// system.json's table.
    fn before(sp: &SnapPlan) -> Vec<String> {
        table(&capture(sp, None, &BTreeSet::new()))
    }

    /// The result's table.
    fn after(sp: &SnapPlan, unchanged: &[&str], remounted: &[&str]) -> Vec<String> {
        table(&capture(sp, Some(&set(unchanged)), &set(remounted)))
    }

    fn paths<'a>(entries: impl Iterator<Item = &'a EntryRead>) -> Vec<&'a str> {
        entries.map(|e| e.path.as_str()).collect()
    }

    fn live(kind: Kind, why: &str) -> Read {
        Read::Live {
            kind: Some(kind),
            why: Some(why.into()),
        }
    }

    const NO_KIND: Read = Read::Live {
        kind: None,
        why: None,
    };

    /// An entry's reading, given to the queries and `capture` directly.
    fn reading(path: &str, read: Read, listed: Listed) -> EntryRead {
        EntryRead {
            path: path.into(),
            fstype: "ext4".into(),
            from: Some(path.into()),
            read,
            listed,
            scope: None,
        }
    }

    const UUID: &str = "ab000000-0000-4000-8000-000000000003";

    /// A btrfs with / (`@`, `@/var` nested in it) and /home (`@home`).
    fn btrfs_layout() -> Value {
        // autorewritten
        json(
            r#"{"storage": {
                "disks": [{"name": "vda", "partitions": [{"name": "vda2", "path": "/dev/vda2", "content": {"type": "btrfs", "uuid": "ab000000-0000-4000-8000-000000000003", "usage": "filesystem"}, "mounted_at": ["/", "/home"]}]}],
                "btrfs": [{"uuid": "ab000000-0000-4000-8000-000000000003", "devices": ["vda2"],
                    "subvolumes": [{"id": 256, "path": "<FS_TREE>/@"}, {"id": 257, "path": "<FS_TREE>/@/var"}, {"id": 258, "path": "<FS_TREE>/@home"}]}],
                "mounts": [
                    {"target": "/", "device": "vda2", "root": "/@", "super_options": "rw,subvolid=256,subvol=/@", "size_bytes": 100000000000},
                    {"target": "/home", "device": "vda2", "root": "/@home", "super_options": "rw,subvolid=258,subvol=/@home", "size_bytes": 100000000000}]}}"#,
        )
        .unwrap()
    }

    fn btrfs_entry(path: &str, subvol: &str) -> Entry {
        Entry {
            subvol: Some(subvol.into()),
            ..mounted(path, "btrfs", "vda2")
        }
    }

    /// Fedora: btrfs / snapshotted (its nested subvolume with it), xfs
    /// /boot and the ESP listed (boot); the capture table before and
    /// after.
    #[test]
    fn fedora_capture() {
        // autorewritten
        let l = corpus("fedora44-arm64");
        let sp = planned(&l, &facts(&l));
        assert_eq!(sp.groups.len(), 1);
        assert_eq!(
            before(&sp),
            [
                "/ btrfs snapshot",
                "/boot xfs live-unchanged",
                "/boot/efi vfat live-unchanged"
            ]
        );
        assert_eq!(paths(sp.listed()), ["/boot", "/boot/efi"]);
        assert_eq!(
            after(&sp, &["/boot", "/boot/efi"], &[])[1],
            "/boot xfs live-unchanged"
        );
        assert_eq!(after(&sp, &[], &[])[1], "/boot xfs live");
        // A snapshotted root: no package database to watch, no third dump.
        assert!(sp.package_paths().is_empty());
        assert!(sp.live_scopes().is_empty());
        assert!(sp.top_level_paths().is_empty());
        let rows = capture(&sp, Some(&set(&["/boot", "/boot/efi"])), &BTreeSet::new());
        assert_eq!(
            crate::run::report::capture_line(&rows),
            "1 of 3 file systems captured at one moment (each its own moment; a btrfs's subvolumes one after another); /boot, /boot/efi were read live and did not change"
        );
    }

    /// No room: the btrfs read live, said; its root's package databases
    /// watched and a third dump for its scope.
    #[test]
    fn read_live_btrfs() {
        // autorewritten
        let l = corpus("fedora44-arm64");
        let mut f = facts(&l);
        for fs in f.btrfs.values_mut() {
            *fs = btrfs_facts(2);
        }
        let sp = planned(&l, &f);
        let uuid = &btrfs::filesystems(&l)[0].uuid;
        assert!(sp.groups.is_empty());
        assert_eq!(sp.said.len(), 1, "{:?}", sp.said);
        assert!(
            sp.said[0].starts_with(&format!("btrfs {uuid} (/): read live: less than 10%")),
            "{:?}",
            sp.said
        );
        assert_eq!(before(&sp)[0], "/ btrfs live");
        assert!(sp.package_paths().contains(&"/var/lib/rpm".to_string()));
        assert_eq!(sp.live_scopes(), set(&[&format!("btrfs:{uuid}")]));
    }

    /// ext4 everywhere: nothing to snapshot, the ESP listed, the root's
    /// package databases watched, no third dump; ZFS and LVM said.
    #[test]
    fn other_kinds() {
        // autorewritten
        let sp = planned(&corpus("debian13-4kn"), &Facts::default());
        assert!(sp.groups.is_empty() && sp.said.is_empty());
        assert_eq!(
            before(&sp),
            ["/ ext4 live", "/boot/efi vfat live-unchanged"]
        );
        assert!(
            sp.package_paths()
                .contains(&"/var/lib/dpkg/status".to_string())
        );
        assert!(sp.live_scopes().is_empty());

        let sp = planned(&corpus("chimera-zfs"), &Facts::default());
        assert!(
            sp.said.iter().any(|s| s.starts_with("ZFS pool ")
                && s.ends_with("read live: the pool's room couldn't be read")),
            "{:?}",
            sp.said
        );
        let scopes = sp.live_scopes();
        assert_eq!(scopes.len(), 1, "{scopes:?}");
        assert!(scopes.iter().all(|s| s.starts_with("zfs:")), "{scopes:?}");

        let sp = planned(&corpus("elementary8"), &Facts::default());
        assert!(
            sp.said.iter().any(|s| s.starts_with("LVM data/")
                && s.ends_with("read live: its room couldn't be read")),
            "{:?}",
            sp.said
        );
        assert!(
            sp.live_scopes().contains("vg:data"),
            "{:?}",
            sp.live_scopes()
        );
    }

    /// void-zbm-enc with a dataset nothing mounts, zroot/data at /data.
    fn void_with_unmounted() -> Value {
        // autorewritten
        let mut l = corpus("void-zbm-enc");
        let data = json(
            r#"{"name": "zroot/data", "type": "filesystem", "mountpoint": "/data", "canmount": "on", "mounted": "no", "keystatus": "available"}"#,
        )
        .unwrap();
        l.at_mut(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .push(data);
        l
    }

    /// ZFS: one snapshot of the pool's datasets; the inactive boot
    /// environment (a hint's) quiescent; a dataset nothing mounts in the
    /// snapshot, bound from its view.
    #[test]
    fn zfs_capture() {
        // autorewritten
        let l = void_with_unmounted();
        let t = tree(&l);
        let sp = planned(&l, &facts(&l));
        assert!(sp.said.is_empty(), "{:?}", sp.said);
        let [Group::Zfs(g)] = sp.groups.as_slice() else {
            panic!("{:?}", sp.groups)
        };
        assert_eq!(g.names(), ["zroot/ROOT/void", "zroot/data", "zroot/home"]);
        assert_eq!(
            sp.groups[0].shown(),
            "ZFS pool zroot (/, /data, /home): one snapshot of 3 datasets"
        );
        assert_eq!(
            before(&sp),
            [
                "/ zfs snapshot",
                "/boot/efi vfat live-unchanged",
                "/data zfs snapshot",
                "/home zfs snapshot",
                "/run/bko-be/void-6.18 zfs quiescent",
            ]
        );
        // A hint's isn't the system's mount: nobody can remount it.
        assert_eq!(sp.system_ro().count(), 0);
        assert!(sp.package_paths().is_empty());
        assert!(sp.live_scopes().is_empty());
        assert!(sp.top_level_paths().is_empty());

        let mut taken = Taken::default();
        for (n, d) in g.datasets.iter().enumerate() {
            let v = View {
                unmounted: d.unmounted,
                ..view(&format!("/run/bko-backup/zfs/{n}"))
            };
            taken.entries.insert(d.path.clone(), v);
        }
        let a = apply(&t, &taken);
        assert_eq!(a.entries.len(), t.entries.len());
        let origin = |path: &str| &a.entries.iter().find(|e| e.path == path).unwrap().origin;
        assert!(matches!(origin("/"), Origin::View(v) if !v.unmounted));
        assert!(matches!(origin("/data"), Origin::View(v) if v.unmounted));
        assert!(matches!(origin("/run/bko-be/void-6.18"), Origin::Hint(_)));
    }

    /// ZFS without the room: read live, said, the dataset nothing mounts
    /// mounted read-only (quiescent).
    #[test]
    fn zfs_without_room() {
        // autorewritten
        let l = void_with_unmounted();
        let t = tree(&l);
        let mut f = facts(&l);
        f.zfs = zfs_facts(&t, 5, 0);
        let sp = planned(&l, &f);
        assert!(sp.groups.is_empty());
        assert_eq!(
            before(&sp),
            [
                "/ zfs live",
                "/boot/efi vfat live-unchanged",
                "/data zfs quiescent",
                "/home zfs live",
                "/run/bko-be/void-6.18 zfs quiescent",
            ]
        );
        assert!(
            sp.said[0].starts_with(
                "ZFS pool zroot (/, /data, /home): read live: less than 10% of the pool is free"
            ),
            "{:?}",
            sp.said
        );
        assert!(
            sp.said[1].contains("zroot/data (/data), which nothing mounts, is mounted read-only")
        );
        assert_eq!(sp.live_scopes(), set(&["zfs:zroot"]));
        assert!(!sp.package_paths().is_empty());
        // A quota near full on every dataset (F13): read live, said.
        f.zfs = zfs_facts(&t, 50, 100);
        let sp = planned(&l, &f);
        assert!(sp.groups.is_empty());
        assert!(
            sp.said.iter().any(|s| s.starts_with(
                "ZFS dataset zroot/home (/home): read live: its quota has less than 10% left"
            )),
            "{:?}",
            sp.said
        );
        // A margin of 5% lets the quota (95 of 100 used) through.
        let room = Room {
            quota_left_pct: 5,
            ..Room::default()
        };
        assert_eq!(plan(&l, &t, &f, &room).groups.len(), 1);
    }

    /// Spaces in names, as ZFS allows them: such a dataset is in its pool's
    /// snapshot, such a boot environment is read by its hint.
    #[test]
    fn zfs_names_with_spaces() {
        // autorewritten
        let l = corpus("void-zbm-enc")
            .compact()
            .replace("zroot/home", "zroot/My Data ")
            .replace("ROOT/void-6.18", "ROOT/void 6.18")
            .replace("bko-be/void-6.18", "bko-be/void 6.18");
        let l = json(&l).unwrap();
        let sp = planned(&l, &facts(&l));
        assert!(sp.said.is_empty(), "{:?}", sp.said);
        let Group::Zfs(g) = &sp.groups[0] else {
            panic!("{:?}", sp.groups)
        };
        assert_eq!(g.names(), ["zroot/ROOT/void", "zroot/My Data "]);
        assert!(g.names().iter().all(|d| zfs::refused(d).is_none()));
        assert_eq!(
            before(&sp),
            [
                "/ zfs snapshot",
                "/boot/efi vfat live-unchanged",
                "/home zfs snapshot",
                "/run/bko-be/void 6.18 zfs quiescent",
            ]
        );
        assert!(tree(&l).entries.iter().any(|e| {
            matches!(&e.origin, Origin::Hint(h) if h.device == "zroot/ROOT/void 6.18")
        }));
    }

    /// Gentoo: ext4 / and XFS /home on LVs, a classic snapshot each when
    /// the VG has room (10% of each LV's extents, in the tree's order),
    /// else read live, said; their scope the VG.
    #[test]
    fn lvm_capture() {
        // autorewritten
        let l = corpus("gentoo");
        assert_eq!(lvm_vgs(&l, &tree(&l).entries), ["vg0"]);
        let sp = planned(&l, &gentoo_facts(0));
        assert!(sp.groups.is_empty());
        assert_eq!(
            sp.said[0],
            "LVM vg0/root (/): read live: its volume group vg0 has 0 free extents, less than the 256 (10% of the LV) its snapshot needs"
        );
        assert_eq!(before(&sp)[0], "/ ext4 live");
        assert_eq!(sp.live_scopes(), set(&["vg:vg0"]));
        assert!(!sp.package_paths().is_empty());
        // Room for root's 256 extents, not then for home's 77.
        let sp = planned(&l, &gentoo_facts(300));
        assert_eq!(sp.said.len(), 1, "{:?}", sp.said);
        assert!(sp.said[0].starts_with(
            "LVM vg0/home (/home): read live: its volume group vg0 has 44 free extents left"
        ));
        let mut f = gentoo_facts(400);
        let sp = planned(&l, &f);
        assert!(sp.said.is_empty(), "{:?}", sp.said);
        let [Group::Lvm(g)] = sp.groups.as_slice() else {
            panic!("{:?}", sp.groups)
        };
        assert_eq!(
            sp.groups[0].shown(),
            "LVM volume group vg0 (/, /home): 2 snapshots"
        );
        assert_eq!(g.snaps[0].how, lvm::How::Classic { extents: 256 });
        assert_eq!(g.snaps[1].how, lvm::How::Classic { extents: 77 });
        let rows = before(&sp);
        for row in ["/ ext4 snapshot", "/home xfs snapshot"] {
            assert!(rows.contains(&row.to_string()), "{rows:?}");
        }
        assert!(sp.live_scopes().is_empty() && sp.package_paths().is_empty());
        assert_eq!(sp.thin_stop_pct, 90);
        // Held live since a run stopped at a thin pool's ceiling.
        f.lvm
            .held
            .insert("vg0/home".into(), "20261221-101500".into());
        let sp = planned(&l, &f);
        assert_eq!(sp.groups.len(), 1);
        assert!(sp.said[0].contains("until `bko-backup setup` is run again"));
    }

    /// A tree of all three kinds, each with room: a btrfs, a pool with a
    /// dataset on an idmapped mount and a hint's, a volume group with a
    /// plain and a thin LV.
    fn every_kind() -> (Value, Plan, Facts) {
        // autorewritten
        let mut l = btrfs_layout();
        l.at_mut(&["storage"]).unwrap().put(
            "dm_devices",
            json(
                r#"[{"name": "dm-0", "dm": {"vg": "vg0", "lv": "srv"}},
                    {"name": "dm-1", "dm": {"vg": "vg0", "lv": "opt"}}]"#,
            )
            .unwrap(),
        );
        l.at_mut(&["storage", "mounts"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .push(json(r#"{"target": "/held", "options": "rw,idmapped"}"#).unwrap());
        // LVM first, btrfs last: the groups don't follow the tree's order.
        let t = plan_of(vec![
            mounted("/opt", "ext4", "dm-1"),
            mounted("/srv", "xfs", "dm-0"),
            dataset("/held", "tank/held"),
            dataset("/tank", "tank"),
            entry("/be", "zfs", "tank/be", Origin::Hint(hint("tank/be"))),
            btrfs_entry("/", "/@"),
        ]);
        let mut f = lvm_facts(
            "  vg0|pool|42949672960|thin-pool||twi-aotz--|12.50|8.00|4194304|300\n\
             \x20 vg0|srv|1073741824|thin|pool|Vwi-aotz--|5.00||4194304|300\n\
             \x20 vg0|opt|1073741824|linear||-wi-ao----|||4194304|300\n",
        );
        // The pool never grows into the volume group's free extents.
        f.lvm.thin_autoextend = Some(100);
        f.btrfs.insert(UUID.into(), btrfs_facts(50));
        f.zfs = zfs_facts(&t, 50, 0);
        (l, t, f)
    }

    /// The groups are btrfs first, then ZFS, then LVM, each entry's group
    /// its own among all of them.
    #[test]
    fn kinds_together() {
        // autorewritten
        let (l, t, f) = every_kind();
        let sp = plan(&l, &t, &f, &Room::default());
        let reads: Vec<(&str, &Read, Option<&str>)> = sp
            .entries
            .iter()
            .map(|e| (e.path.as_str(), &e.read, e.scope.as_deref()))
            .collect();
        let held = live(
            Kind::Zfs,
            "its mount is idmapped (owners read through a mapping a snapshot's mount wouldn't have)",
        );
        let btrfs_scope = format!("btrfs:{UUID}");
        assert_eq!(
            reads,
            [
                ("/opt", &Read::Snapshot { group: 2 }, Some("vg:vg0")),
                ("/srv", &Read::Snapshot { group: 2 }, Some("vg:vg0")),
                ("/held", &held, Some("zfs:tank")),
                ("/tank", &Read::Snapshot { group: 1 }, Some("zfs:tank")),
                ("/be", &Read::Quiescent, Some("zfs:tank")),
                ("/", &Read::Snapshot { group: 0 }, Some(&btrfs_scope)),
            ]
        );
        let shown: Vec<String> = sp.groups.iter().map(Group::shown).collect();
        assert_eq!(
            shown,
            [
                &format!("btrfs {UUID} (/): 2 subvolume snapshots"),
                "ZFS pool tank (/tank): one snapshot of 1 dataset",
                "LVM volume group vg0 (/opt, /srv): 1 snapshot and 1 thin snapshot",
            ]
        );
        let kinds: Vec<&str> = sp.groups.iter().map(|g| g.kind().as_str()).collect();
        assert_eq!(kinds, ["btrfs", "ZFS", "LVM"]);
    }

    /// Each kind gets its own margin, and says so in the groups' order (a
    /// mount that reads differently before its pool).
    #[test]
    fn margins() {
        // autorewritten
        let (l, t, mut f) = every_kind();
        let room = Room {
            thin_start_pct: 2,
            thin_stop_pct: 3,
            btrfs_free_pct: 91,
            zfs_free_pct: 92,
            quota_left_pct: 93,
        };
        let sp = plan(&l, &t, &f, &room);
        assert_eq!(sp.thin_stop_pct, 3);
        let lines = [
            (
                format!("btrfs {UUID} (/): read live: "),
                "less than 91% of it",
            ),
            (
                "ZFS dataset tank/held (/held): read live: ".into(),
                "its mount is idmapped",
            ),
            (
                "ZFS pool tank (/tank): read live: ".into(),
                "less than 92% of the pool",
            ),
            ("LVM vg0/srv (/srv): read live: ".into(), "under 2%"),
        ];
        assert_eq!(sp.said.len(), lines.len(), "{:?}", sp.said);
        for (said, (start, why)) in sp.said.iter().zip(lines) {
            assert!(said.starts_with(&start) && said.contains(why), "{said}");
        }
        f.zfs = zfs_facts(&t, 100, 100);
        let said = plan(&l, &t, &f, &room).said;
        assert!(
            said[2].contains("its quota has less than 93% left"),
            "{said:?}"
        );
    }

    /// A mount as the dump has it, alone in its layout.
    fn mount(fields: &str) -> Value {
        json(&format!(r#"{{"storage": {{"mounts": [{fields}]}}}}"#)).unwrap()
    }

    /// The reading of an ext4 that is the tree's /a, mounted at /b.
    fn read_from_b(l: &Value) -> EntryRead {
        let e = entry("/a", "ext4", "x", Origin::Live { from: "/b".into() });
        let mut sp = plan(l, &plan_of(vec![e]), &Facts::default(), &Room::default());
        sp.entries.remove(0)
    }

    /// Read-only is what the top mount's superblock says, first of its
    /// options.
    #[test]
    fn read_only_superblock() {
        // autorewritten
        for (mounts, read) in [
            (
                r#"{"target": "/b", "super_options": "ro,x"}"#,
                Read::Quiescent,
            ),
            (r#"{"target": "/b", "super_options": "rw,ro"}"#, NO_KIND),
            (
                r#"{"target": "/b", "options": "ro", "super_options": "rw"}"#,
                NO_KIND,
            ),
            (r#"{"target": "/b", "options": "ro"}"#, NO_KIND),
            (r#"{"target": "/a", "super_options": "ro"}"#, NO_KIND),
            (
                r#"{"target": "/b", "super_options": "rw"}, {"target": "/b", "super_options": "ro"}"#,
                Read::Quiescent,
            ),
        ] {
            assert_eq!(read_from_b(&mount(mounts)).read, read, "{mounts}");
        }
    }

    /// Small: under `SMALL_MAX` by the size of the mount it is read from.
    #[test]
    fn small_listed() {
        // autorewritten
        for (size, listed) in [
            ("0", Listed::Small),
            ("2147483647", Listed::Small),
            ("2147483648", Listed::No),
            (r#""5""#, Listed::No),
            ("null", Listed::No),
        ] {
            let l = mount(&format!(
                r#"{{"target": "/b", "size_bytes": {size}}}, {{"target": "/a", "size_bytes": 9000000000}}"#
            ));
            assert_eq!(read_from_b(&l).listed, listed, "{size}");
        }
        // Nothing the system mounts, nothing to list.
        let l = mount(r#"{"target": "/be", "size_bytes": 5}"#);
        let t = plan_of(vec![entry("/be", "zfs", "z", Origin::Hint(hint("z")))]);
        let sp = plan(&l, &t, &Facts::default(), &Room::default());
        assert_eq!(sp.entries[0].listed, Listed::No);
        assert_eq!(sp.entries[0].from, None);
    }

    /// Each reading's row, by its listing: in system.json, then in the
    /// result, by whether it was unchanged and found remounted.
    #[test]
    fn capture_rows() {
        // autorewritten
        const Q: Read = Read::Quiescent;
        let snapshot = Read::Snapshot { group: 0 };
        let all = |how| [how; 4];
        for (read, listed, foreseen, [same, same_remounted, changed, changed_remounted]) in [
            (snapshot, Listed::No, "snapshot", all("snapshot")),
            (
                Q,
                Listed::Boot,
                "quiescent",
                ["quiescent", "live-unchanged", "live", "live"],
            ),
            (
                Q,
                Listed::Small,
                "quiescent",
                ["quiescent", "live-unchanged", "live", "live"],
            ),
            (
                Q,
                Listed::No,
                "quiescent",
                ["quiescent", "live", "quiescent", "live"],
            ),
            (
                NO_KIND,
                Listed::Boot,
                "live-unchanged",
                ["live-unchanged", "live-unchanged", "live", "live"],
            ),
            (
                NO_KIND,
                Listed::Small,
                "live",
                ["live-unchanged", "live-unchanged", "live", "live"],
            ),
            (NO_KIND, Listed::No, "live", all("live")),
        ] {
            let case = format!("{read:?} {listed:?}");
            let sp = SnapPlan {
                entries: vec![reading("/x", read, listed)],
                ..SnapPlan::default()
            };
            let row = |how: &str| vec![format!("/x ext4 {how}")];
            assert_eq!(before(&sp), row(foreseen), "{case}");
            let remounted = capture(&sp, None, &set(&["/x"]));
            assert_eq!(table(&remounted), row(foreseen), "{case}");
            assert_eq!(after(&sp, &["/x"], &[]), row(same), "{case}");
            assert_eq!(after(&sp, &["/x"], &["/x"]), row(same_remounted), "{case}");
            assert_eq!(after(&sp, &[], &[]), row(changed), "{case}");
            assert_eq!(after(&sp, &[], &["/x"]), row(changed_remounted), "{case}");
        }
    }

    /// A boot file system the system mounts read-only is still listed:
    /// `quiescent` while it stays read-only and unchanged, `live-unchanged`
    /// remounted read-write but unchanged, `live` changed.
    #[test]
    fn read_only_boot_listed() {
        // autorewritten
        let l = edited(
            &corpus("fedora44-arm64").compact(),
            r#""super_options":"rw,seclabel,inode64,logbufs=8,logbsize=32k,noquota""#,
            r#""super_options":"ro,seclabel,inode64,logbufs=8,logbsize=32k,noquota""#,
        );
        let sp = planned(&l, &facts(&l));
        assert_eq!(before(&sp)[1], "/boot xfs quiescent");
        assert_eq!(paths(sp.listed()), ["/boot", "/boot/efi"]);
        assert_eq!(paths(sp.system_ro()), ["/boot"]);
        let both = ["/boot", "/boot/efi"];
        assert_eq!(after(&sp, &both, &[])[1], "/boot xfs quiescent");
        assert_eq!(after(&sp, &both, &["/boot"])[1], "/boot xfs live-unchanged");
        assert_eq!(after(&sp, &[], &[])[1], "/boot xfs live");
        // A large read-only one (not listed): live once remounted.
        let l = edited(
            &corpus("debian13-4kn").compact(),
            r#""super_options":"rw"#,
            r#""super_options":"ro"#,
        );
        let sp = planned(&l, &Facts::default());
        assert_eq!(sp.entries[0].read, Read::Quiescent, "{:?}", sp.entries[0]);
        assert_eq!(sp.entries[0].listed, Listed::No);
        assert_eq!(after(&sp, &[], &[])[0], "/ ext4 quiescent");
        assert_eq!(after(&sp, &[], &["/"])[0], "/ ext4 live");
        // Its package databases are watched (read from the system's mount).
        assert!(
            sp.package_paths()
                .contains(&"/var/lib/dpkg/status".to_string())
        );
    }

    /// A nested subvolume read live (a swap file) under a snapshotted
    /// root: a third dump of its btrfs, and the package databases in it
    /// watched.
    #[test]
    fn nested_live_watched() {
        // autorewritten
        let l = btrfs_layout();
        let t = plan_of(vec![btrfs_entry("/", "/@")]);
        let mut f = Facts::default();
        f.btrfs.insert(UUID.into(), btrfs_facts(90));
        let sp = plan(&l, &t, &f, &Room::default());
        assert_eq!(sp.groups.len(), 1, "{:?}", sp.said);
        assert!(sp.live_scopes().is_empty() && sp.package_paths().is_empty());
        f.swap_files = vec!["/var/swap/swapfile".into()];
        let sp = plan(&l, &t, &f, &Room::default());
        assert_eq!(sp.groups.len(), 1, "{:?}", sp.said);
        assert_eq!(sp.said.len(), 1, "{:?}", sp.said);
        assert_eq!(before(&sp), ["/ btrfs snapshot", "/var btrfs live"]);
        assert_eq!(
            after(&sp, &["/var"], &[]),
            ["/ btrfs snapshot", "/var btrfs live"]
        );
        assert_eq!(sp.live_scopes(), set(&[&shape::btrfs_scope(UUID)]));
        let pk = sp.package_paths();
        assert!(pk.contains(&"/var/lib/dpkg/status".to_string()), "{pk:?}");
        assert!(!pk.contains(&"/usr/lib/sysimage/rpm".to_string()), "{pk:?}");
    }

    /// An entry whose own subvolume holds the swap file is read live, the
    /// rest of its btrfs from the snapshots.
    #[test]
    fn entry_with_swap_file() {
        // autorewritten
        let l = btrfs_layout();
        let t = plan_of(vec![btrfs_entry("/", "/@"), btrfs_entry("/home", "/@home")]);
        let mut f = Facts::default();
        f.btrfs.insert(UUID.into(), btrfs_facts(90));
        f.swap_files = vec!["/home/swapfile".into()];
        let sp = plan(&l, &t, &f, &Room::default());
        assert_eq!(sp.entries[0].read, Read::Snapshot { group: 0 });
        assert_eq!(
            sp.entries[1].read,
            live(Kind::Btrfs, "it holds an active swap file")
        );
        assert_eq!(sp.live_scopes(), set(&[&shape::btrfs_scope(UUID)]));
        assert_eq!(
            sp.groups[0].shown(),
            format!("btrfs {UUID} (/, /home): 2 subvolume snapshots")
        );
    }

    /// A btrfs the dump doesn't list has no UUID to name and no scope.
    #[test]
    fn btrfs_without_uuid() {
        let t = plan_of(vec![btrfs_entry("/", "/@")]);
        let sp = plan(&mount(""), &t, &Facts::default(), &Room::default());
        assert_eq!(
            sp.said,
            ["btrfs (/): read live: its file system isn't in the dump's btrfs list"]
        );
        assert_eq!(sp.entries[0].scope, None);
    }

    /// A btrfs's plan with the binds (path, an entry's, from its snapshot).
    fn fs_plan(binds: &[(&str, bool, bool)]) -> btrfs::FsPlan {
        // autorewritten
        btrfs::FsPlan {
            uuid: "AB".into(),
            device: "/dev/vda2".into(),
            snapshots: vec![btrfs::Subvol {
                id: 5,
                path: String::new(),
            }],
            binds: binds
                .iter()
                .map(|(path, entry, snapshot)| btrfs::Bind {
                    path: (*path).into(),
                    id: 5,
                    subvol: String::new(),
                    entry: *entry,
                    snapshot: *snapshot,
                })
                .collect(),
            entries: vec!["/".into()],
            top_sources: vec!["/".into()],
            said: Vec::new(),
        }
    }

    /// The queries on readings made for them.
    #[test]
    fn queries() {
        // autorewritten
        let scoped = |path: &str, read: Read, scope: &str| EntryRead {
            scope: Some(scope.into()),
            ..reading(path, read, Listed::No)
        };
        let snapshot = Read::Snapshot { group: 0 };
        let mut sp = SnapPlan {
            entries: vec![
                scoped("/", snapshot, "btrfs:ab"),
                // Of no kind that snapshots: no third dump for it.
                scoped("/a", NO_KIND, "zfs:a"),
                scoped("/b", live(Kind::Lvm, "x"), "vg:b"),
                reading("/var", NO_KIND, Listed::No),
            ],
            groups: vec![Group::Btrfs(fs_plan(&[
                ("/", true, true),
                ("/var/lib/pacman", false, true),
            ]))],
            ..SnapPlan::default()
        };
        assert_eq!(sp.live_scopes(), set(&["vg:b"]));
        assert_eq!(sp.top_level_paths(), ["/"]);
        // Under /var, live, but not the one in the nested snapshot.
        assert_eq!(
            sp.package_paths(),
            [
                "/var/lib/dpkg/status",
                "/var/lib/rpm",
                "/var/db/xbps",
                "/var/cache/edb/counter",
                "/var/lib/eopkg/info",
                "/var/lib/pkgtools/packages",
            ]
        );
        sp.groups = vec![Group::Btrfs(fs_plan(&[("/srv", false, false)]))];
        assert_eq!(sp.live_scopes(), set(&["btrfs:ab", "vg:b"]));
    }

    /// The groups' lines where the planners' tests don't reach.
    #[test]
    fn groups_shown() {
        // autorewritten
        assert_eq!(
            Group::Btrfs(fs_plan(&[])).shown(),
            "btrfs AB (/): 1 subvolume snapshot"
        );
        let none = btrfs::FsPlan {
            snapshots: Vec::new(),
            ..fs_plan(&[])
        };
        assert_eq!(
            Group::Btrfs(none).shown(),
            "btrfs AB (/): 0 subvolume snapshots"
        );
        // A dataset at two paths counts once; eight paths are named.
        let datasets = (0..10)
            .map(|n| zfs::Ds {
                path: format!("/{n}"),
                dataset: format!("z/{}", n / 2),
                unmounted: false,
            })
            .collect();
        let pool = zfs::PoolPlan {
            pool: "z".into(),
            datasets,
        };
        assert_eq!(
            Group::Zfs(pool).shown(),
            "ZFS pool z (/0, /1, /2, /3, /4, /5, /6, /7 and 2 more): one snapshot of 5 datasets"
        );
        let snap = |path: &str| lvm::Snap {
            path: path.into(),
            lv: "lv".into(),
            fstype: "xfs".into(),
            how: lvm::How::Thin {
                pool: "vg/pool".into(),
            },
        };
        let vg = lvm::VgPlan {
            vg: "vg".into(),
            snaps: vec![snap("/"), snap("/srv")],
        };
        assert_eq!(
            Group::Lvm(vg).shown(),
            "LVM volume group vg (/, /srv): 2 thin snapshots"
        );
    }

    /// The mount options that make a snapshot's mount read differently: the
    /// `SELinux` contexts and an idmapped mount for every kind, `noacl` and
    /// `nouser_xattr` only with ALL.
    #[test]
    fn options_a_snapshot_reads_differently() {
        // autorewritten
        let e = mounted("/", "xfs", "dm-0");
        let differs = |options: &str, super_options: &str, all: bool| {
            let l = mount(&format!(
                r#"{{"target": "/", "options": "{options}", "super_options": "{super_options}"}}"#
            ));
            view_differs(&l, &e, "/", all)
        };
        let says = |why: Option<String>, what: &str| {
            assert!(
                why.as_ref().is_some_and(|w| w.starts_with(what)),
                "{what}: {why:?}"
            );
        };
        for o in ["context=a", "fscontext=a", "defcontext=a", "rootcontext=a"] {
            let what = format!("its mount has the SELinux option {o}, which");
            for all in [true, false] {
                says(differs(&format!("rw,{o}"), "rw", all), &what);
                says(differs("rw", &format!("rw,{o}"), all), &what);
            }
        }
        for all in [true, false] {
            says(differs("rw,idmapped", "rw", all), "its mount is idmapped (");
            for o in ["rw,mycontext=a", "seclabel", "idmapped=1", "noacl=1", "acl"] {
                assert_eq!(differs(o, "rw", all), None, "{o}");
            }
        }
        for o in ["noacl", "nouser_xattr"] {
            says(differs(o, "rw", true), &format!("its mount has {o}, which"));
            assert_eq!(differs(o, "rw", false), None);
        }
        // The first one is told, the mount's before its superblock's.
        says(
            differs("noacl,idmapped", "context=a", true),
            "its mount has noacl",
        );
        says(
            differs("rw,idmapped", "context=a", true),
            "its mount is idmapped",
        );
    }

    /// ext4's fscrypt: with ALL, on the device the entry names, ext4 only.
    #[test]
    fn fscrypt_differs() {
        // autorewritten
        let l = json(
            r#"{"storage": {
                "dm_devices": [{"name": "dm-0", "content": {"features": ["has_journal", "encrypt"]}},
                               {"name": "dm-1", "content": {"features": ["has_journal"]}}],
                "mounts": [{"target": "/noacl", "options": "rw,noacl"}]}}"#,
        )
        .unwrap();
        let e = mounted("/", "ext4", "dm-0");
        let why = view_differs(&l, &e, "/", true).unwrap();
        assert!(why.starts_with("its ext4 has fscrypt encryption"), "{why}");
        // An option is told before it.
        let why = view_differs(&l, &e, "/noacl", true).unwrap();
        assert!(why.starts_with("its mount has noacl"), "{why}");
        assert_eq!(view_differs(&l, &e, "/", false), None);
        for other in [
            mounted("/", "ext4", "dm-1"),
            mounted("/", "ext3", "dm-0"),
            Entry { device: None, ..e },
        ] {
            assert_eq!(view_differs(&l, &other, "/", true), None, "{other:?}");
        }
    }

    /// ZFS: a legacy dataset's mount options count (fstab's), but not its
    /// `noacl`; another dataset's only when it is idmapped.
    #[test]
    fn zfs_mounts_a_snapshot_reads_differently() {
        // autorewritten
        let e = dataset("/", "z/a");
        for (mountpoint, options, says) in [
            ("legacy", "rw,context=x", Some("its mount has the SELinux")),
            ("legacy", "rw,idmapped", Some("its mount is idmapped")),
            ("legacy", "rw,noacl", None),
            ("/", "rw,context=x", None),
            ("/", "rw,idmapped", Some("its mount is idmapped")),
            ("/", "rw,noacl", None),
        ] {
            let l = json(&format!(
                r#"{{"storage": {{
                    "zfs": {{"tools": {{"datasets": [{{"name": "z", "mountpoint": "legacy"}},
                                                     {{"name": "z/a", "mountpoint": "{mountpoint}"}}]}}}},
                    "mounts": [{{"target": "/", "options": "{options}"}}]}}}}"#
            ))
            .unwrap();
            let why = zfs_differs(&l, &e, "/");
            assert!(
                match says {
                    Some(start) => why.as_ref().is_some_and(|w| w.starts_with(start)),
                    None => why.is_none(),
                },
                "{mountpoint} {options}: {why:?}"
            );
        }
        // A real one's.
        let l = corpus("void-zbm-enc");
        let root = &tree(&l).entries[0];
        assert_eq!(zfs_differs(&l, root, "/"), None);
        assert_eq!(view_differs(&l, root, "/", false), None);
    }

    /// An LVM entry whose mount a snapshot's would read differently is read
    /// live, said; the others are still snapshotted.
    #[test]
    fn lvm_mounts_a_snapshot_reads_differently() {
        // autorewritten
        let gentoo = corpus("gentoo").compact();
        let f = gentoo_facts(400);
        for (opts, why) in [
            (
                "context=system_u:object_r:container_file_t:s0",
                "the SELinux option context=system_u:object_r:container_file_t:s0",
            ),
            ("idmapped", "is idmapped"),
            ("noacl", "has noacl"),
        ] {
            let l = edited(
                &gentoo,
                r#""options":"rw,noatime""#,
                &format!(r#""options":"rw,noatime,{opts}""#),
            );
            let sp = planned(&l, &f);
            assert!(
                sp.said
                    .iter()
                    .any(|s| s.starts_with("LVM vg0/root (/): read live: its mount")
                        && s.contains(why)),
                "{opts}: {:?}",
                sp.said
            );
            assert_eq!(sp.groups.len(), 1, "/home still snapshotted");
        }
        let l = edited(&gentoo, r#""has_journal","#, r#""has_journal","encrypt","#);
        let said = planned(&l, &f).said;
        assert!(
            said.iter().any(|s| s.contains("fscrypt encryption")),
            "{said:?}"
        );
    }

    /// What an LVM snapshot can be made of: a whole file system on an LV,
    /// mounted read-write by the system, neither btrfs nor ZFS.
    #[test]
    fn what_lvm_can_snapshot() {
        // autorewritten
        let l = json(
            r#"{"storage": {
                "dm_devices": [{"name": "dm-0", "dm": {"vg": "vb", "lv": "x"}},
                               {"name": "dm-1", "dm": {"vg": "va", "lv": "y"}},
                               {"name": "dm-2", "dm": {"vg": "va"}},
                               {"name": "dm-2", "dm": {"vg": "va", "lv": "second"}}],
                "mounts": [{"target": "/whole", "root": "/"},
                           {"target": "/noacl", "options": "rw,noacl"},
                           {"target": "/dir", "root": "/u"},
                           {"target": "/ro", "super_options": "ro"}]}}"#,
        )
        .unwrap();
        let entries = [
            mounted("/whole", "ext4", "dm-0"),
            // (A mount the dump gives no root of counts as whole.)
            mounted("/unknown", "xfs", "dm-1"),
            mounted("/noacl", "xfs", "dm-1"),
            mounted("/dir", "ext4", "dm-0"),
            mounted("/ro", "ext4", "dm-0"),
            mounted("/btrfs", "btrfs", "dm-0"),
            mounted("/zfs", "zfs", "dm-0"),
            mounted("/plain", "ext4", "vda1"),
            mounted("/no-lv", "ext4", "dm-2"),
            Entry {
                origin: Origin::Hint(hint("x")),
                ..mounted("/hint", "ext4", "dm-0")
            },
        ];
        let found: Vec<String> = lvm_candidates(&l, &entries)
            .iter()
            .map(|c| format!("{} {}/{}", c.entry.path, c.vg, c.lv))
            .collect();
        assert_eq!(found, ["/whole vb/x", "/unknown va/y", "/noacl va/y"]);
        // (A mount that reads differently: a candidate read live.)
        let live: Vec<bool> = lvm_candidates(&l, &entries)
            .iter()
            .map(|c| c.live.is_some())
            .collect();
        assert_eq!(live, [false, false, true]);
        assert_eq!(lvm_vgs(&l, &entries), ["va", "vb"]);
    }

    #[test]
    fn views_applied() {
        // autorewritten
        let l = corpus("leap16");
        let t = tree(&l);
        let taken = Taken {
            entries: [
                ("/".to_string(), view("/266")),
                ("/home".to_string(), view("/264")),
            ]
            .into(),
            nested: vec![("/.snapshots/1/snapshot".into(), view("/266"))],
        };
        let a = apply(&t, &taken);
        assert_eq!(a.entries.len(), t.entries.len() + 1);
        assert_eq!(a.entries[0].path, "/");
        assert_eq!(a.entries[0].origin, Origin::View(view("/266")));
        let at = |path: &str| a.entries.iter().position(|e| e.path == path).unwrap();
        let nested = at("/.snapshots/1/snapshot");
        assert!(at("/.snapshots") < nested);
        assert_eq!(a.entries[nested].origin, Origin::Nested(view("/266")));
        assert_eq!(a.entries[nested].source, "/dev/vda2");
        // The ESP stays live.
        assert!(matches!(
            a.entries[at("/boot/efi")].origin,
            Origin::Live { .. }
        ));
    }

    /// A nested view takes its device from the deepest entry over it, and
    /// its place after its parent by the paths' components (as text,
    /// `/a-b` is before `/a/n`).  A hint's entry keeps its own mount.
    #[test]
    fn nested_views_placed() {
        // autorewritten
        let t = plan_of(vec![
            mounted("/", "btrfs", "vda1"),
            mounted("/a", "btrfs", "vdb1"),
            mounted("/a-b", "ext4", "vdc1"),
            entry("/be", "zfs", "z/be", Origin::Hint(hint("z/be"))),
        ]);
        let taken = Taken {
            entries: [("/be".to_string(), view("/1"))].into(),
            nested: vec![("/a/n".into(), view("/2"))],
        };
        let a = apply(&t, &taken);
        let nested = Entry {
            source: "/dev/vdb1".into(),
            device: Some("vdb1".into()),
            ..entry("/a/n", "btrfs", "", Origin::Nested(view("/2")))
        };
        let mut want = t.clone();
        want.entries.insert(2, nested);
        assert_eq!(a, want);
        // Under no entry: no source.
        let a = apply(&plan_of(Vec::new()), &taken);
        assert_eq!(a.entries[0].source, "");
        assert_eq!(a.entries[0].device, None);
    }

    #[test]
    fn boot_file_systems() {
        // autorewritten
        let l = json(
            r#"{"boot": {"esps": [{"device": "vda1", "mounted_at": "/boot/firmware"},
                                  {"device": "vdb1", "mounted_at": ["/esp1", "/esp2"]}]}}"#,
        )
        .unwrap();
        for boot in [
            "/boot",
            "/efi",
            "/boot/efi",
            "/boot/firmware",
            "/esp1",
            "/esp2",
        ] {
            assert!(is_boot(&l, boot), "{boot}");
        }
        for not in ["/srv", "/boot/", "/boot/grub", "/esp"] {
            assert!(!is_boot(&l, not), "{not}");
        }
    }
}
