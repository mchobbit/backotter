//! What is on each device: types, UUIDs, features, sizes.
//!
//! It declares holt's feature lists, which both crates use.

#[allow(unreachable_pub)]
#[path = "../../../holt/src/fsprofiles.rs"]
mod fsprofiles;

use super::conf::Mke2fs;
use super::facts::Facts;
use super::make::{MADE_UP, USAGE, Words, Work, fs_uuid, made_guid, made_hex};
use super::mountlist::MountRow;
use super::tables::{FstabLine, InodeRow, Mounted};
use super::{
    Found, NotUnderstood, OpenKind, Whence, boot, btrfs, flow, left, mkfs, refs, refuse, volumes,
};
use crate::entry::show;
use crate::report::Refusal;
use fsprofiles::{EXT4_BASE, XFS_PROFILES, kernel_version};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

const MIB: u64 = 1 << 20;
const MOUNTLIST: &str = "mountlist.txt";
const DF: &str = "df in Mondo's log";
const MKE2FS: &str = "/etc/mke2fs.conf";

/// What `load` makes on a device.  What isn't known is `None`, and `load` or
/// mkfs decides.
#[derive(Debug, Clone, Default)]
pub(super) struct Content {
    pub kind: String,
    pub uuid: String,
    pub label: Option<String>,
    /// Where it was mounted; for swap `None`.
    pub mount: Option<String>,
    /// Where fstab has a btrfs as well.
    pub more: Vec<String>,
    pub features: Vec<&'static str>,
    pub block_size: Option<u64>,
    pub inode_size: Option<u64>,
    pub inodes: Option<u64>,
    pub blocks: Option<u64>,
    pub free_blocks: Option<u64>,
    pub reserved_blocks: Option<u64>,
    pub fat_bits: Option<u64>,
    pub cluster: Option<u64>,
    /// Those of a btrfs that an older kernel can read it without.
    pub compat_ro: Vec<&'static str>,
    pub node_size: Option<u64>,
    /// A btrfs's own, not the disk's.
    pub sector_size: Option<u64>,
    pub checksum: Option<&'static str>,
    /// How often a btrfs has the data: `single` or `dup`.
    pub data: &'static str,
    pub blocks_per_segment: Option<u64>,
    /// Of a NILFS2, in percent.
    pub reserved: Option<u64>,
    /// The size, where the blocks don't say it.
    pub bytes: Option<u64>,
    /// Whether GRUB has a block of its own in a btrfs.
    pub env_block: bool,
}

impl Content {
    pub(super) fn ext(&self) -> bool {
        self.kind.starts_with("ext")
    }

    /// Every place it is mounted at.
    pub(super) fn mounts(&self) -> impl Iterator<Item = &String> {
        self.mount.iter().chain(&self.more)
    }

    pub(super) fn is_at(&self, mount: &str) -> bool {
        self.mounts().any(|m| m == mount)
    }
}

/// The type of the file system of ROW: as `mount` had it where the mountlist
/// only says that any will do.
pub(super) fn format_of<'a>(facts: &'a Facts, row: &'a MountRow) -> &'a str {
    if row.format != "auto" && !row.format.contains(',') {
        return &row.format;
    }
    let mounts = || facts.mounts.here().into_iter().flatten();
    mounts()
        .find(|m| volumes::same(&m.source, &row.device))
        .or_else(|| mounts().find(|m| m.target == row.mount))
        .map_or(&row.format, |m| &m.fstype)
}

/// A row of the mountlist on a device of the layout.
struct Placed<'a> {
    row: &'a MountRow,
    kind: &'a str,
    /// Where the device was mounted.
    on: Vec<&'a Mounted>,
}

impl Placed<'_> {
    /// Of two rows for one device the higher one counts: the one `mount` has,
    /// then the one of the system, then one with files in the backup.
    fn rank(&self, facts: &Facts) -> (bool, bool, bool) {
        let mount = &self.row.mount;
        let there = self.on.iter().any(|m| m.target == *mount);
        let files = refuse::files_at(facts, mount) > 0;
        (there, refuse::system_dir(mount), files)
    }
}

/// Whether L names the device of ROW by what the records have of it.
pub(super) fn names(l: &FstabLine, row: &MountRow) -> bool {
    let has_id = |id: &String| {
        ["UUID", "LABEL", "PARTUUID", "PARTLABEL"]
            .into_iter()
            .filter_map(|t| refs::tag(&l.spec, t))
            .any(|value| value.eq_ignore_ascii_case(id))
    };
    volumes::same(&l.spec, &row.device) || row.id.as_ref().is_some_and(has_id)
}

/// FACTS with each mount point in the mountlist its own device's.
///
/// Mindi looks for the device in fstab with `grep -w`, which finds `vg-var` in
/// `vg-var-log` too, and takes the first line: the row can have the mount
/// point of another.  Everything goes by these, which disks are needed too, so
/// this comes before all else.
pub(super) fn put_right(facts: &Facts) -> Cow<'_, Facts> {
    // autorewritten
    let mut on: BTreeMap<_, Vec<&Mounted>> = BTreeMap::new();
    for m in facts.mounts.here().into_iter().flatten() {
        on.entry(volumes::one_name(&m.source)).or_default().push(m);
    }
    let right = |row: &MountRow| {
        if matches!(row.mount.as_str(), "lvm" | "raid" | "image") {
            return None;
        }
        let on = on.get(&volumes::one_name(&row.device));
        let on = on.map_or(&[][..], |all| all);
        if format_of(facts, row) == btrfs::KIND {
            // No other device's line, only another of its own: nothing to tell of.
            let mount = first_place(facts, row, on)?;
            return Some(MountRow {
                mount,
                ..row.clone()
            });
        }
        let (at, kind) = place(facts, row, on)?;
        let mut new = row.clone();
        new.listed = Some(std::mem::replace(&mut new.mount, at.into()));
        // With the line of a swap Mindi has taken its type too.
        if row.format == "swap" {
            new.format = kind.into();
        }
        Some(new)
    };
    // Each by the rows as they were: one that is right already says nothing of another.
    let rows = facts.mountlist.here().into_iter().flatten().enumerate();
    let changed: Vec<_> = rows.filter_map(|(i, r)| Some((i, right(r)?))).collect();
    if changed.is_empty() {
        return Cow::Borrowed(facts);
    }
    let mut facts = facts.clone();
    if let Found::Here(rows) = &mut facts.mountlist {
        for (i, row) in changed {
            rows[i] = row;
        }
    }
    Cow::Owned(facts)
}

/// Of all the places where the btrfs of ROW is mounted the one that it goes by, if
/// ROW has another: Mindi writes that of the first line of fstab into each row.  It
/// is `/` if that is one, else one that must come back.  ON is where `mount` has it.
fn first_place(facts: &Facts, row: &MountRow, on: &[&Mounted]) -> Option<String> {
    // autorewritten
    let own = volumes::one_name(&row.device);
    let rows = facts.mountlist.here().into_iter().flatten();
    let rows: Vec<_> = rows
        .filter(|r| volumes::one_name(&r.device) == own)
        .collect();
    let fstab = || facts.fstab.here().into_iter().flatten();
    // No record has the names of the hardware: there only the place tells.
    let by_place = |l: &FstabLine| refs::hardware(&l.spec) && on.iter().any(|m| m.target == l.file);
    let lines: Vec<&FstabLine> = fstab()
        .filter(|l| l.file.starts_with('/') && refuse::type_agrees(&l.fstype, btrfs::KIND))
        .filter(|l| by_place(l) || rows.iter().any(|r| names(l, r)))
        .collect();

    // One mounted by hand counts by its files, and not by what the system has there.
    let rank = |listed: bool, at: &str| {
        let system = listed && refuse::system_dir(at);
        (at == "/", system, refuse::files_at(facts, at) > 0)
    };
    let listed = lines.iter().map(|l| (true, l.file.as_str()));
    // Where fstab has something else, `load` mounts that.
    let free = |at: &str| at == "/" || !fstab().any(|l| l.file == at);
    let by_hand = on.iter().map(|m| (false, m.target.as_str()));
    let by_hand = by_hand.filter(|(_, at)| at.starts_with('/') && free(at));
    // From the end, for the first of those that are alike: a listed one if there is one.
    let all = listed.chain(by_hand).rev();
    let (is_listed, best) = all.max_by_key(|(listed, at)| rank(*listed, at))?;

    let as_good = || {
        let same = lines.iter().any(|l| l.file == row.mount);
        same && rank(true, &row.mount) == rank(is_listed, best)
    };
    (best != row.mount && !as_good()).then(|| best.into())
}

/// Where the file system of ROW was mounted, and its type there, if not where
/// ROW says.  ON is where `mount` has the device.
fn place<'a>(facts: &'a Facts, row: &MountRow, on: &[&'a Mounted]) -> Option<(&'a str, &'a str)> {
    // autorewritten
    if on.iter().any(|m| m.target == row.mount) {
        return None;
    }
    let lines = || facts.fstab.here().into_iter().flatten();
    if lines().any(|l| l.file == row.mount && names(l, row)) {
        return None;
    }
    // From the end, for the first of those that are alike.
    let mounted = on.iter().rev().max_by_key(|m| {
        let files = refuse::files_at(facts, &m.target) > 0;
        (refuse::system_dir(&m.target), files)
    });
    if let Some(m) = mounted {
        return Some((&m.target, &m.fstype));
    }
    let line = lines().find(|l| l.file.starts_with('/') && names(l, row))?;
    Some((&line.file, &line.fstype))
}

/// The rows to make file systems by, one for each device, in their order.
fn rows<'a>(work: &Work<'a>) -> Result<Vec<(String, Placed<'a>)>, Refusal> {
    // autorewritten
    let facts = work.facts;
    let mut on: BTreeMap<String, Vec<&Mounted>> = BTreeMap::new();
    for m in facts.mounts.here().into_iter().flatten() {
        if let Some(name) = work.device(&m.source) {
            on.entry(name).or_default().push(m);
        }
    }
    let mut out: Vec<(String, Placed<'a>)> = Vec::new();
    // Where in OUT each device is.
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    let all = refuse::mountlist(facts)?.iter();
    for row in all.filter(|r| r.mount != "lvm") {
        let Some(name) = work.device(&row.device) else {
            missing(work, row)?;
            continue;
        };
        if let Some(other) = no_file_system(work, &name) {
            let what = format!("what is on {name}");
            return Err(disagree(&what, (&row.format, MOUNTLIST), other, None));
        }
        let new = Placed {
            row,
            kind: format_of(facts, row),
            on: on.get(&name).cloned().unwrap_or_default(),
        };
        if let Some(&i) = at.get(&name) {
            let old = &mut out[i].1;
            if new.rank(facts) > old.rank(facts) {
                *old = new;
            }
        } else {
            at.insert(name.clone(), out.len());
            out.push((name, new));
        }
    }
    Ok(out)
}

/// What the device NAME is, and by which record, if no file system can be on it.
fn no_file_system(work: &Work<'_>, name: &str) -> Option<(&'static str, &'static str)> {
    // autorewritten
    let extended = work.part(name).is_some_and(|(i, j)| {
        let disk = &work.disks[i];
        !disk.gpt && disk.parts[j].extended()
    });
    if extended {
        return Some(("an extended partition", "its type"));
    }
    // Only the PVs have a content yet.
    let member = work.facts.fstab.here().is_some() && work.contents.contains_key(name);
    member.then_some(("LVM2_member", "the volume group"))
}

/// The contents of all devices, and what stays empty.
///
/// # Errors
///
/// Records that disagree, a file system that can't be made, or a UUID that
/// is missing where something names it.
pub(super) fn plan(work: &mut Work<'_>) -> Result<(), Refusal> {
    // autoreviewed: original kept
    members(work);
    for (name, row) in rows(work)? {
        one(work, name, &row)?;
    }
    uuids(work)?;
    shrunk(work)?;
    let names: Vec<String> = work.contents.keys().cloned().collect();
    ext(work, &names)?;
    xfs(work, &names)?;
    fat(work, &names);
    btrfs::plan(work)?;
    mkfs::f2fs(work, &names);
    mkfs::nilfs2(work, &names)?;
    larger_than_blocks(work);
    empty(work);
    Ok(())
}

/// The partitions that are PVs of a group in the layout.
fn members(work: &mut Work<'_>) {
    // autorewritten
    let groups = work.volumes.groups.iter();
    let all: Vec<(String, String)> = groups
        .flat_map(|g| g.arr_at(&["physical_volumes"]))
        .filter_map(|p| Some((p.get_str("device")?.into(), p.get_str("id")?.into())))
        .collect();
    for (device, uuid) in all {
        let path = format!("{}/content/uuid", work.path(&device));
        work.marks.value(path, Whence::Derived, "the volume group");
        let content = Content {
            kind: "LVM2_member".into(),
            uuid,
            ..Content::default()
        };
        work.contents.insert(device, content);
    }
}

/// WHAT is one thing by one record, but another by another: A and B are the value and its
/// source.  SET is the answer that would settle it.
pub(super) fn disagree(what: &str, a: (&str, &str), b: (&str, &str), set: Option<&str>) -> Refusal {
    let [a, b] = [a, b].map(|(value, source)| format!("{} by {source}", show(value.as_bytes())));
    let set = set.map(|s| format!(".  If one is right, give `--set {s}=...`"));
    let set = set.unwrap_or_default();
    Refusal::new("records_disagree", format!("{what} is {a}, but {b}{set}"))
}

/// The content of the device NAME, by its row in the mountlist.
fn one(work: &mut Work<'_>, name: String, of: &Placed<'_>) -> Result<(), Refusal> {
    // autorewritten
    let (row, mount, kind) = (of.row, of.row.mount.as_str(), of.kind);
    let is_path = mount.starts_with('/');
    if let Some(listed) = &row.listed {
        let text = format!(
            "mountlist.txt has {} for {}, which was at {}: Mondo took another line of /etc/fstab \
             for it",
            show(listed.as_bytes()),
            work.called(&name),
            show(mount.as_bytes())
        );
        work.marks.note("mount_point", text);
    }

    let mut by: Vec<&'static str> = Vec::new();
    if let Some(m) = of.on.first() {
        if m.fstype != kind {
            let what = format!("the file system of {}", work.called(&name));
            let mount = (m.fstype.as_str(), "mount");
            return Err(disagree(&what, (kind, MOUNTLIST), mount, None));
        }
        by.push("mount");
    }
    let mut lines = work.facts.fstab.here().into_iter().flatten();
    if let Some(l) = lines.find(|l| is_path && l.file == mount) {
        if !refuse::type_agrees(&l.fstype, kind) {
            let what = format!("the file system at {}", show(mount.as_bytes()));
            let fstab = (l.fstype.as_str(), "/etc/fstab");
            return Err(disagree(&what, (kind, MOUNTLIST), fstab, None));
        }
        by.push("fstab");
    }

    if !refuse::can_make(kind) {
        // One with files has been refused; this one is made empty.
        return Ok(());
    }
    let device = bytes(work, &name);
    if let Some(least) = least(kind).filter(|l| device < *l) {
        return Err(small(&work.called(&name), kind, device, least));
    }
    let at = format!("{}/content/type", work.path(&name));
    work.marks.checked(at, Whence::Record, MOUNTLIST, &by);
    let (uuid, label) = names_of(work, row, mount, &name, kind)?;
    let content = Content {
        kind: kind.into(),
        // `uuids` finds the others.
        uuid: uuid.unwrap_or_default(),
        label,
        mount: is_path.then(|| mount.into()),
        ..Content::default()
    };
    work.contents.insert(name, content);
    Ok(())
}

/// The fewest bytes a file system of KIND can be made in, where that is the
/// same whatever is in it.
fn least(kind: &str) -> Option<u64> {
    // autorewritten
    match kind {
        "xfs" => Some(16 * MIB),
        // mkswap: 10 pages.
        "swap" => Some(40 << 10),
        "vfat" => Some(64 << 10),
        // `EXT_BLOCKS` of the smallest.
        "ext2" | "ext3" | "ext4" => Some(EXT_BLOCKS * EXT_LEAST),
        "btrfs" => Some(btrfs::LEAST),
        "f2fs" => Some(mkfs::F2FS_LEAST),
        // By its segments, which come later.
        "nilfs2" => Some(mkfs::nilfs2_least(1024, 16)),
        _ => None,
    }
}

/// The device CALLED so has DEVICE bytes, and a KIND needs LEAST.
pub(super) fn small(called: &str, kind: &str, device: u64, least: u64) -> Refusal {
    let (device, least) = (device / 1024, least / 1024);
    let text =
        format!("{called} is {kind} on {device} KiB; it can't be made on less than {least} KiB");
    Refusal::new("fs_small", text)
}

/// ROW's device isn't in the layout.  That is right for a disk left out, and for an LV:
/// its group is made whole or not at all.
fn missing(work: &Work<'_>, row: &MountRow) -> Result<(), Refusal> {
    // autorewritten
    let name = row.device.strip_prefix("/dev/").unwrap_or_default();
    let disk = super::disks::split(name).map(|(disk, _)| disk);
    let made = disk.is_some_and(|disk| work.disks.iter().any(|d| d.name == disk));
    if !made {
        return Ok(());
    }
    Err(Refusal::new(
        "disk_unreadable",
        format!("the records name {name}, but the disk's partition table in the log hasn't it"),
    ))
}

/// The bytes that the label of a KIND has room for.
fn longest(kind: &str) -> usize {
    // autoreviewed: original kept
    match kind {
        "xfs" => 12,
        "vfat" => 11,
        "swap" => 15,
        "btrfs" => 255,
        "f2fs" => 512,
        "nilfs2" => 80,
        _ => 16,
    }
}

/// UUID and label of ROW's file system, from the mountlist and fstab.
fn names_of(
    work: &mut Work<'_>,
    row: &MountRow,
    mount: &str,
    name: &str,
    kind: &str,
) -> Result<(Option<String>, Option<String>), Refusal> {
    // autorewritten
    let line = line_of(work, row, mount, name, kind);
    let label = label_of(work, line, mount, name, kind)?;

    // The last column of the mountlist has what fstab goes by.  Mindi takes the value of
    // `PARTUUID=` and `PARTLABEL=` for a UUID or a label too.
    let of_partition = |id: &str| {
        let tags = ["PARTUUID", "PARTLABEL"].into_iter();
        let mut values = tags.filter_map(|t| refs::tag(&line?.spec, t));
        values.any(|v| v.eq_ignore_ascii_case(id))
    };
    let id = row.id.as_deref().filter(|i| Some(*i) != label.as_deref());
    let recorded = id.filter(|i| !of_partition(i));
    let recorded = recorded.and_then(|i| fs_uuid(kind, i));
    let listed = named(work, line, "UUID", name, kind).and_then(|u| fs_uuid(kind, &u));

    let uuid = uuid_of(work, name, kind, recorded, listed)?;
    Ok((uuid, label))
}

/// The line of fstab for ROW, a KIND on the device NAME that was at MOUNT.
fn line_of<'a>(
    work: &Work<'a>,
    row: &MountRow,
    mount: &str,
    name: &str,
    kind: &str,
) -> Option<&'a FstabLine> {
    // autorewritten
    let is_path = mount.starts_with('/');
    let lines = work.facts.fstab.here().into_iter().flatten();
    let all: Vec<_> = if is_path {
        lines.filter(|l| l.file == mount).collect()
    } else {
        lines.filter(|l| l.fstype == "swap").collect()
    };
    if let Some(own) = all.iter().find(|l| names(l, row)) {
        return Some(own);
    }
    // One line for the mount point is this row's, whatever it says; of two
    // only the one that says so.
    match all[..] {
        [one] if is_path && !(kind == btrfs::KIND && btrfs::others(work, name, one)) => Some(one),
        _ => None,
    }
}

/// What fstab has after TAG for the KIND on the device NAME, whose line is LINE.  Each line
/// of a btrfs can name it another way.
fn named(
    work: &Work<'_>,
    line: Option<&FstabLine>,
    tag: &str,
    name: &str,
    kind: &str,
) -> Option<String> {
    // autorewritten
    let own = line.and_then(|l| refs::tag(&l.spec, tag));
    if own.is_none() && kind == btrfs::KIND {
        return btrfs::named_by(work, name, tag);
    }
    own
}

/// The label of the KIND on the device NAME, which was at MOUNT and has LINE in fstab.
fn label_of(
    work: &mut Work<'_>,
    line: Option<&FstabLine>,
    mount: &str,
    name: &str,
    kind: &str,
) -> Result<Option<String>, Refusal> {
    // autorewritten
    let mut found = named(work, line, "LABEL", name, kind).map(|l| (l, "/etc/fstab"));
    if found.is_none() && mount == "/" {
        let label = refs::root(work.facts, "LABEL");
        found = label.map(|l| (l, "the kernel command line"));
    }
    let Some((label, source)) = found else {
        return Ok(None);
    };
    let odd = if label.is_empty() || label.len() > longest(kind) {
        Some(format!("a label of {} bytes, on {kind}", label.len()))
    } else if kind == "vfat" && !fat_label(&label) {
        Some(format!("the label {label}, which mkfs.fat doesn't take"))
    } else {
        None
    };
    if let Some(text) = odd {
        let (what, line) = (source.into(), line.map_or(0, |l| l.line));
        return Err(NotUnderstood { what, line, text }.into());
    }
    let path = format!("{}/content/label", work.path(name));
    work.marks.value(path, Whence::File, source);
    Ok(Some(label))
}

/// The UUID of the KIND on the device NAME: the user's, else the one that the mountlist
/// has RECORDED and fstab has LISTED, if they agree.
fn uuid_of(
    work: &mut Work<'_>,
    name: &str,
    kind: &str,
    recorded: Option<String>,
    listed: Option<String>,
) -> Result<Option<String>, Refusal> {
    // autorewritten
    let called = work.called(name);
    let set = format!("{called}.fs-uuid");
    let path = format!("{}/content/uuid", work.path(name));
    if let Some(given) = work.asked.get(&set) {
        let Some(given) = fs_uuid(kind, given) else {
            let text = format!("--set {set}={given}: that isn't the UUID of a {kind}");
            return Err(Refusal::new(USAGE, text));
        };
        let listed = || Some((listed.as_deref()?, "/etc/fstab"));
        let backup = recorded.as_deref().map(|r| (r, MOUNTLIST)).or_else(listed);
        work.marks.answered(&set, path, &given, backup);
        return Ok(Some(given));
    }
    match (&recorded, &listed) {
        (Some(r), Some(l)) if r != l => {
            let what = format!("the UUID of {called}");
            let (r, l) = ((r.as_str(), MOUNTLIST), (l.as_str(), "/etc/fstab"));
            return Err(disagree(&what, r, l, Some(&set)));
        }
        (Some(_), l) => {
            let by: &[&str] = if l.is_some() { &["fstab"] } else { &[] };
            work.marks.checked(path, Whence::Record, MOUNTLIST, by);
        }
        (None, Some(_)) => work.marks.value(path, Whence::File, "/etc/fstab"),
        (None, None) => {}
    }
    Ok(recorded.or(listed))
}

/// What mkfs.fat takes for a label, whatever the locale.
fn fat_label(l: &str) -> bool {
    let ok = |b: u8| matches!(b, b' '..=b'~') && !b"*?.,;:/\\|+=<>[]\"".contains(&b);
    !l.starts_with(' ') && l.bytes().all(ok)
}

/// The UUIDs that neither the mountlist nor fstab has.
fn uuids(work: &mut Work<'_>) -> Result<(), Refusal> {
    // autorewritten
    let facts = work.facts;
    let nameless = |work: &Work<'_>, name: &str| work.contents[name].uuid.is_empty();
    let root = work.at("/").filter(|n| nameless(work, n));
    if let Some(name) = root.map(ToString::to_string) {
        let uuid = refs::root(facts, "UUID");
        let uuid = uuid.and_then(|u| fs_uuid(&work.contents[&name].kind, &u));
        if let Some(uuid) = uuid.filter(|u| !has(work, u)) {
            found(work, &name, uuid, "root= in the kernel command line");
        }
    }
    let boot = work.boot_device().filter(|n| nameless(work, n));
    if let Some(name) = boot.map(ToString::to_string) {
        // Of two nothing says which it is.
        let mut all = only_grubs(work, &name).into_keys();
        if let (Some(uuid), None) = (all.next(), all.next()) {
            found(work, &name, uuid, "grub.cfg");
        }
    }
    not_grubs(work);
    made_up(work)?;
    twice(work)
}

/// The file system on NAME has the UUID that SOURCE names.
fn found(work: &mut Work<'_>, name: &str, uuid: String, source: &str) {
    let path = format!("{}/content/uuid", work.path(name));
    work.marks.value(path, Whence::File, source);
    if let Some(c) = work.contents.get_mut(name) {
        c.uuid = uuid;
    }
}

/// The UUIDs that GRUB's files look for and nothing has, where the file system on NAME
/// can be meant, each with a file that has it.
fn only_grubs(work: &Work<'_>, name: &str) -> BTreeMap<String, String> {
    let kind = &work.contents[name].kind;
    refs::grub_uuids(work.facts)
        .into_iter()
        .filter_map(|(what, u)| Some((fs_uuid(kind, &u)?, what)))
        .filter(|(u, _)| !has(work, u) && !elsewhere(work, name, u))
        .collect()
}

/// A new UUID for each file system that still has none, if nothing looks for an old one.
fn made_up(work: &mut Work<'_>) -> Result<(), Refusal> {
    // autorewritten
    let facts = work.facts;
    let left = work.contents.iter().filter(|(_, c)| c.uuid.is_empty());
    let left: Vec<String> = left.map(|(name, _)| name.clone()).collect();
    if left.is_empty() {
        return Ok(());
    }
    let looked_for = refs::uuids(facts);
    let (mut paths, mut on, mut change) = (Vec::new(), Vec::new(), Vec::new());
    for name in &left {
        let kind = &work.contents[name].kind;
        let called = work.called(name);
        // One that some reference has may be this one.
        let odd = looked_for
            .iter()
            .find(|(_, u)| fs_uuid(kind, u).is_some_and(|u| !has(work, &u)));
        if let Some((what, uuid)) = odd {
            let uuid = show(uuid.as_bytes());
            return Err(Refusal::new(
                "needs_uuid",
                format!(
                    "the UUID of {called} isn't recorded, and {what} names {uuid}, which no \
                     device has.  If it is that one, give `--set {called}.fs-uuid={uuid}`"
                ),
            ));
        }
        let uuid = if kind == "vfat" {
            let hex = made_hex(facts, name).to_ascii_uppercase();
            format!("{}-{}", &hex[..4], &hex[4..8])
        } else {
            made_guid(facts, &format!("{called}/fs"))
        };
        paths.push(format!("{}/content/uuid", work.path(name)));
        on.push(format!("{called} ({uuid})"));
        change.push(format!("{called}.fs-uuid={uuid}"));
        if let Some(c) = work.contents.get_mut(name) {
            c.uuid = uuid;
        }
    }
    let words = Words {
        what: format!("a new UUID for the file system on {}", on.join(", ")),
        why: "the backup doesn't have the old one".into(),
        risk: "what names the old one doesn't find it".into(),
        change,
        ..Words::default()
    };
    let from = (Whence::Derived, MADE_UP);
    work.marks.guess("fs_uuid", paths, from, words);
    Ok(())
}

/// The file system with `/boot` has a UUID that only the mountlist has, and
/// GRUB's files look for one that nothing has.  Where fstab has a volume by its
/// name nothing else would show that one of the two is wrong.
fn not_grubs(work: &mut Work<'_>) {
    // autorewritten
    let Some(name) = work.boot_device() else {
        return;
    };
    let own = work.contents[name].uuid.as_str();
    let called = work.called(name);
    let set = format!("{called}.fs-uuid");
    let looked_for = || {
        let all = refs::uuids(work.facts);
        all.iter().any(|(_, u)| u.eq_ignore_ascii_case(own))
    };
    if own.is_empty() || work.asked.get(&set).is_some() || looked_for() {
        return;
    }
    let Some((other, what)) = only_grubs(work, name).pop_first() else {
        return;
    };
    let words = Words {
        what: format!("the UUID of the file system on {called}: {own}, by {MOUNTLIST}"),
        why: format!("{what} looks for {other} there, which nothing has"),
        risk: "what names the old one doesn't find it".into(),
        change: vec![format!("{set}={other}")],
        ..Words::default()
    };
    let paths = vec![format!("{}/content/uuid", work.path(name))];
    let from = (Whence::Record, MOUNTLIST);
    work.marks.guess("fs_uuid", paths, from, words);
}

/// Whether fstab has UUID at another place than the one NAME was mounted at:
/// then it may be another file system's, of which the mountlist has nothing,
/// and isn't taken without asking.
fn elsewhere(work: &Work<'_>, name: &str, uuid: &str) -> bool {
    // autorewritten
    let Some(own) = work.contents[name].mount.as_deref() else {
        return false;
    };
    let is = |l: &&FstabLine| {
        let named = refs::tag(&l.spec, "UUID");
        l.file.starts_with('/') && named.is_some_and(|u| u.eq_ignore_ascii_case(uuid))
    };
    let lines = work.facts.fstab.here().into_iter().flatten();
    let mut at = lines.filter(is).peekable();
    at.peek().is_some() && at.all(|l| l.file != own)
}

/// Whether a device has UUID already.
fn has(work: &Work<'_>, uuid: &str) -> bool {
    let mut all = work.contents.values();
    all.any(|c| c.uuid.eq_ignore_ascii_case(uuid))
}

/// Two with one UUID: nothing could tell them apart.
fn twice(work: &Work<'_>) -> Result<(), Refusal> {
    // autorewritten
    let mut all = BTreeMap::new();
    for (name, c) in &work.contents {
        let Some((first, other)) = all.insert(&c.uuid, (name, c)) else {
            continue;
        };
        let (a, b) = (work.called(first), work.called(name));
        if c.kind == btrfs::KIND && other.kind == btrfs::KIND {
            return Err(btrfs::several(&format!("{a} and {b} have its UUID")));
        }
        return Err(Refusal::new(
            "records_disagree",
            format!(
                "{a} and {b} have the same UUID, {}.  If one has another, give \
                 `--set {b}.fs-uuid=...`",
                c.uuid
            ),
        ));
    }
    Ok(())
}

/// The size of the device NAME.
pub(super) fn bytes(work: &Work<'_>, name: &str) -> u64 {
    if let Some((i, j)) = work.part(name) {
        let d = &work.disks[i];
        return d.parts[j].sectors.saturating_mul(d.sector);
    }
    let lv = work.volumes.lvs.iter().find(|l| l.name == name);
    lv.map_or(0, |l| l.bytes)
}

/// The one of ROWS that counts for the device NAME: that of the place it goes by, else the
/// last.  NAMED gives a row's device and place.  One of another device can be there too,
/// by a wrong digit in its name.
fn row_of<'a, R>(
    work: &Work<'_>,
    name: &str,
    rows: &'a Found<Vec<R>>,
    named: impl Fn(&R) -> (&str, &str),
) -> Option<&'a R> {
    // autorewritten
    let mount = work.contents.get(name)?.mount.as_deref();
    let own = |r: &&R| work.device(named(r).0).as_deref() == Some(name);
    let own = rows.here()?.iter().filter(own);
    own.max_by_key(|r| Some(named(r).1) == mount)
}

/// `df`'s total, used and available of NAME, in bytes.  Not where the total is more
/// than the device has, so that one of them is wrong.
pub(super) fn df(work: &Work<'_>, name: &str) -> Option<(u64, u64, u64)> {
    // It shows a device once, wherever it is mounted.
    let row = row_of(work, name, &work.facts.df, |r| (&r.device, &r.target))?;
    let total = row.total.checked_mul(1024)?;
    let used = row.used.checked_mul(1024)?;
    let available = row.available.checked_mul(1024)?;
    let device = bytes(work, name);
    let can_be = total <= device || device == 0 || resized(work, name);
    can_be.then_some((total, used, available))
}

/// The same of `df -i`.
fn df_inodes<'a>(work: &Work<'a>, name: &str) -> Option<&'a InodeRow> {
    let rows = &work.facts.df_inodes;
    row_of(work, name, rows, |r| (&r.device, &r.target))
}

/// The largest blocks that `df`'s numbers leave possible on NAME.  The kernel
/// counts in whole blocks, also what it takes off for the file system itself, so
/// each number is a multiple of the block size.  It says nothing against smaller
/// ones.
pub(super) fn most(work: &Work<'_>, name: &str) -> u64 {
    let all = df(work, name).map_or(0, |(total, used, available)| total | used | available);
    1u64.checked_shl(all.trailing_zeros()).unwrap_or(u64::MAX)
}

/// Whether `df` proves that NAME's blocks were of 1024 bytes: two of its numbers are
/// odd.  A single one can be so by a wrong digit in a damaged log.
fn least_is_sure(work: &Work<'_>, name: &str) -> bool {
    df(work, name).is_some_and(|(total, used, available)| {
        let all = [total, used, available].into_iter();
        all.filter(|n| n / EXT_LEAST % 2 == 1).count() >= 2
    })
}

/// Total less used, in BLOCK, where it can be true for a file system of
/// BLOCKS.
fn free(work: &Work<'_>, name: &str, block: u64, blocks: u64) -> Option<u64> {
    if resized(work, name) {
        return None;
    }
    let (total, used, _) = df(work, name)?;
    let free = total.checked_sub(used)? / block;
    (free < blocks).then_some(free)
}

/// Whether the user has given NAME another size: what `df` counted there says
/// nothing of the new one.
pub(super) fn resized(work: &Work<'_>, name: &str) -> bool {
    let is_part = work.part(name).is_some();
    let what = if is_part { "sectors" } else { "extents" };
    work.asked.has(&format!("{}.{what}", work.called(name)))
}

/// A device that the user has made too small for its own files.
fn shrunk(work: &Work<'_>) -> Result<(), Refusal> {
    // autorewritten
    for name in work.contents.keys().filter(|n| resized(work, n)) {
        let all = bytes(work, name);
        if let Some((_, used, _)) = df(work, name)
            && used > all
        {
            let text = format!(
                "--set gives {} {} KiB, but {} KiB were in use there",
                work.called(name),
                all / 1024,
                used / 1024
            );
            return Err(Refusal::new(USAGE, text));
        }
    }
    Ok(())
}

/// The disks that NAME is on, and the bytes in a sector of each.
fn disks_of(work: &Work<'_>, name: &str) -> Vec<(usize, u64)> {
    let disk = |n: &str| work.part(n).map(|(i, _)| (i, work.disks[i].sector));
    if let Some(one) = disk(name) {
        return vec![one];
    }
    let lv = work.volumes.lvs.iter().find(|l| l.name == name);
    let under = lv.into_iter().flat_map(|l| &l.slaves);
    under.filter_map(|s| disk(s)).collect()
}

/// The bytes in a sector of NAME, the biggest of the disks it is on: no block
/// can be smaller.
pub(super) fn sector(work: &Work<'_>, name: &str) -> u64 {
    let all = disks_of(work, name).into_iter().map(|(_, bytes)| bytes);
    all.max().unwrap_or(512)
}

/// Disks with sectors that are larger than the blocks that `df` counts there: one of
/// the two is wrong.
fn larger_than_blocks(work: &mut Work<'_>) {
    // autorewritten
    let mut all: BTreeMap<(usize, u64), Vec<String>> = BTreeMap::new();
    let counted = work.contents.iter();
    for (name, _) in counted.filter(|(_, c)| c.ext() || c.kind == "xfs") {
        let blocks = most(work, name);
        for disk in disks_of(work, name).into_iter().filter(|d| blocks < d.1) {
            all.entry(disk).or_default().push(work.called(name));
        }
    }
    for ((i, bytes), on) in all {
        let words = Words {
            what: format!("{bytes}-byte sectors on {}", work.disks[i].name),
            why: format!(
                "fdisk in Mondo's log has them, but `df` counts smaller blocks on {}, and no file \
                 system on such a disk has any",
                on.join(", ")
            ),
            risk: "if the sectors were smaller, the partitions aren't where the table says".into(),
            ..Words::default()
        };
        let paths = vec![format!("/storage/disks/{i}/logical_sector_size")];
        let from = (Whence::Log, "fdisk in Mondo's log");
        work.marks
            .open("sector_size", OpenKind::Guess, paths, from, words);
    }
}

/// Whether V is a kernel's version: a number, a dot, a number.
pub(super) fn is_kernel(v: &str) -> bool {
    let major = v.split_once('.').map(|(major, _)| major);
    major.is_some_and(|m| m.parse::<u32>().is_ok()) && kernel_version(v).is_some()
}

/// The version of the oldest kernel that the system can start with.
pub(super) fn oldest(facts: &Facts) -> Option<(u32, u32)> {
    let all = boot::kernels(facts);
    all.iter().filter_map(|v| kernel_version(v)).min()
}

/// mke2fs makes one with fewer blocks only at times.
const EXT_BLOCKS: u64 = 128;
/// The smallest blocks of an ext file system.
const EXT_LEAST: u64 = 1024;
/// More kept for root than one block of so many is odd: mke2fs keeps one of 20, and what
/// the kernel keeps itself isn't counted.
const RESERVE_SHARE: u64 = 10;
/// The two features that newer `mke2fs.conf`s add.
const EXT_NEWER: [&str; 2] = ["metadata_csum_seed", "orphan_file"];

const NO_FEATURES: &str = "Mondo doesn't record which features a file system had";
/// What else a layout can't have: `judge::ORDINARY`.
const EXT_OTHERS: &str = "Nor does it record other settings, such as what the kernel does after \
                          an error (`tune2fs -e`): the new file system has the usual ones";
const XFS_OTHERS: &str = "Nor does it record other settings, such as stripes, the size of \
                          directory blocks and how much room inodes may take (`imaxpct`): the \
                          new file system has the usual ones";
const CANT_READ: &str = "the system doesn't start if its GRUB or its kernel can't read one of them";
/// What `mke2fs` works out from the block size, for people: `blocks`,
/// `free_blocks`, `reserved_blocks`, `blocks_per_group`, `inodes_per_group`,
/// `first_data_block` and `reserved_gdt_blocks`.
pub(super) const GO_BY_BLOCKS: &str = "if the blocks of a file system had another size, its \
                                       numbers of blocks (all, free, kept for root), the groups \
                                       of blocks and inodes, the first block and the room to \
                                       grow were others too";

/// What `mke2fs.conf` says for a file system of KIND and BYTES.
struct Defaults {
    features: Vec<&'static str>,
    dropped: Vec<String>,
    block_size: u64,
    inode_size: u64,
    /// The file gives a list that can be used.
    from_file: bool,
}

impl Defaults {
    /// Drops FEATURE, if it is there.
    fn without(&mut self, feature: &str) {
        let before = self.features.len();
        self.features.retain(|f| *f != feature);
        if self.features.len() < before {
            self.dropped.push(feature.into());
        }
    }
}

/// All this program knows, in holt's order, which is the kernel's: those holt makes
/// anywhere, and the newer ones.
fn all_ext() -> impl Iterator<Item = &'static str> {
    EXT4_BASE.into_iter().chain(EXT_NEWER)
}

/// NAME, if this program knows such a feature.
fn known_ext(name: &str) -> Option<&'static str> {
    all_ext().find(|f| *f == name)
}

/// The features of a KIND where nothing says which.
fn usual(kind: &str) -> Vec<&'static str> {
    // autorewritten
    let ext2 = [
        "ext_attr",
        "resize_inode",
        "dir_index",
        "filetype",
        "sparse_super",
        "large_file",
    ];
    let takes = |f: &&str| match kind {
        "ext4" => true,
        "ext3" => *f == "has_journal" || ext2.contains(f),
        _ => ext2.contains(f),
    };
    EXT4_BASE.into_iter().filter(takes).collect()
}

/// Whether mke2fs makes a KIND with ON, and the kernel then takes it for that
/// kind.
fn sound(kind: &str, on: &[&str]) -> bool {
    // autorewritten
    let has = |f: &str| on.contains(&f);
    // Each needs the other.
    let pairs = [
        ("resize_inode", "sparse_super"),
        ("64bit", "extent"),
        ("orphan_file", "has_journal"),
        ("metadata_csum_seed", "metadata_csum"),
    ];
    let own = if kind == "ext4" {
        has("has_journal") && has("extent")
    } else {
        // ext3 is ext2 with a journal, and anything newer makes it ext4.
        let known = usual("ext3");
        has("has_journal") == (kind == "ext3") && on.iter().all(|f| known.contains(f))
    };
    own && pairs.iter().all(|(f, needs)| !has(f) || has(needs))
}

/// How mke2fs makes a KIND on a device of so many BYTES and bytes in a SECTOR, by CONF.
fn defaults(conf: Option<&Mke2fs>, kind: &str, bytes: u64, sector: u64) -> Defaults {
    // autorewritten
    let mut out = Defaults {
        features: usual(kind),
        dropped: Vec::new(),
        block_size: 4096.max(sector),
        inode_size: 256,
        from_file: false,
    };
    let Some(conf) = conf else {
        return out;
    };
    // mke2fs's size classes.
    let class = if bytes < 3 * MIB {
        Some("floppy")
    } else if bytes < 512 * MIB {
        Some("small")
    } else {
        None
    };
    let types = [Some(kind), class].into_iter().flatten();
    let types: Vec<_> = types.filter_map(|t| conf.types.get(t)).collect();
    // The last that has it wins.
    let value = |key: &str| {
        let own = types.iter().rev().find_map(|t| t.get(key));
        own.or_else(|| conf.defaults.get(key)).map(String::as_str)
    };
    let power = |key: &str, least: u64, most: u64| {
        let n: u64 = value(key)?.trim_start_matches('-').parse().ok()?;
        (n.is_power_of_two() && (least..=most).contains(&n)).then_some(n)
    };
    if let Some(n) = power("blocksize", 1024, 4096) {
        // As mke2fs does it.
        out.block_size = n.max(sector);
    }
    if let Some(n) = power("inode_size", 128, out.block_size) {
        out.inode_size = n;
    }
    let Some(base) = value("base_features") else {
        return out;
    };

    let own = types.iter().filter_map(|t| t.get("features"));
    let lists = std::iter::once(base).chain(own.map(String::as_str));
    let mut on: BTreeSet<&str> = BTreeSet::new();
    for f in lists.flat_map(|l| l.split([',', ' ', '\t'])) {
        match f.strip_prefix('^') {
            Some(off) => on.remove(off),
            None => !f.is_empty() && on.insert(f),
        };
    }
    let all: Vec<_> = all_ext().filter(|f| on.contains(f)).collect();
    // None at all is no ext2 either: the file is cut off or damaged there.
    if all.is_empty() || !sound(kind, &all) {
        return out;
    }
    let dropped = on.into_iter().filter(|f| known_ext(f).is_none());
    out.dropped = dropped.map(Into::into).collect();
    out.features = all;
    out.from_file = true;
    out
}

/// GRUB 2.12 is the first that reads `metadata_csum_seed`.
fn grub_reads_seed(facts: &Facts) -> bool {
    let version = || {
        let version = facts.config.here()?.loader_version.as_deref()?;
        kernel_version(version.split_whitespace().next_back()?)
    };
    version().is_some_and(|v| v >= (2, 12))
}

/// What is to be said of all ext file systems at once, gathered while each is planned.
#[derive(Default)]
struct ExtWords {
    /// The paths of all that is a guess.
    paths: Vec<String>,
    /// Type, how it is made, and where: those that are made alike together.
    alike: Vec<(String, String, Vec<String>)>,
    /// Some have features that the file doesn't give.
    usual: bool,
    /// Some have a block size that is a guess.
    unsure: bool,
    /// Where `df` only hints at a smaller one.
    hinted: Vec<String>,
    /// The devices without a number of inodes, and the paths of those numbers.
    uncounted: Vec<String>,
    uncounted_paths: Vec<String>,
    /// Each feature that is dropped, and where.
    dropped: BTreeMap<String, Vec<String>>,
}

/// The contents of the ext file systems among NAMES.
fn ext(work: &mut Work<'_>, names: &[String]) -> Result<(), Refusal> {
    // autorewritten
    let facts = work.facts;
    let mine: Vec<&String> = names.iter().filter(|n| work.contents[*n].ext()).collect();
    if mine.is_empty() {
        return Ok(());
    }
    // Only this one is read by GRUB, so only this one goes without what it can't read.
    let boot = work.boot_device().map(ToString::to_string);
    let boot = boot.filter(|_| !grub_reads_seed(facts));
    let old_kernel = oldest(facts).is_none_or(|v| v < (5, 15));
    let mut words = ExtWords::default();
    for name in mine {
        let kind = &work.contents[name].kind;
        let (device, sector) = (bytes(work, name), sector(work, name));
        let mut made = defaults(facts.mke2fs.here(), kind, device, sector);
        if boot.as_ref() == Some(name) {
            made.without("metadata_csum_seed");
        }
        if old_kernel {
            made.without("orphan_file");
        }
        one_ext(work, name, made, &mut words)?;
    }
    words.say(work);
    Ok(())
}

/// The ext file system NAME, which mke2fs would make as MADE says.
fn one_ext(
    work: &mut Work<'_>,
    name: &str,
    made: Defaults,
    words: &mut ExtWords,
) -> Result<(), Refusal> {
    // autorewritten
    let (device, called) = (bytes(work, name), work.called(name));
    let kind = work.contents[name].kind.clone();
    let block = block_of(work, name, made.block_size);
    let blocks = device / block;
    if blocks < EXT_BLOCKS {
        return Err(small(&called, &kind, device, EXT_BLOCKS * block));
    }
    // An inode is no larger than a block.
    let inode_size = made.inode_size.min(block);
    let features = made.features;

    let at = format!("{}/content", work.path(name));
    words.paths.push(format!("{at}/features"));
    let path = format!("{at}/block_size");
    // None is smaller.
    let sure = block == EXT_LEAST && least_is_sure(work, name);
    if sure {
        work.marks.value(path, Whence::Log, DF);
    } else {
        words.paths.push(path);
        words.unsure = true;
        if block < made.block_size {
            words.hinted.push(called.clone());
        }
    }
    words.paths.push(format!("{at}/inode_size"));
    let path = format!("{at}/blocks");
    work.marks.value(path, Whence::Derived, "the device's size");

    let path = format!("{at}/inodes");
    let inodes = df_inodes(work, name).map(|r| r.all);
    // More would leave little room for files: the count is another's, or damaged.
    let fits = |n: &u64| {
        let all = n.checked_mul(inode_size);
        *n > 0 && all.is_some_and(|all| all < device / 8 * 3)
    };
    let inodes = inodes.filter(fits);
    if inodes.is_some() {
        work.marks.value(path, Whence::Log, "df -i in Mondo's log");
    } else {
        words.uncounted.push(called.clone());
        words.uncounted_paths.push(path);
    }
    let free_blocks = free(work, name, block, blocks);
    if free_blocks.is_some() {
        let path = format!("{at}/free_blocks");
        work.marks.value(path, Whence::Log, DF);
    }
    let reserved_blocks = reserved(work, name, (block, blocks), &features);
    if let Some(kept) = reserved_blocks {
        let path = format!("{at}/reserved_blocks");
        work.marks.value(path.clone(), Whence::Log, DF);
        if kept > blocks / RESERVE_SHARE {
            much_kept(work, &called, path, (kept, blocks));
        }
    }

    for f in made.dropped {
        words.dropped.entry(f).or_default().push(called.clone());
    }
    words.usual |= !made.from_file;
    // The value of a guess is told, for whoever has to say yes to it.
    let guessed = if sure {
        String::new()
    } else {
        format!("block size {block}, ")
    };
    let list = features.join(" ");
    let how = format!("{guessed}inode size {inode_size}, features {list}");
    words.made_so(kind, how, called);
    if let Some(c) = work.contents.get_mut(name) {
        c.features = features;
        c.block_size = Some(block);
        c.inode_size = Some(inode_size);
        c.blocks = Some(blocks);
        c.inodes = inodes;
        c.free_blocks = free_blocks;
        c.reserved_blocks = reserved_blocks;
    }
    Ok(())
}

impl ExtWords {
    /// The KIND on the device CALLED so is made as HOW says.
    fn made_so(&mut self, kind: String, how: String, called: String) {
        let mut alike = self.alike.iter_mut();
        match alike.find(|(k, h, _)| *k == kind && *h == how) {
            Some((_, _, on)) => on.push(called),
            None => self.alike.push((kind, how, vec![called])),
        }
    }

    /// Tells of them all.
    fn say(self, work: &mut Work<'_>) {
        // autorewritten
        let alike = self.alike.iter();
        let alike = alike.map(|(kind, how, on)| format!("{kind} on {}: {how}", on.join(", ")));
        let hint = if self.hinted.is_empty() {
            String::new()
        } else {
            format!(
                "; `df`'s numbers in the log hint at smaller blocks than usual on {}, but don't \
                 prove them",
                self.hinted.join(", ")
            )
        };
        let words = Words {
            what: alike.collect::<Vec<_>>().join("; "),
            why: format!("{NO_FEATURES}{hint}.  {EXT_OTHERS}"),
            risk: if self.unsure {
                format!("{CANT_READ}; {GO_BY_BLOCKS}")
            } else {
                CANT_READ.into()
            },
            ..Words::default()
        };
        let from = if self.usual {
            (Whence::Default, "the usual ones")
        } else {
            (Whence::File, MKE2FS)
        };
        work.marks.guess("ext_features", self.paths, from, words);

        if !self.uncounted.is_empty() {
            let on = self.uncounted.join(", ");
            let words = Words {
                what: format!("the number of inodes on {on} is left to mkfs"),
                why: "the log has no `df -i` for it that can be used".into(),
                risk: "with very many small files the restore can run out of inodes".into(),
                ..Words::default()
            };
            let from = (Whence::Default, "mke2fs");
            work.marks
                .guess("ext_inodes", self.uncounted_paths, from, words);
        }
        if !self.dropped.is_empty() {
            let dropped = self.dropped.iter();
            let dropped = dropped.map(|(f, on)| {
                let f = show(f.as_bytes());
                format!("{f} on {}", on.join(", "))
            });
            let dropped = dropped.collect::<Vec<_>>().join("; ");
            let text = format!("not turned on, though {MKE2FS} has it: {dropped}");
            work.marks.note("feature_dropped", text);
        }
    }
}

/// KEPT of the BLOCKS on the device CALLED so, the value at PATH, are for root alone.
fn much_kept(work: &mut Work<'_>, called: &str, path: String, (kept, blocks): (u64, u64)) {
    // autorewritten
    let share = kept * 100 / blocks;
    let words = Words {
        what: format!("{kept} of the {blocks} blocks on {called} are kept for root, {share} %"),
        why: "`df` in Mondo's log says so.  mke2fs keeps 5 %, so someone wanted more, or a \
              number in the log is damaged"
            .into(),
        risk: "programs find the file system full while there is room.  `tune2fs -m 5` on it \
               makes that 5 %, also later"
            .into(),
        ..Words::default()
    };
    let from = (Whence::Log, DF);
    work.marks
        .open("much_kept", OpenKind::Guess, vec![path], from, words);
}

/// The block size for the ext file system NAME: USUAL, unless `df` shows that it
/// was smaller.  Then the only other that mke2fs takes by itself, but no
/// smaller than a sector.
fn block_of(work: &Work<'_>, name: &str, usual: u64) -> u64 {
    if usual <= most(work, name) {
        usual
    } else {
        EXT_LEAST.max(sector(work, name))
    }
}

/// The blocks root alone may use.  `df` leaves them out of what is available,
/// and the kernel's own reserve too.
fn reserved(
    work: &Work<'_>,
    name: &str,
    (block, blocks): (u64, u64),
    features: &[&str],
) -> Option<u64> {
    // autorewritten
    if resized(work, name) {
        return None;
    }
    let (total, used, available) = df(work, name)?;
    // Full: any part of the reserve may be in use.
    if available == 0 {
        return None;
    }
    let left = total.checked_sub(used)?.checked_sub(available)? / block;
    let own = if features.contains(&"extent") {
        (blocks / 50).min(4096)
    } else {
        0
    };
    // tune2fs takes no more.
    left.checked_sub(own).filter(|kept| *kept <= blocks / 2)
}

/// Those of the XFS, as the oldest kernel can read them.
fn xfs(work: &mut Work<'_>, names: &[String]) -> Result<(), Refusal> {
    // autorewritten
    let is_xfs = |n: &&String| work.contents[*n].kind == "xfs";
    let mine: Vec<&String> = names.iter().filter(is_xfs).collect();
    if mine.is_empty() {
        return Ok(());
    }
    // The newest that every kernel of the system can read.
    let kernel = oldest(work.facts).unwrap_or((0, 0));
    let mut profiles = XFS_PROFILES.iter().rev();
    let Some(((major, minor), features)) = profiles.find(|(since, _)| *since <= kernel) else {
        let text = format!(
            "the oldest installed kernel is {}.{}, too old for an XFS that can be made here",
            kernel.0, kernel.1
        );
        return Err(Refusal::new("kernel_old", text));
    };
    let mut paths = Vec::new();
    let mut sizes: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for name in mine {
        let at = format!("{}/content", work.path(name));
        // Always this unless told otherwise, and then what `df` leaves.
        let block = most(work, name).min(4096).max(sector(work, name));
        let blocks = bytes(work, name) / block;
        let free = free(work, name, block, blocks);
        if free.is_some() {
            let path = format!("{at}/free_blocks");
            work.marks.value(path, Whence::Log, DF);
        }
        let path = format!("{at}/blocks");
        work.marks.value(path, Whence::Derived, "the device's size");
        paths.push(format!("{at}/features"));
        paths.push(format!("{at}/block_size"));
        sizes.entry(block).or_default().push(work.called(name));
        if let Some(c) = work.contents.get_mut(name) {
            c.features = features.to_vec();
            c.block_size = Some(block);
            c.blocks = Some(blocks);
            c.free_blocks = free;
        }
    }
    let sizes = sizes.iter();
    let sizes = sizes.map(|(block, on)| format!("on {}: block size {block}", on.join(", ")));
    let words = Words {
        what: format!(
            "XFS {}, features {} (those for Linux {major}.{minor} and later)",
            sizes.collect::<Vec<_>>().join("; "),
            features.join(" "),
        ),
        why: format!("{NO_FEATURES}.  {XFS_OTHERS}"),
        risk: CANT_READ.into(),
        ..Words::default()
    };
    let from = (Whence::Derived, "the oldest installed kernel");
    work.marks.guess("xfs_features", paths, from, words);
    Ok(())
}

const SECTOR: u64 = 512;

/// The sectors of 512 bytes that `df` shows for a FAT of BITS on SECTORS, with
/// CLUSTER sectors a cluster, as mkfs.fat 4.2 lays it out: ALIGNED as it does
/// by itself, or with its `-a`.
fn fat_total(sectors: u64, bits: u64, cluster: u64, aligned: bool) -> Option<u64> {
    // autorewritten
    let step = if aligned { cluster } else { 1 };
    // FAT32 has 32 reserved, the others a root directory of 512 entries.
    let (reserved, root): (u64, u64) = if bits == 32 { (32, 0) } else { (1, 32) };
    let start = reserved.next_multiple_of(step) + root.next_multiple_of(step);
    let left = sectors.checked_sub(start)?;
    // The first with room for all clusters and two more.
    let least = left * bits / (8 * cluster * SECTOR + 2 * bits);
    let mut fat = least.max(1).next_multiple_of(step);
    // `least` is less than two sectors short, so the third at the latest has room.
    for _ in 0..8 {
        let clusters = left.checked_sub(2 * fat)? / cluster;
        if ((clusters + 2) * bits).div_ceil(8 * SECTOR) <= fat {
            let right = match bits {
                12 => clusters <= 4084,
                16 => (4085..=65524).contains(&clusters),
                _ => true,
            };
            return right.then_some(clusters * cluster);
        }
        fat += step;
    }
    None
}

/// FAT bits of a file system on SECTORS of which `df` shows TOTAL bytes, and
/// its cluster size if only one gives that; `None` if two kinds do, or none.
///
/// The total must be right to the KiB, up to which `df` rounds.  FAT32 has nearly that of a FAT16
/// with clusters half as big, and mkfs.fat makes either at any size.
fn fat_bits(sectors: u64, total: u64) -> Option<(u64, Option<u64>)> {
    // autorewritten
    let mut found = BTreeSet::new();
    // mkfs.fat makes whole tracks of it, as long as the disk says they are.
    for whole in [1, 16, 32, 63].map(|track| sectors / track * track) {
        for bits in [12, 16, 32] {
            for cluster in (0..8).map(|power| 1 << power) {
                let shows = |aligned| {
                    let shown = fat_total(whole, bits, cluster, aligned);
                    shown.is_some_and(|s| s.div_ceil(2) == total / 1024)
                };
                if shows(true) || shows(false) {
                    found.insert((bits, cluster));
                }
            }
        }
    }
    // Sorted by the kind first: these two tell of all between them.
    let (first, last) = (found.first()?, found.last()?);
    (first.0 == last.0).then(|| (first.0, (first == last).then_some(first.1)))
}

/// The kind of each FAT: what the log tells, and on an ESP a guess.  All else is left to
/// mkfs.fat.
fn fat(work: &mut Work<'_>, names: &[String]) {
    // autorewritten
    let (mut on, mut paths) = (Vec::new(), Vec::new());
    for name in names {
        let Some((i, _)) = work
            .part(name)
            .filter(|_| work.contents[name].kind == "vfat")
        else {
            continue;
        };
        let (device, usual) = (bytes(work, name), work.disks[i].sector == SECTOR);
        let at = format!("{}/content/fat_bits", work.path(name));
        // For smaller ones, and those with bigger sectors, it wasn't tried.
        let tried = usual && device >= 64 * MIB;
        let counted = tried.then(|| df(work, name)).flatten();
        let known = counted.and_then(|(total, ..)| fat_bits(device / SECTOR, total));
        // FAT32 has 65525 clusters or more: 256 MiB of them with 4096 bytes.
        let enough = if usual { 64 * MIB } else { 260 * MIB };
        let (bits, cluster) = match known {
            Some((bits, cluster)) => {
                work.marks.value(at, Whence::Log, DF);
                (Some(bits), cluster)
            }
            None if device >= enough && is_esp(work, name) => {
                on.push(name.as_str());
                paths.push(at);
                (Some(32), None)
            }
            None => (None, None),
        };
        if let Some(c) = work.contents.get_mut(name) {
            (c.fat_bits, c.cluster) = (bits, cluster);
        }
    }
    if !on.is_empty() {
        let words = Words {
            what: format!("FAT32 on {}", on.join(", ")),
            why: "the log's `df` doesn't tell whether it was FAT16 or FAT32".into(),
            risk: "some old firmware may not read the EFI system partition".into(),
            ..Words::default()
        };
        let from = (Whence::Default, "usual for an ESP");
        work.marks.guess("fat_bits", paths, from, words);
    }
}

/// Whether the firmware starts the machine from the file system on NAME.
fn is_esp(work: &Work<'_>, name: &str) -> bool {
    let mount = work.contents[name].mount.as_ref();
    work.uefi && work.facts.esps.iter().any(|e| Some(&e.mount) == mount)
}

pub(super) const LOST: &str = "what was there is lost: it must come from another backup";
/// The same where the records don't show that there was something.
const PERHAPS_LOST: &str = "if something was there, it is lost: it must come from another backup";

/// The inodes that `df -i` shows of a file system of KIND with nothing on it, and
/// with the features that can have some of their own: ext has 10 and
/// `lost+found`, then `orphan_file` and project quotas; XFS the root and two of
/// the realtime device's, then three for quotas.  FAT has none to count.
fn inodes_of_none(kind: &str) -> Option<(u64, u64)> {
    match kind {
        "ext2" | "ext3" => Some((11, 11)),
        "ext4" => Some((11, 13)),
        "xfs" => Some((3, 6)),
        _ => None,
    }
}

/// Why the backup has no files from MOUNT, as far as its records tell.
fn excluded(facts: &Facts, mount: &str) -> &'static str {
    if left::is_excluded(facts, mount) {
        "it was mounted, but excluded when the backup was made"
    } else {
        "it was mounted, but the backup has no files of it"
    }
}

/// The same where no record counts the files that were there, and what to do.
pub(super) fn why_empty(facts: &Facts, mount: &str) -> (String, &'static str) {
    unknown(excluded(facts, mount))
}

fn unknown(why: &str) -> (String, &'static str) {
    let why = format!("{why}, and nothing shows whether there were any");
    (why, PERHAPS_LOST)
}

/// The file system of KIND on NAME, mounted at MOUNT, of which the backup has
/// no files.  It is only sure that there weren't any where Mondo looked there and
/// the log shows no more in use than an empty one has.
fn without_files(work: &mut Work<'_>, name: &str, mount: &str, kind: &str) {
    // autorewritten
    let facts = work.facts;
    let shown = show(mount.as_bytes());
    let on = format!("{} ({shown})", work.called(name));
    let used = df_inodes(work, name).and_then(|r| r.used);
    let counted = used.zip(inodes_of_none(kind));
    if let Some((used, (least, _))) = counted
        && used <= least
        && left::was_read(facts, mount)
    {
        let text = format!(
            "{on} is made empty, as it was: `df -i` in Mondo's log shows no more inodes in use \
             there than an empty {kind} has"
        );
        work.marks.note("was_empty", text);
        return;
    }
    // Who excluded it knows of it, whatever was on top.
    let top = if left::is_excluded(facts, mount) {
        None
    } else {
        flow::on_top(work, name, mount)
    };
    let excluded = match top {
        Some(top) => format!(
            "during the backup {shown} was {}, so the backup has no files of it",
            top.shown(mount)
        ),
        None => excluded(facts, mount).into(),
    };
    let (why, risk) = match counted {
        Some((used, (_, most))) if used <= most => {
            let why = format!(
                "{excluded}.  It may have been empty: `df -i` in Mondo's log shows {used} inodes \
                 in use there, and an empty {kind} has up to {most} of its own"
            );
            (why, PERHAPS_LOST)
        }
        Some((used, _)) => {
            let why = format!(
                "{excluded}.  There were some: `df -i` in Mondo's log shows {used} inodes in use \
                 there"
            );
            (why, LOST)
        }
        None => unknown(&excluded),
    };
    let words = Words {
        what: format!("{on} gets a new, empty file system"),
        why,
        risk: risk.into(),
        ..Words::default()
    };
    let paths = vec![format!("{}/content", work.path(name))];
    let from = (Whence::Record, MOUNTLIST);
    work.marks.left_out("mount_empty", paths, from, words);
}

/// What is made but stays empty.
fn empty(work: &mut Work<'_>) {
    // autorewritten
    let mut mounts = Vec::new();
    // `btrfs` has said it of each subvolume.
    for (name, c) in work.contents.iter().filter(|c| c.1.kind != btrfs::KIND) {
        let empty = |m: &&String| *m != "/" && refuse::files_at(work.facts, m) == 0;
        if let Some(m) = c.mount.as_ref().filter(empty) {
            mounts.push((name.clone(), m.clone(), c.kind.clone()));
        }
    }
    for (name, mount, kind) in mounts {
        without_files(work, &name, &mount, &kind);
    }
    let parts = work.disks.iter().flat_map(|d| &d.parts);
    let parts = parts.filter(|p| !p.no_content()).map(|p| &p.name);
    let lvs = work.volumes.lvs.iter().map(|l| &l.name);
    let without = |n: &&String| !work.contents.contains_key(*n);
    let all: [(_, Vec<&String>); 2] = [
        ("empty_partition", parts.filter(without).collect()),
        ("empty_lv", lvs.filter(without).collect()),
    ];
    for (code, names) in all {
        if names.is_empty() {
            continue;
        }
        let path = |n: &&String| format!("{}/content", work.path(n));
        let paths = names.iter().map(path).collect();
        let list: Vec<String> = names.iter().map(|n| with_format(work, n)).collect();
        let words = Words {
            what: format!("{} is made, but stays empty", list.join(", ")),
            why: "nothing of it is in the backup".into(),
            risk: LOST.into(),
            ..Words::default()
        };
        let from = (Whence::Record, MOUNTLIST);
        work.marks.left_out(code, paths, from, words);
    }
}

/// NAME as the user knows it, and the type that the mountlist has for it.
fn with_format(work: &Work<'_>, name: &str) -> String {
    let mut rows = work.facts.mountlist.here().into_iter().flatten();
    let row = rows.find(|r| work.device(&r.device).as_deref() == Some(name));
    let format = row.map_or_else(String::new, |r| format!(" ({})", show(r.format.as_bytes())));
    format!("{}{format}", work.called(name))
}

#[cfg(test)]
mod tests {
    use super::super::fdisk::{PartKind, TableKind};
    use super::super::mountlist::RowSize;
    use super::super::tables::DfRow;
    use super::super::testing::{free as df_row, *};
    use super::super::{Bad, Found};
    use super::*;
    use crate::json::Value;

    // What the tests change in the facts.

    fn row_at<'a>(f: &'a mut Facts, mount: &str) -> &'a mut MountRow {
        let mut all = here(&mut f.mountlist).iter_mut();
        all.find(|r| r.mount == mount).unwrap()
    }

    fn line_at<'a>(f: &'a mut Facts, file: &str) -> &'a mut FstabLine {
        let mut all = here(&mut f.fstab).iter_mut();
        all.find(|l| l.file == file).unwrap()
    }

    fn df_at<'a>(f: &'a mut Facts, target: &str) -> &'a mut DfRow {
        let mut all = here(&mut f.df).iter_mut();
        all.find(|r| r.target == target).unwrap()
    }

    /// F's `df` of TARGET counts so many KiB.
    fn counts(f: &mut Facts, target: &str, (total, used, available): (u64, u64, u64)) {
        let row = df_at(f, target);
        (row.total, row.used, row.available) = (total, used, available);
    }

    /// F with the partition PART, from 0, of so many sectors, and no record that has
    /// another size.
    fn sized(f: &mut Facts, part: usize, sectors: u64) {
        // autorewritten
        let p = &mut vda(f).parts[part];
        p.sectors = sectors;
        let device = p.device.clone();
        for r in here(&mut f.mountlist) {
            if r.device == device {
                r.size = RowSize::Kib(sectors / 2);
            }
        }
        (f.partitions, f.swaps) = (Found::Absent, Found::Absent);
        (f.df, f.df_inodes) = (Found::Absent, Found::Absent);
    }

    /// F with a disk whose sectors have so many bytes.
    fn in_sectors_of(mut f: Facts, disk: usize, sector: u32) -> Facts {
        let by = u64::from(sector / 512);
        let d = &mut here(&mut f.fdisk)[disk];
        d.sector_size = Some(sector);
        for p in &mut d.parts {
            (p.start, p.sectors) = (p.start / by, p.sectors / by);
        }
        f
    }

    /// A `deb` with a KIND of 1 GiB on vdb1 at /srv, of which both records know nothing
    /// but the label.
    fn with_srv(kind: &str) -> Facts {
        and_srv(deb(), kind)
    }

    /// F with the same.
    fn and_srv(mut f: Facts, kind: &str) -> Facts {
        row(&mut f, &format!("/dev/vdb1 /srv {kind} 1048576 data"));
        line(&mut f, &format!("LABEL=data /srv {kind} defaults 2"));
        below(&mut f, "srv", 3);
        let vdb = &mut here(&mut f.fdisk)[1];
        let parts = ["1 2048 2097152 83"];
        *vdb = disk("/dev/vdb", vdb.bytes, TableKind::Dos, "11223344", &parts);
        f
    }

    /// F with these kernels and no others.
    fn kernels(f: &mut Facts, all: &[&str]) {
        let kept = &mut f.names.kept;
        kept.retain(|n, _| !n.starts_with("boot/vmlinuz-") && !n.starts_with("usr/lib/modules/"));
        for v in all {
            keep(f, &format!("boot/vmlinuz-{v} usr/lib/modules/{v}"));
        }
    }

    /// F with a KIND at /boot, by all records.
    fn boot_is(f: &mut Facts, kind: &str) {
        row_at(f, "/boot").format = kind.into();
        line_at(f, "/boot").fstype = kind.into();
        let mut mounts = here(&mut f.mounts).iter_mut();
        mounts.find(|m| m.target == "/boot").unwrap().fstype = kind.into();
    }

    fn grubs_uuids(f: &mut Facts, all: &[&str]) {
        for g in f.grub_cfg.values_mut() {
            here(g).fs_uuids = all.iter().map(ToString::to_string).collect();
        }
    }

    /// The columns of a line of a test's table.
    fn columns<const N: usize>(line: &str) -> [&str; N] {
        let all: Vec<&str> = line.split('|').map(str::trim).collect();
        all.try_into().unwrap_or_else(|_| panic!("{line}"))
    }

    // What the tests look at in a layout.

    const VDA: &str = "/storage/disks/0/partitions";
    const SRV: &str = "/storage/disks/1/partitions/0/content";

    /// Two that no device has.
    const LOST_UUID: &str = "99999999-2222-3333-4444-55555555555a";
    const OTHER_UUID: &str = "99999999-2222-3333-4444-555555555556";

    /// The features of an ext4 where nothing takes one away.
    const EXT4: &str = "has_journal ext_attr resize_inode dir_index filetype extent 64bit flex_bg \
                        sparse_super large_file huge_file dir_nlink extra_isize metadata_csum";

    /// The content of the partition PART, from 0, of the first disk.
    fn content(v: &Value, part: usize) -> &Value {
        at(v, &format!("{VDA}/{part}/content"))
    }

    /// The content of the volume LV, and where it is in V.
    fn volume_of<'a>(v: &'a Value, lv: &str) -> (&'a Value, String) {
        let all = v.arr_at(&["storage", "dm_devices"]);
        let is_it = |d: &Value| d.str_at(&["dm", "lv"]) == Some(lv);
        let i = all.iter().position(is_it).unwrap();
        let path = format!("/storage/dm_devices/{i}/content");
        (at(v, &path), path)
    }

    fn numbers<const N: usize>(c: &Value, keys: [&str; N]) -> [Option<u64>; N] {
        keys.map(|k| c.get_u64(k))
    }

    const COUNTS: [&str; 5] = [
        "block_size",
        "blocks",
        "free_blocks",
        "reserved_blocks",
        "inodes",
    ];

    fn texts(list: &[Value]) -> Vec<&str> {
        list.iter().map(|t| t.as_str().unwrap()).collect()
    }

    /// Where V's values below PATH are from, in their order: `KEY: from, source; what
    /// agrees`.
    fn origins(v: &Value, path: &str) -> Vec<String> {
        let all = v.arr_at(&["mondo", "values"]).iter();
        all.filter_map(|o| {
            let key = o.get_str("path")?.strip_prefix(path)?.strip_prefix('/')?;
            let (from, source) = (o.get_str("from")?, o.get_str("source")?);
            let by = texts(o.arr_at(&["checked_by"])).join(" ");
            Some(format!("{key}: {from}, {source}; {by}"))
        })
        .collect()
    }

    /// V's open points CODE: kind and origin, paths, what, why, risk, and what to change.
    fn points(v: &Value, code: &str) -> Vec<[String; 6]> {
        // autorewritten
        let all = v.arr_at(&["mondo", "open"]).iter();
        all.filter(|o| o.get_str("code") == Some(code))
            .map(|o| {
                let get = |k: &str| o.get_str(k).unwrap().to_string();
                let from = format!("{}, {}, {}", get("kind"), get("from"), get("source"));
                let list = |k: &str| texts(o.arr_at(&[k])).join(" ");
                [
                    from,
                    list("paths"),
                    get("what"),
                    get("why"),
                    get("risk"),
                    list("change"),
                ]
            })
            .collect()
    }

    /// The texts of V's notes CODE.
    fn noted<'a>(v: &'a Value, code: &str) -> Vec<&'a str> {
        let all = v.arr_at(&["mondo", "notes"]).iter();
        all.filter(|n| n.get_str("code") == Some(code))
            .map(|n| n.get_str("text").unwrap())
            .collect()
    }

    /// F isn't made with SET: the code and the whole text say why.
    #[track_caller]
    fn stops(f: &Facts, set: &[&str], code: &str, text: &str) {
        let why = stopped(f, set).why;
        // `make` says after most what can be done all the same.
        let own = why
            .text
            .split(".  The files in the backup can still")
            .next();
        assert_eq!((why.code, own), (code, Some(text)));
    }

    // Which row counts, and where it was mounted.

    #[test]
    fn a_content_knows_its_places_and_whether_it_is_ext() {
        // autorewritten
        let c = Content {
            kind: "ext3".into(),
            mount: Some("/a".into()),
            more: vec!["/b".into(), "/c".into()],
            ..Content::default()
        };
        assert_eq!(c.mounts().collect::<Vec<_>>(), ["/a", "/b", "/c"]);
        assert!(c.is_at("/a") && c.is_at("/c") && !c.is_at("/"));
        assert!(c.ext());
        for kind in ["xfs", "vfat", "swap", "f2fs", ""] {
            let c = Content {
                kind: kind.into(),
                ..Content::default()
            };
            assert!(!c.ext() && !c.is_at(""), "{kind}");
        }
    }

    #[test]
    fn a_format_that_can_be_any_is_what_mount_says() {
        // autorewritten
        let of = |device: &str, format: &str, mounts: &[&str]| {
            let mut f = Facts::default();
            row(&mut f, &format!("{device} /srv {format} 1"));
            for m in mounts {
                mount(&mut f, m);
            }
            format_of(&f, &f.mountlist.here().unwrap()[0]).to_string()
        };
        let place = "/dev/vdc1 /srv ext2 rw";
        let own = ["/dev/vdb1 /mnt xfs rw", "/dev/vdb1 /srv ext3 rw"];
        for (format, mounts, want) in [
            // One that is given stands.
            ("ext4", &[own[0]][..], "ext4"),
            // The device's own line comes before that of the place, and the first of each.
            ("auto", &[place, own[0], own[1]], "xfs"),
            ("ext4,xfs", &[place, own[1], own[0]], "ext3"),
            ("auto", &[place, "/dev/vdd1 /srv ext4 rw"], "ext2"),
            ("auto", &["/dev/vdc1 /mnt ext2 rw"], "auto"),
            ("auto", &[], "auto"),
        ] {
            assert_eq!(of("/dev/vdb1", format, mounts), want, "{format} {mounts:?}");
        }
        let lv = of("/dev/vg/a-b", "auto", &["/dev/mapper/vg-a--b /x xfs rw"]);
        assert_eq!(lv, "xfs");

        let mut f = deb();
        row_at(&mut f, "/").format = "auto".into();
        line_at(&mut f, "/").fstype = "auto".into();
        assert_eq!(content(&made(&f, &[]), 2).get_str("type"), Some("ext4"));
        f.mounts = Found::Absent;
        refused(&f, &[], "fs_unsupported", "auto");
    }

    #[test]
    fn a_line_names_a_row_by_its_device_or_its_id() {
        // autorewritten
        let names_it = |spec: &str, device: &str, id: &str| {
            let mut f = Facts::default();
            row(&mut f, &format!("{device} /x ext4 1 {id}"));
            line(&mut f, &format!("{spec} /y xfs rw"));
            names(&f.fstab.here().unwrap()[0], &f.mountlist.here().unwrap()[0])
        };
        for (spec, device, id, want) in [
            ("/dev/vda1", "/dev/vda1", "", true),
            ("/dev/vda1", "/dev/vda2", "", false),
            ("/dev/vg/a-b", "/dev/mapper/vg-a--b", "", true),
            ("UUID=ab-CD", "/dev/vda1", "AB-cd", true),
            ("LABEL=x", "/dev/vda1", "x", true),
            ("PARTUUID=x", "/dev/vda1", "X", true),
            ("PARTLABEL=\"x\"", "/dev/vda1", "x", true),
            ("/dev/disk/by-uuid/ab", "/dev/vda1", "ab", true),
            ("UUID=ab", "/dev/vda1", "abc", false),
            ("UUID=ab", "/dev/vda1", "", false),
            ("ID=ab", "/dev/vda1", "ab", false),
            ("ab", "/dev/vda1", "ab", false),
        ] {
            assert_eq!(names_it(spec, device, id), want, "{spec} {device} {id}");
        }
    }

    /// The mountlist as `put_right` has it: `MOUNT FORMAT` of each row, and what the row had
    /// before if that is told.  ROWS, LINES, those of fstab, and MOUNTS are lists with
    /// commas, without what doesn't count here.  FILES are the places with files.
    fn righted(rows: &str, lines: &str, mounts: &str, files: &str) -> String {
        // autorewritten
        let list = |text: &str, more: &str| -> Vec<String> {
            let all = text.split(", ").filter(|one| !one.is_empty());
            all.map(|one| format!("{one} {more}")).collect()
        };
        let mut f = Facts::default();
        for r in list(rows, "") {
            // The size comes before the ID.
            let mut words: Vec<&str> = r.split_whitespace().collect();
            words.insert(3, "1");
            row(&mut f, &words.join(" "));
        }
        for l in list(lines, "rw") {
            line(&mut f, &l);
        }
        for m in list(mounts, "rw") {
            mount(&mut f, &m);
        }
        for dir in files.split_whitespace() {
            below(&mut f, dir, 1);
        }
        let right = put_right(&f);
        let same = right.mountlist == f.mountlist;
        assert_eq!(matches!(right, Cow::Borrowed(_)), same);
        let one = |r: &MountRow| {
            let was = r.listed.as_ref().map(|l| format!(" for {l}"));
            format!("{} {}{}", r.mount, r.format, was.unwrap_or_default())
        };
        let all: Vec<_> = right.mountlist.here().unwrap().iter().map(one).collect();
        all.join(", ")
    }

    #[test]
    fn a_row_with_the_place_of_another_line_gets_its_own() {
        // autorewritten
        // The rows; fstab; `mount`; places with files; what comes out.
        for case in [
            // It was there, wherever else too.
            "/dev/vda1 /a xfs | | /dev/vda1 /boot ext4, /dev/vda1 /a xfs | | /a xfs",
            // One of fstab's lines for it says so.
            "/dev/vda1 /a xfs id | UUID=id /b xfs, /dev/vda1 /a xfs | /dev/vda1 /c xfs | | /a xfs",
            // That of another device doesn't.
            "/dev/vda1 /a xfs | /dev/vda2 /a xfs | /dev/vda2 /a xfs, /dev/vda1 /c ext4 | \
             | /c xfs for /a",
            // The first of its places, but one with files before it, and one of the system's
            // before that; of two such again the one with files.
            "/dev/vda1 /a xfs | /dev/vda1 /l xfs | /dev/vda1 /c xfs, /dev/vda1 /d xfs | \
             | /c xfs for /a",
            "/dev/vda1 /a xfs | | /dev/vda1 /c xfs, /dev/vda1 /d xfs, /dev/vda1 /e xfs | d e \
             | /d xfs for /a",
            "/dev/vda1 /a xfs | | /dev/vda1 /c xfs, /dev/vda1 /usr xfs | c | /usr xfs for /a",
            "/dev/vda1 /a xfs | | /dev/vda1 /boot xfs, /dev/vda1 /usr xfs | usr | /usr xfs for /a",
            // Without `mount` the first line that has a place.
            "/dev/vda1 /a xfs id | /dev/vda2 /z xfs, LABEL=id none swap, UUID=id /b xfs, \
             /dev/vda1 /usr xfs | /dev/vda2 /z xfs | | /b xfs for /a",
            "/dev/vda1 /a xfs id | LABEL=id none swap | | | /a xfs",
            "/dev/vda1 /a xfs id | | | | /a xfs",
            // An LV by its other name, and one that has the name of this in its own.
            "/dev/mapper/vg-var /a xfs | | /dev/mapper/vg-var--log /a xfs, /dev/vg/var /var xfs | \
             | /var xfs for /a",
            // The line of a swap has given its type too.
            "/dev/vda1 swap swap | | /dev/vda1 /var ext3 | | /var ext3 for swap",
            "/dev/vda1 swap swap | /dev/vda1 /b ext2 | | | /b ext2 for swap",
            // These are no places.
            "/dev/vda1 lvm lvm | | /dev/vda1 /c xfs | | lvm lvm",
            "/dev/vda1 raid raid | | /dev/vda1 /c xfs | | raid raid",
            "/dev/vda1 image ntfs | | /dev/vda1 /c xfs | | image ntfs",
            // Each goes by itself, and the others stay.
            "/dev/vda1 /a xfs, /dev/vda2 /b xfs, /dev/vda3 /a xfs | \
             | /dev/vda3 /c xfs, /dev/vda2 /b xfs, /dev/vda1 /d xfs | \
             | /d xfs for /a, /b xfs, /c xfs for /a",
            "/dev/vda1 /a btrfs, /dev/vda2 /a xfs | | /dev/vda1 /c btrfs, /dev/vda2 /b xfs | \
             | /c btrfs, /b xfs for /a",
        ] {
            let [rows, lines, mounts, files, want] = columns(case);
            assert_eq!(righted(rows, lines, mounts, files), want, "{case}");
        }
    }

    #[test]
    fn a_btrfs_goes_by_the_place_that_must_come_back() {
        // autorewritten
        // The row's place; those in fstab; those by `mount`; places with files; which it is.
        for case in [
            // `/` before all, listed or not.
            "/a | /a / | | a | /",
            "/a | /a | / | a | /",
            // What must come back before the rest: by its files or as the system's.
            "/a | /a /b | | b | /b",
            "/a | /a /var | | | /var",
            "/a | /a /var | | a | /var",
            "/var | /var /usr | | usr | /usr",
            // Of those that are alike the row's own, or else the first.
            "/b | /a /b | | a b | /b",
            "/x | /a /b | | | /a",
            "/x | | /a /b | | /a",
            // One mounted by hand only by its files, and after a listed one.
            "/x | /a | /m | | /a",
            "/x | /a | /m | a m | /a",
            "/a | /a | /m | m | /m",
            "/a | /a | /usr | | /a",
            // It isn't the row's own place then.
            "/b | /a | /b | | /a",
            // A line without a place isn't one, though the row has the same.
            "none | none /b | | | /b",
            // No line has a place, and there is nothing else.
            "/x | none | | | /x",
            "/x | | | | /x",
        ] {
            let [mount, lines, mounts, files, want] = columns(case);
            let all = |of: &str, places: &str| {
                let one = |at: &str| format!("{of} {at} btrfs");
                let all: Vec<_> = places.split_whitespace().map(one).collect();
                all.join(", ")
            };
            let row = format!("/dev/vda1 {mount} btrfs id");
            let is = righted(
                &row,
                &all("UUID=id", lines),
                &all("/dev/vda1", mounts),
                files,
            );
            assert_eq!(is, format!("{want} btrfs"), "{case}");
        }
    }

    #[test]
    fn which_lines_and_places_are_a_btrfss_own() {
        // autorewritten
        // As above, for the row `/dev/vda1 /x btrfs id`.
        for case in [
            // One of another type isn't, but `auto` can be.
            "UUID=id /b ext4 | | | /x",
            "UUID=id /b auto | | | /b",
            "UUID=no /b btrfs | | | /x",
            // A name of the hardware, where it was mounted there: a listed place comes
            // before one by hand.
            "/dev/disk/by-path/1 /b btrfs | /dev/vda1 /b btrfs | | /b",
            "/dev/disk/by-path/1 /b btrfs | /dev/vda1 /a btrfs, /dev/vda1 /b btrfs | | /b",
            "/dev/disk/by-path/1 /b btrfs | /dev/vda2 /b btrfs | | /x",
            "/dev/vdb1 /b btrfs | /dev/vda1 /b btrfs | | /x",
            // Where fstab has something else that is mounted, but for `/`.
            "/dev/vdb1 /m ext4 | /dev/vda1 /m btrfs | m | /x",
            "/dev/vdb1 / ext4 | /dev/vda1 / btrfs | | /",
        ] {
            let [lines, mounts, files, want] = columns(case);
            let is = righted("/dev/vda1 /x btrfs id", lines, mounts, files);
            assert_eq!(is, format!("{want} btrfs"), "{case}");
        }
        // Another row for the same device has another name of it, one for another hasn't.
        for (device, want) in [("/dev/vda1", "/b"), ("/dev/vda2", "/x")] {
            let rows = format!("/dev/vda1 /x btrfs id, {device} /b btrfs name");
            let is = righted(&rows, "LABEL=name /b btrfs", "", "");
            assert_eq!(is, format!("{want} btrfs, /b btrfs"));
        }
        // `auto` that `mount` shows to be one: it has no other place told of.
        let line = "UUID=id /b btrfs";
        let is = righted("/dev/vda1 /x auto id", line, "/dev/vda1 /b btrfs", "");
        assert_eq!(is, "/b auto");
    }

    #[test]
    fn of_two_rows_the_one_that_was_mounted_counts() {
        // autorewritten
        let mut f = Facts::default();
        for r in ["/x", "/mnt", "/usr", "/var"] {
            row(&mut f, &format!("/dev/vda1 {r} ext4 1"));
        }
        for m in ["/z", "/x"] {
            mount(&mut f, &format!("/dev/vda1 {m} ext4 rw"));
        }
        for dir in ["mnt", "var"] {
            below(&mut f, dir, 1);
        }
        let all = f.mountlist.here().unwrap().iter();
        let on: Vec<&Mounted> = f.mounts.here().unwrap().iter().collect();
        let ranks = all.map(|row| {
            let on = on.clone();
            Placed { row, kind: "", on }.rank(&f)
        });
        let want = [
            (true, false, false),
            (false, false, true),
            (false, true, false),
            (false, true, true),
        ];
        assert_eq!(ranks.collect::<Vec<_>>(), want);
    }

    /// Which of two rows for vdb1 was taken shows in a refusal that names its place.
    #[test]
    fn a_device_with_two_rows_goes_by_the_better_one() {
        // autorewritten
        for (places, mounted, files, want) in [
            (["/srv", "/old"], "/old", &["srv"][..], "/old"),
            (["/srv", "/old"], "/srv", &["old"], "/srv"),
            (["/srv", "/var"], "", &["srv"], "/var"),
            (["/srv", "/old"], "", &["old"], "/old"),
            // Alike: the first.
            (["/srv", "/old"], "", &["srv", "old"], "/srv"),
        ] {
            let mut f = with_srv("ext4");
            here(&mut f.mountlist).pop();
            here(&mut f.fstab).pop();
            f.names.below.remove("srv");
            for dir in files {
                below(&mut f, dir, 1);
            }
            for p in places {
                row(&mut f, &format!("/dev/vdb1 {p} ext4 1048576 data"));
                line(&mut f, &format!("LABEL=data {p} xfs noauto"));
            }
            if !mounted.is_empty() {
                mount(&mut f, &format!("/dev/vdb1 {mounted} ext4 rw"));
            }
            let text = format!(
                "the file system at {want} is ext4 by mountlist.txt, but xfs by /etc/fstab"
            );
            stops(&f, &["vdb.use=yes"], "records_disagree", &text);
        }
    }

    #[test]
    fn a_device_mounted_twice_has_the_place_of_the_system() {
        // autorewritten
        // The snap, a bind mount or a second place comes first in both.
        let mut f = deb();
        row(&mut f, &format!("/dev/vda1 /mnt/x ext4 999424 {BOOT}"));
        here(&mut f.mountlist).rotate_right(1);
        mount(&mut f, "/dev/vda1 /mnt/x ext4 rw");
        here(&mut f.mounts).rotate_right(1);
        let v = made(&f, &[]);
        // It has the files of the system, and so must come back.
        assert_eq!(content(&v, 0).get_str("type"), Some("ext4"));
        assert_eq!(content(&v, 0).get_u64("free_blocks"), Some(217_823));
        // `df` has the device under one of its places only.
        df_at(&mut f, "/boot").target = "/mnt/x".into();
        let v = made(&f, &[]);
        assert_eq!(content(&v, 0).get_u64("free_blocks"), Some(217_823));
        // With both the one that it goes by counts, or else the last.
        for (target, want) in [("/boot", 1000), ("/mnt/y", 2000)] {
            here(&mut f.df).retain(|r| r.device != "/dev/vda1");
            for (target, blocks) in [(target, 1000), ("/mnt/x", 2000)] {
                let kib = blocks * 4;
                df_row(&mut f, "/dev/vda1", target, kib + 4000, 4000, kib);
            }
            let v = made(&f, &[]);
            assert_eq!(
                content(&v, 0).get_u64("free_blocks"),
                Some(want),
                "{target}"
            );
        }
    }

    /// `rlvm` with `/var` and `/var/log`, whose volume's name has the other's
    /// in it: Mindi's `grep -w` gives both the first line of fstab.
    fn two_vars() -> Facts {
        // autorewritten
        let mut f = rlvm();
        let old = group(&mut f).arr_at(&["logical_volumes"])[1].clone();
        let lvs = [
            ("root", 410, 2000u64),
            ("var", 2410, 700),
            ("var-log", 3110, 700),
        ];
        let all = group(&mut f).at_mut(&["logical_volumes"]).unwrap();
        let all = all.as_array_mut().unwrap();
        all.truncate(1);
        for (i, (name, first, count)) in lvs.into_iter().enumerate() {
            let mut lv = old.clone();
            lv.put("name", name);
            lv.put("id", format!("aaaaa{i}-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q"));
            lv.put("size_bytes", count << 22);
            set(&mut lv, "/segments/0/extent_count", count);
            set(&mut lv, "/segments/0/stripes/1", first);
            all.push(lv);
        }
        let dev = |lv: &str| format!("/dev/mapper/rl_rocky10--lvm-{lv}");
        for (lv, id) in [("var", 1), ("var--log", 2)] {
            let id = format!("11111111-2222-3333-4444-{id:012}");
            // Both rows have `/var/log`.
            row(&mut f, &format!("{} /var/log xfs lvm {id}", dev(lv)));
            let own = volume(&lv.replace("--", "-"));
            here(&mut f.lvm_commands).volumes.push(own);
        }
        for (lv, at) in [("var--log", "/var/log"), ("var", "/var")] {
            line(&mut f, &format!("{} {at} xfs defaults 0", dev(lv)));
        }
        for (lv, at) in [("var", "/var"), ("var--log", "/var/log")] {
            mount(&mut f, &format!("{} {at} xfs rw", dev(lv)));
        }
        below(&mut f, "var", 50);
        below(&mut f, "var/log", 5);
        here(&mut f.fdisk).truncate(1);
        f.partitions = Found::Absent;
        (f.df, f.df_inodes) = (Found::Absent, Found::Absent);
        f
    }

    #[test]
    fn a_mount_point_that_mindi_took_from_another_line_is_put_right() {
        // autorewritten
        // What fstab mounts where, and which free blocks are whose.
        let lv_at = |v: &Value, file: &str| {
            let mut lines = v.arr_at(&["storage", "fstab"]).iter();
            let line = lines.find(|l| l.get_str("file") == Some(file)).unwrap();
            let name = line.get_str("resolves_to").unwrap();
            let mut all = v.arr_at(&["storage", "dm_devices"]).iter();
            let d = all.find(|d| d.get_str("name") == Some(name)).unwrap();
            d.str_at(&["dm", "lv"]).unwrap().to_string()
        };
        let check = |f: &Facts, listed: &str| {
            let v = made(f, &[]);
            assert_eq!(lv_at(&v, "/var"), "var");
            assert_eq!(lv_at(&v, "/var/log"), "var-log");
            let want = format!(
                "mountlist.txt has {listed} for rl_rocky10-lvm/var, which was at /var: Mondo \
                 took another line of /etc/fstab for it"
            );
            assert_eq!(noted(&v, "mount_point"), [want]);
        };
        let mut f = two_vars();
        check(&f, "/var/log");
        // Then fstab alone says it.
        f.mounts = Found::Absent;
        check(&f, "/var/log");
        // With the line of a swap called `var-swap` before it.
        for (mount, format) in [("none", "xfs"), ("swap", "swap")] {
            let mut f = two_vars();
            let mut rows = here(&mut f.mountlist).iter_mut();
            let row = rows.find(|r| r.device.ends_with("-var")).unwrap();
            (row.mount, row.format) = (mount.into(), format.into());
            check(&f, mount);
        }
        // One that is right gives no note.
        assert!(noted(&made(&rlvm(), &[]), "mount_point").is_empty());
    }

    // One device by its row.

    #[test]
    fn records_that_disagree_are_refused() {
        // autorewritten
        type Change = fn(&mut Facts);
        let cases: [(Change, &str); 9] = [
            (
                |f| row_at(f, "/boot").id = Some(ROOT.replace('5', "6")),
                "the UUID of vda1 is 6dac49a0-9320-406a-8aea-f90d880a43b0 by mountlist.txt, but \
                 792b8695-24e4-43bf-8003-0151b424a789 by /etc/fstab.  If one is right, give \
                 `--set vda1.fs-uuid=...`",
            ),
            (
                |f| here(&mut f.mounts)[1].fstype = "xfs".into(),
                "the file system of vda1 is ext4 by mountlist.txt, but xfs by mount",
            ),
            (
                |f| line_at(f, "/boot").fstype = "xfs".into(),
                "the file system at /boot is ext4 by mountlist.txt, but xfs by /etc/fstab",
            ),
            (
                |f| {
                    row_at(f, "/boot").id = Some(ROOT.into());
                    line_at(f, "/boot").spec = "/dev/vda1".into();
                },
                "vda1 and vda3 have the same UUID, 5dac49a0-9320-405a-8aea-f90d880a43b0.  If one \
                 has another, give `--set vda3.fs-uuid=...`",
            ),
            (
                |f| vda(f).parts[1].kind = PartKind::Mbr(5),
                "what is on vda2 is swap by mountlist.txt, but an extended partition by its type",
            ),
            // `mount` is asked before fstab, and the UUIDs come after both.
            (
                |f| {
                    row_at(f, "/boot").format = "ext3".into();
                    line_at(f, "/boot").fstype = "ext2".into();
                },
                "the file system of vda1 is ext3 by mountlist.txt, but ext4 by mount",
            ),
            (
                |f| {
                    line_at(f, "/boot").fstype = "xfs".into();
                    row_at(f, "/boot").id = Some(LOST_UUID.into());
                },
                "the file system at /boot is ext4 by mountlist.txt, but xfs by /etc/fstab",
            ),
            // The first line of each counts.
            (
                |f| {
                    mount(f, "/dev/vda1 /mnt ext4 rw");
                    here(&mut f.mounts).last_mut().unwrap().fstype = "xfs".into();
                    here(&mut f.mounts).rotate_right(1);
                },
                "the file system of vda1 is ext4 by mountlist.txt, but xfs by mount",
            ),
            (
                |f| {
                    line(f, "/dev/vda1 /boot xfs noauto");
                    here(&mut f.fstab).rotate_right(1);
                },
                "the file system at /boot is ext4 by mountlist.txt, but xfs by /etc/fstab",
            ),
        ];
        for (change, text) in cases {
            let mut f = deb();
            change(&mut f);
            stops(&f, &[], "records_disagree", text);
        }
    }

    const PV2: &str = "aaaaaa-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9";

    /// `rlvm` with a second PV on vdb, where the volume of `/` goes on.
    fn on_two_disks() -> Facts {
        // autorewritten
        let mut f = rlvm();
        row(&mut f, &format!("/dev/vdb1 lvm lvm 1048576 {PV2}"));
        let (bytes, parts) = (10_737_418_240, ["1 2048 2097152 8e"]);
        here(&mut f.fdisk)[1] = disk("/dev/vdb", bytes, TableKind::Dos, "11223344", &parts);
        here(&mut f.fdisk)[2].bytes += 10 << 22;
        here(&mut f.partitions)[5].1 += 10 << 12;
        let g = group(&mut f);
        let mut more = |list: &str, own: &[(&str, Value)]| {
            let mut new = at(g, &format!("{list}/0")).clone();
            for (path, value) in own {
                set(&mut new, path, value.clone());
            }
            let steps: Vec<&str> = list.split('/').skip(1).collect();
            g.at_mut(&steps).unwrap().as_array_mut().unwrap().push(new);
        };
        more(
            "/physical_volumes",
            &[
                ("/name", "pv1".into()),
                ("/id", PV2.into()),
                ("/device_hint", "/dev/vdb1".into()),
                ("/dev_size_bytes", (1u64 << 30).into()),
                ("/pe_count", 255u64.into()),
            ],
        );
        more(
            "/logical_volumes/1/segments",
            &[
                ("/start_extent", 3429u64.into()),
                ("/extent_count", 10u64.into()),
                ("/stripes/0", "pv1".into()),
                ("/stripes/1", 0u64.into()),
            ],
        );
        set(g, "/logical_volumes/1/size_bytes", 3439u64 << 22);
        f
    }

    #[test]
    fn a_pv_has_no_file_system() {
        // autorewritten
        let v = made(&on_two_disks(), &[]);
        for (path, uuid) in [(&*format!("{VDA}/2/content"), PV), (SRV, PV2)] {
            let pv = at(&v, path);
            let is = (pv.get_str("type"), pv.get_str("uuid"));
            assert_eq!(is, (Some("LVM2_member"), Some(uuid)));
            assert_eq!(origins(&v, path), ["uuid: derived, the volume group; "]);
        }

        let mut f = rlvm();
        row(&mut f, "/dev/vda3 /srv xfs 15725568");
        let text = "what is on vda3 is xfs by mountlist.txt, but LVM2_member by the volume group";
        stops(&f, &[], "records_disagree", text);
        // Without fstab that is the worse fault.
        f.fstab = Found::Absent;
        let text = "/etc/fstab has no line for / that names a device of the backup";
        stops(&f, &[], "reference", text);
        // The table says more than the group.
        let mut f = on_two_disks();
        here(&mut f.fdisk)[1].parts[0].kind = PartKind::Mbr(5);
        row(&mut f, "/dev/vdb1 /srv xfs 1048576");
        let text = "what is on vdb1 is xfs by mountlist.txt, but an extended partition by its type";
        stops(&f, &[], "records_disagree", text);
    }

    #[test]
    fn what_refusals_say() {
        // autorewritten
        let two = |set| disagree("it", ("a\n", "one"), ("b\n", "two"), set);
        let why = two(None);
        assert_eq!(why.code, "records_disagree");
        assert_eq!(why.text, "it is a\\012 by one, but b\\012 by two");
        let text = "it is a\\012 by one, but b\\012 by two.  If one is right, give `--set x=...`";
        assert_eq!(two(Some("x")).text, text);
        let why = small("sda1", "xfs", 2047, 4096);
        assert_eq!(why.code, "fs_small");
        let text = "sda1 is xfs on 1 KiB; it can't be made on less than 4 KiB";
        assert_eq!(why.text, text);
    }

    #[test]
    fn each_kind_has_its_limits() {
        // autorewritten
        for (kind, kib, label) in [
            ("xfs", Some(16 << 10), 12),
            ("swap", Some(40), 15),
            ("vfat", Some(64), 11),
            ("ext2", Some(128), 16),
            ("ext3", Some(128), 16),
            ("ext4", Some(128), 16),
            ("btrfs", Some(109 << 10), 255),
            ("f2fs", Some(44 << 10), 512),
            ("nilfs2", Some(mkfs::nilfs2_least(1024, 16) >> 10), 80),
            ("ntfs", None, 16),
        ] {
            assert_eq!(least(kind), kib.map(|k| k << 10), "{kind}");
            assert_eq!(longest(kind), label, "{kind}");
        }
    }

    #[test]
    fn what_is_too_small_is_refused() {
        // autorewritten
        // The partition, the least it can have in KiB, and what is there.
        for (mut f, part, least, what) in [
            (deb(), 1, 40, "vda2 is swap"),
            (deb(), 0, 128, "vda1 is ext4"),
            (ubuefi(), 0, 64, "vda1 is vfat"),
            (rlvm(), 1, 16 << 10, "vda2 is xfs"),
        ] {
            sized(&mut f, part, least * 2 - 1);
            let text = format!(
                "{what} on {} KiB; it can't be made on less than {least} KiB",
                least - 1
            );
            stops(&f, &[], "fs_small", &text);
            sized(&mut f, part, least * 2);
            assert_ne!(refused_for(&f).as_deref(), Some("fs_small"), "{what}");
        }
        // That comes before its names.
        let mut f = deb();
        sized(&mut f, 0, 255);
        row_at(&mut f, "/boot").id = Some(LOST_UUID.into());
        let text = "vda1 is ext4 on 127 KiB; it can't be made on less than 128 KiB";
        stops(&f, &[], "fs_small", text);
        // With larger blocks there are fewer of them.
        let mut f = in_sectors_of(deb(), 0, 4096);
        sized(&mut f, 0, 127);
        row_at(&mut f, "/boot").size = RowSize::Kib(508);
        let text = "vda1 is ext4 on 508 KiB; it can't be made on less than 512 KiB";
        stops(&f, &[], "fs_small", text);
    }

    /// The code of why there is no layout of F, if there is none.
    fn refused_for(f: &Facts) -> Option<String> {
        let made = super::super::make::make(f, &answers(&[]));
        made.err().map(|s| s.why.code.to_string())
    }

    #[test]
    fn a_partition_that_the_table_lacks_is_missed() {
        // autorewritten
        for mut f in [deb(), with_srv("ext4")] {
            row(&mut f, "/dev/vda7 /data ext4 1000");
            let text = "the records name vda7, but the disk's partition table in the log hasn't it";
            stops(&f, &[], "disk_unreadable", text);
        }
        // One of a disk that is left out isn't, and the rows after it count.
        let mut f = deb();
        row(&mut f, "/dev/vdb7 /srv ext4 1000");
        here(&mut f.mountlist).rotate_right(1);
        let v = made(&f, &["vdb.use=no"]);
        assert_eq!(content(&v, 0).get_str("type"), Some("ext4"));
    }

    #[test]
    fn where_the_type_and_the_names_are_from_is_told() {
        // autorewritten
        let of = |f: &Facts, part: usize| {
            let v = made(f, &[]);
            let mut all = origins(&v, &format!("{VDA}/{part}/content"));
            all.retain(|o| ["type", "labe", "uuid"].contains(&&o[..4]));
            all
        };
        let mut f = deb();
        let both = "type: record, mountlist.txt; mount fstab";
        let uuid = "uuid: record, mountlist.txt; fstab";
        assert_eq!(of(&f, 0), [both, uuid]);
        // A swap's line has no place, even where it is called so.
        let swap = ["type: record, mountlist.txt; ", uuid];
        assert_eq!(of(&f, 1), swap);
        line_at(&mut f, "none").file = "swap".into();
        assert_eq!(of(&f, 1), swap);

        here(&mut f.mounts).retain(|m| m.target != "/boot");
        assert_eq!(of(&f, 0)[0], "type: record, mountlist.txt; fstab");
        line_at(&mut f, "/boot").spec = "/dev/vda1".into();
        assert_eq!(of(&f, 0)[1], "uuid: record, mountlist.txt; ");
        line_at(&mut f, "/boot").spec = format!("UUID={BOOT}");
        row_at(&mut f, "/boot").id = None;
        assert_eq!(of(&f, 0)[1], "uuid: file, /etc/fstab; ");
        line_at(&mut f, "/boot").spec = "LABEL=boot".into();
        let named = ["label: file, /etc/fstab; ", "uuid: file, grub.cfg; "];
        assert_eq!(of(&f, 0)[1..], named);
        // `/` by its label in the command line.
        let mut f = deb();
        line_at(&mut f, "/").spec = "/dev/vda3".into();
        f.cmdline = Found::Here(cmdline("root=LABEL=top"));
        grubs_uuids(&mut f, &[BOOT]);
        for g in f.grub_cfg.values_mut() {
            here(g).cmdline = cmdline("root=LABEL=top");
        }
        let v = made(&f, &[]);
        assert_eq!(content(&v, 2).get_str("label"), Some("top"));
        // That of fstab comes first.
        let mut both = f.clone();
        line_at(&mut both, "/").spec = "LABEL=other".into();
        refused(
            &both,
            &[],
            "reference",
            "root=LABEL=top in the kernel command line",
        );
        let mut long = f.clone();
        long.cmdline = Found::Here(cmdline("root=LABEL=a-label-of-seventeen"));
        for g in long.grub_cfg.values_mut() {
            here(g).cmdline = cmdline("root=LABEL=a-label-of-seventeen");
        }
        let text = "isn't understood: a label of 20 bytes, on ext4";
        refused(&long, &[], "not_understood", text);
        refused(&long, &[], "not_understood", "the kernel command line");
        // Only `/` has that name.
        assert!(content(&v, 0).get_str("label").is_none());
        let named = "label: file, the kernel command line; ";
        assert_eq!(of(&f, 2)[1], named);
    }

    #[test]
    fn labels_and_uuids_come_from_whoever_names_them() {
        // autorewritten
        let mut f = deb();
        line_at(&mut f, "/boot").spec = "LABEL=\"boot\"".into();
        row_at(&mut f, "/boot").id = Some("boot".into());
        let v = made(&f, &[]);
        assert_eq!(content(&v, 0).get_str("label"), Some("boot"));
        // The mountlist has only the label; grub.cfg the UUID.
        assert_eq!(content(&v, 0).get_str("uuid"), Some(BOOT));
        let line = at(&v, "/storage/fstab/1/resolves_to");
        assert_eq!(line.as_str(), Some("vda1"));

        // `/` by its label in fstab, by its UUID in the command line.
        let mut f = deb();
        line_at(&mut f, "/").spec = "LABEL=root".into();
        row_at(&mut f, "/").id = Some("root".into());
        let v = made(&f, &[]);
        assert_eq!(content(&v, 2).get_str("uuid"), Some(ROOT));
        let own = origins(&v, &format!("{VDA}/2/content"));
        let from = "uuid: file, root= in the kernel command line; ".to_string();
        assert!(own.contains(&from), "{own:?}");

        // A label can look like a UUID.
        let mut f = with_srv("vfat");
        line_at(&mut f, "/srv").spec = "LABEL=ABCD-1234".into();
        row_at(&mut f, "/srv").id = Some("ABCD-1234".into());
        let v = made(&f, &[]);
        assert_eq!(at(&v, SRV).get_str("label"), Some("ABCD-1234"));
        assert!(open(&v).contains(&"fs_uuid"));
    }

    #[test]
    fn each_line_of_a_btrfs_can_name_it_another_way() {
        // autorewritten
        let places = [
            ("/", "subvol=@", "subvol=/@"),
            ("/home", "subvol=@home", "subvol=/@home"),
        ];
        let mut f = on_btrfs(&places);
        line_at(&mut f, "/home").spec = "LABEL=top".into();
        let v = made(&f, &[]);
        assert_eq!(content(&v, 2).get_str("label"), Some("top"));
        assert_eq!(content(&v, 2).get_str("uuid"), Some(ROOT));
        // Its UUID too.
        let mut f = on_btrfs(&places);
        line_at(&mut f, "/").spec = "LABEL=top".into();
        row_at(&mut f, "/").id = Some("top".into());
        let own = origins(&made(&f, &[]), &format!("{VDA}/2/content"));
        assert!(
            own.contains(&"uuid: file, /etc/fstab; ".to_string()),
            "{own:?}"
        );
        // That of its own line comes first, though it be `auto` there.
        for (key, own, other) in [("label", "own", "other"), ("uuid", OTHER_UUID, LOST_UUID)] {
            let tag = key.to_uppercase();
            let mut f = with_srv("btrfs");
            row_at(&mut f, "/srv").id = None;
            let l = line_at(&mut f, "/srv");
            (l.spec, l.fstype) = (format!("{tag}={own}"), "auto".into());
            line(&mut f, &format!("{tag}={other} /mnt/x btrfs noauto"));
            let v = made(&f, &[]);
            assert_eq!(at(&v, SRV).get_str(key), Some(own));
        }
        // An ext4 has the one of its own line alone.
        let mut f = with_srv("ext4");
        line_at(&mut f, "/srv").spec = "/dev/vdb1".into();
        assert_eq!(at(&made(&f, &[]), SRV).get("label"), Some(&Value::Null));

        // The line of the place can be another's, mounted by hand on top.
        let mut f = and_srv(on_btrfs(&places), "btrfs");
        line_at(&mut f, "/srv").spec = format!("UUID={ROOT}");
        mount(&mut f, "/dev/vdb1 /srv btrfs rw");
        let v = made(&f, &[]);
        assert_ne!(at(&v, SRV).get_str("uuid"), Some(ROOT));
        assert!(open(&v).contains(&"fs_uuid"));
    }

    #[test]
    fn two_with_one_uuid_cannot_be_told_apart() {
        // autorewritten
        let root = on_btrfs(&[("/", "defaults", "subvol=/")]);
        let same = "vda3 and vdb1 have the same UUID, 5dac49a0-9320-405a-8aea-f90d880a43b0.  If \
                    one has another, give `--set vdb1.fs-uuid=...`";
        for (f, kind, code, text) in [
            (deb(), "btrfs", "records_disagree", same),
            (root.clone(), "ext4", "records_disagree", same),
            (
                root,
                "btrfs",
                "btrfs",
                "a btrfs is on more than one device, which `bko-mondo layout` can't make yet: \
                 vda3 and vdb1 have its UUID",
            ),
        ] {
            let mut f = and_srv(f, kind);
            row_at(&mut f, "/srv").id = Some(ROOT.into());
            line_at(&mut f, "/srv").spec = "/dev/vdb1".into();
            stops(&f, &[], code, text);
        }
    }

    #[test]
    fn a_line_counts_for_its_own_device() {
        // autorewritten
        // One line for the place is the row's, whatever it says.
        let mut f = with_srv("ext4");
        below(&mut f, "srv", 0);
        let label = |f: &Facts| {
            let v = made(f, &["vdb.use=yes"]);
            at(&v, SRV).get_str("label").map(ToString::to_string)
        };
        row_at(&mut f, "/srv").id = None;
        line_at(&mut f, "/srv").spec = "LABEL=b1".into();
        assert_eq!(label(&f).as_deref(), Some("b1"));
        // Of two only the one that says so, wherever it is.
        line(&mut f, "LABEL=b2 /srv ext4 noauto");
        assert_eq!(label(&f), None);
        // With that the two lines are of two file systems.
        row_at(&mut f, "/srv").id = Some("b2".into());
        let text = "/srv is LABEL=b1 by line 6 of /etc/fstab, but LABEL=b2 by line 7";
        refused(&f, &["vdb.use=yes"], "records_disagree", text);
        // If both say so the first counts.
        row_at(&mut f, "/srv").id = Some("b1".into());
        here(&mut f.fstab).last_mut().unwrap().spec = "/dev/vdb1".into();
        assert_eq!(label(&f).as_deref(), Some("b1"));
        // One line is the row's even where it names another's device.
        let mut f = with_srv("ext4");
        row_at(&mut f, "/srv").id = None;
        line_at(&mut f, "/srv").spec = format!("UUID={SWAP}");
        let text = format!(
            "vda2 and vdb1 have the same UUID, {SWAP}.  If one has another, give `--set \
             vdb1.fs-uuid=...`"
        );
        stops(&f, &[], "records_disagree", &text);
        // A swap has no place: one line says nothing of it unless it names it.
        let mut f = deb();
        line_at(&mut f, "none").spec = "LABEL=s1".into();
        f.resume = Found::Absent;
        assert_eq!(content(&made(&f, &[]), 1).get("label"), Some(&Value::Null));
        row_at(&mut f, "swap").id = Some("s1".into());
        assert_eq!(content(&made(&f, &[]), 1).get_str("label"), Some("s1"));
        // Nor does one of another type, though it has the row's name.
        line_at(&mut f, "none").spec = "/dev/vda2".into();
        line(&mut f, "LABEL=s1 none ext4 noauto");
        here(&mut f.fstab).rotate_right(1);
        assert_eq!(content(&made(&f, &[]), 1).get("label"), Some(&Value::Null));
    }

    #[test]
    fn a_label_has_to_fit() {
        // autorewritten
        for (kind, most) in [("ext4", 16), ("xfs", 12), ("vfat", 11)] {
            let mut f = with_srv(kind);
            for n in [most, most + 1] {
                let label = "x".repeat(n);
                line_at(&mut f, "/srv").spec = format!("LABEL={label}");
                row_at(&mut f, "/srv").id = Some(label.clone());
                if n == most {
                    let v = made(&f, &[]);
                    assert_eq!(at(&v, SRV).get_str("label"), Some(&*label));
                    continue;
                }
                let text =
                    format!("/etc/fstab, line 6 isn't understood: a label of {n} bytes, on {kind}");
                stops(&f, &[], "not_understood", &text);
            }
        }
        // It is counted in bytes, and that before what is in it.
        for (kind, spec, text) in [
            ("ext4", "/dev/disk/by-label/", "a label of 0 bytes, on ext4"),
            ("ext4", "LABEL=ééééééééé", "a label of 18 bytes, on ext4"),
            ("vfat", "LABEL=TWELVE.BYTES", "a label of 12 bytes, on vfat"),
            (
                "vfat",
                "LABEL=a.b",
                "the label a.b, which mkfs.fat doesn't take",
            ),
        ] {
            let mut f = with_srv(kind);
            line_at(&mut f, "/srv").spec = spec.into();
            let text = format!("/etc/fstab, line 6 isn't understood: {text}");
            stops(&f, &[], "not_understood", &text);
        }
        // The others take it.
        let mut f = with_srv("ext4");
        line_at(&mut f, "/srv").spec = "LABEL=a.b".into();
        assert_eq!(at(&made(&f, &[]), SRV).get_str("label"), Some("a.b"));
    }

    #[test]
    fn a_label_that_mkfs_fat_refuses() {
        // autorewritten
        let ok = |c: &char| fat_label(&format!("a{c}b"));
        let all: String = (0..=0x100u32)
            .filter_map(char::from_u32)
            .filter(ok)
            .collect();
        let want =
            " !#$%&'()-0123456789@ABCDEFGHIJKLMNOPQRSTUVWXYZ^_`abcdefghijklmnopqrstuvwxyz{}~";
        assert_eq!(all, want);
        for (label, ok) in [(" a", false), ("a ", true), ("NO NAME", true), ("", true)] {
            assert_eq!(fat_label(label), ok, "{label}");
        }
    }

    #[test]
    fn the_name_of_a_partition_is_no_uuid() {
        // autorewritten
        // Mindi puts the value of `PARTUUID=` where the UUID should be, as it
        // is written in fstab.
        let id = "0E2EB5C8-0D05-4A6E-9D7B-000000000002";
        for (spec, recorded, key, name) in [
            (
                format!("PARTUUID={id}"),
                id.to_lowercase(),
                "uuid",
                id.to_lowercase(),
            ),
            (
                format!("PARTLABEL={id}"),
                id.to_lowercase(),
                "partlabel",
                id.into(),
            ),
            (
                "PARTLABEL=Root".into(),
                "Root".into(),
                "partlabel",
                "Root".into(),
            ),
        ] {
            let mut f = ubuefi();
            line_at(&mut f, "/").spec = spec;
            row_at(&mut f, "/").id = Some(recorded);
            let v = made(&f, &[]);
            let part = at(&v, &format!("{VDA}/1"));
            assert_eq!(part.get_str(key), Some(&*name));
            // GRUB's own file has the file system's.
            assert_eq!(part.str_at(&["content", "uuid"]), Some(UROOT));
            assert_eq!(part.str_at(&["content", "label"]), None);
        }
    }

    #[test]
    fn answers_for_a_uuid_have_the_form_of_their_type() {
        // autorewritten
        let f = ubuefi();
        let guid = "29c1c826-d4e3-460d-bc21-c0c1df419ae1";
        let text = format!("--set vda1.fs-uuid={guid}: that isn't the UUID of a vfat");
        stops(&f, &[&format!("vda1.fs-uuid={guid}")], "usage", &text);
        let text = "--set vda2.fs-uuid=DF75-11F7: that isn't the UUID of a ext4";
        stops(&f, &["vda2.fs-uuid=DF75-11F7"], "usage", text);
        // fstab names the old one, so this can't be right.
        refused(&f, &["vda1.fs-uuid=1111-2222"], "reference", "/boot/efi");
        let v = made(&f, &["vda1.fs-uuid=df75-11f7"]);
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        assert_eq!(content(&v, 0).get_str("uuid"), Some("DF75-11F7"));
        let lv = format!("rl_rocky10-lvm/root.fs-uuid={XROOT}");
        assert_eq!(open(&made(&rlvm(), &[&lv])), ["xfs_features"]);
    }

    #[test]
    fn an_answer_against_the_backup_is_told_with_its_source() {
        // autorewritten
        let old = "99999999-2222-3333-4444-555555555555";
        let new = "99999999-2222-3333-4444-555555555556";
        let set = format!("vdb1.fs-uuid={new}");
        for (recorded, listed, source) in [
            (true, true, Some("mountlist.txt")),
            (true, false, Some("mountlist.txt")),
            (false, true, Some("/etc/fstab")),
            (false, false, None),
        ] {
            let mut f = with_srv("ext4");
            below(&mut f, "srv", 0);
            if recorded {
                row_at(&mut f, "/srv").id = Some(old.into());
            }
            line_at(&mut f, "/srv").spec = if listed {
                format!("UUID={old}")
            } else {
                "/dev/vdb1".into()
            };
            let v = made(&f, &[&set, "vdb.use=yes"]);
            assert_eq!(at(&v, SRV).get_str("uuid"), Some(new));
            let why = points(&v, "overruled").pop().map(|p| p[3].clone());
            let want = source.map(|s| format!("you gave --set {set}; the other value is from {s}"));
            assert_eq!(why, want);
        }
    }

    // The UUIDs that the two lists don't have.

    #[test]
    fn a_uuid_nobody_has_is_new() {
        // autorewritten
        let v = made(&with_srv("ext4"), &[]);
        let want = ["ext_features", "ext_inodes", "fs_uuid", "not_known"];
        assert_eq!(open(&v), want);
        let uuid = at(&v, SRV).get_str("uuid").unwrap();
        assert_eq!(uuid, made_guid(&deb(), "vdb1/fs"));
        let why = "the backup doesn't have the old one";
        let risk = "what names the old one doesn't find it";
        let point = |paths: &str, what: &str, change: &str| {
            ["guess, derived, made up", paths, what, why, risk, change].map(String::from)
        };
        let want = point(
            &format!("{SRV}/uuid"),
            &format!("a new UUID for the file system on vdb1 ({uuid})"),
            &format!("vdb1.fs-uuid={uuid}"),
        );
        assert_eq!(points(&v, "fs_uuid"), [want]);
        let from = "uuid: derived, made up; ".to_string();
        assert!(origins(&v, SRV).contains(&from));

        // Two of them, one a FAT.
        let mut f = with_srv("vfat");
        row_at(&mut f, "swap").id = None;
        line_at(&mut f, "none").spec = "/dev/vda2".into();
        f.resume = Found::Absent;
        let v = made(&f, &[]);
        let hex = made_hex(&deb(), "vdb1").to_uppercase();
        let uuids = [
            made_guid(&deb(), "vda2/fs"),
            format!("{}-{}", &hex[..4], &hex[4..8]),
        ];
        assert_eq!(content(&v, 1).get_str("uuid"), Some(&*uuids[0]));
        assert_eq!(at(&v, SRV).get_str("uuid"), Some(&*uuids[1]));
        let [a, b] = &uuids;
        let want = point(
            &format!("{VDA}/1/content/uuid {SRV}/uuid"),
            &format!("a new UUID for the file system on vda2 ({a}), vdb1 ({b})"),
            &format!("vda2.fs-uuid={a} vdb1.fs-uuid={b}"),
        );
        assert_eq!(points(&v, "fs_uuid"), [want]);

        // That of a FAT is made of its device's name, the others' of the volume's.
        for kind in ["vfat", "ext4"] {
            let mut f = on_large_sectors(kind);
            row_at(&mut f, "/srv").id = None;
            line_at(&mut f, "/srv").spec = "/dev/mapper/data-one".into();
            let v = made(&f, &[]);
            let all = v.arr_at(&["storage", "dm_devices"]).iter();
            let mut all = all.filter(|d| d.str_at(&["dm", "lv"]) == Some("one"));
            let name = all.next().and_then(|d| d.get_str("name")).unwrap();
            let hex = made_hex(&f, name).to_uppercase();
            let uuid = if kind == "vfat" {
                format!("{}-{}", &hex[..4], &hex[4..8])
            } else {
                made_guid(&f, "data/one/fs")
            };
            assert_eq!(volume_of(&v, "one").0.get_str("uuid"), Some(&*uuid));
        }
    }

    #[test]
    fn a_uuid_that_somebody_misses_is_asked_for() {
        // autorewritten
        let mut f = with_srv("ext4");
        // One that isn't a UUID of this type is none that it could be.
        line(&mut f, "UUID=1234-ABCD /mnt/fat vfat noauto");
        assert!(open(&made(&f, &[])).contains(&"fs_uuid"));
        line(
            &mut f,
            &format!("UUID={} /mnt/usb ext4 noauto", LOST_UUID.to_uppercase()),
        );
        let shown = LOST_UUID.to_uppercase();
        let text = format!(
            "the UUID of vdb1 isn't recorded, and /etc/fstab names {shown}, which no device has.  \
             If it is that one, give `--set vdb1.fs-uuid={shown}`"
        );
        stops(&f, &[], "needs_uuid", &text);
        // Also where a device is made too small for its files.
        stops(&f, &["vda3.sectors=2097152"], "needs_uuid", &text);
        let v = made(&f, &[&format!("vdb1.fs-uuid={OTHER_UUID}")]);
        assert_eq!(open(&v), ["ext_features", "ext_inodes", "not_known"]);
        assert_eq!(at(&v, SRV).get_str("uuid"), Some(OTHER_UUID));
    }

    #[test]
    fn grubs_files_name_the_uuid_of_boot_if_they_name_one() {
        // autorewritten
        let mut f = deb();
        row_at(&mut f, "/boot").id = None;
        line_at(&mut f, "/boot").spec = "/dev/vda1".into();
        // Another device has one of them, by the mountlist alone.
        line_at(&mut f, "/").spec = "/dev/vda3".into();
        grubs_uuids(&mut f, &[ROOT, BOOT]);
        let v = made(&f, &[]);
        assert_eq!(content(&v, 0).get_str("uuid"), Some(BOOT));
        // Of two that nothing has either can be it.
        grubs_uuids(&mut f, &[BOOT, LOST_UUID]);
        let text = format!(
            "the UUID of vda1 isn't recorded, and /boot/grub/grub.cfg names {BOOT}, which no \
             device has.  If it is that one, give `--set vda1.fs-uuid={BOOT}`"
        );
        stops(&f, &[], "needs_uuid", &text);
        // fstab has it at another place, or at this one too.
        for (more, stop) in [
            (&["/mnt/x"][..], true),
            (&["/mnt/x", "/boot"], false),
            (&["/boot", "/mnt/x"], false),
            (&["none"], false),
        ] {
            let mut f = f.clone();
            grubs_uuids(&mut f, &[BOOT]);
            for at in more {
                line(
                    &mut f,
                    &format!("UUID={} {at} ext4 noauto", BOOT.to_uppercase()),
                );
            }
            let is = refused_for(&f);
            assert_eq!(is.as_deref() == Some("needs_uuid"), stop, "{more:?} {is:?}");
        }
        // The kernel's command line comes before them.
        let mut f = ubuefi();
        row_at(&mut f, "/").id = None;
        line_at(&mut f, "/").spec = "/dev/vda2".into();
        let own = origins(&made(&f, &[]), &format!("{VDA}/1/content"));
        assert_eq!(own[1], "uuid: file, root= in the kernel command line; ");
        // It says nothing of a root whose UUID is known,
        let mut f = deb();
        line_at(&mut f, "/").spec = "/dev/vda3".into();
        f.cmdline = Found::Here(cmdline(&format!("root=UUID={LOST_UUID}")));
        refused(&f, &[], "reference", LOST_UUID);
        // and doesn't have the root's if another device has that.
        let mut f = deb();
        row_at(&mut f, "/").id = Some("root".into());
        line_at(&mut f, "/").spec = "LABEL=root".into();
        let line = format!("root=UUID={BOOT}");
        f.cmdline = Found::Here(cmdline(&line));
        for g in f.grub_cfg.values_mut() {
            here(g).cmdline = cmdline(&line);
        }
        let text = "the device of / is vda3 by /etc/fstab, but vda1 by the kernel command line";
        stops(&f, &[], "records_disagree", text);
    }

    /// / with /boot in it, on a volume that fstab and the kernel's command line
    /// have by its name: only GRUB's files look for its UUID.
    fn all_on_root() -> Facts {
        let mut f = rlvm();
        here(&mut f.mountlist).retain(|r| r.mount != "/boot");
        here(&mut f.fstab).retain(|l| l.file != "/boot");
        here(&mut f.mounts).retain(|m| m.target != "/boot");
        line_at(&mut f, "/").spec = LV_ROOT.into();
        grubs_uuids(&mut f, &[XROOT]);
        f
    }

    #[test]
    fn grub_looks_for_another_uuid_than_the_mountlist_has() {
        // autorewritten
        let mut f = all_on_root();
        assert!(!open(&made(&f, &[])).contains(&"fs_uuid"));
        // The same of a machine whose GRUB nothing is known of.
        let mut none = f.clone();
        none.grub_cfg.clear();
        assert!(!open(&made(&none, &[])).contains(&"fs_uuid"));

        let other = XROOT.replace(&XROOT[..2], "00");
        row_at(&mut f, "/").id = Some(other.clone());
        let v = made(&f, &[]);
        let path = volume_of(&v, "root").1;
        let set = "rl_rocky10-lvm/root.fs-uuid";
        let want = [
            "guess, record, mountlist.txt".to_string(),
            format!("{path}/uuid"),
            format!(
                "the UUID of the file system on rl_rocky10-lvm/root: {other}, by mountlist.txt"
            ),
            format!("/boot/grub2/grub.cfg looks for {XROOT} there, which nothing has"),
            "what names the old one doesn't find it".into(),
            format!("{set}={XROOT}"),
        ];
        assert_eq!(points(&v, "fs_uuid"), [want]);
        let fixed = made(&f, &[&format!("{set}={XROOT}")]);
        assert!(!open(&fixed).contains(&"fs_uuid"));
        assert_eq!(volume_of(&fixed, "root").0.get_str("uuid"), Some(XROOT));
        // Whoever has given the other knows of it.
        let given = made(&f, &[&format!("{set}={other}")]);
        assert!(!open(&given).contains(&"fs_uuid"));
        // Something else names it in capitals, or fstab has GRUB's at another place.
        let mut named = f.clone();
        grubs_uuids(&mut named, &[XROOT, &other.to_uppercase()]);
        assert!(!open(&made(&named, &[])).contains(&"fs_uuid"));
        line(&mut f, &format!("UUID={XROOT} /mnt/x xfs noauto"));
        assert!(!open(&made(&f, &[])).contains(&"fs_uuid"));
        // Another device has the one that GRUB looks for.
        let mut f = all_on_root();
        let swap = row_at(&mut f, "swap").id.clone().unwrap();
        row_at(&mut f, "/").id = Some(other.clone());
        grubs_uuids(&mut f, &[&swap]);
        assert!(!open(&made(&f, &[])).contains(&"fs_uuid"));
        // It is the first of several.
        let mut f = all_on_root();
        row_at(&mut f, "/").id = Some(other);
        grubs_uuids(&mut f, &[XROOT, XBOOT, "DF75-11F7"]);
        assert!(points(&made(&f, &[]), "fs_uuid")[0][5].ends_with(XBOOT));
    }

    #[test]
    fn what_fstab_has_at_boot_is_not_the_roots() {
        // autorewritten
        // GRUB looks for it, and the mountlist has no /boot.
        let mut f = rlvm();
        line_at(&mut f, "/").spec = LV_ROOT.into();
        here(&mut f.mountlist).retain(|r| r.mount != "/boot");
        row_at(&mut f, "/").id = None;
        let text = format!(
            "the UUID of rl_rocky10-lvm/root isn't recorded, and /etc/fstab names {XBOOT}, which \
             no device has.  If it is that one, give `--set rl_rocky10-lvm/root.fs-uuid={XBOOT}`"
        );
        stops(&f, &[], "needs_uuid", &text);
    }

    // Sizes, and what `df` counted.

    #[test]
    fn a_kernels_version_starts_with_two_numbers() {
        // autorewritten
        for (v, is) in [
            ("6.1", true),
            ("6.1.0-58-amd64", true),
            ("0-rescue-a5d0.1", false),
            ("6", false),
            ("6.x", false),
            ("6-1", false),
            ("6-1.2", false),
            ("x.1", false),
            (".1", false),
            ("", false),
        ] {
            assert_eq!(is_kernel(v), is, "{v}");
        }
        let mut f = Facts::default();
        assert_eq!(oldest(&f), None);
        kernels(&mut f, &["6.10.0", "6.9.1", "6.12.3"]);
        assert_eq!(oldest(&f), Some((6, 9)));
    }

    #[test]
    fn the_sources_own_counts() {
        // autorewritten
        let v = made(&deb(), &[]);
        let want = [4096, 249_856, 217_823, 12_492, 62_464].map(Some);
        assert_eq!(numbers(content(&v, 0), COUNTS), want);
        let want = [4096, 3_443_968, 2_880_017, 172_198, 861_568].map(Some);
        assert_eq!(numbers(content(&v, 2), COUNTS), want);
        assert_eq!(content(&v, 2).get_u64("inode_size"), Some(256));
        // In the order in which they are found, and what is a guess after them.
        let want = [
            "type: record, mountlist.txt; mount fstab",
            "uuid: record, mountlist.txt; fstab",
            "blocks: derived, the device's size; ",
            "inodes: log, df -i in Mondo's log; ",
            "free_blocks: log, df in Mondo's log; ",
            "reserved_blocks: log, df in Mondo's log; ",
            "features: file, /etc/mke2fs.conf; ",
            "block_size: file, /etc/mke2fs.conf; ",
            "inode_size: file, /etc/mke2fs.conf; ",
        ];
        assert_eq!(origins(&v, &format!("{VDA}/0/content")), want);
        // The devices by their rows, then one after the other by their names.
        let all = origins(&v, VDA).into_iter();
        let order = all.filter_map(|o| Some(o.split_once(": ")?.0.replace("/content/", " ")));
        let order: Vec<String> = order.filter(|o| o.contains(' ')).collect();
        let want = "2 type, 2 uuid, 0 type, 0 uuid, 1 type, 1 uuid, \
                    0 blocks, 0 inodes, 0 free_blocks, 0 reserved_blocks, \
                    2 blocks, 2 inodes, 2 free_blocks, 2 reserved_blocks, \
                    0 features, 0 block_size, 0 inode_size, 2 features, 2 block_size, 2 inode_size";
        assert_eq!(order.join(", "), want);

        let v = made(&ubuefi(), &[]);
        assert_eq!(content(&v, 1).get_u64("reserved_blocks"), Some(199_923));
        let want = [
            "type: record, mountlist.txt; mount fstab",
            "uuid: record, mountlist.txt; fstab",
            "fat_bits: log, df in Mondo's log; ",
        ];
        assert_eq!(origins(&v, &format!("{VDA}/0/content")), want);
        let esp = numbers(content(&v, 0), ["fat_bits", "sectors_per_cluster"]);
        assert_eq!(esp, [Some(32), Some(8)]);

        let v = made(&rlvm(), &[]);
        let want = [Some(4096), Some(262_144), Some(135_250), None, None];
        assert_eq!(numbers(content(&v, 1), COUNTS), want);
        let want = [
            "type: record, mountlist.txt; mount fstab",
            "uuid: record, mountlist.txt; fstab",
            "free_blocks: log, df in Mondo's log; ",
            "blocks: derived, the device's size; ",
            "features: derived, the oldest installed kernel; ",
            "block_size: derived, the oldest installed kernel; ",
        ];
        assert_eq!(origins(&v, &format!("{VDA}/1/content")), want);
    }

    /// `df`'s numbers are whole blocks: debian13-old's `/boot`.
    #[test]
    fn df_shows_that_blocks_were_smaller() {
        // autorewritten
        let kib = 999_424;
        // `df`'s numbers; the size of a block and by what; the free and the reserved blocks.
        for case in [
            // Two odd ones prove it: only 1024 is possible then.
            "964715 110368 803051 | 1024 log | 854347 47200",
            "964715 110367 803052 | 1024 log | 854348 47200",
            "964716 110367 803051 | 1024 log | 854349 47202",
            // One alone can be a wrong digit in a damaged log.
            "964715 110368 803052 | 1024 file | 854347 47199",
            "964716 110367 803052 | 1024 file | 854349 47201",
            "964716 110368 803051 | 1024 file | 854348 47201",
            // 2048 is possible too, but mke2fs never takes that by itself.
            "964718 110368 803052 | 1024 file | 854350 47202",
            // Nothing against 4096.
            "964716 110368 803052 | 4096 file | 213587 8728",
            "0 0 0 | 4096 file | 0 -",
            // As much as the device has, and more: then no number of the row is used.
            "999424 110367 803052 | 1024 file | 889057 81909",
            "999425 110367 803051 | 4096 file | - -",
            "18446744073709551615 110367 803051 | 4096 file | - -",
            "964716 4611686018427387903 803051 | 4096 file | - -",
            "964716 110368 4611686018427387903 | 4096 file | - -",
            // There can't be as many free ones as there are, nor more used.
            "999424 0 803052 | 4096 file | - 44997",
            "999424 4 803052 | 4096 file | 249855 44996",
            "110368 110372 4 | 4096 file | - -",
            "110368 1000000 4 | 4096 file | - -",
            "110368 110364 8 | 4096 file | 1 -",
        ] {
            let [df, block, rest] = columns(case);
            let df: Vec<u64> = df.split(' ').map(|n| n.parse().unwrap()).collect();
            let mut f = deb();
            counts(&mut f, "/boot", (df[0], df[1], df[2]));
            let v = made(&f, &[]);
            let [size, blocks, unused, kept, _] = numbers(content(&v, 0), COUNTS);
            let size = size.unwrap();
            assert_eq!(blocks, Some(kib * 1024 / size), "{case}");
            let from = from(&v, &format!("{VDA}/0/content/block_size"));
            assert_eq!(format!("{size} {from}"), block, "{case}");
            let shown = |n: Option<u64>| n.map_or("-".into(), |n| n.to_string());
            assert_eq!(format!("{} {}", shown(unused), shown(kept)), rest, "{case}");

            let how = match block {
                "4096 file" => "ext4 on vda1, vda3: block size 4096, ",
                "1024 log" => "ext4 on vda1: inode size 256, ",
                _ => "ext4 on vda1: block size 1024, inode size 256, ",
            };
            let [_, _, what, why, risk, _] = &points(&v, "ext_features")[0];
            assert!(what.starts_with(how), "{what}");
            let hint = why.contains(" hint at smaller blocks ");
            assert_eq!(hint, block == "1024 file", "{case}");
            // That of vda3 is a guess in any case.
            assert!(risk.ends_with(GO_BY_BLOCKS), "{risk}");
            let sure = "block_size: log, df in Mondo's log; ".to_string();
            let own = origins(&v, &format!("{VDA}/0/content"));
            assert_eq!(own.contains(&sure), from == "log");
        }
        // No numbers show nothing.
        let mut f = deb();
        f.df = Found::Absent;
        assert_eq!(content(&made(&f, &[]), 0).get_u64("block_size"), Some(4096));
    }

    #[test]
    fn the_inodes_are_those_of_the_place_it_goes_by() {
        // autorewritten
        // The same rules as for `df`: its own place, or else the last of its device.
        for (targets, want) in [
            (["/boot", "/mnt/x"], 1001),
            (["/mnt/x", "/boot"], 1002),
            (["/mnt/x", "/mnt/y"], 1002),
        ] {
            let mut f = deb();
            let rows = here(&mut f.df_inodes);
            rows.retain(|r| r.device != "/dev/vda1");
            for (all, target) in (1001..).zip(targets) {
                rows.push(InodeRow {
                    device: "/dev/vda1".into(),
                    target: target.into(),
                    all,
                    used: None,
                });
            }
            inodes(&mut f, "/dev/vda9", 1003, 1);
            let v = made(&f, &[]);
            assert_eq!(content(&v, 0).get_u64("inodes"), Some(want), "{targets:?}");
        }
    }

    #[test]
    fn an_xfs_with_smaller_blocks_is_made_so() {
        // autorewritten
        let odd = (1_013_757, 442_040, 571_717);
        let even = (1_013_760, 442_048, 571_712);
        for (df, sector, want) in [
            (odd, 512, [1024, 1_048_576, 571_717]),
            (odd, 4096, [4096, 262_144, 142_929]),
            (even, 512, [4096, 262_144, 142_928]),
        ] {
            let mut f = in_sectors_of(rlvm(), 0, sector);
            counts(&mut f, "/boot", df);
            let v = made(&f, &[]);
            assert_eq!(numbers(content(&v, 1), COUNTS)[..3], want.map(Some));
        }
        let mut f = rlvm();
        counts(&mut f, "/boot", (1_013_758, 442_040, 571_718));
        let v = made(&f, &[]);
        let want = [Some(2048), Some(524_288), Some(285_859), None, None];
        assert_eq!(numbers(content(&v, 1), COUNTS), want);
        let text = told(&v, "xfs_features", "what");
        let own =
            "XFS on vda2: block size 2048; on rl_rocky10-lvm/root: block size 4096, features ";
        assert!(text.starts_with(own), "{text}");
    }

    #[test]
    fn a_smaller_device_has_none_of_the_old_counts() {
        // autorewritten
        // 1.8 GiB are in use.
        let text = "--set gives vda3 1932947 KiB, but 1932948 KiB were in use there";
        let small = "vda3.sectors=3865895";
        stops(&deb(), &[small], "usage", text);
        stops(&deb(), &["vda1.sectors=1900000", small], "usage", text);
        for sectors in [8_388_608, 1_932_948 * 2] {
            let v = made(&deb(), &[&format!("vda3.sectors={sectors}")]);
            let want = [Some(4096), Some(sectors / 8), None, None];
            assert_eq!(numbers(content(&v, 2), COUNTS)[..4], want);
        }
        // A volume has extents, and its file system can be another.
        let set = |n: u32| format!("rl_rocky10-lvm/root.extents={n}");
        let text = "--set gives rl_rocky10-lvm/root 2297856 KiB, but 2300532 KiB were in use there";
        let mut f = rlvm();
        f.lvm_backups.clear();
        stops(&f, &[&set(561)], "usage", text);
        let v = made(&f, &[&set(562)]);
        let want = [Some(4096), Some(575_488), None];
        assert_eq!(numbers(volume_of(&v, "root").0, COUNTS)[..3], want);
    }

    /// On sectors of 4096 bytes no block is smaller, so that `df` shows no other numbers.
    #[test]
    fn numbers_that_a_disk_with_large_sectors_cannot_have_are_told_of() {
        // autorewritten
        for (used, told_of) in [(93_608, false), (93_609, true), (93_610, true)] {
            for sector in [512, 4096] {
                let mut f = in_sectors_of(deb(), 0, sector);
                df_at(&mut f, "/boot").used = used;
                let v = made(&f, &[]);
                let block = if used == 93_608 || sector == 4096 {
                    4096
                } else {
                    1024
                };
                assert_eq!(content(&v, 0).get_u64("block_size"), Some(block));
                let want = [
                    "guess, log, fdisk in Mondo's log",
                    "/storage/disks/0/logical_sector_size",
                    "4096-byte sectors on vda",
                    "fdisk in Mondo's log has them, but `df` counts smaller blocks on vda1, and no \
                     file system on such a disk has any",
                    "if the sectors were smaller, the partitions aren't where the table says",
                    "",
                ];
                let want = (told_of && sector == 4096).then(|| want.map(String::from));
                let is = points(&v, "sector_size");
                assert_eq!(is, Vec::from_iter(want), "{used} {sector}");
            }
        }
        // Each disk by itself, with all that is on it.
        let mut f = in_sectors_of(deb(), 0, 4096);
        df_at(&mut f, "/boot").used += 1;
        df_at(&mut f, "/").used += 2;
        let v = made(&f, &[]);
        let why = told(&v, "sector_size", "why");
        assert!(why.contains(" on vda1, vda3, and no"), "{why}");
        // A FAT's numbers say nothing of it.
        let mut f = in_sectors_of(ubuefi(), 0, 4096);
        df_at(&mut f, "/boot/efi").used += 1;
        assert!(!open(&made(&f, &[])).contains(&"sector_size"));
    }

    /// `rlvm` with a volume `data/one` for /srv on a disk with sectors of 4096 bytes.
    fn on_large_sectors(kind: &str) -> Facts {
        // autorewritten
        let mut f = rlvm();
        data_group(&mut f, "data", &["one"]);
        row(
            &mut f,
            &format!("/dev/mapper/data-one /srv {kind} lvm {BOOT}"),
        );
        line(&mut f, &format!("UUID={BOOT} /srv {kind} defaults"));
        mount(&mut f, &format!("/dev/mapper/data-one /srv {kind} rw"));
        below(&mut f, "srv", 3);
        in_sectors_of(f, 1, 4096)
    }

    #[test]
    fn a_volume_has_the_sectors_of_its_disk() {
        // autorewritten
        for (kind, code) in [("ext4", "ext_features"), ("xfs", "xfs_features")] {
            let mut f = on_large_sectors(kind);
            df_row(
                &mut f,
                "/dev/mapper/data-one",
                "/srv",
                400_000,
                101,
                399_001,
            );
            let v = made(&f, &[]);
            let (own, path) = volume_of(&v, "one");
            assert_eq!(own.get_u64("block_size"), Some(4096), "{kind}");
            // Two odd numbers prove nothing where they can't be.
            assert_ne!(from(&v, &format!("{path}/block_size")), "log");
            let point = &points(&v, "sector_size")[0];
            assert_eq!(point[1], "/storage/disks/1/logical_sector_size");
            assert!(point[3].contains(" on data/one, and no"), "{}", point[3]);
            assert!(told(&v, code, "what").contains("data/one"));
        }
    }

    #[test]
    fn a_volume_on_two_disks_has_the_larger_sectors() {
        // autorewritten
        for (large, paths) in [
            (&[1][..], &["/storage/disks/1/logical_sector_size"][..]),
            (
                &[0, 1],
                &[
                    "/storage/disks/0/logical_sector_size",
                    "/storage/disks/1/logical_sector_size",
                ],
            ),
        ] {
            let all = large.iter();
            let mut f = all.fold(on_two_disks(), |f, i| in_sectors_of(f, *i, 4096));
            df_at(&mut f, "/").used += 1;
            let v = made(&f, &[]);
            let root = volume_of(&v, "root").0;
            assert_eq!(root.get_u64("block_size"), Some(4096));
            let points = points(&v, "sector_size");
            let on: Vec<&str> = points.iter().map(|p| &*p[1]).collect();
            assert_eq!(on, paths);
        }
    }

    // ext and XFS.

    #[test]
    fn a_small_file_system_has_its_own_defaults() {
        // autorewritten
        let (deb, ubuntu) = (deb(), ubuefi());
        let (deb, ubuntu) = (deb.mke2fs.here(), ubuntu.mke2fs.here());
        for (conf, bytes, block) in [
            (deb, 3 * MIB - 1, 1024),
            (deb, 512 * MIB - 1, 1024),
            (deb, 512 * MIB, 4096),
            (ubuntu, 3 * MIB - 1, 1024),
            (ubuntu, 3 * MIB, 4096),
            (None, 2 * MIB, 4096),
        ] {
            let d = defaults(conf, "ext4", bytes, 512);
            assert_eq!((d.block_size, d.inode_size), (block, 256), "{bytes}");
        }
        for (kind, n) in [("ext2", 6), ("ext3", 7), ("ext4", 14)] {
            for conf in [deb, None] {
                let d = defaults(conf, kind, 1 << 30, 512);
                assert_eq!(d.features, usual(kind));
                assert_eq!(d.features.len(), n, "{kind}");
                assert_eq!(d.from_file, conf.is_some());
                assert!(d.dropped.is_empty());
            }
        }
    }

    /// mke2fs.conf with these: `KEY=VALUE` of the defaults, or `TYPE.KEY=VALUE`.
    fn conf(all: &[&str]) -> Mke2fs {
        // autorewritten
        let mut c = Mke2fs::default();
        for one in all.iter().filter(|one| !one.is_empty()) {
            let (key, value) = one.split_once('=').unwrap();
            let (of, key) = match key.split_once('.') {
                Some((kind, key)) => (c.types.entry(kind.into()).or_default(), key),
                None => (&mut c.defaults, key),
            };
            of.insert(key.into(), value.into());
        }
        c
    }

    #[test]
    fn sizes_that_mke2fs_refuses_are_not_taken() {
        // autorewritten
        for (all, sector, want) in [
            ("blocksize=1024", 512, (1024, 256)),
            // A block has a whole sector at least.
            ("blocksize=1024", 4096, (4096, 256)),
            ("", 8192, (8192, 256)),
            ("blocksize=2048 inode_size=2048", 512, (2048, 2048)),
            ("blocksize=2048 inode_size=4096", 512, (2048, 256)),
            ("blocksize=1024 inode_size=4096", 4096, (4096, 4096)),
            ("blocksize=-1024 inode_size=128", 512, (1024, 128)),
            ("blocksize=512 inode_size=64", 512, (4096, 256)),
            ("blocksize=8192 inode_size=384", 512, (4096, 256)),
            ("blocksize=3072 inode_size=big", 512, (4096, 256)),
            // The size's own before the type's before the rest, and a bad one is the last word.
            ("ext4.blocksize=2048 small.blocksize=1024", 512, (1024, 256)),
            ("blocksize=1024 ext4.blocksize=2048", 512, (2048, 256)),
            ("blocksize=2048 small.blocksize=1", 512, (4096, 256)),
            (
                "ext3.blocksize=2048 floppy.blocksize=1024",
                512,
                (4096, 256),
            ),
        ] {
            let conf = conf(&all.split(' ').collect::<Vec<_>>());
            let d = defaults(Some(&conf), "ext4", 100 * MIB, sector);
            assert_eq!((d.block_size, d.inode_size), want, "{all} {sector}");
        }
    }

    #[test]
    fn a_list_of_features_is_put_together_as_mke2fs_does_it() {
        // autorewritten
        let good = "base_features=has_journal,extent,sparse_super,filetype";
        let of = |more: &[&str]| {
            let all: Vec<&str> = std::iter::once(good).chain(more.iter().copied()).collect();
            defaults(Some(&conf(&all)), "ext4", 100 * MIB, 512)
        };
        for (more, want, dropped) in [
            (&[][..], "has_journal filetype extent sparse_super", ""),
            // In holt's order, whatever the file's.
            (
                &["ext4.features=orphan_file,64bit metadata_csum\tmetadata_csum_seed,,"],
                "has_journal filetype extent 64bit sparse_super metadata_csum \
                 metadata_csum_seed orphan_file",
                "",
            ),
            // One after the other: the type's, then the size's.
            (
                &[
                    "ext4.features=^filetype,64bit",
                    "small.features=^64bit,filetype,^",
                ],
                "has_journal filetype extent sparse_super",
                "",
            ),
            (
                &[
                    "ext4.features=^filetype",
                    "ext3.features=64bit",
                    "floppy.features=64bit",
                ],
                "has_journal extent sparse_super",
                "",
            ),
            (
                &["ext4.features=verity,casefold,^quota,x,^x"],
                "has_journal filetype extent sparse_super",
                "casefold verity",
            ),
            // The type can have a list of its own in place of the first.
            (
                &["ext4.base_features=has_journal,extent"],
                "has_journal extent",
                "",
            ),
        ] {
            let d = of(more);
            assert_eq!(d.features.join(" "), want, "{more:?}");
            assert_eq!(d.dropped.join(" "), dropped, "{more:?}");
            assert!(d.from_file, "{more:?}");
        }
        // One that takes away what an ext4 can't do without isn't believed.
        for bad in ["^extent", "^has_journal", "^sparse_super,resize_inode"] {
            let d = of(&[&format!("ext4.features={bad},verity")]);
            assert!(!d.from_file && d.dropped.is_empty(), "{bad}");
            assert_eq!(d.features, usual("ext4"));
        }
        // Cut off in its first word, which leaves nothing: ext2 has to have none.
        for (all, from_file) in [
            (&["base_features=sp"][..], false),
            (&["base_features="], false),
            (&["ext2.features=ext_attr"], false),
            (&["base_features=ext_attr"], true),
        ] {
            let d = defaults(Some(&conf(all)), "ext2", 1 << 30, 512);
            assert_eq!(d.from_file, from_file, "{all:?}");
            let features = if from_file {
                vec!["ext_attr"]
            } else {
                usual("ext2")
            };
            assert_eq!(d.features, features);
        }
    }

    #[test]
    fn which_features_go_together() {
        // autorewritten
        let six = "ext_attr resize_inode dir_index filetype sparse_super large_file";
        assert_eq!(usual("ext2").join(" "), six);
        assert_eq!(usual("ext3").join(" "), format!("has_journal {six}"));
        assert_eq!(usual("ext4").join(" "), EXT4);
        for f in EXT4.split(' ').chain(["metadata_csum_seed", "orphan_file"]) {
            assert_eq!(known_ext(f), Some(f));
        }
        assert_eq!((known_ext("verity"), known_ext("")), (None, None));
        for (kind, on, is) in [
            ("ext2", "", true),
            ("ext2", "ext_attr", true),
            ("ext2", "has_journal", false),
            ("ext2", "64bit extent", false),
            ("ext2", "resize_inode", false),
            ("ext2", "resize_inode sparse_super", true),
            ("ext3", "", false),
            ("ext3", "has_journal large_file", true),
            ("ext3", "has_journal extent", false),
            ("ext4", "has_journal", false),
            ("ext4", "extent", false),
            ("ext4", "has_journal extent", true),
            ("ext4", "has_journal extent 64bit verity", true),
            ("ext4", "has_journal extent orphan_file", true),
            ("ext4", "has_journal extent resize_inode", false),
            ("ext4", "has_journal extent metadata_csum_seed", false),
            (
                "ext4",
                "has_journal extent metadata_csum_seed metadata_csum",
                true,
            ),
        ] {
            let list: Vec<&str> = on.split_whitespace().collect();
            assert_eq!(sound(kind, &list), is, "{kind} {on}");
        }
    }

    #[test]
    fn how_ext_is_made_is_told_with_all_values() {
        // autorewritten
        let v = made(&deb(), &[]);
        assert_eq!(open(&v), ["ext_features"]);
        let paths = [0, 2].map(|p| {
            ["features", "block_size", "inode_size"]
                .map(|k| format!("{VDA}/{p}/content/{k}"))
                .join(" ")
        });
        let why = "Mondo doesn't record which features a file system had.  Nor does it record \
                   other settings, such as what the kernel does after an error (`tune2fs -e`): \
                   the new file system has the usual ones";
        let cant_read = "the system doesn't start if its GRUB or its kernel can't read one of them";
        let blocks = "if the blocks of a file system had another size, its numbers of blocks \
                      (all, free, kept for root), the groups of blocks and inodes, the first \
                      block and the room to grow were others too";
        let want = [
            "guess, file, /etc/mke2fs.conf".into(),
            paths.join(" "),
            format!("ext4 on vda1, vda3: block size 4096, inode size 256, features {EXT4}"),
            why.into(),
            format!("{cant_read}; {blocks}"),
            String::new(),
        ];
        assert_eq!(points(&v, "ext_features"), [want]);

        // Without the file, or with a list that can't be for one of them.
        let mut f = deb();
        f.mke2fs = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!(content(&v, 2).arr_at(&["features"]).len(), 14);
        let of = |v: &Value| points(v, "ext_features")[0][0].clone();
        assert_eq!(of(&v), "guess, default, the usual ones");
        let mut f = with_srv("ext3");
        here(&mut f.mke2fs).types.remove("ext3");
        assert_eq!(of(&made(&f, &[])), "guess, default, the usual ones");
        let mut f = deb();
        boot_is(&mut f, "ext3");
        here(&mut f.mke2fs).types.remove("ext3");
        assert_eq!(of(&made(&f, &[])), "guess, default, the usual ones");

        // Those made alike together, and hints at smaller blocks.
        let mut f = with_srv("ext4");
        root_is(&mut f, "ext3", "rw");
        df_at(&mut f, "/").used += 1;
        let v = made(&f, &[]);
        let [_, _, what, why, risk, _] = &points(&v, "ext_features")[0];
        let want = format!(
            "ext4 on vda1, vdb1: block size 4096, inode size 256, features {EXT4}; ext3 on vda3: \
             block size 1024, inode size 256, features {}",
            usual("ext3").join(" ")
        );
        assert_eq!(*what, want);
        let hint = |on: &str| {
            format!(
                "had; `df`'s numbers in the log hint at smaller blocks than usual on {on}, but \
                 don't prove them.  Nor does"
            )
        };
        assert!(why.contains(&hint("vda3")), "{why}");
        assert!(risk.ends_with(GO_BY_BLOCKS));
        df_at(&mut f, "/boot").used += 1;
        let v = made(&f, &[]);
        let why = told(&v, "ext_features", "why");
        assert!(why.contains(&hint("vda1, vda3")), "{why}");

        // Sure of every one: nothing goes by a guess.
        let mut f = deb();
        for r in here(&mut f.df) {
            (r.total, r.used) = (r.total | 1, r.used | 1);
        }
        let v = made(&f, &[]);
        let [_, paths, what, _, risk, _] = &points(&v, "ext_features")[0];
        assert!(!paths.contains("block_size"), "{paths}");
        assert!(
            what.starts_with("ext4 on vda1, vda3: inode size 256, "),
            "{what}"
        );
        assert_eq!(risk, cant_read);
    }

    #[test]
    fn an_inode_is_no_larger_than_a_block() {
        // autorewritten
        let mut f = deb();
        let types = &mut here(&mut f.mke2fs).types;
        types
            .get_mut("ext4")
            .unwrap()
            .insert("inode_size".into(), "4096".into());
        df_at(&mut f, "/boot").used += 1;
        let v = made(&f, &[]);
        let size = |part| content(&v, part).get_u64("inode_size");
        assert_eq!((size(0), size(2)), (Some(1024), Some(4096)));
    }

    /// F with MORE in the list of `mke2fs.conf` for an ext4.
    fn more_features(f: &mut Facts, more: &str) {
        let ext4 = here(&mut f.mke2fs).types.get_mut("ext4").unwrap();
        ext4.get_mut("features").unwrap().push_str(more);
    }

    #[test]
    fn features_that_grub_or_an_old_kernel_cannot_read_go() {
        // autorewritten
        // GRUB; the kernels; what /boot and / have of the two; where each goes.
        for case in [
            "2.06-13 | 6.1.0 | orphan | seed orphan | seed on vda1; ",
            " | 6.1.0 | orphan | seed orphan | seed on vda1; ",
            "2.12-9 | 5.15.0 | seed orphan | seed orphan | ",
            "2.11 | 5.14.9 6.1.0 | | seed | seed on vda1; orphan on vda1, vda3; ",
            "3.0 | 5.14.9 | seed | seed | orphan on vda1, vda3; ",
            // Its version is the last word.
            "2.12 x | 6.1.0 | orphan | seed orphan | seed on vda1; ",
        ] {
            let [grub, versions, boot, root, _] = columns(case);
            // With its last blank.
            let dropped = case.rsplit("| ").next().unwrap();
            let whole = |names: &str| {
                let names = names.replace("seed", "metadata_csum_seed");
                names.replace("orphan", "orphan_file")
            };
            let mut f = deb();
            more_features(&mut f, ",metadata_csum_seed,orphan_file,verity");
            let version = (!grub.is_empty()).then(|| format!("grub-install (GRUB) {grub}"));
            here(&mut f.config).loader_version = version;
            let versions: Vec<&str> = versions.split(' ').collect();
            kernels(&mut f, &versions);
            let v = made(&f, &[]);
            for (part, want) in [(0, boot), (2, root)] {
                let all = texts(content(&v, part).arr_at(&["features"]));
                assert_eq!(all[..14].join(" "), EXT4);
                assert_eq!(all[14..].join(" "), whole(want), "{case}");
            }
            let want = format!(
                "not turned on, though /etc/mke2fs.conf has it: {}verity on vda1, vda3",
                whole(dropped)
            );
            assert_eq!(noted(&v, "feature_dropped"), [want]);
        }
        assert!(noted(&made(&deb(), &[]), "feature_dropped").is_empty());
        // Where there is no /boot GRUB reads `/`.
        let mut f = ubuefi();
        more_features(&mut f, ",metadata_csum_seed");
        let v = made(&f, &[]);
        assert_eq!(texts(content(&v, 1).arr_at(&["features"])).join(" "), EXT4);
    }

    #[test]
    fn a_number_of_inodes_has_to_fit() {
        // autorewritten
        // 3/8 of the device would be inodes.
        let most = 999_424 * 1024 / 8 * 3 / 256;
        for (all, fits) in [
            (1, true),
            (0, false),
            (most - 1, true),
            (most, false),
            (u64::MAX / 2, false),
        ] {
            let mut f = deb();
            here(&mut f.df_inodes)[1].all = all;
            let v = made(&f, &[]);
            let inodes = content(&v, 0).get_u64("inodes");
            assert_eq!(inodes, fits.then_some(all));
            let what = points(&v, "ext_inodes").pop().map(|p| p[2].clone());
            let want = "the number of inodes on vda1 is left to mkfs";
            assert_eq!(what.as_deref(), (!fits).then_some(want), "{all}");
        }
        let mut f = deb();
        (f.df, f.df_inodes) = (Found::Absent, Found::Absent);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "ext_inodes", "not_known"]);
        let want = [
            "guess, default, mke2fs".to_string(),
            format!("{VDA}/0/content/inodes {VDA}/2/content/inodes"),
            "the number of inodes on vda1, vda3 is left to mkfs".into(),
            "the log has no `df -i` for it that can be used".into(),
            "with very many small files the restore can run out of inodes".into(),
            String::new(),
        ];
        assert_eq!(points(&v, "ext_inodes"), [want]);
        assert_eq!(numbers(content(&v, 2), COUNTS)[2..], [None; 3]);
    }

    /// A wrong digit in `df` can give root nearly half of a file system.
    #[test]
    fn much_that_is_kept_for_root_is_told_of() {
        // autorewritten
        let with = |kind: &str, (total, used, available): (u64, u64, u64)| {
            let mut f = deb();
            boot_is(&mut f, kind);
            counts(&mut f, "/boot", (total, used, available));
            let v = made(&f, &[]);
            let kept = content(&v, 0).get_u64("reserved_blocks");
            (kept, points(&v, "much_kept").pop())
        };
        let (total, used) = (964_900, 93_608);
        // The kernel keeps 4096 blocks itself, but none of an ext without extents.
        let left = |kept: u64| (total, used, total - used - 4 * (kept + 4096));
        assert_eq!(with("ext4", left(12_492)), (Some(12_492), None));
        let (_, said) = with("ext4", left(93_727));
        let want = [
            "guess, log, df in Mondo's log",
            &format!("{VDA}/0/content/reserved_blocks"),
            "93727 of the 249856 blocks on vda1 are kept for root, 37 %",
            "`df` in Mondo's log says so.  mke2fs keeps 5 %, so someone wanted more, or a number \
             in the log is damaged",
            "programs find the file system full while there is room.  `tune2fs -m 5` on it makes \
             that 5 %, also later",
            "",
        ];
        assert_eq!(said.unwrap(), want);
        // Just a tenth is a choice like others.
        assert_eq!(with("ext4", left(24_985)), (Some(24_985), None));
        assert!(with("ext4", left(24_986)).1.is_some());
        assert_eq!(with("ext2", left(8396)), (Some(12_492), None));
        assert_eq!(
            with("ext4", (total, used, total - used - 4 * 4096)).0,
            Some(0)
        );
        assert_eq!(with("ext4", (total, used, total - used - 4 * 4095)).0, None);
        // Nor can there be more available than free.
        assert_eq!(with("ext2", (total, used, total - used)).0, Some(0));
        assert_eq!(with("ext2", (total, used, total - used + 4)).0, None);
        // Not more than half of all, and nothing of one that is full.
        let half = |kept: u64| (total, 4, total - 4 - 4 * (kept + 4096));
        assert_eq!(with("ext4", half(124_928)).0, Some(124_928));
        assert_eq!(with("ext4", half(124_929)).0, None);
        assert_eq!(with("ext4", (total, total - 40_000, 0)).0, None);
        assert_eq!(with("ext4", (total, total - 40_000, 4)).0, Some(5903));
    }

    #[test]
    fn the_kernel_keeps_less_of_a_small_file_system() {
        // autorewritten
        let mut f = with_srv("ext4");
        // 100 MiB, of which a fiftieth is less than 4096 blocks.
        here(&mut f.fdisk)[1].parts[0].sectors = 204_800;
        row_at(&mut f, "/srv").size = RowSize::Kib(102_400);
        mount(&mut f, "/dev/vdb1 /srv ext4 rw");
        df_row(&mut f, "/dev/vdb1", "/srv", 100_001, 1, 100_000 - 2048 - 77);
        let v = made(&f, &[]);
        let want = [Some(1024), Some(102_400), Some(100_000), Some(77)];
        assert_eq!(numbers(at(&v, SRV), COUNTS)[..4], want);
    }

    #[test]
    fn xfs_is_made_for_the_oldest_kernel() {
        // autorewritten
        let mut f = rlvm();
        let first = "lazysbcount attr2 projid32bit crc finobt ftype sparse";
        let reflink = "lazysbcount attr2 projid32bit crc finobt reflink ftype sparse";
        let bigtime = "lazysbcount attr2 projid32bit crc finobt reflink inobtcount ftype sparse \
                       bigtime";
        let newest = "lazysbcount attr2 projid32bit crc finobt rmapbt reflink inobtcount ftype \
                      sparse bigtime nrext64";
        for (versions, since, features) in [
            (&["4.19.0", "6.12.0"][..], "4.19", first),
            (&["5.3.18"], "4.19", first),
            (&["5.4.0"], "5.4", reflink),
            (&["5.14.0"], "5.10", reflink),
            (&["6.0.1"], "5.15", bigtime),
            (&["6.5.0"], "6.1", bigtime),
            (&["6.12.0"], "6.12", newest),
            (&["7.0.1"], "6.12", newest),
        ] {
            kernels(&mut f, versions);
            let v = made(&f, &[]);
            let all = texts(content(&v, 1).arr_at(&["features"]));
            assert_eq!(all.join(" "), features, "{versions:?}");
            let what = told(&v, "xfs_features", "what");
            let end = format!(" (those for Linux {since} and later)");
            assert!(what.ends_with(&end), "{what} {versions:?}");
        }
        let v = made(&f, &[]);
        let (root, path) = volume_of(&v, "root");
        let want = [Some(4096), Some(3_511_296), Some(2_919_779), None, None];
        assert_eq!(numbers(root, COUNTS), want);
        // `dm-1` comes before `vda2`.
        let paths = [path, format!("{VDA}/1/content")];
        let paths = paths.map(|p| format!("{p}/features {p}/block_size"));
        let want = [
            "guess, derived, the oldest installed kernel".into(),
            paths.join(" "),
            format!(
                "XFS on rl_rocky10-lvm/root, vda2: block size 4096, features {newest} (those for \
                 Linux 6.12 and later)"
            ),
            "Mondo doesn't record which features a file system had.  Nor does it record other \
             settings, such as stripes, the size of directory blocks and how much room inodes may \
             take (`imaxpct`): the new file system has the usual ones"
                .into(),
            "the system doesn't start if its GRUB or its kernel can't read one of them".into(),
            String::new(),
        ];
        assert_eq!(points(&v, "xfs_features"), [want]);

        kernels(&mut f, &["4.18.0", "6.12.0"]);
        let text = "the oldest installed kernel is 4.18, too old for an XFS that can be made here";
        stops(&f, &[], "kernel_old", text);
        // Without one no kernel is too old.
        let mut f = deb();
        kernels(&mut f, &["4.18.0"]);
        assert_eq!(open(&made(&f, &[])), ["ext_features", "kernel_missing"]);
    }

    // FAT, and what stays empty.

    #[test]
    fn a_fat_has_the_clusters_that_its_bits_can_count() {
        // autorewritten
        for (sectors, bits, cluster, aligned, want) in [
            // One sector is reserved, and 32 are the root directory.
            (4141, 12, 1, false, Some(4084)),
            (4142, 12, 1, false, None),
            (4149, 16, 1, false, None),
            (4150, 16, 1, false, Some(4085)),
            (66_069, 16, 1, false, Some(65_524)),
            (66_070, 16, 1, false, None),
            // FAT32 has 32 and no such directory, and is made with few as well.
            (44, 32, 1, false, Some(10)),
            (31, 32, 1, false, None),
            // One sector of a FAT32 has 128 entries, two of them for no cluster.
            (160, 32, 1, false, Some(126)),
            (161, 32, 1, false, Some(125)),
            (33, 12, 1, false, None),
            // What is left of the last cluster isn't used.
            (100, 32, 8, false, Some(64)),
            // Aligned, a FAT that is too small gets a whole cluster more.
            (1400, 12, 2, true, Some(1358)),
            (8256, 16, 2, true, Some(8186)),
            (546, 32, 2, true, Some(506)),
            // All starts at a whole cluster, if asked for: 8 and 32 before two FATs of 16.
            (40 + 32 + 8 * 4085, 16, 8, true, Some(8 * 4085)),
            (40 + 31 + 8 * 4085, 16, 8, true, None),
            (33 + 32 + 8 * 4085, 16, 8, false, Some(8 * 4085)),
            (33 + 31 + 8 * 4085, 16, 8, false, None),
        ] {
            let is = fat_total(sectors, bits, cluster, aligned);
            assert_eq!(is, want, "{sectors} {bits} {cluster} {aligned}");
        }
    }

    #[test]
    fn fat_is_told_from_dfs_total() {
        // autorewritten
        // What mkfs.fat 4.2 made: KiB, its options, KiB of the clusters.
        for (kib, how, total, want) in [
            (781_312, "-F 32", 779_748, Some((32, Some(8)))),
            (1_048_576, "", 1_046_508, Some((32, Some(8)))),
            (9_216_000, "-F 32", 9_206_976, Some((32, Some(16)))),
            (204_800, "", 204_580, Some((16, Some(8)))),
            (204_800, "-F 32 -s 16", 204_576, Some((32, Some(16)))),
            // An odd number of sectors, and tracks of 63.
            (102_400, "-F 32", 100_808, Some((32, Some(1)))),
            (102_400, "-F 32 -g 255/63", 100_784, Some((32, Some(1)))),
            // A FAT16 of another cluster size, or of other tracks, has the
            // same.
            (153_600, "-F 32 -s 16", 153_424, None),
            (524_288, "-F 32 -s 32", 524_000, None),
            (194_560, "-F 12", 194_304, None),
        ] {
            assert_eq!(fat_bits(kib * 2, total * 1024), want, "{kib} {how}");
            // `df` rounds it down.
            assert_eq!(fat_bits(kib * 2, total * 1024 + 1023), want, "{kib} {how}");
        }
        // Of sizes that aren't whole tracks, by the same rules.
        for (sectors, total, want) in [
            // No whole tracks, those of 16 and of 32, the largest clusters, and an odd number
            // of sectors.
            (515_276, 253_658, Some((32, Some(1)))),
            (2_518_486, 1_239_851, Some((32, Some(1)))),
            (2_518_486, 1_239_843, Some((32, Some(1)))),
            (694_636, 347_008, Some((16, Some(128)))),
            (694_636, 341_929, Some((32, Some(1)))),
            // With 256 sectors a cluster, which none has, a FAT32 would have the same.
            (2_097_152, 1_048_448, Some((16, Some(128)))),
            // Clusters of two sizes have this one.
            (694_636, 347_072, Some((32, None))),
        ] {
            assert_eq!(fat_bits(sectors, total * 1024), want, "{sectors} {total}");
        }
        assert_eq!(fat_bits(1_562_624, 1_562_624 * 512), None);
        assert_eq!(fat_bits(1_562_624, 0), None);
        assert_eq!(fat_bits(0, 0), None);
    }

    /// `ubuefi` with an ESP of so many KiB, on which `df` counted TOTAL.
    fn with_esp(kib: u64, total: u64) -> Facts {
        // autorewritten
        let mut f = ubuefi();
        vda(&mut f).parts[0].sectors = kib * 2;
        row_at(&mut f, "/boot/efi").size = RowSize::Kib(kib);
        here(&mut f.partitions)[1].1 = kib;
        counts(
            &mut f,
            "/boot/efi",
            (total, 6000, total.saturating_sub(6000)),
        );
        f
    }

    #[test]
    fn what_fat_it_was_cannot_always_be_told() {
        // autorewritten
        let of = |f: &Facts| {
            let v = made(f, &[]);
            let bits = numbers(content(&v, 0), ["fat_bits", "sectors_per_cluster"]);
            let from = from(&v, &format!("{VDA}/0/content/fat_bits")).to_string();
            assert_eq!(open(&v).contains(&"fat_bits"), from == "default");
            (bits, from)
        };
        let known = |bits, cluster| ([Some(bits), Some(cluster)], "log".to_string());
        let guess = ([Some(32), None], "default".to_string());
        let nothing = ([None, None], "nothing".to_string());
        let mib = |n: u64| n << 10;
        // `mkfs.fat -F 32 -s 16` on 200 MiB: nearly the total of a FAT16.
        assert_eq!(of(&with_esp(mib(200), 204_576)), known(32, 16));
        assert_eq!(of(&with_esp(mib(200), 204_580)), known(16, 8));
        // Near a total that can be isn't enough.
        assert_eq!(of(&with_esp(mib(200), 204_575)), guess);
        // With smaller ones neither was tried.
        let total = |kib: u64| fat_total(kib * 2, 32, 1, true).unwrap() / 2;
        for (kib, right, wrong) in [
            (mib(64), known(32, 1), guess.clone()),
            (mib(64) - 1, nothing.clone(), nothing.clone()),
        ] {
            assert_eq!(of(&with_esp(kib, total(kib))), right);
            assert_eq!(of(&with_esp(kib, 1000)), wrong);
        }
        // Nor with larger sectors, where FAT32 needs more room.
        let total = fat_total(mib(260) * 2, 32, 8, true).unwrap() / 2;
        assert_eq!(of(&with_esp(mib(260), total)), known(32, 8));
        let large = |kib| of(&in_sectors_of(with_esp(kib, total), 0, 4096));
        assert_eq!(large(mib(260)), guess);
        assert_eq!(large(mib(260) - 4), nothing);
        // One ESP of several is enough of one.
        let mut f = and_srv(with_esp(mib(200), 1000), "vfat");
        let mut second = f.esps[0].clone();
        second.mount = "/srv".into();
        f.esps.push(second);
        here(&mut f.fdisk)[1].parts[0].kind = PartKind::Mbr(0xef);
        assert_eq!(of(&f), guess);
        // Another one that isn't an ESP isn't guessed at, nor one that BIOS doesn't use.
        let mut bios = with_srv("vfat");
        bios.esps = ubuefi().esps;
        bios.esps[0].mount = "/srv".into();
        for f in [and_srv(ubuefi(), "vfat"), bios] {
            assert!(at(&made(&f, &[]), SRV).get("fat_bits").is_none());
        }
        // An ext4 has no such bits, whatever its numbers.
        let mut f = with_srv("ext4");
        mount(&mut f, "/dev/vdb1 /srv ext4 rw");
        df_row(&mut f, "/dev/vdb1", "/srv", 1_046_508, 8, 1_046_500);
        assert!(at(&made(&f, &[]), SRV).get("fat_bits").is_none());
        let mut f = with_srv("vfat");
        mount(&mut f, "/dev/vdb1 /srv vfat rw");
        df_row(&mut f, "/dev/vdb1", "/srv", 1_046_508, 8, 1_046_500);
        let v = made(&f, &[]);
        let bits = numbers(at(&v, SRV), ["fat_bits", "sectors_per_cluster"]);
        assert_eq!(bits, [Some(32), Some(8)]);
        // A volume before it is left to mkfs.fat.
        let mut f = on_large_sectors("vfat");
        row_at(&mut f, "/srv").id = Some("1234-ABCD".into());
        line_at(&mut f, "/srv").spec = "UUID=1234-ABCD".into();
        boot_is(&mut f, "vfat");
        row_at(&mut f, "/boot").id = Some("DF75-11F7".into());
        line_at(&mut f, "/boot").spec = "UUID=DF75-11F7".into();
        grubs_uuids(&mut f, &[]);
        counts(&mut f, "/boot", (1_046_508, 8, 1_046_500));
        let v = made(&f, &[]);
        assert!(volume_of(&v, "one").0.get("fat_bits").is_none());
        assert_eq!(content(&v, 1).get_u64("fat_bits"), Some(32));

        let v = made(&with_esp(mib(200), 1000), &[]);
        let want = [
            "guess, default, usual for an ESP",
            &format!("{VDA}/0/content/fat_bits"),
            "FAT32 on vda1",
            "the log's `df` doesn't tell whether it was FAT16 or FAT32",
            "some old firmware may not read the EFI system partition",
            "",
        ];
        assert_eq!(points(&v, "fat_bits"), [want.map(String::from)]);
    }

    #[test]
    fn what_an_empty_file_system_has() {
        // autorewritten
        for (kind, want) in [
            ("ext2", Some((11, 11))),
            ("ext3", Some((11, 11))),
            ("ext4", Some((11, 13))),
            ("xfs", Some((3, 6))),
            ("vfat", None),
            ("btrfs", None),
        ] {
            assert_eq!(inodes_of_none(kind), want, "{kind}");
        }
    }

    const IS_LOST: &str = "what was there is lost: it must come from another backup";
    const MAY_BE_LOST: &str =
        "if something was there, it is lost: it must come from another backup";
    const NOT_THERE: &str = "it was mounted, but the backup has no files of it";
    const EXCLUDED: &str = "it was mounted, but excluded when the backup was made";

    #[test]
    fn why_a_place_is_empty() {
        let f = deb();
        for (mount, why) in [("/mnt/work", EXCLUDED), ("/srv", NOT_THERE)] {
            assert_eq!(excluded(&f, mount), why);
            let (text, risk) = why_empty(&f, mount);
            let want = format!("{why}, and nothing shows whether there were any");
            assert_eq!((text, risk), (want.clone(), MAY_BE_LOST));
            assert_eq!(unknown(why), (want, MAY_BE_LOST));
        }
    }

    #[test]
    fn a_file_system_without_files_is_made_and_told_of() {
        // autorewritten
        let shows = "`df -i` in Mondo's log shows";
        let perhaps = |used: u64, most: u64| {
            format!(
                ".  It may have been empty: {shows} {used} inodes in use there, and an empty \
                 ext4 has up to {most} of its own"
            )
        };
        let some = format!(".  There were some: {shows} 14 inodes in use there");
        let unknown = String::from(", and nothing shows whether there were any");
        // How many are in use; whether Mondo looked there, or it was excluded; what is said.
        for (kind, used, looked, why, risk) in [
            ("ext4", Some(11), true, String::new(), ""),
            ("xfs", Some(3), true, String::new(), ""),
            ("ext4", Some(11), false, perhaps(11, 13), MAY_BE_LOST),
            ("ext4", Some(12), true, perhaps(12, 13), MAY_BE_LOST),
            ("ext4", Some(13), true, perhaps(13, 13), MAY_BE_LOST),
            ("ext4", Some(14), true, some, IS_LOST),
            ("ext4", None, true, unknown.clone(), MAY_BE_LOST),
            ("vfat", Some(0), true, unknown, MAY_BE_LOST),
        ] {
            let mut f = with_srv(kind);
            below(&mut f, "srv", 0);
            mount(&mut f, &format!("/dev/vdb1 /srv {kind} rw"));
            if let Some(used) = used {
                inodes(&mut f, "/dev/vdb1", 65_536, used);
            }
            if !looked {
                f.exclude = Some("|/srv".into());
            }
            let v = made(&f, &["vdb.use=yes"]);
            let context = format!("{kind} {used:?} {looked}");
            if why.is_empty() {
                let text = format!(
                    "vdb1 (/srv) is made empty, as it was: `df -i` in Mondo's log shows no more \
                     inodes in use there than an empty {kind} has"
                );
                assert_eq!(noted(&v, "was_empty"), [text]);
                assert!(points(&v, "mount_empty").is_empty());
                continue;
            }
            let start = if looked { NOT_THERE } else { EXCLUDED };
            let want = [
                "left_out, record, mountlist.txt",
                SRV,
                "vdb1 (/srv) gets a new, empty file system",
                &format!("{start}{why}"),
                risk,
                "",
            ];
            assert_eq!(
                points(&v, "mount_empty"),
                [want.map(String::from)],
                "{context}"
            );
            assert!(noted(&v, "was_empty").is_empty(), "{context}");
        }
        // With one file nothing is said, and `/` has more than files of its own.
        let mut f = with_srv("ext4");
        below(&mut f, "srv", 1);
        below(&mut f, "", 0);
        assert!(points(&made(&f, &[]), "mount_empty").is_empty());
        // Of a btrfs it is said once.
        let mut f = with_srv("btrfs");
        below(&mut f, "srv", 0);
        let v = made(&f, &["vdb.use=yes"]);
        assert_eq!(points(&v, "mount_empty").len(), 1);
    }

    #[test]
    fn what_was_on_top_is_told_unless_it_was_excluded() {
        // autorewritten
        for (exclude, want) in [
            (
                "|/mnt/work",
                "during the backup /srv was /dev/vdc1 (xfs), so the backup has no files of it, \
                 and nothing shows whether there were any",
            ),
            (
                "|/srv",
                "it was mounted, but excluded when the backup was made, and nothing shows \
                 whether there were any",
            ),
        ] {
            let mut f = with_srv("ext4");
            below(&mut f, "srv", 0);
            mount(&mut f, "/dev/vdb1 /srv ext4 rw");
            mount(&mut f, "/dev/vdc1 /srv xfs rw");
            f.exclude = Some(exclude.into());
            let v = made(&f, &["vdb.use=yes"]);
            assert_eq!(told(&v, "mount_empty", "why"), want);
        }
    }

    #[test]
    fn a_partition_of_another_system_is_made_empty() {
        // autorewritten
        let point = |paths: &str, what: &str| {
            let why = "nothing of it is in the backup";
            let from = "left_out, record, mountlist.txt";
            [from, paths, what, why, IS_LOST, ""].map(String::from)
        };
        let mut f = ubuefi();
        let more = [
            "1 2048 1562624 EFI System",
            "2 1564672 31987712 Linux filesystem",
            "3 33552384 34 Microsoft reserved",
        ];
        vda(&mut f).parts = disk("/dev/vda", 0, TableKind::Gpt, "", &more).parts;
        // Reserved is empty by right.
        assert_eq!(open(&made(&f, &[])), ["efi_entry", "ext_features"]);
        vda(&mut f).parts[2].kind = PartKind::Gpt("Microsoft basic data".into());
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["efi_entry", "empty_partition", "ext_features"]);
        assert!(content(&v, 2).is_null());
        let paths = format!("{VDA}/2/content");
        let want = point(&paths, "vda3 is made, but stays empty");
        assert_eq!(points(&v, "empty_partition"), [want]);

        // With a type that can't be made, and no files, too.
        let mut f = with_srv("ntfs3");
        here(&mut f.fdisk)[1]
            .parts
            .extend(disk("/dev/vdb", 0, TableKind::Dos, "", &["2 4194304 2048 7"]).parts);
        below(&mut f, "srv", 0);
        let v = made(&f, &["vdb.use=yes"]);
        let paths = format!("{SRV} /storage/disks/1/partitions/1/content");
        let want = point(&paths, "vdb1 (ntfs3), vdb2 is made, but stays empty");
        assert_eq!(points(&v, "empty_partition"), [want]);
        below(&mut f, "srv", 1);
        refused(&f, &[], "fs_unsupported", "ntfs3");

        // A volume that no record mounts, and one that the first of its rows has a type for.
        let mut f = rlvm();
        data_group(&mut f, "data", &["one", "two"]);
        row(&mut f, "/dev/mapper/data-two /srv ntfs3 lvm");
        row(&mut f, "/dev/mapper/data-two /old reiserfs lvm");
        let v = made(&f, &["vdb.use=yes"]);
        let paths = ["one", "two"].map(|lv| volume_of(&v, lv).1).join(" ");
        let want = point(
            &paths,
            "data/one, data/two (ntfs3) is made, but stays empty",
        );
        assert_eq!(points(&v, "empty_lv"), [want]);
        // The partitions come first.
        let more = ["4 33552384 34 Microsoft basic data"];
        let more = disk("/dev/vda", 0, TableKind::Gpt, "", &more).parts;
        vda(&mut f).parts.extend(more);
        let v = made(&f, &["vdb.use=yes"]);
        let all = v.arr_at(&["mondo", "open"]).iter();
        let codes = all.filter_map(|o| o.get_str("code"));
        let codes: Vec<&str> = codes.filter(|c| c.starts_with("empty_")).collect();
        assert_eq!(codes, ["empty_partition", "empty_lv"]);
    }

    #[test]
    fn what_is_open_comes_in_the_order_in_which_it_is_found() {
        // autorewritten
        let mut f = and_srv(with_esp(260 << 10, 1000), "ext4");
        below(&mut f, "srv", 0);
        let mut parts = vec!["1 2048 2097152 Linux filesystem".to_string()];
        for (n, kind) in (2..).zip(["nilfs2", "f2fs", "btrfs", "xfs"]) {
            row(
                &mut f,
                &format!("/dev/vdb{n} /{kind} {kind} 1048576 {kind}"),
            );
            line(&mut f, &format!("LABEL={kind} /{kind} {kind} defaults"));
            below(&mut f, kind, 1);
            let start = 2048 + (n - 1) * 2_097_152;
            parts.push(format!("{n} {start} 2097152 Linux filesystem"));
        }
        parts.push("6 10487808 2048 Microsoft basic data".into());
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let id = "aaaaaaaa-1ce1-4f69-b7fd-dc78158014ff";
        let vdb = &mut here(&mut f.fdisk)[1];
        *vdb = disk("/dev/vdb", vdb.bytes, TableKind::Gpt, id, &parts);
        let root = df_at(&mut f, "/");
        (root.used, root.available) = (root.used + 1, root.available / 2);
        let v = made(&in_sectors_of(f, 0, 4096), &["vdb.use=yes"]);
        let want = [
            "fs_uuid",
            "much_kept",
            "ext_features",
            "ext_inodes",
            "xfs_features",
            "fat_bits",
            "btrfs_features",
            "f2fs_features",
            "nilfs2_features",
            "sector_size",
            "mount_empty",
            "empty_partition",
        ];
        let all = v.arr_at(&["mondo", "open"]).iter();
        let mut all: Vec<&str> = all.filter_map(|o| o.get_str("code")).collect();
        all.retain(|c| want.contains(c));
        assert_eq!(all, want);
    }

    #[test]
    fn a_source_that_cannot_be_read_is_told_of() {
        let mut f = deb();
        f.df = Found::Bad(Bad::Unreadable {
            what: "df".into(),
            why: "cut off".into(),
        });
        let v = made(&f, &[]);
        let text = noted(&v, "not_read")[0];
        assert!(text.contains("the log's df (cut off)"), "{text}");
    }
}
