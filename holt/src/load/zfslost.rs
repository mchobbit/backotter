//! What no backup has of an imported ZFS pool: a volume (a virtual machine's
//! disk), and a dataset that was mounted nowhere when the dump was made, such as
//! another boot environment.
//!
//! A restore makes the pool anew, so all of that goes at once, with its
//! snapshots (which the dump doesn't have).  Where a target that this run wipes
//! has a device of the pool right now, the plan is refused, `only_copy`: one
//! problem for each pool, that names all, until `--accept-empty` names the pool,
//! one of its devices, or each of those or what they are under (`problems`).
//! Onto another disk there are the notes alone (`Builder::unmounted_note`, and
//! commands.rs's on each volume).  Not refused, but named in a note, is a dataset
//! that holds as good as nothing (`SMALL`), and a clone with as good as nothing of
//! its own (`OWN`).  Not a pool of a system whose backup is its own tree: its disk
//! or the pool has a refusal of its own (unbacked.rs `outside`, `kept_pools`), nor
//! one in a layout of bko-backup's, which lists what isn't in the backup itself
//! (left_out.rs).

use super::codes::{Problem, ProblemCode};
use super::commands::{Builder, imported_guid, pool_devices, zvols_of};
use super::layout::Layout;
use super::rootmeta;
use super::target::{Mapping, System};
use super::{Options, unbacked};
use crate::json::{Obj, Value};
use crate::other::Family;
use crate::report::human;
use crate::sys::Sys;

/// The most that a dataset may refer to and not be refused: just over what an
/// empty one does (96 KiB, encrypted 192 KiB, on 28 recorded pools).
const SMALL: u64 = 256 << 10;
/// The most that a clone may have of its own and not be refused: it is a
/// snapshot in all but name.
const OWN: u64 = 1 << 20;
/// How many a note names.
const NAMED: usize = 10;

/// A volume, or a dataset that was mounted nowhere, that no backup has.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Set {
    name: String,
    volume: bool,
    /// What it refers to, and a volume's size.
    bytes: Option<u64>,
    size: Option<u64>,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// It may be the only copy of what is in it.
    Lost,
    /// `SMALL`.
    Small,
    /// `OWN`.
    Clone,
}

impl Set {
    /// It, in a list.
    fn shown(&self) -> String {
        let used = self.bytes.map(human);
        let of = match (self.volume, self.size.map(human), used) {
            (true, Some(size), Some(used)) => format!(" ({size}, {used} of it used)"),
            (_, _, Some(used)) => format!(" ({used})"),
            _ => String::new(),
        };
        let what = if self.volume { "volume" } else { "dataset" };
        format!("{what} {}{of}", self.name)
    }
}

/// What no backup has of LAYOUT's pools.
fn sets(layout: &Layout) -> Vec<Set> {
    if layout.v.get(rootmeta::KEY).is_some()
        || !layout.arr(&["storage", "left_out"]).is_empty()
        || crate::covered::tree_of(&layout.v).is_some()
    {
        return Vec::new();
    }
    let number = |d: &Value, k: &str| d.get(k).and_then(Value::as_u64);
    let all = layout.arr(&["storage", "zfs", "tools", "datasets"]).iter();
    let set = |d: &Value| {
        let name = d.get_str("name")?.to_string();
        let (bytes, used) = (number(d, "referenced"), number(d, "used"));
        let volume = d.get_str("type") == Some("volume");
        if !volume && (d.get_str("type"), d.get_str("mounted")) != (Some("filesystem"), Some("no"))
            || is_source(layout, &name)
            || volume && (for_system(layout, &name) || volume_read(layout, &name))
        {
            return None;
        }
        let cloned = d.get_str("origin").is_some_and(|o| !matches!(o, "" | "-"));
        let kind = if cloned && used.is_some_and(|u| u <= OWN) {
            Kind::Clone
        } else if !volume && bytes.is_some_and(|b| b <= SMALL) {
            Kind::Small
        } else {
            Kind::Lost
        };
        let size = number(d, "volsize").filter(|_| volume);
        Some(Set {
            name,
            volume,
            bytes,
            size,
            kind,
        })
    };
    all.filter_map(set).collect()
}

/// Whether the backup has dataset NAME.
fn is_source(layout: &Layout, name: &str) -> bool {
    let mut sources = layout.arr(&["storage", "backup_sources"]).iter();
    sources.any(|b| [b.get_str("source"), b.str_at(&["mount", "device"])].contains(&Some(name)))
}

/// Whether volume NAME is the system's for swap, or for illumos' crash dumps
/// (the dump has no word of dumpadm's: by its name, the installer's).
fn for_system(layout: &Layout, name: &str) -> bool {
    let is = |spec: &str| {
        let spec = spec.strip_prefix("/dev/zvol/");
        spec.is_some_and(|x| x == name || x.strip_prefix("dsk/") == Some(name))
    };
    let mut fstab = layout.arr(&["storage", "fstab"]).iter();
    let vfstab = layout.str_at(&["storage", "vfstab"]).unwrap_or_default();
    let mut vfstab = vfstab
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>());
    let dump = name.split_once('/').is_some_and(|(_, x)| x == "dump");
    fstab.any(|e| e.get_str("type") == Some("swap") && e.get_str("spec").is_some_and(is))
        || vfstab.any(|l| l.get(3) == Some(&"swap") && is(l[0]))
        || dump && Family::of_layout(&layout.v) == Some(Family::Illumos)
}

/// Whether the backup has all that is on volume NAME, or load makes it again
/// (swap, and Ubuntu's rpool/keystore, whose LUKS container was open: its new key
/// goes there, commands.rs `keystores`).
fn volume_read(layout: &Layout, name: &str) -> bool {
    let pool = name.split('/').next().unwrap_or_default();
    let mut devs = zvols_of(layout, pool).into_iter();
    devs.any(|(dev, of)| of == name && all_read(layout, &dev, 0))
}

/// The same of what is on device DEV: that was mounted (what of it is in no
/// backup was left out on purpose), or in use as swap.
fn all_read(layout: &Layout, dev: &str, depth: usize) -> bool {
    let Some(d) = layout.device(dev).filter(|_| depth < 8) else {
        return false;
    };
    let on = |k: &str| {
        let mut all = layout.arr(&["storage", k]).iter();
        all.any(|e| e.get_str("device") == Some(dev))
    };
    if d.str_at(&["content", "type"]) == Some("swap") || on("mounts") || on("backup_sources") {
        return true;
    }
    let parts = d.arr_at(&["partitions"]).iter().map(|p| p.get_str("name"));
    let over = ["md_arrays", "dm_devices"].into_iter();
    let over = over.flat_map(|k| layout.arr(&["storage", k]));
    let over = over.filter_map(|x| x.get_str("name"));
    let over = over.filter(|x| layout.slaves(x).iter().any(|s| s == dev));
    let on: Vec<&str> = parts.flatten().chain(over).collect();
    !on.is_empty() && on.iter().all(|x| all_read(layout, x, depth + 1))
}

/// Whether NAME, `--accept-empty`'s, is dataset SET, or what that is under.  Not a
/// name that a device or an LV has too: it answers for that.
fn names(layout: &Layout, name: &str, set: &str) -> bool {
    let below = set.strip_prefix(name);
    below.is_some_and(|x| x.is_empty() || x.starts_with('/')) && !unbacked::is_device(layout, name)
}

/// The devices of LAYOUT's imported pool P, by each name that `--accept-empty`
/// takes.
fn device_names(layout: &Layout, on: &[String]) -> Vec<String> {
    let names = |d: &String| {
        let first = unbacked::lv_name(layout, d).unwrap_or_else(|| d.clone());
        std::iter::once(first).chain(unbacked::names_of(layout, d))
    };
    on.iter().flat_map(names).collect()
}

/// LAYOUT's imported pools that have something that no backup has, each with its
/// devices.
fn pools(layout: &Layout) -> Vec<(&Value, Vec<String>, Vec<Set>)> {
    let mut all = sets(layout);
    all.retain(|x| x.kind == Kind::Lost);
    let pools = layout.arr(&["storage", "zfs", "tools", "imported_pools"]);
    let of = pools.iter().filter_map(|p| {
        let name = p.get_str("name")?;
        let its = all
            .iter()
            .filter(|x| x.name.split('/').next() == Some(name));
        let its: Vec<Set> = its.cloned().collect();
        let (on, _) = pool_devices(layout, p);
        // (One in a raw volume comes back with its bytes.)
        let raw = !on.is_empty() && on.iter().all(|d| unbacked::in_a_raw_volume(layout, d));
        (!its.is_empty() && !raw).then_some((p, on, its))
    });
    of.collect()
}

/// Whether `--accept-empty` NAME answers for something that `problems` may ask
/// about.
pub(crate) fn accepts(layout: &Layout, name: &str) -> bool {
    pools(layout).iter().any(|(_, on, sets)| {
        device_names(layout, on).iter().any(|n| n == name)
            || sets.iter().any(|x| names(layout, name, &x.name))
    })
}

/// A plan problem, `only_copy`, for each imported pool with something that no
/// backup has, where a target that this run wipes has one of its devices right
/// now: load makes the pool again under its GUID (but on illumos), and each device
/// with another, so by that it is the one that the dump found, or it can't be told
/// (`undated`).  FAM: the system load runs on (None: Linux).
pub(super) fn problems(
    fam: Option<Family>,
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
) -> Vec<Problem> {
    // DECISION(only-copy-rule): a restore onto a disk that holds something right now that the dump
    // knows of and the backup is known to lack is refused, until --accept-empty names it or
    // --leave-out-disk leaves its disk out; ZFS volumes and datasets are included. Alternative: a
    // rule for each kind that was thought of, and for the others only a note. User, 2026-12-28.
    if !super::target::partition_runs(layout, opts, system, sys, mapping) {
        return Vec::new();
    }
    let wiped = unbacked::wiped(layout, sys, system, mapping);
    let asked = pools(layout).into_iter().filter_map(|(p, on, mut sets)| {
        let devs = device_names(layout, &on);
        let given = |n: &String| devs.contains(n);
        sets.retain(|x| !opts.accept_empty.iter().any(|n| names(layout, n, &x.name)));
        if sets.is_empty() || opts.accept_empty.iter().any(given) {
            return None;
        }
        let (t, held) = unbacked::pool_now(fam, layout, sys, &wiped, &on)?;
        Some(problem(
            layout,
            p,
            &devs[0],
            &sets,
            &t.path(),
            &t.b.name,
            held,
        ))
    });
    asked.collect()
}

/// `problems`' of pool P, whose first device is DEV, with SETS, of which target ON
/// (its path; NAME) has a device as HELD says.
fn problem(
    layout: &Layout,
    p: &Value,
    dev: &str,
    sets: &[Set],
    on: &str,
    name: &str,
    held: Result<(String, unbacked::Is), String>,
) -> Problem {
    let pool = p.get_str("name").unwrap_or_default();
    let guid = imported_guid(p).unwrap_or_default();
    let list: Vec<String> = sets.iter().map(Set::shown).collect();
    let volumes = sets.iter().any(|x| x.volume);
    let idle = sets.iter().any(|x| !x.volume);
    let why = match (volumes, idle) {
        (true, true) => {
            "a backup has files, not volumes, and those datasets were mounted nowhere when the dump was made"
        }
        (true, false) => "a backup has files, not volumes",
        _ if sets.len() == 1 => "it was mounted nowhere when the dump was made",
        _ => "they were mounted nowhere when the dump was made",
    };
    let (it, copy) = match sets.len() {
        1 => ("it", "its only copy"),
        _ => ("them", "their only copy"),
    };
    let what = format!("no backup has its {} ({why})", list.join(", "));
    // (By the pool's name, if that is all and can be given.)
    let short = [pool, dev]
        .into_iter()
        .find(|n| super::layout_name(n) && (*n == dev || !unbacked::is_device(layout, n)));
    let short = short.unwrap_or(dev);
    let accept = format!(
        "give --accept-empty {short} to restore onto {on} without {it} (or the name of a volume or dataset, for that and what is below it)"
    );
    let way = (!volumes).then(|| format!("mount {it}"));
    let todo = match &way {
        Some(way) => {
            format!("{way}, then dump and back up again (or copy off what is in {it}), or")
        }
        None => format!("copy off what you need of {it} (`zfs send`; Proxmox: vzdump), then"),
    };
    let text = match &held {
        Ok((at, is)) => format!(
            "ZFS pool {pool} is on {at} right now{}, and {what}: this {} {copy}, and the restore would erase {it}, with the snapshots; {todo} {accept}",
            is.says,
            if is.sure { "is" } else { "may be" },
        ),
        Err(why) => format!(
            "ZFS pool {pool}: {why}, so it isn't known whether it is still on {on}; {what}: this may be {copy}, and the restore would erase {it}, with the snapshots; copy off what can still be read of {on}, or restore onto another disk, or {accept}"
        ),
    };
    let sets = sets.iter().map(|x| {
        Obj::new()
            .set("name", x.name.as_str())
            .set("kind", if x.volume { "volume" } else { "filesystem" })
            .set("bytes", x.bytes)
            .build()
    });
    let p = Problem::new(ProblemCode::OnlyCopy, text)
        .with("dev", dev)
        .with("target", name)
        .with("type", "zfs")
        .with("mount", "")
        .with("why", "datasets")
        .with("way", way)
        .with("pool", pool)
        .with("guid", guid)
        .with("datasets", Value::Arr(sets.collect()));
    match held {
        Ok((_, is)) if !is.sure => p.with("undated", true),
        Ok(_) => p,
        Err(why) => p.with("unread", why),
    }
}

/// SETS, the first of them, in a note.
fn listed(sets: &[&Set], shown: impl Fn(&Set) -> String) -> String {
    let (first, more) = sets.split_at(sets.len().min(NAMED));
    let first: Vec<String> = first.iter().map(|x| shown(x)).collect();
    match more.len() {
        0 => first.join(", "),
        n => format!("{} and {n} more", first.join(", ")),
    }
}

impl Builder<'_> {
    /// The notes on the datasets that nothing had mounted when the dump was made, so
    /// that no backup has them (audit zfs-8): made empty.  One for those that
    /// `problems` refuses where a target has them, and one each for those that it
    /// doesn't, as they are `SMALL`, or clones with nothing of their OWN.
    pub(crate) fn unmounted_note(&mut self) {
        let sets = sets(self.layout);
        let of = |kind: Kind| -> Vec<&Set> {
            let all = sets.iter();
            all.filter(|x| x.kind == kind && (!x.volume || kind == Kind::Clone))
                .collect()
        };
        let shown = |x: &Set| {
            let size = x.bytes.map(|b| format!(" ({})", human(b)));
            format!("{}{}", x.name, size.unwrap_or_default())
        };
        let mut notes = Vec::new();
        let (lost, small, clones) = (of(Kind::Lost), of(Kind::Small), of(Kind::Clone));
        if !lost.is_empty() {
            notes.push(format!(
                "ZFS datasets that weren't mounted when the dump was made, so the backup has none of their files: {}; they are made empty (mount them, or load their keys, and dump and back up again to have them)",
                listed(&lost, shown)
            ));
        }
        if !small.is_empty() {
            notes.push(format!(
                "ZFS datasets that weren't mounted when the dump was made and take no more room than an empty one, or little more ({} at most): {}; they are made empty, and a restore doesn't ask first, though a few small files may be in one: if so, mount it, then dump and back up again",
                human(SMALL),
                listed(&small, shown)
            ));
        }
        if !clones.is_empty() {
            notes.push(format!(
                "ZFS clones that weren't mounted when the dump was made, and have as good as nothing of their own ({} at most), like a snapshot: {}; the backup has none of their files, and a restore doesn't ask first: to keep one, mount it, then dump and back up again",
                human(OWN),
                listed(&clones, |x| x.name.clone())
            ));
        }
        self.notes.append(&mut notes);
    }
}
