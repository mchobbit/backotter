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
    // autoreviewed: original kept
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
    use crate::tree::{Hint, View};

    fn entry(path: &str, ds: &str, origin: Origin) -> Entry {
        Entry {
            path: path.into(),
            fstype: "zfs".into(),
            source: ds.into(),
            device: None,
            subvol: None,
            origin,
        }
    }

    fn hint(ds: &str) -> Hint {
        Hint {
            device: ds.into(),
            fstype: "zfs".into(),
            options: "ro,zfsutil,nodev,nosuid,noexec".into(),
            command: None,
        }
    }

    fn mounted(path: &str, ds: &str) -> Entry {
        entry(path, ds, Origin::Live { from: path.into() })
    }

    fn unmounted(path: &str, ds: &str) -> Entry {
        entry(path, ds, Origin::Unmounted(hint(ds)))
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

    /// A dataset whose snapshot takes RESERVE bytes of its pool.
    fn reserving(reserve: u64) -> DsFacts {
        DsFacts {
            refreservation: 5000,
            referenced: reserve,
            ..ds(0, 0)
        }
    }

    /// Pools of 1000 bytes, each with its free ones, and datasets.
    fn facts(pools: &[(&str, u64)], datasets: &[(&str, DsFacts)]) -> Facts {
        // autorewritten
        let room = |free| PoolRoom { size: 1000, free };
        Facts {
            pools: pools
                .iter()
                .map(|&(name, free)| (name.to_string(), room(free)))
                .collect(),
            datasets: datasets
                .iter()
                .map(|&(name, f)| (name.to_string(), f))
                .collect(),
            held: BTreeMap::new(),
        }
    }

    /// The plan with margins of 10%.
    fn plan10(entries: &[Entry], facts: &Facts) -> Planned {
        plan(&entries.iter().collect::<Vec<_>>(), facts, 10, 10)
    }

    /// What keeps the dataset DS from being snapshotted, or None.
    fn why_live(ds: &str, facts: &Facts) -> Option<String> {
        match &plan10(&[mounted("/x", ds)], facts).reads["/x"] {
            Decision::Snapshot(_) => None,
            Decision::Live(why) => Some(why.clone()),
        }
    }

    fn live(why: &str) -> Decision {
        Decision::Live(why.into())
    }

    // The facts and the plan

    #[test]
    fn a_group_names_each_dataset_once() {
        // autorewritten
        let at = |path: &str, dataset: &str| Ds {
            path: path.into(),
            dataset: dataset.into(),
            unmounted: false,
        };
        let group = PoolPlan {
            pool: "p".into(),
            datasets: vec![at("/2", "p/b"), at("/1", "p/a"), at("/3", "p/b")],
        };
        assert_eq!(group.paths(), ["/2", "/1", "/3"]);
        assert_eq!(group.names(), ["p/b", "p/a"]);
    }

    #[test]
    fn a_snapshot_reserves_the_lesser() {
        // autorewritten
        let reserve = |refreservation, referenced| {
            DsFacts {
                refreservation,
                referenced,
                ..ds(7, 0)
            }
            .reserve()
        };
        assert_eq!(reserve(50, 20), 20);
        assert_eq!(reserve(20, 50), 20);
        assert_eq!(reserve(0, 50), 0);
    }

    // Paths shown, datasets and pools listed

    #[test]
    fn eight_paths_are_shown() {
        let paths: Vec<String> = (1..=10).map(|n| format!("/{n}")).collect();
        let eight = "/1, /2, /3, /4, /5, /6, /7, /8";
        assert_eq!(shown(&[]), "");
        assert_eq!(shown(&paths[..2]), "/1, /2");
        assert_eq!(shown(&paths[..8]), eight);
        assert_eq!(shown(&paths[..9]), format!("{eight} and 1 more"));
        assert_eq!(shown(&paths), format!("{eight} and 2 more"));
    }

    #[test]
    fn a_lineage_goes_up_to_the_pool() {
        assert_eq!(lineage("a/b/c"), ["a/b/c", "a/b", "a"]);
        assert_eq!(lineage("a"), ["a"]);
        assert_eq!(lineage("a/b@s"), ["a/b@s", "a"]);
        assert_eq!(lineage("/dev/x"), ["/dev/x", "/dev", ""]);
    }

    #[test]
    fn wanted_and_their_pools() {
        // autorewritten
        let view = View {
            at: "/run/bko-backup/snap/0".into(),
            root: "/".into(),
            snapshot: true,
            unmounted: false,
        };
        let es = [
            mounted("/media", "tank/media"),
            mounted("/", "rpool/ROOT/ubuntu"),
            unmounted("/data", "rpool/data"),
            entry("/old", "rpool/old", Origin::Hint(hint("rpool/old"))),
            entry("/view", "rpool/view", Origin::View(view.clone())),
            entry("/nested", "rpool/nested", Origin::Nested(view)),
            Entry {
                fstype: "vfat".into(),
                ..mounted("/boot/efi", "/dev/vda1")
            },
        ];
        assert_eq!(
            wanted(&es),
            [
                "rpool",
                "rpool/ROOT",
                "rpool/ROOT/ubuntu",
                "rpool/data",
                "tank",
                "tank/media"
            ]
        );
        let datasets = ["tank/media", "rpool/a", "tank", "rpool@s"].map(String::from);
        assert_eq!(pools(&datasets), ["rpool", "tank"]);
    }

    // What zpool and zfs print

    #[test]
    fn pools_parsed() {
        // autorewritten
        let room = |size, free| PoolRoom { size, free };
        // A name may hold spaces, at its end too; the numbers' are trimmed.
        assert_eq!(
            parse_pools("rpool\t1000\t500\n My Pool \t 2000 \t 0 \r\n"),
            BTreeMap::from([
                ("rpool".to_string(), room(1000, 500)),
                (" My Pool ".to_string(), room(2000, 0)),
            ])
        );
        for bad in [
            "",
            "bad line",
            "p\t1000",
            "p\t1000\t500\t",
            "p\t1000\t-",
            "p\t-\t500",
            "p\t1000\t",
            "p\t1000\t50%",
            "p\t0\t0",
            "p\t18446744073709551616\t5",
        ] {
            assert_eq!(parse_pools(bad), BTreeMap::new(), "{bad:?}");
            // Nor does it undo a good line; of good ones the last counts.
            let p = parse_pools(&format!("p\t9\t8\np\t7\t6\n{bad}\n"));
            assert_eq!(p, BTreeMap::from([("p".to_string(), room(7, 6))]));
        }
    }

    #[test]
    fn datasets_parsed() {
        // autorewritten
        // Mixed lines; spaces kept in a name, trimmed off a value.
        let got = parse_get(
            "rpool\tused\t500\nrpool/enc\tused\t10\nrpool\tquota\t0\n\
             rpool/enc\tquota\t 100 \nrpool\tkeystatus\t-\nrpool\treferenced\t500\n\
             rpool/enc\tkeystatus\tunavailable \n\
             v \tused\t9\nv \tquota\t0\nv \tkeystatus\tavailable\n\
             v \trefreservation\t50\nv \treferenced\t20\n",
        );
        let want = [
            ("rpool", ds(500, 0)),
            (
                "rpool/enc",
                DsFacts {
                    key_loaded: false,
                    referenced: 0,
                    ..ds(10, 100)
                },
            ),
            (
                "v ",
                DsFacts {
                    refreservation: 50,
                    referenced: 20,
                    ..ds(9, 0)
                },
            ),
        ];
        assert_eq!(got, facts(&[], &want).datasets);
    }

    /// Without `used`, `quota` or `keystatus` a dataset is left out; the
    /// other two are 0 then.
    #[test]
    fn a_property_missing_or_unreadable() {
        // autorewritten
        let with = |changed: &str, line: &str| {
            let mut out = String::new();
            for prop in GET_PROPS.split(',') {
                if prop == changed {
                    out += line;
                } else {
                    out += &format!("d\t{prop}\t7\n");
                }
            }
            parse_get(&out).get("d").copied()
        };
        let all = DsFacts {
            refreservation: 7,
            ..ds(7, 7)
        };
        // Every property it reads is asked for.
        assert_eq!(with("", ""), Some(all));

        let none = |p: &str| match p {
            "used" => DsFacts { used: 0, ..all },
            "quota" => DsFacts { quota: 0, ..all },
            "refreservation" => DsFacts {
                refreservation: 0,
                ..all
            },
            _ => DsFacts {
                referenced: 0,
                ..all
            },
        };
        for prop in ["used", "quota", "refreservation", "referenced"] {
            for zero in ["-", "none", "0"] {
                let line = format!("d\t{prop}\t{zero}\n");
                assert_eq!(with(prop, &line), Some(none(prop)), "{line:?}");
            }
            let needed = matches!(prop, "used" | "quota");
            let without = (!needed).then(|| none(prop));
            for line in [
                String::new(),
                format!("d\t{prop}\tx\n"),
                format!("d\t{prop}\t7\t-\n"),
                format!("d\t {prop}\t7\n"),
                // The last value counts, a bad one too.
                format!("d\t{prop}\t7\nd\t{prop}\t7%\n"),
            ] {
                assert_eq!(with(prop, &line), without, "{line:?}");
            }
        }
        assert_eq!(with("keystatus", ""), None);
    }

    // Which datasets can be snapshotted

    #[test]
    fn room_rules() {
        // autorewritten
        let pool = |size, free, pct| pool_room_ok(&PoolRoom { size, free }, pct);
        assert!(pool(100, 10, 10));
        assert!(!pool(100, 9, 10));
        assert!(!pool(1001, 100, 10), "no rounding");
        assert!(pool(100, 0, 0));
        assert!(pool(0, 0, 10));
        assert!(quota_ok(1000, 0, 10));
        assert!(quota_ok(90, 100, 10));
        assert!(!quota_ok(91, 100, 10));
        assert!(!quota_ok(901, 1001, 10), "no rounding");
        assert!(!quota_ok(120, 100, 10));
        assert!(quota_ok(120, 100, 0));
        // Nothing overflows.
        let max = u64::MAX;
        assert!(pool(max, max, 100) && !pool(max, max, 101));
        assert!(!pool(max, max / 20, 10) && !pool(max, max, max));
        assert!(quota_ok(0, max, 100) && !quota_ok(0, max, 101));
        assert!(!quota_ok(max - max / 20, max, 10) && !quota_ok(0, max, max));
    }

    #[test]
    fn plain_names() {
        // autorewritten
        for d in [
            "rpool",
            "rpool/ROOT/ubuntu_abc",
            "tank/a.b-c:d",
            "tank/My Data",
            "tank/ odd ",
            "tank/-b",
            "tank/..b",
        ] {
            assert!(plain(d), "{d:?}");
            assert_eq!(refused(d), None, "{d:?}");
        }
        for d in [
            "", "-o", "/x", "/", "a/", "a//b", "a@s", "a#b", "a/../b", "a/..", "a/./b", ".",
            "a\0b", "a\nb", "a\tb",
        ] {
            assert!(!plain(d), "{d:?}");
            let why = "its name isn't one `zfs` can be given";
            assert_eq!(refused(d), Some(why), "{d:?}");
        }
    }

    /// A snapshot's name may be 255 bytes with its dataset's, bytes and not
    /// characters.
    #[test]
    fn long_names() {
        // autorewritten
        let fits = format!("rpool/{}", "x".repeat(219));
        let snap = crate::sweep::snap_name("20261216-101500-99");
        assert_eq!(format!("{fits}@{snap}").len(), 255);
        assert_eq!(refused(&fits), None);
        let too_long = Some("its name is too long for a snapshot of it (ZFS takes 255 bytes)");
        assert_eq!(refused(&format!("{fits}x")), too_long);
        assert_eq!(refused(&format!("rpool/{}", "é".repeat(110))), too_long);
        // One that is both is said not to be a name.
        assert!(refused(&format!("{fits}@x")).unwrap().contains("isn't one"));
    }

    /// The plan holds to that length, by the byte.
    #[test]
    fn a_name_too_long_is_read_live() {
        // autorewritten
        let fits = format!("p/{}", "x".repeat(223));
        let long = format!("{fits}x");
        let f = facts(
            &[("p", 500)],
            &[("p", ds(0, 0)), (&fits, ds(0, 0)), (&long, ds(0, 0))],
        );
        let p = plan10(&[mounted("/fits", &fits), mounted("/long", &long)], &f);
        assert_eq!(p.groups[0].names(), [fits.as_str()]);
        assert_eq!(
            p.said,
            [format!(
                "ZFS dataset {long} (/long): read live: its name is too long for a snapshot of it (ZFS takes 255 bytes)"
            )]
        );
    }

    /// Each thing that keeps a dataset from being snapshotted, and which
    /// one is said when two do.
    #[test]
    fn datasets_read_live() {
        // autorewritten
        let locked = DsFacts {
            key_loaded: false,
            ..ds(10, 0)
        };
        let f = facts(
            &[("p", 500)],
            &[
                ("p", ds(95, 100)),
                ("p@s", ds(0, 0)),
                ("p/full", ds(91, 100)),
                ("p/full/mid", ds(0, 0)),
                ("p/full/mid/low", ds(0, 0)),
                ("p/full/locked", locked),
                (
                    "p/locked",
                    DsFacts {
                        quota: 10,
                        ..locked
                    },
                ),
                ("p/lost/full", ds(120, 100)),
                ("p/lost/d", ds(0, 0)),
                ("p/full/lost/d", ds(0, 0)),
            ],
        );
        let quota = |whose: &str, used: u64| {
            format!(
                "{whose} has less than 10% left ({used} of 100 bytes used; a snapshot counts against it)"
            )
        };
        let key = "it is encrypted and its key isn't loaded";
        for (d, why) in [
            ("p@s", "its name isn't one `zfs` can be given"),
            ("p/unknown", "its room couldn't be read"),
            ("p/locked", key),
            ("p/full/locked", key),
            ("p", &quota("its quota", 95)),
            // The nearest of two, and one not next to it.
            ("p/full", &quota("its quota", 91)),
            (
                "p/full/mid/low",
                &quota("the quota of p/full, above it,", 91),
            ),
            // A full quota below unread facts, and above them.
            ("p/lost/full", &quota("its quota", 120)),
            ("p/lost/d", "the room of p/lost, above it, couldn't be read"),
            (
                "p/full/lost/d",
                "the room of p/full/lost, above it, couldn't be read",
            ),
        ] {
            assert_eq!(why_live(d, &f).as_deref(), Some(why), "{d}");
        }
        // One under a locked dataset tells its own key.
        let f = facts(
            &[("p", 500)],
            &[("p", locked), ("p/open", ds(90, 100)), ("p/o k", ds(0, 0))],
        );
        assert_eq!(why_live("p/open", &f), None);
        assert_eq!(why_live("p/o k", &f), None);
    }

    // Plan

    #[test]
    fn nothing_to_plan() {
        assert_eq!(plan10(&[], &Facts::default()), Planned::default());
    }

    /// One snapshot per pool, the pools in the tree's order; one that gets
    /// none takes no index.  A dataset nothing mounts is in the snapshot,
    /// or (read live) mounted read-only and said.
    #[test]
    fn planned() {
        // autorewritten
        let es = [
            unmounted("/low", "low/a"),
            mounted("/z", "z/a"),
            unmounted("/gone", "gone/a"),
            mounted("/a", "a/a"),
            unmounted("/z/b", "z/b"),
            unmounted("/z/c", "z/c"),
            mounted("/z/d", "z/d"),
            mounted("/low/b", "low/b"),
        ];
        let f = facts(
            &[("low", 99), ("z", 100), ("gone", 500), ("a", 500)],
            &[
                ("gone", ds(0, 0)),
                ("z", ds(0, 0)),
                ("z/a", ds(0, 0)),
                ("z/b", ds(0, 0)),
                ("a", ds(0, 0)),
                ("a/a", ds(0, 0)),
            ],
        );
        let at = |path: &str, dataset: &str, unmounted| Ds {
            path: path.into(),
            dataset: dataset.into(),
            unmounted,
        };
        let low = "less than 10% of the pool is free (99 of 1000 bytes)";
        let unread = "its room couldn't be read";
        let read_only = "which nothing mounts, is mounted read-only for the backup instead of its snapshot: until the run ends, the system can't mount it itself";
        let p = plan10(&es, &f);
        assert_eq!(
            p.groups,
            [
                PoolPlan {
                    pool: "z".into(),
                    datasets: vec![at("/z", "z/a", false), at("/z/b", "z/b", true)],
                },
                PoolPlan {
                    pool: "a".into(),
                    datasets: vec![at("/a", "a/a", false)],
                },
            ]
        );
        assert_eq!(
            p.reads,
            [
                ("/low", live(low)),
                ("/low/b", live(low)),
                ("/z", Decision::Snapshot(0)),
                ("/z/b", Decision::Snapshot(0)),
                ("/z/c", live(unread)),
                ("/z/d", live(unread)),
                ("/gone", live(unread)),
                ("/a", Decision::Snapshot(1)),
            ]
            .map(|(path, how)| (path.to_string(), how))
            .into()
        );
        assert_eq!(
            p.said,
            [
                format!("ZFS pool low (/low, /low/b): read live: {low}"),
                format!("ZFS dataset low/a (/low), {read_only}"),
                format!("ZFS dataset z/c (/z/c): read live: {unread}"),
                format!("ZFS dataset z/c (/z/c), {read_only}"),
                format!("ZFS dataset z/d (/z/d): read live: {unread}"),
                format!("ZFS dataset gone/a (/gone): read live: {unread}"),
                format!("ZFS dataset gone/a (/gone), {read_only}"),
            ]
        );
    }

    /// What has a whole pool read live, and which one is said when two do.
    #[test]
    fn pools_read_live() {
        // autorewritten
        let f = facts(&[("p", 500)], &[("p", ds(0, 0)), ("p/d", ds(0, 0))]);
        let first = |n: usize, f: &Facts| {
            // Entries count, not datasets.
            let es: Vec<Entry> = (0..n).map(|n| mounted(&format!("/{n}"), "p/d")).collect();
            let p = plan10(&es, f);
            assert_eq!(p.groups.is_empty(), !p.said.is_empty());
            assert!(p.said.len() <= 1, "one line for the pool: {:?}", p.said);
            p.said.into_iter().next().unwrap_or_default()
        };
        assert_eq!(first(DATASETS_MAX, &f), "");
        let many = "ZFS pool p (/0, /1, /2, /3, /4, /5, /6, /7 and 993 more): read live: \
                    more than 1000 of its datasets are in the tree (1001)";
        assert_eq!(first(1001, &f), many);

        let mut unknown = Facts::default();
        assert_eq!(
            first(2, &unknown),
            "ZFS pool p (/0, /1): read live: the pool's room couldn't be read"
        );
        assert_eq!(first(1001, &unknown), many);
        // The sweep left a busy snapshot in the pool.
        let busy = "a run's leftover snapshot p/x@bko-backup-20261221-101500 is busy";
        unknown.held.insert("p".into(), busy.into());
        assert_eq!(
            first(1, &unknown),
            format!("ZFS pool p (/0): read live: {busy}")
        );
        assert!(first(1001, &unknown).ends_with(busy));
    }

    /// Each margin is its own.
    #[test]
    fn two_margins() {
        // autorewritten
        let e = mounted("/", "p");
        let f = facts(&[("p", 300)], &[("p", ds(80, 100))]);
        let groups = |free_pct, quota_pct| plan(&[&e], &f, free_pct, quota_pct).groups.len();
        assert_eq!(groups(30, 20), 1);
        assert_eq!(groups(31, 20), 0);
        assert_eq!(groups(30, 21), 0);

        // A refreservation is held to the pool's: it leaves 20% here.
        let f = facts(&[("p", 500)], &[("p", reserving(300))]);
        let groups = |free_pct, quota_pct| plan(&[&e], &f, free_pct, quota_pct).groups.len();
        assert_eq!(groups(20, 30), 1);
        assert_eq!(groups(21, 0), 0);
    }

    /// Each snapshot takes its refreservation's bytes out of the pool's
    /// free space, once; one that would leave too little is read live, and
    /// a smaller one after it may fit.
    #[test]
    fn refreservations() {
        // autorewritten
        let es = [
            mounted("/a", "p/a"),
            mounted("/a2", "p/a"),
            mounted("/big", "p/big"),
            mounted("/locked", "p/locked"),
            mounted("/rest", "p/rest"),
            mounted("/plain", "p/plain"),
            mounted("/one", "p/one"),
            mounted("/q", "q/a"),
        ];
        let f = facts(
            &[("p", 500), ("q", 500)],
            &[
                ("p", ds(0, 0)),
                ("p/a", reserving(300)),
                ("p/big", reserving(600)),
                (
                    "p/locked",
                    DsFacts {
                        key_loaded: false,
                        ..reserving(100)
                    },
                ),
                ("p/rest", reserving(100)),
                ("p/plain", ds(400, 0)),
                ("p/one", reserving(1)),
                ("q", ds(0, 0)),
                ("q/a", reserving(400)),
            ],
        );
        let p = plan10(&es, &f);
        assert_eq!(p.groups[0].paths(), ["/a", "/a2", "/rest", "/plain"]);
        assert_eq!(p.groups[1].paths(), ["/q"], "a pool has its own room");
        let takes = |reserve: u64, left: u64| {
            format!(
                "read live: its refreservation would take {reserve} bytes of the pool's free space at its snapshot, leaving {left} of 1000 bytes (less than 10%)"
            )
        };
        assert_eq!(
            p.said,
            [
                format!("ZFS dataset p/big (/big): {}", takes(600, 0)),
                "ZFS dataset p/locked (/locked): read live: it is encrypted and its key isn't loaded".into(),
                format!("ZFS dataset p/one (/one): {}", takes(1, 99)),
            ]
        );
    }

    /// Of two entries at one path the later one's reading counts; both stay
    /// in the snapshot.
    #[test]
    fn a_path_twice() {
        // autorewritten
        let es = [
            mounted("/x", "p/a"),
            mounted("/x", "p/b"),
            mounted("/x", "p/lost"),
        ];
        let f = facts(
            &[("p", 500)],
            &[("p", ds(0, 0)), ("p/a", ds(0, 0)), ("p/b", ds(0, 0))],
        );
        assert_eq!(plan10(&es[..2], &f).reads["/x"], Decision::Snapshot(0));
        let p = plan10(&es, &f);
        assert_eq!(p.groups[0].paths(), ["/x", "/x"]);
        assert_eq!(p.reads["/x"], live("its room couldn't be read"));
    }
}
