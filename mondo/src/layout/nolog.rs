//! Disks, tables and partitions without a log: from the mountlist alone.
//! What the log still has of `/proc/partitions`, or in a form of fdisk that
//! rounds, is used too.

use super::disks::{self, BIOS_BOOT, Disk, ESP, LINUX, LVM, Part, SWAP, Starts};
use super::facts::Facts;
use super::fdisk::{self, TableKind};
use super::make::{Words, Work, guid, made_guid, made_hex, signature};
use super::mountlist::{MountRow, RowSize};
use super::{Level, Whence, refs, refuse, show};
use crate::report::Refusal;
use std::collections::BTreeMap;

const MIB: u64 = 1 << 20;
const MOUNTLIST: &str = "mountlist.txt";
const PROC: &str = "/proc/partitions in Mondo's log";
const FDISK: &str = "fdisk in Mondo's log";

/// The disk NAME, of which fdisk's block D has no table that can be used.
///
/// A need goes on with a stand-in: `make` reports all needs at once, and
/// before any refusal.
///
/// # Errors
///
/// `needs_log` where nothing can be worked out, or an answer that can't be.
pub(super) fn disk(
    work: &mut Work<'_>,
    d: Option<&fdisk::Disk>,
    name: &str,
    at: usize,
    boot: &Starts,
) -> Result<Disk, Refusal> {
    // autorewritten
    let facts = work.facts;
    let path = format!("/storage/disks/{at}");
    let sector = sector_size(work, d, name, &path);
    let gpt = table(work, d, name, &path, boot.recorded.as_deref() == Some(name))?;

    let is_boot = !work.uefi
        && match &boot.name {
            Some(b) => b == name,
            None => disks::boot_name(facts).as_deref() == Some(name),
        };
    let mut wanted = wanted(facts, name, work.uefi, gpt, is_boot);
    // Where a logical one lies can't be told from anything.  An extended one
    // has 1 KiB.
    if !gpt && wanted.iter().any(|w| w.number > 4 || w.bytes == 1024) {
        return Err(needs_log(&format!(
            "the disk {name} has logical partitions"
        )));
    }
    if gpt && is_boot {
        add_bios_boot(&mut wanted);
    }

    let parts = place(work, &wanted, name, &path, (gpt, sector))?;
    let bytes = size(work, d, name, &path, (sector, gpt, &parts))?;
    if !gpt && bytes / sector > u64::from(u32::MAX) {
        return Err(needs_log(&format!("the disk {name} is too big for an MBR")));
    }
    let id = id(work, d, name, &path, gpt)?;
    let mut disk = Disk {
        name: name.into(),
        bytes,
        sector,
        gpt,
        id,
        model: d.and_then(|d| d.model.clone()),
        parts,
        grub: false,
    };
    if !gpt && !work.uefi {
        set_active(work, &mut disk, &path);
    }
    Ok(disk)
}

fn needs_log(why: &str) -> Refusal {
    Refusal::new(
        "needs_log",
        format!(
            "the partition table can't be worked out without the list of partition tables in \
             Mondo's log: {why}"
        ),
    )
}

/// The bytes in a sector: as answered, else fdisk's, else the usual 512.
fn sector_size(work: &mut Work<'_>, d: Option<&fdisk::Disk>, name: &str, path: &str) -> u64 {
    // autorewritten
    let known = d
        .and_then(|d| d.sector_size)
        .filter(|s| matches!(s, 512 | 4096))
        .map(u64::from);
    let given = disks::answer_sector(work, name, path, known.map(|s| (s, FDISK)));
    given.or(known).unwrap_or_else(|| {
        let path = format!("{path}/logical_sector_size");
        work.nolog.add("sector_size", path, name.into());
        512
    })
}

/// A place for GRUB's core, with the first free number, if none of WANTED is
/// one.
fn add_bios_boot(wanted: &mut Vec<Wanted>) {
    // autorewritten
    if wanted.iter().any(|w| w.kind == Some(BIOS_BOOT)) {
        return;
    }
    let mut number = 1;
    // They are in the order of their numbers.
    for w in &*wanted {
        if w.number == number {
            number += 1;
        }
    }
    wanted.push(Wanted {
        number,
        bytes: MIB,
        kind: Some(BIOS_BOOT),
        from: None,
    });
    wanted.sort_by_key(|w| w.number);
}

/// Gives the active flag to the partition with `/boot`, else to that with `/`.
fn set_active(work: &mut Work<'_>, disk: &mut Disk, path: &str) {
    // autorewritten
    let row = |mount: &str| rows(work.facts, &disk.name).find(|(_, r)| r.mount == mount);
    let Some((number, _)) = row("/boot").or_else(|| row("/")) else {
        return;
    };
    if let Some(j) = disk.parts.iter().position(|p| p.number == number) {
        let part = &mut disk.parts[j];
        part.active = true;
        let path = format!("{path}/partitions/{j}/bootable");
        work.nolog.add("bootable", path, part.name.clone());
    }
}

/// The rows of the mountlist on the disk NAME, by their partition's number.
fn rows<'a>(facts: &'a Facts, name: &'a str) -> impl Iterator<Item = (u32, &'a MountRow)> {
    let all = facts.mountlist.here().into_iter().flatten();
    all.filter_map(move |r| {
        let (disk, number) = disks::split(r.device.strip_prefix("/dev/")?)?;
        (disk == name).then_some((number, r))
    })
}

/// Whether the table is GPT.  LOADER: Mondo's copy of an MBR is this disk's.
fn table(
    work: &mut Work<'_>,
    d: Option<&fdisk::Disk>,
    name: &str,
    path: &str,
    loader: bool,
) -> Result<bool, Refusal> {
    // autorewritten
    let facts = work.facts;
    let path = format!("{path}/partition_table/type");
    let set = format!("{name}.table");
    let word = |gpt: bool| if gpt { "gpt" } else { "dos" };
    let logged = match d.and_then(|d| d.table.as_ref()) {
        Some(TableKind::Gpt) => Some(true),
        Some(TableKind::Dos) => Some(false),
        _ => None,
    };
    if let Some(given) = work.asked.get(&set) {
        let backup = logged.map(|gpt| (word(gpt), FDISK));
        work.marks.answered(&set, path, given, backup);
        return Ok(given == "gpt");
    }
    if let Some(gpt) = logged {
        work.marks.value(path, Whence::Log, FDISK);
        return Ok(gpt);
    }

    // GRUB's core is right behind an MBR, and in a partition on GPT.
    let core = facts.mbr.here().filter(|m| loader && m.grub);
    let by_core = core.map(|m| m.core_sector != 1);
    // It tells the table of the disk with `/boot`, so only there must the two
    // agree.
    let by_grub = disks::grub_says(facts).map(|t| t == "gpt");
    let has_boot = || disks::boot_name(facts).as_deref() == Some(name);
    let guess = match (by_core, by_grub) {
        _ if work.uefi => Some(true),
        (Some(core), Some(grub)) if core != grub && has_boot() => {
            return Err(Refusal::new(
                "records_disagree",
                format!(
                    "the partition table of {name} is {} by BOOTLOADER.MBR, but {} by grub.cfg.  \
                     If one is right, give `--set {set}=...`",
                    word(core),
                    word(grub)
                ),
            ));
        }
        _ => by_core.or(by_grub).or(work.disks.first().map(|d| d.gpt)),
    };
    if let Some(gpt) = guess {
        work.nolog.add("table", path, name.into());
        return Ok(gpt);
    }
    let why = format!("whether the partition table of {name} is GPT or an MBR");
    work.marks.need(set, why, None);
    // While the answer is missing, the one with fewer limits.
    Ok(true)
}

/// The bytes of the whole disk.
fn size(
    work: &mut Work<'_>,
    d: Option<&fdisk::Disk>,
    name: &str,
    path: &str,
    (sector, gpt, parts): (u64, bool, &[Part]),
) -> Result<u64, Refusal> {
    // autorewritten
    let path = format!("{path}/size_bytes");
    let set = format!("{name}.sectors");
    let by_fdisk = d.map(|d| (d.bytes, FDISK));
    let by_proc = || Some((disks::kib_of(work.facts, name)?.checked_mul(1024)?, PROC));
    let logged = by_fdisk.or_else(by_proc);
    if let Some(n) = work.asked.number(&set) {
        // The answer is in sectors, so what it goes against is too.
        let backup = logged.map(|(bytes, source)| ((bytes / sector).to_string(), source));
        let backup = backup.as_ref().map(|(n, source)| (n.as_str(), *source));
        work.marks.answered(&set, path, &n.to_string(), backup);
        return n.checked_mul(sector).ok_or_else(|| {
            Refusal::new(
                super::make::USAGE,
                format!("--set {set}={n}: no disk is that big"),
            )
        });
    }
    if let Some((bytes, source)) = logged {
        work.marks.value(path, Whence::Log, source);
        return Ok(bytes);
    }

    work.nolog.add("disk_size", path, name.into());
    let ends = parts.iter().map(|p| p.start.saturating_add(p.sectors));
    // Not a sector more: `load` refuses a disk that is smaller than this, and
    // the old one itself must do.  GPT has a second copy at the end, of 128
    // entries and a header.
    let copy = if gpt { 128 * 128 / sector + 1 } else { 0 };
    let sectors = ends.max().unwrap_or(0).checked_add(copy);
    sectors
        .and_then(|n| n.checked_mul(sector))
        .ok_or_else(|| needs_log(&format!("the sizes on {name} are too big for any disk")))
}

/// The GUID of a GPT, or the signature of an MBR.
fn id(
    work: &mut Work<'_>,
    d: Option<&fdisk::Disk>,
    name: &str,
    path: &str,
    gpt: bool,
) -> Result<String, Refusal> {
    // autorewritten
    let facts = work.facts;
    let path = disks::id_path(path, gpt);
    let set = format!("{name}.id");

    let loader = facts.config.here().and_then(|c| c.loader_device.as_deref());
    let own = loader.and_then(|l| l.strip_prefix("/dev/")) == Some(name);
    let mbr = facts.mbr.here().filter(|m| own && !gpt && m.signature != 0);
    let by_mbr = mbr.map(|m| {
        let id = format!("{:08x}", m.signature);
        (id, Whence::Record, "BOOTLOADER.MBR")
    });
    let by_fdisk = || {
        let id = d?.id.as_deref()?;
        let id = if gpt { guid(id) } else { signature(id) };
        Some((id?, Whence::Log, FDISK))
    };
    let known = by_mbr.or_else(by_fdisk);

    if let Some(given) = disks::given_id(work, &set, gpt)? {
        let backup = known.as_ref().map(|(id, _, source)| (id.as_str(), *source));
        work.marks.answered(&set, path, &given, backup);
        return Ok(given);
    }
    if let Some((id, from, source)) = known {
        work.marks.value(path, from, source);
        return Ok(id);
    }
    work.nolog.add("disk_id", path, name.into());
    if gpt {
        return Ok(made_guid(facts, name));
    }
    let hex = made_hex(facts, name);
    // 0 would be none.
    Ok(signature(&hex[..8]).unwrap_or_else(|| "00000001".into()))
}

/// A partition before it has a place.
struct Wanted {
    number: u32,
    /// 0 where no record has its size.
    bytes: u64,
    /// The GUID of its type, on an MBR too; `None` where no row tells it.
    kind: Option<&'static str>,
    /// Where its size is from; `None` for one that is made up.
    from: Option<(Whence, &'static str)>,
}

/// The partitions some record names, by their numbers.
fn wanted(facts: &Facts, name: &str, uefi: bool, gpt: bool, boot: bool) -> Vec<Wanted> {
    // autorewritten
    let mut all: BTreeMap<u32, Wanted> = BTreeMap::new();
    // Of two rows with one number the first counts.
    for (number, r) in rows(facts, name) {
        all.entry(number)
            .or_insert_with(|| by_row(facts, number, r, uefi));
    }
    // The kernel's sizes go before Mindi's.
    for (partition, kib) in facts.partitions.here().into_iter().flatten() {
        let Some((_, number)) = disks::split(partition).filter(|(disk, _)| *disk == name) else {
            continue;
        };
        let w = all.entry(number).or_insert(Wanted {
            number,
            bytes: 0,
            kind: None,
            from: None,
        });
        w.bytes = kib.saturating_mul(1024);
        w.from = Some((Whence::Log, PROC));
    }
    let mut all: Vec<Wanted> = all.into_values().collect();
    if gpt && boot {
        // One that small has no other use.
        let small = |w: &&mut Wanted| w.kind.is_none() && w.bytes <= 2 * MIB;
        if let Some(w) = all.iter_mut().find(small) {
            w.kind = Some(BIOS_BOOT);
        }
    }
    all
}

/// The partition NUMBER, as the row R of the mountlist has it.
fn by_row(facts: &Facts, number: u32, r: &MountRow, uefi: bool) -> Wanted {
    // autorewritten
    let on_esp = || facts.esps.iter().any(|e| e.mount == r.mount);
    let kind = match r.format.as_str() {
        "vfat" if uefi && on_esp() => ESP,
        "swap" => SWAP,
        "lvm" => LVM,
        _ => LINUX,
    };
    let kib = match r.size {
        // The page with the header isn't in /proc/swaps' size.
        RowSize::Kib(k) if r.swap_size() => k.saturating_add(4),
        RowSize::Kib(k) => k,
        RowSize::Lvm | RowSize::Raid | RowSize::Unknown => 0,
    };
    // Mindi makes up the size of a swap that isn't in use.
    let in_use = || {
        let mut swaps = facts.swaps.here().into_iter().flatten();
        swaps.any(|s| s.path == r.device)
    };
    let recorded = kib > 0 && (!r.swap_size() || in_use());
    Wanted {
        number,
        bytes: kib.saturating_mul(1024),
        kind: Some(kind),
        from: recorded.then_some((Whence::Record, MOUNTLIST)),
    }
}

/// The partitions one after the other, in the order of their numbers.
fn place(
    work: &mut Work<'_>,
    wanted: &[Wanted],
    disk: &str,
    path: &str,
    (gpt, sector): (bool, u64),
) -> Result<Vec<Part>, Refusal> {
    // autorewritten
    let too_big = || needs_log(&format!("the sizes on {disk} are too big for any disk"));
    // Without an answer, each starts on the next multiple of 1 MiB after the
    // one before it, the first at 1 MiB.  An answered start is taken as it is.
    let step = MIB / sector;
    let mut next = step;
    let mut before = 0;
    let mut parts = Vec::new();
    for w in wanted {
        let name = disks::part_name(disk, w.number);
        let path = format!("{path}/partitions/{}", parts.len());
        if w.number > before + 1 {
            let gap = disks::part_name(disk, before + 1);
            work.nolog.said.entry("gaps").or_default().push(gap);
        }
        before = w.number;

        let start = start(work, disk, &name, &path, next);
        let sectors = sectors(work, w, disk, &name, &path, sector);
        let end = start.checked_add(sectors).ok_or_else(too_big)?;
        next = end.checked_next_multiple_of(step).ok_or_else(too_big)?;

        let kind = kind(work, w, &name, gpt, &path)?;
        let uuid = disks::given_uuid(work, &name, gpt, &path)?;
        parts.push(Part {
            name,
            number: w.number,
            start,
            sectors,
            kind,
            active: false,
            uuid,
            label: None,
        });
    }
    Ok(parts)
}

/// Where the partition NAME starts: as answered, else at NEXT.
fn start(work: &mut Work<'_>, disk: &str, name: &str, path: &str, next: u64) -> u64 {
    let path = format!("{path}/start_lba");
    let set = format!("{name}.start");
    if let Some(n) = work.asked.number(&set) {
        work.marks.answered(&set, path, &n.to_string(), None);
        return n;
    }
    work.nolog.add("starts", path, disk.into());
    next
}

/// How many sectors the partition NAME has.
fn sectors(
    work: &mut Work<'_>,
    w: &Wanted,
    disk: &str,
    name: &str,
    path: &str,
    sector: u64,
) -> u64 {
    // autorewritten
    let path = format!("{path}/sectors");
    let set = format!("{name}.sectors");
    let known = w.bytes.div_ceil(sector);
    if let Some(n) = work.asked.number(&set) {
        // One that Mindi made up is nothing to go against.
        let text = known.to_string();
        let backup = w.from.map(|(_, source)| (text.as_str(), source));
        work.marks.answered(&set, path, &n.to_string(), backup);
        return n;
    }
    if let Some((from, source)) = w.from {
        work.marks.value(path, from, source);
        return known;
    }
    if w.bytes == 0 {
        work.marks
            .need(set, format!("how many sectors {name} had"), None);
        // While the answer is missing, 1 MiB.
        return MIB / sector;
    }
    work.nolog.add("starts", path, disk.into());
    if w.kind == Some(SWAP) {
        let idle = work.nolog.said.entry("idle").or_default();
        idle.push(name.into());
    }
    known
}

/// The type of the partition NAME, as its table has it.
fn kind(
    work: &mut Work<'_>,
    w: &Wanted,
    name: &str,
    gpt: bool,
    path: &str,
) -> Result<String, Refusal> {
    // autorewritten
    let path = format!("{path}/type");
    let set = format!("{name}.type");
    if let Some(given) = disks::given_kind(work, &set, gpt)? {
        work.marks.answered(&set, path, &given, None);
        return Ok(given);
    }
    let guid = w.kind.unwrap_or(LINUX);
    let code = if guid == BIOS_BOOT {
        "bios_boot"
    } else {
        "types"
    };
    work.nolog.add(code, path, name.into());
    let mbr = match guid {
        ESP => "0xef",
        SWAP => "0x82",
        LVM => "0x8e",
        _ => "0x83",
    };
    Ok(if gpt { guid } else { mbr }.into())
}

/// The guesses about all the disks, by their code: one of each is enough to
/// read.
#[derive(Debug, Clone, Default)]
pub(super) struct Guessed {
    paths: BTreeMap<&'static str, Vec<String>>,
    /// What the text names, by code; and by `gaps` the partitions that may be
    /// missing, by `idle` the swaps whose size may be made up.
    said: BTreeMap<&'static str, Vec<String>>,
}

impl Guessed {
    fn add(&mut self, code: &'static str, path: String, said: String) {
        self.paths.entry(code).or_default().push(path);
        let all = self.said.entry(code).or_default();
        if !all.contains(&said) {
            all.push(said);
        }
    }
}

/// The disk, and the partition if it is one's, that has the value at PATH.
fn owner<'a>(work: &'a Work<'_>, path: &str) -> Option<(&'a Disk, Option<&'a Part>)> {
    let mut steps = path.strip_prefix("/storage/disks/")?.split('/');
    let disk = work.disks.get(steps.next()?.parse::<usize>().ok()?)?;
    if steps.next() != Some("partitions") {
        return Some((disk, None));
    }
    let part = disk.parts.get(steps.next()?.parse::<usize>().ok()?)?;
    Some((disk, Some(part)))
}

/// The values at PATHS, the guesses called CODE, as the text names them; and
/// the answers that change them.
fn used(work: &Work<'_>, code: &str, paths: &[String]) -> (String, Vec<String>) {
    // autorewritten
    let mut said: Vec<String> = Vec::new();
    let mut change = Vec::new();
    for path in paths {
        let Some((d, part)) = owner(work, path) else {
            continue;
        };
        let disk = &d.name;
        let (text, answer) = match (code, part) {
            ("table", _) if d.gpt => (format!("{disk} GPT"), format!("{disk}.table=dos")),
            ("table", _) => (format!("{disk} MBR"), format!("{disk}.table=gpt")),
            ("disk_id", _) => (format!("{disk} {}", d.id), format!("{disk}.id={}", d.id)),
            ("disk_size", _) => {
                let (size, n) = (show::size(d.bytes), d.sectors());
                (
                    format!("{disk} {size}, {n} sectors"),
                    format!("{disk}.sectors={n}"),
                )
            }
            ("sector_size", _) => (String::new(), format!("{disk}.sector-size=4096")),
            ("starts", Some(p)) => {
                let (name, start, sectors) = (&p.name, p.start, p.sectors);
                let answer = if path.ends_with("/sectors") {
                    format!("{name}.sectors={sectors}")
                } else {
                    format!("{name}.start={start}")
                };
                let text = format!("{name} at sector {start}, {sectors} long");
                (text, answer)
            }
            ("types", Some(p)) => (
                format!("{} {}", p.name, show::type_name(&p.kind)),
                format!("{}.type={}", p.name, p.kind),
            ),
            // Nothing sets the others.
            _ => continue,
        };
        // A start and a size of one partition are named together.
        if !said.contains(&text) {
            said.push(text);
        }
        change.push(answer);
    }
    (said.join("; "), change)
}

/// Whether fstab or a command line has a PARTUUID in the form an MBR gives:
/// it is made from the disk's id.
fn mbr_partuuid(work: &Work<'_>) -> bool {
    // autorewritten
    let of_mbr = |spec: &str| {
        let uuid = refs::tag(spec, "PARTUUID").unwrap_or_default();
        uuid.split_once('-').is_some_and(|(id, number)| {
            signature(id).is_some() && !number.is_empty() && !number.contains('-')
        })
    };
    let mut fstab = work.facts.fstab.here().into_iter().flatten();
    fstab.any(|l| of_mbr(&l.spec))
        || refuse::command_lines(work.facts)
            .iter()
            .flat_map(|(_, words)| words.iter())
            .filter_map(|(_, value)| value.as_deref())
            .any(of_mbr)
}

/// Why most of these are guesses.  The page says more of it once.
pub(super) const ONLY_LOG: &str = "only Mondo's log has it";

/// One open point for each kind of guess, over all disks.
pub(super) fn guesses(work: &mut Work<'_>) {
    // autorewritten
    let mut all = std::mem::take(&mut work.nolog);
    let gaps = all.said.remove("gaps").map_or_else(String::new, |g| {
        format!("; there may have been a partition {} too", g.join(", "))
    });
    let idle = all.said.remove("idle").map_or_else(String::new, |i| {
        format!(
            "; the size of the swap {} may be one that Mondo made up",
            i.join(", ")
        )
    });
    let why = if work.facts.fdisk.here().is_none() {
        ONLY_LOG
    } else {
        "Mondo's log has it only in a form that can't be used"
    };
    let named = mbr_partuuid(work);
    // In the order of the design's list.
    for code in [
        "table",
        "disk_id",
        "disk_size",
        "sector_size",
        "starts",
        "types",
        "bios_boot",
        "bootable",
    ] {
        let Some(paths) = all.paths.remove(code) else {
            continue;
        };
        let on = all.said.remove(code).unwrap_or_default().join(", ");
        let (used, change) = used(work, code, &paths);
        let (what, risk) = match code {
            "table" => (
                format!("the kind of partition table: {used}"),
                "the machine doesn't start from the disk",
            ),
            "disk_id" if named => (
                format!("a new disk id: {used}"),
                "PARTUUID=, as fstab or the kernel command line has it, is made of the old one, \
                 and doesn't find its partition",
            ),
            "disk_id" => (
                format!("a new disk id: {used}"),
                "what names the old one doesn't find it",
            ),
            "disk_size" => (
                format!("the size of the disk, just what the partitions need: {used}"),
                "a disk may be taken that is too small for something that no record has",
            ),
            "sector_size" => (
                format!("512-byte sectors on {on}"),
                "on a disk with 4096-byte sectors the partitions aren't where the table says",
            ),
            "starts" => (
                format!(
                    "the partitions of {on} lie one after the other, by number: \
                     {used}{gaps}{idle}"
                ),
                "they aren't where they were; a partition that isn't recorded is lost",
            ),
            "types" => (
                format!("the types go by what is on the partitions: {used}"),
                "a partition with a special use isn't known by its type",
            ),
            "bios_boot" => (
                format!("{on} is the BIOS boot partition, 1 MiB"),
                "GRUB has no place for its core, and the machine doesn't start",
            ),
            _ => (
                format!("{on} has the active flag"),
                "an old BIOS doesn't start from the disk",
            ),
        };
        let words = Words {
            what,
            why: why.into(),
            risk: risk.into(),
            change,
            level: (code == "disk_id" && named).then_some(Level::Start),
        };
        let from = match code {
            "sector_size" => (Whence::Default, "the usual size"),
            _ => (Whence::Derived, MOUNTLIST),
        };
        work.marks.guess(code, paths, from, words);
    }
}

#[cfg(test)]
mod tests {
    use super::super::facts::Facts;
    use super::super::fdisk::{Form, TableKind};
    use super::super::mountlist::{MountRow, RowSize};
    use super::super::testing::*;
    use super::super::{Bad, Found, NotUnderstood};
    use crate::json::Value;

    const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    const BIOS_BOOT: &str = "21686148-6449-6e6f-744e-656564454649";
    const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";

    const SIZE: &str = "/storage/disks/0/size_bytes";
    const SIGNATURE: &str = "/storage/disks/0/partition_table/disk_signature";
    const GUID: &str = "/storage/disks/0/partition_table/disk_guid";

    /// Number, start, sectors and type of each partition of the first disk.
    fn parts(v: &Value) -> Vec<(u64, u64, u64, &str)> {
        let all = v.arr_at(&["storage", "disks", "0", "partitions"]).iter();
        all.map(|p| {
            let get = |k| p.get_u64(k).unwrap();
            let kind = p.get_str("type").unwrap();
            (get("number"), get("start_lba"), get("sectors"), kind)
        })
        .collect()
    }

    fn part(v: &Value, i: usize) -> (u64, u64, u64, &str) {
        parts(v)[i]
    }

    fn table(v: &Value, disk: usize) -> &str {
        let path = format!("/storage/disks/{disk}/partition_table/type");
        at(v, &path).as_str().unwrap()
    }

    /// The answers that V's open point CODE offers.
    fn change<'a>(v: &'a Value, code: &str) -> Vec<&'a str> {
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let point = all.find(|o| o.get_str("code") == Some(code)).unwrap();
        let all = point.arr_at(&["change"]).iter();
        all.filter_map(Value::as_str).collect()
    }

    /// The needs of a layout that isn't made for want of answers.
    fn needs(f: &Facts, set: &[&str]) -> Vec<String> {
        let s = stopped(f, set);
        assert_eq!(s.why.code, "needs_answer", "{}", s.why.text);
        s.needs.into_iter().map(|n| n.name).collect()
    }

    fn row_of<'a>(f: &'a mut Facts, device: &str) -> &'a mut MountRow {
        let mut rows = here(&mut f.mountlist).iter_mut();
        rows.find(|r| r.device == device).unwrap()
    }

    /// What each `grub.cfg` of F says of the table.
    fn grub_module(f: &mut Facts, module: Option<&str>) {
        for g in f.grub_cfg.values_mut() {
            if let Found::Here(g) = g {
                g.modules = module.into_iter().map(Into::into).collect();
            }
        }
    }

    /// The kernel's list has only these.
    fn kernel(f: &mut Facts, all: &[(&str, u64)]) {
        *here(&mut f.partitions) = all.iter().map(|(n, kib)| ((*n).into(), *kib)).collect();
    }

    /// F's log with an fdisk that rounds: no partitions that can be used.
    fn rounded(mut f: Facts) -> Facts {
        let d = vda(&mut f);
        (d.form, d.parts) = (Form::Rounded, Vec::new());
        f
    }

    /// A data disk `vdb` with one partition.
    fn second_disk(f: &mut Facts) {
        let id = "11111111-2222-3333-4444-555555555555";
        row(f, &format!("/dev/vdb1 /srv ext4 1048576 {id}"));
        line(f, &format!("UUID={id} /srv ext4 defaults 2"));
        below(f, "srv", 9);
    }

    #[test]
    fn an_mbr_is_worked_out_from_the_mountlist() {
        // autorewritten
        let v = made(&no_log(deb()), &[]);
        assert_eq!(
            parts(&v),
            [
                (1, 2048, 1_998_848, "0x83"),
                // The made-up size of a swap that `/proc/swaps` doesn't confirm.
                (2, 2_000_896, 3_999_744, "0x82"),
                (3, 6_000_640, 27_551_744, "0x83"),
            ]
        );
        for (i, is) in [true, false, false].into_iter().enumerate() {
            let path = format!("/storage/disks/0/partitions/{i}/bootable");
            assert_eq!(at(&v, &path).as_bool(), Some(is));
        }
        assert_eq!(at(&v, SIGNATURE).as_str(), Some("6fbfc5db"));
        assert_eq!(from(&v, SIGNATURE), "record");
        assert_eq!(
            open(&v),
            [
                "bootable",
                "disk_size",
                "ext_features",
                "ext_inodes",
                "not_known",
                "not_mounted",
                "running_kernel",
                "sector_size",
                "starts",
                "table",
                "types"
            ]
        );
    }

    #[test]
    fn every_guess_is_told_once_with_the_answers_that_change_it() {
        // autorewritten
        let v = made(&no_log(deb()), &[]);
        let all = [
            (
                "table",
                "the kind of partition table: vda MBR",
                &["vda.table=gpt"][..],
            ),
            (
                "disk_size",
                "the size of the disk, just what the partitions need: vda 16 GiB, 33552384 \
                 sectors",
                &["vda.sectors=33552384"],
            ),
            (
                "sector_size",
                "512-byte sectors on vda",
                &["vda.sector-size=4096"],
            ),
            (
                // That size may be one that Mindi made up.
                "starts",
                "the partitions of vda lie one after the other, by number: vda1 at sector 2048, \
                 1998848 long; vda2 at sector 2000896, 3999744 long; vda3 at sector 6000640, \
                 27551744 long; the size of the swap vda2 may be one that Mondo made up",
                &[
                    "vda1.start=2048",
                    "vda2.start=2000896",
                    "vda2.sectors=3999744",
                    "vda3.start=6000640",
                ],
            ),
            (
                "types",
                "the types go by what is on the partitions: vda1 Linux; vda2 Linux swap; \
                 vda3 Linux",
                &["vda1.type=0x83", "vda2.type=0x82", "vda3.type=0x83"],
            ),
            ("bootable", "vda1 has the active flag", &[]),
        ];
        for (code, what, answers) in all {
            assert_eq!(told(&v, code, "what"), what);
            assert_eq!(told(&v, code, "why"), super::ONLY_LOG);
            assert_eq!(change(&v, code), answers);
        }
        let source = |code| told(&v, code, "source");
        assert_eq!(source("starts"), "mountlist.txt");
        assert_eq!(source("sector_size"), "the usual size");
    }

    #[test]
    fn two_disks_share_their_open_points() {
        // autorewritten
        let mut f = no_log(deb());
        second_disk(&mut f);
        let v = made(&f, &[]);
        let what = told(&v, "table", "what");
        assert_eq!(what, "the kind of partition table: vda MBR; vdb MBR");
        let what = told(&v, "starts", "what");
        assert!(what.starts_with("the partitions of vda, vdb lie"), "{what}");
        assert_eq!(
            told(&v, "sector_size", "what"),
            "512-byte sectors on vda, vdb"
        );
        // The MBR is vda's: the other id is made up.
        let id = at(&v, "/storage/disks/1/partition_table/disk_signature");
        let id = id.as_str().unwrap();
        assert_eq!(
            told(&v, "disk_id", "what"),
            format!("a new disk id: vdb {id}")
        );
        assert_eq!(change(&v, "disk_id"), [format!("vdb.id={id}")]);
    }

    #[test]
    fn a_partuuid_of_an_mbr_makes_its_id_matter() {
        // autorewritten
        let level = |uuid: &str| {
            let mut f = no_log(ubuefi());
            line(&mut f, &format!("PARTUUID={uuid} /old ext4 nofail"));
            let v = made(&f, &[]);
            let risk = told(&v, "disk_id", "risk").starts_with("PARTUUID=, as fstab");
            (told(&v, "disk_id", "level").to_string(), risk)
        };
        assert_eq!(level("11223344-01"), ("start".into(), true));
        for other in ["11223344-", "11223344-1-2", "00000000-01", "1122334-01"] {
            assert_eq!(level(other), ("differs".into(), false), "{other}");
        }
    }

    #[test]
    fn the_old_disk_is_never_too_small() {
        // autorewritten
        // Its size is what the partitions need, and with GPT 33 sectors more:
        // many an installer leaves nothing behind the last one.
        for (f, copy) in [(deb(), 0), (ubuefi(), 33), (rlvm(), 33)] {
            let v = made(&no_log(f.clone()), &[]);
            let (_, start, sectors, _) = *parts(&v).last().unwrap();
            let size = |v: &Value| at(v, SIZE).as_u64().unwrap();
            assert_eq!(size(&v), (start + sectors + copy) * 512);
            assert!(size(&v) <= size(&made(&f, &[])));
        }
        // 128 entries take fewer of the big sectors.
        let v = made(&no_log(ubuefi()), &["vda.sector-size=4096"]);
        let (_, start, sectors, _) = part(&v, 1);
        assert_eq!(at(&v, SIZE).as_u64(), Some((start + sectors + 5) * 4096));
    }

    #[test]
    fn a_partition_starts_on_a_whole_mib() {
        // autorewritten
        let mut f = no_log(deb());
        row_of(&mut f, "/dev/vda1").size = RowSize::Kib(999_425);
        let v = made(&f, &[]);
        assert_eq!(part(&v, 0), (1, 2048, 1_998_850, "0x83"));
        assert_eq!(part(&v, 1).1, 2_002_944);
        // Its last sector is one that it doesn't fill.
        let v = made(&f, &["vda.sector-size=4096"]);
        assert_eq!(part(&v, 0), (1, 256, 249_857, "0x83"));
        assert_eq!(part(&v, 1).1, 250_368);
        // The next one follows an answer too.
        let v = made(&f, &["vda1.start=4096", "vda1.sectors=2000000"]);
        assert_eq!(part(&v, 0), (1, 4096, 2_000_000, "0x83"));
        assert_eq!(part(&v, 1).1, 2_004_992);
    }

    #[test]
    fn a_swap_in_use_has_its_recorded_size() {
        // autorewritten
        let mut f = no_log(deb());
        f.swaps = deb().swaps;
        let v = made(&f, &[]);
        assert_eq!(part(&v, 1).2, 3_999_744);
        let sectors = "/storage/disks/0/partitions/1/sectors";
        assert_eq!(from(&v, sectors), "record");
        assert!(!told(&v, "starts", "what").contains("made up"));
        // The other one's is a guess.
        f.swaps = Found::Absent;
        assert_eq!(from(&made(&f, &[]), sectors), "derived");
    }

    #[test]
    fn the_first_row_of_a_partition_and_the_kernels_last_size_count() {
        let mut f = no_log(deb());
        row(&mut f, &format!("/dev/vda3 / ext4 13000000 {ROOT}"));
        assert_eq!(part(&made(&f, &[]), 2).2, 27_551_744);
        kernel(&mut f, &[("vda3", 13_000_000), ("vda3", 13_500_000)]);
        let v = made(&f, &[]);
        assert_eq!(part(&v, 2), (3, 6_000_640, 27_000_000, "0x83"));
        assert_eq!(from(&v, "/storage/disks/0/partitions/2/sectors"), "log");
    }

    #[test]
    fn a_bios_boot_partition_is_put_into_the_gap() {
        // autorewritten
        let v = made(&no_log(rlvm()), &[]);
        assert_eq!(part(&v, 0), (1, 2048, 2048, BIOS_BOOT));
        assert_eq!(part(&v, 1), (2, 4096, 2_097_152, LINUX));
        assert_eq!(part(&v, 2).1, 2_101_248);
        let what = told(&v, "bios_boot", "what");
        assert_eq!(what, "vda1 is the BIOS boot partition, 1 MiB");
        let open = open(&v);
        for code in ["bios_boot", "disk_id", "lvm_unchecked", "starts"] {
            assert!(open.contains(&code), "{code}: {open:?}");
        }
        assert!(!open.contains(&"bootable"), "{open:?}");
    }

    #[test]
    fn a_small_partition_that_no_row_has_is_the_bios_boot_one() {
        // autorewritten
        let kinds = |kib| {
            let mut f = no_log(rlvm());
            kernel(&mut f, &[("vda1", kib)]);
            let v = made(&f, &[]);
            let all = parts(&v).into_iter();
            all.map(|p| (p.0, p.3 == BIOS_BOOT)).collect::<Vec<_>>()
        };
        assert_eq!(kinds(2048), [(1, true), (2, false), (3, false)]);
        let more = [(1, false), (2, false), (3, false), (4, true)];
        assert_eq!(kinds(2049), more);
        // What has a row has its own use.
        let mut f = no_log(rlvm());
        row(&mut f, "/dev/vda1 swap swap 1020");
        let v = made(&f, &[]);
        assert_eq!(part(&v, 0), (1, 2048, 2048, SWAP));
        assert_eq!(part(&v, 3).3, BIOS_BOOT);
    }

    #[test]
    fn uefi_means_gpt_and_an_esp() {
        // autorewritten
        let v = made(&no_log(ubuefi()), &[]);
        assert_eq!(part(&v, 0), (1, 2048, 1_562_624, ESP));
        assert!(open(&v).contains(&"fat_bits"));
        assert!(!open(&v).contains(&"bios_boot"));
        // The same backup gives the same made-up GUID.
        let id = |v: &Value| at(v, GUID).clone();
        assert_eq!(id(&v), id(&made(&no_log(ubuefi()), &[])));
        let mut other = no_log(ubuefi());
        other.records_sha256 = "0".repeat(64);
        assert_ne!(id(&v), id(&made(&other, &[])));
    }

    #[test]
    fn an_mbr_has_its_own_types() {
        let v = made(&no_log(rlvm()), &["vda.table=dos"]);
        assert_eq!(part(&v, 1).3, "0x8e");
        let v = made(&no_log(ubuefi()), &["vda.table=dos"]);
        assert_eq!(part(&v, 0).3, "0xef");
        // UEFI doesn't look at the active flag.
        assert!(!open(&v).contains(&"bootable"));
    }

    #[test]
    fn a_gap_in_the_numbers_stays_and_is_told_of() {
        let mut f = no_log(ubuefi());
        row_of(&mut f, "/dev/vda2").device = "/dev/vda4".into();
        let v = made(&f, &[]);
        assert_eq!(part(&v, 1).0, 4);
        let what = told(&v, "starts", "what");
        let gap = "long; there may have been a partition vda2 too";
        assert!(what.ends_with(gap), "{what}");
    }

    #[test]
    fn what_cannot_be_worked_out_is_refused() {
        // autorewritten
        let mut f = no_log(deb());
        row_of(&mut f, "/dev/vda3").device = "/dev/vda5".into();
        refused(&f, &[], "needs_log", "logical partitions");
        // The log can be there without it.
        let list = "without the list of partition tables in Mondo's log";
        refused(&f, &[], "needs_log", list);
        // An extended one has 1 KiB.
        let mut f = no_log(deb());
        kernel(&mut f, &[("vda4", 1)]);
        refused(&f, &[], "needs_log", "logical partitions");
        kernel(&mut f, &[("vda4", 2)]);
        assert_eq!(part(&made(&f, &[]), 3).2, 4);

        let mut f = no_log(deb());
        row_of(&mut f, "/dev/vda3").size = RowSize::Kib(3 << 30);
        refused(&f, &[], "needs_log", "too big for an MBR");
        row_of(&mut f, "/dev/vda3").size = RowSize::Kib(u64::MAX);
        refused(&f, &[], "needs_log", "the sizes on vda are too big");
    }

    #[test]
    fn an_mbr_counts_to_32_bits() {
        let f = no_log(deb());
        let v = made(&f, &["vda.sectors=4294967295"]);
        assert_eq!(at(&v, SIZE).as_u64(), Some(4_294_967_295 * 512));
        let more = "vda.sectors=4294967296";
        refused(&f, &[more], "needs_log", "too big for an MBR");
        made(&no_log(ubuefi()), &[more]);
    }

    #[test]
    fn the_first_thing_that_is_wrong_is_told() {
        // autorewritten
        let f = no_log(deb());
        let (kind, sectors) = ("vda1.type=0fc63daf-8483-4772-8e79-3d69d8477de4", u64::MAX);
        let sectors = format!("vda.sectors={sectors}");
        let id = "vda.id=0fc63daf-8483-4772-8e79-3d69d8477de4";
        refused(&f, &[kind, &sectors, id], "usage", "--set vda1.type=");
        refused(&f, &[&sectors, id], "usage", "no disk is that big");
        refused(&f, &["vda.sectors=4294967296", id], "needs_log", "an MBR");
        refused(&f, &[id], "usage", "this disk's id is 8 hex digits");
        // A size before the type of the same partition.
        let start = format!("vda1.start={}", u64::MAX);
        refused(&f, &[&start, kind], "needs_log", "the sizes on vda");
    }

    #[test]
    fn the_table_is_asked_for_where_nothing_tells_it() {
        // autorewritten
        let mut f = no_log(deb());
        f.mbr = Found::Absent;
        grub_module(&mut f, None);
        let s = stopped(&f, &[]);
        assert_eq!(s.why.code, "needs_answer");
        assert_eq!(s.needs[0].name, "vda.table");
        assert!(s.why.text.contains("--set vda.table="), "{}", s.why.text);
        let v = made(&f, &["vda.table=dos"]);
        assert!(!open(&v).contains(&"table"));
        assert!(open(&v).contains(&"disk_id"));
        // Then with a BIOS boot partition.
        let v = made(&f, &["vda.table=gpt"]);
        assert_eq!(part(&v, 3).0, 4);
    }

    #[test]
    fn all_that_is_missing_is_asked_for_at_once() {
        // autorewritten
        let mut f = no_log(deb());
        f.mbr = Found::Absent;
        grub_module(&mut f, None);
        row_of(&mut f, "/dev/vda1").size = RowSize::Kib(0);
        assert_eq!(needs(&f, &[]), ["vda.table", "vda1.sectors"]);
        // Before what is refused, too: that may be for want of an answer.
        let id = "vda.id=11223344";
        assert_eq!(needs(&f, &[id]), ["vda.table", "vda1.sectors"]);
        let set = ["vda.table=dos", "vda1.sectors=1998848"];
        assert_eq!(part(&made(&f, &set), 0).2, 1_998_848);
    }

    #[test]
    fn answers_take_the_place_of_guesses() {
        // autorewritten
        let set = [
            "vda.table=dos",
            "vda.id=11223344",
            "vda.sectors=33554432",
            "vda.sector-size=512",
            "vda1.start=2048",
            "vda1.type=0x83",
            "vda2.start=2000896",
            "vda2.sectors=3999744",
            "vda2.type=0x82",
            "vda3.start=6000640",
            "vda3.type=0x83",
        ];
        let v = made(&no_log(deb()), &set);
        assert_eq!(
            open(&v),
            [
                "bootable",
                "ext_features",
                "ext_inodes",
                "not_known",
                "not_mounted",
                "overruled",
                "running_kernel"
            ]
        );
        let what = told(&v, "overruled", "what");
        assert!(what.contains("6fbfc5db"), "{what}");
        // A size that Mindi made up is nothing to go against, a recorded one is.
        let v = made(&no_log(deb()), &["vda2.sectors=4000000"]);
        assert!(!open(&v).contains(&"overruled"));
        let v = made(&no_log(deb()), &["vda1.sectors=1998000"]);
        let what = told(&v, "overruled", "what");
        assert!(what.ends_with("the backup says 1998848"), "{what}");
    }

    #[test]
    fn what_is_left_of_the_log_is_used() {
        // autorewritten
        // /proc/partitions knows the disk's size, and a partition that no
        // row has.
        let mut f = rlvm();
        f.fdisk = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!(at(&v, SIZE).as_u64(), Some(17_179_869_184));
        assert_eq!(from(&v, SIZE), "log");
        assert_eq!(part(&v, 0).2, 2048);
        assert_eq!(from(&v, "/storage/disks/0/partitions/0/sectors"), "log");
        assert!(!open(&v).contains(&"disk_size"));
        // The answer is in sectors, and so is what it goes against.
        let v = made(&f, &["vda.sectors=33554440"]);
        let what = told(&v, "overruled", "what");
        assert!(what.ends_with("the backup says 33554432"), "{what}");

        // An old form of fdisk's has the size, the sectors and the GUID.
        let mut f = rounded(rlvm());
        vda(&mut f).bytes += 1 << 20;
        let v = made(&f, &[]);
        assert_eq!(at(&v, SIZE).as_u64(), Some(17_180_917_760));
        assert_eq!(from(&v, GUID), "log");
        let open = open(&v);
        assert!(
            !open.contains(&"sector_size") && !open.contains(&"table"),
            "{open:?}"
        );
        assert!(open.contains(&"starts"));
        let why = "Mondo's log has it only in a form that can't be used";
        assert_eq!(told(&v, "starts", "why"), why);
    }

    #[test]
    fn a_sector_size_that_no_disk_has_is_none() {
        for (says, start, guessed) in [(512, 2048, false), (4096, 256, false), (1024, 2048, true)] {
            let mut f = rounded(ubuefi());
            vda(&mut f).sector_size = Some(says);
            let v = made(&f, &[]);
            assert_eq!(part(&v, 0).1, start);
            assert_eq!(open(&v).contains(&"sector_size"), guessed, "{says}");
        }
    }

    #[test]
    fn the_mbr_itself_has_the_id_before_fdisk() {
        // autorewritten
        let mut f = rounded(deb());
        vda(&mut f).id = Some("AABBCCDD".into());
        let id = |f: &Facts| {
            let v = made(f, &[]);
            (
                at(&v, SIGNATURE).as_str().unwrap().to_string(),
                from(&v, SIGNATURE).to_string(),
            )
        };
        assert_eq!(id(&f), ("6fbfc5db".into(), "record".into()));
        // 0 is no id.
        if let Found::Here(m) = &mut f.mbr {
            m.signature = 0;
        }
        assert_eq!(id(&f), ("aabbccdd".into(), "log".into()));
        // Nor is one that the table can't have.
        vda(&mut f).id = Some("38593463-1ce1-4f69-b7fd-dc78158014ff".into());
        assert_eq!(id(&f).1, "derived");
    }

    #[test]
    fn text_that_is_not_understood_is_not_a_missing_log() {
        // autorewritten
        let mut f = deb();
        f.fdisk = Found::Bad(Bad::NotUnderstood(NotUnderstood {
            what: "the log's fdisk section".into(),
            line: 0,
            text: "no disk in it".into(),
        }));
        refused(&f, &[], "not_understood", "no disk in it");
        // One that is cut off is.
        f.fdisk = bad("cut off");
        let v = made(&f, &[]);
        assert!(notes(&v).contains(&"not_read"));
    }

    #[test]
    fn grub_in_the_mbr_and_grub_cfg_must_agree() {
        // autorewritten
        let mut f = no_log(deb());
        grub_module(&mut f, Some("part_gpt"));
        let text = "is dos by BOOTLOADER.MBR, but gpt by grub.cfg.  If one is right, give `--set \
                    vda.table=...`";
        refused(&f, &[], "records_disagree", text);
        assert!(open(&made(&f, &["vda.table=dos"])).contains(&"starts"));
        // fdisk is asked before both.
        f.fdisk = rounded(deb()).fdisk;
        assert_eq!(vda(&mut f).table, Some(TableKind::Dos));
        assert_eq!(table(&made(&f, &[]), 0), "dos");
    }

    #[test]
    fn each_disk_has_the_table_that_its_records_tell() {
        // autorewritten
        let mut f = no_log(deb());
        second_disk(&mut f);
        let tables = |f: &Facts| {
            let v = made(f, &[]);
            [table(&v, 0), table(&v, 1)].map(String::from)
        };
        let core_at = |f: &mut Facts, sector| {
            if let Found::Here(m) = &mut f.mbr {
                m.core_sector = sector;
            }
        };
        // The other one is taken to have the first one's.
        grub_module(&mut f, None);
        assert_eq!(tables(&f), ["dos", "dos"]);
        core_at(&mut f, 2048);
        assert_eq!(tables(&f), ["gpt", "gpt"]);
        // The MBR is vdb's here, and grub.cfg tells of the disk with /boot: both
        // are right.
        grub_module(&mut f, Some("part_msdos"));
        here(&mut f.config).loader_device = Some("/dev/vdb".into());
        assert_eq!(tables(&f), ["dos", "gpt"]);
        // Without GRUB in it the MBR tells nothing.
        if let Found::Here(m) = &mut f.mbr {
            m.grub = false;
        }
        assert_eq!(tables(&f), ["dos", "dos"]);
    }

    #[test]
    fn a_table_is_no_answer_to_a_partition() {
        let f = no_log(deb());
        refused(&f, &["vda.table=gpt", "vda1.type=0x83"], "usage", "a GUID");
    }
}
