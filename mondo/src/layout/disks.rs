//! Disks, tables and partitions, from the log: which disks are needed, which
//! are left out, which one BIOS boots from.

use super::fdisk::{self, Form, PartKind, TableKind};
use super::make::{Words, Work, guid, signature};
use super::mountlist::{MountRow, RowSize};
use super::parttypes::{self, TypeGuess};
use super::volumes::{Group, whole_disk};
use super::{
    Bad, Facts, Found, NotUnderstood, Whence, nolog, refs, refuse, show::size as short, signs,
};
use crate::entry::show;
use crate::report::Refusal;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
pub(super) const BIOS_BOOT: &str = "21686148-6449-6e6f-744e-656564454649";
pub(super) const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
pub(super) const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
pub(super) const LVM: &str = "e6d6d379-f507-44c2-a23c-238f2a3df928";
const PREP: &str = "9e1a2d38-c612-4316-aa26-8b49521e5a8b";
const MICROSOFT_RESERVED: &str = "e3c9e316-0b5c-4db8-817d-f92df00215ae";

const FDISK: &str = "fdisk in Mondo's log";

/// The room GRUB's core gets before a first partition at sector 63, the
/// least it is made for.
const CORE: u64 = 62 * 512;

#[derive(Debug, Clone)]
pub(super) struct Disk {
    /// `vda`.
    pub name: String,
    pub bytes: u64,
    /// Bytes in a logical sector; all below is counted in them.
    pub sector: u64,
    pub gpt: bool,
    pub id: String,
    pub model: Option<String>,
    pub parts: Vec<Part>,
    /// GRUB's boot code goes here.
    pub grub: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Part {
    pub name: String,
    pub number: u32,
    pub start: u64,
    pub sectors: u64,
    /// As the layout has it: a GUID, or `0x83`.
    pub kind: String,
    pub active: bool,
    /// The partition's own, where a `PARTUUID=` or `PARTLABEL=` gives it.
    pub uuid: Option<String>,
    pub label: Option<String>,
}

impl Disk {
    pub(super) fn sectors(&self) -> u64 {
        self.bytes / self.sector
    }

    /// Without it sfdisk refuses a partition that starts before 1 MiB.
    pub(super) fn first_usable(&self) -> Option<u64> {
        let usual = (1 << 20) / self.sector;
        let starts = self.parts.iter().map(|p| p.start);
        self.gpt.then(|| starts.fold(usual, u64::min))
    }

    /// The partition of the type BIOS boot that GRUB takes: the first.
    fn bios_boot(&self) -> Option<&Part> {
        self.parts.iter().find(|p| p.kind == BIOS_BOOT)
    }

    /// Why no such table can be: it is asked before the layout's own checks,
    /// since there it would be this program's fault.
    fn impossible(&self) -> Option<String> {
        let usable = self.usable();
        let mut parts = self.parts.iter();
        parts
            .find_map(|p| self.fault_of(p, &usable))
            .or_else(|| self.missing_logical())
            .or_else(|| self.beside_extended())
            .or_else(|| self.overlap())
    }

    /// The sectors that partitions can be in.
    fn usable(&self) -> std::ops::Range<u64> {
        let all = self.sectors();
        // GPT has a header and 128 entries at both ends, and an MBR before the
        // first of them.
        match (self.gpt, self.sector) {
            (false, _) => 1..all,
            (true, 4096) => 6..all.saturating_sub(5),
            (true, _) => 34..all.saturating_sub(33),
        }
    }

    /// What is wrong with the place, the number or the GUID of P, one of the
    /// partitions.
    fn fault_of(&self, p: &Part, usable: &std::ops::Range<u64>) -> Option<String> {
        // autorewritten
        let Some(end) = p.start.checked_add(p.sectors) else {
            return Some(format!("{} is too big for any disk", p.name));
        };
        let most = if self.gpt { 128 } else { 60 };
        let in_extended = || {
            let extended = self.parts.iter().find(|o| o.extended());
            extended.is_some_and(|o| p.start > o.start && end <= o.past_end())
        };
        // P itself is one of these.
        let same_guid = self.parts.iter().filter(|o| o.uuid == p.uuid);
        let same_number = self.parts.iter().filter(|o| o.number == p.number);
        let fault = if p.sectors == 0 || p.start < usable.start || end > usable.end {
            "isn't on the disk".into()
        } else if !self.gpt && end > u64::from(u32::MAX) {
            "is too far out for an MBR".into()
        } else if p.number == 0 || p.number > most {
            format!("has the number {}", p.number)
        } else if self.logical(p) && !in_extended() {
            "isn't in an extended partition".into()
        } else if p.uuid.is_some() && same_guid.count() > 1 {
            "isn't the only one with its GUID".into()
        } else if same_number.count() > 1 {
            "is there twice".into()
        } else {
            return None;
        };
        Some(format!("{} {fault}", p.name))
    }

    /// A gap in the numbers of the logical partitions: sfdisk numbers them
    /// itself, one after the other.
    fn missing_logical(&self) -> Option<String> {
        let logical = self.parts.iter().filter(|p| self.logical(p));
        let mut numbers: Vec<u32> = logical.map(|p| p.number).collect();
        numbers.sort_unstable();
        let (want, is) = (5..).zip(numbers).find(|(want, is)| want != is)?;
        let name = |n| part_name(&self.name, n);
        Some(format!("{} is there, but not {}", name(is), name(want)))
    }

    /// What can't be beside an extended partition: another such, or a primary
    /// one in the same place.
    fn beside_extended(&self) -> Option<String> {
        // autorewritten
        let mut all = self.parts.iter().filter(|p| p.extended());
        let extended = all.next()?;
        if all.next().is_some() {
            return Some("it has two extended partitions".into());
        }
        let (start, end) = (extended.start, extended.past_end());
        let primary = |p: &&Part| !self.logical(p) && !p.extended();
        let mut primary = self.parts.iter().filter(primary);
        let over = primary.find(|p| p.start < end && start < p.past_end())?;
        Some(format!("{} and {} overlap", over.name, extended.name))
    }

    /// Two partitions in one place, the extended one aside.
    fn overlap(&self) -> Option<String> {
        // autorewritten
        let mut spans: Vec<(u64, u64, &str)> = Vec::new();
        for p in &self.parts {
            if self.logical(p) {
                // The sector before it has its table.
                spans.push((p.start - 1, p.past_end(), &p.name));
            } else if !p.extended() {
                spans.push((p.start, p.past_end(), &p.name));
            }
        }
        spans.sort_unstable();
        let over = spans.windows(2).find(|w| w[1].0 < w[0].1)?;
        Some(format!("{} and {} overlap", over[0].2, over[1].2))
    }

    fn logical(&self, p: &Part) -> bool {
        !self.gpt && p.number > 4
    }
}

impl Part {
    /// The first sector behind it.
    fn past_end(&self) -> u64 {
        self.start + self.sectors
    }

    pub(super) fn extended(&self) -> bool {
        matches!(self.kind.as_str(), "0x05" | "0x0f" | "0x85")
    }

    /// It is made empty by right: nothing in it is a user's.
    pub(super) fn no_content(&self) -> bool {
        self.extended() || matches!(self.kind.as_str(), BIOS_BOOT | PREP | MICROSOFT_RESERVED)
    }
}

/// Disk and number of the partition NAME, as the kernel names them.  `None`:
/// it is a whole disk, or no disk's.
pub(super) fn split(name: &str) -> Option<(&str, u32)> {
    // autorewritten
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = name[base.len()..].parse().ok().filter(|n| *n > 0)?;
    if let Some(disk) = base.strip_suffix('p').filter(|d| ends_in_digit(d)) {
        return Some((disk, number));
    }
    // With these the number is the whole disk's.
    let whole = matches!(
        base,
        "mmcblk" | "loop" | "ram" | "md" | "sr" | "fd" | "zram" | "nbd" | "dm-" | "zd" | "pmem"
    );
    let plain = !base.is_empty() && base.bytes().all(|b| b.is_ascii_lowercase());
    (plain && !whole).then_some((base, number))
}

/// `split`'s other way.
pub(super) fn part_name(disk: &str, number: u32) -> String {
    let p = if ends_in_digit(disk) { "p" } else { "" };
    format!("{disk}{p}{number}")
}

/// Such a disk has a `p` between its name and a partition's number.
fn ends_in_digit(disk: &str) -> bool {
    disk.ends_with(|c: char| c.is_ascii_digit())
}

/// The disks with their tables, into WORK; those that aren't needed are left
/// out.
///
/// # Errors
///
/// A disk that is needed and can't be made as it was.
pub(super) fn plan(work: &mut Work<'_>, groups: &[Group<'_>]) -> Result<(), Refusal> {
    // autorewritten
    let list: &[fdisk::Disk] = match &work.facts.fdisk {
        Found::Here(list) => list,
        Found::Bad(Bad::NotUnderstood(n)) => return Err(n.clone().into()),
        Found::Absent | Found::Bad(Bad::Unreadable { .. }) => &[],
    };
    let boot = starts(work, groups, list);
    let used = which(work, groups, list, boot.name.as_deref())?;
    if used.is_empty() {
        let text = "no record names a disk that anything of the system is on";
        return Err(Refusal::new("disk_unreadable", text));
    }
    for name in used {
        let disk = one(work, list, &name, &boot)?;
        work.disks.push(disk);
    }
    for (i, d) in work.disks.iter().enumerate() {
        for (j, p) in d.parts.iter().enumerate() {
            work.parts.insert(p.name.clone(), (i, j));
        }
    }
    nolog::guesses(work);
    boot_disk(work, &boot)?;
    if !list.is_empty() {
        others(work, list);
    }
    Ok(())
}

/// Which disk the BIOS starts from.
#[derive(Debug, Default)]
pub(super) struct Starts {
    /// The one Mondo's records name, if what was in its MBR can be its own.
    pub recorded: Option<String>,
    /// The one that gets GRUB; `None` where no record tells.
    pub name: Option<String>,
    /// One that has as much for it.
    other: Option<String>,
}

fn starts(work: &Work<'_>, groups: &[Group<'_>], list: &[fdisk::Disk]) -> Starts {
    // autorewritten
    let recorded = recorded_boot_disk(work.facts, list);
    let (name, other) = if work.uefi {
        (None, None)
    } else if let Some(given) = work.asked.get("boot.disk") {
        // One without a table can't be made.
        let table = block(list, given).is_none_or(|d| d.table.is_some());
        (table.then(|| given.into()), None)
    } else {
        // Mondo takes the first disk with GRUB in its MBR, which may be left
        // over from another system: then it isn't one with `/boot`.
        let holds = boot_disks(work.facts, groups);
        let fits = holds.iter().find(|n| room(list, n));
        match (&recorded, fits) {
            (None, _) => (None, None),
            (Some(r), _) if holds.contains(r) => (recorded.clone(), None),
            (Some(_), Some(fits)) => (Some(fits.clone()), recorded.clone()),
            (Some(_), None) => (recorded.clone(), holds.first().cloned()),
        }
    };
    Starts {
        recorded,
        name,
        other,
    }
}

/// The disks that the files of `/boot` are on.
fn boot_disks(facts: &Facts, groups: &[Group<'_>]) -> Vec<String> {
    // autorewritten
    let rows = facts.mountlist.here().map_or(&[][..], |r| r);
    let row = |mount: &str| rows.iter().find(|r| r.mount == mount);
    let Some(row) = row("/boot").or_else(|| row("/")) else {
        return Vec::new();
    };
    if let Some(group) = groups.iter().find(|g| g.has(&row.device)) {
        // These are without `/dev/`.
        let disks = group.pvs.iter().filter_map(|pv| split(pv));
        return disks.map(|(disk, _)| disk.into()).collect();
    }
    let disk = disk_of_partition(&row.device);
    disk.map(Into::into).into_iter().collect()
}

/// The disk of the partition DEVICE, with or without its `/dev/`.
fn disk_of_partition(device: &str) -> Option<&str> {
    let (disk, _) = split(device.trim_start_matches("/dev/"))?;
    Some(disk)
}

/// Whether GRUB's core has a place on the disk NAME, as far as fdisk tells.
fn room(list: &[fdisk::Disk], name: &str) -> bool {
    // autorewritten
    let Some(d) = block(list, name).filter(|d| d.form == Form::Exact) else {
        return true;
    };
    match &d.table {
        Some(TableKind::Gpt) => {
            let sector = u64::from(d.sector_size.unwrap_or(512));
            let all = d.parts.iter().filter(|p| may_be_bios_boot(p));
            all.min_by_key(|p| p.number)
                .is_some_and(|p| p.sectors.saturating_mul(sector) >= CORE)
        }
        Some(TableKind::Dos) => d.parts.iter().all(|p| p.start >= 63),
        Some(TableKind::Other(_)) | None => false,
    }
}

fn block<'a>(list: &'a [fdisk::Disk], name: &str) -> Option<&'a fdisk::Disk> {
    list.iter()
        .find(|d| d.device.strip_prefix("/dev/") == Some(name))
}

/// The disk Mondo's records say BIOS boots from, if GRUB in its MBR can be
/// this disk's.  Mondo takes the first disk with GRUB in its MBR, which may
/// be an old one.
fn recorded_boot_disk(facts: &Facts, list: &[fdisk::Disk]) -> Option<String> {
    // autorewritten
    let config = facts.config.here()?;
    if refuse::is_uefi(config.boot_type.as_deref()) {
        return None;
    }
    let name = config.loader_device.as_deref()?.strip_prefix("/dev/")?;
    let mbr = facts.mbr.here().filter(|m| m.grub)?;
    let its_own = if let Some(d) = block(list, name) {
        core_fits(d, mbr.core_sector)
    } else {
        // Without a log a mountlist row must do.
        let mut rows = facts.mountlist.here().into_iter().flatten();
        list.is_empty() && rows.any(|r| disk_of_partition(&r.device) == Some(name))
    };
    its_own.then(|| name.into())
}

/// Whether GRUB's core can start at the sector START of the disk D: right
/// behind an MBR, or on GPT where a BIOS boot partition does.
fn core_fits(d: &fdisk::Disk, start: u64) -> bool {
    // autorewritten
    match (&d.table, d.form) {
        (Some(TableKind::Dos), _) => start == 1,
        (Some(TableKind::Gpt), Form::Exact) => {
            let mut parts = d.parts.iter();
            parts.any(|p| may_be_bios_boot(p) && p.start == start)
        }
        (Some(TableKind::Other(_)), _) | (None, Form::NoTable) => false,
        // Where its partitions start isn't known.
        _ => true,
    }
}

/// Whether fdisk's name for the type of P can mean BIOS boot, where GRUB's core
/// is on GPT.
fn may_be_bios_boot(p: &fdisk::Part) -> bool {
    let PartKind::Gpt(name) = &p.kind else {
        return false;
    };
    match parttypes::gpt(name) {
        TypeGuess::One(guid) => guid == BIOS_BOOT,
        TypeGuess::Several(all) => all.contains(&BIOS_BOOT),
        TypeGuess::Unknown => false,
    }
}

/// The names of the disks to make, in fdisk's order.
fn which(
    work: &mut Work<'_>,
    groups: &[Group<'_>],
    list: &[fdisk::Disk],
    boot: Option<&str>,
) -> Result<Vec<String>, Refusal> {
    // autorewritten
    let facts = work.facts;
    let recorded = rows_by_disk(facts, groups)?;
    let must = |rows: &[&MountRow]| rows.iter().any(|r| refuse::needed(facts, &r.mount));
    let needed = recorded.iter().filter(|(_, rows)| must(rows));
    let mut used: BTreeSet<String> = needed.map(|(name, _)| name.clone()).collect();
    used.extend(boot.map(Into::into));

    let listed = list.iter().filter_map(|d| restorable(&d.device));
    let known = listed.map(disk_of);
    for name in known.chain(recorded.keys().map(String::as_str)) {
        match work.asked.get(&format!("{name}.use")) {
            Some("yes") => drop(used.insert(name.into())),
            Some(_) => drop(work.confirmed.insert(name.into())),
            None => {}
        }
    }
    complete_groups(&mut used, groups);
    if let Some(name) = used.intersection(&work.confirmed).next() {
        let text = format!("--set {name}.use=no: a part of what must come back is on {name}");
        return Err(Refusal::new(super::make::USAGE, text));
    }

    for (name, rows) in recorded.iter().filter(|(name, _)| !used.contains(*name)) {
        if work.confirmed.contains(name) {
            work.marks.away.insert(name.clone(), None);
        } else {
            left_out(work, list, name, rows);
        }
        work.skipped.insert(name.clone());
    }

    Ok(in_order(used, list))
}

/// NAMES in the order of fdisk's LIST.  Those it doesn't have come last, `sdb`
/// before `sdaa`.
fn in_order(names: BTreeSet<String>, list: &[fdisk::Disk]) -> Vec<String> {
    let place = |name: &String| {
        let mut listed = list.iter().map(|d| d.device.strip_prefix("/dev/"));
        let at = listed.position(|n| n == Some(name));
        (at.unwrap_or(usize::MAX), name.len())
    };
    let mut names: Vec<String> = names.into_iter().collect();
    names.sort_by_key(place);
    names
}

/// The disks that the mountlist and the volume groups name, each with the rows
/// of what was on it.  All that a group has is on each of its disks.
///
/// # Errors
///
/// There is no mountlist, or a row of it names no disk.
fn rows_by_disk<'a>(
    facts: &'a Facts,
    groups: &[Group<'_>],
) -> Result<BTreeMap<String, Vec<&'a MountRow>>, Refusal> {
    // autorewritten
    let rows = refuse::mountlist(facts)?;
    let mut all: BTreeMap<String, Vec<&MountRow>> = BTreeMap::new();
    for g in groups {
        let volumes: Vec<&MountRow> = rows.iter().filter(|r| g.has(&r.device)).collect();
        for disk in disks_under(g) {
            all.entry(disk).or_default().extend(&volumes);
        }
    }
    let in_group = |r: &MountRow| groups.iter().any(|g| g.has(&r.device));
    for r in rows.iter().filter(|r| !in_group(r)) {
        let disk = r.device.strip_prefix("/dev/").map(disk_of);
        let Some(disk) = disk.filter(|d| super::make::device(d)) else {
            return Err(NotUnderstood {
                what: "mountlist.txt".into(),
                line: r.line,
                text: format!("{} is no disk's name", r.device),
            }
            .into());
        };
        all.entry(disk.into()).or_default().push(r);
    }
    Ok(all)
}

/// The disk that the device NAME is on, or is.
fn disk_of(name: &str) -> &str {
    split(name).map_or(name, |(disk, _)| disk)
}

fn disks_under(group: &Group<'_>) -> BTreeSet<String> {
    let disks = group.pvs.iter().map(|pv| disk_of(pv));
    disks.map(Into::into).collect()
}

/// A group brings all its disks into USED, and they may hold part of another.
fn complete_groups(used: &mut BTreeSet<String>, groups: &[Group<'_>]) {
    // autorewritten
    let together: Vec<BTreeSet<String>> = groups.iter().map(disks_under).collect();
    loop {
        let before = used.len();
        for disks in &together {
            if !disks.is_disjoint(used) {
                used.extend(disks.iter().cloned());
            }
        }
        if used.len() == before {
            return;
        }
    }
}

/// A data disk nothing was saved of: to make it would erase one for nothing.
fn left_out(work: &mut Work<'_>, list: &[fdisk::Disk], name: &str, rows: &[&MountRow]) {
    // autorewritten
    let size = block(list, name).map_or_else(String::new, |d| format!(" ({})", short(d.bytes)));
    let mounts = rows.iter().filter(|r| r.mount.starts_with('/'));
    let mounts: Vec<String> = mounts.map(|r| show(r.mount.as_bytes())).collect();
    let swap = rows.iter().any(|r| r.mount == "swap");
    let had = match (mounts.join(", "), swap) {
        (at, true) if at.is_empty() => "it had swap".to_string(),
        (at, false) if at.is_empty() => "it had no mount point".to_string(),
        (at, true) => format!("it was mounted at {at}, and had swap"),
        (at, false) => format!("it was mounted at {at}"),
    };
    let what = format!("the disk {name}{size} isn't made: {had}");
    let set = Some(format!("{name}.use=yes"));
    refs::not_made(work, what, "nothing on it is in the backup", rows, set);
    work.marks.away(name);
}

/// The name of fdisk's DEVICE, if it is a disk one could restore to.
fn restorable(device: &str) -> Option<&str> {
    // `make::device` alone refuses `dm-0` and `mapper/x`.
    const NOT: [&str; 7] = ["ram", "loop", "zram", "sr", "fd", "md", "nbd"];
    let name = device.strip_prefix("/dev/")?;
    let not = NOT.iter().any(|n| name.starts_with(n));
    (super::make::device(name) && !not).then_some(name)
}

/// The disks nothing in the records names: the one the ISO was written to is
/// one of them.
fn others(work: &mut Work<'_>, list: &[fdisk::Disk]) {
    // autorewritten
    for d in list {
        let Some(name) = restorable(&d.device) else {
            continue;
        };
        if work.skipped.contains(name) || work.disks.iter().any(|m| m.name == name) {
            continue;
        }
        let part = signs::encrypted_part(d);
        let part = part.map_or_else(String::new, |p| format!(" ({p} is encrypted)"));
        let at = mounted_with_files(work.facts, name);
        let what = if at.is_empty() {
            "nothing of it is in the backup".into()
        } else {
            format!("its files from {at} go into the file system above that")
        };
        let text = format!("{name}{part}: {what}; left out");
        work.marks.note("disk_left_out", text);
    }
    for (device, mount) in signs::apart(work.facts) {
        let (device, mount) = (show(device.as_bytes()), show(mount.as_bytes()));
        let text = format!(
            "{device} at {mount}: most likely an encrypted disk that isn't the system's; \
             nothing of it is in the backup; left out"
        );
        work.marks.note("disk_left_out", text);
    }
}

/// Where the disk NAME was mounted when its files went into the backup.
fn mounted_with_files(facts: &Facts, name: &str) -> String {
    // autorewritten
    let mounts = facts.mounts.here().into_iter().flatten();
    let mounts = mounts.map(|m| (&m.source, &m.target));
    let df = facts.df.here().into_iter().flatten();
    let df = df.map(|d| (&d.device, &d.target));
    let on_it = |device: &str| {
        let device = device.trim_start_matches("/dev/");
        device == name || disk_of(device) == name
    };
    let saved = mounts
        .chain(df)
        .filter(|(device, at)| on_it(device) && refuse::files_at(facts, at) > 0);
    let at: BTreeSet<String> = saved.map(|(_, at)| show(at.as_bytes())).collect();
    at.into_iter().collect::<Vec<_>>().join(", ")
}

/// The disk NAME with its partitions and the answers about it.
fn one(
    work: &mut Work<'_>,
    list: &[fdisk::Disk],
    name: &str,
    boot: &Starts,
) -> Result<Disk, Refusal> {
    // autorewritten
    let log = usable_block(list, name)?;
    has_partitions(work.facts, log, name)?;
    let at = work.disks.len();
    let disk = match log {
        Some(d) if d.form == Form::Exact => exact(work, d, name, at)?,
        _ => nolog::disk(work, log, name, at, boot)?,
    };
    // While an answer is missing, a number may be a stand-in for it.
    if let Some(why) = disk.impossible()
        && work.marks.needs.is_empty()
    {
        return Err(if work.asked.any() {
            let text = format!("the disk {name} can't be made with these answers: {why}");
            Refusal::new(super::make::USAGE, text)
        } else {
            odd(&format!("{name}: {why}"))
        });
    }
    Ok(disk)
}

const NOT_LISTED: &str = "the log has no partition table for that disk";

/// fdisk's block of the disk NAME; `None` without any list of fdisk's.
///
/// # Errors
///
/// The list lacks the disk, or what it has of it can't be used.
fn usable_block<'a>(
    list: &'a [fdisk::Disk],
    name: &str,
) -> Result<Option<&'a fdisk::Disk>, Refusal> {
    // autorewritten
    let Some(d) = block(list, name) else {
        return if list.is_empty() {
            Ok(None)
        } else {
            Err(unreadable(name, NOT_LISTED))
        };
    };
    if let Some(n) = &d.fault {
        return Err(n.clone().into());
    }
    if list.iter().filter(|o| o.device == d.device).count() > 1 {
        return Err(odd(&format!("{} is there twice", d.device)));
    }
    if let Some(TableKind::Other(kind)) = &d.table {
        let kind = show(kind.as_bytes());
        let why = format!("its partition table is of the type {kind}");
        return Err(unreadable(name, &why));
    }
    Ok(Some(d))
}

/// Makes sure that the disk NAME is one with partitions.
///
/// # Errors
///
/// NAME is no disk's, or that disk is used as a whole, by the mountlist or by
/// LOG, fdisk's block of it.
fn has_partitions(facts: &Facts, log: Option<&fdisk::Disk>, name: &str) -> Result<(), Refusal> {
    // autorewritten
    if split(name).is_some() || !super::make::device(name) {
        return Err(odd(&format!("{} is no disk's name", show(name.as_bytes()))));
    }
    let device = format!("/dev/{name}");
    let rows = refuse::mountlist(facts)?;
    if let Some(r) = rows.iter().find(|r| r.device == device) {
        return Err(whole_disk(&device, &show(r.mount.as_bytes())));
    }
    if log.is_none_or(|d| d.form != Form::NoTable) {
        return Ok(());
    }
    Err(if rows.iter().any(|r| r.device.starts_with(&device)) {
        unreadable(name, NOT_LISTED)
    } else {
        whole_disk(&device, "nothing the backup has, or for LVM")
    })
}

fn odd(text: &str) -> Refusal {
    NotUnderstood {
        what: "the log's fdisk section".into(),
        line: 0,
        text: text.into(),
    }
    .into()
}

fn unreadable(name: &str, why: &str) -> Refusal {
    Refusal::new(
        "disk_unreadable",
        format!("the records name the disk {name}, but {why}"),
    )
}

/// WHAT is A by one source, but B by another; the answer SET settles it.
fn disagree(what: &str, a: (&str, &str), b: (&str, &str), set: &str) -> Refusal {
    let ((a, by_a), (b, by_b)) = (a, b);
    Refusal::new(
        "records_disagree",
        format!(
            "{what} is {a} by {by_a}, but {b} by {by_b}.  If one is right, give `--set {set}=...`"
        ),
    )
}

/// The disk as fdisk's block D has it.
fn exact(work: &mut Work<'_>, d: &fdisk::Disk, name: &str, at: usize) -> Result<Disk, Refusal> {
    // autorewritten
    let path = format!("/storage/disks/{at}");
    let sector = d.sector_size.filter(|s| matches!(s, 512 | 4096));
    let sector = sector.ok_or_else(|| odd(&format!("{name} has no usable sector size")))?;
    let sector = u64::from(sector);
    let sector = answer_sector(work, name, &path, Some((sector, FDISK))).unwrap_or(sector);
    let bytes = disk_bytes(work, name, &path, d.bytes, sector)?;
    let gpt = check_table_kind(work, d, name, &path)?;
    let id = disk_id(work, d, name, &path, gpt)?;
    let mut parts = Vec::new();
    for (i, p) in d.parts.iter().enumerate() {
        let path = format!("{path}/partitions/{i}");
        parts.push(part(work, p, name, gpt, sector, &path)?);
    }
    parts.sort_by_key(|p| p.number);
    same_partitions(work.facts, name, &parts)?;
    Ok(Disk {
        name: name.into(),
        bytes,
        sector,
        gpt,
        id,
        model: d.model.clone(),
        parts,
        grub: false,
    })
}

/// `sector-size`, where it is given.  BACKUP is what it goes against.
pub(super) fn answer_sector(
    work: &mut Work<'_>,
    name: &str,
    path: &str,
    backup: Option<(u64, &str)>,
) -> Option<u64> {
    // autorewritten
    let path = format!("{path}/logical_sector_size");
    let set = format!("{name}.sector-size");
    let Some(given) = work.asked.number(&set) else {
        if let Some((_, source)) = backup {
            work.marks.value(path, Whence::Log, source);
        }
        return None;
    };
    let backup = backup.map(|(size, source)| (size.to_string(), source));
    let backup = backup.as_ref().map(|(size, source)| (&size[..], *source));
    work.marks.answered(&set, path, &given.to_string(), backup);
    Some(given)
}

/// The disk's size: fdisk's, `/proc/partitions` agreeing.
fn disk_bytes(
    work: &mut Work<'_>,
    name: &str,
    path: &str,
    bytes: u64,
    sector: u64,
) -> Result<u64, Refusal> {
    // autorewritten
    let path = format!("{path}/size_bytes");
    let set = format!("{name}.sectors");
    if let Some(n) = work.asked.number(&set) {
        let backup = (bytes / sector).to_string();
        let backup = Some((&backup[..], FDISK));
        work.marks.answered(&set, path, &n.to_string(), backup);
        return n.checked_mul(sector).ok_or_else(|| {
            let text = format!("--set {set}={n}: no disk is that big");
            Refusal::new(super::make::USAGE, text)
        });
    }
    let kernel = kib_of(work.facts, name);
    if let Some(kib) = kernel.filter(|kib| *kib != bytes / 1024) {
        return Err(disagree(
            &format!("the size of {name}"),
            (&format!("{bytes} bytes"), "fdisk"),
            (&format!("{kib} KiB"), "/proc/partitions"),
            &set,
        ));
    }
    let by = kernel.map(|_| "/proc/partitions");
    work.marks.checked(path, Whence::Log, FDISK, by.as_slice());
    Ok(bytes)
}

/// The size in KiB that `/proc/partitions` has for NAME.
pub(super) fn kib_of(facts: &Facts, name: &str) -> Option<u64> {
    let all = facts.partitions.here()?;
    all.iter().find(|(n, _)| n == name).map(|(_, kib)| *kib)
}

/// Whether the table of fdisk's block D is GPT, the answer and `grub.cfg`
/// agreeing.
///
/// # Errors
///
/// One of them has the other kind of table.
fn check_table_kind(
    work: &mut Work<'_>,
    d: &fdisk::Disk,
    name: &str,
    path: &str,
) -> Result<bool, Refusal> {
    // autorewritten
    let path = format!("{path}/partition_table/type");
    let gpt = d.table == Some(TableKind::Gpt);
    let recorded = if gpt { "gpt" } else { "dos" };
    let set = format!("{name}.table");
    if let Some(given) = work.asked.get(&set) {
        let backup = Some((recorded, FDISK));
        work.marks.answered(&set, path, given, backup);
        if given != recorded {
            // The types of one table mean nothing in the other.
            let text =
                format!("--set {set}={given}: the log's table is {recorded}, with its types");
            return Err(Refusal::new(super::make::USAGE, text));
        }
    } else {
        let by = grub_agrees(work.facts, recorded)?;
        work.marks.checked(path, Whence::Log, FDISK, by.as_slice());
    }
    Ok(gpt)
}

/// `grub.cfg`, if it has the table as RECORDED.  With several disks it may be
/// another's that it means.
fn grub_agrees(facts: &Facts, recorded: &str) -> Result<Option<&'static str>, Refusal> {
    // autorewritten
    let disks = facts.fdisk.here().into_iter().flatten();
    let one = disks.filter(|d| d.table.is_some()).count() == 1;
    match grub_says(facts).filter(|_| one) {
        None => Ok(None),
        Some(table) if table == recorded => Ok(Some("grub.cfg")),
        Some(table) => Err(Refusal::new(
            "records_disagree",
            format!("the partition table is {recorded} by {FDISK}, but {table} by grub.cfg"),
        )),
    }
}

/// What `grub.cfg` says of the table GRUB reads `/boot` from.
pub(super) fn grub_says(facts: &Facts) -> Option<&'static str> {
    // autorewritten
    let has = |module: &str| {
        let mut all = facts.grub_cfg.values().filter_map(Found::here);
        all.any(|g| g.modules.contains(module))
    };
    match (has("part_gpt"), has("part_msdos")) {
        (true, false) => Some("gpt"),
        (false, true) => Some("dos"),
        _ => None,
    }
}

/// The GUID of a GPT disk, or the signature in an MBR.
fn disk_id(
    work: &mut Work<'_>,
    d: &fdisk::Disk,
    name: &str,
    path: &str,
    gpt: bool,
) -> Result<String, Refusal> {
    // autorewritten
    let path = id_path(path, gpt);
    let set = format!("{name}.id");
    let log = d.id.as_deref().and_then(|id| id_form(id, gpt));
    // On GPT it is 0 or left over.
    let mbr = mbr_signature(work.facts, &d.device).filter(|_| !gpt);
    if let Some(given) = given_id(work, &set, gpt)? {
        let backup = mbr.as_deref().or(log.as_deref()).map(|id| (id, FDISK));
        work.marks.answered(&set, path, &given, backup);
        return Ok(given);
    }
    let (id, from, source, by) = match (mbr, log) {
        (Some(mbr), Some(log)) if mbr != log => {
            return Err(disagree(
                &format!("the signature of {name}"),
                (&mbr, "BOOTLOADER.MBR"),
                (&log, "fdisk"),
                &set,
            ));
        }
        (Some(mbr), log) => {
            let by = log.map(|_| "fdisk");
            (mbr, Whence::Record, "BOOTLOADER.MBR", by)
        }
        (None, Some(log)) => (log, Whence::Log, FDISK, None),
        (None, None) => return Err(odd(&format!("{name} has no usable disk identifier"))),
    };
    work.marks.checked(path, from, source, by.as_slice());
    Ok(id)
}

/// The signature in BOOTLOADER.MBR, if that was read from DEVICE.
fn mbr_signature(facts: &Facts, device: &str) -> Option<String> {
    let read_from = facts.config.here()?.loader_device.as_deref()?;
    let mbr = facts.mbr.here()?;
    (read_from == device && mbr.signature != 0).then(|| format!("{:08x}", mbr.signature))
}

pub(super) fn id_path(disk: &str, gpt: bool) -> String {
    let key = if gpt { "disk_guid" } else { "disk_signature" };
    format!("{disk}/partition_table/{key}")
}

/// `vda.id`, held to the table's own form.
pub(super) fn given_id(work: &Work<'_>, set: &str, gpt: bool) -> Result<Option<String>, Refusal> {
    // autorewritten
    let Some(given) = work.asked.get(set) else {
        return Ok(None);
    };
    if let Some(id) = id_form(given, gpt) {
        return Ok(Some(id));
    }
    let what = if gpt {
        "a GUID"
    } else {
        "8 hex digits, not all 0"
    };
    let text = format!("--set {set}={given}: this disk's id is {what}");
    Err(Refusal::new(super::make::USAGE, text))
}

/// TEXT as the id of a disk with such a table, if it can be one.
fn id_form(text: &str, gpt: bool) -> Option<String> {
    if gpt { guid(text) } else { signature(text) }
}

/// Makes sure that the kernel had the same partitions.
///
/// # Errors
///
/// `/proc/partitions` lacks one of the PARTS of the disk NAME, and has another that isn't
/// there: a number is wrong.  Of an extended or a BIOS boot partition no other record
/// has it.
fn same_partitions(facts: &Facts, name: &str, parts: &[Part]) -> Result<(), Refusal> {
    // autorewritten
    let kernel = facts.partitions.here().into_iter().flatten();
    let kernel = kernel.map(|(n, _)| n.as_str());
    let of_disk = |n: &&str| split(n).is_some_and(|(disk, _)| disk == name);
    let kernel: BTreeSet<&str> = kernel.filter(of_disk).collect();
    let table: BTreeSet<&str> = parts.iter().map(|p| p.name.as_str()).collect();
    let (ours, theirs) = (&table - &kernel, &kernel - &table);
    if ours.is_empty() || theirs.is_empty() {
        return Ok(());
    }
    let names = |all: BTreeSet<&str>| all.into_iter().collect::<Vec<_>>().join(", ");
    let (ours, theirs) = (names(ours), names(theirs));
    let text = format!(
        "of the partitions of {name}, fdisk in Mondo's log has {ours}, but not {theirs}, \
         which /proc/partitions there has instead: one of the two is damaged"
    );
    Err(Refusal::new("records_disagree", text))
}

/// fdisk's partition P of DISK, with the answers about it.  PATH is its place
/// in the layout.
fn part(
    work: &mut Work<'_>,
    p: &fdisk::Part,
    disk: &str,
    gpt: bool,
    sector: u64,
    path: &str,
) -> Result<Part, Refusal> {
    // autorewritten
    let name = part_name(disk, p.number);
    if p.device != format!("/dev/{name}") {
        return Err(odd(&format!("{} as {name}", show(p.device.as_bytes()))));
    }
    let at = |key: &str| format!("{path}/{key}");
    let set = format!("{name}.start");
    let start = given_number(work, &set, at("start_lba"), p.start);
    if start.is_none() {
        work.marks.value(at("start_lba"), Whence::Log, FDISK);
    }
    let set = format!("{name}.sectors");
    let sectors = given_number(work, &set, at("sectors"), p.sectors);
    if sectors.is_none() {
        let by = check_size(work.facts, &name, p.sectors, sector)?;
        work.marks.checked(at("sectors"), Whence::Log, FDISK, &by);
    }
    let kind = kind(work, p, &name, gpt, at("type"))?;
    if !gpt {
        work.marks.value(at("bootable"), Whence::Log, FDISK);
    }
    let uuid = given_uuid(work, &name, gpt, path)?;
    Ok(Part {
        name,
        number: p.number,
        start: start.unwrap_or(p.start),
        sectors: sectors.unwrap_or(p.sectors),
        kind,
        active: p.active,
        uuid,
        label: None,
    })
}

/// The number that SET gives for PATH, where fdisk has LOG.
fn given_number(work: &mut Work<'_>, set: &str, path: String, log: u64) -> Option<u64> {
    let given = work.asked.number(set)?;
    let log = log.to_string();
    work.marks
        .answered(set, path, &given.to_string(), Some((&log, FDISK)));
    Some(given)
}

/// `vda2.uuid`: a partition on GPT has one of its own.
///
/// # Errors
///
/// It is given for one on an MBR.
pub(super) fn given_uuid(
    work: &mut Work<'_>,
    name: &str,
    gpt: bool,
    path: &str,
) -> Result<Option<String>, Refusal> {
    // autorewritten
    let set = format!("{name}.uuid");
    let Some(given) = work.asked.get(&set) else {
        return Ok(None);
    };
    if !gpt {
        let text = format!("--set {set}: partitions have a GUID on GPT only");
        return Err(Refusal::new(super::make::USAGE, text));
    }
    work.marks
        .answered(&set, format!("{path}/uuid"), given, None);
    Ok(Some(given.into()))
}

/// Which records have fdisk's size of the partition NAME too.
///
/// # Errors
///
/// The mountlist or `/proc/partitions` has another.
fn check_size(
    facts: &Facts,
    name: &str,
    sectors: u64,
    sector: u64,
) -> Result<Vec<&'static str>, Refusal> {
    // autorewritten
    let Some(bytes) = sectors.checked_mul(sector) else {
        return Err(odd(&format!("{name} is too big for any disk")));
    };
    let kib = bytes / 1024;
    let differs = |other: &str, by: &str| {
        Err(disagree(
            &format!("the size of {name}"),
            (&format!("{kib} KiB"), "fdisk"),
            (other, by),
            &format!("{name}.sectors"),
        ))
    };

    let device = format!("/dev/{name}");
    let mut swaps = facts.swaps.here().into_iter().flatten();
    let swap_in_use = swaps.any(|s| s.path == device);
    let rows = facts.mountlist.here().into_iter().flatten();
    // Of a swap that wasn't in use Mindi makes up a size.
    let rows = rows.filter(|r| r.device == device && (swap_in_use || !r.swap_size()));
    let mut by = Vec::new();
    for r in rows {
        let RowSize::Kib(has) = r.size else { continue };
        if !r.swap_size() {
            if has != kib {
                return differs(&format!("{has} KiB"), "mountlist.txt");
            }
        } else if (kib / 4 * 4).checked_sub(4) != Some(has) {
            // /proc/swaps counts whole pages, and leaves out the one with the
            // header.
            let has = format!("{has} KiB and the 4 of its header");
            return differs(&has, "mountlist.txt");
        }
        by = vec!["mountlist"];
    }
    match kib_of(facts, name) {
        Some(has) if has == kib => by.push("/proc/partitions"),
        // The kernel shows an extended partition as 1 KiB.
        None | Some(0 | 1) => {}
        Some(has) => return differs(&format!("{has} KiB"), "/proc/partitions"),
    }
    Ok(by)
}

/// The type of P, as the layout has it.
fn kind(
    work: &mut Work<'_>,
    p: &fdisk::Part,
    name: &str,
    gpt: bool,
    path: String,
) -> Result<String, Refusal> {
    // autorewritten
    let set = format!("{name}.type");
    let given = given_kind(work, &set, gpt)?;
    // On GPT fdisk gives a name, which can be unknown or mean several types.
    let log = match &p.kind {
        PartKind::Mbr(n) if !gpt => Ok(format!("0x{n:02x}")),
        PartKind::Gpt(called) if gpt => match parttypes::gpt(called) {
            TypeGuess::One(guid) => Ok(guid.to_string()),
            TypeGuess::Several(all) => Err((called, all.first().copied())),
            TypeGuess::Unknown => Err((called, None)),
        },
        _ => return Err(odd(&format!("the type of {name}"))),
    };
    if let Some(given) = given {
        let backup = log.as_deref().ok().map(|kind| (kind, FDISK));
        work.marks.answered(&set, path, &given, backup);
        return Ok(given);
    }
    let (called, likely) = match log {
        Ok(kind) => {
            work.marks.value(path, Whence::Log, FDISK);
            return Ok(kind);
        }
        Err(unclear) => unclear,
    };
    let device = format!("/dev/{name}");
    let mut rows = work.facts.mountlist.here().into_iter().flatten();
    let in_mountlist = rows.any(|r| r.device == device);
    let offer = likely.or(in_mountlist.then_some(LINUX));
    let called = show(called.as_bytes());
    let why = format!("the type of {name}, which fdisk calls {called:?}");
    work.marks.need(set, why, offer.map(Into::into));
    // It does until the answer is there.
    Ok(LINUX.into())
}

/// `vda2.type`, held to the table's own form.
///
/// # Errors
///
/// It is a type of the other kind of table.
pub(super) fn given_kind(work: &Work<'_>, set: &str, gpt: bool) -> Result<Option<String>, Refusal> {
    // autorewritten
    let Some(given) = work.asked.get(set) else {
        return Ok(None);
    };
    let of_gpt = !given.starts_with("0x");
    if of_gpt == gpt {
        return Ok(Some(given.into()));
    }
    let form = if gpt {
        "a GUID"
    } else {
        "a number such as 0x83"
    };
    let text = format!("--set {set}={given}: on this disk a type is {form}");
    Err(Refusal::new(super::make::USAGE, text))
}

/// The disk GRUB's boot code goes to.
fn boot_disk(work: &mut Work<'_>, boot: &Starts) -> Result<(), Refusal> {
    // autorewritten
    if work.uefi {
        return Ok(());
    }
    let i = choose_boot_disk(work, boot)?;
    let disk = &mut work.disks[i];
    disk.grub = true;
    // Its core needs a place, and `load` would find that out too late.  While
    // an answer is missing, that may be why it has none.
    match no_place_for_core(disk) {
        Some(why) if work.marks.needs.is_empty() => Err(Refusal::new("bios_boot", why)),
        _ => Ok(()),
    }
}

/// The place of that disk among WORK's.
fn choose_boot_disk(work: &mut Work<'_>, boot: &Starts) -> Result<usize, Refusal> {
    // autorewritten
    let place = |name: &str| work.disks.iter().position(|d| d.name == name);
    let named = boot.name.as_deref().and_then(place);
    if let Some(given) = work.asked.get("boot.disk") {
        let i = named.ok_or_else(|| {
            let text = format!("--set boot.disk={given}: the layout has no disk {given}");
            Refusal::new(super::make::USAGE, text)
        })?;
        let backup = boot.recorded.as_deref().map(|n| (n, "BOOTLOADER.MBR"));
        work.marks
            .answered("boot.disk", boot_code_path(i), given, backup);
        return Ok(i);
    }
    let (i, guess) = match (named, &boot.other, &boot.recorded) {
        (Some(i), Some(other), Some(old)) => (i, one_of_two(&work.disks[i].name, other, old)),
        (Some(i), ..) => {
            let source = "bootloader.device and BOOTLOADER.MBR";
            work.marks.value(boot_code_path(i), Whence::Record, source);
            return Ok(i);
        }
        (None, ..) => {
            let i = boot_name(work.facts).and_then(|n| place(&n)).unwrap_or(0);
            (i, unrecorded(&work.disks, i))
        }
    };
    let from = (Whence::Derived, "the place of /boot");
    work.marks
        .guess("boot_disk", vec![boot_code_path(i)], from, guess);
    Ok(i)
}

fn boot_code_path(i: usize) -> String {
    format!("/storage/disks/{i}/boot_code/kind")
}

const WRONG_BOOT_DISK: &str = "the BIOS starts another disk, with whatever loader is on it";

/// The guess that it is the disk NAME and not OTHER.  One of them is OLD, which
/// the records name.
fn one_of_two(name: &str, other: &str, old: &str) -> Words {
    // autorewritten
    let what = if name == old {
        format!(
            "the BIOS starts from {name}, which has GRUB in its MBR, and not from {other}, \
             with /boot, where GRUB has no room"
        )
    } else {
        format!(
            "the BIOS starts from {name}, the disk of /boot, and not from {other}, \
             which has GRUB in its MBR too"
        )
    };
    let why =
        format!("Mondo names {old}, the first disk with GRUB in its MBR, and it may be an old one");
    Words {
        what,
        why,
        risk: WRONG_BOOT_DISK.into(),
        change: vec![format!("boot.disk={other}")],
        ..Words::default()
    }
}

/// The guess that it is the one at I in DISKS, though no record that fits
/// names one.
fn unrecorded(disks: &[Disk], i: usize) -> Words {
    // autorewritten
    let name = &disks[i].name;
    let others = disks.iter().enumerate().filter(|(k, _)| *k != i);
    Words {
        what: format!("the BIOS starts from {name}, the disk of /boot"),
        why: "Mondo's records of the boot loader don't fit any of the disks".into(),
        risk: WRONG_BOOT_DISK.into(),
        change: others
            .map(|(_, d)| format!("boot.disk={}", d.name))
            .collect(),
        ..Words::default()
    }
}

/// Why GRUB's core has no place on D: on GPT it goes into the BIOS boot
/// partition, else before the first one.
fn no_place_for_core(d: &Disk) -> Option<String> {
    // autorewritten
    let name = &d.name;
    if !d.gpt {
        let first = d.parts.iter().map(|p| p.start).min();
        let first = first.filter(|start| *start < 63)?;
        return Some(format!(
            "the first partition of the disk {name} starts at sector {first}, \
             which leaves GRUB no room"
        ));
    }
    let Some(p) = d.bios_boot() else {
        return Some(format!(
            "the disk {name} is GPT and starts by BIOS, but has no BIOS boot partition"
        ));
    };
    let bytes = p.sectors.saturating_mul(d.sector);
    (bytes < CORE).then(|| {
        format!(
            "the BIOS boot partition of the disk {name} has {bytes} bytes, too few for GRUB's core"
        )
    })
}

/// The disk with the files of `/boot`, by the mountlist alone.
pub(super) fn boot_name(facts: &Facts) -> Option<String> {
    // autorewritten
    let rows = facts.mountlist.here()?;
    let row = |mount: &str| rows.iter().find(|r| r.mount == mount);
    let disk = |r: &MountRow| {
        let (disk, _) = split(r.device.strip_prefix("/dev/")?)?;
        Some(disk.to_string())
    };
    let own = row("/boot").or_else(|| row("/"))?;
    // On LVM: the first disk with a PV.
    disk(own).or_else(|| row("lvm").and_then(disk))
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use crate::json::Value;

    /// `deb` with a second disk that has one ext4, mounted at /srv.
    fn two_disks(files: u64) -> Facts {
        let mut f = deb();
        let id = "11111111-2222-3333-4444-555555555555";
        row(&mut f, &format!("/dev/vdb1 /srv ext4 1048576 {id}"));
        line(&mut f, &format!("UUID={id} /srv ext4 defaults 2"));
        below(&mut f, "srv", files);
        let guid = "aaaaaaaa-2222-3333-4444-555555555555";
        here(&mut f.fdisk)[1] = disk(
            "/dev/vdb",
            12_884_901_888,
            TableKind::Gpt,
            guid,
            &["1 2048 2097152 Linux filesystem"],
        );
        f
    }

    #[test]
    fn names_are_taken_apart_as_the_kernel_makes_them() {
        for (name, want) in [
            ("vda2", Some(("vda", 2))),
            ("sdaa12", Some(("sdaa", 12))),
            ("nvme0n1p3", Some(("nvme0n1", 3))),
            ("mmcblk0p1", Some(("mmcblk0", 1))),
            ("nvme0n1", None),
            ("mmcblk0", None),
            ("vda", None),
            ("dm-3", None),
            ("mapper/x1", None),
            ("vda0", None),
            ("sr0", None),
        ] {
            assert_eq!(split(name), want, "{name}");
            if let Some((d, n)) = want {
                assert_eq!(part_name(d, n), name);
            }
        }
    }

    #[test]
    fn a_second_disk_with_files_is_made_too() {
        let v = made(&two_disks(7), &[]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 2);
        assert_eq!(at(&v, "/storage/disks/1/name").as_str(), Some("vdb"));
        assert_eq!(
            at(&v, "/storage/fstab/5/resolves_to").as_str(),
            Some("vdb1")
        );
        assert!(at(&v, "/storage/disks/1/boot_code").is_null());
        assert_eq!(open(&v), ["ext_features", "ext_inodes", "not_known"]);
    }

    #[test]
    fn a_data_disk_that_is_not_in_the_backup_is_left_out() {
        let f = two_disks(0);
        let v = made(&f, &[]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 1);
        assert_eq!(open(&v), ["disk_left_out", "ext_features"]);
        assert_eq!(
            out(&v).0,
            "the disk vdb (12 GiB) isn't made: it was mounted at /srv"
        );
        assert!(at(&v, "/storage/fstab/5/resolves_to").is_null());
        for (swap, had) in [
            ("vdb2", "it was mounted at /srv, and had swap"),
            ("vdb1", "it had swap"),
        ] {
            let mut f = two_disks(0);
            let device = format!("/dev/{swap}");
            here(&mut f.mountlist).retain(|r| r.device != device);
            row(&mut f, &format!("{device} swap swap 1000"));
            let what = format!("the disk vdb (12 GiB) isn't made: {had}");
            assert_eq!(out(&made(&f, &[])).0, what);
        }

        let v = made(&f, &["vdb.use=yes"]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 2);
        let want = ["ext_features", "ext_inodes", "mount_empty", "not_known"];
        assert_eq!(open(&v), want);

        let v = made(&f, &["vdb.use=no"]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 1);
        assert_eq!(open(&v), ["ext_features"]);
    }

    /// debian13-old's `/home`: made empty, and it was.
    #[test]
    fn what_was_empty_before_isnt_called_lost() {
        const LOST: &str = "what was there is lost";
        const PERHAPS: &str = "if something was there, it is lost";
        // The inodes in use, or none said, and what whoever made the backup excluded.
        let of = |kind: &str, used: Option<u64>, excluded: Option<&str>| {
            let mut f = two_disks(0);
            for r in here(&mut f.mountlist) {
                if r.mount == "/srv" {
                    r.format = kind.into();
                }
            }
            for l in here(&mut f.fstab) {
                if l.file == "/srv" {
                    l.fstype = kind.into();
                }
            }
            for m in here(&mut f.mounts) {
                if m.target == "/srv" {
                    m.fstype = kind.into();
                }
            }
            f.exclude = excluded.map(Into::into);
            if let Some(used) = used {
                inodes(&mut f, "/dev/vdb1", 65536, used);
            }
            let v = made(&f, &["vdb.use=yes"]);
            let note = v.arr_at(&["mondo", "notes"]).iter();
            let mut note = note.filter(|n| n.get_str("code") == Some("was_empty"));
            if let Some(n) = note.next() {
                assert!(!open(&v).contains(&"mount_empty"));
                return n.get_str("text").unwrap().to_string();
            }
            let part = |key| told(&v, "mount_empty", key);
            assert_eq!(part("what"), "vdb1 (/srv) gets a new, empty file system");
            format!("{}: {}", part("risk"), part("why"))
        };
        let looked = Some("/mnt/work");
        let was = |kind| {
            format!(
                "vdb1 (/srv) is made empty, as it was: `df -i` in Mondo's log shows no more \
                 inodes in use there than an empty {kind} has"
            )
        };
        assert_eq!(of("ext4", Some(11), looked), was("ext4"));
        assert_eq!(of("ext2", Some(11), looked), was("ext2"));
        assert_eq!(of("xfs", Some(3), looked), was("xfs"));
        // Whether it was one of the user's or the file system's own.
        for (kind, used) in [("ext4", 12), ("ext4", 13), ("xfs", 4), ("xfs", 6)] {
            let text = of(kind, Some(used), looked);
            assert!(text.starts_with(PERHAPS), "{text}");
            let may = format!("It may have been empty: `df -i` in Mondo's log shows {used} ");
            assert!(text.contains(&may), "{text}");
        }
        for (kind, used) in [("ext4", 14), ("ext3", 12), ("xfs", 7)] {
            let text = of(kind, Some(used), looked);
            assert!(text.starts_with(LOST), "{text}");
            let some = format!("There were some: `df -i` in Mondo's log shows {used} inodes");
            assert!(text.contains(&some), "{text}");
        }
        for (kind, used) in [("ext4", None), ("vfat", Some(0))] {
            let text = of(kind, used, looked);
            assert!(text.starts_with(PERHAPS), "{text}");
            assert!(text.ends_with("and nothing shows whether there were any"));
        }
        // Mondo didn't look, or nobody knows whether it did: `lost+found` may have
        // been removed and a file made.
        let text = of("ext4", Some(11), Some("|/srv"));
        assert!(text.starts_with(PERHAPS), "{text}");
        assert!(text.contains("it was mounted, but excluded when"), "{text}");
        assert!(of("ext4", Some(11), None).starts_with(PERHAPS));
    }

    /// WHAT, the level and what follows of the first `disk_left_out`.
    fn out(v: &Value) -> (String, String, String) {
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let o = all.find(|o| o.get_str("code") == Some("disk_left_out"));
        let get = |k| o.unwrap().get_str(k).unwrap().to_string();
        (get("what"), get("level"), get("risk"))
    }

    /// Whether the system waits for it at boot is in fstab.
    #[test]
    fn a_disk_left_out_is_worse_where_the_boot_waits_for_it() {
        let waits = "the restored system waits for it at boot, and may stop there: put nofail \
                     into its line in /etc/fstab before the first start.  ";
        let end = "What was on it isn't in this backup.  With vdb.use=yes it is made, empty";
        for (options, level) in [
            ("defaults", "start"),
            ("defaults,nofail", "loss"),
            ("noauto", "loss"),
        ] {
            let mut f = two_disks(0);
            here(&mut f.fstab)[5].options = options.into();
            let (_, is, risk) = out(&made(&f, &[]));
            let first = if level == "start" { waits } else { "" };
            assert_eq!((&is[..], risk), (level, format!("{first}{end}")));
            // A group that no record has a disk of is told of alike.
            let mut f = deb();
            row(&mut f, "/dev/mapper/data-all /data ext4 lvm");
            line(&mut f, &format!("/dev/data/all /data ext4 {options} 2"));
            let (what, is, risk) = out(&made(&f, &[]));
            assert_eq!(what, "the volume group data isn't made");
            let end = "What was on it isn't in this backup";
            assert_eq!((&is[..], risk), (level, format!("{first}{end}")));
        }
        // No line names it.
        let mut f = two_disks(0);
        here(&mut f.fstab).pop();
        let (_, level, risk) = out(&made(&f, &[]));
        assert_eq!((&level[..], &risk[..]), ("loss", end));
        // Two do.
        let mut f = two_disks(0);
        row(&mut f, "/dev/vdb2 /opt ext4 1000");
        line(&mut f, "/dev/vdb2 /opt ext4 defaults 2");
        let risk = out(&made(&f, &[])).2;
        assert!(
            risk.contains("put nofail into each of its lines in"),
            "{risk}"
        );
    }

    /// What was mounted by hand is in the backup, and goes elsewhere.
    #[test]
    fn a_disk_with_files_in_the_backup_is_not_said_to_have_none() {
        let note = |f: &Facts| {
            let v = made(f, &[]);
            let mut all = v.arr_at(&["mondo", "notes"]).iter();
            let n = all.find(|n| n.get_str("code") == Some("disk_left_out"));
            n.unwrap().get_str("text").unwrap().to_string()
        };
        let mut f = deb();
        assert_eq!(note(&f), "vdb: nothing of it is in the backup; left out");
        below(&mut f, "mnt/work", 12);
        let want = "vdb: its files from /mnt/work go into the file system above that; left out";
        assert_eq!(note(&f), want);
    }

    #[test]
    fn a_disk_that_is_needed_cannot_be_left_out() {
        refused(&deb(), &["vda.use=no"], "usage", "vda.use=no");
        refused(&two_disks(3), &["vdb.use=no"], "usage", "vdb.use=no");
        refused(&deb(), &["vdc.use=no"], "usage", "nothing it could set");
        refused(&deb(), &["vdb.use=yes"], "whole_disk", "/dev/vdb");
    }

    #[test]
    fn logical_partitions_keep_their_numbers_and_places() {
        let mut f = deb();
        let id = "11111111-2222-3333-4444-555555555555";
        row(&mut f, &format!("/dev/vda5 /home ext4 1048576 {id}"));
        line(&mut f, &format!("UUID={id} /home ext4 defaults 2"));
        below(&mut f, "home", 5);
        vda(&mut f).parts = disk(
            "/dev/vda",
            0,
            TableKind::Dos,
            "",
            &[
                "*1 2048 1998848 83",
                "2 2000896 3999744 82",
                "3 6000640 20000000 83",
                "4 26001408 7000000 5",
                "5 26003456 2097152 83",
                "6 28102656 1000 83",
            ],
        )
        .parts;
        here(&mut f.mountlist)[0].size = RowSize::Kib(10_000_000);
        f.partitions = Found::Absent;
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!(
            at(&v, "/storage/disks/0/partitions/3/type").as_str(),
            Some("0x05")
        );
        assert!(at(&v, "/storage/disks/0/partitions/3/content").is_null());
        assert_eq!(
            at(&v, "/storage/disks/0/partitions/4/name").as_str(),
            Some("vda5")
        );
        // The extended one is empty by right, vda6 isn't.
        let want = ["empty_partition", "ext_features", "ext_inodes", "not_known"];
        assert_eq!(open(&v), want);
        let paths = &v.arr_at(&["mondo", "open"]);
        let empty = paths
            .iter()
            .find(|o| o.get_str("code") == Some("empty_partition"));
        assert_eq!(empty.unwrap().arr_at(&["paths"]).len(), 1);

        // One that isn't inside the extended one.
        vda(&mut f).parts[4].start = 34_000_000;
        refused(&f, &[], "not_understood", "vda5");
    }

    /// The farm's debian13-4kn.
    fn four_k() -> Facts {
        let mut f = ubuefi();
        let d = vda(&mut f);
        *d = disk(
            "/dev/vda",
            8_589_934_592,
            TableKind::Gpt,
            "48334649-cf12-462e-ac15-9e95ec9245a6",
            &[
                "1 256 131072 EFI System",
                "2 131328 262144 Linux filesystem",
                "3 393472 1703675 Linux filesystem",
            ],
        );
        d.sector_size = Some(4096);
        let id = "11111111-2222-3333-4444-555555555555";
        f.mountlist = Found::Absent;
        row(&mut f, "/dev/vda1 /boot/efi vfat 524288 DF75-11F7");
        row(&mut f, &format!("/dev/vda2 /boot ext4 1048576 {id}"));
        row(&mut f, &format!("/dev/vda3 / ext4 6814700 {UROOT}"));
        line(&mut f, &format!("UUID={id} /boot ext4 defaults 2"));
        below(&mut f, "boot", 300);
        f.partitions = Found::Absent;
        f.mounts = Found::Absent;
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
        f
    }

    #[test]
    fn sectors_of_4096_bytes_are_counted_as_such() {
        let v = made(&four_k(), &[]);
        assert_eq!(
            at(&v, "/storage/disks/0/logical_sector_size").as_u64(),
            Some(4096)
        );
        let table = at(&v, "/storage/disks/0/partition_table");
        assert_eq!(table.get_u64("first_usable_lba"), Some(256));
        let p = at(&v, "/storage/disks/0/partitions/2");
        assert_eq!(p.get_u64("sectors"), Some(1_703_675));
        assert_eq!(p.u64_at(&["content", "blocks"]), Some(1_703_675));
        // Of an ESP that size FAT32 is only a guess here.
        assert_eq!(
            open(&v),
            [
                "efi_entry",
                "ext_features",
                "ext_inodes",
                "fat_bits",
                "not_known",
                "not_mounted"
            ]
        );
        assert_eq!(
            at(&v, "/boot/efi/entries/0/partition/start_lba").as_u64(),
            Some(256)
        );
    }

    #[test]
    fn no_block_is_smaller_than_a_sector() {
        let mut f = four_k();
        // An odd number, which can't be true there.
        free(&mut f, "/dev/vda2", "/boot", 988_715, 110_368, 823_051);
        let v = made(&f, &[]);
        let path = "/storage/disks/0/partitions/1/content/block_size";
        assert_eq!(at(&v, path).as_u64(), Some(4096));
        assert_ne!(from(&v, path), "log");
    }

    #[test]
    fn nvme_names() {
        let mut f = deb();
        let old = vda(&mut f).clone();
        *vda(&mut f) = fdisk::Disk {
            device: "/dev/nvme0n1".into(),
            parts: old
                .parts
                .iter()
                .map(|p| fdisk::Part {
                    device: p.device.replace("vda", "nvme0n1p"),
                    ..p.clone()
                })
                .collect(),
            ..old
        };
        let to = |s: &mut String| *s = s.replace("/dev/vda", "/dev/nvme0n1p");
        for r in here(&mut f.mountlist) {
            to(&mut r.device);
        }
        for r in here(&mut f.mounts) {
            to(&mut r.source);
        }
        for r in here(&mut f.swaps) {
            to(&mut r.path);
        }
        for r in here(&mut f.df) {
            to(&mut r.device);
        }
        for r in here(&mut f.df_inodes) {
            to(&mut r.device);
        }
        f.partitions = Found::Absent;
        if let Found::Here(c) = &mut f.config {
            c.loader_device = Some("/dev/nvme0n1".into());
        }
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features"]);
        let parts = at(&v, "/storage/disks/0/partitions/2/name");
        assert_eq!(parts.as_str(), Some("nvme0n1p3"));
    }

    type Change = fn(&mut Facts);

    #[test]
    fn what_the_log_and_the_records_say_must_agree() {
        let cases: Vec<(&str, Change, &str)> = vec![
            (
                "records_disagree",
                |f| vda(f).id = Some("11111111".into()),
                "--set vda.id=",
            ),
            (
                "records_disagree",
                |f| here(&mut f.partitions)[0].1 += 1,
                "--set vda.sectors=",
            ),
            (
                "records_disagree",
                |f| here(&mut f.partitions)[3].1 += 1,
                "vda3 is 13775872 KiB by fdisk, but 13775873 KiB by /proc/partitions",
            ),
            (
                "records_disagree",
                |f| here(&mut f.partitions)[2].0 = "vda4".into(),
                "fdisk in Mondo's log has vda2, but not vda4, which /proc/partitions there has",
            ),
            (
                "records_disagree",
                |f| here(&mut f.mountlist)[1].size = RowSize::Kib(5),
                "--set vda1.sectors=",
            ),
            (
                "records_disagree",
                |f| here(&mut f.mountlist)[2].size = RowSize::Kib(5),
                "",
            ),
            (
                "not_understood",
                |f| vda(f).parts[1].start = 4096,
                "vda1 and vda2 overlap",
            ),
            (
                "not_understood",
                |f| vda(f).parts[2].sectors = u64::MAX,
                "vda3",
            ),
            (
                "not_understood",
                |f| vda(f).sector_size = Some(520),
                "sector size",
            ),
            ("not_understood", |f| vda(f).id = None, ""),
            (
                "not_understood",
                |f| {
                    vda(f).fault = Some(NotUnderstood {
                        what: "the log's fdisk section".into(),
                        line: 9,
                        text: "?".into(),
                    });
                },
                "line 9",
            ),
            (
                "not_understood",
                |f| {
                    let d = vda(f).clone();
                    here(&mut f.fdisk).push(d);
                },
                "twice",
            ),
            (
                "disk_unreadable",
                |f| drop(here(&mut f.fdisk).remove(0)),
                "name the disk vda",
            ),
            (
                "disk_unreadable",
                |f| vda(f).table = Some(TableKind::Other("sun".into())),
                "sun",
            ),
            (
                "disk_unreadable",
                |f| drop(vda(f).parts.remove(1)),
                "name vda2",
            ),
        ];
        for (code, change, text) in cases {
            let mut f = deb();
            change(&mut f);
            if (code, text) == ("not_understood", "") {
                // The MBR has the signature too: that is enough.
                assert_eq!(open(&made(&f, &[])), ["ext_features"]);
                continue;
            }
            if text.is_empty() {
                // A swap that wasn't active: Mindi makes up its size.
                assert_eq!(stopped(&f, &[]).why.code, code);
                f.swaps = Found::Here(Vec::new());
                assert_eq!(open(&made(&f, &[])), ["ext_features", "not_known"]);
                continue;
            }
            refused(&f, &[], code, text);
        }
    }

    #[test]
    fn a_fault_on_a_disk_that_is_not_used_stops_nothing() {
        let mut f = deb();
        here(&mut f.fdisk)[1].fault = Some(NotUnderstood {
            what: "the log's fdisk section".into(),
            line: 40,
            text: "?".into(),
        });
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
    }

    #[test]
    fn a_whole_disk_with_a_file_system_is_refused() {
        let mut f = deb();
        here(&mut f.mounts).retain(|m| m.source != "/dev/vdb");
        row(&mut f, "/dev/vdb /srv ext4 12582912");
        below(&mut f, "srv", 3);
        refused(&f, &[], "whole_disk", "/dev/vdb is a whole disk");
    }

    #[test]
    fn a_type_that_fdisk_does_not_name_is_asked_for() {
        let mut f = rlvm();
        vda(&mut f).parts[1].kind = PartKind::Gpt("unknown".into());
        let s = stopped(&f, &[]);
        assert_eq!(s.why.code, "needs_answer");
        assert_eq!(s.needs.len(), 1);
        assert_eq!(s.needs[0].name, "vda2.type");
        assert_eq!(s.needs[0].offer.as_deref(), Some(LINUX));
        let set = "vda2.type=BC13C2FF-59E6-4262-A352-B275FD6F7172";
        let v = made(&f, &[set]);
        let kind = at(&v, "/storage/disks/0/partitions/1/type");
        assert_eq!(kind.as_str(), Some("bc13c2ff-59e6-4262-a352-b275fd6f7172"));
        // It fills a gap: nothing is overruled.
        assert_eq!(open(&v), ["xfs_features"]);
        refused(&f, &["vda2.type=0x83"], "usage", "a type is a GUID");
    }

    #[test]
    fn answers_overrule_the_log_and_say_so() {
        let f = deb();
        for (set, path, want) in [
            (
                "vda.id=DEADBEEF",
                "partition_table/disk_signature",
                "\"deadbeef\"",
            ),
            ("vda.sectors=33554433", "size_bytes", "17179869696"),
            ("vda3.sectors=27551743", "partitions/2/sectors", "27551743"),
            ("vda3.start=6000641", "partitions/2/start_lba", "6000641"),
            ("vda1.type=0x07", "partitions/0/type", "\"0x07\""),
        ] {
            let v = made(&f, &[set]);
            let path = format!("/storage/disks/0/{path}");
            assert_eq!(at(&v, &path).compact(), want, "{set}");
            assert_eq!(from(&v, &path), "user", "{set}");
            assert_eq!(open(&v), ["ext_features", "overruled"], "{set}");
        }
        // The same as the backup's: nothing is overruled.
        let v = made(
            &f,
            &["vda.id=6fbfc5db", "vda.table=dos", "vda.sector-size=512"],
        );
        assert_eq!(open(&v), ["ext_features"]);
        assert_eq!(v.arr_at(&["mondo", "answers"]).len(), 3);
        for (set, text) in [
            ("vda.table=gpt", "the log's table is dos"),
            (
                "vda.id=48334649-cf12-462e-ac15-9e95ec9245a6",
                "8 hex digits",
            ),
            (
                "vda1.uuid=48334649-cf12-462e-ac15-9e95ec9245a6",
                "on GPT only",
            ),
            ("vda3.sectors=99999999", "can't be made with these answers"),
            ("vda.sectors=18446744073709551615", "no disk is that big"),
            ("vda9.start=1", "nothing it could set"),
            ("boot.entry=debian", "nothing it could set"),
        ] {
            refused(&f, &[set], "usage", text);
        }
    }

    #[test]
    fn a_partition_can_be_given_its_own_guid() {
        let id = "48334649-cf12-462e-ac15-000000000001";
        let v = made(&ubuefi(), &[&format!("vda2.uuid={id}")]);
        let p = at(&v, "/storage/disks/0/partitions/1/uuid");
        assert_eq!(p.as_str(), Some(id));
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
    }

    #[test]
    fn grub_has_a_place_for_its_core_or_it_is_refused() {
        let mut f = rlvm();
        vda(&mut f).parts.remove(0);
        f.partitions = Found::Absent;
        refused(&f, &[], "bios_boot", "no BIOS boot partition");

        let mut f = deb();
        vda(&mut f).parts[0].start = 62;
        refused(&f, &[], "bios_boot", "starts at sector 62");

        // Debian's own GPT layout has it at sector 34.
        let mut f = rlvm();
        vda(&mut f).parts[0].start = 34;
        if let Found::Here(m) = &mut f.mbr {
            m.core_sector = 34;
        }
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["xfs_features"]);
        let first = at(&v, "/storage/disks/0/partition_table/first_usable_lba");
        assert_eq!(first.as_u64(), Some(34));
    }

    #[test]
    fn the_disk_with_grub_in_its_mbr_may_be_an_old_one() {
        // GRUB of another system on vdb, which has no part of this one.
        let mut f = deb();
        if let Found::Here(c) = &mut f.config {
            c.loader_device = Some("/dev/vdb".into());
        }
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["boot_disk", "ext_features"]);
        assert!(!at(&v, "/storage/disks/0/boot_code").is_null());
        // The answer settles it.
        let v = made(&f, &["boot.disk=vda"]);
        assert_eq!(open(&v), ["ext_features"]);
        refused(&f, &["boot.disk=vdb"], "usage", "no disk vdb");

        // An old GRUB on a data disk of an MBR of its own, where the core has
        // the same place: the disk isn't pulled in for it.
        let data = |files| {
            let mut f = two_disks(files);
            here(&mut f.fdisk)[1] = disk(
                "/dev/vdb",
                12_884_901_888,
                TableKind::Dos,
                "11223344",
                &["1 2048 2097152 83"],
            );
            if let Found::Here(c) = &mut f.config {
                c.loader_device = Some("/dev/vdb".into());
            }
            if let Found::Here(m) = &mut f.mbr {
                m.signature = 0x1122_3344;
            }
            f
        };
        let v = made(&data(0), &[]);
        assert_eq!(open(&v), ["boot_disk", "disk_left_out", "ext_features"]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 1);
        let v = made(&data(3), &[]);
        assert!(!at(&v, "/storage/disks/0/boot_code").is_null());
        assert!(at(&v, "/storage/disks/1/boot_code").is_null());
        let what = |v: &Value| {
            let all = v.arr_at(&["mondo", "open"]);
            let o = all.iter().find(|o| o.get_str("code") == Some("boot_disk"));
            let get = |k| o.unwrap().get_str(k).unwrap().to_string();
            (get("what"), o.unwrap().get("change").unwrap().compact())
        };
        let (says, change) = what(&v);
        assert!(
            says.contains("from vda") && says.contains("not from vdb"),
            "{says}"
        );
        assert_eq!(change, r#"["boot.disk=vdb"]"#);
        let v = made(&data(3), &["boot.disk=vdb"]);
        assert!(!at(&v, "/storage/disks/1/boot_code").is_null());
        assert!(!open(&v).contains(&"boot_disk"));
        // Also one that would be left out.
        let v = made(&data(0), &["boot.disk=vdb"]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 2);

        // Without room for GRUB beside /boot the record is right.
        let mut f = data(0);
        let first = &mut vda(&mut f).parts[0];
        (first.start, first.sectors) = (34, first.sectors + 2014);
        here(&mut f.mountlist)[1].size = RowSize::Kib(1_000_431);
        f.partitions = Found::Absent;
        let v = made(&f, &[]);
        assert!(!at(&v, "/storage/disks/1/boot_code").is_null());
        assert!(open(&v).contains(&"boot_disk"));
        assert!(what(&v).0.contains("from vdb"));

        // Where its core starts isn't where this disk has one.
        let mut f = rlvm();
        if let Found::Here(m) = &mut f.mbr {
            m.core_sector = 1;
        }
        assert_eq!(open(&made(&f, &[])), ["boot_disk", "xfs_features"]);
        let mut f = deb();
        f.mbr = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["boot_disk", "ext_features"]);
        assert_eq!(
            from(&v, "/storage/disks/0/partition_table/disk_signature"),
            "log"
        );
    }

    /// The last PV row alone, and no MBR: it was a panic.
    #[test]
    fn records_that_need_no_disk_are_refused() {
        let mut f = rlvm();
        here(&mut f.mountlist).retain(|r| r.mount == "lvm");
        f.mbr = Found::Absent;
        refused(&f, &[], "disk_unreadable", "no record names a disk");
        let mut f = ubuefi();
        here(&mut f.mountlist).clear();
        // By the log's mounts it would be `/`.
        f.mounts = Found::Absent;
        row(&mut f, "/dev/vda2 swap swap 125000");
        refused(&f, &[], "disk_unreadable", "no record names a disk");
    }

    #[test]
    fn grub_needs_room_in_its_partition() {
        let mut f = rlvm();
        vda(&mut f).parts[0].sectors = 61;
        f.partitions = Found::Absent;
        refused(&f, &[], "bios_boot", "too few for GRUB's core");
        vda(&mut f).parts[0].sectors = 62;
        assert_eq!(open(&made(&f, &[])), ["not_known", "xfs_features"]);
    }

    /// Mindi's `grep -w` finds `LABEL=data` in the line of `LABEL=data-old`.
    #[test]
    fn a_disk_is_needed_for_what_was_on_it_not_for_what_mindi_says() {
        for (other, mindis) in [
            ("/srv/old ext4 nofail", "/srv/old ext4 1048576"),
            ("none swap nofail", "none ext4 1048576"),
            // Of a swap that isn't in use Mindi makes up the size.
            ("none swap nofail", "swap swap 125000"),
        ] {
            let mut f = two_disks(500);
            here(&mut f.mountlist).pop();
            here(&mut f.fstab).pop();
            row(&mut f, &format!("/dev/vdb1 {mindis} data"));
            line(&mut f, &format!("LABEL=data-old {other}"));
            line(&mut f, "LABEL=data /srv ext4 defaults 2");
            mount(&mut f, "/dev/vdb1 /srv ext4 rw");
            let n = here(&mut f.fstab).len() - 1;
            for log in [true, false] {
                if !log {
                    f.mounts = Found::Absent;
                }
                let v = made(&f, &[]);
                let to = at(&v, &format!("/storage/fstab/{n}/resolves_to"));
                assert_eq!(to.as_str(), Some("vdb1"), "{mindis}");
                let c = at(&v, "/storage/disks/1/partitions/0/content");
                assert_eq!(c.get_str("type"), Some("ext4"), "{mindis}");
                assert!(notes(&v).contains(&"mount_point"), "{mindis}");
            }
        }
    }

    /// The same with `vgd-srv` in the line of `vgd-srv--old`.
    #[test]
    fn a_group_is_needed_for_what_was_on_it_not_for_what_mindi_says() {
        let mut f = rlvm();
        data_group(&mut f, "vgd", &["srv", "srv-old"]);
        for (lv, id) in [("srv", 1), ("srv--old", 2)] {
            let id = format!("11111111-2222-3333-4444-{id:012}");
            row(
                &mut f,
                &format!("/dev/mapper/vgd-{lv} /srv/old xfs lvm {id}"),
            );
        }
        line(&mut f, "/dev/mapper/vgd-srv--old /srv/old xfs defaults");
        line(&mut f, "/dev/mapper/vgd-srv /srv xfs defaults");
        below(&mut f, "srv", 500);
        let v = made(&f, &[]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 2);
        assert_eq!(open(&v), ["mount_empty", "not_known", "xfs_features"]);
        assert!(notes(&v).contains(&"mount_point"));
        // Without files anywhere on it, it is left out, by its own names.
        below(&mut f, "srv", 0);
        let v = made(&f, &[]);
        let all = v.arr_at(&["mondo", "open"]).iter();
        let mut all = all.filter(|o| o.get_str("code") == Some("disk_left_out"));
        let what = all.next().and_then(|o| o.get_str("what")).unwrap();
        assert!(what.contains("mounted at /srv, /srv/old"), "{what}");
    }

    #[test]
    fn a_swap_is_counted_in_pages() {
        // 1999870 KiB, of which the kernel can't use the last 2.
        let mut f = deb();
        vda(&mut f).parts[1].sectors = 3_999_740;
        f.partitions = Found::Absent;
        here(&mut f.mountlist)[2].size = RowSize::Kib(1_999_864);
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
        // What the file has is what is shown.
        here(&mut f.mountlist)[2].size = RowSize::Kib(1_999_860);
        let text = "but 1999860 KiB and the 4 of its header by mountlist.txt";
        refused(&f, &[], "records_disagree", text);
    }

    #[test]
    fn logical_partitions_have_no_gap() {
        let mut f = deb();
        let parts = [
            "*1 2048 1998848 83",
            "2 2000896 3999744 82",
            "3 6000640 27551744 83",
            "4 33552384 2048 5",
            "6 33553408 512 83",
        ];
        vda(&mut f).parts = disk("/dev/vda", 0, TableKind::Dos, "", &parts).parts;
        refused(&f, &[], "not_understood", "vda6 is there, but not vda5");
    }

    #[test]
    fn the_partitions_come_in_the_order_of_their_numbers() {
        let mut f = deb();
        vda(&mut f).parts.reverse();
        let v = made(&f, &[]);
        assert_eq!(
            at(&v, "/storage/disks/0/partitions/0/number").as_u64(),
            Some(1)
        );
        // The paths of the values are those of the finished layout.
        let path = "/storage/disks/0/partitions/0/bootable";
        assert_eq!(from(&v, path), "log");
        let all = v.arr_at(&["mondo", "values"]);
        for o in all {
            let path = o.get_str("path").unwrap();
            at(&v, path);
        }
    }

    #[test]
    fn grub_cfg_and_the_table_must_agree() {
        let mut f = deb();
        for g in f.grub_cfg.values_mut() {
            if let Found::Here(g) = g {
                g.modules = ["part_gpt".to_string()].into();
            }
        }
        refused(&f, &[], "records_disagree", "but gpt by grub.cfg");
    }
}
