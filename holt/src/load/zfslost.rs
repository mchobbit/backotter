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
//! or the pool has a refusal of its own (unbacked.rs `outside`, `kept_pools`).
//!
//! A mounted dataset that another mount hid is in no backup either, nor is one of a
//! pool that the rescue stick didn't open itself.  And bko-backup has datasets that
//! nothing had mounted, which its layout doesn't say, and lists what it hasn't (`By`).

use super::codes::{Problem, ProblemCode};
use super::commands::{Builder, imported_guid, pool_devices, zvols_of};
use super::layout::Layout;
use super::rootmeta;
use super::target::{Mapping, System, TargetDisk};
use super::{Options, elsewhere, unbacked};
use crate::covered::{self, Hidden};
use crate::json::{Obj, Value};
use crate::other::Family;
use crate::report::human;
use crate::sys::Sys;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The most that a dataset may refer to and not be refused: just over what an
/// empty one does (96 KiB, encrypted 192 KiB, on 28 recorded pools).
pub const SMALL: u64 = 256 << 10;
/// The most that a clone may have of its own and not be refused: it is a
/// snapshot in all but name.
const OWN: u64 = 1 << 20;
/// What versions of bko-backup before 2026-12-29 took for empty, and listed nowhere.
const OLD_SMALL: u64 = 1 << 20;
/// Where the rescue stick has the installed system (bko-stick-backup's `SRC`).
/// (`TrueNAS` imports its pools under another root, /mnt, itself.)
const STICK: &str = "/mnt/bko-src";
/// How many a note names.
const NAMED: usize = 10;

/// A volume, or a dataset that was mounted nowhere or hidden, that no backup has.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Set {
    name: String,
    volume: bool,
    /// A volume on which the dump found a UFS, by a mount or a line of fstab.
    ufs: bool,
    /// It was mounted, and another mount hid it.
    hidden: bool,
    /// It is of a pool that the stick didn't open (`By`), mounted or not.
    beside: bool,
    /// What it refers to.
    bytes: Option<u64>,
    /// How big a volume is (None: a dataset, or the dump doesn't say).
    size: Option<u64>,
    /// What its snapshots hold, about: by our reckoning (`Dump::snapshots`).
    snapshots: u64,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// It may be the only copy of what is in it.
    Lost,
    /// It holds as good as nothing (`SMALL`).
    Small,
    /// As good as nothing, but its snapshots hold more than `OWN`.
    Snapshots,
    /// A clone with as good as nothing of its own (`OWN`).
    Clone,
}

impl Set {
    /// It, in a problem's list.
    fn shown(&self) -> String {
        // autorewritten
        let what = if self.volume { "volume" } else { "dataset" };
        let Some(used) = self.bytes.map(human) else {
            return format!("{what} {}", self.name);
        };
        let room = match self.size {
            Some(size) => format!("{}, {used} of it used", human(size)),
            None => used,
        };
        let hidden = if self.hidden { ", hidden" } else { "" };
        format!("{what} {} ({room}{hidden})", self.name)
    }
}

/// The pool of the dataset or volume NAME.
fn pool_of(name: &str) -> &str {
    name.split('/').next().unwrap_or_default()
}

/// Whether the dataset or volume NAME is TOP, or below it.
fn is_within(name: &str, top: &str) -> bool {
    let rest = name.strip_prefix(top);
    rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// Who made a layout.  bko-backup's and the rescue stick's have `snapshot_root`; the
/// stick's has the pools that it opened, one at least, under its own root (`altroot`:
/// `STICK`).
struct By<'a> {
    /// bko-backup did.
    tool: bool,
    /// The pools that were imported beside the stick's: it read nothing of them but
    /// what is a source of the backup.
    beside: Vec<&'a str>,
    /// What isn't in the backup, in words (left_out.rs asks).  bko-backup writes it
    /// always; before 2026-12-29, only where there was something.
    list: Option<Vec<&'a str>>,
}

impl<'a> By<'a> {
    fn of(layout: &'a Layout) -> Self {
        // autorewritten
        let list = layout.v.at(&["storage", "left_out"]);
        let list = list.and_then(Value::as_array);
        let pools = layout.arr(&["storage", "zfs", "tools", "imported_pools"]);
        let opened = |p: &Value| p.str_at(&["properties", "altroot"]) == Some(STICK);
        let stick = pools.iter().any(opened);
        let beside = pools.iter().filter(|p| stick && !opened(p));
        Self {
            tool: !stick && (list.is_some() || layout.v.get(rootmeta::KEY).is_some()),
            beside: beside.filter_map(|p| p.get_str("name")).collect(),
            list: list.map(|l| l.iter().filter_map(Value::as_str).collect()),
        }
    }

    /// Whether bko-backup read dataset D, unmounted: it does so where a restore mounts D
    /// again, and makes no backup where it can't, unless D is left out (in the list).
    fn read(&self, d: &Value) -> bool {
        let at = d.get_str("mountpoint").unwrap_or_default();
        self.tool
            && d.get_str("canmount").unwrap_or("on") == "on"
            && at.starts_with('/')
            && d.get_str("keystatus") != Some("unavailable")
    }

    /// Whether the list, if there is one, settles SET: it has it, so that is asked about, or
    /// it hasn't, because SET is in the backup.  Not so for what an older version passed
    /// over in silence (`OLD_SMALL`): that is settled only where the list does name it.
    fn answers(&self, set: &Set) -> bool {
        // autorewritten
        let Some(list) = &self.list else {
            return false;
        };
        let passed_over = !set.volume && set.bytes.is_some_and(|b| b <= OLD_SMALL);
        let names_it = |line: &&str| {
            // ("ZFS dataset tank/x (/its/mountpoint)": all below it is left out too.)
            let left_out = line.strip_prefix("ZFS dataset ");
            let left_out = left_out.and_then(|l| l.split(" (").next());
            left_out.is_some_and(|top| is_within(&set.name, top))
        };
        !passed_over || list.iter().any(names_it)
    }
}

/// The datasets, and the devices, whose mount another hid when LAYOUT was dumped, so
/// that no backup has all their files (load/covered.rs).
fn hidden(layout: &Layout) -> (BTreeSet<String>, BTreeSet<String>) {
    // autorewritten
    if Family::of_layout(&layout.v).is_some() {
        return hidden_by_order(layout);
    }
    let (mut datasets, mut devices) = (BTreeSet::new(), BTreeSet::new());
    let mut hidden = Hidden::of(&layout.v);
    if hidden.found.is_empty() {
        return (datasets, devices);
    }
    // (Not one that was read at another place.)
    let settled = elsewhere::settle(layout, &mut hidden);
    let v = &settled.as_ref().map_or(layout, |(l, _)| l).v;
    for group in covered::groups(v.arr_at(&["storage", "mounts"]), &hidden.found) {
        let mount = group[0].0;
        if mount.get_str("fstype") == Some("zfs") {
            datasets.extend(mount.get_str("source").map(str::to_string));
        } else {
            devices.extend(covered::devices(v, mount).into_iter().map(str::to_string));
        }
    }
    (datasets, devices)
}

/// `hidden` of `FreeBSD` and illumos, which list their mounts in the order that they were
/// made.  (Not hidden by a unionfs, nor by a nullfs of itself: `covers`.)
fn hidden_by_order(layout: &Layout) -> (BTreeSet<String>, BTreeSet<String>) {
    // autorewritten
    let mounts = layout.arr(&["storage", "mounts"]);
    let covered = |i: usize| crate::other::freebsd::is_covered(mounts, i);
    // What was seen, if only at one of its places.
    let seen = mounts.iter().enumerate().filter(|(i, _)| !covered(*i));
    let seen: BTreeSet<&str> = seen.filter_map(|(_, m)| m.get_str("source")).collect();
    // What the backup mounts itself: another boot environment.
    let sources = layout.arr(&["storage", "backup_sources"]).iter();
    let mounted: BTreeSet<&str> = sources
        .filter_map(|b| b.str_at(&["mount", "device"]))
        .collect();
    let (mut datasets, mut devices) = (BTreeSet::new(), BTreeSet::new());
    for mount in mounts {
        let Some(source) = mount.get_str("source") else {
            continue;
        };
        if seen.contains(source) || mounted.contains(source) {
            continue;
        }
        let zfs = mount.get_str("fstype") == Some("zfs");
        let hidden = if zfs { &mut datasets } else { &mut devices };
        hidden.insert(source.to_string());
    }
    (datasets, devices)
}

/// What no backup has of LAYOUT's pools.
fn sets(layout: &Layout) -> Vec<Set> {
    if covered::tree_of(&layout.v).is_some() {
        return Vec::new();
    }
    let all = layout.arr(&["storage", "zfs", "tools", "datasets"]);
    let dump = Dump::of(layout, all);
    all.iter().filter_map(|d| dump.missing(d)).collect()
}

/// What tells of each dataset whether a backup has it, worked out once for all.
struct Dump<'a> {
    layout: &'a Layout,
    by: By<'a>,
    /// The datasets that another mount hid (`hidden`).
    hidden_sets: BTreeSet<String>,
    /// The devices of any other filesystem that another mount hid.
    hidden_devices: BTreeSet<String>,
    /// What those right below each dataset take in all, with the room kept for them.
    below: BTreeMap<&'a str, u64>,
}

impl<'a> Dump<'a> {
    /// LAYOUT's, with ALL its datasets.
    fn of(layout: &'a Layout, all: &'a [Value]) -> Self {
        // autorewritten
        let mut below: BTreeMap<&str, u64> = BTreeMap::new();
        for d in all {
            let above = d.get_str("name").and_then(|n| n.rsplit_once('/'));
            if let (Some((above, _)), Some(used)) = (above, d.get_u64("used")) {
                let sum = below.entry(above).or_default();
                *sum = sum.saturating_add(used.max(kept_for(d, "reservation")));
            }
        }
        let (hidden_sets, hidden_devices) = hidden(layout);
        Self {
            layout,
            by: By::of(layout),
            hidden_sets,
            hidden_devices,
            below,
        }
    }

    /// Dataset or volume D, if no backup has it.
    fn missing(&self, d: &Value) -> Option<Set> {
        // autorewritten
        let name = d.get_str("name")?;
        let volume = d.get_str("type") == Some("volume");
        let ufs = volume && d.get("ufs").is_some_and(|u| !u.is_null());
        let hidden = self.hidden_sets.contains(name)
            || ufs && self.hidden_devices.iter().any(|x| is_on_volume(d, x, name));
        let beside = self.by.beside.contains(&pool_of(name));
        let snapshots = self.snapshots(d, name);
        // (`holds_none` is for one that isn't mounted, and a hidden one was.)
        let none = !hidden && !volume && crate::report::holds_none(d);
        let nothing_lost = if volume {
            for_system(self.layout, name)
                || volume_read(self.layout, name, &self.hidden_devices, beside)
        } else {
            let idle = || d.get_str("mounted") == Some("no") && !self.by.read(d);
            let unread = hidden || beside || idle();
            d.get_str("type") != Some("filesystem") || !unread || none && snapshots <= OWN
        };
        if nothing_lost || !hidden && is_source(self.layout, name, beside) {
            return None;
        }
        let set = Set {
            name: name.to_string(),
            volume,
            ufs,
            hidden: hidden && !beside,
            beside,
            bytes: d.get_u64("referenced"),
            size: d.get_u64("volsize").filter(|_| volume),
            snapshots,
            kind: kind(d, volume, none, snapshots),
        };
        (!self.by.answers(&set)).then_some(set)
    }

    /// What the snapshots of dataset D, NAME, hold, about: they may have what it doesn't
    /// any more.  That is the rest of `used`, by our reckoning, so this only makes a note,
    /// and refuses nothing.  In a pool's own dataset the rest has ZFS's own data too, so
    /// for that one the dump has ZFS's word.
    fn snapshots(&self, d: &Value, name: &str) -> u64 {
        // autorewritten
        if !name.contains('/') {
            return d.get_u64("usedbysnapshots").unwrap_or(0);
        }
        let own = d.get_u64("referenced").unwrap_or(0);
        let own = own.max(kept_for(d, "refreservation"));
        let below = self.below.get(name).copied().unwrap_or(0);
        let used = d.get_u64("used").unwrap_or(0);
        used.saturating_sub(own.saturating_add(below))
    }
}

/// How much of a loss D is, a VOLUME or a dataset; NONE: it is known to hold no file.  Its
/// snapshots hold SNAPSHOTS.
fn kind(d: &Value, volume: bool, none: bool, snapshots: u64) -> Kind {
    // autorewritten
    let at_most = |key: &str, most: u64| d.get_u64(key).is_some_and(|n| n <= most);
    let cloned = d.get_str("origin").is_some_and(|o| !matches!(o, "" | "-"));
    if cloned && at_most("used", OWN) {
        Kind::Clone
    } else if volume || !none && !at_most("referenced", SMALL) {
        Kind::Lost
    } else if snapshots > OWN {
        Kind::Snapshots
    } else {
        Kind::Small
    }
}

/// The room that dataset D keeps by its property KEY, `reservation` (it and all below it;
/// in the `used` of the one above it alone) or `refreservation` (it alone).
fn kept_for(d: &Value, key: &str) -> u64 {
    let kept = d.str_at(&["properties", key, "value"]);
    kept.and_then(|x| x.parse().ok()).unwrap_or(0)
}

/// Whether the backup has dataset NAME.  BESIDE: of a pool that the stick didn't open
/// (`By`): the dump has a source for each boot environment there too, but the stick mounts,
/// and so reads, only those of the pools that it opened.
fn is_source(layout: &Layout, name: &str, beside: bool) -> bool {
    // autorewritten
    let has_it = |b: &Value| {
        let path = Path::new(b.get_str("path").unwrap_or_default());
        let named = [b.get_str("source"), b.str_at(&["mount", "device"])].contains(&Some(name));
        named && !(beside && path.starts_with(crate::zfs_be::BE_DIR))
    };
    layout
        .arr(&["storage", "backup_sources"])
        .iter()
        .any(has_it)
}

/// Whether volume NAME is the system's for swap, or for illumos' crash dumps
/// (the dump has no word of dumpadm's: by its name, the installer's).
fn for_system(layout: &Layout, name: &str) -> bool {
    // autorewritten
    let is_it = |spec: &str| is_volume(spec, name);
    let in_use = |e: &Value| e.get_str("file").is_some_and(is_it);
    let in_fstab =
        |e: &Value| e.get_str("type") == Some("swap") && e.get_str("spec").is_some_and(is_it);
    // (The device, the one to check, the place, the type.)
    let in_vfstab = |line: &str| {
        let mut fields = line.split_whitespace();
        fields.next().is_some_and(is_it) && fields.nth(2) == Some("swap")
    };
    let vfstab = layout.str_at(&["storage", "vfstab"]).unwrap_or_default();
    let is_dump = name.split_once('/').is_some_and(|(_, x)| x == "dump");
    layout.arr(&["storage", "swaps"]).iter().any(in_use)
        || layout.arr(&["storage", "fstab"]).iter().any(in_fstab)
        || vfstab.lines().any(in_vfstab)
        || is_dump && Family::of_layout(&layout.v) == Some(Family::Illumos)
}

/// Whether SPEC is volume NAME's device: `FreeBSD`'s swap may be in GELI, with a key
/// made anew at each boot.
fn is_volume(spec: &str, name: &str) -> bool {
    let volume = spec.strip_prefix("/dev/zvol/").unwrap_or_default();
    let volume = volume.strip_suffix(".eli").unwrap_or(volume);
    // (illumos has its block devices in dsk/.)
    volume == name || volume.strip_prefix("dsk/") == Some(name)
}

/// Whether SPEC is volume NAME's (D's) device, or the label or ID of the UFS on it.
fn is_on_volume(d: &Value, spec: &str, name: &str) -> bool {
    let mut names = d.arr_at(&["ufs", "names"]).iter();
    is_volume(spec, name) || names.any(|n| n.as_str() == Some(spec))
}

/// Whether the backup has all that is on volume NAME, or load makes it again
/// (swap, and Ubuntu's rpool/keystore, whose LUKS container was open: its new key
/// goes there, commands.rs `keystores`).  HIDDEN: the devices of which it hasn't all
/// (`hidden`).  BESIDE: only a source of the backup counts, no mount (`By`).
fn volume_read(layout: &Layout, name: &str, hidden: &BTreeSet<String>, beside: bool) -> bool {
    // autorewritten
    let lists: &[&str] = if beside {
        &["backup_sources"]
    } else {
        &["backup_sources", "mounts"]
    };
    let devices = zvols_of(layout, pool_of(name)).into_iter();
    let mut devices = devices.filter(|(_, volume)| volume == name);
    devices.any(|(dev, _)| all_read(layout, &dev, hidden, lists, 0))
        || Family::of_layout(&layout.v).is_some() && is_mounted(layout, name, hidden)
}

/// Whether volume NAME was mounted, on `FreeBSD` or illumos, by a device not in HIDDEN.
/// (They have no device for it in the dump, only the mount, which may name the label or
/// the ID of the UFS on it: the volume's `ufs.names`.)
fn is_mounted(layout: &Layout, name: &str, hidden: &BTreeSet<String>) -> bool {
    let mut datasets = layout.arr(&["storage", "zfs", "tools", "datasets"]).iter();
    let volume = datasets.find(|d| d.get_str("name") == Some(name));
    let volume = volume.unwrap_or(&Value::Null);
    let mounts = layout.arr(&["storage", "mounts"]).iter();
    let mut sources = mounts.filter_map(|m| m.get_str("source"));
    sources.any(|x| is_on_volume(volume, x, name) && !hidden.contains(x))
}

/// Whether the backup has all that is on device DEV, or load makes it again: it is in one
/// of LISTS, so it was mounted (what of it is in no backup was left out on purpose), or in
/// use as swap; or that is so of each partition of it, and of each device made of it.
fn all_read(
    layout: &Layout,
    dev: &str,
    hidden: &BTreeSet<String>,
    lists: &[&str],
    depth: usize,
) -> bool {
    // autorewritten
    let Some(d) = layout.device(dev) else {
        return false;
    };
    // (No real stack is that deep: a dump that has a device on itself ends here.)
    if depth >= 8 || hidden.contains(dev) {
        return false;
    }
    let storage = |key: &str| layout.arr(&["storage", key]).iter();
    let is_listed = |key: &&str| storage(key).any(|e| e.get_str("device") == Some(dev));
    if d.str_at(&["content", "type"]) == Some("swap") || lists.iter().any(is_listed) {
        return true;
    }
    let parts = d.arr_at(&["partitions"]).iter();
    let parts = parts.filter_map(|p| p.get_str("name"));
    let made = storage("md_arrays").chain(storage("dm_devices"));
    let made = made.filter_map(|x| x.get_str("name"));
    let made = made.filter(|x| layout.slaves(x).iter().any(|s| s == dev));
    let mut upper = parts.chain(made).peekable();
    // (With nothing on it that the dump knows, it was read by nobody.)
    upper.peek().is_some() && upper.all(|x| all_read(layout, x, hidden, lists, depth + 1))
}

/// An imported pool that has something that may be lost (`Kind::Lost`).
struct Pool<'a> {
    name: &'a str,
    /// Its entry in `imported_pools`.
    entry: &'a Value,
    /// Its `data_devices`.
    devices: Vec<String>,
    /// What may be lost: one at least.
    sets: Vec<Set>,
}

/// LAYOUT's imported pools that have something that may be lost (`Kind::Lost`).
fn pools(layout: &Layout) -> Vec<Pool<'_>> {
    // autorewritten
    let mut lost = sets(layout);
    lost.retain(|x| x.kind == Kind::Lost);
    let imported = layout.arr(&["storage", "zfs", "tools", "imported_pools"]);
    let pools = imported.iter().filter_map(|entry| {
        let name = entry.get_str("name")?;
        let sets = lost.iter().filter(|x| pool_of(&x.name) == name);
        let sets: Vec<Set> = sets.cloned().collect();
        let devices = data_devices(layout, entry);
        // (One in a raw volume comes back with its bytes.)
        let in_raw = |d: &String| unbacked::in_a_raw_volume(layout, d);
        let comes_back = !devices.is_empty() && devices.iter().all(in_raw);
        (!sets.is_empty() && !comes_back).then_some(Pool {
            name,
            entry,
            devices,
            sets,
        })
    });
    pools.collect()
}

/// The devices of LAYOUT's imported pool ENTRY that hold its data: not its caches and
/// spares, nor its logs, which can outlive all that no backup has of it.
fn data_devices(layout: &Layout, entry: &Value) -> Vec<String> {
    let mut entry = entry.clone();
    if let Some(Value::Obj(classes)) = entry.at_mut(&["vdevs"]) {
        classes.retain(|(class, _)| !matches!(class.as_str(), "l2cache" | "spares" | "logs"));
    }
    pool_devices(layout, &entry).0
}

/// DEVICES, a pool's, by each name that `--accept-empty` takes: of each its own first (an
/// LV's is VG/LV), then its other names, and those of what it is in or on.
fn device_names(layout: &Layout, devices: &[String]) -> Vec<String> {
    // autorewritten
    let mut all: Vec<String> = Vec::new();
    for d in devices {
        let own = unbacked::lv_name(layout, d).unwrap_or_else(|| d.clone());
        for name in std::iter::once(own).chain(unbacked::names_of(layout, d)) {
            if !all.contains(&name) {
                all.push(name);
            }
        }
    }
    all
}

/// Whether NAME, `--accept-empty`'s, answers for SET: it is that, or what that is under.
/// Not a name that a device or an LV has too: it answers for that.
fn answers_for(layout: &Layout, name: &str, set: &Set) -> bool {
    is_within(&set.name, name) && !unbacked::is_device(layout, name)
}

/// Whether `--accept-empty` NAME answers for something that `problems` may ask
/// about.
pub(crate) fn accepts(layout: &Layout, name: &str) -> bool {
    pools(layout).iter().any(|pool| {
        let mut devices = device_names(layout, &pool.devices).into_iter();
        devices.any(|n| n == name) || pool.sets.iter().any(|x| answers_for(layout, name, x))
    })
}

/// A plan problem, `only_copy`, for each imported pool with something that no
/// backup has, where a target that this run wipes has one of its devices right
/// now: load makes the pool again under its GUID (but on illumos), and each device
/// with another, so by that it is the one that the dump found, or it can't be told
/// (`undated`).  FAM: the system load runs on (None: Linux).
pub(crate) fn problems(
    fam: Option<Family>,
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
) -> Vec<Problem> {
    // autorewritten
    // DECISION(only-copy-rule): a restore onto a disk that holds something right now that the dump
    // knows of and the backup is known to lack is refused, until --accept-empty names it or
    // --leave-out-disk leaves its disk out; ZFS volumes and datasets are included. Alternative: a
    // rule for each kind that was thought of, and for the others only a note. User, 2026-12-28.
    if !super::target::partition_runs(layout, opts, system, sys, mapping) {
        return Vec::new();
    }
    let wiped = unbacked::wiped(layout, sys, system, mapping);
    let accepted = &opts.accept_empty;
    let refused = pools(layout).into_iter().filter_map(|mut pool| {
        let names = device_names(layout, &pool.devices);
        let is_accepted = |x: &Set| accepted.iter().any(|n| answers_for(layout, n, x));
        pool.sets.retain(|x| !is_accepted(x));
        if pool.sets.is_empty() || accepted.iter().any(|n| names.contains(n)) {
            return None;
        }
        // (Only now: this reads the targets.)
        let (target, held) = unbacked::pool_now(fam, layout, sys, &wiped, &pool.devices)?;
        Some(problem(layout, &pool, names, target, held))
    });
    refused.collect()
}

/// The problem of POOL, whose devices have NAMES (`device_names`), and of which TARGET has
/// one as HELD says: where, and whether it is the dump's, or why that isn't known.
fn problem(
    layout: &Layout,
    pool: &Pool<'_>,
    names: Vec<String>,
    target: &TargetDisk,
    held: Result<(String, unbacked::Is), String>,
) -> Problem {
    // autorewritten
    let words = Words::of(pool);
    let dev = &names[0];
    let accept = words.accept(layout, dev, &target.path());
    let text = words.text(&target.path(), &held, &accept);
    let lost: Vec<Value> = pool.sets.iter().map(field).collect();
    let mut p = Problem::new(ProblemCode::OnlyCopy, text)
        .with("dev", dev)
        .with("target", target.b.name.as_str())
        .with("type", "zfs")
        .with("mount", "")
        .with("why", "datasets")
        .with("way", words.way())
        .with("pool", pool.name)
        .with("guid", imported_guid(pool.entry).unwrap_or_default())
        .with("datasets", lost);
    if words.beside {
        p = p.with("beside", true);
    }
    p = match held {
        Ok((_, is)) if !is.sure => p.with("undated", true),
        Ok(_) => p,
        Err(why) => p.with("unread", why),
    };
    p.with("names", names)
}

/// SET, in a problem's field `datasets`.
fn field(set: &Set) -> Value {
    Obj::new()
        .set("name", set.name.as_str())
        .set("kind", if set.volume { "volume" } else { "filesystem" })
        .set("bytes", set.bytes)
        .set_some("hidden", set.hidden.then_some(true))
        .build()
}

/// What a problem's words go by.
struct Words<'a> {
    pool: &'a str,
    sets: &'a [Set],
    /// There is a volume that has no UFS that the dump knows.  (One that has is like a
    /// dataset: mounted, it is in a backup.)
    raw: bool,
    /// The volumes that have one.
    ufs: Vec<&'a str>,
    /// There is a dataset of a pool that the stick didn't open (`By`).
    beside: bool,
    /// There is one that nothing had mounted, in a pool that was looked into.
    idle: bool,
}

impl<'a> Words<'a> {
    fn of(pool: &'a Pool<'_>) -> Self {
        // autorewritten
        let sets = &pool.sets;
        let is_raw = |x: &Set| x.volume && !x.ufs;
        let beside = sets.iter().any(|x| !x.volume && x.beside);
        let ufs = sets.iter().filter(|x| x.ufs);
        Self {
            pool: pool.name,
            sets,
            raw: sets.iter().any(is_raw),
            ufs: ufs.map(|x| x.name.as_str()).collect(),
            beside,
            idle: !beside && sets.iter().any(|x| !is_raw(x) && !x.hidden),
        }
    }

    /// Whether another mount hid one of them.
    fn hidden(&self) -> bool {
        self.sets.iter().any(|x| x.hidden)
    }

    /// Whether it is about one alone.
    fn one(&self) -> bool {
        self.sets.len() == 1
    }

    fn them(&self) -> &'static str {
        if self.one() { "it" } else { "them" }
    }

    /// The whole text.  ON: the target's path; HELD: `problem`'s; ACCEPT: how to go on.
    fn text(
        &self,
        on: &str,
        held: &Result<(String, unbacked::Is), String>,
        accept: &str,
    ) -> String {
        // autorewritten
        let (found, sure, todo) = match held {
            Ok((at, is)) => (
                format!(" is on {at} right now{}, and", is.says),
                if is.sure { "is" } else { "may be" },
                self.todo(),
            ),
            Err(why) => (
                format!(": {why}, so it isn't known whether it is still on {on};"),
                "may be",
                format!(
                    "copy off what can still be read of {on}, or restore onto another disk, or"
                ),
            ),
        };
        let list: Vec<String> = self.sets.iter().map(Set::shown).collect();
        let lacks = format!("no backup has its {} ({})", list.join(", "), self.why());
        let their = if self.one() { "its" } else { "their" };
        let (pool, them) = (self.pool, self.them());
        format!(
            "ZFS pool {pool}{found} {lacks}: this {sure} {their} only copy, and the restore would erase {them}, with the snapshots; {todo} {accept}"
        )
    }

    /// Why no backup has them.
    fn why(&self) -> String {
        // autorewritten
        let mut why = Vec::new();
        if self.raw {
            why.push("a backup has files, not volumes".to_string());
        }
        if self.beside {
            why.push("the rescue stick didn't open this pool, which was imported already, so it read none of its datasets".to_string());
        }
        let unseen = self.unseen();
        why.extend(unseen.map(|x| format!("{x} when the dump was made")));
        why.join(", and ")
    }

    /// How those that a mount would have brought into the backup weren't seen.  Beside a
    /// raw volume, which no mount would, it says which those are.
    fn unseen(&self) -> Option<String> {
        // autorewritten
        let those = match (self.sets.iter().any(|x| !x.volume), self.ufs.is_empty()) {
            (_, true) => "those datasets",
            (true, false) => "those datasets, and the volumes with a UFS,",
            (false, false) => "the volumes with a UFS",
        };
        let unseen = match (self.idle, self.hidden()) {
            (false, false) => return None,
            (true, true) => format!("{those} were mounted nowhere, or hidden by another mount,"),
            (true, false) if self.raw => format!("{those} were mounted nowhere"),
            (true, false) if self.one() => "it was mounted nowhere".to_string(),
            (true, false) => "they were mounted nowhere".to_string(),
            (false, true) if self.raw => {
                format!("another mount hid {}", those.trim_end_matches(','))
            }
            (false, true) if self.one() => "another mount hid it".to_string(),
            (false, true) => "other mounts hid them".to_string(),
        };
        Some(unseen)
    }

    /// What to do for the next backup to have all of them; None: nothing simple, as one is
    /// a raw volume.
    fn way(&self) -> Option<String> {
        // autorewritten
        if self.raw {
            return None;
        }
        let (pool, them) = (self.pool, self.them());
        Some(if self.beside {
            format!("export the pool on the rescue stick (`zpool export {pool}`)")
        } else if !self.hidden() {
            format!("mount {them}")
        } else if self.idle {
            format!("mount {them}, with nothing over {them}")
        } else {
            format!("unmount what hides {them}")
        })
    }

    /// What to do first, up to `accept`'s words.
    fn todo(&self) -> String {
        // autorewritten
        let them = self.them();
        if let Some(way) = self.way() {
            return format!(
                "{way}, then dump and back up again (or copy off what is in {them}), or"
            );
        }
        let copy = |x| format!("copy off what you need of {x} (`zfs send`; Proxmox: vzdump), then");
        if self.ufs.is_empty() || self.beside {
            return copy(them);
        }
        // (No way for all, but one for the volumes with a UFS.)
        let (ufs, rest) = (self.ufs.join(", "), copy("the others"));
        let over = if self.hidden() {
            ", with nothing over it"
        } else {
            ""
        };
        format!("mount the UFS on {ufs}{over}, then dump and back up again, and {rest}")
    }

    /// How to restore onto ON all the same: by the pool's name, if that is all and can be
    /// given, or by DEV, the first of its devices.
    fn accept(&self, layout: &Layout, dev: &str, on: &str) -> String {
        // autorewritten
        let by_pool = super::layout_name(self.pool) && !unbacked::is_device(layout, self.pool);
        let short = if by_pool { self.pool } else { dev };
        let odd = if self.sets.iter().all(|x| super::layout_name(&x.name)) {
            ""
        } else {
            "; one that has a space in its name goes by what it is below"
        };
        let them = self.them();
        format!(
            "give --accept-empty {short} to restore onto {on} without {them} (or the name of a volume or dataset, for that and what is below it{odd})"
        )
    }
}

/// SETS, the first of them (`NAMED`), in a note, each as SHOWN has it.
fn listed(sets: &[&Set], shown: impl Fn(&Set) -> String) -> String {
    let (first, more) = sets.split_at(sets.len().min(NAMED));
    let first: Vec<String> = first.iter().map(|x| shown(x)).collect();
    let first = first.join(", ");
    match more.len() {
        0 => first,
        n => format!("{first} and {n} more"),
    }
}

/// SET's name and what it refers to.
fn with_bytes(set: &Set) -> String {
    let bytes = set.bytes.map(|b| format!(" ({})", human(b)));
    format!("{}{}", set.name, bytes.unwrap_or_default())
}

/// What a note says of the boot environments among SETS, beside ROOT, the booted one's
/// dataset.  (`bectl` and `beadm` list them still.)
fn no_start(sets: &[&Set], root: Option<&str>) -> &'static str {
    let be = |x: &&&Set| crate::report::other_be(&x.name, root);
    match sets.iter().filter(be).count() {
        0 => "",
        n if n == sets.len() => ", so none of them can be started",
        _ => ", so the boot environments among them can't be started",
    }
}

/// Of those that `problems` refuses where a target has them.
fn lost_note(sets: &[&Set], root: Option<&str>) -> String {
    format!(
        "ZFS datasets that weren't mounted when the dump was made, so the backup has none of their files: {}; they are made empty{} (mount them, or load their keys, and dump and back up again to have them)",
        listed(sets, with_bytes),
        no_start(sets, root)
    )
}

fn hidden_note(sets: &[&Set]) -> String {
    format!(
        "ZFS datasets that another mount hid when the dump was made, so the backup has none of their files: {}; they are made empty (unmount what hides them, then dump and back up again to have them)",
        listed(sets, with_bytes)
    )
}

fn beside_note(sets: &[&Set]) -> String {
    format!(
        "ZFS datasets of a pool that was imported before the rescue stick opened the system, so the backup has none of their files: {}; they are made empty (export the pool, then dump and back up again to have them)",
        listed(sets, with_bytes)
    )
}

fn small_note(sets: &[&Set]) -> String {
    format!(
        "ZFS datasets that weren't mounted when the dump was made and take no more room than an empty one, or little more ({} at most): {}; they are made empty, and a restore doesn't ask first, though a few small files may be in one: if so, mount it, then dump and back up again",
        human(SMALL),
        listed(sets, with_bytes)
    )
}

fn snapshots_note(sets: &[&Set]) -> String {
    // autorewritten
    let held = |x: &Set| {
        let bytes = human(x.snapshots);
        format!(
            "{} (its snapshots hold about {bytes}, which no backup has)",
            x.name
        )
    };
    format!(
        "ZFS datasets that weren't mounted when the dump was made, with as good as nothing in them now but with snapshots: {}; they are made empty, without the snapshots, and a restore doesn't ask first: to keep what they hold, copy it off first (`zfs send`)",
        listed(sets, held)
    )
}

fn clones_note(sets: &[&Set], root: Option<&str>) -> String {
    format!(
        "ZFS clones that weren't mounted when the dump was made, and have as good as nothing of their own ({} at most), like a snapshot: {}; the backup has none of their files{}, and a restore doesn't ask first: to keep one, mount it, then dump and back up again",
        human(OWN),
        listed(sets, |x| x.name.clone()),
        no_start(sets, root)
    )
}

impl Builder<'_> {
    /// The notes on the datasets that nothing had mounted when the dump was made, so
    /// that no backup has them (audit zfs-8): made empty.  One for those that
    /// `problems` refuses where a target has them, and one each for those that it
    /// doesn't, as they are `SMALL` (with big snapshots or without), or clones with
    /// nothing of their OWN; and one each for the hidden ones and those of a pool that
    /// the stick didn't open.  Not of a pool that this restore makes nothing of.
    pub(crate) fn unmounted_note(&mut self) {
        // autorewritten
        let mut all = sets(self.layout);
        all.retain(|x| self.pools.contains(&self.zname(pool_of(&x.name))));
        let root = self.booted_zfs_root().or_else(|| self.illumos_root());
        let root = root.as_deref();
        let note = |which: &dyn Fn(&Set) -> bool, words: &dyn Fn(&[&Set]) -> String| {
            let sets: Vec<&Set> = all.iter().filter(|x| which(x)).collect();
            (!sets.is_empty()).then(|| words(&sets))
        };
        // (Of the volumes, which have a note each from commands.rs, only the clones.)
        let idle = |x: &Set, kind: Kind| {
            x.kind == kind && !x.hidden && !x.beside && (!x.volume || kind == Kind::Clone)
        };
        // (On Linux, `covered_notes` has the hidden ones.)
        let hidden = |x: &Set| x.hidden && !x.volume && self.fam.is_some();
        let notes = [
            note(&|x| idle(x, Kind::Lost), &|sets| lost_note(sets, root)),
            note(&hidden, &hidden_note),
            note(&|x| x.beside && !x.volume, &beside_note),
            note(&|x| idle(x, Kind::Small), &small_note),
            note(&|x| idle(x, Kind::Snapshots), &snapshots_note),
            note(&|x| idle(x, Kind::Clone), &|sets| clones_note(sets, root)),
        ];
        self.notes.extend(notes.into_iter().flatten());
        self.hidden_disks_note();
    }
}
