//! btrfs snapshots (docs/design/bko-backup.md, "Consistency model"): which
//! subvolumes a run snapshots, listed from the dump and the machine's facts
//! before anything is made.  Pure; `btrfs_live.rs` makes them.
//!
//! - Every subvolume reachable in the tree is snapshotted, read-only ones
//!   included (snapper's: a cleanup could delete one mid-read): each
//!   entry's own subvolume, and each nested one under it that no deeper
//!   entry covers (a snapshot shows a nested subvolume as an empty
//!   directory, so its own snapshot is bound at its path).  One snapshot
//!   per subvolume, however many places it is reached at (openSUSE's root
//!   is both `/` and `/.snapshots/1/snapshot`).
//! - Read live instead, the file system whole, said: over `SUBVOLS_MAX`
//!   subvolumes to snapshot (Docker's btrfs driver); its UUID on a device
//!   that isn't its own (an LVM snapshot, a device copy: two btrfs with one
//!   UUID); less room than the margin (unallocated plus free data space
//!   under `btrfs_free_pct` of the file system, open question 17); its
//!   room or its devices unknown.
//! - A subvolume holding an active swap file (btrfs refuses to snapshot
//!   it) is read live, and what is under it with it: an entry from its
//!   live mount, a nested one from a view of the live subvolume.  Load
//!   remakes the swap file.
//! - A top-level source (subvolid 5: root installed there, a btrfs `/home`
//!   mounted without `subvol=`) is named, so the maker can put its root
//!   directory's times from before the run's `mkdir` on its snapshot.

use crate::tree::{Entry, Origin, components};
use bko_holt::json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The most subvolumes of one file system a run snapshots.
pub const SUBVOLS_MAX: usize = 1000;
/// The top level's subvolume ID.
pub const TOP_ID: u64 = 5;

/// One subvolume, as the dump lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subvol {
    pub id: u64,
    /// From the top level, without a leading `/`; empty for the top level.
    pub path: String,
}

/// One btrfs file system of the layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fs {
    pub uuid: String,
    /// Its devices' kernel names.
    pub devices: Vec<String>,
    /// Its subvolumes, the top level among them.
    pub subvols: Vec<Subvol>,
}

/// A subvolume path from the dump (`<FS_TREE>/@/home`, `/@/home`, `@/home`)
/// without its prefix and slashes (`@/home`; the top level is empty).
pub fn norm(p: &str) -> String {
    p.strip_prefix("<FS_TREE>")
        .unwrap_or(p)
        .trim_matches('/')
        .to_string()
}

/// Whether P (a normalized subvolume path) is under the run's own folder.
pub fn ours(p: &str) -> bool {
    p == crate::sweep::BTRFS_DIR || p.starts_with(&format!("{}/", crate::sweep::BTRFS_DIR))
}

/// The layout's btrfs file systems.
pub fn filesystems(layout: &Value) -> Vec<Fs> {
    // autoreviewed: original kept
    layout
        .arr_at(&["storage", "btrfs"])
        .iter()
        .filter_map(|f| {
            let uuid = f.get_str("uuid")?.to_ascii_lowercase();
            let devices = f
                .arr_at(&["devices"])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let mut subvols = vec![Subvol {
                id: TOP_ID,
                path: String::new(),
            }];
            for s in f.arr_at(&["subvolumes"]) {
                if let (Some(id), Some(p)) =
                    (s.get("id").and_then(Value::as_u64), s.get_str("path"))
                {
                    if id != TOP_ID {
                        subvols.push(Subvol { id, path: norm(p) });
                    }
                }
            }
            Some(Fs {
                uuid,
                devices,
                subvols,
            })
        })
        .collect()
}

/// A btrfs's room: its devices' size, what is unallocated on them, and
/// the free space in its data chunks, all in raw bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub size: u64,
    pub unallocated: u64,
    pub data_free: u64,
}

/// What the machine tells of one btrfs (by UUID).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// None: it couldn't be read.
    pub usage: Option<Usage>,
    /// Every block device (kernel name) that carries its UUID; None: they
    /// couldn't be probed.
    pub carriers: Option<Vec<String>>,
    /// Why the run's folder can't be made safely at its top level (the
    /// sweep found its root open to other users, or a `.bko-backup-snap`
    /// there that isn't a run's): read live, said.
    pub held: Option<String>,
}

/// Whether U leaves at least PCT percent of the file system free
/// (unallocated plus free data space).
pub fn room_ok(u: &Usage, pct: u64) -> bool {
    let free = u128::from(u.unallocated) + u128::from(u.data_free);
    free * 100 >= u128::from(u.size) * u128::from(pct)
}

/// One place in the tree a subvolume is bound at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    /// Its path in the tree.
    pub path: String,
    pub id: u64,
    /// The subvolume's path from the top level.
    pub subvol: String,
    /// An entry's own subvolume (else a nested one).
    pub entry: bool,
    /// Read from its snapshot (else live: it holds a swap file).
    pub snapshot: bool,
}

/// One btrfs's snapshots, listed before anything is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsPlan {
    pub uuid: String,
    /// The device its top level is mounted from.
    pub device: String,
    /// The subvolumes to snapshot, each once.
    pub snapshots: Vec<Subvol>,
    /// Every bind, parents first.
    pub binds: Vec<Bind>,
    /// The tree entries on it.
    pub entries: Vec<String>,
    /// The entries that are its top level (subvolid 5) and snapshotted.
    pub top_sources: Vec<String>,
    /// Said in the run's result: what is read live and why.
    pub said: Vec<String>,
}

impl FsPlan {
    /// The subvolumes read live (a swap file), which views of their live
    /// subvolume show.
    pub fn live(&self) -> Vec<&Bind> {
        self.binds
            .iter()
            .filter(|b| !b.snapshot && !b.entry)
            .collect()
    }

    /// Whether the entry at PATH is read from its snapshot.
    pub fn snapshots_entry(&self, path: &str) -> bool {
        self.binds
            .iter()
            .any(|b| b.entry && b.path == path && b.snapshot)
    }
}

/// What a btrfs comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Snapshot(FsPlan),
    /// The whole file system read live: its entries, why.
    Live {
        uuid: Option<String>,
        entries: Vec<String>,
        why: String,
    },
}

/// Whether P is Q or under it (paths, component-wise).
pub fn under(p: &str, q: &str) -> bool {
    let (p, q) = (components(p), components(q));
    p.len() >= q.len() && p[..q.len()] == q[..]
}

/// The tree path of REL under PATH.
fn join(path: &str, rel: &str) -> String {
    if path == "/" {
        format!("/{rel}")
    } else {
        format!("{path}/{rel}")
    }
}

/// The layout's mount at TARGET: its device's kernel name, its root and
/// its `subvol=`.
fn mount_of<'a>(layout: &'a Value, target: &str) -> Option<&'a Value> {
    layout
        .arr_at(&["storage", "mounts"])
        .iter()
        .rev()
        .find(|m| m.get_str("target") == Some(target))
}

/// The entry's subvolume (normalized): the dump's `subvol`, else its
/// mount's root.  Err when its mount shows a directory of a subvolume, not
/// the subvolume's own root (the tree refuses it: not snapshotted).
fn entry_subvol(layout: &Value, e: &Entry, from: &str) -> Result<Option<String>, String> {
    // autoreviewed: original kept
    let m = mount_of(layout, from);
    let root = m.and_then(|m| m.get_str("root")).map(norm);
    let sub = e.subvol.as_deref().map(norm).or_else(|| {
        m.and_then(|m| m.get_str("super_options"))
            .and_then(|o| o.split(',').find_map(|x| x.strip_prefix("subvol=")))
            .map(norm)
    });
    match (sub, root) {
        (Some(s), Some(r)) if s != r => Err(format!(
            "its mount shows /{r} of subvolume /{s}, not the subvolume's root"
        )),
        (Some(s), _) | (None, Some(s)) => Ok(Some(s)),
        (None, None) => Ok(None),
    }
}

/// Each btrfs of ENTRIES (the tree's, parents first) planned: snapshotted,
/// or read live and why.  FACTS by UUID; SWAPS the active swap files'
/// paths (`/proc/swaps`); PCT the room margin.
#[allow(
    clippy::too_many_lines,
    reason = "each rule of the Consistency model's btrfs, in order"
)]
pub fn plan(
    layout: &Value,
    entries: &[Entry],
    facts: &BTreeMap<String, Facts>,
    swaps: &[String],
    pct: u64,
) -> Vec<Decision> {
    // autoreviewed: original kept
    let fss = filesystems(layout);
    let devs = crate::tree::coverage::devices(layout);
    let mut groups: BTreeMap<String, Vec<(&Entry, u64, String)>> = BTreeMap::new();
    // Entries whose subvolume the dump doesn't say, by their file system:
    // each could be its top level (where the run makes its folder).
    let mut unknown: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut out = Vec::new();
    for e in entries.iter().filter(|e| e.fstype == "btrfs") {
        let Origin::Live { from } = &e.origin else {
            continue;
        };
        // A file system mounted read-only whole (its superblock's
        // options): nothing writes it, quiescent (snap.rs).
        if mount_of(layout, from)
            .and_then(|m| m.get_str("super_options"))
            .is_some_and(|o| o.split(',').next() == Some("ro"))
        {
            continue;
        }
        let live = |why: String| Decision::Live {
            uuid: None,
            entries: vec![e.path.clone()],
            why,
        };
        let dev = e.device.clone().or_else(|| {
            mount_of(layout, from)
                .and_then(|m| m.get_str("device"))
                .map(str::to_string)
        });
        let Some(fs) = dev
            .as_ref()
            .and_then(|d| fss.iter().find(|f| f.devices.contains(d)))
        else {
            out.push(live(
                "its file system isn't in the dump's btrfs list".into(),
            ));
            continue;
        };
        let sub = match entry_subvol(layout, e, from) {
            Ok(Some(s)) => s,
            Ok(None) => {
                unknown
                    .entry(fs.uuid.clone())
                    .or_default()
                    .push(e.path.clone());
                continue;
            }
            Err(why) => {
                out.push(live(why));
                continue;
            }
        };
        let Some(s) = fs.subvols.iter().find(|s| s.path == sub) else {
            out.push(live(format!(
                "its subvolume {sub} isn't in the dump's subvolume list"
            )));
            continue;
        };
        groups
            .entry(fs.uuid.clone())
            .or_default()
            .push((e, s.id, s.path.clone()));
    }
    for (uuid, es) in groups {
        let Some(fs) = fss.iter().find(|f| f.uuid == uuid) else {
            continue;
        };
        let loose = unknown.remove(&uuid).unwrap_or_default();
        let mut paths: Vec<String> = es.iter().map(|(e, _, _)| e.path.clone()).collect();
        paths.extend(loose.iter().cloned());
        let live = |why: String| Decision::Live {
            uuid: Some(uuid.clone()),
            entries: paths.clone(),
            why,
        };
        // An entry that could be the top level, read live: the run's
        // folder there would show in it and change its root's times.
        if !loose.is_empty() {
            out.push(live(format!(
                "the dump doesn't say which subvolume {} is: it could be the top level, where the run's snapshot folder would be made while it is read live",
                loose.join(", ")
            )));
            continue;
        }
        let f = facts.get(&uuid).cloned().unwrap_or_default();
        if let Some(why) = &f.held {
            out.push(live(why.clone()));
            continue;
        }
        // Every place a subvolume is reached at.
        let mut binds: Vec<Bind> = Vec::new();
        for (e, id, sub) in &es {
            binds.push(Bind {
                path: e.path.clone(),
                id: *id,
                subvol: sub.clone(),
                entry: true,
                snapshot: true,
            });
            for v in &fs.subvols {
                if v.id == *id || v.id == TOP_ID || ours(&v.path) {
                    continue;
                }
                let rel = if sub.is_empty() {
                    v.path.as_str()
                } else if let Some(r) = v.path.strip_prefix(&format!("{sub}/")) {
                    r
                } else {
                    continue;
                };
                let tp = join(&e.path, rel);
                // A deeper entry's mount covers it there.
                let covered = entries
                    .iter()
                    .any(|f| f.path != e.path && under(&f.path, &e.path) && under(&tp, &f.path));
                if !covered {
                    binds.push(Bind {
                        path: tp,
                        id: v.id,
                        subvol: v.path.clone(),
                        entry: false,
                        snapshot: true,
                    });
                }
            }
        }
        // An active swap file's subvolume, and what is under it, read live.
        let mut said = Vec::new();
        for sw in swaps {
            let holder = entries
                .iter()
                .filter(|f| under(sw, &f.path))
                .max_by_key(|f| components(&f.path).len());
            if !holder.is_some_and(|h| paths.contains(&h.path)) {
                continue;
            }
            let Some(b) = binds
                .iter()
                .filter(|b| under(sw, &b.path))
                .max_by_key(|b| components(&b.path).len())
                .cloned()
            else {
                continue;
            };
            if !b.snapshot {
                continue;
            }
            said.push(format!(
                "{} (btrfs subvolume {}) holds the active swap file {sw}, which btrfs can't snapshot: read live{}",
                b.path,
                if b.subvol.is_empty() {
                    "<top level>"
                } else {
                    &b.subvol
                },
                if b.entry {
                    ""
                } else {
                    " (a nested subvolume)"
                }
            ));
            // Wherever else that subvolume is reached too (btrfs refuses
            // its snapshot whichever bind asks for it).
            let at: Vec<String> = binds
                .iter()
                .filter(|x| x.id == b.id)
                .map(|x| x.path.clone())
                .collect();
            binds.retain(|x| at.contains(&x.path) || !at.iter().any(|p| under(&x.path, p)));
            for x in &mut binds {
                if x.id == b.id {
                    x.snapshot = false;
                }
            }
        }
        // The top level read live (its swap file) while other subvolumes
        // are snapshotted: the run's folder would be made in it during its
        // read (in the backup, its root's times changed).  Read whole.
        if let Some(t) = binds
            .iter()
            .find(|b| b.entry && b.id == TOP_ID && !b.snapshot)
        {
            out.push(live(format!(
                "its top level ({}) holds an active swap file, which btrfs can't snapshot, and is read live: the run's snapshot folder would be made in it",
                t.path
            )));
            continue;
        }
        // The run's folder in the top level's snapshot is left out by a
        // glob, and none can name it there (rustic/argv.rs).
        if let Some(t) = binds
            .iter()
            .find(|b| b.entry && b.id == TOP_ID && b.path.chars().any(char::is_control))
        {
            out.push(live(format!(
                "its top level is mounted at {:?}, a path with a control character in it: the run's snapshot folder there couldn't be left out",
                t.path
            )));
            continue;
        }
        binds.sort_by(|a, b| components(&a.path).cmp(&components(&b.path)));
        let mut ids = BTreeSet::new();
        let snapshots: Vec<Subvol> = binds
            .iter()
            .filter(|b| b.snapshot && ids.insert(b.id))
            .map(|b| Subvol {
                id: b.id,
                path: b.subvol.clone(),
            })
            .collect();
        if snapshots.len() > SUBVOLS_MAX {
            out.push(live(format!(
                "{} subvolumes to snapshot (more than {SUBVOLS_MAX}, as Docker's btrfs driver makes)",
                snapshots.len()
            )));
            continue;
        }
        let mut copies: BTreeSet<String> = devs
            .iter()
            .filter(|d| {
                d.fstype.as_deref() == Some("btrfs")
                    && d.uuid
                        .as_deref()
                        .is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
                    && !fs.devices.contains(&d.name)
            })
            .map(|d| d.name.clone())
            .collect();
        match &f.carriers {
            None => {
                out.push(live(
                    "the devices that carry its UUID couldn't be probed (blkid), so a copy (an LVM snapshot, a cloned disk) can't be ruled out".into(),
                ));
                continue;
            }
            Some(c) => copies.extend(c.iter().filter(|d| !fs.devices.contains(d)).cloned()),
        }
        if !copies.is_empty() {
            out.push(live(format!(
                "its UUID is also on {} (an LVM snapshot or a copy of the device): a btrfs whose UUID two devices carry isn't snapshotted",
                copies.into_iter().collect::<Vec<_>>().join(", ")
            )));
            continue;
        }
        match &f.usage {
            None => {
                out.push(live("its free space couldn't be read".into()));
                continue;
            }
            Some(u) if !room_ok(u, pct) => {
                out.push(live(format!(
                    "less than {pct}% of it is free ({} of {} bytes unallocated or free in data chunks): a snapshot would pin space the running system may need (open question 17)",
                    u.unallocated.saturating_add(u.data_free),
                    u.size
                )));
                continue;
            }
            Some(_) => {}
        }
        if snapshots.is_empty() {
            out.push(live(
                "every subvolume it has in the tree holds an active swap file".into(),
            ));
            continue;
        }
        let device = es
            .iter()
            .find(|(e, _, _)| {
                binds
                    .iter()
                    .any(|b| b.entry && b.path == e.path && b.snapshot)
            })
            .map_or_else(|| es[0].0.source.clone(), |(e, _, _)| e.source.clone());
        let top_sources = binds
            .iter()
            .filter(|b| b.entry && b.snapshot && b.id == TOP_ID)
            .map(|b| b.path.clone())
            .collect();
        out.push(Decision::Snapshot(FsPlan {
            uuid,
            device,
            snapshots,
            binds,
            entries: paths,
            top_sources,
            said,
        }));
    }
    // An unknown subvolume on a file system nothing else of the tree is
    // snapshotted on: that entry alone, live.
    for (uuid, paths) in unknown {
        out.push(Decision::Live {
            uuid: Some(uuid),
            entries: paths,
            why: "the dump doesn't say which subvolume it is".into(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::sources;
    use bko_holt::json::parse as json;

    const UUID: &str = "ab000000-0000-4000-8000-000000000001";

    /// What `plan` is asked: each test changes the part it is about.
    struct Machine {
        layout: Value,
        entries: Vec<Entry>,
        facts: BTreeMap<String, Facts>,
    }

    impl Machine {
        /// One btrfs on vda2 with SUBVOLS (ID, path) beside its top level,
        /// and SOURCES (path in the tree, subvolume) mounted from it.
        fn new(subvols: &[(u64, &str)], sources: &[(&str, &str)]) -> Self {
            // autorewritten
            let list = |all: Vec<String>| all.join(", ");
            let subvols = list(
                subvols
                    .iter()
                    .map(|(id, p)| format!(r#"{{"id": {id}, "path": "<FS_TREE>/{p}"}}"#))
                    .collect(),
            );
            let mounts = list(
                sources
                    .iter()
                    .map(|(p, s)| format!(r#"{{"target": {p:?}, "device": "vda2", "root": "/{s}", "super_options": "rw,subvolid=1,subvol=/{s}"}}"#))
                    .collect(),
            );
            let sources = list(
                sources
                    .iter()
                    .map(|(p, s)| format!(r#"{{"path": {p:?}, "from": {p:?}, "device": "vda2", "fstype": "btrfs", "source": "/dev/vda2", "subvol": "/{s}"}}"#))
                    .collect(),
            );
            Self::of(&format!(
                r#"{{"storage": {{
                    "disks": [{{"name": "vda", "partitions": [{{"name": "vda2", "path": "/dev/vda2", "content": {{"type": "btrfs", "uuid": "{UUID}", "usage": "filesystem"}}, "mounted_at": ["/"]}}]}}],
                    "btrfs": [{{"uuid": "{}", "devices": ["vda2"], "subvolumes": [{subvols}]}}],
                    "mounts": [{mounts}],
                    "backup_sources": [{sources}]}}}}"#,
                UUID.to_uppercase()
            ))
        }

        fn corpus(name: &str) -> Self {
            let dir = env!("CARGO_MANIFEST_DIR");
            let dump = format!("{dir}/../holt/tests/corpus/{name}/src.json");
            Self::of(&std::fs::read_to_string(dump).unwrap())
        }

        /// The dump's sources as entries (`sources::select`: the plan's
        /// coverage checks aren't what is tested here), and nothing wrong
        /// with any btrfs.
        fn of(dump: &str) -> Self {
            // autorewritten
            let layout = json(dump).unwrap();
            let sources = sources::parse(&layout).unwrap();
            let mut refused = crate::tree::Refusals::default();
            let (entries, _) =
                sources::select(&sources, &sources::layout_pools(&layout), &mut refused);
            assert!(refused.list.is_empty(), "{:?}", refused.list);
            let facts = filesystems(&layout)
                .into_iter()
                .map(|fs| (fs.uuid, fine()))
                .collect();
            Machine {
                layout,
                entries,
                facts,
            }
        }

        /// The dump with NEW for OLD in its text; the entries stay.
        fn edit(&mut self, old: &str, new: &str) {
            let text = self.layout.compact();
            assert!(text.contains(old), "{old} isn't in {text}");
            self.layout = json(&text.replace(old, new)).unwrap();
        }

        fn facts(&mut self) -> &mut Facts {
            self.facts.get_mut(UUID).unwrap()
        }

        fn plan(&self, swaps: &[&str]) -> Vec<Decision> {
            let swaps: Vec<String> = swaps.iter().map(ToString::to_string).collect();
            plan(&self.layout, &self.entries, &self.facts, &swaps, 10)
        }

        /// What the one btrfs comes to.
        fn only(&self, swaps: &[&str]) -> Decision {
            let mut found = self.plan(swaps);
            assert_eq!(found.len(), 1, "{found:?}");
            found.remove(0)
        }

        /// Its plan, when it is snapshotted.
        fn snapshot(&self, swaps: &[&str]) -> FsPlan {
            match self.only(swaps) {
                Decision::Snapshot(p) => p,
                live @ Decision::Live { .. } => panic!("{live:?}"),
            }
        }

        /// Why it is read live, with all of its entries.
        fn why(&self, swaps: &[&str]) -> String {
            // autorewritten
            match self.only(swaps) {
                Decision::Live { uuid, entries, why } => {
                    assert_eq!(uuid.as_deref(), Some(UUID));
                    let all: Vec<&str> = self.entries.iter().map(|e| e.path.as_str()).collect();
                    assert_eq!(entries, all);
                    why
                }
                made @ Decision::Snapshot(_) => panic!("{made:?}"),
            }
        }
    }

    /// Room enough, no copy, nothing held.
    fn fine() -> Facts {
        // autorewritten
        Facts {
            usage: Some(Usage {
                size: 100,
                unallocated: 50,
                data_free: 5,
            }),
            carriers: Some(Vec::new()),
            held: None,
        }
    }

    /// A mounted file system of the tree, on DEVICE.
    fn entry(path: &str, fstype: &str, device: &str) -> Entry {
        Entry {
            path: path.into(),
            fstype: fstype.into(),
            source: format!("/dev/{device}"),
            device: Some(device.into()),
            subvol: None,
            origin: Origin::Live { from: path.into() },
        }
    }

    /// Entry E alone read live, before its file system is known.
    fn refused(e: &str, why: &str) -> Decision {
        Decision::Live {
            uuid: None,
            entries: vec![e.into()],
            why: why.into(),
        }
    }

    fn shown(p: &FsPlan) -> Vec<String> {
        // autorewritten
        p.binds
            .iter()
            .map(|b| {
                format!(
                    "{} {} {}{}",
                    b.path,
                    b.id,
                    if b.entry { "entry" } else { "nested" },
                    if b.snapshot { "" } else { " live" }
                )
            })
            .collect()
    }

    fn ids(p: &FsPlan) -> Vec<u64> {
        p.snapshots.iter().map(|s| s.id).collect()
    }

    #[test]
    fn paths() {
        // autorewritten
        for (p, normal) in [
            ("<FS_TREE>/@/home", "@/home"),
            ("/@/home/", "@/home"),
            ("//@//home//", "@//home"),
            ("/", ""),
            ("<FS_TREE>", ""),
            ("<FS_TREE>@", "@"),
            ("/<FS_TREE>/x", "<FS_TREE>/x"),
            ("<FS_TREE><FS_TREE>/x", "<FS_TREE>/x"),
        ] {
            assert_eq!(norm(p), normal, "{p}");
        }
        assert!(ours(".bko-backup-snap") && ours(".bko-backup-snap/20261221-101500/5"));
        assert!(!ours(".bko-backup-snapx") && !ours("@/.bko-backup-snap"));
        assert!(!ours("/.bko-backup-snap") && !ours(""));
        assert!(under("/a/b", "/a") && under("/a", "/a") && under("/x", "/"));
        assert!(under("//a/", "/a") && under("/a", "/a/") && under("/x", ""));
        assert!(!under("/ab", "/a") && !under("/a", "/a/b") && !under("/a/../b", "/b"));
        assert_eq!(join("/", "a/b"), "/a/b");
        assert_eq!(join("/home", "u"), "/home/u");
    }

    #[test]
    fn room_margin() {
        // autorewritten
        let ok = |size, unallocated, data_free, pct| {
            let u = Usage {
                size,
                unallocated,
                data_free,
            };
            room_ok(&u, pct)
        };
        assert!(ok(1000, 60, 40, 10));
        assert!(!ok(1000, 60, 39, 10));
        assert!(ok(1000, 0, 0, 0));
        assert!(ok(0, 0, 0, 10));
        // Nothing overflows.
        assert!(ok(u64::MAX, u64::MAX, u64::MAX, 99));
        assert!(!ok(u64::MAX, u64::MAX, u64::MAX, u64::MAX));
    }

    /// What `filesystems` takes from the dump, and what it passes over.
    #[test]
    fn dumped_filesystems() {
        // autorewritten
        let l = json(
            r#"{"storage": {"btrfs": [
                {"uuid": "AB01", "devices": ["vda2", 7, "vdb"], "subvolumes": [
                    {"id": 5, "path": "<FS_TREE>/odd"},
                    {"id": 257, "path": "<FS_TREE>/@/home"},
                    {"id": 256, "path": "/@"},
                    {"id": 257, "path": "again"},
                    {"id": 0, "path": ""},
                    {"id": -1, "path": "a"}, {"id": "258", "path": "b"}, {"id": 259.0, "path": "c"},
                    {"id": 260}, {"path": "d"}, {"id": 261, "path": 3}]},
                {"devices": ["vdc"]},
                {"uuid": 3},
                {"uuid": ""}]}}"#,
        )
        .unwrap();
        let fss = filesystems(&l);
        let uuids: Vec<&str> = fss.iter().map(|f| f.uuid.as_str()).collect();
        assert_eq!(uuids, ["ab01", ""]);
        assert_eq!(fss[0].devices, ["vda2", "vdb"]);
        let subvols = |f: &Fs| -> Vec<(u64, String)> {
            f.subvols.iter().map(|s| (s.id, s.path.clone())).collect()
        };
        assert_eq!(
            subvols(&fss[0]),
            [
                (5, ""),
                (257, "@/home"),
                (256, "@"),
                (257, "again"),
                (0, "")
            ]
            .map(|(id, p)| (id, p.to_string()))
        );
        assert_eq!(subvols(&fss[1]), [(TOP_ID, String::new())]);
        assert!(filesystems(&Value::Null).is_empty());
    }

    /// openSUSE (leap16): every subvolume mounted, snapper's root both at
    /// / and at /.snapshots/1/snapshot (one snapshot, bound twice).
    #[test]
    fn leap16() {
        // autorewritten
        let p = Machine::corpus("leap16").snapshot(&[]);
        let s = shown(&p);
        for bind in [
            "/ 266 entry",
            "/.snapshots/1/snapshot 266 nested",
            "/home 264 entry",
        ] {
            assert!(s.iter().any(|b| b == bind), "{bind}: {s:?}");
        }
        // Mounted at their own paths: no nested bind under / for them.
        assert!(
            !s.iter()
                .any(|b| b.starts_with("/home ") && b.contains("nested"))
        );
        // Each subvolume once; @ (256) is reached by no entry.
        let ids = ids(&p);
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
        assert!(!ids.contains(&256) && ids.contains(&266) && ids.contains(&265));
        assert!(p.top_sources.is_empty());
        assert_eq!(p.device, "/dev/vda2");
        // Parents first.
        assert!(p.binds.is_sorted_by_key(|b| components(&b.path)));
    }

    /// Fedora: root and home subvolumes mounted, nothing nested.
    #[test]
    fn fedora44() {
        let p = Machine::corpus("fedora44-arm64").snapshot(&[]);
        assert_eq!(p.entries, ["/"]);
        assert_eq!(shown(&p), ["/ 256 entry", "/var/lib/portables 257 nested"]);
        assert!(p.top_sources.is_empty());
    }

    /// Root installed at subvolid 5: a top-level source; every other
    /// subvolume nested, the run's own left out.
    #[test]
    fn root_at_the_top_level() {
        // autorewritten
        let subvols = [
            (256, "home"),
            (257, "var/lib/machines"),
            (258, "home/u/c"),
            (259, ".bko-backup-snap/20261221-000000/5"),
        ];
        let p = Machine::new(&subvols, &[("/", "")]).snapshot(&[]);
        assert_eq!(p.uuid, UUID);
        assert_eq!(
            shown(&p),
            [
                "/ 5 entry",
                "/home 256 nested",
                "/home/u/c 258 nested",
                "/var/lib/machines 257 nested"
            ]
        );
        assert_eq!(p.top_sources, ["/"]);
        assert_eq!(ids(&p), [5, 256, 258, 257]);
        assert!(p.said.is_empty() && p.live().is_empty());
        // A nested one's path isn't an entry's.
        assert!(p.snapshots_entry("/") && !p.snapshots_entry("/home"));
        // /home mounted from its own subvolume: no nested bind there, and
        // what is under it is reached through it.
        let p = Machine::new(&subvols, &[("/", ""), ("/home", "home")]).snapshot(&[]);
        assert_eq!(
            shown(&p),
            [
                "/ 5 entry",
                "/home 256 entry",
                "/home/u/c 258 nested",
                "/var/lib/machines 257 nested"
            ]
        );
        assert_eq!(p.entries, ["/", "/home"]);
    }

    /// Any entry of the tree covers the nested subvolumes under it,
    /// whatever its file system and wherever it comes from.
    #[test]
    fn covered_by_other_mounts() {
        // autorewritten
        let subvols = [
            (256, "@"),
            (257, "@/var/n"),
            (258, "@/opt"),
            (259, "@/optional"),
        ];
        let mut m = Machine::new(&subvols, &[("/", "@")]);
        let ext4 = entry("/var", "ext4", "vdb1");
        let mut hinted = entry("/opt", "btrfs", "vdc1");
        hinted.origin = Origin::Hint(crate::tree::Hint {
            device: "/dev/vdc1".into(),
            fstype: "btrfs".into(),
            options: "ro".into(),
            command: None,
        });
        m.entries.extend([ext4, hinted]);
        let p = m.snapshot(&[]);
        assert_eq!(shown(&p), ["/ 256 entry", "/optional 259 nested"]);
        assert_eq!(p.entries, ["/"]);
        // A swap file on another file system: nothing changes.
        assert_eq!(m.snapshot(&["/var/swap", "/opt/swap"]), p);
    }

    /// An entry's own subvolume isn't nested in itself, though the dump
    /// lists its ID again further down.
    #[test]
    fn an_id_listed_twice() {
        let subvols = [(256, "@"), (256, "@/x"), (257, "@/n"), (257, "@/o")];
        let p = Machine::new(&subvols, &[("/", "@")]).snapshot(&[]);
        assert_eq!(shown(&p), ["/ 256 entry", "/n 257 nested", "/o 257 nested"]);
        assert_eq!(p.snapshots.len(), 2);
        assert_eq!(p.snapshots[1].path, "@/n");
    }

    /// By components, not by bytes (' ' and '-' are before '/').
    #[test]
    fn parents_first() {
        // autorewritten
        let subvols = [(256, "a-b"), (257, "a b"), (258, "a/x"), (259, "a")];
        let p = Machine::new(&subvols, &[("/", "")]).snapshot(&[]);
        assert_eq!(
            shown(&p),
            [
                "/ 5 entry",
                "/a 259 nested",
                "/a/x 258 nested",
                "/a b 257 nested",
                "/a-b 256 nested"
            ]
        );
    }

    /// The dump's source doesn't say its device or its subvolume: the last
    /// mount at its path does.
    #[test]
    fn told_by_the_mount() {
        // autorewritten
        let mut m = Machine::new(&[(256, "@"), (257, "@old")], &[("/", "@")]);
        m.entries[0].device = None;
        m.entries[0].subvol = None;
        // By `subvol=` and the root, then by either alone.
        assert_eq!(shown(&m.snapshot(&[])), ["/ 256 entry"]);
        for untold in [r#""root":"/@","#, ",subvol=/@"] {
            let mut m = Machine::new(&[(256, "@")], &[("/", "@")]);
            m.entries[0].subvol = None;
            m.edit(untold, "");
            assert_eq!(shown(&m.snapshot(&[])), ["/ 256 entry"], "{untold}");
        }
        // One mounted below it is hidden.
        m.edit(
            r#""mounts":["#,
            r#""mounts":[{"target":"/","device":"vdz9","root":"/@old"},"#,
        );
        assert_eq!(shown(&m.snapshot(&[])), ["/ 256 entry"]);
        // The source's own device goes first, known or not.
        m.entries[0].device = Some("vdz9".into());
        assert_eq!(
            m.plan(&[]),
            [refused(
                "/",
                "its file system isn't in the dump's btrfs list"
            )]
        );
    }

    /// Quiescent, when the superblock is read-only: its options' first word.
    #[test]
    fn read_only_whole() {
        let mut m = Machine::new(&[(256, "@")], &[("/", "@")]);
        m.edit("rw,subvolid=1", "rw,ro");
        assert_eq!(shown(&m.snapshot(&[])), ["/ 256 entry"]);
        m.edit("rw,ro", "ro,rw");
        assert_eq!(m.plan(&[]), []);
        // Before anything else is asked of it.
        m.entries[0].device = Some("vdz9".into());
        assert_eq!(m.plan(&[]), []);
    }

    /// A mount of a directory of a subvolume isn't snapshotted (the tree
    /// refuses it); one whose subvolume the dump doesn't list is read live.
    #[test]
    fn odd_mounts() {
        // autorewritten
        let mut m = Machine::new(&[(256, "home")], &[("/", "")]);
        m.edit(r#""root":"/""#, r#""root":"/home/u""#);
        assert_eq!(
            m.plan(&[]),
            [refused(
                "/",
                "its mount shows /home/u of subvolume /, not the subvolume's root"
            )]
        );
        m.edit(r#""root":"/home/u""#, r#""root":"/gone""#);
        m.entries[0].subvol = Some("/gone".into());
        assert_eq!(
            m.plan(&[]),
            [refused(
                "/",
                "its subvolume gone isn't in the dump's subvolume list"
            )]
        );
        // The device is looked at first.
        m.entries[0].device = Some("vdz9".into());
        assert_eq!(
            m.plan(&[]),
            [refused(
                "/",
                "its file system isn't in the dump's btrfs list"
            )]
        );
    }

    #[test]
    fn swap_files_read_live() {
        // autorewritten
        let subvols = [
            (256, "@"),
            (257, "@/swap"),
            (258, "@/swap/n"),
            (259, "@srv"),
        ];
        let mut m = Machine::new(&subvols, &[("/d", "@"), ("/srv", "@srv")]);
        m.entries[1].source = "/dev/mapper/srv".into();
        let nested = "/d/swap (btrfs subvolume @/swap) holds the active swap file /d/swap/a, which btrfs can't snapshot: read live (a nested subvolume)";
        let entry = "/d (btrfs subvolume @) holds the active swap file /d/b, which btrfs can't snapshot: read live";

        // What is under it goes with it; a second one there says no more.
        let p = m.snapshot(&["/d/swap/a", "/d/swap/c"]);
        assert_eq!(
            shown(&p),
            ["/d 256 entry", "/d/swap 257 nested live", "/srv 259 entry"]
        );
        assert_eq!(ids(&p), [256, 259]);
        assert_eq!(p.live(), [&p.binds[1]]);
        assert_eq!(p.said, [nested]);
        assert_eq!(p.device, "/dev/vda2");

        // An entry's: read from its live mount, so no view of it.
        let p = m.snapshot(&["/d/b", "/d/swap/a"]);
        assert_eq!(shown(&p), ["/d 256 entry live", "/srv 259 entry"]);
        assert!(p.live().is_empty());
        assert!(!p.snapshots_entry("/d") && p.snapshots_entry("/srv"));
        assert_eq!(p.said, [entry]);
        assert_eq!(p.entries, ["/d", "/srv"]);
        // Mounted from the first entry that is snapshotted.
        assert_eq!(p.device, "/dev/mapper/srv");

        // Each file sees what those before it did.
        let after = m.snapshot(&["/d/swap/a", "/d/b"]);
        assert_eq!(after.said, [nested, entry]);
        assert_eq!(after.binds, p.binds);

        // Nothing left, one by one or all under `/`.
        let none = "every subvolume it has in the tree holds an active swap file";
        assert_eq!(m.why(&["/d/b", "/srv/s"]), none);
        let m = Machine::new(&subvols, &[("/", "@"), ("/srv", "@srv")]);
        assert_eq!(m.why(&["/swapfile"]), none);
    }

    /// A live subvolume's mount takes the entries under it along, the top
    /// level too: they are read live, and still listed.
    #[test]
    fn entries_under_a_live_one() {
        // autorewritten
        let subvols = [(256, "@a"), (257, "@b")];
        let m = Machine::new(&subvols, &[("/a", "@a"), ("/a/top", ""), ("/b", "@b")]);
        let p = m.snapshot(&["/a/top/s", "/a/s"]);
        assert_eq!(shown(&p), ["/a 256 entry live", "/b 257 entry"]);
        assert_eq!(p.entries, ["/a", "/a/top", "/b"]);
        assert!(!p.snapshots_entry("/a/top"));
        assert!(p.top_sources.is_empty());
        assert_eq!(
            p.said,
            [
                "/a/top (btrfs subvolume <top level>) holds the active swap file /a/top/s, which btrfs can't snapshot: read live",
                "/a (btrfs subvolume @a) holds the active swap file /a/s, which btrfs can't snapshot: read live"
            ]
        );
    }

    /// The top level is a tree entry read live (its swap file) while `/`
    /// would be snapshotted: the run's folder would be made in the live
    /// `/home` (in the backup, its root's times changed): the file system
    /// is read whole, live.  So too when an entry's subvolume is unknown.
    #[test]
    fn top_level_read_live() {
        // autorewritten
        let subvols = [(256, "@"), (257, "@/var"), (258, "@/var/n")];
        let mut m = Machine::new(&subvols, &[("/", "@"), ("/home", "")]);
        assert_eq!(m.snapshot(&[]).top_sources, ["/home"]);
        assert_eq!(
            m.why(&["/home/swapfile"]),
            "its top level (/home) holds an active swap file, which btrfs can't snapshot, and is read live: the run's snapshot folder would be made in it"
        );
        // A swap file in a nested subvolume of @: reached at /var and at
        // /home/@/var, live at both with what is under it, never
        // snapshotted.
        let p = m.snapshot(&["/var/swap/swapfile"]);
        let live: Vec<&str> = p.live().iter().map(|b| b.path.as_str()).collect();
        assert_eq!(live, ["/home/@/var", "/var"]);
        assert_eq!(p.binds.len(), 5, "{:?}", shown(&p));
        assert_eq!(ids(&p), [256, 5]);

        // /home's subvolume unknown (no subvol, no root): it could be the
        // top level.
        m.entries[1].subvol = None;
        m.edit(
            r#""root":"/","super_options":"rw,subvolid=1,subvol=/""#,
            r#""super_options":"rw""#,
        );
        assert_eq!(
            m.why(&[]),
            "the dump doesn't say which subvolume /home is: it could be the top level, where the run's snapshot folder would be made while it is read live"
        );
        // Alone on its file system: that entry live.
        m.entries.remove(0);
        assert_eq!(m.why(&[]), "the dump doesn't say which subvolume it is");
    }

    /// Mounted where no glob can name the run's folder: the top level only.
    #[test]
    fn control_characters() {
        // autorewritten
        let m = Machine::new(&[(256, "@")], &[("/", "@"), ("/ho\tme", "")]);
        let why = |at: &str| {
            format!(
                "its top level is mounted at {at}, a path with a control character in it: the run's snapshot folder there couldn't be left out"
            )
        };
        assert_eq!(m.why(&[]), why(r#""/ho\tme""#));
        let mut m = Machine::new(&[(256, "@")], &[("/", "@"), ("/home", "")]);
        m.entries[1].path = "/ho\u{85}me".into();
        assert_eq!(m.why(&[]), why(r#""/ho\u{85}me""#));
        let m = Machine::new(&[(256, "@")], &[("/", ""), ("/ho\tme", "@")]);
        assert_eq!(ids(&m.snapshot(&[])), [5, 256]);
    }

    /// Everything wrong at once, then mended one by one: each reason hides
    /// those after it.
    #[test]
    fn reasons_in_order() {
        // autorewritten
        let docker: Vec<(u64, String)> = (0..1000)
            .map(|i| (1000 + i, format!("@/docker/{i}")))
            .collect();
        let mut many = vec![(256, "@"), (257, "@srv")];
        many.extend(docker.iter().map(|(id, p)| (*id, p.as_str())));
        let sources = [("/", "@"), ("/ho\tme", ""), ("/srv", "@srv")];
        let mut m = Machine::new(&many, &sources);
        m.entries[2].subvol = None;
        m.edit(r#""target":"/srv""#, r#""target":"/elsewhere""#);
        *m.facts() = Facts {
            held: Some("its top level's root directory is open to other users".into()),
            ..Facts::default()
        };
        let swap = ["/ho\tme/swapfile"];

        assert!(
            m.why(&swap)
                .starts_with("the dump doesn't say which subvolume /srv is: ")
        );
        m.entries[2].subvol = Some("@srv".into());
        assert_eq!(
            m.why(&swap),
            "its top level's root directory is open to other users"
        );
        m.facts().held = None;
        assert!(
            m.why(&swap)
                .starts_with("its top level (/ho\tme) holds an active swap file")
        );
        assert!(
            m.why(&[])
                .starts_with(r#"its top level is mounted at "/ho\tme""#)
        );
        m.entries[1].path = "/home".into();
        assert_eq!(
            m.why(&[]),
            "1003 subvolumes to snapshot (more than 1000, as Docker's btrfs driver makes)"
        );
        m.layout = Machine::new(&many[..2], &sources).layout;
        assert_eq!(
            m.why(&[]),
            "the devices that carry its UUID couldn't be probed (blkid), so a copy (an LVM snapshot, a cloned disk) can't be ruled out"
        );
        m.facts().carriers = Some(vec!["vda2".into(), "dm-3".into()]);
        assert_eq!(
            m.why(&[]),
            "its UUID is also on dm-3 (an LVM snapshot or a copy of the device): a btrfs whose UUID two devices carry isn't snapshotted"
        );
        m.facts().carriers = Some(vec!["vda2".into()]);
        assert_eq!(m.why(&[]), "its free space couldn't be read");
        // No room is said before that nothing is left to snapshot.
        m.facts().usage = Some(Usage {
            size: 1000,
            unallocated: 50,
            data_free: 49,
        });
        assert_eq!(
            m.why(&[]),
            "less than 10% of it is free (99 of 1000 bytes unallocated or free in data chunks): a snapshot would pin space the running system may need (open question 17)"
        );
        let mut root = Machine::new(&[(256, "@")], &[("/", "@")]);
        root.facts = m.facts.clone();
        assert!(root.why(&["/swapfile"]).starts_with("less than 10%"));
        m.facts().usage = fine().usage;
        assert_eq!(ids(&m.snapshot(&[])), [256, 5, 257]);
        // Of a file system the machine told nothing of, nothing is known.
        m.facts.clear();
        assert!(m.why(&[]).contains("couldn't be probed"));
    }

    /// `SUBVOLS_MAX` are fine, one more isn't.  A subvolume reached twice
    /// counts once.
    #[test]
    fn most_subvolumes() {
        // autorewritten
        let docker: Vec<(u64, String)> = (0..1000)
            .map(|i| (1000 + i, format!("var/lib/docker/btrfs/subvolumes/{i}")))
            .collect();
        let docker: Vec<(u64, &str)> = docker.iter().map(|(id, p)| (*id, p.as_str())).collect();
        let sources = [("/", ""), ("/mnt", "")];
        let p = Machine::new(&docker[..999], &sources).snapshot(&[]);
        assert_eq!((p.snapshots.len(), p.binds.len()), (1000, 2000));
        assert!(
            Machine::new(&docker, &sources)
                .why(&[])
                .starts_with("1001 subvolumes to snapshot (more than 1000,")
        );
    }

    /// The copies the dump itself saw on a recorded disk, and the probed
    /// ones: sorted, each once.
    #[test]
    fn copies_of_the_device() {
        // autorewritten
        let mut m = Machine::new(&[], &[("/", "")]);
        let part = |name: &str, fstype: &str, uuid: &str| {
            format!(
                r#"{{"name":"{name}","content":{{"type":"{fstype}","uuid":"{uuid}","usage":"filesystem"}}}}"#
            )
        };
        let disks = r#""partitions":["#;
        let others = [
            part("vda7", "ext4", UUID),
            part("vda8", "btrfs", "ab000000-0000-4000-8000-000000000002"),
            r#"{"name":"vda9","content":{"type":"btrfs"}}"#.into(),
        ];
        m.edit(disks, &format!("{disks}{},", others.join(",")));
        assert_eq!(m.snapshot(&[]).entries, ["/"]);
        let copy = part("vda3", "btrfs", &UUID.to_uppercase());
        m.edit(disks, &format!("{disks}{copy},"));
        assert!(m.why(&[]).starts_with("its UUID is also on vda3 (an LVM"));
        m.facts().carriers = Some(["vda3", "vda2", "dm-3"].map(String::from).into());
        assert!(
            m.why(&[])
                .starts_with("its UUID is also on dm-3, vda3 (an LVM")
        );
    }

    /// The entries refused alone come first, then the file systems by UUID,
    /// then those with nothing but unknown subvolumes.
    #[test]
    fn several_filesystems() {
        // autorewritten
        let mut m = Machine::new(&[], &[("/", "")]);
        let one = r#""btrfs":["#;
        m.edit(
            one,
            &format!(
                r#"{one}{{"uuid":"CC","devices":["vdc"]}},{{"uuid":"AA","devices":["vda"]}},{{"uuid":"00","devices":["vd0"]}},"#
            ),
        );
        m.facts.insert("aa".into(), fine());
        let mut top = entry("/a", "btrfs", "vda");
        top.subvol = Some("/".into());
        m.entries.extend([
            entry("/c", "btrfs", "vdc"),
            top,
            entry("/0", "btrfs", "vd0"),
            entry("/c/2", "btrfs", "vdc"),
            entry("/x", "btrfs", "vdx"),
        ]);
        let found = m.plan(&[]);
        let unknown = |uuid: &str, entries: &[&str]| Decision::Live {
            uuid: Some(uuid.into()),
            entries: entries.iter().map(ToString::to_string).collect(),
            why: "the dump doesn't say which subvolume it is".into(),
        };
        assert_eq!(found.len(), 5, "{found:?}");
        assert_eq!(
            found[0],
            refused("/x", "its file system isn't in the dump's btrfs list")
        );
        let uuids: Vec<&str> = found[1..3]
            .iter()
            .map(|d| match d {
                Decision::Snapshot(p) => p.uuid.as_str(),
                Decision::Live { .. } => panic!("{d:?}"),
            })
            .collect();
        assert_eq!(uuids, ["aa", UUID]);
        assert_eq!(found[3], unknown("00", &["/0"]));
        assert_eq!(found[4], unknown("cc", &["/c", "/c/2"]));
    }

    /// Two file systems with one UUID in the dump's list: one decision, by
    /// the first's subvolumes and devices.
    #[test]
    fn a_uuid_listed_twice() {
        // autorewritten
        let mut m = Machine::new(&[(256, "@"), (257, "@/n")], &[("/", "@")]);
        let one = r#""btrfs":["#;
        m.edit(
            one,
            &format!(
                r#"{one}{{"uuid":"{UUID}","devices":["vdb"],"subvolumes":[{{"id":300,"path":"@/first"}}]}},"#
            ),
        );
        assert!(m.why(&[]).starts_with("its UUID is also on vda2 ("));
        // Where the disks don't show that:
        m.edit(r#""type":"btrfs""#, r#""type":null"#);
        assert_eq!(
            shown(&m.snapshot(&[])),
            ["/ 256 entry", "/first 300 nested"]
        );
    }
}
