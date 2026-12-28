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
    use bko_holt::json::parse as json;

    fn corpus(name: &str) -> Value {
        let p = format!(
            "{}/../holt/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        json(&std::fs::read_to_string(&p).unwrap()).unwrap()
    }

    fn room() -> Facts {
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

    fn facts_for(l: &Value, f: &Facts) -> BTreeMap<String, Facts> {
        filesystems(l)
            .into_iter()
            .map(|fs| (fs.uuid, f.clone()))
            .collect()
    }

    /// The tree's entries (`sources::select`: the plan's coverage checks
    /// aren't what is tested here).
    fn entries(l: &Value) -> Vec<Entry> {
        let s = crate::tree::sources::parse(l).unwrap();
        let mut r = crate::tree::Refusals::default();
        let (e, _) =
            crate::tree::sources::select(&s, &crate::tree::sources::layout_pools(l), &mut r);
        assert!(r.list.is_empty(), "{:?}", r.list);
        e
    }

    fn shown(p: &FsPlan) -> Vec<String> {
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

    #[test]
    fn paths() {
        assert_eq!(norm("<FS_TREE>/@/home"), "@/home");
        assert_eq!(norm("/@/home/"), "@/home");
        assert_eq!(norm("/"), "");
        assert_eq!(norm("<FS_TREE>"), "");
        assert!(ours(".bko-backup-snap") && ours(".bko-backup-snap/20261221-101500/5"));
        assert!(!ours(".bko-backup-snapx") && !ours("@/.bko-backup-snap"));
        assert!(under("/a/b", "/a") && under("/a", "/a") && under("/x", "/"));
        assert!(!under("/ab", "/a") && !under("/a", "/a/b"));
        assert_eq!(join("/", "a/b"), "/a/b");
        assert_eq!(join("/home", "u"), "/home/u");
    }

    #[test]
    fn room_margin() {
        let u = |size, unallocated, data_free| Usage {
            size,
            unallocated,
            data_free,
        };
        assert!(room_ok(&u(1000, 60, 40), 10));
        assert!(!room_ok(&u(1000, 60, 39), 10));
        assert!(room_ok(&u(1000, 0, 0), 0));
        assert!(room_ok(&u(u64::MAX, u64::MAX, u64::MAX), 99));
    }

    /// openSUSE (leap16): every subvolume mounted, snapper's root both at
    /// / and at /.snapshots/1/snapshot (one snapshot, bound twice).
    #[test]
    fn leap16() {
        let l = corpus("leap16");
        let es = entries(&l);
        let d = plan(&l, &es, &facts_for(&l, &room()), &[], 10);
        assert_eq!(d.len(), 1, "{d:?}");
        let Decision::Snapshot(p) = &d[0] else {
            panic!("{d:?}")
        };
        let s = shown(p);
        assert!(s.contains(&"/ 266 entry".to_string()), "{s:?}");
        assert!(
            s.contains(&"/.snapshots/1/snapshot 266 nested".to_string()),
            "{s:?}"
        );
        assert!(s.contains(&"/home 264 entry".to_string()), "{s:?}");
        // Mounted at their own paths: no nested bind under / for them.
        assert!(
            !s.iter()
                .any(|b| b.starts_with("/home ") && b.contains("nested"))
        );
        // Each subvolume once; @ (256) is reached by no entry.
        let ids: Vec<u64> = p.snapshots.iter().map(|s| s.id).collect();
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
        assert!(!ids.contains(&256) && ids.contains(&266) && ids.contains(&265));
        assert!(p.top_sources.is_empty());
        assert_eq!(p.device, "/dev/vda2");
        // Parents first.
        let ps: Vec<&str> = p.binds.iter().map(|b| b.path.as_str()).collect();
        let mut sorted = ps.clone();
        sorted.sort_by_key(|p| components(p));
        assert_eq!(ps, sorted);
    }

    fn topfs(extra_subvols: &str, sources: &str) -> Value {
        json(&format!(
            r#"{{"storage": {{
                "disks": [{{"name": "vda", "partitions": [{{"name": "vda2", "path": "/dev/vda2", "content": {{"type": "btrfs", "uuid": "AB000000-0000-4000-8000-000000000001", "usage": "filesystem"}}, "mounted_at": ["/"]}}]}}],
                "btrfs": [{{"uuid": "ab000000-0000-4000-8000-000000000001", "devices": ["vda2"],
                    "subvolumes": [{{"id": 256, "path": "<FS_TREE>/home"}},
                                   {{"id": 257, "path": "<FS_TREE>/var/lib/machines"}},
                                   {{"id": 258, "path": "<FS_TREE>/home/u/c"}},
                                   {{"id": 259, "path": "<FS_TREE>/.bko-backup-snap/20261221-000000/5"}}{extra_subvols}]}}],
                "mounts": [{{"target": "/", "device": "vda2", "root": "/", "super_options": "rw,subvolid=5,subvol=/"}}],
                "backup_sources": [{{"path": "/", "from": "/", "device": "vda2", "fstype": "btrfs", "source": "/dev/vda2", "subvol": "/"}}{sources}]}}}}"#
        ))
        .unwrap()
    }

    /// Root installed at subvolid 5: a top-level source; every other
    /// subvolume nested, the run's own left out.
    #[test]
    fn root_at_the_top_level() {
        let l = topfs("", "");
        let es = entries(&l);
        let d = plan(&l, &es, &facts_for(&l, &room()), &[], 10);
        let Decision::Snapshot(p) = &d[0] else {
            panic!("{d:?}")
        };
        assert_eq!(
            shown(p),
            [
                "/ 5 entry",
                "/home 256 nested",
                "/home/u/c 258 nested",
                "/var/lib/machines 257 nested"
            ]
        );
        assert_eq!(p.top_sources, ["/"]);
        assert_eq!(p.snapshots.len(), 4);
        // /home mounted from its own subvolume: no nested bind there, and
        // what is under it is reached through it.
        let l = topfs(
            "",
            r#", {"path": "/home", "from": "/home", "device": "vda2", "fstype": "btrfs", "source": "/dev/vda2", "subvol": "/home"}"#,
        );
        let es = entries(&l);
        let d = plan(&l, &es, &facts_for(&l, &room()), &[], 10);
        let Decision::Snapshot(p) = &d[0] else {
            panic!("{d:?}")
        };
        assert_eq!(
            shown(p),
            [
                "/ 5 entry",
                "/home 256 entry",
                "/home/u/c 258 nested",
                "/var/lib/machines 257 nested"
            ]
        );
    }

    #[test]
    fn swap_files_read_live() {
        let l = topfs(r#", {"id": 260, "path": "<FS_TREE>/swap"}"#, "");
        let es = entries(&l);
        let f = facts_for(&l, &room());
        let d = plan(&l, &es, &f, &["/swap/swapfile".into()], 10);
        let Decision::Snapshot(p) = &d[0] else {
            panic!("{d:?}")
        };
        assert!(shown(p).contains(&"/swap 260 nested live".to_string()));
        assert!(!p.snapshots.iter().any(|s| s.id == 260));
        assert_eq!(p.live().len(), 1);
        assert_eq!(p.said.len(), 1);
        assert!(
            p.said[0].contains("swap file /swap/swapfile"),
            "{:?}",
            p.said
        );
        // On the root itself: / and everything under it read live.
        let d = plan(&l, &es, &f, &["/swapfile".into()], 10);
        assert!(
            matches!(&d[0], Decision::Live { why, .. } if why.contains("swap")),
            "{d:?}"
        );
        // A swap file on another file system: nothing changes.
        let mut es2 = es.clone();
        es2.push(Entry {
            path: "/elsewhere".into(),
            fstype: "ext4".into(),
            source: "/dev/vdb1".into(),
            device: Some("vdb1".into()),
            subvol: None,
            origin: Origin::Live {
                from: "/elsewhere".into(),
            },
        });
        let d = plan(&l, &es2, &f, &["/elsewhere/swap".into()], 10);
        assert!(
            matches!(&d[0], Decision::Snapshot(p) if p.said.is_empty()),
            "{d:?}"
        );
    }

    /// `/` on `@`, `/home` the same file system's top level (`home_root`
    /// its mount's root field, `home_opts` its superblock's options,
    /// `home_subvol` its source's subvolume field).
    fn top_home(home_root: &str, home_opts: &str, home_subvol: &str) -> Value {
        json(&format!(
            r#"{{"storage": {{
                "disks": [{{"name": "vda", "partitions": [{{"name": "vda2", "path": "/dev/vda2", "content": {{"type": "btrfs", "uuid": "ab000000-0000-4000-8000-000000000002", "usage": "filesystem"}}, "mounted_at": ["/", "/home"]}}]}}],
                "btrfs": [{{"uuid": "ab000000-0000-4000-8000-000000000002", "devices": ["vda2"],
                    "subvolumes": [{{"id": 256, "path": "<FS_TREE>/@"}}, {{"id": 257, "path": "<FS_TREE>/@/var"}}]}}],
                "mounts": [{{"target": "/", "device": "vda2", "root": "/@", "super_options": "rw,subvolid=256,subvol=/@"}},
                           {{"target": "/home", "device": "vda2"{home_root}, "super_options": "{home_opts}"}}],
                "backup_sources": [{{"path": "/", "from": "/", "device": "vda2", "fstype": "btrfs", "source": "/dev/vda2", "subvol": "/@"}},
                                   {{"path": "/home", "from": "/home", "device": "vda2", "fstype": "btrfs", "source": "/dev/vda2"{home_subvol}}}]}}}}"#
        ))
        .unwrap()
    }

    /// The top level is a tree entry read live (its swap file) while `/`
    /// would be snapshotted: the run's folder would be made in the live
    /// `/home` (in the backup, its root's times changed): the file system
    /// is read whole, live.  So too when an entry's subvolume is unknown.
    #[test]
    fn top_level_read_live() {
        let l = top_home(
            r#", "root": "/""#,
            "rw,subvolid=5,subvol=/",
            r#", "subvol": "/""#,
        );
        let es = entries(&l);
        let f = facts_for(&l, &room());
        let d = plan(&l, &es, &f, &[], 10);
        let Decision::Snapshot(p) = &d[0] else {
            panic!("{d:?}")
        };
        assert_eq!(p.top_sources, ["/home"]);
        let d = plan(&l, &es, &f, &["/home/swapfile".into()], 10);
        assert_eq!(d.len(), 1, "{d:?}");
        match &d[0] {
            Decision::Live { why, entries, uuid } => {
                assert_eq!(entries, &["/", "/home"]);
                assert!(uuid.is_some());
                assert!(
                    why.contains("its top level (/home) holds an active swap file"),
                    "{why}"
                );
            }
            d @ Decision::Snapshot(_) => panic!("{d:?}"),
        }
        // Mounted where no glob can name the run's folder.
        let tab = json(&l.compact().replace(r#""/home""#, r#""/ho\tme""#)).unwrap();
        let d = plan(&tab, &entries(&tab), &f, &[], 10);
        assert!(
            matches!(&d[..], [Decision::Live { why, entries, .. }] if entries.len() == 2 && why.contains(r#"mounted at "/ho\tme""#)),
            "{d:?}"
        );
        // A swap file in a nested subvolume of @ stays as it was.
        // (Reached at /var and at /home/@/var: live at both, never
        // snapshotted.)
        let d = plan(&l, &es, &f, &["/var/swap/swapfile".into()], 10);
        let Decision::Snapshot(p) = &d[0] else {
            panic!("{d:?}")
        };
        let live: Vec<&str> = p.live().iter().map(|b| b.path.as_str()).collect();
        assert_eq!(live, ["/home/@/var", "/var"], "{:?}", shown(p));
        assert!(!p.snapshots.iter().any(|s| s.id == 257));
        // /home's subvolume unknown (no subvol, no root): it could be the
        // top level.
        let l = top_home("", "rw", "");
        let es = vec![
            Entry {
                path: "/".into(),
                fstype: "btrfs".into(),
                source: "/dev/vda2".into(),
                device: Some("vda2".into()),
                subvol: Some("/@".into()),
                origin: Origin::Live { from: "/".into() },
            },
            Entry {
                path: "/home".into(),
                fstype: "btrfs".into(),
                source: "/dev/vda2".into(),
                device: Some("vda2".into()),
                subvol: None,
                origin: Origin::Live {
                    from: "/home".into(),
                },
            },
        ];
        let d = plan(&l, &es, &facts_for(&l, &room()), &[], 10);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(
            matches!(&d[0], Decision::Live { why, entries, .. } if entries.len() == 2 && why.contains("could be the top level")),
            "{d:?}"
        );
        // Alone on its file system: that entry live, as before.
        let d = plan(&l, &es[1..], &facts_for(&l, &room()), &[], 10);
        assert!(
            matches!(&d[0], Decision::Live { why, entries, .. } if entries == &["/home"] && why.contains("doesn't say which subvolume")),
            "{d:?}"
        );
        // The sweep found the top level open to others: read live.
        let mut held = room();
        held.held = Some("its top level's root directory is open to other users".into());
        let l = top_home(
            r#", "root": "/""#,
            "rw,subvolid=5,subvol=/",
            r#", "subvol": "/""#,
        );
        let d = plan(&l, &entries(&l), &facts_for(&l, &held), &[], 10);
        assert!(
            matches!(&d[0], Decision::Live { why, .. } if why.contains("open to other users")),
            "{d:?}"
        );
    }

    #[test]
    fn read_live_whole() {
        let l = topfs("", "");
        let es = entries(&l);
        let live_why = |f: &Facts| match &plan(&l, &es, &facts_for(&l, f), &[], 10)[0] {
            Decision::Live { why, entries, .. } => {
                assert_eq!(entries, &["/"]);
                why.clone()
            }
            d @ Decision::Snapshot(_) => panic!("{d:?}"),
        };
        let mut f = room();
        f.usage = Some(Usage {
            size: 1000,
            unallocated: 50,
            data_free: 49,
        });
        assert!(live_why(&f).contains("less than 10%"));
        f.usage = None;
        assert!(live_why(&f).contains("free space couldn't be read"));
        let mut f = room();
        f.carriers = None;
        assert!(live_why(&f).contains("couldn't be probed"));
        f.carriers = Some(vec!["vda2".into(), "dm-3".into()]);
        assert!(live_why(&f).contains("also on dm-3"));
        // A copy the dump itself saw on a recorded disk.
        let l2 = json(&topfs("", "").compact().replace(
            r#""mounted_at":["/"]}"#,
            r#""mounted_at":["/"]},{"name":"vda3","content":{"type":"btrfs","uuid":"ab000000-0000-4000-8000-000000000001","usage":"filesystem"}}"#,
        ))
        .unwrap();
        let d = plan(&l2, &entries(&l2), &facts_for(&l2, &room()), &[], 10);
        assert!(
            matches!(&d[0], Decision::Live { why, .. } if why.contains("also on vda3")),
            "{d:?}"
        );
        // Over 1000 subvolumes.
        let many = (0..1001).fold(String::new(), |mut s, i| {
            use std::fmt::Write as _;
            let _ = write!(
                s,
                r#", {{"id": {}, "path": "<FS_TREE>/var/lib/docker/btrfs/subvolumes/{i}"}}"#,
                1000 + i
            );
            s
        });
        let l3 = topfs(&many, "");
        let d = plan(&l3, &entries(&l3), &facts_for(&l3, &room()), &[], 10);
        assert!(
            matches!(&d[0], Decision::Live { why, .. } if why.contains("more than 1000")),
            "{d:?}"
        );
    }

    /// A mount of a directory of a subvolume isn't snapshotted (the tree
    /// refuses it); one whose subvolume the dump doesn't list is read live.
    #[test]
    fn odd_mounts() {
        let l = json(
            &topfs("", "")
                .compact()
                .replace(r#""root":"/""#, r#""root":"/home/u""#),
        )
        .unwrap();
        let es = vec![Entry {
            path: "/".into(),
            fstype: "btrfs".into(),
            source: "/dev/vda2".into(),
            device: Some("vda2".into()),
            subvol: Some("/".into()),
            origin: Origin::Live { from: "/".into() },
        }];
        let d = plan(&l, &es, &facts_for(&l, &room()), &[], 10);
        assert!(
            matches!(&d[0], Decision::Live { why, .. } if why.contains("not the subvolume's root")),
            "{d:?}"
        );
        let mut es2 = es.clone();
        es2[0].subvol = Some("/gone".into());
        let l = json(
            &topfs("", "")
                .compact()
                .replace(r#""root":"/""#, r#""root":"/gone""#),
        )
        .unwrap();
        let d = plan(&l, &es2, &facts_for(&l, &room()), &[], 10);
        assert!(
            matches!(&d[0], Decision::Live { why, .. } if why.contains("isn't in the dump's subvolume list")),
            "{d:?}"
        );
        let l = topfs("", "");
        let mut es3 = es;
        es3[0].device = Some("vdz9".into());
        let d = plan(&l, &es3, &facts_for(&l, &room()), &[], 10);
        assert!(
            matches!(&d[0], Decision::Live { why, .. } if why.contains("btrfs list")),
            "{d:?}"
        );
    }

    /// Fedora: root and home subvolumes mounted, nothing nested.
    #[test]
    fn fedora44() {
        let l = corpus("fedora44-arm64");
        let es = entries(&l);
        let d = plan(&l, &es, &facts_for(&l, &room()), &[], 10);
        let Decision::Snapshot(p) = &d[0] else {
            panic!("{d:?}")
        };
        assert_eq!(p.entries, ["/"]);
        let binds: Vec<String> = p
            .binds
            .iter()
            .map(|b| format!("{} {} {}", b.path, b.id, b.entry))
            .collect();
        assert_eq!(binds, ["/ 256 true", "/var/lib/portables 257 false"]);
        assert!(p.top_sources.is_empty());
    }
}
