//! ZFS snapshots (docs/design/bko-backup.md, "Consistency model"): which
//! datasets a run snapshots, listed from the tree and the machine's facts
//! before anything is made.  Pure; `zfs_live.rs` makes them.
//!
//! - Per pool, one `zfs snapshot DS@bko-backup-<stamp> ...` naming every
//!   dataset of the tree on it (atomic across them): each entry the system
//!   mounts read-write, and each `canmount=on` dataset nothing mounts
//!   (coverage.rs's `Origin::Unmounted`), which BB5 mounted read-only
//!   live: while that mount lasted the system couldn't mount the dataset
//!   itself (one superblock per dataset: EBUSY), so it is read from its
//!   snapshot instead and the system may mount it during the run.
//! - Read live instead, said (open question 17): every dataset of a pool
//!   with more than `DATASETS_MAX` in the tree (Docker's zfs driver's
//!   layers, each a mount of its own while its container runs), or under
//!   `zfs_free_pct` free (`zpool list`'s free of its size); a dataset
//!   whose `quota`, its own or an ancestor's, has less than
//!   `quota_left_pct` left (snapshots count against `quota`, not
//!   `refquota`); one whose key isn't loaded (encrypted: snapshotted only
//!   with its key loaded); one whose room or whose pool's couldn't be read;
//!   one whose name `zfs_live.rs` would refuse (`refused`).
//!   A dataset nothing mounts that is read live is mounted read-only as BB5
//!   did (`quiescent`: the system can't mount it meanwhile), and said so.
//! - A dataset the system mounts read-only (its superblock `ro`) is
//!   `quiescent` (`snap::plan`, before this); a hint's (an inactive boot
//!   environment) too.  A `mountpoint=legacy` dataset the system mounts
//!   (fstab) is an entry as any other: a snapshot mounts as legacy ones do.
//!   One nothing mounts isn't in the tree (coverage.rs, said there).

use crate::tree::{Entry, Origin};
use std::collections::{BTreeMap, BTreeSet};

/// How many of a pool's paths a line names.
const SHOWN_MAX: usize = 8;

/// One dataset of a pool's snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ds {
    /// Its path in the tree.
    pub path: String,
    pub dataset: String,
    /// Nothing mounts it (`canmount=on`, coverage.rs): the system shows the
    /// file system above at its path.
    pub unmounted: bool,
}

/// One pool's snapshot: every dataset named in one `zfs snapshot`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolPlan {
    pub pool: String,
    /// In the tree's order.
    pub datasets: Vec<Ds>,
}

impl PoolPlan {
    /// The tree's paths it gives.
    pub fn paths(&self) -> Vec<String> {
        self.datasets.iter().map(|d| d.path.clone()).collect()
    }

    /// The datasets named, each once, in order.
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for d in &self.datasets {
            if !out.contains(&d.dataset) {
                out.push(d.dataset.clone());
            }
        }
        out
    }
}

/// A pool's room (`zpool list -Hp -o name,size,free`), bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolRoom {
    pub size: u64,
    pub free: u64,
}

/// What the machine tells of one dataset (`zfs get -Hp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DsFacts {
    /// `used`: its own, its descendants' and its snapshots' bytes.
    pub used: u64,
    /// `quota`; 0: none.
    pub quota: u64,
    /// `keystatus` isn't `unavailable` (unencrypted: `-`).
    pub key_loaded: bool,
    /// `refreservation` (0: none) and `referenced`: a snapshot of a
    /// dataset with a refreservation takes up to its referenced bytes (the
    /// lesser) out of the pool's free space, to keep the reservation.
    pub refreservation: u64,
    pub referenced: u64,
}

impl DsFacts {
    /// What its snapshot takes out of the pool's free space at once.
    pub fn reserve(&self) -> u64 {
        self.refreservation.min(self.referenced)
    }
}

/// The ZFS facts a plan needs: each pool's room, each dataset's of the
/// tree and of every dataset above one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub pools: BTreeMap<String, PoolRoom>,
    pub datasets: BTreeMap<String, DsFacts>,
    /// Pools read live, why (the sweep left a busy snapshot there).
    pub held: BTreeMap<String, String>,
}

/// How one entry is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// In pool group K's snapshot (K: its index in `Planned::groups`).
    Snapshot(usize),
    /// Read live (a dataset nothing mounts: mounted read-only), why.
    Live(String),
}

/// The ZFS part of a run's plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Planned {
    pub groups: Vec<PoolPlan>,
    /// Per tree path.
    pub reads: BTreeMap<String, Decision>,
    pub said: Vec<String>,
}

/// PATHS as a line names them: the first `SHOWN_MAX`, and how many more.
pub fn shown(paths: &[String]) -> String {
    let mut out = paths
        .iter()
        .take(SHOWN_MAX)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > SHOWN_MAX {
        use std::fmt::Write;
        let _ = write!(out, " and {} more", paths.len() - SHOWN_MAX);
    }
    out
}

/// DS and every dataset above it, DS first.
pub fn lineage(ds: &str) -> Vec<String> {
    let mut out = vec![ds.to_string()];
    let mut cur = ds;
    while let Some((up, _)) = cur.rsplit_once('/') {
        out.push(up.to_string());
        cur = up;
    }
    out
}

/// The datasets whose facts a plan of ENTRIES needs: each zfs entry's
/// (the system's mounts and the datasets nothing mounts), and every
/// dataset above one, each once, sorted.
pub fn wanted(entries: &[Entry]) -> Vec<String> {
    let mut out = BTreeSet::new();
    for e in entries {
        if e.fstype == "zfs" && matches!(e.origin, Origin::Live { .. } | Origin::Unmounted(_)) {
            out.extend(lineage(&e.source));
        }
    }
    out.into_iter().collect()
}

/// The pools of `wanted`'s datasets.
pub fn pools(datasets: &[String]) -> Vec<String> {
    let mut out: Vec<String> = datasets
        .iter()
        .map(|d| crate::tree::sources::pool_of(d).to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The three fields of a LINE that `-H` printed, a tab between them; None:
/// it has more or fewer.  Untrimmed: a dataset's name may hold spaces, at
/// its start and end too.
fn three_fields(line: &str) -> Option<[&str; 3]> {
    let mut fields = line.split('\t');
    let three = [fields.next()?, fields.next()?, fields.next()?];
    fields.next().is_none().then_some(three)
}

/// `zpool list -Hp -o name,size,free`'s OUT: the pools it gave a size of
/// (not 0) and their free space.
pub fn parse_pools(out: &str) -> BTreeMap<String, PoolRoom> {
    // autorewritten
    out.lines()
        .filter_map(|line| {
            let [name, size, free] = three_fields(line)?;
            let room = PoolRoom {
                size: size.trim().parse().ok()?,
                free: free.trim().parse().ok()?,
            };
            (room.size > 0).then(|| (name.to_string(), room))
        })
        .collect()
}

/// `zfs get -Hp -o name,property,value GET_PROPS`'s OUT: the datasets it
/// gave every property of (`refreservation` and `referenced`: 0 when not
/// given).  A property's last value counts, a bad one too.
pub fn parse_get(out: &str) -> BTreeMap<String, DsFacts> {
    let mut datasets: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
    for [name, prop, value] in out.lines().filter_map(three_fields) {
        datasets.entry(name).or_default().insert(prop, value.trim());
    }
    datasets
        .into_iter()
        .filter_map(|(name, props)| Some((name.to_string(), ds_facts(&props)?)))
        .collect()
}

/// One dataset's facts from its PROPS, each with its value; None: one that
/// the plan can't do without is missing or unreadable.
fn ds_facts(props: &BTreeMap<&str, &str>) -> Option<DsFacts> {
    // autorewritten
    let bytes = |prop: &str| match *props.get(prop)? {
        "-" | "none" => Some(0),
        number => number.parse().ok(),
    };
    Some(DsFacts {
        used: bytes("used")?,
        quota: bytes("quota")?,
        key_loaded: *props.get("keystatus")? != "unavailable",
        refreservation: bytes("refreservation").unwrap_or(0),
        referenced: bytes("referenced").unwrap_or(0),
    })
}

/// The properties `parse_get` reads.
pub const GET_PROPS: &str = "used,quota,keystatus,refreservation,referenced";

/// Whether PART is at least PCT percent of WHOLE, exactly: no rounding, and
/// no overflow (`u128`).
fn at_least(part: u64, whole: u64, pct: u64) -> bool {
    u128::from(part) * 100 >= u128::from(whole) * u128::from(pct)
}

/// Whether R leaves at least PCT percent of the pool free.
pub fn pool_room_ok(r: &PoolRoom, pct: u64) -> bool {
    at_least(r.free, r.size, pct)
}

/// Whether a QUOTA with USED bytes of it used has at least PCT percent
/// left (no quota: yes).
pub fn quota_ok(used: u64, quota: u64, pct: u64) -> bool {
    quota == 0 || at_least(quota.saturating_sub(used), quota, pct)
}

/// Whether DS is a plain dataset name `zfs` won't take for an option or a
/// snapshot.  ZFS allows spaces in it, at its start and end too.
pub fn plain(ds: &str) -> bool {
    !ds.starts_with('-')
        && !ds.contains(['@', '#', '\0', '\n', '\t'])
        // An empty part: no name at all, or a `/` first, last or doubled.
        && !ds.split('/').any(|part| matches!(part, "" | "." | ".."))
}

/// The longest name ZFS takes (a snapshot's with its dataset's), bytes.
const NAME_MAX: usize = 255;

/// Why `zfs_live.rs` makes no snapshot of a dataset named DS, or None: the
/// plan reads such a one live, or its name would fail every run.
pub fn refused(ds: &str) -> Option<&'static str> {
    // autorewritten
    // As long as a run's name gets (its stamp, maybe `-N`).
    let snap = crate::sweep::snap_name("20261216-101500-99");
    if !plain(ds) {
        Some("its name isn't one `zfs` can be given")
    } else if ds.len() + "@".len() + snap.len() > NAME_MAX {
        Some("its name is too long for a snapshot of it (ZFS takes 255 bytes)")
    } else {
        None
    }
}

/// Why dataset DS can't be snapshotted, or None.  (Its pool's room, which
/// the pool's datasets share, is `plan`'s to judge.)
fn blocked(ds: &str, facts: &Facts, quota_pct: u64) -> Option<String> {
    // autorewritten
    if let Some(why) = refused(ds) {
        return Some(why.into());
    }
    let Some(own) = facts.datasets.get(ds) else {
        return Some("its room couldn't be read".into());
    };
    if !own.key_loaded {
        return Some("it is encrypted and its key isn't loaded".into());
    }
    // A snapshot counts against every quota from the dataset up.
    lineage(ds).iter().find_map(|d| {
        let Some(DsFacts { used, quota, .. }) = facts.datasets.get(d) else {
            return Some(format!("the room of {d}, above it, couldn't be read"));
        };
        if quota_ok(*used, *quota, quota_pct) {
            return None;
        }
        let whose = if d == ds {
            "its quota".to_string()
        } else {
            format!("the quota of {d}, above it,")
        };
        Some(format!(
            "{whose} has less than {quota_pct}% left ({used} of {quota} bytes used; a snapshot counts against it)"
        ))
    })
}

/// The most datasets of one pool a run snapshots (btrfs.rs's
/// `SUBVOLS_MAX`, for the same reason).
pub const DATASETS_MAX: usize = 1000;

/// The ZFS reading of ENTRIES (the tree's zfs entries that could be
/// snapshotted: the system's read-write mounts and the datasets nothing
/// mounts, in the tree's order), from FACTS and the margins.
pub fn plan(entries: &[&Entry], facts: &Facts, free_pct: u64, quota_pct: u64) -> Planned {
    // autorewritten
    let mut out = Planned::default();
    for (pool, entries) in by_pool(entries) {
        let mut room = match room_to_snapshot(pool, entries.len(), facts, free_pct) {
            Ok(room) => room,
            Err(why) => {
                let paths: Vec<String> = entries.iter().map(|e| e.path.clone()).collect();
                out.said.push(format!(
                    "ZFS pool {pool} ({}): read live: {why}",
                    shown(&paths)
                ));
                for e in entries {
                    out.set_live(e, why.clone());
                }
                continue;
            }
        };
        let mut charged = BTreeSet::new();
        let mut datasets = Vec::new();
        for e in entries {
            let ds = &e.source;
            let why = blocked(ds, facts, quota_pct)
                .or_else(|| charge(ds, facts, &mut room, &mut charged, free_pct));
            if let Some(why) = why {
                out.said
                    .push(format!("ZFS dataset {ds} ({}): read live: {why}", e.path));
                out.set_live(e, why);
                continue;
            }
            datasets.push(Ds {
                path: e.path.clone(),
                dataset: ds.clone(),
                unmounted: matches!(e.origin, Origin::Unmounted(_)),
            });
            // The index this pool's group gets, pushed below.
            let k = out.groups.len();
            out.reads.insert(e.path.clone(), Decision::Snapshot(k));
        }
        if !datasets.is_empty() {
            out.groups.push(PoolPlan {
                pool: pool.to_string(),
                datasets,
            });
        }
    }
    out
}

/// ENTRIES by pool, the pools in the order of their first entries.
fn by_pool<'a>(entries: &[&'a Entry]) -> Vec<(&'a str, Vec<&'a Entry>)> {
    // autorewritten
    let mut pools: Vec<(&str, Vec<&Entry>)> = Vec::new();
    for &e in entries {
        let pool = crate::tree::sources::pool_of(&e.source);
        match pools.iter_mut().find(|(name, _)| *name == pool) {
            Some((_, its)) => its.push(e),
            None => pools.push((pool, vec![e])),
        }
    }
    pools
}

/// The room of POOL, with COUNT entries in the tree, or why all of them are
/// read live.
fn room_to_snapshot(
    pool: &str,
    count: usize,
    facts: &Facts,
    free_pct: u64,
) -> Result<PoolRoom, String> {
    // autorewritten
    if let Some(why) = facts.held.get(pool) {
        return Err(why.clone());
    }
    if count > DATASETS_MAX {
        return Err(format!(
            "more than {DATASETS_MAX} of its datasets are in the tree ({count})"
        ));
    }
    match facts.pools.get(pool) {
        None => Err("the pool's room couldn't be read".to_string()),
        Some(room) if !pool_room_ok(room, free_pct) => Err(format!(
            "less than {free_pct}% of the pool is free ({} of {} bytes)",
            room.free, room.size
        )),
        Some(room) => Ok(*room),
    }
}

/// Takes what DS's snapshot reserves off its pool's ROOM (once, however many
/// paths DS is at: CHARGED has those taken off), or says why the pool hasn't
/// that much to spare and takes nothing: a smaller one may still fit.
fn charge<'a>(
    ds: &'a str,
    facts: &Facts,
    room: &mut PoolRoom,
    charged: &mut BTreeSet<&'a str>,
    free_pct: u64,
) -> Option<String> {
    // autorewritten
    let reserve = facts.datasets.get(ds).map_or(0, DsFacts::reserve);
    if reserve == 0 || charged.contains(ds) {
        return None;
    }
    let left = PoolRoom {
        free: room.free.saturating_sub(reserve),
        ..*room
    };
    if !pool_room_ok(&left, free_pct) {
        return Some(format!(
            "its refreservation would take {reserve} bytes of the pool's free space at its snapshot, leaving {} of {} bytes (less than {free_pct}%)",
            left.free, left.size
        ));
    }
    *room = left;
    charged.insert(ds);
    None
}

impl Planned {
    /// Has E read live, WHY; said when nothing mounts it.
    fn set_live(&mut self, e: &Entry, why: String) {
        if matches!(e.origin, Origin::Unmounted(_)) {
            self.said.push(format!(
                "ZFS dataset {} ({}), which nothing mounts, is mounted read-only for the backup instead of its snapshot: until the run ends, the system can't mount it itself",
                e.source, e.path
            ));
        }
        self.reads.insert(e.path.clone(), Decision::Live(why));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Hint;

    fn entry(path: &str, ds: &str, unmounted: bool) -> Entry {
        Entry {
            path: path.into(),
            fstype: "zfs".into(),
            source: ds.into(),
            device: None,
            subvol: None,
            origin: if unmounted {
                Origin::Unmounted(Hint {
                    device: ds.into(),
                    fstype: "zfs".into(),
                    options: "ro,zfsutil,nodev,nosuid,noexec".into(),
                    command: None,
                })
            } else {
                Origin::Live { from: path.into() }
            },
        }
    }

    fn ds(used: u64, quota: u64) -> DsFacts {
        DsFacts {
            used,
            quota,
            key_loaded: true,
            refreservation: 0,
            referenced: used,
        }
    }

    fn facts() -> Facts {
        Facts {
            pools: [
                (
                    "rpool".to_string(),
                    PoolRoom {
                        size: 1000,
                        free: 500,
                    },
                ),
                (
                    "tank".to_string(),
                    PoolRoom {
                        size: 1000,
                        free: 99,
                    },
                ),
            ]
            .into(),
            datasets: [
                ("rpool", ds(500, 0)),
                ("rpool/ROOT", ds(300, 0)),
                ("rpool/ROOT/ubuntu", ds(300, 0)),
                ("rpool/home", ds(95, 100)),
                ("rpool/home/m", ds(10, 0)),
                ("rpool/data", ds(10, 0)),
                ("rpool/srv", ds(80, 100)),
                ("tank", ds(900, 0)),
                ("tank/media", ds(900, 0)),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
            held: BTreeMap::new(),
        }
    }

    #[test]
    fn names_and_lineage() {
        assert_eq!(lineage("a/b/c"), ["a/b/c", "a/b", "a"]);
        assert_eq!(lineage("a"), ["a"]);
        let es = [
            entry("/", "rpool/ROOT/ubuntu", false),
            entry("/data", "rpool/data", true),
            Entry {
                origin: Origin::Hint(Hint {
                    device: "rpool/ROOT/old".into(),
                    fstype: "zfs".into(),
                    options: "ro,zfsutil".into(),
                    command: None,
                }),
                ..entry("/run/bko-be/old", "rpool/ROOT/old", false)
            },
            Entry {
                fstype: "vfat".into(),
                ..entry("/boot/efi", "/dev/vda1", false)
            },
        ];
        let w = wanted(&es);
        assert_eq!(
            w,
            ["rpool", "rpool/ROOT", "rpool/ROOT/ubuntu", "rpool/data"]
        );
        assert_eq!(pools(&w), ["rpool"]);
    }

    #[test]
    fn parsed() {
        let p = parse_pools("rpool\t1000\t500\nbad line\ntank\t0\t0\n");
        assert_eq!(p.len(), 1);
        assert_eq!(p["rpool"].free, 500);
        // A name may hold spaces, at its end too.
        let p = parse_pools("My Pool \t1000\t500\n");
        assert_eq!(p["My Pool "].size, 1000);
        let g = parse_get(
            "rpool\tused\t500\nrpool\tquota\t0\nrpool\tkeystatus\t-\n\
             rpool/enc\tused\t10\nrpool/enc\tquota\t100\nrpool/enc\tkeystatus\tunavailable\n\
             rpool/half\tused\t10\n",
        );
        assert_eq!(g.len(), 2, "{g:?}");
        assert!(g["rpool"].key_loaded && g["rpool"].quota == 0);
        assert!(!g["rpool/enc"].key_loaded && g["rpool/enc"].quota == 100);
        assert_eq!(g["rpool"].reserve(), 0);
        let g = parse_get(
            "v\tused\t9\nv\tquota\t0\nv\tkeystatus\t-\nv\trefreservation\t50\nv\treferenced\t20\n",
        );
        assert_eq!((g["v"].refreservation, g["v"].referenced), (50, 20));
        assert_eq!(g["v"].reserve(), 20);
    }

    #[test]
    fn plain_names() {
        for d in [
            "rpool",
            "rpool/ROOT/ubuntu_abc",
            "tank/a.b-c:d",
            "tank/My Data",
            "tank/ odd ",
        ] {
            assert!(plain(d), "{d:?}");
        }
        for d in ["", "-o", "/x", "a/", "a//b", "a@s", "a#b", "a/../b"] {
            assert!(!plain(d), "{d:?}");
        }
    }

    /// A dataset with spaces in its name is snapshotted as any other; one
    /// the maker would refuse (its name too long for a snapshot's) is read
    /// live, said, and the pool's others are snapshotted.
    #[test]
    fn read_live_by_name() {
        let fits = format!("rpool/{}", "x".repeat(219));
        let long = format!("rpool/{}", "x".repeat(220));
        let es = [
            entry("/", "rpool/ROOT/ubuntu", false),
            entry("/My Data", "rpool/My Data", false),
            entry("/fits", &fits, false),
            entry("/long", &long, false),
            entry("/odd", "rpool/ odd ", false),
        ];
        let refs: Vec<&Entry> = es.iter().collect();
        let mut f = facts();
        for d in ["rpool/My Data", &fits, &long, "rpool/ odd "] {
            f.datasets.insert(d.to_string(), ds(10, 0));
        }
        let p = plan(&refs, &f, 10, 10);
        assert_eq!(
            p.groups[0].names(),
            ["rpool/ROOT/ubuntu", "rpool/My Data", &fits, "rpool/ odd "]
        );
        assert_eq!(
            p.said,
            [format!(
                "ZFS dataset {long} (/long): read live: its name is too long for a snapshot of it (ZFS takes 255 bytes)"
            )]
        );
        let snap = crate::sweep::snap_name("20261216-101500-99");
        assert_eq!(format!("{fits}@{snap}").len(), 255);
        assert!(p.groups[0].names().iter().all(|d| refused(d).is_none()));
        assert!(refused(&long).is_some() && refused("a@b").is_some());
    }

    #[test]
    fn room_rules() {
        assert!(pool_room_ok(
            &PoolRoom {
                size: 100,
                free: 10
            },
            10
        ));
        assert!(!pool_room_ok(&PoolRoom { size: 100, free: 9 }, 10));
        assert!(quota_ok(1000, 0, 10));
        assert!(quota_ok(90, 100, 10));
        assert!(!quota_ok(91, 100, 10));
        assert!(!quota_ok(120, 100, 10));
    }

    /// One snapshot per pool naming its datasets; a pool short of room, a
    /// quota near full (its own, an ancestor's), a locked key and unknown
    /// room each read live, said; a dataset nothing mounts in the
    /// snapshot, or (read live) mounted read-only and said.
    #[test]
    fn planned() {
        let es = [
            entry("/", "rpool/ROOT/ubuntu", false),
            entry("/data", "rpool/data", true),
            entry("/home", "rpool/home", false),
            entry("/home/m", "rpool/home/m", false),
            entry("/media", "tank/media", false),
            entry("/srv", "rpool/srv", false),
            entry("/srv/x", "rpool/srv/x", true),
        ];
        let refs: Vec<&Entry> = es.iter().collect();
        let p = plan(&refs, &facts(), 10, 10);
        assert_eq!(p.groups.len(), 1, "{p:?}");
        let g = &p.groups[0];
        assert_eq!(g.pool, "rpool");
        assert_eq!(g.paths(), ["/", "/data", "/srv"]);
        assert_eq!(g.names(), ["rpool/ROOT/ubuntu", "rpool/data", "rpool/srv"]);
        assert!(g.datasets[1].unmounted && !g.datasets[0].unmounted);
        assert_eq!(p.reads["/"], Decision::Snapshot(0));
        for path in ["/home", "/home/m", "/media", "/srv/x"] {
            assert!(
                matches!(p.reads[path], Decision::Live(_)),
                "{path}: {:?}",
                p.reads[path]
            );
        }
        let said = p.said.join("\n");
        assert!(
            said.contains("ZFS dataset rpool/home (/home): read live: its quota has less than 10% left (95 of 100 bytes used"),
            "{said}"
        );
        assert!(
            said.contains("ZFS dataset rpool/home/m (/home/m): read live: the quota of rpool/home, above it, has less than 10% left"),
            "{said}"
        );
        assert!(
            said.contains("ZFS pool tank (/media): read live: less than 10% of the pool is free (99 of 1000 bytes)"),
            "{said}"
        );
        assert!(
            said.contains("ZFS dataset rpool/srv/x (/srv/x): read live: its room couldn't be read"),
            "{said}"
        );
        assert!(
            said.contains("ZFS dataset rpool/srv/x (/srv/x), which nothing mounts, is mounted read-only for the backup instead of its snapshot"),
            "{said}"
        );
        // Over DATASETS_MAX of a pool: the pool read live.
        let many: Vec<Entry> = (0..=DATASETS_MAX)
            .map(|n| entry(&format!("/d/{n}"), &format!("rpool/d/{n}"), false))
            .collect();
        let refs2: Vec<&Entry> = many.iter().collect();
        let p2 = plan(&refs2, &facts(), 10, 10);
        assert!(p2.groups.is_empty());
        assert!(
            p2.said[0]
                .ends_with("read live: more than 1000 of its datasets are in the tree (1001)"),
            "{}",
            &p2.said[0][p2.said[0].len() - 80..]
        );
        // Refreservations: each snapshot takes up to its referenced bytes
        // out of the pool's 500 free; the one that would leave under 10%
        // (100 of 1000) is read live, said.
        let mut f = facts();
        for (d, r) in [("rpool/ROOT/ubuntu", 300), ("rpool/data", 300)] {
            let x = f.datasets.get_mut(d).unwrap();
            x.refreservation = 1000;
            x.referenced = r;
        }
        let p = plan(&refs[..2], &f, 10, 10);
        assert_eq!(p.groups[0].paths(), ["/"], "{:?}", p.said);
        assert!(
            p.said.iter().any(|s| s.starts_with("ZFS dataset rpool/data (/data): read live: its refreservation would take 300 bytes of the pool's free space at its snapshot, leaving 0 of 1000 bytes")),
            "{:?}",
            p.said
        );
        // The sweep left a busy snapshot in the pool: read live.
        let mut f = facts();
        f.held.insert(
            "rpool".into(),
            "a run's leftover snapshot rpool/x@bko-backup-20261221-101500 is busy".into(),
        );
        let p = plan(&refs[..1], &f, 10, 10);
        assert!(p.groups.is_empty());
        assert!(
            p.said[0].starts_with("ZFS pool rpool (/): read live: a run's leftover"),
            "{:?}",
            p.said
        );
        // A locked key; no facts at all.
        let mut f = facts();
        f.datasets.get_mut("rpool/data").unwrap().key_loaded = false;
        let p = plan(&refs[..2], &f, 10, 10);
        assert_eq!(p.groups[0].paths(), ["/"]);
        assert!(p.said[0].ends_with("read live: it is encrypted and its key isn't loaded"));
        let p = plan(&refs, &Facts::default(), 10, 10);
        assert!(p.groups.is_empty());
        assert!(
            p.said
                .iter()
                .any(|s| s.starts_with("ZFS pool rpool (/, /data, /home, /home/m, /srv, /srv/x): read live: the pool's room couldn't be read")),
            "{:?}",
            p.said
        );
    }
}
