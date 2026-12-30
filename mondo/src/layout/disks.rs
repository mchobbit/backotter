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
    // The layout has them by number, and their paths go by its order.
    let mut listed: Vec<_> = d.parts.iter().collect();
    listed.sort_by_key(|p| p.number);
    let mut parts = Vec::new();
    for (i, p) in listed.into_iter().enumerate() {
        let path = format!("{path}/partitions/{i}");
        parts.push(part(work, p, name, gpt, sector, &path)?);
    }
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
    use super::super::lvm::LvmGroup;
    use super::super::tables::Mbr;
    use super::super::testing::*;
    use super::*;
    use crate::json::Value;

    type Change = fn(&mut Facts);

    const SRV: &str = "11111111-2222-3333-4444-555555555555";
    const GUID: &str = "48334649-cf12-462e-ac15-9e95ec9245a6";
    /// Where most values are from, as `values` has it.
    const LOG: &str = "log, fdisk in Mondo's log";
    /// How `why` begins where that is odd.
    const ODD: &str = "not_understood: the log's fdisk section isn't understood";

    fn with(mut f: Facts, change: Change) -> Facts {
        change(&mut f);
        f
    }

    /// F with one ext4 of 1 GiB on a second disk, mounted at /srv, and FILES
    /// of it in the backup.
    fn srv_on(mut f: Facts, vdb: fdisk::Disk, files: u64) -> Facts {
        row(&mut f, &format!("/dev/vdb1 /srv ext4 1048576 {SRV}"));
        line(&mut f, &format!("UUID={SRV} /srv ext4 defaults 2"));
        below(&mut f, "srv", files);
        here(&mut f.fdisk)[1] = vdb;
        f.partitions = Found::Absent;
        f
    }

    fn two_disks(files: u64) -> Facts {
        let parts = ["1 2048 2097152 Linux filesystem"];
        let id = "aaaaaaaa-2222-3333-4444-555555555555";
        let vdb = disk("/dev/vdb", 12 << 30, TableKind::Gpt, id, &parts);
        srv_on(deb(), vdb, files)
    }

    /// F with a GRUB of another system in the MBR of the data disk `vdb`: that
    /// is the disk Mondo names.
    fn old_grub(f: Facts, files: u64) -> Facts {
        let parts = ["1 2048 2097152 83"];
        let vdb = disk("/dev/vdb", 12 << 30, TableKind::Dos, "11223344", &parts);
        let mut f = srv_on(f, vdb, files);
        loader(&mut f, "/dev/vdb");
        let mbr = mbr(&mut f);
        (mbr.signature, mbr.core_sector) = (0x1122_3344, 1);
        f
    }

    fn mbr(f: &mut Facts) -> &mut Mbr {
        match &mut f.mbr {
            Found::Here(m) => m,
            _ => unreachable!(),
        }
    }

    fn loader(f: &mut Facts, device: &str) {
        here(&mut f.config).loader_device = Some(device.into());
    }

    fn row_of<'a>(f: &'a mut Facts, device: &str) -> &'a mut MountRow {
        let mut rows = here(&mut f.mountlist).iter_mut();
        rows.find(|r| r.device == device).unwrap()
    }

    fn kernel_kib(f: &mut Facts, name: &str, kib: u64) {
        let all = here(&mut f.partitions);
        all.retain(|(n, _)| n != name);
        all.push((name.into(), kib));
    }

    fn unread(line: u32) -> NotUnderstood {
        NotUnderstood {
            what: "the log's fdisk section".into(),
            line,
            text: "?".into(),
        }
    }

    /// Code and text of why there is no layout, without what can still be done.
    fn why(f: &Facts, set: &[&str]) -> String {
        let why = stopped(f, set).why;
        let text = why.text.split(".  The files in the backup can").next();
        format!("{}: {}", why.code, text.unwrap())
    }

    /// What the user is asked for: name, why and offer.
    fn asked(f: &Facts) -> Vec<(String, String, Option<String>)> {
        let needs = stopped(f, &[]).needs.into_iter();
        needs.map(|n| (n.name, n.why, n.offer)).collect()
    }

    /// Each disk of the layout as `NAME BYTES/SECTOR TABLE ID`, a `*` before the
    /// one with GRUB, and its partitions as `NAME START+SECTORS TYPE`, a `*`
    /// before an active one.
    fn drawn(v: &Value) -> Vec<String> {
        // autorewritten
        let star_if = |is: bool| if is { "*" } else { "" };
        let get = |v: &Value, path: &str| at(v, path).compact().trim_matches('"').to_string();
        let mut out = Vec::new();
        for d in v.arr_at(&["storage", "disks"]) {
            let star = star_if(!at(d, "/boot_code").is_null());
            let [name, bytes, sector] =
                ["/name", "/size_bytes", "/logical_sector_size"].map(|p| get(d, p));
            let table = at(d, "/partition_table");
            let kind = get(table, "/type");
            let id = table.get_str("disk_guid");
            let id = id.or(table.get_str("disk_signature")).unwrap();
            out.push(format!("{star}{name} {bytes}/{sector} {kind} {id}"));
            for p in d.arr_at(&["partitions"]) {
                let star = star_if(get(p, "/bootable") == "true");
                let [name, start, sectors, kind] =
                    ["/name", "/start_lba", "/sectors", "/type"].map(|k| get(p, k));
                out.push(format!("{star}{name} {start}+{sectors} {kind}"));
            }
        }
        out
    }

    /// The names in `drawn`, of the disks alone.
    fn disks(f: &Facts, set: &[&str]) -> Vec<String> {
        let all = drawn(&made(f, set)).into_iter();
        let all = all.filter(|d| d.contains('/'));
        all.map(|d| d.split(' ').next().unwrap().into()).collect()
    }

    /// The values of the disk I as `PATH: FROM, SOURCE, CHECKED BY`, in their order,
    /// without those of file systems.
    fn values(v: &Value, i: usize) -> Vec<String> {
        // autorewritten
        let disk = format!("/storage/disks/{i}/");
        let mut out = Vec::new();
        for o in v.arr_at(&["mondo", "values"]) {
            let get = |key| o.get_str(key).unwrap();
            let Some(path) = get("path").strip_prefix(&disk) else {
                continue;
            };
            if path.contains("content") {
                continue;
            }
            let mut text = format!("{path}: {}, {}", get("from"), get("source"));
            for by in o.arr_at(&["checked_by"]) {
                text = format!("{text}, {}", by.as_str().unwrap());
            }
            out.push(text);
        }
        out
    }

    /// What `values` has of PATH on the first disk, the last one.
    #[track_caller]
    fn source(v: &Value, path: &str) -> String {
        let path = format!("{path}: ");
        let all = values(v, 0).into_iter().rev();
        let mut all = all.filter_map(|o| o.strip_prefix(&path).map(Into::into));
        all.next().unwrap_or_else(|| panic!("no {path}"))
    }

    /// All of V's open point CODE.
    #[track_caller]
    fn point(v: &Value, code: &str) -> String {
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let o = all.find(|o| o.get_str("code") == Some(code)).unwrap();
        let text = ["level", "kind", "from", "source", "what", "why", "risk"];
        let mut text = text.map(|k| o.get_str(k).unwrap().to_string()).to_vec();
        text.extend(["paths", "change"].map(|k| o.get(k).unwrap().compact()));
        text.join("\n")
    }

    fn what_of_boot(f: &Facts) -> String {
        told(&made(f, &[]), "boot_disk", "what").into()
    }

    /// The notes about disks that are left out.
    fn left(f: &Facts) -> Vec<String> {
        let v = made(f, &[]);
        let all = v.arr_at(&["mondo", "notes"]).iter();
        let all = all.filter(|n| n.get_str("code") == Some("disk_left_out"));
        all.map(|n| n.get_str("text").unwrap().into()).collect()
    }

    // ---- a disk, its table, the names

    #[test]
    fn names_are_taken_apart_as_the_kernel_makes_them() {
        // autorewritten
        for (name, disk, number) in [
            ("vda2", "vda", 2),
            ("sdaa12", "sdaa", 12),
            ("nvme0n1p3", "nvme0n1", 3),
            ("mmcblk0p1", "mmcblk0", 1),
            ("md0p1", "md0", 1),
            ("sdp1", "sdp", 1),
            ("p1", "p", 1),
            ("vda4294967295", "vda", u32::MAX),
        ] {
            assert_eq!(split(name), Some((disk, number)), "{name}");
            assert_eq!(part_name(disk, number), name);
        }
        assert_eq!(split("vda02"), Some(("vda", 2)));
        assert_eq!(part_name("a1b", 2), "a1b2");
        let whole = "vda vda0 nvme0n1 nvme0n1p nvme0n1p0 mmcblk0 loop0 ram1 md1 sr1 fd1 zram1 nbd1 \
                     dm-3 zd16 pmem1";
        let none = "mapper/x1 VDA1 vd-a1 1 vda4294967296";
        for name in whole.split(' ').chain(none.split(' ')).chain([""]) {
            assert_eq!(split(name), None, "{name}");
        }
    }

    /// A disk of 1000 sectors with PARTS as `NUMBER START SECTORS [TYPE [GUID]]`, by
    /// default Linux.
    fn small(gpt: bool, sector: u64, parts: &[&str]) -> Disk {
        // autorewritten
        let part = |text: &&str| {
            let w: Vec<&str> = text.split(' ').collect();
            let n = |i: usize| w[i].parse::<u64>().unwrap();
            Part {
                name: part_name("vda", u32::try_from(n(0)).unwrap()),
                number: u32::try_from(n(0)).unwrap(),
                start: n(1),
                sectors: n(2),
                kind: w.get(3).map_or("0x83", |k| k).into(),
                active: false,
                uuid: w.get(4).map(ToString::to_string),
                label: None,
            }
        };
        Disk {
            name: "vda".into(),
            bytes: 1000 * sector,
            sector,
            gpt,
            id: String::new(),
            model: None,
            parts: parts.iter().map(part).collect(),
            grub: false,
        }
    }

    #[test]
    fn a_partition_is_where_the_table_has_room() {
        // autorewritten
        for (gpt, sector, fits, not) in [
            (false, 512, "1 1 999", ["1 0 9", "1 1 1000", "1 100 0"]),
            (false, 4096, "1 1 999", ["1 0 9", "1 1 1000", "1 100 0"]),
            (true, 512, "1 34 933", ["1 33 9", "1 34 934", "1 100 0"]),
            (true, 4096, "1 6 989", ["1 5 9", "1 6 990", "1 100 0"]),
        ] {
            assert_eq!(small(gpt, sector, &[fits]).impossible(), None);
            for part in not {
                let why = small(gpt, sector, &[part]).impossible().unwrap();
                assert_eq!(why, "vda1 isn't on the disk", "{gpt} {sector} {part}");
            }
        }
        // A disk that GPT itself has no room on.
        let mut d = small(true, 512, &["1 34 1"]);
        d.bytes = 20 * 512;
        assert_eq!(d.impossible().unwrap(), "vda1 isn't on the disk");
        // An MBR has 32 bits for a sector.
        let mut d = small(false, 512, &["1 1 4294967294"]);
        d.bytes = 1 << 50;
        assert_eq!(d.impossible(), None);
        d.parts[0].sectors += 1;
        let far = "vda1 is too far out for an MBR";
        assert_eq!(d.impossible().unwrap(), far);
        d.gpt = true;
        d.parts[0].start = 34;
        assert_eq!(d.impossible(), None);
    }

    #[test]
    fn tables_that_cannot_be() {
        // autorewritten
        for case in [
            "gpt: 128 34 9 => fine",
            "gpt: 129 34 9 => vda129 has the number 129",
            "mbr: 0 34 9 => vda0 has the number 0",
            "mbr: 61 34 9 => vda61 has the number 61",
            "mbr: 1 1 18446744073709551615 => vda1 is too big for any disk",
            "mbr: 1 18446744073709551614 1 => vda1 isn't on the disk",
            // The first fault of the first partition that has one.
            "gpt: 1 34 9, 129 0 0 => vda129 isn't on the disk",
            "gpt: 129 34 9, 1 0 0 => vda129 has the number 129",
            "mbr: 1 34 9, 61 50 9, 2 0 9 => vda61 has the number 61",
            "gpt: 1 34 9, 1 50 9 => vda1 is there twice",
            // A GUID is one partition's alone; not to have one is no fault.
            "gpt: 1 40 9 x a, 2 50 9 x b, 3 60 9, 4 70 9 => fine",
            "gpt: 1 40 9 x a, 2 50 9 x b, 3 60 9 x b => vda2 isn't the only one with its GUID",
            "gpt: 1 40 9 x a, 1 50 9 x a => vda1 isn't the only one with its GUID",
            "gpt: 1 40 9 x a, 2 50 9, 2 60 9 x b => vda2 is there twice",
            // Side by side, and in any order.
            "gpt: 2 50 10, 1 40 10, 3 60 10 => fine",
            "gpt: 1 50 11, 2 40 10, 3 60 10 => vda1 and vda3 overlap",
            "gpt: 1 40 11, 2 50 10 => vda1 and vda2 overlap",
            "gpt: 1 40 10, 2 40 10 => vda1 and vda2 overlap",
            "gpt: 1 40 9, 2 47 9, 3 55 9 => vda1 and vda2 overlap",
            // An extended one, and what is in it and beside it.
            "mbr: 1 10 90, 2 100 100 0x05, 5 101 9, 6 111 89 => fine",
            "mbr: 2 100 100 0x0f, 5 100 9 => vda5 isn't in an extended partition",
            "mbr: 2 100 100 0x85, 5 150 51 => vda5 isn't in an extended partition",
            "mbr: 5 150 5 => vda5 isn't in an extended partition",
            "gpt: 5 150 5 => fine",
            "mbr: 4 100 100 0x05, 5 101 9, 6 110 9 => vda5 and vda6 overlap",
            "mbr: 4 100 100 0x05, 5 150 9, 6 101 9 => fine",
            "mbr: 4 100 100 0x05, 6 101 9 => vda6 is there, but not vda5",
            "mbr: 4 100 100 0x05, 7 101 9, 5 120 9 => vda7 is there, but not vda6",
            "mbr: 1 10 9 0x05, 2 30 9 0x0f => it has two extended partitions",
            "mbr: 1 10 91, 2 100 100 0x05 => vda1 and vda2 overlap",
            "mbr: 2 100 100 0x05, 3 120 9 => vda3 and vda2 overlap",
            "mbr: 2 100 100 0x05, 3 199 9 => vda3 and vda2 overlap",
            "mbr: 2 100 100 0x05, 3 200 9 => fine",
            // Which of these wins.
            "mbr: 1 100 9, 2 100 9, 3 100 9 0x05, 4 1 1 0x05, 6 102 1 => vda6 is there, but not vda5",
            "mbr: 1 10 9, 2 10 9, 3 30 9 0x05, 4 50 9 0x05 => it has two extended partitions",
            "mbr: 1 10 9, 2 10 9, 3 30 9 0x05, 4 30 9 => vda4 and vda3 overlap",
        ] {
            let (table, why) = case.split_once(" => ").unwrap();
            let (kind, parts) = table.split_once(": ").unwrap();
            let parts: Vec<&str> = parts.split(", ").collect();
            let is = small(kind == "gpt", 512, &parts).impossible();
            assert_eq!(is.as_deref().unwrap_or("fine"), why, "{table}");
        }
        let mut d = small(false, 512, &["4 100 100 0x05", "6 101 9"]);
        d.name = "nvme0n1".into();
        let why = "nvme0n1p6 is there, but not nvme0n1p5";
        assert_eq!(d.impossible().unwrap(), why);
    }

    /// Numbers up to 60, as sfdisk has them on an MBR.
    #[test]
    fn an_mbr_has_so_many_partitions() {
        for (last, why) in [(60, None), (61, Some("vda61 has the number 61"))] {
            let logical = (5..=last).map(|n| format!("{n} {} 1", 100 + 2 * n));
            let mut parts = vec!["1 100 900 0x05".to_string()];
            parts.extend(logical);
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            assert_eq!(small(false, 512, &parts).impossible().as_deref(), why);
        }
    }

    #[test]
    fn what_a_disk_says_of_itself() {
        // autorewritten
        let mut d = small(true, 512, &["1 4096 9", "3 50 9", "2 60 9"]);
        d.bytes += 511;
        assert_eq!(d.sectors(), 1000);
        assert_eq!(d.first_usable(), Some(50));
        d.parts.remove(1);
        d.parts.remove(1);
        assert_eq!(d.first_usable(), Some(2048));
        assert_eq!(small(true, 4096, &[]).first_usable(), Some(256));
        assert_eq!(small(false, 512, &["1 50 9"]).first_usable(), None);

        let mut d = small(true, 512, &["1 40 9", "3 50 9", "2 60 9"]);
        assert!(d.bios_boot().is_none());
        for i in [1, 2] {
            d.parts[i].kind = BIOS_BOOT.into();
        }
        assert_eq!(d.bios_boot().unwrap().number, 3);
    }

    #[test]
    fn what_is_empty_by_right() {
        // autorewritten
        let of = |kind: &str| {
            let d = small(true, 512, &[&format!("1 40 9 {kind}")]);
            (d.parts[0].extended(), d.parts[0].no_content())
        };
        for kind in ["0x05", "0x0f", "0x85"] {
            assert_eq!(of(kind), (true, true), "{kind}");
        }
        let prep = "9e1a2d38-c612-4316-aa26-8b49521e5a8b";
        let reserved = "e3c9e316-0b5c-4db8-817d-f92df00215ae";
        for kind in [BIOS_BOOT, prep, reserved] {
            assert_eq!(of(kind), (false, true), "{kind}");
        }
        for kind in ["0x83", ESP] {
            assert_eq!(of(kind), (false, false), "{kind}");
        }
    }

    // ---- the real machines, whole

    #[test]
    fn the_real_machines_are_drawn_as_they_were() {
        // autorewritten
        let deb = made(&deb(), &[]);
        assert_eq!(
            drawn(&deb),
            [
                "*vda 17179869184/512 dos 6fbfc5db",
                "*vda1 2048+1998848 0x83",
                "vda2 2000896+3999744 0x82",
                "vda3 6000640+27551744 0x83",
            ]
        );
        let both = "mountlist, /proc/partitions";
        let mut want = vec![
            format!("logical_sector_size: {LOG}"),
            format!("size_bytes: {LOG}, /proc/partitions"),
            format!("partition_table/type: {LOG}, grub.cfg"),
            "partition_table/disk_signature: record, BOOTLOADER.MBR, fdisk".into(),
        ];
        for i in 0..3 {
            want.push(format!("partitions/{i}/start_lba: {LOG}"));
            want.push(format!("partitions/{i}/sectors: {LOG}, {both}"));
            want.push(format!("partitions/{i}/type: {LOG}"));
            want.push(format!("partitions/{i}/bootable: {LOG}"));
        }
        let grub = "boot_code/kind: record, bootloader.device and BOOTLOADER.MBR";
        want.push(grub.into());
        assert_eq!(values(&deb, 0), want);

        let rlvm = made(&rlvm(), &[]);
        assert_eq!(
            drawn(&rlvm),
            [
                "*vda 17179869184/512 gpt 38593463-1ce1-4f69-b7fd-dc78158014ff".into(),
                format!("vda1 2048+2048 {BIOS_BOOT}"),
                "vda2 4096+2097152 bc13c2ff-59e6-4262-a352-b275fd6f7172".into(),
                format!("vda3 2101248+31451136 {LVM}"),
            ]
        );
        let mut want = vec![
            format!("logical_sector_size: {LOG}"),
            format!("size_bytes: {LOG}, /proc/partitions"),
            format!("partition_table/type: {LOG}, grub.cfg"),
            format!("partition_table/disk_guid: {LOG}"),
        ];
        for (i, by) in ["/proc/partitions", both, both].iter().enumerate() {
            want.push(format!("partitions/{i}/start_lba: {LOG}"));
            want.push(format!("partitions/{i}/sectors: {LOG}, {by}"));
            want.push(format!("partitions/{i}/type: {LOG}"));
        }
        want.push(grub.into());
        assert_eq!(values(&rlvm, 0), want);

        // UEFI: no disk has boot code.
        let ubuefi = made(&ubuefi(), &[]);
        assert_eq!(
            drawn(&ubuefi),
            [
                format!("vda 17179869184/512 gpt {GUID}"),
                format!("vda1 2048+1562624 {ESP}"),
                format!("vda2 1564672+31987712 {LINUX}"),
            ]
        );
        assert!(!open(&ubuefi).contains(&"boot_disk"));
    }

    /// The farm's debian13-4kn.
    fn four_k() -> Facts {
        // autorewritten
        let mut f = ubuefi();
        let parts = [
            "1 256 131072 EFI System",
            "2 131328 262144 Linux filesystem",
            "3 393472 1703675 Linux filesystem",
        ];
        *vda(&mut f) = disk("/dev/vda", 8 << 30, TableKind::Gpt, GUID, &parts);
        vda(&mut f).sector_size = Some(4096);
        f.mountlist = Found::Absent;
        row(&mut f, "/dev/vda1 /boot/efi vfat 524288 DF75-11F7");
        row(&mut f, &format!("/dev/vda2 /boot ext4 1048576 {SRV}"));
        row(&mut f, &format!("/dev/vda3 / ext4 6814700 {UROOT}"));
        line(&mut f, &format!("UUID={SRV} /boot ext4 defaults 2"));
        below(&mut f, "boot", 300);
        f.partitions = Found::Absent;
        f.mounts = Found::Absent;
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
        f
    }

    #[test]
    fn sectors_of_4096_bytes_are_counted_as_such() {
        // autorewritten
        let v = made(&four_k(), &[]);
        assert_eq!(
            drawn(&v),
            [
                format!("vda 8589934592/4096 gpt {GUID}"),
                format!("vda1 256+131072 {ESP}"),
                format!("vda2 131328+262144 {LINUX}"),
                format!("vda3 393472+1703675 {LINUX}"),
            ]
        );
        assert_eq!(source(&v, "size_bytes"), LOG);
        let table = at(&v, "/storage/disks/0/partition_table");
        assert_eq!(table.get_u64("first_usable_lba"), Some(256));
        let blocks = "/storage/disks/0/partitions/2/content/blocks";
        assert_eq!(at(&v, blocks).as_u64(), Some(1_703_675));
        let entry = at(&v, "/boot/efi/entries/0/partition/start_lba");
        assert_eq!(entry.as_u64(), Some(256));
        // Of an ESP that size FAT32 is only a guess here.
        let want = "efi_entry ext_features ext_inodes fat_bits not_known not_mounted";
        assert_eq!(open(&v).join(" "), want);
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
    fn a_disk_whose_name_ends_in_a_digit() {
        // autorewritten
        let mut f = deb();
        let mut names: Vec<&mut String> = Vec::new();
        names.extend(here(&mut f.mountlist).iter_mut().map(|r| &mut r.device));
        names.extend(here(&mut f.mounts).iter_mut().map(|m| &mut m.source));
        names.extend(here(&mut f.swaps).iter_mut().map(|s| &mut s.path));
        names.extend(here(&mut f.df).iter_mut().map(|r| &mut r.device));
        names.extend(here(&mut f.df_inodes).iter_mut().map(|r| &mut r.device));
        let vda = &mut here(&mut f.fdisk)[0];
        vda.device = "/dev/nvme0n1".into();
        names.extend(vda.parts.iter_mut().map(|p| &mut p.device));
        for name in names {
            *name = name.replace("/dev/vda", "/dev/nvme0n1p");
        }
        f.partitions = Found::Absent;
        loader(&mut f, "/dev/nvme0n1");
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features"]);
        assert_eq!(drawn(&v)[0], "*nvme0n1 17179869184/512 dos 6fbfc5db");
        assert_eq!(drawn(&v)[3], "nvme0n1p3 6000640+27551744 0x83");
        // On the disk `nvme0n1p` the partition 1 has the same name: the last one counts.
        let parts = ["1 2048 1998848 5"];
        let other = disk("/dev/nvme0n1p", 1 << 30, TableKind::Dos, "55667788", &parts);
        here(&mut f.fdisk).push(other);
        let text = "what is on nvme0n1p1 is ext4 by mountlist.txt, but an extended partition";
        refused(&f, &["nvme0n1p.use=yes"], "records_disagree", text);
    }

    #[test]
    fn logical_partitions_keep_their_numbers_and_places() {
        // autorewritten
        let mut f = deb();
        let parts = [
            "*1 2048 1998848 83",
            "2 2000896 3999744 82",
            "3 6000640 20000000 83",
            "4 26001408 7000000 5",
            "5 26003456 2097152 83",
            "6 28102656 1000 83",
        ];
        vda(&mut f).parts = disk("/dev/vda", 0, TableKind::Dos, "", &parts).parts;
        f.partitions = Found::Absent;
        for r in here(&mut f.mountlist) {
            r.size = RowSize::Unknown;
        }
        row(&mut f, &format!("/dev/vda5 /home ext4 1048576 {SRV}"));
        line(&mut f, &format!("UUID={SRV} /home ext4 defaults 2"));
        below(&mut f, "home", 5);
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
        // The kernel shows the extended one as 1 KiB.
        kernel_kib(&mut f, "vda4", 1);
        kernel_kib(&mut f, "vda5", 1_048_576);
        let v = made(&f, &[]);
        assert_eq!(
            drawn(&v)[4..],
            [
                "vda4 26001408+7000000 0x05",
                "vda5 26003456+2097152 0x83",
                "vda6 28102656+1000 0x83",
            ]
        );
        assert_eq!(source(&v, "partitions/3/sectors"), LOG);
        let both = format!("{LOG}, mountlist, /proc/partitions");
        assert_eq!(source(&v, "partitions/4/sectors"), both);
        // The extended one is empty by right, vda6 isn't.
        let want = ["empty_partition", "ext_features", "ext_inodes", "not_known"];
        assert_eq!(open(&v), want);
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let empty = all.find(|o| o.get_str("code") == Some("empty_partition"));
        assert_eq!(empty.unwrap().arr_at(&["paths"]).len(), 1);

        vda(&mut f).parts[4].start = 34_000_000;
        assert_eq!(why(&f, &[]), format!("{ODD}: vda: vda5 isn't on the disk"));
    }

    #[test]
    fn the_partitions_come_in_the_order_of_their_numbers() {
        // autorewritten
        let mut f = deb();
        vda(&mut f).parts.reverse();
        let v = made(&f, &["vda3.start=6000641"]);
        assert_eq!(drawn(&v)[3], "vda3 6000641+27551744 0x83");
        assert_eq!(source(&v, "partitions/2/start_lba"), "user, --set");
        assert_eq!(source(&v, "partitions/0/start_lba"), LOG);
        // Nothing else tells in which order fdisk had them either.
        for set in [&[][..], &["vda1.start=2047", "vda3.start=6000641"]] {
            assert_eq!(made(&f, set).pretty(), made(&deb(), set).pretty());
        }
    }

    // ---- which disks are made

    #[test]
    fn a_second_disk_with_files_is_made_too() {
        // autorewritten
        let v = made(&two_disks(7), &[]);
        assert_eq!(
            drawn(&v)[4..],
            [
                "vdb 12884901888/512 gpt aaaaaaaa-2222-3333-4444-555555555555".to_string(),
                format!("vdb1 2048+2097152 {LINUX}"),
            ]
        );
        let to = at(&v, "/storage/fstab/5/resolves_to");
        assert_eq!(to.as_str(), Some("vdb1"));
        assert_eq!(open(&v), ["ext_features", "ext_inodes", "not_known"]);
        // With two tables grub.cfg may mean the other's.
        assert_eq!(source(&v, "partition_table/type"), LOG);
        let want = [
            format!("logical_sector_size: {LOG}"),
            format!("size_bytes: {LOG}"),
            format!("partition_table/type: {LOG}"),
            format!("partition_table/disk_guid: {LOG}"),
            format!("partitions/0/start_lba: {LOG}"),
            format!("partitions/0/sectors: {LOG}, mountlist"),
            format!("partitions/0/type: {LOG}"),
        ];
        assert_eq!(values(&v, 1), want);
    }

    #[test]
    fn a_data_disk_that_is_not_in_the_backup_is_left_out() {
        // autorewritten
        let f = two_disks(0);
        let v = made(&f, &[]);
        assert_eq!(drawn(&v), drawn(&made(&deb(), &[])));
        assert_eq!(open(&v), ["disk_left_out", "ext_features"]);
        assert_eq!(
            point(&v, "disk_left_out"),
            "start\nleft_out\nrecord\nmountlist.txt\n\
             the disk vdb (12 GiB) isn't made: it was mounted at /srv\n\
             nothing on it is in the backup\n\
             the restored system waits for it at boot, and may stop there: put nofail into its \
             line in /etc/fstab before the first start.  What was on it isn't in this backup.  \
             With vdb.use=yes it is made, empty\n\
             [\"/storage/fstab/5/resolves_to\"]\n[\"vdb.use=yes\"]"
        );
        assert!(at(&v, "/storage/fstab/5/resolves_to").is_null());
        assert_eq!(left(&f), [""; 0]);

        assert_eq!(disks(&f, &["vdb.use=yes"]), ["*vda", "vdb"]);
        let want = ["ext_features", "ext_inodes", "mount_empty", "not_known"];
        assert_eq!(open(&made(&f, &["vdb.use=yes"])), want);

        // Who says so himself isn't told of it, nor among what is said of another.
        let mut three = f.clone();
        row(&mut three, "/dev/vdc1 /opt ext4 1000");
        line(&mut three, "/dev/vdc1 /opt ext4 defaults 2");
        let other = point(&made(&three, &["vdc.use=no"]), "disk_left_out");
        assert_eq!(other, point(&v, "disk_left_out"));
        assert_eq!(disks(&f, &["vdb.use=no"]), ["*vda"]);
        let v = made(&f, &["vdb.use=no"]);
        assert_eq!(open(&v), ["ext_features"]);
        assert!(!notes(&v).contains(&"disk_left_out"));
    }

    /// debian13-old's `/home`: made empty, and it was.
    #[test]
    fn what_was_empty_before_isnt_called_lost() {
        // autorewritten
        const LOST: &str = "what was there is lost: ";
        const PERHAPS: &str = "if something was there, it is lost: ";
        // What is said of /srv of the type KIND with USED inodes, where who made the backup
        // excluded EXCLUDED.
        let of = |kind: &str, used: Option<u64>, excluded: Option<&str>| {
            let mut f = two_disks(0);
            row_of(&mut f, "/dev/vdb1").format = kind.into();
            here(&mut f.fstab)[5].fstype = kind.into();
            f.exclude = excluded.map(Into::into);
            if let Some(used) = used {
                inodes(&mut f, "/dev/vdb1", 65536, used);
            }
            let v = made(&f, &["vdb.use=yes"]);
            let mut notes = v.arr_at(&["mondo", "notes"]).iter();
            if let Some(n) = notes.find(|n| n.get_str("code") == Some("was_empty")) {
                assert!(!open(&v).contains(&"mount_empty"));
                return n.get_str("text").unwrap().to_string();
            }
            let part = |key| told(&v, "mount_empty", key);
            assert_eq!(part("what"), "vdb1 (/srv) gets a new, empty file system");
            format!("{}: {}", part("risk"), part("why"))
        };
        let looked = Some("/mnt/work");
        for (kind, used) in [("ext4", 11), ("ext2", 11), ("xfs", 3)] {
            let was = format!(
                "vdb1 (/srv) is made empty, as it was: `df -i` in Mondo's log shows no more \
                 inodes in use there than an empty {kind} has"
            );
            assert_eq!(of(kind, Some(used), looked), was);
        }
        // In the middle: whether it was one of the user's or the file system's own.
        let may = "It may have been empty: `df -i` in Mondo's log shows";
        let some = "There were some: `df -i` in Mondo's log shows";
        for (kind, used, risk, why) in [
            ("ext4", 12, PERHAPS, may),
            ("ext4", 13, PERHAPS, may),
            ("xfs", 4, PERHAPS, may),
            ("xfs", 6, PERHAPS, may),
            ("ext4", 14, LOST, some),
            ("ext3", 12, LOST, some),
            ("xfs", 7, LOST, some),
        ] {
            let text = of(kind, Some(used), looked);
            assert!(text.starts_with(risk), "{text}");
            assert!(text.contains(&format!("{why} {used} ")), "{text}");
        }
        // Nothing shows it; Mondo didn't look; or nobody knows whether it did: `lost+found`
        // may have been removed and a file made.
        let nothing = "and nothing shows whether there were any";
        let not_looked = "it was mounted, but excluded when";
        for (kind, used, excluded, why) in [
            ("ext4", None, looked, nothing),
            ("vfat", Some(0), looked, nothing),
            ("ext4", Some(11), Some("|/srv"), not_looked),
            ("ext4", Some(11), None, ""),
        ] {
            let text = of(kind, used, excluded);
            assert!(text.starts_with(PERHAPS), "{text}");
            assert!(text.contains(why), "{text}");
        }
    }

    #[test]
    fn what_was_on_a_disk_that_is_left_out() {
        // autorewritten
        for (rows, had) in [
            ("vdb1 swap", "it had swap"),
            ("vdb1 none", "it had no mount point"),
            (
                "vdb1 /srv, vdb2 swap",
                "it was mounted at /srv, and had swap",
            ),
            (
                "vdb2 /srv, vdb1 /a\\b, vdb3 none",
                "it was mounted at /srv, /a\\\\b",
            ),
        ] {
            let mut f = two_disks(0);
            here(&mut f.mountlist).pop();
            for r in rows.split(", ") {
                row(&mut f, &format!("/dev/{r} ext4 1000"));
            }
            let what = format!("the disk vdb (12 GiB) isn't made: {had}");
            assert_eq!(told(&made(&f, &[]), "disk_left_out", "what"), what);
        }
        // The log doesn't have it.
        let f = with(two_disks(0), |f| drop(here(&mut f.fdisk).remove(1)));
        let what = "the disk vdb isn't made: it was mounted at /srv";
        assert_eq!(told(&made(&f, &[]), "disk_left_out", "what"), what);
    }

    /// Whether the system waits for it at boot is in fstab.
    #[test]
    fn a_disk_left_out_is_worse_where_the_boot_waits_for_it() {
        // autorewritten
        let waits = "the restored system waits for it at boot, and may stop there: put nofail \
                     into its line in /etc/fstab before the first start.  ";
        let lost = "What was on it isn't in this backup";
        let level_and_risk = |f: &Facts| {
            let v = made(f, &[]);
            let get = |key| told(&v, "disk_left_out", key).to_string();
            (get("level"), get("risk"))
        };
        for (options, level, first) in [
            ("defaults", "start", waits),
            ("defaults,nofail", "loss", ""),
            ("noauto", "loss", ""),
        ] {
            let mut f = two_disks(0);
            here(&mut f.fstab)[5].options = options.into();
            let risk = format!("{first}{lost}.  With vdb.use=yes it is made, empty");
            assert_eq!(level_and_risk(&f), (level.into(), risk));
            // A group that no record has a disk of is told of alike.
            let mut f = deb();
            row(&mut f, "/dev/mapper/data-all /data ext4 lvm");
            line(&mut f, &format!("/dev/data/all /data ext4 {options} 2"));
            let what = "the volume group data isn't made";
            assert_eq!(told(&made(&f, &[]), "disk_left_out", "what"), what);
            assert_eq!(level_and_risk(&f), (level.into(), format!("{first}{lost}")));
        }
        // No line names it.
        let f = with(two_disks(0), |f| drop(here(&mut f.fstab).pop()));
        assert_eq!(level_and_risk(&f).0, "loss");
        // Two do.
        let mut f = two_disks(0);
        row(&mut f, "/dev/vdb2 /opt ext4 1000");
        line(&mut f, "/dev/vdb2 /opt ext4 defaults 2");
        let (_, risk) = level_and_risk(&f);
        assert!(
            risk.contains("put nofail into each of its lines in"),
            "{risk}"
        );
    }

    #[test]
    fn a_disk_that_is_needed_cannot_be_left_out() {
        // autorewritten
        let no = |name| {
            format!("usage: --set {name}.use=no: a part of what must come back is on {name}")
        };
        assert_eq!(why(&deb(), &["vda.use=no"]), no("vda"));
        assert_eq!(why(&two_disks(3), &["vdb.use=no"]), no("vdb"));
        // The first by name.
        assert_eq!(why(&two_disks(3), &["vdb.use=no", "vda.use=no"]), no("vda"));
        // The one that is to get GRUB is needed for that.
        let set = ["boot.disk=vdb", "vdb.use=no"];
        assert_eq!(why(&two_disks(0), &set), no("vdb"));
    }

    #[test]
    fn only_disks_that_a_record_has_are_asked_about() {
        // autorewritten
        let unused =
            |set: &str| format!("usage: --set {set}: this layout has nothing it could set");
        for (set, name) in [
            ("vdc.use=no", "vdc.use"),
            ("ram0.use=no", "ram0.use"),
            ("vda1.use=no", "vda1.use"),
        ] {
            assert_eq!(why(&deb(), &[set]), unused(name));
        }
        // fdisk alone has this one.
        assert_eq!(disks(&deb(), &["vdb.use=no"]), ["*vda"]);
        assert_eq!(
            why(&deb(), &["vdb.use=yes"]),
            "whole_disk: /dev/vdb is a whole disk without partitions, used for nothing the \
             backup has, or for LVM"
        );
    }

    /// Each group has a part of the next one's first disk.
    #[test]
    fn a_group_brings_all_its_disks_and_the_groups_on_them() {
        // autorewritten
        let mut f = rlvm();
        let groups = &mut here(&mut f.lvm_commands).groups;
        groups[0].pvs.push("/dev/vde1".into());
        for (name, pvs) in [
            ("a", ["/dev/vdb1", "/dev/vdc1"]),
            ("b", ["/dev/vdc2", "/dev/vdd1"]),
            ("c", ["/dev/vdd2", "/dev/vde2"]),
            ("d", ["/dev/vdf1", "/dev/vdg1"]),
        ] {
            groups.push(LvmGroup {
                name: name.into(),
                extent_bytes: None,
                pvs: pvs.map(Into::into).into(),
            });
        }
        for name in ["vda", "vdb", "vdc", "vdd", "vde"] {
            let no = format!("{name}.use=no");
            let text = format!("usage: --set {no}: a part of what must come back is on {name}");
            assert_eq!(why(&f, &[&no]), text);
        }
        let other = why(&f, &["vdf.use=no"]);
        assert!(!other.contains("vdf"), "{other}");
        for (yes, no) in [("vdf", "vdg"), ("vdg", "vdf")] {
            let set = [&format!("{yes}.use=yes")[..], &format!("{no}.use=no")];
            let text =
                format!("usage: --set {no}.use=no: a part of what must come back is on {no}");
            assert_eq!(why(&f, &set), text);
        }
    }

    /// `rlvm` with a group of two volumes on a second disk: Mindi has the mount
    /// point of one for both, as its `grep` finds `vgd-srv` in the line of
    /// `vgd-srv--old`.
    #[test]
    fn a_group_is_needed_for_what_was_on_it_not_for_what_mindi_says() {
        // autorewritten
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
        assert_eq!(disks(&f, &[]), ["*vda", "vdb"]);
        assert_eq!(open(&v), ["mount_empty", "not_known", "xfs_features"]);
        assert!(notes(&v).contains(&"mount_point"));
        // Without files anywhere on it, it is left out, by its own names.
        below(&mut f, "srv", 0);
        assert_eq!(disks(&f, &[]), ["*vda"]);
        let what = "the disk vdb (10 GiB) isn't made: it was mounted at /srv, /srv/old";
        assert_eq!(told(&made(&f, &[]), "disk_left_out", "what"), what);
        // One of which no volume has a row.
        here(&mut f.mountlist).retain(|r| !r.device.contains("vgd"));
        here(&mut f.lvm_commands).groups.push(LvmGroup {
            name: "vgd".into(),
            extent_bytes: None,
            pvs: vec!["/dev/vdb1".into()],
        });
        let what = "the disk vdb (10 GiB) isn't made: it had no mount point";
        assert_eq!(told(&made(&f, &[]), "disk_left_out", "what"), what);
    }

    /// Mindi's `grep -w` finds `LABEL=data` in the line of `LABEL=data-old`.
    #[test]
    fn a_disk_is_needed_for_what_was_on_it_not_for_what_mindi_says() {
        // autorewritten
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
            for mounts in [f.mounts.clone(), Found::Absent] {
                f.mounts = mounts;
                let v = made(&f, &[]);
                let to = at(&v, "/storage/fstab/6/resolves_to");
                assert_eq!(to.as_str(), Some("vdb1"), "{mindis}");
                let c = at(&v, "/storage/disks/1/partitions/0/content");
                assert_eq!(c.get_str("type"), Some("ext4"), "{mindis}");
                assert!(notes(&v).contains(&"mount_point"), "{mindis}");
            }
        }
    }

    #[test]
    fn the_disks_come_in_the_order_of_the_log_or_of_the_kernel() {
        // autorewritten
        assert_eq!(disks(&two_disks(7), &[]), ["*vda", "vdb"]);
        let f = with(two_disks(7), |f| here(&mut f.fdisk).swap(0, 1));
        assert_eq!(disks(&f, &[]), ["vdb", "*vda"]);
        // One that it doesn't have comes last, one that it has twice at its first place: the
        // first with a fault is told of.
        let mut f = two_disks(7);
        here(&mut f.fdisk)[1].fault = Some(unread(9));
        row(&mut f, "/dev/sda1 /opt ext4 1000");
        below(&mut f, "opt", 7);
        refused(&f, &[], "not_understood", "line 9");
        let again = vda(&mut f).clone();
        here(&mut f.fdisk).push(again);
        refused(&f, &[], "not_understood", "/dev/vda is there twice");
        // Without a log the shorter name comes first, then the alphabet.
        let mut f = no_log(deb());
        for (device, mount) in [("sdaa1", "opt"), ("vdb1", "srv"), ("sdb1", "home")] {
            row(&mut f, &format!("/dev/{device} /{mount} ext4 1048576"));
            line(&mut f, &format!("/dev/{device} /{mount} ext4 defaults 2"));
            below(&mut f, mount, 3);
        }
        assert_eq!(disks(&f, &[]), ["sdb", "*vda", "vdb", "sdaa"]);
    }

    #[test]
    fn records_that_need_no_disk_are_refused() {
        // autorewritten
        let text = "disk_unreadable: no record names a disk that anything of the system is on";
        // The last PV row alone, and no MBR: it was a panic.
        let mut f = rlvm();
        here(&mut f.mountlist).retain(|r| r.mount == "lvm");
        f.mbr = Found::Absent;
        assert_eq!(why(&f, &[]), text);
        assert_eq!(why(&no_log(f), &[]), text);
        let mut f = ubuefi();
        here(&mut f.mountlist).clear();
        // By the log's mounts it would be `/`.
        f.mounts = Found::Absent;
        row(&mut f, "/dev/vda2 swap swap 125000");
        assert_eq!(why(&f, &[]), text);
    }

    #[test]
    fn a_row_must_name_a_disk() {
        // autorewritten
        for device in ["/dev/VDB1", "vdb1", "/dev/disk/by-id/x"] {
            let mut f = deb();
            row(&mut f, &format!("{device} /srv ext4 1000"));
            let text =
                format!("mountlist.txt, line 4 isn't understood: {device} is no disk's name");
            // It comes before what is wrong with the answers.
            let set = &["vda.use=no"];
            assert_eq!(why(&f, set), format!("not_understood: {text}"));
        }
    }

    // ---- the disks nothing names

    #[test]
    fn a_disk_that_no_record_names_is_noted() {
        // autorewritten
        let mut f = deb();
        for device in ["loop0", "zram0", "sr0", "fd0", "dm-0", "nbd0", "sdc", "VDX"] {
            here(&mut f.fdisk).push(no_table(&format!("/dev/{device}"), 1 << 30));
        }
        let nothing = |name| format!("{name}: nothing of it is in the backup; left out");
        assert_eq!(left(&f), [nothing("vdb"), nothing("sdc")]);
        // What was mounted by hand is in the backup, and goes elsewhere.
        below(&mut f, "mnt/work", 12);
        let files =
            |at| format!("vdb: its files from {at} go into the file system above that; left out");
        assert_eq!(left(&f), [files("/mnt/work"), nothing("sdc")]);
        // Not what was on none of these.
        mount(&mut f, "tmpfs /mnt/t tmpfs rw");
        below(&mut f, "mnt/t", 1);
        assert_eq!(left(&f), [files("/mnt/work"), nothing("sdc")]);
        // By `df` too, each place once, in their order.
        free(&mut f, "/dev/vdb", "/mnt/work", 9, 1, 8);
        free(&mut f, "/dev/vdb1", "/mnt/\\b", 9, 1, 8);
        free(&mut f, "/dev/vdb2", "/mnt/none", 9, 1, 8);
        free(&mut f, "/dev/vdbb1", "/mnt/c", 9, 1, 8);
        below(&mut f, "mnt/\\b", 1);
        below(&mut f, "mnt/c", 1);
        assert_eq!(left(&f), [files("/mnt/\\\\b, /mnt/work"), nothing("sdc")]);
        // Without a list of disks there is none to name.
        assert_eq!(left(&no_log(f)), [""; 0]);
    }

    #[test]
    fn an_encrypted_disk_that_is_not_the_systems_is_noted() {
        // autorewritten
        let mut f = deb();
        let parts = ["1 2048 2048 83", "2 4096 2048 e8"];
        here(&mut f.fdisk)[1] = disk("/dev/vdb", 1 << 30, TableKind::Dos, "", &parts);
        f.partitions = Found::Absent;
        mount(&mut f, "/dev/mapper/crypt /mnt/i\\so ext4 rw");
        mount(&mut f, "/dev/mapper/two /mnt/two ext4 rw");
        let apart = |disk: &str| {
            format!(
                "{disk}: most likely an encrypted disk that isn't the system's; nothing of it is \
                 in the backup; left out"
            )
        };
        let want = [
            "vdb (/dev/vdb2 is encrypted): nothing of it is in the backup; left out".into(),
            apart("/dev/mapper/crypt at /mnt/i\\\\so"),
            apart("/dev/mapper/two at /mnt/two"),
        ];
        assert_eq!(left(&f), want);
    }

    // ---- one disk

    /// TEXT is all that is said of `deb` after CHANGE.
    #[track_caller]
    fn refuses(text: &str, change: Change) {
        assert_eq!(why(&with(deb(), change), &[]), text);
    }

    /// The same with TEXT about fdisk's section of the log.
    #[track_caller]
    fn odd_log(text: &str, change: Change) {
        refuses(&format!("{ODD}: {text}"), change);
    }

    #[test]
    fn a_disk_that_is_needed_must_be_in_the_log() {
        // autorewritten
        #[track_caller]
        fn gone(text: &str, change: Change) {
            let text = format!("disk_unreadable: the records name the disk vda, but {text}");
            refuses(&text, change);
        }
        let line =
            |n| format!("not_understood: the log's fdisk section, line {n} isn't understood: ?");
        refuses(&line(7), |f| {
            f.fdisk = Found::Bad(Bad::NotUnderstood(unread(7)));
        });
        odd_log("?", |f| {
            f.fdisk = Found::Bad(Bad::NotUnderstood(unread(0)));
        });
        refuses(&line(9), |f| vda(f).fault = Some(unread(9)));
        odd_log("/dev/vda is there twice", |f| {
            let d = vda(f).clone();
            here(&mut f.fdisk).push(d);
        });
        // The fault is what is said, not that it is there twice.
        refuses(&line(9), |f| {
            vda(f).fault = Some(unread(9));
            let d = vda(f).clone();
            here(&mut f.fdisk).push(d);
        });
        let none = "the log has no partition table for that disk";
        gone(none, |f| drop(here(&mut f.fdisk).remove(0)));
        gone(none, |f| {
            here(&mut f.fdisk).retain(|d| d.device == "/dev/vdb");
        });
        gone(none, |f| *vda(f) = no_table("/dev/vda", 1 << 30));
        gone("its partition table is of the type s\\011un", |f| {
            vda(f).table = Some(TableKind::Other("s\tun".into()));
        });
        // Of two the first is taken.
        let two = [1, 2].map(|bytes| no_table("/dev/vda", bytes));
        assert_eq!(block(&two, "vda").unwrap().bytes, 1);
    }

    #[test]
    fn a_disk_that_is_needed_must_be_one_that_can_be() {
        // autorewritten
        for size in [None, Some(520), Some(1024)] {
            let mut f = deb();
            vda(&mut f).sector_size = size;
            assert!(why(&f, &[]).ends_with(": vda has no usable sector size"));
        }
        odd_log("vda: vda1 and vda2 overlap", |f| {
            vda(f).parts[1].start = 4096;
        });
        odd_log("/dev/xvda2 as vda2", |f| {
            vda(f).parts[1].device = "/dev/xvda2".into();
        });
        odd_log("vda3 is too big for any disk", |f| {
            vda(f).parts[2].sectors = u64::MAX / 512 + 1;
        });
        odd_log("the type of vda1", |f| {
            vda(f).parts[0].kind = PartKind::Gpt("Linux".into());
        });
        let f = with(rlvm(), |f| vda(f).parts[0].kind = PartKind::Mbr(0x83));
        assert!(why(&f, &[]).ends_with(": the type of vda1"));
        refuses(
            "whole_disk: /dev/vda is a whole disk without partitions, used for /srv",
            |f| row(f, "/dev/vda /srv ext4 1000"),
        );
        refuses(
            "bios_boot: the first partition of the disk vda starts at sector 62, which leaves \
             GRUB no room",
            |f| vda(f).parts[0].start = 62,
        );
    }

    #[test]
    fn a_partition_with_a_wrong_number_shows_in_both_lists() {
        // autorewritten
        refuses(
            "records_disagree: of the partitions of vda, fdisk in Mondo's log has vda2, but not \
             vda4, which /proc/partitions there has instead: one of the two is damaged",
            |f| here(&mut f.partitions)[2].0 = "vda4".into(),
        );
        refuses(
            "records_disagree: of the partitions of vda, fdisk in Mondo's log has vda1, vda2, but \
             not vda4, vda9, which /proc/partitions there has instead: one of the two is damaged",
            |f| {
                here(&mut f.partitions)[1].0 = "vda9".into();
                here(&mut f.partitions)[2].0 = "vda4".into();
            },
        );
    }

    /// The kernel has no such names.
    #[test]
    fn a_disk_must_have_the_name_of_one() {
        // autorewritten
        let text = |name: &str| format!("{ODD}: {name} is no disk's name");
        let mut f = no_log(deb());
        assert_eq!(why(&f, &["boot.disk=vda1"]), text("vda1"));
        row(&mut f, "/dev/vdb1p1 /srv ext4 1000");
        below(&mut f, "srv", 3);
        assert_eq!(why(&f, &[]), text("vdb1"));
        // GRUB has no room on vda, and so goes to the one Mondo names.
        let mut f = old_grub(deb(), 0);
        vda(&mut f).parts[0].start = 62;
        here(&mut f.fdisk).swap(0, 1);
        vda(&mut f).device = "/dev/VDB".into();
        loader(&mut f, "/dev/VDB");
        assert_eq!(why(&f, &[]), text("VDB"));
    }

    #[test]
    fn what_is_missing_in_one_list_alone_stops_nothing() {
        // autorewritten
        let cases: [Change; 5] = [
            |f| drop(here(&mut f.partitions).remove(2)),
            |f| kernel_kib(f, "vda4", 9),
            // It is another disk's, and says nothing of the one that vda lacks.
            |f| here(&mut f.partitions)[2].0 = "vdaa1".into(),
            |f| here(&mut f.fdisk)[1].fault = Some(unread(40)),
            |f| f.partitions = Found::Absent,
        ];
        for change in cases {
            let f = with(deb(), change);
            assert_eq!(drawn(&made(&f, &[])), drawn(&made(&deb(), &[])));
        }
        // But a row of the mountlist needs its partition.
        let f = with(deb(), |f| drop(vda(f).parts.remove(1)));
        refused(&f, &[], "disk_unreadable", "name vda2");
    }

    #[test]
    fn a_whole_disk_with_a_file_system_is_refused() {
        let mut f = deb();
        here(&mut f.mounts).retain(|m| m.source != "/dev/vdb");
        row(&mut f, "/dev/vdb /srv ext4 12582912");
        row(&mut f, "/dev/vdb /opt ext4 12582912");
        below(&mut f, "srv", 3);
        let text = "whole_disk: /dev/vdb is a whole disk without partitions, used for /srv";
        assert_eq!(why(&f, &[]), text);
        assert_eq!(why(&no_log(f), &[]), text);
    }

    #[test]
    fn a_list_of_disks_that_cannot_be_read_is_as_good_as_none() {
        // autorewritten
        let f = with(deb(), |f| {
            f.fdisk = bad("damaged");
            mount(f, "/dev/mapper/crypt /mnt/iso ext4 rw");
        });
        let v = made(&f, &[]);
        assert!(open(&v).contains(&"starts"));
        assert_eq!(drawn(&v)[0], "*vda 17179869184/512 dos 6fbfc5db");
        assert_eq!(left(&f), [""; 0]);
        // GRUB's place comes after what is guessed of the disks.
        assert!(values(&v, 0).pop().unwrap().starts_with("boot_code/kind: "));
        // A form that rounds has no places either.
        let f = with(deb(), |f| {
            vda(f).form = Form::Rounded;
            vda(f).parts.clear();
        });
        assert!(open(&made(&f, &[])).contains(&"starts"));
    }

    #[test]
    fn the_model_and_the_active_mark_are_the_logs() {
        let f = with(deb(), |f| vda(f).model = Some("QEMU".into()));
        let v = made(&f, &[]);
        assert_eq!(at(&v, "/mondo/disks/0/model").as_str(), Some("QEMU"));
        // Also a mark that means nothing on GPT.
        let f = with(rlvm(), |f| vda(f).parts[1].active = true);
        assert!(drawn(&made(&f, &[]))[2].starts_with("*vda2 "));
    }

    #[test]
    fn a_size_that_two_records_have_must_be_the_same() {
        // autorewritten
        #[track_caller]
        fn differs(text: &str, change: Change) {
            let name = text.split(' ').next().unwrap();
            let either = format!("If one is right, give `--set {name}.sectors=...`");
            let text = format!("records_disagree: the size of {text}.  {either}");
            refuses(&text, change);
        }
        differs(
            "vda is 17179869184 bytes by fdisk, but 16777217 KiB by /proc/partitions",
            |f| kernel_kib(f, "vda", 16_777_217),
        );
        differs(
            "vda is 17179869184 bytes by fdisk, but 16777215 KiB by /proc/partitions",
            |f| kernel_kib(f, "vda", 16_777_215),
        );
        for kib in [2, 13_775_871, 13_775_873] {
            let mut f = deb();
            kernel_kib(&mut f, "vda3", kib);
            let text = format!("vda3 is 13775872 KiB by fdisk, but {kib} KiB by /proc/partitions.");
            assert!(why(&f, &[]).contains(&text));
        }
        let vda1 = "vda1 is 999424 KiB by fdisk, but 5 KiB by mountlist.txt";
        differs(vda1, |f| row_of(f, "/dev/vda1").size = RowSize::Kib(5));
        // One row that agrees doesn't make up for another.
        differs(vda1, |f| row(f, "/dev/vda1 /srv ext4 5"));
        // The mountlist's comes first.
        differs(vda1, |f| {
            row_of(f, "/dev/vda1").size = RowSize::Kib(5);
            kernel_kib(f, "vda1", 6);
        });
        // What the file has is what is shown.
        differs(
            "vda2 is 1999872 KiB by fdisk, but 1999872 KiB and the 4 of its header by mountlist.txt",
            |f| row_of(f, "/dev/vda2").size = RowSize::Kib(1_999_872),
        );
    }

    #[test]
    fn a_size_is_checked_by_those_that_have_it() {
        // autorewritten
        #[track_caller]
        fn checked(path: &str, by: &str, change: Change) {
            let v = made(&with(deb(), change), &[]);
            assert_eq!(source(&v, path), format!("{LOG}{by}"));
        }
        let all = ", mountlist, /proc/partitions";
        let list = ", mountlist";
        let kernel = ", /proc/partitions";
        checked("size_bytes", "", |f| f.partitions = Found::Absent);
        // Half a KiB more isn't seen.
        checked("size_bytes", kernel, |f| vda(f).bytes += 512);
        checked("partitions/2/sectors", all, |f| {
            vda(f).parts[2].sectors += 1;
        });
        let vda1 = "partitions/0/sectors";
        checked(vda1, list, |f| f.partitions = Found::Absent);
        checked(vda1, list, |f| kernel_kib(f, "vda1", 1));
        checked(vda1, list, |f| kernel_kib(f, "vda1", 0));
        checked(vda1, kernel, |f| {
            row_of(f, "/dev/vda1").size = RowSize::Unknown;
        });
        // Two rows are one record.
        checked(vda1, all, |f| row(f, "/dev/vda1 /srv ext4 999424"));
        // One without a size says nothing, but the others do.
        checked(vda1, all, |f| {
            row(f, "/dev/vda1 /srv ext4 999424");
            row_of(f, "/dev/vda1").size = RowSize::Unknown;
        });
        // A swap that wasn't in use: Mindi makes up its size.
        checked("partitions/1/sectors", kernel, |f| {
            f.swaps = Found::Here(Vec::new());
            row_of(f, "/dev/vda2").size = RowSize::Kib(5);
        });
    }

    #[test]
    fn a_swap_is_counted_in_pages() {
        // autorewritten
        // 1999870 KiB, of which the kernel can't use the last 2.
        let mut f = deb();
        vda(&mut f).parts[1].sectors = 3_999_740;
        f.partitions = Found::Absent;
        row_of(&mut f, "/dev/vda2").size = RowSize::Kib(1_999_864);
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
        for kib in [1_999_860, 1_999_868] {
            row_of(&mut f, "/dev/vda2").size = RowSize::Kib(kib);
            let text = format!(
                "records_disagree: the size of vda2 is 1999870 KiB by fdisk, but {kib} KiB and the \
                 4 of its header by mountlist.txt.  If one is right, give `--set vda2.sectors=...`"
            );
            assert_eq!(why(&f, &[]), text);
        }
        // One with no room for a header.
        vda(&mut f).parts[1].sectors = 7;
        row_of(&mut f, "/dev/vda2").size = RowSize::Kib(0);
        assert!(why(&f, &[]).contains("is 3 KiB by fdisk, but 0 KiB and the 4"));
    }

    #[test]
    fn what_grub_cfg_and_proc_partitions_say() {
        // autorewritten
        let modules = |mut f: Facts, all: &str| {
            for g in f.grub_cfg.values_mut() {
                here(g).modules = all.split_whitespace().map(Into::into).collect();
            }
            f
        };
        for (all, says) in [
            ("part_gpt ext2", Some("gpt")),
            ("part_msdos", Some("dos")),
            ("part_gpt part_msdos", None),
            ("ext2", None),
        ] {
            assert_eq!(grub_says(&modules(deb(), all)), says, "{all}");
        }
        let v = made(&modules(deb(), ""), &[]);
        assert_eq!(source(&v, "partition_table/type"), LOG);
        for (mut f, is, but) in [
            (modules(deb(), "part_gpt"), "dos", "gpt"),
            (modules(rlvm(), "part_msdos"), "gpt", "dos"),
        ] {
            // One file of several is enough.
            f.grub_cfg.insert("/a".into(), Found::Absent);
            let other = modules(deb(), "").grub_cfg.into_values().next().unwrap();
            f.grub_cfg.insert("/b".into(), other);
            let text = format!(
                "records_disagree: the partition table is {is} by fdisk in Mondo's log, but {but} \
                 by grub.cfg"
            );
            assert_eq!(why(&f, &[]), text);
        }

        assert_eq!(kib_of(&deb(), "vda1"), Some(999_424));
        assert_eq!(kib_of(&deb(), "vda9"), None);
        // The first that has the name.
        let f = with(deb(), |f| here(&mut f.partitions).push(("vda1".into(), 7)));
        assert_eq!(kib_of(&f, "vda1"), Some(999_424));
        assert_eq!(kib_of(&no_log(deb()), "vda1"), None);
    }

    #[test]
    fn where_the_disks_id_is_from() {
        // autorewritten
        assert_eq!(id_path("/d", true), "/d/partition_table/disk_guid");
        assert_eq!(id_path("/d", false), "/d/partition_table/disk_signature");
        let record = "record, BOOTLOADER.MBR";
        let of = |f: &Facts| {
            let v = made(f, &[]);
            let id = drawn(&v)[0].rsplit(' ').next().unwrap().to_string();
            (id, source(&v, "partition_table/disk_signature"))
        };
        let mut f = deb();
        for id in [None, Some("no".into())] {
            vda(&mut f).id = id;
            assert_eq!(of(&f), ("6fbfc5db".into(), record.into()));
        }
        mbr(&mut f).signature = 0xab;
        assert_eq!(of(&f), ("000000ab".into(), record.into()));
        vda(&mut f).id = Some("000000AB".into());
        assert_eq!(of(&f), ("000000ab".into(), format!("{record}, fdisk")));
        vda(&mut f).id = Some("000000ac".into());
        assert_eq!(
            why(&f, &[]),
            "records_disagree: the signature of vda is 000000ab by BOOTLOADER.MBR, but 000000ac \
             by fdisk.  If one is right, give `--set vda.id=...`"
        );
        // It has none, or is of another disk.
        mbr(&mut f).signature = 0;
        assert_eq!(of(&f), ("000000ac".into(), LOG.into()));
        mbr(&mut f).signature = 0xab;
        loader(&mut f, "/dev/vdb");
        assert_eq!(of(&f), ("000000ac".into(), LOG.into()));
        vda(&mut f).id = Some("00000000".into());
        let none = format!("{ODD}: vda has no usable disk identifier");
        assert_eq!(why(&f, &[]), none);
        // On GPT the MBR's says nothing.
        let mut f = rlvm();
        mbr(&mut f).signature = 0xab;
        let id = "partition_table/disk_guid";
        assert_eq!(source(&made(&f, &[]), id), LOG);
        vda(&mut f).id = Some("6fbfc5db".into());
        assert_eq!(why(&f, &[]), none);
    }

    // ---- the answers

    #[test]
    fn answers_overrule_the_log_and_say_so() {
        // autorewritten
        let f = deb();
        // The answer, the value's place, what the backup has, and what is drawn then.
        for case in [
            "vda.id=DEADBEEF; partition_table/disk_signature; 6fbfc5db; \
             *vda 17179869184/512 dos deadbeef",
            "vda.sectors=33554433; size_bytes; 33554432; *vda 17179869696/512 dos 6fbfc5db",
            "vda3.sectors=27551743; partitions/2/sectors; 27551744; vda3 6000640+27551743 0x83",
            "vda1.start=2047; partitions/0/start_lba; 2048; *vda1 2047+1998848 0x83",
            "vda1.type=0x7; partitions/0/type; 0x83; *vda1 2048+1998848 0x07",
        ] {
            let [set, path, was, now] = case.split("; ").collect::<Vec<_>>()[..] else {
                panic!("{case}");
            };
            let v = made(&f, &[set]);
            assert!(drawn(&v).contains(&now.into()), "{set}: {:?}", drawn(&v));
            assert_eq!(source(&v, path), "user, --set", "{set}");
            assert_eq!(open(&v), ["ext_features", "overruled"], "{set}");
            let name = set.split('=').next().unwrap();
            let given = at(&v, "/mondo/answers/0").as_str().unwrap();
            let given = given.rsplit('=').next().unwrap();
            let what = format!("{name} is {given}, as you say; the backup says {was}");
            assert_eq!(told(&v, "overruled", "what"), what);
            let from = "the other value is from fdisk in Mondo's log";
            let why = format!("you gave --set {name}={given}; {from}");
            assert_eq!(told(&v, "overruled", "why"), why);
        }
        // A GUID can begin as an MBR's number does.
        let v = made(&rlvm(), &[&format!("vda2.type={LINUX}")]);
        assert_eq!(drawn(&v)[2], format!("vda2 4096+2097152 {LINUX}"));
        // The same as the backup's: nothing is overruled.
        let same = "vda.id=6fbfc5db vda.table=dos vda.sector-size=512 vda.sectors=33554432 \
                    vda2.start=2000896 vda2.sectors=3999744 vda2.type=0x82 vda.use=yes \
                    boot.disk=vda";
        let v = made(&f, &same.split(' ').collect::<Vec<_>>());
        assert_eq!(open(&v), ["ext_features"]);
        assert_eq!(drawn(&v), drawn(&made(&f, &[])));
        let paths = "partition_table/disk_signature partition_table/type logical_sector_size \
                     size_bytes partitions/1/start_lba partitions/1/sectors partitions/1/type \
                     boot_code/kind";
        for path in paths.split(' ') {
            assert_eq!(source(&v, path), "user, --set", "{path}");
        }
        // What the log itself has no usable id for.
        let mut f = two_disks(3);
        here(&mut f.fdisk)[1].id = None;
        assert!(why(&f, &[]).ends_with("vdb has no usable disk identifier"));
        let v = made(&f, &[&format!("vdb.id={GUID}")]);
        assert!(!open(&v).contains(&"overruled"));
        // The log's, where the MBR's isn't this disk's.
        here(&mut f.fdisk)[1].id = Some(LINUX.into());
        let v = made(&f, &[&format!("vdb.id={GUID}")]);
        let what = format!("vdb.id is {GUID}, as you say; the backup says {LINUX}");
        assert_eq!(told(&v, "overruled", "what"), what);
        // Of the id in BOOTLOADER.MBR too it is said that fdisk has it.
        let f = with(deb(), |f| vda(f).id = Some("11111111".into()));
        let v = made(&f, &["vda.id=11111111"]);
        let what = "vda.id is 11111111, as you say; the backup says 6fbfc5db";
        assert_eq!(told(&v, "overruled", "what"), what);
        let why = "you gave --set vda.id=11111111; the other value is from fdisk in Mondo's log";
        assert_eq!(told(&v, "overruled", "why"), why);
    }

    #[test]
    fn answers_settle_what_the_records_disagree_on() {
        // autorewritten
        for (change, set) in [
            (
                (|f| vda(f).id = Some("11111111".into())) as Change,
                "vda.id=6fbfc5db",
            ),
            (
                |f| here(&mut f.partitions)[0].1 += 1,
                "vda.sectors=33554432",
            ),
            (
                |f| here(&mut f.partitions)[3].1 += 1,
                "vda3.sectors=27551744",
            ),
        ] {
            let v = made(&with(deb(), change), &[set]);
            assert_eq!(drawn(&v), drawn(&made(&deb(), &[])));
            assert_eq!(open(&v), ["ext_features"]);
        }
    }

    /// The answer SET can't be taken for the machine BASE: TEXT is why.
    #[track_caller]
    fn usage(base: fn() -> Facts, set: &str, text: &str) {
        assert_eq!(why(&base(), &[set]), format!("usage: --set {set}: {text}"));
    }

    #[test]
    fn answers_that_cannot_be_taken() {
        // autorewritten
        let table = |is| format!("the log's table is {is}, with its types");
        usage(deb, "vda.table=gpt", &table("dos"));
        usage(ubuefi, "vda.table=dos", &table("gpt"));
        let text = "this disk's id is 8 hex digits, not all 0";
        usage(deb, &format!("vda.id={GUID}"), text);
        usage(ubuefi, "vda.id=deadbeef", "this disk's id is a GUID");
        let text = "on this disk a type is a number such as 0x83";
        usage(deb, &format!("vda1.type={GUID}"), text);
        usage(ubuefi, "vda1.type=0x83", "on this disk a type is a GUID");
        let text = "no disk is that big";
        usage(deb, "vda.sectors=36028797018963968", text);
        usage(deb, "boot.disk=vdb", "the layout has no disk vdb");
        // Of these the value isn't said.
        let uuid = format!("vda1.uuid={GUID}");
        let text = "usage: --set vda1.uuid: partitions have a GUID on GPT only";
        assert_eq!(why(&deb(), &[&uuid]), text);
        for (f, name, value) in [
            (deb(), "vda9.start", "1"),
            (deb(), "vdb.id", "deadbeef"),
            // With UEFI there is no such disk.
            (ubuefi(), "boot.disk", "vda"),
        ] {
            let text = format!("usage: --set {name}: this layout has nothing it could set");
            assert_eq!(why(&f, &[&format!("{name}={value}")]), text);
        }
        assert_eq!(
            why(&deb(), &["vda3.sectors=99999999"]),
            "usage: the disk vda can't be made with these answers: vda3 isn't on the disk"
        );
        // The biggest that can be counted in bytes.
        let v = made(&deb(), &["vda.sectors=36028797018963967"]);
        assert_eq!(drawn(&v)[0], "*vda 18446744073709551104/512 dos 6fbfc5db");
    }

    #[test]
    fn a_given_sector_size_is_what_all_is_counted_in() {
        // autorewritten
        let f = with(deb(), |f| f.partitions = Found::Absent);
        assert_eq!(
            why(&f, &["vda.sector-size=4096"]),
            "records_disagree: the size of vda1 is 7995392 KiB by fdisk, but 999424 KiB by \
             mountlist.txt.  If one is right, give `--set vda1.sectors=...`"
        );
        let set = ["vda.sector-size=4096", "vda.sectors=33554432"];
        let set = [&set[..], &["vda1.sectors=249856", "vda2.sectors=499968"]].concat();
        let set = [&set[..], &["vda3.sectors=3443968"]].concat();
        let v = made(&f, &set);
        assert_eq!(drawn(&v)[0], "*vda 137438953472/4096 dos 6fbfc5db");
        let what = "vda.sector-size is 4096, as you say; the backup says 512";
        assert_eq!(told(&v, "overruled", "what"), what);
        assert!(point(&v, "overruled").ends_with(r#"["vda.sector-size=512"]"#));
        assert!(
            v.pretty()
                .contains("vda.sectors is 33554432, as you say; the backup says 4194304")
        );
    }

    #[test]
    fn a_partition_can_be_given_its_own_guid() {
        // autorewritten
        let id = "48334649-cf12-462e-ac15-000000000001";
        let v = made(&ubuefi(), &[&format!("vda2.uuid={id}")]);
        let p = at(&v, "/storage/disks/0/partitions/1/uuid");
        assert_eq!(p.as_str(), Some(id));
        assert_eq!(source(&v, "partitions/1/uuid"), "user, --set");
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        let set = ["vda1", "vda2"].map(|p| format!("{p}.uuid={id}"));
        assert_eq!(
            why(&ubuefi(), &[&set[0], &set[1]]),
            "usage: the disk vda can't be made with these answers: vda1 isn't the only one with \
             its GUID"
        );
    }

    #[test]
    fn a_type_that_fdisk_does_not_name_is_asked_for() {
        // autorewritten
        let unknown = |i: usize| {
            let mut f = rlvm();
            vda(&mut f).parts[i].kind = PartKind::Gpt("so\\\"new\"".into());
            f
        };
        let text = |name: &str| format!(r#"the type of {name}, which fdisk calls "so\\\\\"new\"""#);
        let need = |name: &str, offer: Option<&str>| {
            (format!("{name}.type"), text(name), offer.map(Into::into))
        };
        // What the mountlist has is most likely Linux's.
        assert_eq!(asked(&unknown(1)), [need("vda2", Some(LINUX))]);
        assert_eq!(asked(&unknown(0)), [need("vda1", None)]);
        let f = with(unknown(0), |f| row(f, "/dev/vda12 /srv ext4 1000"));
        assert_eq!(asked(&f), [need("vda1", None)]);
        // It isn't taken for the one with GRUB's core.
        let v = made(&unknown(0), &[&format!("vda1.type={BIOS_BOOT}")]);
        assert!(open(&v).contains(&"boot_disk"));
        let set = "vda2.type=BC13C2FF-59E6-4262-A352-B275FD6F7172";
        let v = made(&unknown(1), &[set]);
        assert_eq!(drawn(&v), drawn(&made(&rlvm(), &[])));
        // It fills a gap: nothing is overruled.
        assert_eq!(open(&v), ["xfs_features"]);
        assert_eq!(
            why(&unknown(1), &["vda2.type=0x83"]),
            "usage: --set vda2.type=0x83: on this disk a type is a GUID"
        );

        // One of the other kind of table no answer mends, but its own fault comes first.
        let f = with(deb(), |f| {
            vda(f).parts[1].kind = PartKind::Gpt("Linux swap".into());
        });
        let odd = format!("{ODD}: the type of vda2");
        assert_eq!(why(&f, &["vda2.type=0x82"]), odd);
        let set = format!("vda2.type={GUID}");
        let text = format!("usage: --set {set}: on this disk a type is a number such as 0x83");
        assert_eq!(why(&f, &[&set]), text);

        // Also what comes after GRUB, for which there is no place until then.
        let mut f = unknown(0);
        f.names.kept.retain(|name, _| !name.contains("dracut"));
        let names: Vec<String> = asked(&f).into_iter().map(|n| n.0).collect();
        assert_eq!(names, ["vda1.type", "boot.generator"]);

        // All is asked for at once, whatever can't be until the answers are there.
        let mut f = unknown(0);
        vda(&mut f).parts[0].sectors = 4096;
        f.partitions = Found::Absent;
        let parts = ["1 2048 2097152 so\\\"new\""];
        let vdb = disk("/dev/vdb", 12 << 30, TableKind::Gpt, GUID, &parts);
        let f = srv_on(f, vdb, 7);
        let both = [need("vda1", None), need("vdb1", Some(LINUX))];
        assert_eq!(asked(&f), both);
    }

    // ---- the disk with GRUB

    const UNRECORDED: &str = "start\nguess\nderived\nthe place of /boot\n\
         the BIOS starts from vda, the disk of /boot\n\
         Mondo's records of the boot loader don't fit any of the disks\n\
         the BIOS starts another disk, with whatever loader is on it\n\
         [\"/storage/disks/0/boot_code/kind\"]\n";

    #[test]
    fn the_records_of_the_loader_must_fit_the_disk() {
        // autorewritten
        /// BASE's BIOS starts from `vda` after CHANGE, by the records or as a guess.
        #[track_caller]
        fn starts_from_vda(recorded: bool, base: Facts, change: Change) {
            // autorewritten
            let v = made(&with(base, change), &[]);
            assert!(drawn(&v)[0].starts_with("*vda "));
            let from = source(&v, "boot_code/kind");
            if recorded {
                assert!(!open(&v).contains(&"boot_disk"));
                assert_eq!(from, "record, bootloader.device and BOOTLOADER.MBR");
            } else {
                assert_eq!(point(&v, "boot_disk"), format!("{UNRECORDED}[]"));
                assert_eq!(from, "derived, the place of /boot");
            }
        }
        starts_from_vda(false, deb(), |f| f.mbr = Found::Absent);
        starts_from_vda(false, deb(), |f| mbr(f).grub = false);
        starts_from_vda(false, deb(), |f| here(&mut f.config).loader_device = None);
        starts_from_vda(false, deb(), |f| loader(f, "vda"));
        // A disk without a table, and with one that can't be made.
        starts_from_vda(false, deb(), |f| loader(f, "/dev/vdb"));
        starts_from_vda(false, deb(), |f| {
            loader(f, "/dev/vdb");
            let vdb = &mut here(&mut f.fdisk)[1];
            (vdb.form, vdb.table) = (Form::Exact, Some(TableKind::Other("sun".into())));
        });
        // One that the log doesn't have, whatever the mountlist says.
        starts_from_vda(false, deb(), |f| loader(f, "/dev/vdz"));
        starts_from_vda(false, old_grub(deb(), 0), |f| {
            here(&mut f.fdisk).remove(1);
        });
        // Where GRUB's core starts isn't where this disk has one.
        starts_from_vda(false, rlvm(), |f| mbr(f).core_sector = 1);
        starts_from_vda(false, rlvm(), |f| mbr(f).core_sector = 2049);
        starts_from_vda(false, rlvm(), |f| mbr(f).core_sector = 4096);
        starts_from_vda(false, deb(), |f| mbr(f).core_sector = 2);
        // Places that are rounded say nothing.
        starts_from_vda(true, rlvm(), |f| {
            mbr(f).core_sector = 9;
            vda(f).form = Form::Rounded;
            vda(f).parts.clear();
        });
        // An MBR has it in the same place whatever fdisk says.
        starts_from_vda(false, deb(), |f| {
            mbr(f).core_sector = 2;
            vda(f).form = Form::Cylinders;
            vda(f).parts.clear();
        });
        // Without a log a row must do.
        starts_from_vda(true, no_log(deb()), |_| ());
        starts_from_vda(false, no_log(deb()), |f| loader(f, "/dev/vdb"));
        starts_from_vda(false, no_log(deb()), |f| loader(f, "/dev/vda1"));
    }

    #[test]
    fn without_a_record_the_disk_of_boot_gets_grub() {
        // autorewritten
        let mut f = two_disks(7);
        f.mbr = Found::Absent;
        let v = made(&f, &[]);
        let want = format!("{UNRECORDED}[\"boot.disk=vdb\"]");
        assert_eq!(point(&v, "boot_disk"), want);
        // Also where it isn't the first.
        here(&mut f.fdisk).swap(0, 1);
        assert_eq!(disks(&f, &[]), ["vdb", "*vda"]);

        // The answer settles it.
        let f = with(deb(), |f| loader(f, "/dev/vdb"));
        let v = made(&f, &["boot.disk=vda"]);
        assert_eq!(open(&v), ["ext_features"]);
        assert_eq!(source(&v, "boot_code/kind"), "user, --set");
        let text = "usage: --set boot.disk=vdb: the layout has no disk vdb";
        assert_eq!(why(&f, &["boot.disk=vdb"]), text);
        let text = "disk_unreadable: the records name the disk vdc, but the log has no \
                    partition table for that disk";
        assert_eq!(why(&f, &["boot.disk=vdc"]), text);
    }

    /// The disk isn't pulled in for it.
    #[test]
    fn the_disk_with_grub_in_its_mbr_may_be_an_old_one() {
        // autorewritten
        let v = made(&old_grub(deb(), 0), &[]);
        assert_eq!(open(&v), ["boot_disk", "disk_left_out", "ext_features"]);
        assert_eq!(disks(&old_grub(deb(), 0), &[]), ["*vda"]);

        let f = old_grub(deb(), 3);
        assert_eq!(disks(&f, &[]), ["*vda", "vdb"]);
        assert_eq!(
            point(&made(&f, &[]), "boot_disk"),
            "start\nguess\nderived\nthe place of /boot\n\
             the BIOS starts from vda, the disk of /boot, and not from vdb, which has GRUB in \
             its MBR too\n\
             Mondo names vdb, the first disk with GRUB in its MBR, and it may be an old one\n\
             the BIOS starts another disk, with whatever loader is on it\n\
             [\"/storage/disks/0/boot_code/kind\"]\n[\"boot.disk=vdb\"]"
        );
        assert_eq!(disks(&f, &["boot.disk=vdb"]), ["vda", "*vdb"]);
        assert!(!open(&made(&f, &["boot.disk=vdb"])).contains(&"boot_disk"));
        let v = made(&f, &["boot.disk=vda"]);
        let what = "boot.disk is vda, as you say; the backup says vdb";
        assert_eq!(told(&v, "overruled", "what"), what);
        let why = "you gave --set boot.disk=vda; the other value is from BOOTLOADER.MBR";
        assert_eq!(told(&v, "overruled", "why"), why);
        // Also one that would be left out.
        let f = old_grub(deb(), 0);
        assert_eq!(disks(&f, &["boot.disk=vdb"]), ["vda", "*vdb"]);
    }

    /// Whether `vda` of BASE, with `/boot`, gets GRUB after CHANGE, and not `vdb`, which
    /// Mondo names.
    #[track_caller]
    fn has_room(room: bool, base: fn() -> Facts, change: fn(&mut fdisk::Disk)) {
        // autorewritten
        let mut f = old_grub(base(), 3);
        change(vda(&mut f));
        let (made_are, what, other) = if room {
            let what = "vda, the disk of /boot, and not from vdb, which has GRUB in its MBR too";
            (["*vda", "vdb"], what, "vdb")
        } else {
            let what = "vdb, which has GRUB in its MBR, and not from vda, with /boot, where GRUB \
                        has no room";
            (["vda", "*vdb"], what, "vda")
        };
        assert_eq!(what_of_boot(&f), format!("the BIOS starts from {what}"));
        assert_eq!(disks(&f, &[]), made_are);
        let change = format!("[\"boot.disk={other}\"]");
        assert!(point(&made(&f, &[]), "boot_disk").ends_with(&change));
    }

    /// D with sectors of 4096 bytes, `BIOS_BOOT` of them for GRUB's core.
    fn in_4k(d: &mut fdisk::Disk, bios_boot: u64) {
        d.sector_size = Some(4096);
        for p in &mut d.parts {
            (p.start, p.sectors) = (p.start / 8, p.sectors / 8);
        }
        d.parts[0].sectors = bios_boot;
    }

    #[test]
    fn without_room_for_grub_beside_boot_the_record_is_right() {
        // autorewritten
        has_room(true, deb, |d| d.parts[0].start = 63);
        has_room(false, deb, |d| d.parts[0].start = 62);
        has_room(false, deb, |d| d.table = None);
        // Places that aren't exact say nothing.
        has_room(true, deb, |d| {
            d.form = Form::Rounded;
            d.parts[0].start = 62;
        });
        has_room(true, rlvm, |d| d.parts[0].sectors = 62);
        has_room(false, rlvm, |d| d.parts[0].sectors = 61);
        let f = with(old_grub(rlvm(), 3), |f| vda(f).parts[0].sectors = u64::MAX);
        assert_eq!(why(&f, &[]), format!("{ODD}: vda1 is too big for any disk"));
        has_room(true, rlvm, |d| in_4k(d, 8));
        has_room(false, rlvm, |d| in_4k(d, 7));
        has_room(false, rlvm, |d| drop(d.parts.remove(0)));
        has_room(false, rlvm, |d| {
            d.parts[0].kind = PartKind::Gpt("ONIE boot".into());
        });
        // Of two, GRUB takes the first by number, wherever the log has it.
        has_room(true, rlvm, |d| second_bios_boot(d, 9));
        has_room(false, rlvm, |d| {
            second_bios_boot(d, 62);
            d.parts[0].sectors = 61;
        });
        has_room(true, rlvm, |d| {
            second_bios_boot(d, 61);
            d.parts.rotate_right(1);
        });
    }

    /// Such a disk can't be made, but which is refused first shows where GRUB would go:
    /// `vdb`, the first in the log, is made only for that.
    #[test]
    fn without_a_sector_size_room_is_counted_in_512_bytes() {
        for (sectors, first) in [(62, "vda has no usable sector size"), (61, "line 9")] {
            let mut f = old_grub(rlvm(), 0);
            vda(&mut f).sector_size = None;
            vda(&mut f).parts[0].sectors = sectors;
            here(&mut f.fdisk).swap(0, 1);
            vda(&mut f).fault = Some(unread(9));
            refused(&f, &[], "not_understood", first);
        }
    }

    /// `/` alone is on `vda`.
    #[test]
    fn the_disk_of_boot_gets_grub_and_not_that_of_the_root() {
        // autorewritten
        let mut f = old_grub(deb(), 3);
        row_of(&mut f, "/dev/vda1").device = "/dev/vdc1".into();
        let parts = ["*1 2048 1998848 83"];
        let vdc = disk("/dev/vdc", 1 << 30, TableKind::Dos, "55667788", &parts);
        here(&mut f.fdisk).push(vdc);
        here(&mut f.mounts).retain(|m| m.target != "/boot");
        let what = "the BIOS starts from vdc, the disk of /boot, and not from vdb, which has GRUB \
                    in its MBR too";
        assert_eq!(what_of_boot(&f), what);
        // Of two rows the first counts.
        let two = with(f.clone(), |f| row_of(f, "/dev/vdb1").mount = "/boot".into());
        assert_eq!(what_of_boot(&two), what);
        f.mbr = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!(
            told(&v, "boot_disk", "what"),
            "the BIOS starts from vdc, the disk of /boot"
        );
        assert!(point(&v, "boot_disk").ends_with(r#"["boot.disk=vda","boot.disk=vdb"]"#));
        assert_eq!(values(&v, 2)[0], format!("logical_sector_size: {LOG}"));
    }

    /// One more BIOS boot partition for D of `rlvm`, behind the others.
    fn second_bios_boot(d: &mut fdisk::Disk, sectors: u64) {
        let last = &d.parts[2];
        d.parts.push(fdisk::Part {
            device: "/dev/vda4".into(),
            number: 4,
            start: last.start + last.sectors,
            sectors,
            ..d.parts[0].clone()
        });
    }

    #[test]
    fn grub_has_a_place_for_its_core_or_it_is_refused() {
        // autorewritten
        let mut f = with(rlvm(), |f| f.partitions = Found::Absent);
        vda(&mut f).parts[0].sectors = 61;
        assert_eq!(
            why(&f, &[]),
            "bios_boot: the BIOS boot partition of the disk vda has 31232 bytes, too few for \
             GRUB's core"
        );
        vda(&mut f).parts[0].sectors = 62;
        assert_eq!(open(&made(&f, &[])), ["not_known", "xfs_features"]);
        vda(&mut f).parts.remove(0);
        assert_eq!(
            why(&f, &[]),
            "bios_boot: the disk vda is GPT and starts by BIOS, but has no BIOS boot partition"
        );
        // In bytes, whatever a sector has.
        let mut f = with(rlvm(), |f| {
            f.partitions = Found::Absent;
            in_4k(vda(f), 7);
        });
        assert!(why(&f, &[]).contains(" has 28672 bytes, too few"));
        vda(&mut f).parts[0].sectors = 8;
        assert_eq!(drawn(&made(&f, &[]))[1], format!("vda1 256+8 {BIOS_BOOT}"));
        // Debian's own GPT layout has it at sector 34.
        let mut f = rlvm();
        vda(&mut f).parts[0].start = 34;
        mbr(&mut f).core_sector = 34;
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["xfs_features"]);
        let first = at(&v, "/storage/disks/0/partition_table/first_usable_lba");
        assert_eq!(first.as_u64(), Some(34));

        let f = with(deb(), |f| vda(f).parts[0].start = 63);
        assert_eq!(drawn(&made(&f, &[]))[1], "*vda1 63+1998848 0x83");
        // The first by its place, not by its number.
        let f = with(deb(), |f| {
            let parts = ["4 40 9 83"];
            let all = disk("/dev/vda", 0, TableKind::Dos, "", &parts).parts;
            vda(f).parts.extend(all);
        });
        refused(&f, &[], "bios_boot", "starts at sector 40");
        // Without any it isn't the room for GRUB that is missing.
        let mut f = deb();
        here(&mut f.fdisk)[1] = disk("/dev/vdb", 1 << 30, TableKind::Dos, "11223344", &[]);
        f.partitions = Found::Absent;
        refused(&f, &["boot.disk=vdb"], "usage", "there is no partition");
        // With UEFI it needs none.
        let f = with(ubuefi(), |f| vda(f).parts[0].start = 34);
        assert_eq!(drawn(&made(&f, &[]))[1], format!("vda1 34+1562624 {ESP}"));
    }

    /// `rlvm` with `/boot` in its group, which has a second disk, `vdc`.
    #[test]
    fn with_boot_on_lvm_its_first_disk_with_room_gets_grub() {
        // autorewritten
        let mut one = old_grub(rlvm(), 3);
        here(&mut one.mountlist).retain(|r| r.mount != "/boot");
        here(&mut one.fstab).retain(|l| l.file != "/boot");
        here(&mut one.mounts).retain(|m| m.target != "/boot");
        let with_vdc = |sectors: u64, start: u64| {
            let mut f = one.clone();
            here(&mut f.lvm_commands).groups[0]
                .pvs
                .push("/dev/vdc1".into());
            let parts = [&format!("1 {start} 2097152 8e")[..]];
            let vdc = disk("/dev/vdc", 12 << 30, TableKind::Dos, "55667788", &parts);
            here(&mut f.fdisk).push(vdc);
            vda(&mut f).parts[0].sectors = sectors;
            f
        };
        for (sectors, start, is, not) in [
            (62, 63, "vda", "vdb"),
            (61, 63, "vdc", "vdb"),
            (61, 62, "vdb", "vda"),
        ] {
            let what = what_of_boot(&with_vdc(sectors, start));
            assert!(
                what.starts_with(&format!("the BIOS starts from {is}, ")),
                "{what}"
            );
            assert!(what.contains(&format!(", and not from {not}, ")), "{what}");
        }
        // The one that Mondo names may be any of them.
        let f = with(with_vdc(62, 63), |f| {
            loader(f, "/dev/vdc");
            mbr(f).signature = 0x5566_7788;
        });
        assert_eq!(disks(&f, &[]), ["vda", "vdb", "*vdc"]);
        // Where no row has a PV it is the first disk.
        let f = with(one, |f| {
            here(&mut f.mountlist).retain(|r| r.mount != "lvm");
            f.lvm_backups.clear();
            f.mbr = Found::Absent;
        });
        assert_eq!(disks(&f, &[]), ["*vda", "vdb"]);
    }

    #[test]
    fn the_disk_of_boot_by_the_mountlist_alone() {
        // autorewritten
        for (rows, disk) in [
            ("/dev/vda1 /, /dev/vdb1 /boot", Some("vdb")),
            ("/dev/vdb1 /srv, /dev/vda1 /", Some("vda")),
            ("/dev/vdb1 /srv", None),
            ("/dev/vda1 /, /dev/vdb1 /boot, /dev/vdc1 /boot", Some("vdb")),
            ("/dev/vda1 /srv, /dev/vdb1 lvm", None),
            ("/dev/a/b /, /dev/vdc2 lvm, /dev/vdb1 lvm", Some("vdc")),
            ("/dev/a/b /", None),
            ("/dev/vda /", None),
            ("vda1 /", None),
        ] {
            let mut f = Facts::default();
            for r in rows.split(", ") {
                row(&mut f, &format!("{r} ext4 9"));
            }
            assert_eq!(boot_name(&f).as_deref(), disk, "{rows}");
        }
        assert_eq!(boot_name(&Facts::default()), None);
    }
}
