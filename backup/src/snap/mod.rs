//! Snapshots (docs/design/bko-backup.md, "Consistency model", Run steps 6
//! and 10; build step BB8): how each file system of the tree is read,
//! decided before anything is made, and the capture table it comes to.
//!
//! - `plan`: per tree entry, `snapshot` (its kind's group), `quiescent` (a
//!   hint's, a dataset nothing mounts, a file system whose superblock is
//!   read-only) or `live` (why, when it is a kind that snapshots); and
//!   whether it is listed before and after (a boot file system or one
//!   under `SMALL_MAX`, read live: `live-unchanged` when its listing
//!   didn't change, and a boot file system must not change).
//! - Each kind is a `Group` with a planner (pure, from the dump and
//!   `Facts`) and a maker (Linux) giving back `View`s for `apply`: `btrfs`
//!   (btrfs.rs, made by `btrfs_live.rs`; BB8's first part) and `ZFS`
//!   (zfs.rs, made by `zfs_live.rs`; its second) and LVM (lvm.rs, made
//!   and watched by `lvm_live.rs`; its third).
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

/// Whether an entry read live is listed before and after.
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
        match self {
            Group::Btrfs(p) => format!(
                "btrfs {} ({}): {} subvolume snapshot{}",
                p.uuid,
                p.entries.join(", "),
                p.snapshots.len(),
                if p.snapshots.len() == 1 { "" } else { "s" }
            ),
            Group::Zfs(p) => format!(
                "ZFS pool {} ({}): one snapshot of {} dataset{}",
                p.pool,
                zfs::shown(&p.paths()),
                p.names().len(),
                if p.names().len() == 1 { "" } else { "s" }
            ),
            Group::Lvm(p) => {
                let thin = p
                    .snaps
                    .iter()
                    .filter(|s| matches!(s.how, lvm::How::Thin { .. }))
                    .count();
                let classic = p.snaps.len() - thin;
                let mut kinds = Vec::new();
                if classic > 0 {
                    kinds.push(format!(
                        "{classic} snapshot{}",
                        if classic == 1 { "" } else { "s" }
                    ));
                }
                if thin > 0 {
                    kinds.push(format!(
                        "{thin} thin snapshot{}",
                        if thin == 1 { "" } else { "s" }
                    ));
                }
                format!(
                    "LVM volume group {} ({}): {}",
                    p.vg,
                    zfs::shown(&p.paths()),
                    kinds.join(" and ")
                )
            }
        }
    }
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
/// `/boot/efi`, or an ESP the dump found mounted there.
pub fn is_boot(layout: &Value, path: &str) -> bool {
    BOOT_PATHS.contains(&path)
        || layout.arr_at(&["boot", "esps"]).iter().any(|e| {
            e.get_str("mounted_at") == Some(path)
                || e.arr_at(&["mounted_at"])
                    .iter()
                    .any(|m| m.as_str() == Some(path))
        })
}

/// Whether the system's mount at FROM has its superblock read-only.
fn ro_super(layout: &Value, from: &str) -> bool {
    mount_at(layout, from)
        .and_then(|m| m.get_str("super_options"))
        .is_some_and(|o| o.split(',').next() == Some("ro"))
}

/// The LVM volume group and LV of the entry's device, when it is an LV.
fn lv_of(layout: &Value, e: &Entry) -> Option<(String, String)> {
    let dev = e.device.as_deref()?;
    layout
        .arr_at(&["storage", "dm_devices"])
        .iter()
        .find(|d| d.get_str("name") == Some(dev))
        .and_then(|d| {
            Some((
                d.str_at(&["dm", "vg"])?.to_string(),
                d.str_at(&["dm", "lv"])?.to_string(),
            ))
        })
}

const IDMAPPED: &str =
    "its mount is idmapped (owners read through a mapping a snapshot's mount wouldn't have)";

/// The options of the system's mount at FROM and of its superblock.
fn mount_opts(layout: &Value, from: &str) -> Vec<String> {
    mount_at(layout, from)
        .map(|m| {
            [m.get_str("options"), m.get_str("super_options")]
                .iter()
                .flatten()
                .flat_map(|o| o.split(','))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Why the system's mount of ZFS entry E at FROM reads differently from
/// its snapshot's: a legacy dataset's mount options (fstab's, which the
/// snapshot's mount doesn't get; its properties it does), an idmapped
/// mount.
fn zfs_differs(layout: &Value, e: &Entry, from: &str) -> Option<String> {
    if zfs_legacy(layout, &e.source) {
        view_differs(layout, e, from, false)
    } else {
        mount_opts(layout, from)
            .iter()
            .any(|o| o == "idmapped")
            .then(|| IDMAPPED.to_string())
    }
}

/// Why a snapshot's own mount (a new superblock, mounted with the run's
/// options) would read the entry differently from the system's mount at
/// FROM, or None: an `SELinux` context option (`context=`, `fscontext=`,
/// `defcontext=`, `rootcontext=`: the labels read are the mount's), with
/// ALL, `noacl` or `nouser_xattr` (ACLs or xattrs hidden live), an idmapped
/// mount (owners read through its mapping), or ext4's fscrypt (`encrypt`:
/// the keys are the live superblock's).  ALL false: the context options
/// and the mapping only (ZFS: the rest are its dataset's properties, which
/// a snapshot's mount takes too).
pub fn view_differs(layout: &Value, e: &Entry, from: &str, all: bool) -> Option<String> {
    for o in &mount_opts(layout, from) {
        let o = o.as_str();
        let (k, _) = o.split_once('=').unwrap_or((o, ""));
        if matches!(k, "context" | "fscontext" | "defcontext" | "rootcontext") {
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
    if all && e.fstype == "ext4" {
        let dev = e.device.as_deref()?;
        let encrypted = layout
            .arr_at(&["storage", "dm_devices"])
            .iter()
            .find(|d| d.get_str("name") == Some(dev))
            .is_some_and(|d| {
                d.arr_at(&["content", "features"])
                    .iter()
                    .any(|f| f.as_str() == Some("encrypt"))
            });
        if encrypted {
            return Some(
                "its ext4 has fscrypt encryption (`encrypt`): the keys are its live mount's, so a snapshot's mount would show encrypted names"
                    .into(),
            );
        }
    }
    None
}

/// Whether dataset DS is `mountpoint=legacy` in the dump.
fn zfs_legacy(layout: &Value, ds: &str) -> bool {
    layout
        .arr_at(&["storage", "zfs", "tools", "datasets"])
        .iter()
        .any(|d| d.get_str("name") == Some(ds) && d.get_str("mountpoint") == Some("legacy"))
}

/// The tree's entries an LVM snapshot could be made of: on an LV
/// directly, not btrfs, mounted whole and read-write by the system; each with why it
/// is read live all the same, when its mount reads differently from a
/// snapshot's (`view_differs`).
fn lvm_candidates<'a>(layout: &Value, entries: &'a [Entry]) -> Vec<lvm::Candidate<'a>> {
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

    /// The tree's paths that are a btrfs's top level, snapshotted: its
    /// snapshot holds the run's `.bko-backup-snap` folder (excluded).
    pub fn top_level_paths(&self) -> Vec<String> {
        self.groups
            .iter()
            .flat_map(|g| match g {
                Group::Btrfs(p) => p.top_sources.clone(),
                Group::Zfs(_) | Group::Lvm(_) => Vec::new(),
            })
            .collect()
    }

    /// The third dump's scopes: the btrfs, pools and volume groups of a
    /// kind that snapshots, read live, and each btrfs with a nested
    /// subvolume read live (a swap file).  Empty: no third dump.
    pub fn live_scopes(&self) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = self
            .entries
            .iter()
            .filter(|e| matches!(e.read, Read::Live { kind: Some(_), .. }))
            .filter_map(|e| e.scope.clone())
            .collect();
        for g in &self.groups {
            if let Group::Btrfs(p) = g {
                if !p.live().is_empty() {
                    out.insert(shape::btrfs_scope(&p.uuid));
                }
            }
        }
        out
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
        let mut places: Vec<(&str, bool)> = self
            .entries
            .iter()
            .map(|e| (e.path.as_str(), Self::read_from_system(e)))
            .collect();
        for g in &self.groups {
            if let Group::Btrfs(p) = g {
                places.extend(
                    p.binds
                        .iter()
                        .filter(|b| !b.entry)
                        .map(|b| (b.path.as_str(), !b.snapshot)),
                );
            }
        }
        listing::PACKAGE_DBS
            .iter()
            .filter(|p| {
                places
                    .iter()
                    .filter(|(at, _)| btrfs::under(p, at))
                    .max_by_key(|(at, _)| crate::tree::components(at).len())
                    .is_some_and(|(_, live)| *live)
            })
            .map(|p| (*p).to_string())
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
    let mut entries: Vec<Entry> = plan
        .entries
        .iter()
        .map(|e| match (&e.origin, taken.entries.get(&e.path)) {
            (Origin::Live { .. } | Origin::Unmounted(_), Some(v)) => Entry {
                origin: Origin::View(v.clone()),
                ..e.clone()
            },
            _ => e.clone(),
        })
        .collect();
    for (path, v) in &taken.nested {
        let parent = plan
            .entries
            .iter()
            .filter(|e| btrfs::under(path, &e.path))
            .max_by_key(|e| crate::tree::components(&e.path).len());
        entries.push(Entry {
            path: path.clone(),
            fstype: "btrfs".into(),
            source: parent.map_or_else(String::new, |p| p.source.clone()),
            device: parent.and_then(|p| p.device.clone()),
            subvol: None,
            origin: Origin::Nested(v.clone()),
        });
    }
    entries.sort_by(|a, b| crate::tree::components(&a.path).cmp(&crate::tree::components(&b.path)));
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
    let mut rows: Vec<Capture> = sp
        .entries
        .iter()
        .map(|e| Capture {
            path: e.path.clone(),
            fstype: e.fstype.clone(),
            how: match (&e.read, e.listed, unchanged) {
                (Read::Snapshot { .. }, _, _) => How::Snapshot,
                (Read::Quiescent, _, None) => How::Quiescent,
                (Read::Quiescent, Listed::Boot | Listed::Small, Some(u)) => {
                    match (u.contains(&e.path), remounted.contains(&e.path)) {
                        (true, false) => How::Quiescent,
                        (true, true) => How::LiveUnchanged,
                        (false, _) => How::Live,
                    }
                }
                (Read::Quiescent, Listed::No, Some(_)) => {
                    if remounted.contains(&e.path) {
                        How::Live
                    } else {
                        How::Quiescent
                    }
                }
                (Read::Live { .. }, Listed::Boot, None) => How::LiveUnchanged,
                (Read::Live { .. }, Listed::Boot | Listed::Small, Some(u))
                    if u.contains(&e.path) =>
                {
                    How::LiveUnchanged
                }
                (Read::Live { .. }, _, _) => How::Live,
            },
        })
        .collect();
    for g in &sp.groups {
        let Group::Btrfs(p) = g else {
            continue;
        };
        for b in p.live() {
            rows.push(Capture {
                path: b.path.clone(),
                fstype: "btrfs".into(),
                how: How::Live,
            });
        }
    }
    rows
}

#[cfg(test)]
#[allow(clippy::many_single_char_names, reason = "short-lived test values")]
mod tests {
    use super::*;
    use bko_holt::json::parse as json;

    fn corpus(name: &str) -> Value {
        let p = format!(
            "{}/../holt/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        json(&std::fs::read_to_string(&p).unwrap()).unwrap()
    }

    fn tree(l: &Value) -> Plan {
        crate::tree::plan(
            l,
            &crate::tree::Setup {
                left_out: &[],
                target_uuid: None,
            },
        )
        .unwrap()
    }

    fn facts(l: &Value) -> Facts {
        Facts {
            btrfs: btrfs::filesystems(l)
                .into_iter()
                .map(|f| {
                    (
                        f.uuid,
                        btrfs::Facts {
                            usage: Some(btrfs::Usage {
                                size: 100,
                                unallocated: 90,
                                data_free: 0,
                            }),
                            carriers: Some(Vec::new()),
                            held: None,
                        },
                    )
                })
                .collect(),
            swap_files: Vec::new(),
            zfs: zfs_facts(&tree(l), 50, 0),
            lvm: lvm::Facts::default(),
        }
    }

    /// Every dataset of TREE's (and above) with room, unencrypted and
    /// under no quota (QUOTA 0) or USED of QUOTA; its pools FREE of 100.
    fn zfs_facts(tree: &Plan, free: u64, quota: u64) -> zfs::Facts {
        let w = zfs::wanted(&tree.entries);
        zfs::Facts {
            pools: zfs::pools(&w)
                .into_iter()
                .map(|p| (p, zfs::PoolRoom { size: 100, free }))
                .collect(),
            datasets: w
                .into_iter()
                .map(|d| {
                    (
                        d,
                        zfs::DsFacts {
                            used: 95,
                            quota,
                            key_loaded: true,
                            refreservation: 0,
                            referenced: 0,
                        },
                    )
                })
                .collect(),
            held: BTreeMap::new(),
        }
    }

    fn table(rows: &[Capture]) -> Vec<String> {
        rows.iter()
            .map(|c| format!("{} {} {}", c.path, c.fstype, c.how.as_str()))
            .collect()
    }

    /// Fedora: btrfs / snapshotted (its nested subvolume with it), xfs
    /// /boot and the ESP listed (boot); the capture table before and
    /// after.
    #[test]
    fn fedora_capture() {
        let l = corpus("fedora44-arm64");
        let t = tree(&l);
        let sp = plan(&l, &t, &facts(&l), &Room::default());
        assert_eq!(sp.groups.len(), 1);
        assert_eq!(
            table(&capture(&sp, None, &BTreeSet::new())),
            [
                "/ btrfs snapshot",
                "/boot xfs live-unchanged",
                "/boot/efi vfat live-unchanged"
            ]
        );
        let listed: Vec<&str> = sp.listed().map(|e| e.path.as_str()).collect();
        assert_eq!(listed, ["/boot", "/boot/efi"]);
        let un: BTreeSet<String> = ["/boot".to_string(), "/boot/efi".to_string()].into();
        assert_eq!(
            table(&capture(&sp, Some(&un), &BTreeSet::new()))[1],
            "/boot xfs live-unchanged"
        );
        let none = BTreeSet::new();
        assert_eq!(
            table(&capture(&sp, Some(&none), &BTreeSet::new()))[1],
            "/boot xfs live"
        );
        // A snapshotted root: no package database to watch, no third dump.
        assert!(sp.package_paths().is_empty());
        assert!(sp.live_scopes().is_empty());
        assert_eq!(sp.top_level_paths(), Vec::<String>::new());
        let rows = capture(&sp, Some(&un), &BTreeSet::new());
        assert_eq!(
            crate::run::report::capture_line(&rows),
            "1 of 3 file systems captured at one moment (each its own moment; a btrfs's subvolumes one after another); /boot, /boot/efi were read live and did not change"
        );
    }

    /// No room: the btrfs read live, said; its root's package databases
    /// watched and a third dump for its scope.
    #[test]
    fn read_live_btrfs() {
        let l = corpus("fedora44-arm64");
        let t = tree(&l);
        let mut f = facts(&l);
        for v in f.btrfs.values_mut() {
            v.usage = Some(btrfs::Usage {
                size: 100,
                unallocated: 1,
                data_free: 1,
            });
        }
        let sp = plan(&l, &t, &f, &Room::default());
        assert!(sp.groups.is_empty());
        assert_eq!(sp.said.len(), 1, "{:?}", sp.said);
        assert!(
            sp.said[0].contains("read live: less than 10%"),
            "{:?}",
            sp.said
        );
        assert_eq!(
            table(&capture(&sp, None, &BTreeSet::new()))[0],
            "/ btrfs live"
        );
        assert!(sp.package_paths().contains(&"/var/lib/rpm".to_string()));
        let scopes = sp.live_scopes();
        assert_eq!(scopes.len(), 1);
        assert!(scopes.iter().next().unwrap().starts_with("btrfs:"));
    }

    /// ext4 everywhere: nothing to snapshot, the ESP listed, the root's
    /// package databases watched, no third dump; ZFS and LVM said.
    #[test]
    fn other_kinds() {
        let l = corpus("debian13-4kn");
        let sp = plan(&l, &tree(&l), &Facts::default(), &Room::default());
        assert!(sp.groups.is_empty() && sp.said.is_empty());
        assert_eq!(
            table(&capture(&sp, None, &BTreeSet::new())),
            ["/ ext4 live", "/boot/efi vfat live-unchanged"]
        );
        assert!(
            sp.package_paths()
                .contains(&"/var/lib/dpkg/status".to_string())
        );
        assert!(sp.live_scopes().is_empty());
        let l = corpus("chimera-zfs");
        let sp = plan(&l, &tree(&l), &Facts::default(), &Room::default());
        assert!(
            sp.said.iter().any(|s| s.starts_with("ZFS pool ")
                && s.ends_with("read live: the pool's room couldn't be read")),
            "{:?}",
            sp.said
        );
        assert_eq!(sp.live_scopes().len(), 1, "{:?}", sp.live_scopes());
        assert!(sp.live_scopes().iter().all(|s| s.starts_with("zfs:")));
        let l = corpus("elementary8");
        let sp = plan(&l, &tree(&l), &Facts::default(), &Room::default());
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

    /// ZFS: one snapshot of the pool's datasets; the inactive boot
    /// environment (a hint's) quiescent; a dataset nothing mounts in the
    /// snapshot, bound from its view; no room: read live, said, the one
    /// nothing mounts mounted read-only (quiescent).
    #[test]
    #[allow(clippy::too_many_lines, reason = "one layout, its readings in turn")]
    fn zfs_capture() {
        let mut l = corpus("void-zbm-enc");
        let add = json(
            r#"[{"name": "zroot/data", "type": "filesystem", "mountpoint": "/data", "canmount": "on", "mounted": "no", "keystatus": "available"}]"#,
        )
        .unwrap();
        l.at_mut(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .extend(add.as_array().unwrap().iter().cloned());
        let t = tree(&l);
        let f = facts(&l);
        let sp = plan(&l, &t, &f, &Room::default());
        assert_eq!(sp.groups.len(), 1, "{:?}", sp.said);
        let Group::Zfs(g) = &sp.groups[0] else {
            panic!("{:?}", sp.groups)
        };
        assert_eq!(g.names(), ["zroot/ROOT/void", "zroot/data", "zroot/home"]);
        assert_eq!(
            sp.groups[0].shown(),
            "ZFS pool zroot (/, /data, /home): one snapshot of 3 datasets"
        );
        assert!(sp.said.is_empty(), "{:?}", sp.said);
        assert_eq!(
            table(&capture(&sp, None, &BTreeSet::new())),
            [
                "/ zfs snapshot",
                "/boot/efi vfat live-unchanged",
                "/data zfs snapshot",
                "/home zfs snapshot",
                "/run/bko-be/void-6.18 zfs quiescent",
            ]
        );
        assert!(sp.package_paths().is_empty());
        assert!(sp.live_scopes().is_empty());
        assert!(sp.top_level_paths().is_empty());
        let mut taken = Taken::default();
        for (n, d) in g.datasets.iter().enumerate() {
            taken.entries.insert(
                d.path.clone(),
                View {
                    at: format!("/run/bko-backup/zfs/{n}"),
                    root: "/".into(),
                    snapshot: true,
                    unmounted: d.unmounted,
                },
            );
        }
        let a = apply(&t, &taken);
        assert_eq!(a.entries.len(), t.entries.len());
        let data = a.entries.iter().find(|e| e.path == "/data").unwrap();
        assert!(
            matches!(&data.origin, Origin::View(v) if v.unmounted),
            "{data:?}"
        );
        let root = &a.entries[0];
        assert!(matches!(&root.origin, Origin::View(v) if !v.unmounted));
        assert!(
            a.entries
                .iter()
                .any(|e| e.path == "/run/bko-be/void-6.18" && matches!(e.origin, Origin::Hint(_)))
        );
        // No room in the pool: read live, said; /data mounted read-only.
        let mut f = facts(&l);
        f.zfs = zfs_facts(&t, 5, 0);
        let sp = plan(&l, &t, &f, &Room::default());
        assert!(sp.groups.is_empty());
        assert_eq!(
            table(&capture(&sp, None, &BTreeSet::new())),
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
        assert_eq!(
            sp.live_scopes().into_iter().collect::<Vec<_>>(),
            ["zfs:zroot"]
        );
        assert!(!sp.package_paths().is_empty());
        // A quota near full on every dataset (F13): read live, said.
        f.zfs = zfs_facts(&t, 50, 100);
        let sp = plan(&l, &t, &f, &Room::default());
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
        let l = corpus("void-zbm-enc")
            .compact()
            .replace("zroot/home", "zroot/My Data ")
            .replace("ROOT/void-6.18", "ROOT/void 6.18")
            .replace("bko-be/void-6.18", "bko-be/void 6.18");
        let l = json(&l).unwrap();
        let t = tree(&l);
        let sp = plan(&l, &t, &facts(&l), &Room::default());
        assert!(sp.said.is_empty(), "{:?}", sp.said);
        let Group::Zfs(g) = &sp.groups[0] else {
            panic!("{:?}", sp.groups)
        };
        assert_eq!(g.names(), ["zroot/ROOT/void", "zroot/My Data "]);
        assert!(g.names().iter().all(|d| zfs::refused(d).is_none()));
        assert_eq!(
            table(&capture(&sp, None, &BTreeSet::new())),
            [
                "/ zfs snapshot",
                "/boot/efi vfat live-unchanged",
                "/home zfs snapshot",
                "/run/bko-be/void 6.18 zfs quiescent",
            ]
        );
        assert!(t.entries.iter().any(|e| {
            matches!(&e.origin, Origin::Hint(h) if h.device == "zroot/ROOT/void 6.18")
        }));
    }

    /// Gentoo: ext4 / and XFS /home on LVs, a classic snapshot each when
    /// the VG has room (10% of each LV's extents, in the tree's order),
    /// else read live, said; their scope the VG.
    #[test]
    fn lvm_capture() {
        let l = corpus("gentoo");
        let t = tree(&l);
        assert_eq!(lvm_vgs(&l, &t.entries), ["vg0"]);
        let lvs = |free: u64| {
            format!(
                "  vg0|root|10737418240|linear||-wi-ao----|||4194304|{free}\n\
                 \x20 vg0|home|3221225472|linear||-wi-ao----|||4194304|{free}\n"
            )
        };
        let mut f = Facts::default();
        (f.lvm.vgs, f.lvm.lvs) = lvm::parse_lvs(&lvs(0));
        let sp = plan(&l, &t, &f, &Room::default());
        assert!(sp.groups.is_empty());
        assert_eq!(
            sp.said[0],
            "LVM vg0/root (/): read live: its volume group vg0 has 0 free extents, less than the 256 (10% of the LV) its snapshot needs"
        );
        assert_eq!(
            table(&capture(&sp, None, &BTreeSet::new()))[0],
            "/ ext4 live"
        );
        assert_eq!(sp.live_scopes().into_iter().collect::<Vec<_>>(), ["vg:vg0"]);
        assert!(!sp.package_paths().is_empty());
        // Room for root's 256 extents, not then for home's 77.
        (f.lvm.vgs, f.lvm.lvs) = lvm::parse_lvs(&lvs(300));
        let sp = plan(&l, &t, &f, &Room::default());
        assert_eq!(sp.said.len(), 1, "{:?}", sp.said);
        assert!(sp.said[0].starts_with(
            "LVM vg0/home (/home): read live: its volume group vg0 has 44 free extents left"
        ));
        (f.lvm.vgs, f.lvm.lvs) = lvm::parse_lvs(&lvs(400));
        let sp = plan(&l, &t, &f, &Room::default());
        assert!(sp.said.is_empty(), "{:?}", sp.said);
        assert_eq!(sp.groups.len(), 1);
        assert_eq!(
            sp.groups[0].shown(),
            "LVM volume group vg0 (/, /home): 2 snapshots"
        );
        let Group::Lvm(g) = &sp.groups[0] else {
            panic!("{:?}", sp.groups)
        };
        assert_eq!(g.snaps[0].how, lvm::How::Classic { extents: 256 });
        assert_eq!(g.snaps[1].how, lvm::How::Classic { extents: 77 });
        let tb = table(&capture(&sp, None, &BTreeSet::new()));
        assert!(
            tb.contains(&"/ ext4 snapshot".to_string())
                && tb.contains(&"/home xfs snapshot".to_string()),
            "{tb:?}"
        );
        assert!(sp.live_scopes().is_empty() && sp.package_paths().is_empty());
        assert_eq!(sp.thin_stop_pct, 90);
        // Held live since a run stopped at a thin pool's ceiling.
        f.lvm
            .held
            .insert("vg0/home".into(), "20261221-101500".into());
        let sp = plan(&l, &t, &f, &Room::default());
        assert_eq!(sp.groups.len(), 1);
        assert!(sp.said[0].contains("until `bko-backup setup` is run again"));
    }

    /// A boot file system the system mounts read-only is still listed:
    /// `quiescent` while it stays read-only and unchanged, `live-unchanged`
    /// remounted read-write but unchanged, `live` changed.
    #[test]
    fn read_only_boot_listed() {
        let l = json(&corpus("fedora44-arm64").compact().replace(
            r#""super_options":"rw,seclabel,inode64,logbufs=8,logbsize=32k,noquota""#,
            r#""super_options":"ro,seclabel,inode64,logbufs=8,logbsize=32k,noquota""#,
        ))
        .unwrap();
        let t = tree(&l);
        let sp = plan(&l, &t, &facts(&l), &Room::default());
        let none = BTreeSet::new();
        assert_eq!(table(&capture(&sp, None, &none))[1], "/boot xfs quiescent");
        let listed: Vec<&str> = sp.listed().map(|e| e.path.as_str()).collect();
        assert_eq!(listed, ["/boot", "/boot/efi"]);
        let ro: Vec<&str> = sp.system_ro().map(|e| e.path.as_str()).collect();
        assert_eq!(ro, ["/boot"]);
        let un: BTreeSet<String> = ["/boot".to_string(), "/boot/efi".to_string()].into();
        assert_eq!(
            table(&capture(&sp, Some(&un), &none))[1],
            "/boot xfs quiescent"
        );
        let re: BTreeSet<String> = ["/boot".to_string()].into();
        assert_eq!(
            table(&capture(&sp, Some(&un), &re))[1],
            "/boot xfs live-unchanged"
        );
        assert_eq!(
            table(&capture(&sp, Some(&none), &none))[1],
            "/boot xfs live"
        );
        // A large read-only one (not listed): live once remounted.
        let l = json(&corpus("debian13-4kn").compact().replacen(
            r#""super_options":"rw"#,
            r#""super_options":"ro"#,
            1,
        ))
        .unwrap();
        let sp = plan(&l, &tree(&l), &Facts::default(), &Room::default());
        assert_eq!(sp.entries[0].read, Read::Quiescent, "{:?}", sp.entries[0]);
        assert_eq!(sp.entries[0].listed, Listed::No);
        let re: BTreeSet<String> = ["/".to_string()].into();
        assert_eq!(
            table(&capture(&sp, Some(&none), &none))[0],
            "/ ext4 quiescent"
        );
        assert_eq!(table(&capture(&sp, Some(&none), &re))[0], "/ ext4 live");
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
        let l = json(
            r#"{"storage": {
                "disks": [{"name": "vda", "partitions": [{"name": "vda2", "path": "/dev/vda2", "content": {"type": "btrfs", "uuid": "ab000000-0000-4000-8000-000000000003", "usage": "filesystem"}, "mounted_at": ["/"]}]}],
                "btrfs": [{"uuid": "ab000000-0000-4000-8000-000000000003", "devices": ["vda2"],
                    "subvolumes": [{"id": 256, "path": "<FS_TREE>/@"}, {"id": 257, "path": "<FS_TREE>/@/var"}]}],
                "mounts": [{"target": "/", "device": "vda2", "root": "/@", "super_options": "rw,subvolid=256,subvol=/@", "size_bytes": 100000000000}]}}"#,
        )
        .unwrap();
        let t = Plan {
            entries: vec![Entry {
                path: "/".into(),
                fstype: "btrfs".into(),
                source: "/dev/vda2".into(),
                device: Some("vda2".into()),
                subvol: Some("/@".into()),
                origin: Origin::Live { from: "/".into() },
            }],
            said: Vec::new(),
        };
        let mut f = Facts::default();
        f.btrfs.insert(
            "ab000000-0000-4000-8000-000000000003".into(),
            btrfs::Facts {
                usage: Some(btrfs::Usage {
                    size: 100,
                    unallocated: 90,
                    data_free: 0,
                }),
                carriers: Some(Vec::new()),
                held: None,
            },
        );
        let sp = plan(&l, &t, &f, &Room::default());
        assert_eq!(sp.groups.len(), 1, "{:?}", sp.said);
        assert!(sp.live_scopes().is_empty() && sp.package_paths().is_empty());
        f.swap_files = vec!["/var/swap/swapfile".into()];
        let sp = plan(&l, &t, &f, &Room::default());
        assert_eq!(sp.groups.len(), 1, "{:?}", sp.said);
        assert_eq!(
            table(&capture(&sp, None, &BTreeSet::new())),
            ["/ btrfs snapshot", "/var btrfs live"]
        );
        assert_eq!(
            sp.live_scopes().into_iter().collect::<Vec<_>>(),
            [shape::btrfs_scope("ab000000-0000-4000-8000-000000000003")]
        );
        let pk = sp.package_paths();
        assert!(pk.contains(&"/var/lib/dpkg/status".to_string()), "{pk:?}");
        assert!(!pk.contains(&"/usr/lib/sysimage/rpm".to_string()), "{pk:?}");
    }

    /// A mount a snapshot's would read differently: an LVM entry read
    /// live, said (an `SELinux` context, `noacl`, an idmapped mount, ext4's
    /// fscrypt); a legacy ZFS dataset only for its context and mapping.
    #[test]
    #[allow(clippy::too_many_lines, reason = "each option in turn")]
    fn mounts_a_snapshot_reads_differently() {
        let base = corpus("gentoo").compact();
        let lvs = "  vg0|root|10737418240|linear||-wi-ao----|||4194304|400\n\
                   \x20 vg0|home|3221225472|linear||-wi-ao----|||4194304|400\n";
        let mut f = Facts::default();
        (f.lvm.vgs, f.lvm.lvs) = lvm::parse_lvs(lvs);
        let sp = |text: &str| {
            let l = json(text).unwrap();
            plan(&l, &tree(&l), &f, &Room::default())
        };
        assert_eq!(sp(&base).groups.len(), 1);
        for (opts, why) in [
            (
                "rw,noatime,context=system_u:object_r:container_file_t:s0",
                "the SELinux option context=system_u:object_r:container_file_t:s0",
            ),
            ("rw,noatime,idmapped", "is idmapped"),
            ("rw,noatime,noacl", "has noacl"),
        ] {
            let p = sp(&base.replacen(
                r#""options":"rw,noatime""#,
                &format!(r#""options":"{opts}""#),
                1,
            ));
            assert!(
                p.said
                    .iter()
                    .any(|s| s.starts_with("LVM vg0/root (/): read live: its mount")
                        && s.contains(why)),
                "{opts}: {:?}",
                p.said
            );
            assert_eq!(p.groups.len(), 1, "/home still snapshotted");
        }
        // A bind of a directory of it: live, for the tree to refuse.
        let mut l = json(&base).unwrap();
        assert_eq!(lvm_candidates(&l, &tree(&l).entries).len(), 2);
        let mounts = l
            .at_mut(&["storage", "mounts"])
            .and_then(Value::as_array_mut);
        for m in mounts.unwrap() {
            if m.get_str("target") == Some("/home") {
                m.put("root", "/u");
            }
        }
        assert_eq!(lvm_candidates(&l, &tree(&l).entries).len(), 1);
        let p = sp(&base.replacen(r#""has_journal","#, r#""has_journal","encrypt","#, 1));
        assert!(
            p.said.iter().any(|s| s.contains("fscrypt encryption")),
            "{:?}",
            p.said
        );
        // ZFS: a legacy dataset's context option, not a property-driven
        // dataset's noacl.
        let l = corpus("void-zbm-enc");
        let t = tree(&l);
        let root = t.entries[0].clone();
        let Origin::Live { from } = &root.origin else {
            panic!("{root:?}")
        };
        assert_eq!(zfs_differs(&l, &root, from), None);
        assert_eq!(view_differs(&l, &root, from, false), None);
    }

    #[test]
    fn views_applied() {
        let l = corpus("leap16");
        let t = tree(&l);
        let mut taken = Taken::default();
        let v = |n: u32| View {
            at: format!("/run/bko-backup/snap/{n}"),
            root: format!("/.bko-backup-snap/20261221-101500/{n}"),
            snapshot: true,
            unmounted: false,
        };
        taken.entries.insert("/".into(), v(266));
        taken.entries.insert("/home".into(), v(264));
        taken.nested.push(("/.snapshots/1/snapshot".into(), v(266)));
        let a = apply(&t, &taken);
        assert_eq!(a.entries.len(), t.entries.len() + 1);
        assert_eq!(a.entries[0].path, "/");
        assert!(matches!(&a.entries[0].origin, Origin::View(x) if x.root.ends_with("/266")));
        let n = a
            .entries
            .iter()
            .position(|e| e.path == "/.snapshots/1/snapshot")
            .unwrap();
        let p = a
            .entries
            .iter()
            .position(|e| e.path == "/.snapshots")
            .unwrap();
        assert!(p < n);
        assert!(matches!(&a.entries[n].origin, Origin::Nested(_)));
        assert_eq!(a.entries[n].source, "/dev/vda2");
        // The ESP stays live.
        assert!(
            a.entries
                .iter()
                .any(|e| e.path == "/boot/efi" && matches!(e.origin, Origin::Live { .. }))
        );
    }

    #[test]
    fn boot_file_systems() {
        let l = json(r#"{"boot": {"esps": [{"device": "vda1", "mounted_at": "/boot/firmware"}]}}"#)
            .unwrap();
        assert!(is_boot(&l, "/boot") && is_boot(&l, "/efi") && is_boot(&l, "/boot/efi"));
        assert!(is_boot(&l, "/boot/firmware"));
        assert!(!is_boot(&l, "/srv"));
    }
}
