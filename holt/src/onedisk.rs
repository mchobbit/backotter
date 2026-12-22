//! One disk seen by two paths (a SAS disk with two ports, a LUN by two
//! adapters) and no multipath map over them: two whole disks to the kernel.
//! `source open` uses one of them, and the dump records the disk once.

use crate::blockdev::{BlockDev, Kind};
use crate::mounts::Mount;
use crate::sys::Sys;

/// What a whole disk is told by.
pub struct Seen {
    /// `wwn`'s.
    pub wwn: Option<String>,
    pub size: Option<u64>,
    pub serials: Vec<String>,
    /// What it and its partitions hold, in order: their filesystem types,
    /// UUIDs and partition UUIDs.
    pub holds: Vec<Vec<String>>,
}

/// Whether A and B are one disk by two paths: by their WWN, and they hold
/// the same.  A serial number isn't enough: a dock may give each disk in
/// it, a copy too, its own.
pub fn same(a: &Seen, b: &Seen) -> bool {
    a.wwn.is_some()
        && a.wwn == b.wwn
        && a.size == b.size
        && (a.serials.is_empty()
            || b.serials.is_empty()
            || a.serials.iter().any(|s| b.serials.contains(s)))
        && a.holds == b.holds
}

/// The worldwide name of the whole disk KNAME, as READ finds it in sysfs:
/// only a kind no two disks have (a `t10.` one is made of the maker's name
/// and the serial number).
pub fn wwn(read: impl Fn(&str) -> Option<String>, kname: &str) -> Option<String> {
    ["wwid", "device/wwid"]
        .iter()
        .filter_map(|f| read(&format!("/sys/block/{kname}/{f}")))
        .map(|t| t.trim().to_string())
        .find(|t| !t.is_empty())
        .filter(|w| ["naa.", "eui.", "uuid."].iter().any(|p| w.starts_with(p)))
}

/// The disk B, of ALL, as `same` compares it.  None for one that isn't
/// compared: no disk, one udev has no record of (what it holds isn't
/// known), or one a multipath map is over or was (the map is the disk).
fn seen(sys: &Sys, all: &[BlockDev], b: &BlockDev) -> Option<Seen> {
    if b.kind != Kind::Disk || b.parent.is_some() || b.udev.props.is_empty() {
        return None;
    }
    let wwn = wwn(|p| sys.read(p), &b.name)?;
    let tree = tree(all, &b.name);
    let mpath = |h: &String| {
        all.iter()
            .any(|d| d.name == *h && d.dm_uuid.as_deref().is_some_and(|u| u.contains("mpath-")))
    };
    if tree
        .iter()
        .any(|d| d.udev.get("ID_FS_TYPE") == Some("mpath_member") || d.holders.iter().any(mpath))
    {
        return None;
    }
    let holds = tree
        .iter()
        .map(|d| {
            let u = |k: &str| d.udev.get(k).unwrap_or_default().to_string();
            vec![
                u("ID_FS_TYPE"),
                u("ID_FS_UUID"),
                u("ID_FS_UUID_SUB"),
                u("ID_PART_ENTRY_UUID"),
                format!(
                    "{:?} {:?} {}",
                    d.partition_number, d.start_sectors, d.size_bytes
                ),
            ]
        })
        .collect();
    Some(Seen {
        wwn: Some(wwn),
        size: Some(b.size_bytes),
        serials: crate::disksel::linux_serials(sys, b),
        holds,
    })
}

/// The whole disk NAME of ALL, then its partitions.
fn tree<'a>(all: &'a [BlockDev], name: &str) -> Vec<&'a BlockDev> {
    all.iter()
        .filter(|d| d.parent.is_none() && d.name == name)
        .chain(all.iter().filter(|d| d.parent.as_deref() == Some(name)))
        .collect()
}

/// Whether one device holds the same part of disks A and B: a mirror of two
/// disks made or given alike, not one disk by two paths.
fn used_as_two(all: &[BlockDev], a: &str, b: &str) -> bool {
    tree(all, a)
        .iter()
        .zip(tree(all, b))
        .any(|(a, b)| a.holders.iter().any(|h| b.holders.contains(h)))
}

/// ALL (`blockdev::scan`'s) with each disk once: of the paths to one disk,
/// the one the system uses most (what is mounted, held or swapped on), else
/// the first.  The others go, with their partitions, into its `others` and
/// its partitions', and what they hold is then held by it.
pub fn once(sys: &Sys, mut all: Vec<BlockDev>) -> Vec<BlockDev> {
    let disks: Vec<(String, Seen)> = all
        .iter()
        .filter_map(|b| Some((b.name.clone(), seen(sys, &all, b)?)))
        .collect();
    let mut groups: Vec<Vec<&(String, Seen)>> = Vec::new();
    for d in &disks {
        let one = |x: &&(String, Seen)| same(&x.1, &d.1) && !used_as_two(&all, &x.0, &d.0);
        match groups.iter_mut().find(|g| g.iter().all(one)) {
            Some(g) => g.push(d),
            None => groups.push(vec![d]),
        }
    }
    groups.retain(|g| g.len() > 1);
    if groups.is_empty() {
        return all;
    }
    let mounts = sys
        .read("/proc/self/mountinfo")
        .map(|t| crate::mounts::parse_mountinfo(&t))
        .unwrap_or_default();
    let swaps: Vec<String> = sys
        .read("/proc/swaps")
        .map(|t| crate::mounts::parse_swaps(&t))
        .unwrap_or_default()
        .iter()
        .map(|s| crate::load::target::resolve_name(sys, &s.file))
        .collect();
    let uses = |all: &[BlockDev], name: &str| -> usize {
        tree(all, name)
            .iter()
            .map(|d| {
                let path = d.dev_path();
                let at = |m: &&Mount| m.devno == d.devno || m.source.split(':').any(|s| s == path);
                mounts.iter().filter(at).count()
                    + d.holders.len()
                    + usize::from(swaps.contains(&d.name))
            })
            .sum()
    };
    for g in groups {
        let names: Vec<&str> = g.iter().map(|d| d.0.as_str()).collect();
        let mut used = names[0];
        for n in &names[1..] {
            if uses(&all, n) > uses(&all, used) {
                used = n;
            }
        }
        for other in names.iter().filter(|n| **n != used) {
            let pairs: Vec<(BlockDev, String)> = tree(&all, other)
                .into_iter()
                .cloned()
                .zip(tree(&all, used).iter().map(|d| d.name.clone()))
                .collect();
            all.retain(|d| !pairs.iter().any(|(o, _)| o.name == d.name));
            for d in &mut all {
                let mut moved = false;
                for s in &mut d.slaves {
                    if let Some((_, u)) = pairs.iter().find(|(o, _)| o.name == *s) {
                        s.clone_from(u);
                        moved = true;
                    }
                }
                if let Some((o, _)) = pairs.iter().find(|(_, u)| *u == d.name) {
                    d.others.push((o.name.clone(), o.devno.clone()));
                    moved |= !o.holders.is_empty();
                    d.holders.extend(o.holders.iter().cloned());
                }
                if moved {
                    for v in [&mut d.slaves, &mut d.holders] {
                        v.sort_by(|a, b| crate::sys::natural_cmp(a, b));
                        v.dedup();
                    }
                }
            }
        }
    }
    all
}

/// NAME, or the name in DEVS (`once`'s) of the device that NAME is another
/// path to.
pub fn used<'a>(devs: impl IntoIterator<Item = &'a BlockDev>, name: &str) -> String {
    devs.into_iter()
        .find(|d| d.others.iter().any(|o| o.0 == name))
        .map_or_else(|| name.to_string(), |d| d.name.clone())
}

/// MOUNTS with those of another path to one of DEVS (`once`'s) as mounts of
/// that one.
pub fn mounts<'a>(
    devs: impl IntoIterator<Item = &'a BlockDev>,
    mut mounts: Vec<Mount>,
) -> Vec<Mount> {
    for d in devs {
        for (name, devno) in &d.others {
            let other = format!("/dev/{name}");
            for m in &mut mounts {
                if m.devno == *devno {
                    m.devno.clone_from(&d.devno);
                }
                if m.source.split(':').any(|s| s == other) {
                    let named = |s: &str| {
                        if s == other {
                            d.dev_path()
                        } else {
                            s.to_string()
                        }
                    };
                    m.source = m.source.split(':').map(named).collect::<Vec<_>>().join(":");
                }
            }
        }
    }
    mounts
}
