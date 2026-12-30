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
    use super::super::fdisk::TableKind;
    use super::super::mountlist::RowSize;
    use super::super::testing::*;
    use super::super::{Bad, Found};
    use super::*;
    use crate::json::Value;

    fn content(f: &Facts, disk: usize, part: usize) -> Value {
        let v = made(f, &[]);
        at(
            &v,
            &format!("/storage/disks/{disk}/partitions/{part}/content"),
        )
        .clone()
    }

    #[test]
    fn the_sources_own_counts() {
        let boot = content(&deb(), 0, 0);
        assert_eq!(boot.get_u64("inodes"), Some(62464));
        assert_eq!(boot.get_u64("free_blocks"), Some(217_823));
        assert_eq!(boot.get_u64("reserved_blocks"), Some(12492));
        let root = content(&deb(), 0, 2);
        assert_eq!(root.get_u64("reserved_blocks"), Some(172_198));
        assert_eq!(
            content(&ubuefi(), 0, 1).get_u64("reserved_blocks"),
            Some(199_923)
        );
        let esp = content(&ubuefi(), 0, 0);
        assert_eq!(esp.get_u64("fat_bits"), Some(32));
        assert_eq!(esp.get_u64("sectors_per_cluster"), Some(8));
        let xfs = content(&rlvm(), 0, 1);
        assert_eq!(xfs.get_u64("blocks"), Some(262_144));
        assert_eq!(xfs.get_u64("free_blocks"), Some(135_250));
        assert_eq!(xfs.arr_at(&["features"]).len(), 12);
    }

    #[test]
    fn the_ext_features_are_holts_in_holts_order() {
        let c = content(&deb(), 0, 2);
        let list: Vec<&str> = c
            .arr_at(&["features"])
            .iter()
            .filter_map(|f| f.as_str())
            .collect();
        assert_eq!(list, EXT4_BASE);
        // The same without the file, but from another source.
        let mut f = deb();
        f.mke2fs = Found::Absent;
        let v = made(&f, &[]);
        let path = "/storage/disks/0/partitions/2/content/features";
        assert_eq!(at(&v, path).as_array().unwrap().len(), 14);
        assert_eq!(from(&v, path), "default");
        assert_eq!(from(&made(&deb(), &[]), path), "file");
    }

    #[test]
    fn features_that_grub_or_an_old_kernel_cannot_read_go() {
        let more = |f: &mut Facts| {
            let types = &mut here(&mut f.mke2fs).types;
            let ext4 = types.get_mut("ext4").unwrap().get_mut("features").unwrap();
            ext4.push_str(",metadata_csum_seed,orphan_file,verity");
        };
        let list = |v: &Value, part: usize| {
            let c = at(
                v,
                &format!("/storage/disks/0/partitions/{part}/content/features"),
            );
            c.compact()
        };
        let mut f = deb();
        more(&mut f);
        let v = made(&f, &[]);
        assert!(!list(&v, 0).contains("metadata_csum_seed"));
        // GRUB doesn't read / where /boot is a file system of its own.
        assert!(list(&v, 2).contains("metadata_csum_seed"));
        assert!(list(&v, 2).contains("orphan_file") && !list(&v, 2).contains("verity"));
        assert!(notes(&v).contains(&"feature_dropped"));

        if let Found::Here(c) = &mut f.config {
            c.loader_version = Some("grub-install (GRUB) 2.12-9".into());
        }
        assert!(list(&made(&f, &[]), 0).contains("metadata_csum_seed"));
        keep(
            &mut f,
            "boot/vmlinuz-5.10.0-1-amd64 usr/lib/modules/5.10.0-1-amd64",
        );
        assert!(!list(&made(&f, &[]), 2).contains("orphan_file"));

        // One that takes away what an ext4 can't do without isn't believed.
        let mut f = deb();
        let types = &mut here(&mut f.mke2fs).types;
        types.insert(
            "ext4".into(),
            [("features".into(), "^extent".into())].into(),
        );
        let v = made(&f, &[]);
        assert!(list(&v, 2).contains("extent"));
        assert_eq!(
            from(&v, "/storage/disks/0/partitions/2/content/features"),
            "default"
        );
    }

    #[test]
    fn a_small_file_system_has_its_own_defaults() {
        let conf = deb();
        let conf = conf.mke2fs.here();
        assert_eq!(defaults(conf, "ext4", 511 * MIB, 512).block_size, 1024);
        assert_eq!(defaults(conf, "ext4", 512 * MIB, 512).block_size, 4096);
        assert_eq!(defaults(conf, "ext4", 2 * MIB, 512).block_size, 1024);
        let ubuntu = ubuefi();
        assert_eq!(
            defaults(ubuntu.mke2fs.here(), "ext4", 300 * MIB, 512).block_size,
            4096
        );
        for (kind, n) in [("ext2", 6), ("ext3", 7), ("ext4", 14)] {
            assert_eq!(
                defaults(conf, kind, 1 << 30, 512).features.len(),
                n,
                "{kind}"
            );
            assert_eq!(
                defaults(None, kind, 1 << 30, 512).features.len(),
                n,
                "{kind}"
            );
        }
    }

    /// `df`'s numbers are whole blocks: debian13-old's `/boot`.
    #[test]
    fn df_shows_that_blocks_were_smaller() {
        let numbers = |total, used, available| {
            let mut f = deb();
            let rows = here(&mut f.df);
            let row = rows.iter_mut().find(|r| r.target == "/boot").unwrap();
            (row.total, row.used, row.available) = (total, used, available);
            let v = made(&f, &[]);
            let c = at(&v, "/storage/disks/0/partitions/0/content").clone();
            let of = from(&v, "/storage/disks/0/partitions/0/content/block_size");
            (
                c,
                of.to_string(),
                told(&v, "ext_features", "what").to_string(),
                v,
            )
        };
        let size = 1_023_410_176;
        // Two odd ones prove it: only 1024 is possible then.
        for (total, used, available) in [
            (964_715, 110_368, 803_051),
            (964_715, 110_367, 803_052),
            (964_716, 110_367, 803_051),
        ] {
            let (c, of, text, _) = numbers(total, used, available);
            assert_eq!(c.get_u64("block_size"), Some(1024));
            assert_eq!(c.get_u64("blocks"), Some(size / 1024));
            assert_eq!(c.get_u64("free_blocks"), Some(total - used));
            let kept = total - used - available - 4096;
            assert_eq!(c.get_u64("reserved_blocks"), Some(kept));
            assert_eq!(of, "log");
            let own = "ext4 on vda1: inode size 256, features ";
            assert!(text.starts_with(own), "{text}");
            assert!(text.contains("ext4 on vda3: block size 4096, inode size 256"));
        }
        // One alone can be a wrong digit in a damaged log.
        for (total, used, available) in [
            (964_715, 110_368, 803_052),
            (964_716, 110_367, 803_052),
            (964_716, 110_368, 803_051),
        ] {
            let (c, of, text, v) = numbers(total, used, available);
            assert_eq!(c.get_u64("block_size"), Some(1024));
            assert_ne!(of, "log");
            let own = "ext4 on vda1: block size 1024, inode size 256, features ";
            assert!(text.starts_with(own), "{text}");
            let why = told(&v, "ext_features", "why");
            let hint = "hint at smaller blocks than usual on vda1, but don't prove them.  Nor";
            assert!(why.contains(hint), "{why}");
        }
        // More than the device has: nothing of the row is used, odd or not.
        let kib = size / 1024;
        for (total, used) in [(kib, true), (kib + 1, false)] {
            let (c, _, _, v) = numbers(total, 110_367, total - 110_367 - 60_000);
            assert_eq!(c.get_u64("free_blocks").is_some(), used);
            assert_eq!(open(&v).contains(&"not_known"), !used);
        }
        // 2048 is possible too, but mke2fs never takes that by itself.
        let (c, of, text, _) = numbers(964_718, 110_368, 803_052);
        assert_eq!(c.get_u64("block_size"), Some(1024));
        assert_ne!(of, "log");
        assert!(
            text.starts_with("ext4 on vda1: block size 1024, "),
            "{text}"
        );
        // Nothing against 4096: as before, and what goes by it is said.
        let (c, of, text, v) = numbers(964_716, 110_368, 803_052);
        assert_eq!(c.get_u64("block_size"), Some(4096));
        assert_ne!(of, "log");
        assert!(text.starts_with("ext4 on vda1, vda3: block size 4096, "));
        assert!(told(&v, "ext_features", "risk").contains(GO_BY_BLOCKS));
        // More than the device has: `df`'s numbers aren't gone by.
        let (c, _, _, v) = numbers(1_964_716, 110_368, 803_052);
        assert!(c.get_u64("free_blocks").is_none() && c.get_u64("reserved_blocks").is_none());
        assert!(open(&v).contains(&"not_known"));
        let (c, _, _, _) = numbers(size / 1024, 110_368, 803_052);
        assert!(c.get_u64("free_blocks").is_some());
        // No numbers show nothing.
        let mut f = deb();
        f.df = Found::Absent;
        let c = content(&f, 0, 0);
        assert_eq!(c.get_u64("block_size"), Some(4096));
        assert_eq!(numbers(0, 0, 0).0.get_u64("block_size"), Some(4096));
        // Sure of every one: nothing goes by a guess.
        let mut f = deb();
        for r in here(&mut f.df) {
            (r.total, r.used) = (r.total | 1, r.used | 1);
        }
        let v = made(&f, &[]);
        assert!(!told(&v, "ext_features", "what").contains("block size"));
        assert_eq!(told(&v, "ext_features", "risk"), CANT_READ);
    }

    #[test]
    fn an_xfs_with_smaller_blocks_is_made_so() {
        let mut f = rlvm();
        let row = here(&mut f.df).iter_mut().find(|r| r.target == "/boot");
        let row = row.unwrap();
        (row.total, row.used, row.available) = (1_013_758, 442_040, 571_718);
        let v = made(&f, &[]);
        let c = at(&v, "/storage/disks/0/partitions/1/content");
        assert_eq!(c.get_u64("block_size"), Some(2048));
        assert_eq!(c.get_u64("blocks"), Some(524_288));
        assert_eq!(c.get_u64("free_blocks"), Some(571_718 / 2));
        let text = told(&v, "xfs_features", "what");
        let own =
            "XFS on vda2: block size 2048; on rl_rocky10-lvm/root: block size 4096, features ";
        assert!(text.starts_with(own), "{text}");
    }

    #[test]
    fn without_df_nothing_is_said_of_what_was_used() {
        let mut f = deb();
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "ext_inodes", "not_known"]);
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let o = all
            .find(|o| o.get_str("code") == Some("ext_inodes"))
            .unwrap();
        let what = "the number of inodes on vda1, vda3 is left to mkfs";
        assert_eq!(o.get_str("what"), Some(what));
        let c = at(&v, "/storage/disks/0/partitions/2/content");
        for key in ["inodes", "free_blocks", "reserved_blocks"] {
            assert!(c.get(key).is_none(), "{key}");
        }
        // A count that no such file system can have.
        let mut f = deb();
        here(&mut f.df_inodes)[0].all = 900_000_000;
        assert_eq!(open(&made(&f, &[])), ["ext_features", "ext_inodes"]);
        // Full: the reserve may be in use.
        let mut f = deb();
        here(&mut f.df)[0].available = 0;
        assert!(content(&f, 0, 2).get("reserved_blocks").is_none());
    }

    #[test]
    fn fat_is_told_from_dfs_total() {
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
        }
        assert_eq!(fat_bits(1_562_624, 1_562_624 * 512), None);
        assert_eq!(fat_bits(1_562_624, 0), None);
        assert_eq!(fat_bits(0, 0), None);
    }

    #[test]
    fn fat32_with_few_clusters_is_made_as_it_was() {
        // `mkfs.fat -F 32 -s 16` on 200 MiB: nearly the total of a FAT16.
        let mut f = ubuefi();
        let p = &mut vda(&mut f).parts[0];
        p.sectors = 409_600;
        here(&mut f.mountlist)[1].size = RowSize::Kib(204_800);
        here(&mut f.partitions)[1].1 = 204_800;
        let df = here(&mut f.df);
        (df[1].total, df[1].used, df[1].available) = (204_576, 6000, 198_576);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        let c = at(&v, "/storage/disks/0/partitions/0/content");
        assert_eq!(c.get_u64("fat_bits"), Some(32));
        assert_eq!(c.get_u64("sectors_per_cluster"), Some(16));
        // Near a total that can be isn't enough.
        here(&mut f.df)[1].total -= 1;
        assert_eq!(
            open(&made(&f, &[])),
            ["efi_entry", "ext_features", "fat_bits", "not_known"]
        );
    }

    #[test]
    fn what_fat_it_was_cannot_always_be_told() {
        // What can't be told is a guess on an ESP.
        let mut f = ubuefi();
        here(&mut f.df)[1].total = 1000;
        assert_eq!(
            open(&made(&f, &[])),
            ["efi_entry", "ext_features", "fat_bits", "not_known"]
        );
        assert!(content(&f, 0, 0).get("sectors_per_cluster").is_none());
    }

    #[test]
    fn labels_and_uuids_come_from_whoever_names_them() {
        let mut f = deb();
        here(&mut f.fstab)[1].spec = "LABEL=\"boot\"".into();
        here(&mut f.mountlist)[1].id = Some("boot".into());
        let v = made(&f, &[]);
        let c = at(&v, "/storage/disks/0/partitions/0/content");
        assert_eq!(c.get_str("label"), Some("boot"));
        // The mountlist has only the label; grub.cfg the UUID.
        assert_eq!(c.get_str("uuid"), Some(BOOT));
        assert_eq!(
            from(&v, "/storage/disks/0/partitions/0/content/uuid"),
            "file"
        );
        assert_eq!(
            at(&v, "/storage/fstab/1/resolves_to").as_str(),
            Some("vda1")
        );

        // `/` by its label in fstab, by its UUID in the command line.
        let mut f = deb();
        here(&mut f.fstab)[0].spec = "LABEL=root".into();
        here(&mut f.mountlist)[0].id = Some("root".into());
        assert_eq!(content(&f, 0, 2).get_str("uuid"), Some(ROOT));

        // What fstab has at /boot isn't the root's, though GRUB looks for it
        // and the mountlist has no /boot.
        let mut f = rlvm();
        let fstab = here(&mut f.fstab);
        assert_eq!(
            (fstab[0].file.as_str(), fstab[1].file.as_str()),
            ("/", "/boot")
        );
        fstab[0].spec = "/dev/mapper/rl_rocky10--lvm-root".into();
        let rows = here(&mut f.mountlist);
        rows.retain(|r| r.mount != "/boot");
        rows.iter_mut().find(|r| r.mount == "/").unwrap().id = None;
        refused(
            &f,
            &[],
            "needs_uuid",
            "the UUID of rl_rocky10-lvm/root isn't recorded",
        );

        // fstab alone.
        let mut f = deb();
        here(&mut f.mountlist)[0].id = None;
        let v = made(&f, &[]);
        assert_eq!(
            from(&v, "/storage/disks/0/partitions/2/content/uuid"),
            "file"
        );

        here(&mut f.fstab)[0].spec = "LABEL=a-label-of-seventeen".into();
        refused(&f, &[], "not_understood", "a label of");
    }

    /// Both know nothing but the label of /srv.
    fn labelled() -> Facts {
        let mut f = deb();
        row(&mut f, "/dev/vdb1 /srv ext4 1048576 data");
        line(&mut f, "LABEL=data /srv ext4 defaults 2");
        below(&mut f, "srv", 3);
        here(&mut f.fdisk)[1] = disk(
            "/dev/vdb",
            12_884_901_888,
            TableKind::Dos,
            "11223344",
            &["1 2048 2097152 83"],
        );
        f
    }

    #[test]
    fn a_uuid_nobody_has_is_new_and_one_somebody_misses_is_asked_for() {
        let f = labelled();
        let v = made(&f, &[]);
        let want = ["ext_features", "ext_inodes", "fs_uuid", "not_known"];
        assert_eq!(open(&v), want);
        let c = at(&v, "/storage/disks/1/partitions/0/content").clone();
        assert!(fs_uuid("ext4", c.get_str("uuid").unwrap()).is_some());

        let mut f = labelled();
        let lost = "99999999-2222-3333-4444-555555555555";
        line(&mut f, &format!("UUID={lost} /mnt/usb ext4 noauto"));
        refused(&f, &[], "needs_uuid", &format!("--set vdb1.fs-uuid={lost}"));
        let other = "99999999-2222-3333-4444-555555555556";
        let v = made(&f, &[&format!("vdb1.fs-uuid={other}")]);
        assert_eq!(open(&v), ["ext_features", "ext_inodes", "not_known"]);
    }

    /// / with /boot in it, on a volume that fstab and the kernel's command line
    /// have by its name: only GRUB's files look for its UUID.
    #[test]
    fn grub_looks_for_another_uuid_than_the_mountlist_has() {
        let mut f = rlvm();
        let root = here(&mut f.mountlist).iter().position(|r| r.mount == "/");
        let boot = here(&mut f.mountlist)
            .iter()
            .position(|r| r.mount == "/boot");
        here(&mut f.mountlist).remove(boot.unwrap());
        here(&mut f.fstab).retain(|l| l.file != "/boot");
        here(&mut f.mounts).retain(|m| m.target != "/boot");
        let fstab = here(&mut f.fstab);
        fstab.iter_mut().find(|l| l.file == "/").unwrap().spec =
            "/dev/mapper/rl_rocky10--lvm-root".into();
        let grub = |f: &mut Facts, uuid: &str| {
            for g in f.grub_cfg.values_mut() {
                here(g).fs_uuids = BTreeSet::from([uuid.to_string()]);
            }
        };
        grub(&mut f, XROOT);
        let sound = made(&f, &[]);
        assert!(!all_open(&sound).contains(&"fs_uuid"));
        // The same of a machine whose GRUB nothing is known of.
        let mut none = f.clone();
        none.grub_cfg.clear();
        assert!(!all_open(&made(&none, &[])).contains(&"fs_uuid"));

        let other = XROOT.replace(&XROOT[..2], "00");
        let root = root.unwrap() - usize::from(boot < root);
        here(&mut f.mountlist)[root].id = Some(other.clone());
        let v = made(&f, &[]);
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let o = all.find(|o| o.get_str("code") == Some("fs_uuid")).unwrap();
        assert!(o.get_str("what").unwrap().contains(&other));
        assert!(o.get_str("why").unwrap().contains(XROOT));
        let change = o.arr_at(&["change"])[0].as_str().unwrap().to_string();
        let fixed = made(&f, &[&change]);
        assert!(!all_open(&fixed).contains(&"fs_uuid"));
        assert!(fixed.compact().contains(XROOT));
    }

    #[test]
    fn answers_for_a_uuid_have_the_form_of_their_type() {
        let f = ubuefi();
        refused(
            &f,
            &["vda1.fs-uuid=29c1c826-d4e3-460d-bc21-c0c1df419ae1"],
            "usage",
            "of a vfat",
        );
        refused(&f, &["vda2.fs-uuid=DF75-11F7"], "usage", "of a ext4");
        // fstab names the old one, so this can't be right.
        refused(&f, &["vda1.fs-uuid=1111-2222"], "reference", "/boot/efi");
        let v = made(&f, &["vda1.fs-uuid=df75-11f7"]);
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        let lv = format!("rl_rocky10-lvm/root.fs-uuid={XROOT}");
        assert_eq!(open(&made(&rlvm(), &[&lv])), ["xfs_features"]);
    }

    #[test]
    fn records_that_disagree_are_refused() {
        type Change = fn(&mut Facts);
        let cases: Vec<(Change, &str)> = vec![
            (
                |f| here(&mut f.mountlist)[1].id = Some(BOOT.replace('7', "8")),
                "--set vda1.fs-uuid=",
            ),
            (
                |f| here(&mut f.mounts)[1].fstype = "xfs".into(),
                "the file system of vda1 is ext4 by mountlist.txt, but xfs by mount",
            ),
            (
                |f| here(&mut f.fstab)[1].fstype = "xfs".into(),
                "the file system at /boot is ext4 by mountlist.txt, but xfs by /etc/fstab",
            ),
            (
                |f| {
                    here(&mut f.mountlist)[1].id = Some(ROOT.into());
                    here(&mut f.fstab)[1].spec = "/dev/vda1".into();
                },
                "have the same UUID",
            ),
        ];
        for (change, text) in cases {
            let mut f = deb();
            change(&mut f);
            refused(&f, &[], "records_disagree", text);
        }
    }

    #[test]
    fn xfs_has_its_limits() {
        let mut f = labelled();
        here(&mut f.mountlist)[3].format = "xfs".into();
        here(&mut f.fstab)[5].fstype = "xfs".into();
        assert!(open(&made(&f, &[])).contains(&"xfs_features"));
        here(&mut f.fdisk)[1].parts[0].sectors = 32767;
        here(&mut f.mountlist)[3].size = RowSize::Kib(16383);
        refused(&f, &[], "fs_small", "xfs on 16383 KiB");
        here(&mut f.fdisk)[1].parts[0].sectors = 2_097_152;
        here(&mut f.mountlist)[3].size = RowSize::Kib(1_048_576);
        keep(&mut f, "boot/vmlinuz-4.9.0-1 lib/modules/4.9.0-1");
        refused(&f, &[], "kernel_old", "4.9");
    }

    #[test]
    fn a_partition_of_another_system_is_made_empty() {
        let mut f = ubuefi();
        vda(&mut f).parts = disk(
            "/dev/vda",
            0,
            TableKind::Gpt,
            "",
            &[
                "1 2048 1562624 EFI System",
                "2 1564672 31987712 Linux filesystem",
                "3 33552384 34 Microsoft reserved",
            ],
        )
        .parts;
        // Reserved is empty by right.
        assert_eq!(open(&made(&f, &[])), ["efi_entry", "ext_features"]);
        vda(&mut f).parts[2].kind =
            super::super::fdisk::PartKind::Gpt("Microsoft basic data".into());
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["efi_entry", "empty_partition", "ext_features"]);
        assert!(at(&v, "/storage/disks/0/partitions/2/content").is_null());
        // With a type that can't be made, and no files, too.
        let mut f = labelled();
        below(&mut f, "srv", 0);
        here(&mut f.mountlist)[3].format = "ntfs3".into();
        here(&mut f.fstab)[5].fstype = "ntfs3".into();
        let v = made(&f, &["vdb.use=yes"]);
        assert!(open(&v).contains(&"empty_partition"));
        below(&mut f, "srv", 1);
        refused(&f, &[], "fs_unsupported", "ntfs3");
    }

    /// `rlvm` with `/var` and `/var/log`, whose volume's name has the other's
    /// in it: Mindi's `grep -w` gives both the first line of fstab.
    fn two_vars() -> Facts {
        let mut f = rlvm();
        let old = group(&mut f).arr_at(&["logical_volumes"])[1].clone();
        let lvs = [
            (
                "root",
                "c5h20L-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q",
                410,
                2000u64,
            ),
            ("var", "aaaaaa-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q", 2410, 700),
            (
                "var-log",
                "bbbbbb-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q",
                3110,
                700,
            ),
        ];
        let all = group(&mut f).at_mut(&["logical_volumes"]).unwrap();
        let all = all.as_array_mut().unwrap();
        all.truncate(1);
        for (name, id, first, count) in lvs {
            let mut lv = old.clone();
            lv.put("name", name);
            lv.put("id", id);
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
            here(&mut f.lvm_commands)
                .volumes
                .push(volume(&lv.replace("--", "-")));
        }
        line(
            &mut f,
            &format!("{} /var/log xfs defaults 0", dev("var--log")),
        );
        line(&mut f, &format!("{} /var xfs defaults 0", dev("var")));
        mount(&mut f, &format!("{} /var xfs rw", dev("var")));
        mount(&mut f, &format!("{} /var/log xfs rw", dev("var--log")));
        below(&mut f, "var", 50);
        below(&mut f, "var/log", 5);
        here(&mut f.fdisk).truncate(1);
        f.partitions = Found::Absent;
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
        f
    }

    #[test]
    fn a_mount_point_that_mindi_took_from_another_line_is_put_right() {
        // What fstab mounts where, and which free blocks are whose.
        let volume_of = |v: &Value, file: &str| {
            let mut lines = v.arr_at(&["storage", "fstab"]).iter();
            let line = lines.find(|l| l.get_str("file") == Some(file)).unwrap();
            let name = line.get_str("resolves_to").unwrap();
            let mut all = v.arr_at(&["storage", "dm_devices"]).iter();
            let d = all.find(|d| d.get_str("name") == Some(name)).unwrap();
            d.str_at(&["dm", "lv"]).unwrap().to_string()
        };
        let mut f = two_vars();
        for log in [true, false] {
            if !log {
                // Then fstab alone says it.
                f.mounts = Found::Absent;
            }
            let v = made(&f, &[]);
            assert_eq!(volume_of(&v, "/var"), "var");
            assert_eq!(volume_of(&v, "/var/log"), "var-log");
            let all = v.arr_at(&["mondo", "notes"]).iter();
            let mut all = all.filter(|n| n.get_str("code") == Some("mount_point"));
            let text = all.next().and_then(|n| n.get_str("text")).unwrap();
            let want = "/var/log for rl_rocky10-lvm/var, which was at /var:";
            assert!(text.contains(want) && all.next().is_none(), "{text}");
        }
        // With the line of a swap called `var-swap` before it.
        for (mount, format) in [("none", "xfs"), ("swap", "swap")] {
            let mut f = two_vars();
            let rows = here(&mut f.mountlist).iter_mut();
            let mut rows = rows.filter(|r| r.device.ends_with("-var"));
            let row = rows.next().unwrap();
            (row.mount, row.format) = (mount.into(), format.into());
            let v = made(&f, &[]);
            assert_eq!(volume_of(&v, "/var"), "var");
            assert!(notes(&v).contains(&"mount_point"), "{mount}");
        }
        // One that is right gives no note.
        assert!(!notes(&made(&rlvm(), &[])).contains(&"mount_point"));
    }

    #[test]
    fn the_name_of_a_partition_is_no_uuid() {
        // Mindi puts the value of `PARTUUID=` where the UUID should be, as it
        // is written in fstab.
        let part = "0E2EB5C8-0D05-4A6E-9D7B-000000000002";
        let mut f = ubuefi();
        here(&mut f.fstab)[0].spec = format!("PARTUUID={part}");
        here(&mut f.mountlist)[0].id = Some(part.to_lowercase());
        let s = made(&f, &[]);
        let c = at(&s, "/storage/disks/0/partitions/1");
        assert_eq!(c.get_str("uuid"), Some(part.to_lowercase().as_str()));
        // GRUB's own file has the file system's.
        assert_eq!(c.str_at(&["content", "uuid"]), Some(UROOT));

        let mut f = ubuefi();
        here(&mut f.fstab)[0].spec = "PARTLABEL=Root".into();
        here(&mut f.mountlist)[0].id = Some("Root".into());
        let c = made(&f, &[]);
        let c = at(&c, "/storage/disks/0/partitions/1");
        assert_eq!(c.get_str("partlabel"), Some("Root"));
        assert_eq!(c.str_at(&["content", "uuid"]), Some(UROOT));
        assert_eq!(c.str_at(&["content", "label"]), None);
    }

    #[test]
    fn a_device_mounted_twice_has_the_place_of_the_system() {
        // The snap, a bind mount or a second place comes first in both.
        let mut f = deb();
        let id = here(&mut f.mountlist)[1].id.clone().unwrap();
        row(&mut f, &format!("/dev/vda1 /mnt/x ext4 999424 {id}"));
        here(&mut f.mountlist).rotate_right(1);
        mount(&mut f, "/dev/vda1 /mnt/x ext4 rw");
        here(&mut f.mounts).rotate_right(1);
        let v = made(&f, &[]);
        let c = at(&v, "/storage/disks/0/partitions/0/content");
        // It has the files of the system, and so must come back.
        assert_eq!(c.get_str("type"), Some("ext4"));
        assert!(c.get_u64("free_blocks").is_some());
        // `df` has the device under one of its places only.
        here(&mut f.df)[1].target = "/mnt/x".into();
        let v = made(&f, &[]);
        let same = at(&v, "/storage/disks/0/partitions/0/content/free_blocks");
        assert_eq!(same.as_u64(), c.get_u64("free_blocks"));
        assert!(same.as_u64().is_some());
    }

    /// A wrong digit in `df` can give root nearly half of a file system.
    #[test]
    fn much_that_is_kept_for_root_is_told_of() {
        fn told_of(v: &Value) -> [String; 3] {
            ["what", "why", "risk"].map(|k| told(v, "much_kept", k).to_string())
        }
        let with = |available: u64| {
            let mut f = deb();
            let row = here(&mut f.df).iter_mut().find(|r| r.target == "/boot");
            row.unwrap().available = available;
            let v = made(&f, &[]);
            let kept = at(&v, "/storage/disks/0/partitions/0/content/reserved_blocks").as_u64();
            let told = open(&v).contains(&"much_kept");
            (kept.unwrap(), told.then(|| told_of(&v)))
        };
        assert_eq!(with(804_940), (12_492, None));
        let (kept, said) = with(480_000);
        assert_eq!(kept, 93_727);
        let [what, why, _] = said.unwrap();
        assert_eq!(
            what,
            "93727 of the 249856 blocks on vda1 are kept for root, 37 %"
        );
        assert!(
            why.starts_with("`df` in Mondo's log says so.  mke2fs keeps 5 %"),
            "{why}"
        );
        // Just a tenth is a choice like others.
        let (kept, said) = with(964_900 - 93_608 - 4 * (24_985 + 4096));
        assert_eq!((kept, said), (24_985, None));
        assert!(with(964_900 - 93_608 - 4 * (24_986 + 4096)).1.is_some());
    }

    #[test]
    fn what_is_not_turned_on_is_said_with_its_place() {
        let mut f = deb();
        let Found::Here(conf) = &mut f.mke2fs else {
            panic!()
        };
        let ext4 = conf.types.get_mut("ext4").unwrap();
        let more = format!(
            "{},metadata_csum_seed,orphan_file,new_one",
            ext4["features"]
        );
        ext4.insert("features".into(), more);
        // Linux 6.1 has all that is known, but GRUB 2.06 can't read the seed.
        here(&mut f.config).loader_version = Some("grub-install (GRUB) 2.06-13".into());
        let v = made(&f, &[]);
        let all = v.arr_at(&["mondo", "notes"]).iter();
        let mut all = all.filter(|n| n.get_str("code") == Some("feature_dropped"));
        let text = all.next().unwrap().get_str("text").unwrap();
        let want = "not turned on, though /etc/mke2fs.conf has it: metadata_csum_seed on vda1; \
                    new_one on vda1, vda3";
        assert_eq!(text, want);
    }

    /// Settings that neither a record nor the layout has: `judge::ORDINARY`.
    #[test]
    fn that_other_settings_are_not_recorded_is_said() {
        for (f, code, words) in [
            (
                deb(),
                "ext_features",
                "what the kernel does after an error (`tune2fs -e`)",
            ),
            (
                rlvm(),
                "xfs_features",
                "how much room inodes may take (`imaxpct`)",
            ),
        ] {
            let v = made(&f, &[]);
            let why = told(&v, code, "why");
            assert!(
                why.contains(words) && why.ends_with("has the usual ones"),
                "{why}"
            );
        }
    }

    /// On sectors of 4096 bytes no block is smaller, so that `df` shows no other numbers.
    #[test]
    fn numbers_that_a_disk_with_large_sectors_cannot_have_are_told_of() {
        for (used, told_of) in [(93_608, false), (93_609, true), (93_610, true)] {
            for sector in [512, 4096] {
                let mut f = in_sectors_of(deb(), sector);
                let row = here(&mut f.df).iter_mut().find(|r| r.target == "/boot");
                row.unwrap().used = used;
                let v = made(&f, &[]);
                let is = open(&v).contains(&"sector_size");
                assert_eq!(is, told_of && sector == 4096, "{used} {sector}");
                if is {
                    let want = "`df` counts smaller blocks on vda1, and no file system on such a \
                                disk has any";
                    assert!(told(&v, "sector_size", "why").contains(want));
                }
            }
        }
    }

    /// F with a disk whose sectors have so many bytes.
    fn in_sectors_of(mut f: Facts, sector: u32) -> Facts {
        let by = u64::from(sector / 512);
        let d = vda(&mut f);
        d.sector_size = Some(sector);
        for p in &mut d.parts {
            (p.start, p.sectors) = (p.start / by, p.sectors / by);
        }
        f
    }

    #[test]
    fn blocks_and_lists_that_mke2fs_refuses() {
        // An LV has the sectors of the disk it is on.
        let mut conf = Mke2fs::default();
        conf.defaults.insert("blocksize".into(), "1024".into());
        for (sector, block) in [(512, 1024), (4096, 4096)] {
            let d = defaults(Some(&conf), "ext4", 1 << 30, sector);
            assert_eq!(d.block_size, block);
        }
        let of = |kind: &str, all: &str| {
            let mut c = Mke2fs::default();
            c.defaults.insert("base_features".into(), all.into());
            defaults(Some(&c), kind, 1 << 30, 512)
        };
        let list = |all: &str| of("ext4", all);
        let good = "has_journal,extent,sparse_super,filetype";
        assert!(list(good).from_file);
        for more in ["64bit", "metadata_csum", "resize_inode"] {
            assert!(list(&format!("{good},{more}")).from_file, "{more}");
        }
        for bad in [
            "has_journal,extent,filetype,resize_inode",
            "sparse_super,extent,filetype,orphan_file",
            "has_journal,sparse_super,filetype,64bit",
        ] {
            let d = list(bad);
            assert!(!d.from_file, "{bad}");
            assert_eq!(d.features, usual("ext4"));
        }
        // Cut off in its first word, which leaves nothing: ext2 has to have none.
        let d = of("ext2", "sp");
        assert_eq!((d.from_file, d.features), (false, usual("ext2")));
        for kind in ["ext2", "ext3", "ext4"] {
            assert!(sound(kind, &usual(kind)), "{kind}");
        }
        assert!(!sound("ext3", &usual("ext4")) && !sound("ext2", &usual("ext3")));
    }

    #[test]
    fn what_is_too_small_is_refused() {
        // vda2 is a swap of 1999872 KiB; `/proc/swaps` has it 4 less.
        let mut f = deb();
        vda(&mut f).parts[1].sectors = 78;
        f.partitions = Found::Absent;
        f.swaps = Found::Here(Vec::new());
        refused(&f, &[], "fs_small", "swap on 39 KiB");
        vda(&mut f).parts[1].sectors = 80;
        assert_eq!(open(&made(&f, &[])), ["ext_features", "not_known"]);
        let mut f = deb();
        vda(&mut f).parts[0].sectors = 254;
        here(&mut f.mountlist)[1].size = RowSize::Kib(127);
        f.partitions = Found::Absent;
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
        refused(&f, &[], "fs_small", "less than 128 KiB");
        let mut f = ubuefi();
        vda(&mut f).parts[0].sectors = 126;
        here(&mut f.mountlist)[1].size = RowSize::Kib(63);
        f.partitions = Found::Absent;
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
        refused(&f, &[], "fs_small", "vfat on 63 KiB");
    }

    #[test]
    fn a_label_that_mkfs_fat_refuses() {
        for bad in ["a.b", "a/b", " a", "a\u{e9}", "a+b", "[a]"] {
            let mut f = ubuefi();
            here(&mut f.mountlist)[1].id = Some(bad.into());
            let l = here(&mut f.fstab)
                .iter_mut()
                .find(|l| l.file == "/boot/efi");
            l.unwrap().spec = format!("LABEL={bad}");
            refused(&f, &[], "not_understood", "mkfs.fat");
        }
        for ok in ["EFI", "a b", "NO NAME", "x-y_z"] {
            assert!(fat_label(ok), "{ok}");
        }
    }

    #[test]
    fn a_smaller_device_has_none_of_the_old_counts() {
        // 1.8 GiB are in use.
        refused(
            &deb(),
            &["vda3.sectors=2097152"],
            "usage",
            "were in use there",
        );
        let v = made(&deb(), &["vda3.sectors=8388608"]);
        let c = at(&v, "/storage/disks/0/partitions/2/content");
        assert_eq!(c.get_u64("blocks"), Some(1 << 20));
        for key in ["free_blocks", "reserved_blocks"] {
            assert_eq!(c.get_u64(key), None, "{key}");
        }
    }

    #[test]
    fn an_extended_partition_has_no_file_system() {
        let mut f = deb();
        vda(&mut f).parts[1].kind = super::super::fdisk::PartKind::Mbr(5);
        refused(&f, &[], "records_disagree", "an extended partition");
    }

    #[test]
    fn auto_is_what_mount_says() {
        let mut f = deb();
        here(&mut f.mountlist)[0].format = "auto".into();
        here(&mut f.fstab)[0].fstype = "auto".into();
        assert_eq!(content(&f, 0, 2).get_str("type"), Some("ext4"));
        f.mounts = Found::Absent;
        refused(&f, &[], "fs_unsupported", "auto");
    }

    #[test]
    fn a_device_with_two_rows_is_mounted_where_mount_says() {
        let mut f = deb();
        row(&mut f, &format!("/dev/vda1 /mnt/old ext4 999424 {BOOT}"));
        line(&mut f, &format!("UUID={BOOT} /mnt/old ext4 noauto"));
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features"]);
        assert_eq!(
            at(&v, "/storage/fstab/1/resolves_to").as_str(),
            Some("vda1")
        );
        // Its counts are still found.
        let c = at(&v, "/storage/disks/0/partitions/0/content");
        assert_eq!(c.get_u64("reserved_blocks"), Some(12492));
    }

    #[test]
    fn a_source_that_cannot_be_read_is_told_of() {
        let mut f = deb();
        f.df = Found::Bad(Bad::Unreadable {
            what: "df".into(),
            why: "cut off".into(),
        });
        let v = made(&f, &[]);
        let all = v.arr_at(&["mondo", "notes"]);
        let note = all.iter().find(|n| n.get_str("code") == Some("not_read"));
        let text = note.unwrap().get_str("text").unwrap();
        assert!(text.contains("the log's df (cut off)"), "{text}");
    }
}
