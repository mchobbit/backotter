//! What bko-backup's setup left out of the backup: the layout in its
//! system.json marks it (`left_out`; docs/design/bko-backup.md,
//! "system.json"; no dump does).  No backup has it, so a restore onto the
//! disk it is on now would erase what may be its only copy.  One rule for all
//! of it, whatever it is, whatever has happened to it since and whatever it
//! lies on: a plan problem, `only_copy`, unless `--accept-empty` names it.
//!
//! What counts is what a target holds right now.  A partition or a disk is
//! known by what it held (its type and UUID), else by its place on the disk
//! it was on; what lies on something else (an md array, a volume, an open
//! LUKS container, a ZFS pool) by what that is on.  No question where nothing
//! is there but zeros, swap or a FAT with no file on it, nor about
//! `BitLocker` and a closed LUKS container: the notes alone say that they
//! come back empty.

use super::codes::{Problem, ProblemCode};
use super::commands::{Builder, ZERO_HEAD, guid_text, imported_guid};
use super::layout::{Disk, Layout};
use super::target::{self, Mapping, System, TargetDisk};
use super::unbacked::leaves;
use super::unrecognised::{By, called, named};
use super::{Options, Stage, shell_quote};
use crate::blockdev::BlockDev;
use crate::bytes::{ByteSource, FileSource, is_zero};
use crate::json::Value;
use crate::probe::Content;
use crate::sys::Sys;

/// What D held when it was left out; None for what wasn't.  Its mark is
/// `true`, or, where the layout has no `content` for it (one that load
/// would refuse, or take for something to make again), that content.
pub(super) fn held(d: &Value) -> Option<&Value> {
    match d.get("left_out")? {
        Value::Bool(true) => Some(d.get("content").unwrap_or(&Value::Null)),
        c @ Value::Obj(_) => Some(c),
        _ => None,
    }
}

/// One device of something left out: what `--accept-empty` calls it (NAME),
/// and the disk or partition LEAF it is on (WITHIN what that held, `HELD`)
/// or is.
struct On<'a> {
    name: String,
    leaf: String,
    held: &'a Value,
    within: bool,
}

/// Something left out: what it held, and its devices.
struct Thing<'a> {
    held: &'a Value,
    on: Vec<On<'a>>,
}

fn ty(held: &Value) -> &str {
    held.get_str("type").unwrap_or_default()
}

/// Whether A and B are the devices of one array, pool or file system of
/// several.
fn same_thing(a: &Value, b: &Value) -> bool {
    let several = |k: &str| a.get(k).and_then(Value::as_u64) > Some(1);
    let many = match ty(a) {
        "linux_raid_member" | "zfs_member" => true,
        "btrfs" => several("num_devices"),
        "bcachefs" => several("nr_devices"),
        _ => false,
    };
    many && ty(a) == ty(b) && a.get_str("uuid").is_some() && a.get_str("uuid") == b.get_str("uuid")
}

/// Each device LAYOUT marks as left out, with the disk, array or mapping it
/// is or is a partition of, whose list is SECT.  A whole one's partitions go
/// with it.
fn marked(layout: &Layout) -> Vec<(&Value, &Value, &'static str)> {
    let mut out = Vec::new();
    for sect in ["disks", "md_arrays", "dm_devices"] {
        for whole in layout.arr(&["storage", sect]) {
            let of = match held(whole) {
                Some(_) => std::slice::from_ref(whole),
                None => whole.arr_at(&["partitions"]),
            };
            // (What the backup has byte for byte isn't lost.)
            let raw = |d: &Value| {
                ["esp_image", "raw_partition", "raw_volume"]
                    .iter()
                    .any(|k| d.get(k).is_some_and(|x| !x.is_null()))
            };
            let left = of.iter().filter(|d| held(d).is_some() && !raw(d));
            out.extend(left.map(|d| (d, whole, sect)));
        }
    }
    out
}

/// Everything LAYOUT marks as left out.
fn things(layout: &Layout) -> Vec<Thing<'_>> {
    let mut out: Vec<Thing<'_>> = Vec::new();
    let datasets: Vec<&str> = layout
        .arr(&["storage", "zfs", "tools", "datasets"])
        .iter()
        .filter(|d| held(d).is_some())
        .filter_map(|d| d.get_str("name"))
        .collect();
    let under = |ds: &str, x: &str| ds.strip_prefix(x).is_some_and(|r| r.starts_with('/'));
    for d in &datasets {
        // (With the one it is under.)
        if !datasets.iter().any(|x| under(d, x)) {
            let on = in_pool(layout, d, d);
            out.push(Thing {
                held: &Value::Null,
                on,
            });
        }
    }
    for (d, whole, _) in marked(layout) {
        let (Some(held), Some(dev)) = (held(d), d.get_str("name")) else {
            continue;
        };
        let volume = zfs_volume(whole);
        let of = |v: &String| datasets.iter().any(|x| v == x || under(v, x));
        if volume.as_ref().is_some_and(of) {
            continue;
        }
        let name = called(d, dev);
        let whole = whole.get_str("name").unwrap_or(dev);
        let on = match &volume {
            Some(v) => in_pool(layout, v, &name),
            None => lies_on(layout, dev, whole, &name, held),
        };
        match out.iter_mut().find(|t| same_thing(t.held, held)) {
            Some(t) => t.on.extend(on),
            None => out.push(Thing { held, on }),
        }
    }
    out
}

/// The ZFS volume D is, by its link (a `+` for a space).
fn zfs_volume(d: &Value) -> Option<String> {
    d.arr_at(&["links"])
        .iter()
        .filter_map(Value::as_str)
        .find_map(|l| l.strip_prefix("/dev/zvol/"))
        .map(|v| v.replace('+', " "))
}

/// Device DEV, called NAME, that held HELD: itself, when it is a disk or a
/// partition of one, else the disks and partitions under WHOLE, which it is
/// or is a partition of.
fn lies_on<'a>(
    layout: &'a Layout,
    dev: &str,
    whole: &str,
    name: &str,
    held: &'a Value,
) -> Vec<On<'a>> {
    let mut under = Vec::new();
    leaves(layout, dev, 0, &mut under);
    if under == [dev] {
        return vec![On {
            name: name.into(),
            leaf: dev.into(),
            held,
            within: false,
        }];
    }
    let mut under = Vec::new();
    leaves(layout, whole, 0, &mut under);
    within(layout, under, name)
}

/// What is called NAME, in what the disks and partitions UNDER hold.
fn within<'a>(layout: &'a Layout, under: Vec<String>, name: &str) -> Vec<On<'a>> {
    let one = |leaf: String| {
        let d = layout.device(&leaf)?;
        let held = held(d).or_else(|| d.get("content"))?;
        Some(On {
            name: name.into(),
            leaf,
            held,
            within: true,
        })
    };
    under.into_iter().filter_map(one).collect()
}

/// What is called NAME, in the pool of dataset DS.
fn in_pool<'a>(layout: &'a Layout, ds: &str, name: &str) -> Vec<On<'a>> {
    let pool = ds.split('/').next();
    let named = |p: &&Value| p.get_str("name") == pool;
    let live = layout
        .arr(&["storage", "zfs", "tools", "imported_pools"])
        .iter()
        .find(named)
        .and_then(imported_guid);
    let mut under = Vec::new();
    for p in layout
        .arr(&["storage", "zfs", "pools_from_labels"])
        .iter()
        .filter(named)
    {
        if live.is_none() || guid_text(p.get("pool_guid")) == live {
            for d in p
                .arr_at(&["member_devices"])
                .iter()
                .filter_map(Value::as_str)
            {
                leaves(layout, d, 0, &mut under);
            }
        }
    }
    within(layout, under, name)
}

/// A disk or partition B of target T, which is SRC's, that this run wipes:
/// what a probe of it finds.
struct Now<'a> {
    src: &'a Disk,
    t: &'a TargetDisk,
    b: &'a BlockDev,
    f: FileSource,
    all: Vec<Content>,
}

/// Each of them; none of a target that this session's partition stage wrote.
fn now<'a>(layout: &'a Layout, sys: &Sys, system: &'a System, mapping: &Mapping) -> Vec<Now<'a>> {
    let mut out = Vec::new();
    for (src, t) in &mapping.pairs {
        let (Some(src), Some(t)) = (layout.disk(src), system.disk(t)) else {
            continue;
        };
        if target::load_wrote(layout, src, t, sys) {
            continue;
        }
        for b in std::iter::once(&t.b).chain(&t.parts) {
            if let Some(f) = sys.open_dev(&b.dev_path()) {
                let all = crate::probe::probe_all(&f);
                out.push(Now { src, t, b, f, all });
            }
        }
    }
    out
}

/// Where O is of NOW: what it held itself, or, in its place, something else
/// (with its words).
fn here<'a>(layout: &Layout, now: &'a [Now<'a>], o: &On<'_>) -> Vec<(&'a Now<'a>, Option<String>)> {
    let uuid = o.held.get_str("uuid");
    let its = |x: &Content| {
        x.kind == ty(o.held)
            && matches!((&x.uuid, uuid), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
    };
    let has = |n: &&Now<'_>| n.all.iter().any(its);
    let part = |n: &Now<'_>| n.b.name != n.t.b.name;
    let itself: Vec<_> = now
        .iter()
        .filter(has)
        // (What lies at the end of the last partition is at the disk's too.)
        .filter(|n| {
            let mut same = now.iter().filter(|m| m.t.b.name == n.t.b.name);
            part(n) || !same.any(|m| part(m) && has(&m))
        })
        .map(|n| (n, None))
        .collect();
    if o.within {
        return itself;
    }
    let found = if itself.is_empty() {
        let n = now.iter().find(|n| in_place(layout, &o.leaf, n));
        n.map(|n| (n, Some(other(n)))).into_iter().collect()
    } else {
        itself
    };
    let asked = |(n, _): &(&Now<'_>, _)| !unasked(layout, o, n);
    found.into_iter().filter(asked).collect()
}

/// Whether LEAF is disk D or a partition of it.
fn of(d: &Disk, leaf: &str) -> bool {
    d.name == leaf || d.parts.iter().any(|p| p.name == leaf)
}

/// Whether N is where LEAF, a disk or a partition of one, was: on the same
/// disk, by its table's identifier or its own; on its own target one that
/// has neither, by its size.
fn in_place(layout: &Layout, leaf: &str, n: &Now<'_>) -> bool {
    let Some(d) = layout.disks.iter().find(|d| of(d, leaf)) else {
        return false;
    };
    // (An MBR's signature of 0 is none.)
    let id = |id: String| (id != "0x00000000").then_some(id);
    let is = n.t.table.as_ref().map(target::table_id).and_then(id);
    let was = d.table.as_ref().and_then(|x| x.id.clone()).and_then(id);
    let same = match (is, was) {
        (Some(a), Some(b)) if a.eq_ignore_ascii_case(&b) => true,
        (Some(_), Some(_)) => target::same_identity(d, &n.t.b),
        _ => {
            target::same_identity(d, &n.t.b)
                || n.src.name == d.name
                    && !target::other_disk(d, &n.t.b)
                    && d.size_bytes == n.t.b.size_bytes
        }
    };
    let start = match d.parts.iter().find(|p| p.name == leaf) {
        Some(p) => p.start_lba.checked_mul(d.sector_size / 512),
        None => return same && n.b.name == n.t.b.name,
    };
    same && start.is_some() && n.b.start_sectors == start
}

/// What N holds that isn't what was left out there, in words.
fn other(n: &Now<'_>) -> String {
    match n.all.first() {
        Some(x) => {
            let is = what(&x.kind, x.label.as_deref());
            format!("something else right now ({is})")
        }
        None if n.b.name == n.t.b.name && n.t.table.is_some() => {
            "a partition table right now".into()
        }
        None => "something bko-holt doesn't recognise right now".into(),
    }
}

/// Whether O, a partition or a disk, isn't asked about with what N holds:
/// nothing is lost with it, or the plan's notes alone say what is.
fn unasked(layout: &Layout, o: &On<'_>, n: &Now<'_>) -> bool {
    let same = n.all.iter().any(|x| x.kind == ty(o.held));
    match n.all.first() {
        None => {
            let head =
                n.f.read_at(0, usize::try_from(ZERO_HEAD).unwrap_or(usize::MAX));
            let bitlocker = o.held.is_null() && head.get(3..11) == Some(&b"-FVE-FS-"[..]);
            bitlocker || (!head.is_empty() && is_zero(&head))
        }
        Some(x) if x.kind == "vfat" => !fat_has_files(&n.f),
        // The plan asks about each volume on a volume group's (`lv_unread`).
        Some(_) => {
            n.all.iter().all(|x| x.kind == "swap")
                || same && ty(o.held) == "crypto_LUKS"
                || same && ty(o.held) == "LVM2_member" && in_group(layout, &o.leaf)
        }
    }
}

/// Whether DEV was left out and load makes nothing on it, though the layout
/// has its `content`: a container or a member that nothing in the layout is
/// in.  A finished restore has none on it (status.rs).
pub(super) fn not_made(layout: &Layout, dev: &str) -> bool {
    let over = |sect: &str| {
        let on = |d: &Value| {
            d.get_str("name")
                .is_some_and(|n| layout.slaves(n).iter().any(|x| x == dev))
        };
        layout.arr(&["storage", sect]).iter().any(on)
    };
    layout
        .device(dev)
        .and_then(held)
        .is_some_and(|c| matches!(ty(c), "crypto_LUKS" | "linux_raid_member" | "LVM2_member"))
        && !over("md_arrays")
        && !over("dm_devices")
        && !in_group(layout, dev)
}

/// Whether DEV is a physical volume of one of LAYOUT's volume groups.
fn in_group(layout: &Layout, dev: &str) -> bool {
    layout
        .arr(&["storage", "lvm", "volume_groups"])
        .iter()
        .flat_map(|g| g.arr_at(&["physical_volumes"]))
        .any(|p| p.get_str("device") == Some(dev))
}

/// Whether the FAT on F has files, as one an earlier restore made anew
/// hasn't: nothing puts any into it.  True when its root directory can't be
/// read.
fn fat_has_files(f: &dyn ByteSource) -> bool {
    !crate::fatfs::Volume::open(f)
        .and_then(|v| v.read_dir(None))
        .is_ok_and(|d| d.is_empty())
}

/// Content of type TY and LABEL, in words.
fn what(ty: &str, label: Option<&str>) -> String {
    let ty = match ty {
        "crypto_LUKS" => "LUKS container",
        "linux_raid_member" => "md array member",
        "LVM2_member" => "LVM physical volume",
        "zfs_member" => "ZFS pool",
        "geli" => "GELI container",
        t => t,
    };
    match label.filter(|l| !l.is_empty()) {
        Some(l) => format!("{ty} \"{l}\""),
        None => ty.to_string(),
    }
}

/// XS, each once, in a sentence.
fn list(xs: impl IntoIterator<Item = String>) -> String {
    let mut out: Vec<String> = Vec::new();
    for x in xs {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out.join(", ")
}

/// A plan problem for each thing left out that a target this run wipes or
/// formats holds now, unless `--accept-empty` names it (one of its devices).
pub(crate) fn problems(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
) -> Vec<Problem> {
    let things = things(layout);
    if things.is_empty()
        || !(target::partition_runs(layout, opts, system, sys, mapping)
            || opts.only == Some(Stage::Format))
    {
        return Vec::new();
    }
    // One that fstab mounts is asked about on any disk (`fs_unrecognised`).
    let waited: Vec<String> = named(&layout.v)
        .into_iter()
        .filter(|n| n.by == By::Fstab)
        .map(|n| n.name)
        .collect();
    let named = |o: &On<'_>| opts.accept_empty.contains(&o.name) || waited.contains(&o.name);
    let now = now(layout, sys, system, mapping);
    things
        .iter()
        .filter(|t| !t.on.iter().any(named))
        .filter_map(|t| problem(layout, t, &now))
        .collect()
}

/// The problem for T, when NOW has something of it.
fn problem(layout: &Layout, t: &Thing<'_>, now: &[Now<'_>]) -> Option<Problem> {
    // (A closed container on a volume or an array.)
    if t.on.iter().any(|o| o.within) && matches!(ty(t.held), "crypto_LUKS" | "swap") {
        return None;
    }
    let mut found = Vec::new();
    for o in &t.on {
        found.extend(here(layout, now, o).into_iter().map(|(n, x)| (o, n, x)));
    }
    // Its own disk's target first.
    found.sort_by_key(|(o, n, _)| !of(n.src, &o.leaf));
    let (o, first, other) = found.first()?;
    let name = &o.name;
    let at = list(found.iter().map(|(_, n, _)| n.b.dev_path()));
    let is = match other {
        Some(other) => format!("{at}, where it was, holds {other}"),
        None if o.within => {
            let on = what(ty(o.held), None);
            let on = on.trim_end_matches(" member");
            format!("the {on} it was on is on {at} right now")
        }
        None => {
            let its = what(ty(t.held), t.held.get_str("label"));
            format!("its {its} is on {at} right now")
        }
    };
    let targets = list(found.iter().map(|(_, n, _)| n.t.path()));
    let all = list(t.on.iter().map(|o| o.name.clone()));
    let fstab = layout.arr(&["storage", "fstab"]);
    let line = fstab
        .iter()
        .find(|e| e.get_str("resolves_to") == Some(name.as_str()));
    let text = format!(
        "{name}: {is}, and bko-backup's setup left it out, so no backup has it: this may be its only copy, and the restore would erase it and bring {all} back EMPTY; copy off what it holds before restoring onto {targets}, or give --accept-empty {} to restore without it",
        shell_quote(name)
    );
    Some(
        Problem::new(ProblemCode::OnlyCopy, text)
            .with("dev", name.as_str())
            .with("target", first.t.b.name.as_str())
            .with("type", ty(t.held))
            .with(
                "mount",
                line.and_then(|e| e.get_str("file")).unwrap_or_default(),
            )
            .with("by", "setup"),
    )
}

impl Builder<'_> {
    /// Whether --accept-empty's NAME is something left out.
    pub(super) fn accepts_left_out(&self, name: &str) -> bool {
        things(self.layout)
            .iter()
            .any(|t| t.on.iter().any(|o| o.name == name))
    }

    /// A note for each disk, partition or volume left out that the layout
    /// has no `content` for: load makes nothing on it.
    pub(super) fn left_out_notes(&mut self) {
        for (d, whole, sect) in marked(self.layout) {
            let dev = d.get_str("name").unwrap_or_default();
            let Some(held) = held(d).filter(|_| d.get("content").is_none_or(Value::is_null)) else {
                continue;
            };
            if self.names.dev(dev).is_none() {
                continue;
            }
            let out = match ty(held) {
                "" => {
                    "bko-backup's setup left it out, and bko-holt recognises nothing on it".into()
                }
                ty => {
                    let its = what(ty, held.get_str("label"));
                    format!("bko-backup's setup left out its {its}")
                }
            };
            let kind = match sect {
                _ if !std::ptr::eq(d, whole) => "partition",
                "disks" => "disk",
                _ => "volume",
            };
            self.notes.push(format!(
                "{}: {out}: nothing is made there, and it comes back as an empty {kind}",
                called(d, dev)
            ));
        }
    }
}
