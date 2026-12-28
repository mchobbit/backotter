//! `fdisk -l`, as the log has it.

use super::NotUnderstood;
use super::tables::{bad, lines};
use std::collections::{BTreeMap, BTreeSet};

const WHAT: &str = "the log's fdisk section";
/// Blocks in one log: more than fdisk ever lists.
const DISKS_MAX: usize = 4096;
/// Partitions on one disk: more than fdisk ever lists.
const PARTS_MAX: usize = 256;

/// One block: a disk, an LV, a RAM disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// `/dev/vda`.
    pub device: String,
    pub bytes: u64,
    pub sector_size: Option<u32>,
    pub model: Option<String>,
    pub form: Form,
    pub table: Option<TableKind>,
    /// The GUID in lower case, or the signature as 8 hex digits.
    pub id: Option<String>,
    /// Empty unless `form` is `Exact`, and for a `TableKind::Other`.
    pub parts: Vec<Part>,
    /// The first line of the block that wasn't understood.  Then nothing
    /// else of it but `device` can be trusted.
    pub fault: Option<NotUnderstood>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// Every number is one the kernel would give.
    Exact,
    /// Sizes are rounded: GPT by util-linux 2.22 to 2.25.
    Rounded,
    /// Before 2.22, or parted's numbers in that form.
    Cylinders,
    NoTable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableKind {
    Gpt,
    Dos,
    Other(String),
}

/// In the disk's logical sectors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub device: String,
    pub number: u32,
    pub start: u64,
    pub sectors: u64,
    pub active: bool,
    pub kind: PartKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartKind {
    Mbr(u8),
    /// The name fdisk prints: `parttypes::gpt` has its GUID.
    Gpt(String),
}

/// What fdisk calls the types of an MBR disk that matter here.  A row where name and
/// type don't go together is damaged; any other name says nothing.
const NAMES: [(&str, u8); 11] = [
    ("Extended", 0x05),
    ("HPFS/NTFS/exFAT", 0x07),
    ("W95 FAT32", 0x0b),
    ("W95 FAT32 (LBA)", 0x0c),
    ("W95 Ext'd (LBA)", 0x0f),
    ("Linux swap / Solaris", 0x82),
    ("Linux", 0x83),
    ("Linux LVM", 0x8e),
    ("GPT", 0xee),
    ("EFI (FAT-12/16/32)", 0xef),
    ("Linux raid autodetect", 0xfd),
];

/// # Errors
///
/// There is text and not one block in it.  What is wrong in a block is that
/// disk's `fault`.
pub fn parse(text: &[u8]) -> Result<Vec<Disk>, NotUnderstood> {
    // autoreviewed: original kept
    let mut blocks: Vec<Block> = Vec::new();
    let mut stray = None;
    for l in lines(WHAT, text) {
        let (n, line) = match (l, blocks.last_mut()) {
            (Ok(l), _) => l,
            (Err(e), Some(b)) => {
                b.disk.fault.get_or_insert(e);
                continue;
            }
            (Err(e), None) => {
                stray.get_or_insert(e);
                continue;
            }
        };
        if let Some(head) = line.strip_prefix("Disk /").filter(|_| !harmless(line)) {
            if blocks.len() == DISKS_MAX {
                return Err(bad(WHAT, n, line));
            }
            blocks.push(Block::new(n, line, head));
        } else if let Some(b) = blocks.last_mut() {
            if b.disk.fault.is_none() && !harmless(line) && b.take(line).is_none() {
                b.disk.fault = Some(bad(WHAT, n, line));
            }
        } else if !line.trim().is_empty() {
            stray.get_or_insert_with(|| bad(WHAT, n, line));
        }
    }
    if let (true, Some(e)) = (blocks.is_empty(), stray) {
        return Err(e);
    }
    let mut disks: Vec<_> = blocks.into_iter().map(Block::finish).collect();
    // Which of two is the disk?
    let mut times = BTreeMap::new();
    for d in &disks {
        *times.entry(d.device.clone()).or_insert(0) += 1;
    }
    for d in disks.iter_mut().filter(|d| times[&d.device] > 1) {
        let text = format!("Disk {} is listed more than once", d.device);
        d.fail(bad(WHAT, 0, text));
    }
    Ok(disks)
}

/// What fdisk remarks on, or can't open, without harm to what it lists.
/// Some of it comes before the block it is about.
fn harmless(line: &str) -> bool {
    // autoreviewed: original kept
    let between = |a: &str, b: &str| line.starts_with(a) && line.trim_end_matches('.').ends_with(b);
    line.trim().is_empty()
        || between("Partition ", " does not start on physical sector boundary")
        || between("Partition ", " does not end on cylinder boundary")
        || between("Partition table entries are not in disk order", "")
        || between("GPT PMBR size mismatch (", ") will be corrected by write")
        || between("The backup GPT table is ", "")
        || between(
            "The primary GPT table is corrupt, but the backup appears OK",
            "",
        )
        || between("Disk /", " doesn't contain a valid partition table")
        || between("WARNING: fdisk GPT support is currently new", "")
        || between("fdisk: cannot open /", "")
}

/// A block while it is read.
struct Block {
    disk: Disk,
    /// The first line: its number, and all of it.
    line: u32,
    head: String,
    /// Of the whole disk, by the first line.
    sectors: Option<u64>,
    /// Bytes of a sector, by the `Units` line.
    unit: Option<u64>,
    /// Whether these lines have been there.
    model: bool,
    io_size: bool,
    /// By the header of the partitions, once it has been there.
    columns: Option<Columns>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Columns {
    Dos,
    Gpt,
    /// Up to 2.25: blocks in place of sectors.
    DosBlocks,
    /// Up to 2.25: rounded sizes alone.
    GptRounded,
}

impl Block {
    /// LINE is the first one, and HEAD what follows `Disk /` in it.
    fn new(n: u32, line: &str, head: &str) -> Self {
        // autorewritten
        // A line that isn't as it should be still has to name its disk.
        let device = head.split([':', ' ']).next().unwrap_or_default();
        let mut b = Self {
            disk: Disk {
                device: format!("/{device}"),
                bytes: 0,
                sector_size: None,
                model: None,
                form: Form::NoTable,
                table: None,
                id: None,
                parts: Vec::new(),
                fault: None,
            },
            line: n,
            head: line.into(),
            sectors: None,
            unit: None,
            model: false,
            io_size: false,
            columns: None,
        };
        if b.first_line(head).is_none() {
            b.disk.fault = Some(bad(WHAT, n, line));
        }
        b
    }

    /// `dev/vda: 16 GiB, 17179869184 bytes, 33554432 sectors`; the sectors
    /// since 2.22.
    fn first_line(&mut self, head: &str) -> Option<()> {
        // autorewritten
        let (device, sizes) = head.split_once(": ")?;
        if !device.starts_with("dev/") || device.contains(char::is_whitespace) {
            return None;
        }
        self.disk.device = format!("/{device}");
        // `16 GiB` is for people.
        let mut sizes = sizes.split(", ").skip(1);
        self.disk.bytes = number(sizes.next()?.strip_suffix(" bytes")?)?;
        if let Some(sectors) = sizes.next() {
            self.sectors = Some(number(sectors.strip_suffix(" sectors")?)?);
        }
        sizes.next().is_none().then_some(())
    }

    /// A line of the block; `None` if it isn't understood.  What tells
    /// something of the disk can't come twice, but for rows: a second one would
    /// be another disk's.
    fn take(&mut self, line: &str) -> Option<()> {
        // autorewritten
        if let Some(sizes) = line.strip_prefix("Sector size (logical/physical): ") {
            return self.sector_size(sizes);
        }
        // Numbers of no use, and forms that vary: only the size is taken.
        let other = matches!(self.disk.table, Some(TableKind::Other(_)));
        if other || self.disk.form == Form::Cylinders {
            return Some(());
        }
        // With `=` up to 2.25.
        let units = line.strip_prefix("Units: ");
        if let Some(units) = units.or_else(|| line.strip_prefix("Units = ")) {
            return self.units(units);
        }
        let (key, value) = line.split_once(": ").unwrap_or((line, ""));
        match key {
            "Disk model" => {
                first(&mut self.model)?;
                self.disk.model = Some(value.trim().to_owned()).filter(|m| !m.is_empty());
                Some(())
            }
            "I/O size (minimum/optimal)" => first(&mut self.io_size),
            "Disklabel type" | "Disk label type" => {
                let kind = match value {
                    "" => return None,
                    "gpt" => TableKind::Gpt,
                    "dos" => TableKind::Dos,
                    other => TableKind::Other(other.into()),
                };
                set(&mut self.disk.table, kind)
            }
            "Disk identifier" => {
                let id = match self.disk.table {
                    Some(TableKind::Gpt) => guid(value)?,
                    Some(TableKind::Dos) => signature(value)?,
                    // Without a label only before 2.22: those have cylinders.
                    _ => return None,
                };
                set(&mut self.disk.id, id)
            }
            "Alignment offset" | "Geometry" => Some(()),
            // 2.22: `255 heads, 63 sectors/track, 1305 cylinders, ...`.
            _ if line.contains(" heads, ") && line.contains(" sectors/track, ") => Some(()),
            _ => self.table(line),
        }
    }

    /// `sectors of 1 * 512 = 512 bytes`, or cylinders.
    fn units(&mut self, value: &str) -> Option<()> {
        // autorewritten
        if value.starts_with("cylinders of ") && self.unit.is_none() {
            self.disk.form = Form::Cylinders;
            return Some(());
        }
        let sum = value.strip_prefix("sectors of 1 * ")?;
        let (one, all) = sum.strip_suffix(" bytes")?.split_once(" = ")?;
        let unit = number(one)?;
        if number(all)? != unit {
            return None;
        }
        set(&mut self.unit, unit)
    }

    /// `512 bytes / 4096 bytes`: the first is the one that counts.
    fn sector_size(&mut self, value: &str) -> Option<()> {
        let (logical, _) = value.split_once(" bytes / ")?;
        let size = u32::try_from(number(logical)?).ok()?;
        if !size.is_power_of_two() || !(512..=4096).contains(&size) {
            return None;
        }
        set(&mut self.disk.sector_size, size)
    }

    /// The header of the partitions, or a row below it.
    fn table(&mut self, line: &str) -> Option<()> {
        // autorewritten
        let Some(columns) = self.columns else {
            return self.header(line);
        };
        if columns == Columns::GptRounded {
            // A number or a device, and what is left is of no use.
            let start = line.split_whitespace().next()?;
            let known = number(start).is_some() || start.starts_with(&self.disk.device);
            return known.then_some(());
        }
        let part = self.row(line, columns)?;
        if self.disk.parts.len() == PARTS_MAX {
            return None;
        }
        self.disk.parts.push(part);
        Some(())
    }

    /// It has to be one of the table that the label named.
    fn header(&mut self, line: &str) -> Option<()> {
        // autorewritten
        let words: Vec<_> = line.split_whitespace().collect();
        let (kind, columns) = match words.join(" ").as_str() {
            "Device Boot Start End Sectors Size Id Type" => (TableKind::Dos, Columns::Dos),
            "Device Start End Sectors Size Type" => (TableKind::Gpt, Columns::Gpt),
            "Device Boot Start End Blocks Id System" | "Device Boot Start End Blocks Id Type" => {
                (TableKind::Dos, Columns::DosBlocks)
            }
            "# Start End Size Type Name" | "Device Start End Size Type" => {
                (TableKind::Gpt, Columns::GptRounded)
            }
            _ => return None,
        };
        self.columns = Some(columns);
        (self.disk.table == Some(kind)).then_some(())
    }

    /// `/dev/vda1 * 2048 2000895 1998848 976M 83 Linux`.  GPT has neither the
    /// `*` nor the `83`, and the old form has blocks in place of both sizes.
    fn row(&self, line: &str, columns: Columns) -> Option<Part> {
        // autorewritten
        let mut rest = line;
        let device = word(&mut rest)?;
        let mut start = word(&mut rest)?;
        let active = start == "*" && columns != Columns::Gpt;
        if active {
            start = word(&mut rest)?;
        }
        let (start, end) = (number(start)?, number(word(&mut rest)?)?);
        let sectors = end.checked_sub(start)?.checked_add(1)?;

        let size = word(&mut rest)?;
        let agrees = if columns == Columns::DosBlocks {
            size == self.blocks(sectors)?
        } else {
            // `13.1G`, for people.
            let shown = word(&mut rest)?.trim_end_matches(|c: char| c.is_ascii_uppercase());
            let figure =
                !shown.is_empty() && shown.bytes().all(|b| matches!(b, b'0'..=b'9' | b'.'));
            figure && number(size)? == sectors
        };
        if !agrees {
            return None;
        }

        let id = match columns {
            Columns::Gpt => None,
            _ => Some(word(&mut rest)?),
        };
        let name = rest.trim();
        if name.is_empty() {
            return None;
        }
        let kind = match id {
            Some(id) => PartKind::Mbr(Self::mbr_type(id, name)?),
            None => PartKind::Gpt(name.into()),
        };
        Some(Part {
            device: device.into(),
            number: part_number(&self.disk.device, device)?,
            start,
            sectors,
            active,
            kind,
        })
    }

    /// SECTORS as the older form shows them, in KiB.
    fn blocks(&self, sectors: u64) -> Option<String> {
        let bytes = sectors.checked_mul(u64::from(self.disk.sector_size?))?;
        // `+`: half a block more.
        let more = if bytes % 1024 == 0 { "" } else { "+" };
        Some(format!("{}{more}", bytes / 1024))
    }

    /// The type of an MBR partition: ID in hex, if NAME isn't another's.
    fn mbr_type(id: &str, name: &str) -> Option<u8> {
        // autorewritten
        // `from_str_radix` would take a `+`.
        if id.len() > 2 || id.starts_with('+') {
            return None;
        }
        let id = u8::from_str_radix(id, 16).ok()?;
        // GPT behind a protective MBR that fdisk could make nothing of.
        let hidden = id == 0xee;
        let damaged = NAMES.iter().any(|&(n, its)| n == name && its != id);
        (!hidden && !damaged).then_some(id)
    }

    /// The disk, checked for what only the whole block can show.
    fn finish(mut self) -> Disk {
        // autorewritten
        let form = match self.disk.fault.take() {
            Some(fault) => Err(fault),
            None => self
                .complete()
                .map_err(|why| bad(WHAT, self.line, format!("{}: {why}", self.head))),
        };
        match form {
            Ok(form) => self.disk.form = form,
            Err(fault) => self.disk.fail(fault),
        }
        self.disk
    }

    /// The form of the block, or what is wrong with it.
    fn complete(&self) -> Result<Form, &'static str> {
        // autorewritten
        let d = &self.disk;
        if d.form == Form::Cylinders {
            return Ok(Form::Cylinders);
        }
        let sector_size = d.sector_size.map(u64::from);
        let (Some(size), Some(unit), Some(sectors)) = (sector_size, self.unit, self.sectors) else {
            return Err("one of its lines is missing");
        };
        if unit != size || sectors.checked_mul(size) != Some(d.bytes) {
            return Err("its sizes don't agree");
        }
        match d.table {
            None => return Ok(Form::NoTable),
            Some(TableKind::Other(_)) => return Ok(Form::Exact),
            Some(TableKind::Gpt | TableKind::Dos) => {}
        }
        if d.id.is_none() {
            return Err("its table has no identifier");
        }
        let mut numbers = BTreeSet::new();
        for p in &d.parts {
            if !numbers.insert(p.number) {
                return Err("a partition is listed twice");
            }
            let end = p.start.checked_add(p.sectors);
            // Sector 0 is the table's own.
            if p.start == 0 || end.is_none_or(|e| e > sectors) {
                return Err("a partition isn't on the disk");
            }
        }
        Ok(match self.columns {
            Some(Columns::GptRounded) => Form::Rounded,
            _ => Form::Exact,
        })
    }
}

impl Disk {
    /// Leaves nothing that could be used by mistake.
    fn fail(&mut self, fault: NotUnderstood) {
        self.form = Form::NoTable;
        self.table = None;
        self.id = None;
        self.parts.clear();
        self.fault = Some(fault);
    }
}

/// Fills SLOT; `None` if it was full, and then it stays as it is.
fn set<T>(slot: &mut Option<T>, value: T) -> Option<()> {
    slot.is_none().then(|| *slot = Some(value))
}

/// Marks as SEEN; `None` if it was already.
fn first(seen: &mut bool) -> Option<()> {
    (!std::mem::replace(seen, true)).then_some(())
}

/// Takes the next word off REST.
fn word<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let word = rest.split_whitespace().next()?;
    *rest = &rest.trim_start()[word.len()..];
    Some(word)
}

/// Digits alone: `parse` would take a `+`.
fn number(text: &str) -> Option<u64> {
    text.parse().ok().filter(|_| !text.starts_with('+'))
}

/// The number of DEVICE on DISK: `/dev/vda1`, `/dev/nvme0n1p1`, or
/// `/dev/mapper/mpatha-part1`.
fn part_number(disk: &str, device: &str) -> Option<u32> {
    // autorewritten
    let rest = device.strip_prefix(disk)?;
    let marked = rest
        .strip_prefix("-part")
        .or_else(|| rest.strip_prefix('p'));
    let digits = match marked {
        Some(digits) => digits,
        // `/dev/loop12` is a disk, not the second on `/dev/loop1`.
        None if disk.ends_with(|c: char| c.is_ascii_digit()) => return None,
        None => rest,
    };
    if digits.starts_with('0') {
        return None;
    }
    number(digits)?.try_into().ok()
}

/// `C5BE81EF-8E9D-438C-9181-C1B34BC9FE16`, in lower case.
fn guid(text: &str) -> Option<String> {
    let groups = text.split('-').map(str::len);
    let hex = text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    (hex && groups.eq([8, 4, 4, 4, 12])).then(|| text.to_ascii_lowercase())
}

/// `0x6fbfc5db`, always with all its digits: these alone, in lower case.
fn signature(text: &str) -> Option<String> {
    let digits = text.strip_prefix("0x")?;
    let hex = digits.bytes().all(|b| b.is_ascii_hexdigit());
    (hex && digits.len() == 8).then(|| digits.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::gather::fixture;

    /// fdisk of util-linux 2.41 on images made for it.
    const GPT: &str = "\
Disk /dev/sda: 4 GiB, 4294967296 bytes, 8388608 sectors
Disk model: QEMU HARDDISK   
Units: sectors of 1 * 512 = 512 bytes
Sector size (logical/physical): 512 bytes / 512 bytes
I/O size (minimum/optimal): 512 bytes / 512 bytes
Disklabel type: gpt
Disk identifier: C5BE81EF-8E9D-438C-9181-C1B34BC9FE16

Device       Start     End Sectors   Size Type
/dev/sda1       34    2047    2014  1007K BIOS boot
/dev/sda2     2048  206847  204800   100M EFI System
/dev/sda3   300000 1299999 1000000 488.3M unknown
/dev/sda4  1400000 1419999   20000   9.8M Linux user's home
";
    const DOS: &str = "\
Disk /dev/nvme0n1: 4 GiB, 4294967296 bytes, 8388608 sectors
Units: sectors of 1 * 512 = 512 bytes
Sector size (logical/physical): 512 bytes / 512 bytes
I/O size (minimum/optimal): 512 bytes / 512 bytes
Disklabel type: dos
Disk identifier: 0x06f4f283

Device         Boot   Start     End Sectors  Size Id Type
/dev/nvme0n1p1 *       2048  202047  200000 97.7M 83 Linux
/dev/nvme0n1p2       204800 5204799 5000000  2.4G  5 Extended
/dev/nvme0n1p3      6000000 6009998    9999  4.9M  7 HPFS/NTFS/exFAT
/dev/nvme0n1p5       206848  306847  100000 48.8M 82 Linux swap / Solaris
/dev/nvme0n1p6       400000  500000  100001 48.8M 8e Linux LVM

Partition table entries are not in disk order.
";
    const BIG_SECTORS: &str = "\
Disk /dev/vdb: 8 GiB, 8589934592 bytes, 2097152 sectors
Units: sectors of 1 * 4096 = 4096 bytes
Sector size (logical/physical): 4096 bytes / 4096 bytes
I/O size (minimum/optimal): 4096 bytes / 4096 bytes
Disklabel type: gpt
Disk identifier: 25623733-A731-483B-BBDD-A77BCA991118

Device      Start     End Sectors  Size Type
/dev/vdb1     256  131327  131072  512M EFI System
/dev/vdb3  393472 2096895 1703424  6.5G Linux filesystem
";
    /// As versions 2.22 to 2.25 are known to print it, not from a run of one;
    /// so are the next two.
    const OLD_DOS: &str = "\
Disk /dev/sdb: 8589 MB, 8589934592 bytes, 16777216 sectors
Units = sectors of 1 * 512 = 512 bytes
Sector size (logical/physical): 512 bytes / 512 bytes
I/O size (minimum/optimal): 512 bytes / 512 bytes
Disk label type: dos
Disk identifier: 0x000a1b2c

   Device Boot      Start         End      Blocks   Id  System
/dev/sdb1   *        2048     1026047      512000   83  Linux
/dev/sdb2         1026048     1026060           6+  8e  Linux LVM
";
    const OLD_GPT: &str = "\
WARNING: fdisk GPT support is currently new, and therefore in an experimental phase. Use at your own discretion.

Disk /dev/sdc: 10.7 GB, 10737418240 bytes, 20971520 sectors
Units = sectors of 1 * 512 = 512 bytes
Sector size (logical/physical): 512 bytes / 512 bytes
I/O size (minimum/optimal): 512 bytes / 512 bytes
Disk label type: gpt
Disk identifier: 0E2F9E5B-5C0E-4C5B-8C41-0A7A3E0F6B21


#         Start          End    Size  Type            Name
 1         2048      1026047    500M  EFI System      EFI System Partition
 2      1026048     20969471    9.5G  Microsoft basic 
";
    const CYLINDERS: &str = "\
Disk /dev/sdd: 10.7 GB, 10737418240 bytes
255 heads, 63 sectors/track, 1305 cylinders
Units = cylinders of 16065 * 512 = 8225280 bytes
Sector size (logical/physical): 512 bytes / 512 bytes
Disk identifier: 0x000a1b2c

   Device Boot      Start         End      Blocks   Id  System
/dev/sdd1   *           1          13      104391   83  Linux
";

    /// 2048 sectors, up to the table.
    const SMALL: &str = "\
Disk /dev/sda: 1 MiB, 1048576 bytes, 2048 sectors
Units: sectors of 1 * 512 = 512 bytes
Sector size (logical/physical): 512 bytes / 512 bytes
";
    /// What makes a table of SMALL: rows can follow.
    const MBR_ROWS: &str = "\
Disklabel type: dos
Disk identifier: 0x6fbfc5dc
Device Boot Start End Sectors Size Id Type
";
    const GPT_ROWS: &str = "\
Disklabel type: gpt
Disk identifier: 0E2F9E5B-5C0E-4C5B-8C41-0A7A3E0F6B21
Device Start End Sectors Size Type
";
    const BLOCK_ROWS: &str = "\
Disk label type: dos
Disk identifier: 0x6fbfc5dc
Device Boot Start End Blocks Id System
";
    const ROUNDED_ROWS: &str = "\
Disk label type: gpt
Disk identifier: 0E2F9E5B-5C0E-4C5B-8C41-0A7A3E0F6B21
# Start End Size Type Name
";

    const MISSING: &str = "one of its lines is missing";
    const SIZES: &str = "its sizes don't agree";
    const NO_ID: &str = "its table has no identifier";
    const TWICE: &str = "a partition is listed twice";
    const OUTSIDE: &str = "a partition isn't on the disk";

    fn one(text: &str) -> Disk {
        let mut all = parse(text.as_bytes()).unwrap();
        assert_eq!(all.len(), 1, "{text}");
        all.remove(0)
    }

    fn places(d: &Disk) -> Vec<(u32, u64, u64)> {
        d.parts
            .iter()
            .map(|p| (p.number, p.start, p.sectors))
            .collect()
    }

    /// The fault of a block that starts TEXT: line N of it, or, with WHY, the whole block.
    fn fault(text: &str, n: u32, why: &str) -> NotUnderstood {
        // autorewritten
        let line = text.lines().nth(n as usize - 1).unwrap();
        let text = if why.is_empty() {
            line.into()
        } else {
            format!("{line}: {why}")
        };
        NotUnderstood {
            what: "the log's fdisk section".into(),
            line: n,
            text,
        }
    }

    /// Each of LINES can come after BEFORE, which is one block, and be its last.
    #[track_caller]
    fn fine(before: &str, lines: &[&str]) {
        for line in lines {
            assert_eq!(one(&format!("{before}{line}\n")).fault, None, "{line}");
        }
    }

    /// Each of LINES, the next after BEFORE, is the block's fault.
    #[track_caller]
    fn refused(before: &str, lines: &[&str]) {
        let n = u32::try_from(before.lines().count() + 1).unwrap();
        for line in lines {
            let text = format!("{before}{line}\n");
            assert_eq!(one(&text).fault, Some(fault(&text, n, "")));
        }
    }

    /// TEXT is one block; what is wrong is only seen at its end.
    #[track_caller]
    fn whole(text: &str, why: &str) {
        assert_eq!(one(text).fault, Some(fault(text, 1, why)), "{text}");
    }

    #[test]
    fn the_real_logs() {
        // autorewritten
        for (name, id, parts) in [
            (
                "deb",
                "6fbfc5db",
                vec![
                    (1, 2048, 1_998_848),
                    (2, 2_000_896, 3_999_744),
                    (3, 6_000_640, 27_551_744),
                ],
            ),
            (
                "ubuefi",
                "48334649-cf12-462e-ac15-9e95ec9245a6",
                vec![(1, 2048, 1_562_624), (2, 1_564_672, 31_987_712)],
            ),
            (
                "rlvm",
                "38593463-1ce1-4f69-b7fd-dc78158014ff",
                vec![
                    (1, 2048, 2048),
                    (2, 4096, 2_097_152),
                    (3, 2_101_248, 31_451_136),
                ],
            ),
        ] {
            let log = fixture::load(name).log;
            let all = parse(log.fdisk.here().unwrap()).unwrap();
            assert!(all.iter().all(|d| d.fault.is_none()), "{name}: {all:?}");
            let d = all.iter().find(|d| d.device == "/dev/vda").unwrap();
            assert_eq!(
                (d.bytes, d.sector_size, d.form),
                (17_179_869_184, Some(512), Form::Exact)
            );
            assert_eq!((d.id.as_deref(), places(d)), (Some(id), parts), "{name}");
            let ram = all
                .iter()
                .find(|d| d.device.starts_with("/dev/ram"))
                .unwrap();
            assert_eq!((ram.form, ram.table.as_ref()), (Form::NoTable, None));
        }
        let log = fixture::load("rlvm").log;
        let all = parse(log.fdisk.here().unwrap()).unwrap();
        let lv = |n: &str| all.iter().find(|d| d.device.ends_with(n)).unwrap().bytes;
        assert_eq!(
            (lv("lvm-root"), lv("lvm-swap")),
            (14_382_268_416, 1_719_664_640)
        );
    }

    #[test]
    fn gpt_and_dos_tables() {
        // autorewritten
        let d = one(GPT);
        assert_eq!((d.fault.as_ref(), d.form), (None, Form::Exact));
        assert_eq!(
            (d.table.as_ref(), d.model.as_deref()),
            (Some(&TableKind::Gpt), Some("QEMU HARDDISK"))
        );
        let of = [
            (1, 34, 2014),
            (2, 2048, 204_800),
            (3, 300_000, 1_000_000),
            (4, 1_400_000, 20000),
        ];
        assert_eq!(places(&d), of);
        assert_eq!(d.parts[3].kind, PartKind::Gpt("Linux user's home".into()));

        let d = one(DOS);
        assert_eq!((d.fault.as_ref(), d.model.as_ref()), (None, None));
        assert_eq!(
            (d.table.as_ref(), d.id.as_deref()),
            (Some(&TableKind::Dos), Some("06f4f283"))
        );
        let rows: Vec<_> = d
            .parts
            .iter()
            .map(|p| (p.number, p.active, p.kind.clone()))
            .collect();
        let of = [
            (1, true, PartKind::Mbr(0x83)),
            (2, false, PartKind::Mbr(5)),
            (3, false, PartKind::Mbr(7)),
            (5, false, PartKind::Mbr(0x82)),
            (6, false, PartKind::Mbr(0x8e)),
        ];
        assert_eq!(rows, of);
        assert_eq!(d.parts[4].device, "/dev/nvme0n1p6");

        let d = one(BIG_SECTORS);
        assert_eq!((d.fault.as_ref(), d.sector_size), (None, Some(4096)));
        assert_eq!(places(&d), [(1, 256, 131_072), (3, 393_472, 1_703_424)]);

        // With CR LF, and without an end to the last line.
        for text in [GPT, DOS] {
            assert_eq!(one(&text.replace('\n', "\r\n")), one(text));
            assert_eq!(one(text.trim_end()), one(text));
        }
    }

    #[test]
    fn the_older_forms_are_told_apart() {
        // autorewritten
        let d = one(OLD_DOS);
        assert_eq!((d.fault.as_ref(), d.form), (None, Form::Exact));
        assert_eq!(places(&d), [(1, 2048, 1_024_000), (2, 1_026_048, 13)]);
        assert!(d.parts[0].active && !d.parts[1].active);
        assert_eq!(one(&OLD_DOS.replace("System", "Type")), d);

        let d = one(OLD_GPT);
        assert_eq!(
            (d.fault.as_ref(), d.form, d.parts.len()),
            (None, Form::Rounded, 0)
        );
        assert_eq!(
            d.id.as_deref(),
            Some("0e2f9e5b-5c0e-4c5b-8c41-0a7a3e0f6b21")
        );

        let d = one(CYLINDERS);
        assert_eq!(
            (d.fault.as_ref(), d.form, d.parts.len()),
            (None, Form::Cylinders, 0)
        );
        assert_eq!((d.bytes, d.sector_size), (10_737_418_240, Some(512)));
        assert_eq!((d.table, d.id), (None, None));
    }

    #[test]
    fn other_tables_and_no_table() {
        // autorewritten
        let sun = "Disk /dev/sde: 1 GiB, 1073741824 bytes, 2097152 sectors\n\
            Geometry: 255 heads, 63 sectors/track, 130 cylinders\n\
            Units: sectors of 1 * 512 = 512 bytes\n\
            Sector size (logical/physical): 512 bytes / 512 bytes\n\
            I/O size (minimum/optimal): 512 bytes / 512 bytes\n\
            Disklabel type: sun\n\nDevice Start End Sectors Size Id Type Flags\n";
        let d = one(sun);
        assert_eq!((d.fault, d.form), (None, Form::Exact));
        assert_eq!(d.table, Some(TableKind::Other("sun".into())));
        // The value is taken as it is.
        let d = one(&GPT.replace("type: gpt", "type: gpt "));
        assert_eq!(d.table, Some(TableKind::Other("gpt ".into())));
        assert_eq!((d.fault, d.id, d.parts), (None, None, vec![]));

        let d = one(SMALL);
        assert_eq!((d.fault, d.form, d.table), (None, Form::NoTable, None));
        // A label, and no partition yet.
        let empty = GPT.lines().take(7).collect::<Vec<_>>().join("\n");
        let d = one(&empty);
        assert_eq!((d.fault, d.form), (None, Form::Exact));
        assert_eq!((d.table, d.parts.len()), (Some(TableKind::Gpt), 0));
    }

    /// Of cylinders and of other tables only the sector size is read.
    #[test]
    fn where_only_the_size_is_taken() {
        // autorewritten
        let cylinders = "Disk /dev/sda: 1 MiB, 1048576 bytes\nUnits = cylinders of 1\n";
        let sun = &format!("{SMALL}Disklabel type: sun\n");
        for text in [cylinders, sun] {
            let any = ["rubbish", "Disklabel type: ", "Disk identifier: x"];
            fine(text, &any);
            fine(text, &["Units: x", "Sector size (logical/physical)"]);
            refused(text, &["Sector size (logical/physical): x"]);
        }
        // Told once, wherever.
        let size = "Sector size (logical/physical): 4096 bytes / 4096 bytes";
        refused(sun, &[size]);
        let sized = format!("{cylinders}{size}\n");
        assert_eq!(one(&sized).sector_size, Some(4096));
        refused(&sized, &[size]);

        // Units after the label aren't seen.
        let (first, rest) = SMALL.split_once('\n').unwrap();
        whole(&format!("{first}\nDisklabel type: sun\n{rest}"), MISSING);
        // Cylinders only in place of sectors.
        refused(SMALL, &["Units = cylinders of 1"]);
        // No fdisk prints them last.  What came before stays.
        let late = DOS.replace("Units: sectors of 1 * 512 = 512 bytes\n", "");
        let d = one(&(late + "Units = cylinders of 1\n"));
        assert_eq!((d.fault, d.form), (None, Form::Cylinders));
        assert_eq!((d.table, d.parts.len()), (Some(TableKind::Dos), 5));
    }

    #[test]
    fn remarks_are_no_disks_fault() {
        // autorewritten
        let noisy = format!(
            "fdisk: cannot open /dev/sr0: No medium found\n\
             GPT PMBR size mismatch (8388607 != 6291455) will be corrected by write.\n\
             The backup GPT table is not on the end of the device.\n{GPT}\
             Partition 1 does not start on physical sector boundary.\n\
             fdisk: cannot open /dev/fd0: No such device or address\n\n{DOS}"
        );
        let all = parse(noisy.as_bytes()).unwrap();
        assert_eq!(all, [one(GPT), one(DOS)]);

        for text in [GPT, SMALL] {
            fine(
                text,
                &[
                    "Partition 1 does not start on physical sector boundary",
                    "Partition 1 does not start on physical sector boundary...",
                    "Partition 2 does not end on cylinder boundary.",
                    "Partition table entries are not in disk order.",
                    "GPT PMBR size mismatch (1 != 2) will be corrected by write.",
                    "The backup GPT table is corrupt, but the primary appears OK, so that will be used.",
                    "The primary GPT table is corrupt, but the backup appears OK, so that will be used.",
                    "Disk /dev/sdb doesn't contain a valid partition table",
                    "WARNING: fdisk GPT support is currently new, and so on",
                    "fdisk: cannot open /dev/sr0: No medium found",
                    "\u{a0}\u{3000} ",
                ],
            );
            refused(
                text,
                &[
                    "Partition 1 does not start",
                    "Partition1 does not start on physical sector boundary",
                    "Partition 1does not start on physical sector boundary",
                    "Partition 1 does not start on physical sector boundary. ",
                    " Partition 2 does not end on cylinder boundary.",
                    "Partition2 does not end on cylinder boundary.",
                    "Partition 2does not end on cylinder boundary.",
                    "Partition table entries are in disk order.",
                    "GPT PMBR size mismatch (1 != 2) will be corrected by w",
                    "GPT PMBR size mismatch (1 != 2 will be corrected by write.",
                    "GPT PMBR size mismatch 1 != 2) will be corrected by write.",
                    "The backup GPT table isn't there",
                    "The primary GPT table is corrupt",
                    "Disk sdb doesn't contain a valid partition table",
                    "WARNING: something else",
                    "fdisk: cannot open it",
                ],
            );
        }
    }

    #[test]
    fn a_fault_is_one_disks_own() {
        // autorewritten
        let other = one(DOS);
        // The line that isn't understood, or 1 and what is wrong with the whole.
        for (from, to, line, why) in [
            ("2014", "2015", 10, ""),
            ("8388608 sectors", "8388607 sectors", 1, SIZES),
            ("4294967296 bytes", "4294967297 bytes", 1, SIZES),
            ("1 * 512 = 512", "1 * 512 = 4096", 3, ""),
            ("1 * 512 = 512", "2 * 512 = 1024", 3, ""),
            ("1 * 512 = 512", "1 * 4096 = 4096", 1, SIZES),
            ("l): 512", "l): 4096", 1, SIZES),
            ("l): 512", "l): 500", 4, ""),
            (", 8388608 sectors", "", 1, MISSING),
            ("Disk identifier: C5", "Disk identifier: 5", 7, ""),
            ("Disklabel type: gpt", "Disklabel type: dos", 7, ""),
            ("Disklabel type: gpt", "Disklabel type: ", 6, ""),
            ("Disklabel type: gpt\n", "", 6, ""),
            ("/dev/sda2 ", "/dev/sda1 ", 1, TWICE),
            ("/dev/sda2 ", "/dev/sdb2 ", 11, ""),
            ("/dev/sda2 ", "/dev/sda0 ", 11, ""),
            ("/dev/sda2 ", "/dev/sda ", 11, ""),
            ("BIOS boot", "", 10, ""),
            ("1007K", "x", 10, ""),
            ("  34    2047    2014 ", "   0    2047    2048 ", 1, OUTSIDE),
            ("1400000 1419999", "8400000 8419999", 1, OUTSIDE),
            ("Device       Start", "Device       Begin", 9, ""),
            ("I/O size", "Something new: 5\nI/O size", 5, ""),
            ("I/O", "I/O size: a\nUnits: b\nI/O size: c\nI/O", 5, ""),
            ("EFI System", "EFI \u{1b}[2J", 11, ""),
            // No start of a block: what follows is still the one before's.
            ("Disk model", "Disk /dev/\u{1b}: x\nDisk model", 2, ""),
        ] {
            assert!(GPT.contains(from), "{from}");
            let spoiled = GPT.replacen(from, to, 1);
            let all = parse(format!("{spoiled}\n{DOS}").as_bytes()).unwrap();
            assert_eq!(all.len(), 2, "{from}");
            let d = &all[0];
            assert_eq!(d.fault, Some(fault(&spoiled, line, why)), "{from} -> {to}");
            // The rest of it can't be used by mistake.
            assert_eq!(d.device, "/dev/sda");
            assert_eq!((d.form, &d.table), (Form::NoTable, &None), "{from}");
            assert_eq!((&d.id, d.parts.len()), (&None, 0), "{from}");
            assert_eq!(all[1], other, "{from}");
        }
        // Without one of its lines.
        for (start, why) in [("Units", MISSING), ("Sector", MISSING), ("Disk id", NO_ID)] {
            let left: Vec<_> = GPT.lines().filter(|l| !l.starts_with(start)).collect();
            whole(&left.join("\n"), why);
        }
        // Not UTF-8: the text is as near as can be.
        let d = &parse(&[GPT.as_bytes(), b"a\xff\n"].concat()).unwrap()[0];
        let f = d.fault.as_ref().unwrap();
        assert_eq!((f.line, f.text.as_str()), (14, "a\u{fffd}"));
    }

    #[test]
    fn the_first_fault_counts() {
        // autorewritten
        // Of two lines, and the block is not read on.
        let text = format!("{SMALL}one\nDisk model: x\n\u{1b}\ntwo\n");
        let d = one(&text);
        assert_eq!(d.fault, Some(fault(&text, 4, "")));
        assert_eq!(d.model, None);
        // What was read before stays.
        assert_eq!((d.bytes, d.sector_size), (1_048_576, Some(512)));
        let d = one(&GPT.replace("Disklabel type: gpt", "x"));
        assert_eq!(d.model.as_deref(), Some("QEMU HARDDISK"));

        // Of a line and the whole.
        let sizes = SMALL.replace("2048 sectors", "2047 sectors");
        refused(&sizes, &["x"]);

        // Of the whole: each of these has the faults of those below it too.
        let (label, _) = GPT_ROWS.split_once("Disk id").unwrap();
        let header = "Device Start End Sectors Size Type\n";
        let both = "/dev/sda1 1 9 9 1K x\n/dev/sda1 0 9 10 1K x\n";
        let first = "Disk /dev/sda: 1 MiB, 1048576 bytes\n";
        whole(&format!("{first}{label}{header}{both}"), MISSING);
        whole(&format!("{sizes}{label}{header}{both}"), SIZES);
        whole(&format!("{SMALL}{label}{header}{both}"), NO_ID);
        whole(&format!("{SMALL}{GPT_ROWS}{both}"), TWICE);
        // Row by row.
        let past = "/dev/sda2 2048 2048 1 1K x\n";
        whole(&format!("{SMALL}{GPT_ROWS}{past}{both}"), OUTSIDE);
    }

    #[test]
    fn the_first_line() {
        // autorewritten
        // The device as near as can be told, and the bytes as far as they were read.
        for (line, device, bytes) in [
            ("Disk /dev/sda: odd", "/dev/sda", 0),
            ("Disk /", "/", 0),
            ("Disk /dev/a:b: x", "/dev/a:b", 0),
            ("Disk /dev/a:b x", "/dev/a", 0),
            ("Disk /dev/a\tb: 1, 512 bytes, 1 sectors", "/dev/a\tb", 0),
            ("Disk /dev/a b: 1, 512 bytes, 1 sectors", "/dev/a", 0),
            ("Disk /devil: 1, 512 bytes, 1 sectors", "/devil", 0),
            ("Disk /dev/a: 512 bytes, 1 sectors", "/dev/a", 0),
            ("Disk /dev/a: 1, +512 bytes, 1 sectors", "/dev/a", 0),
            ("Disk /dev/a: 1, 18446744073709551616 bytes", "/dev/a", 0),
            ("Disk /dev/a: 1,  bytes, 1 sectors", "/dev/a", 0),
            ("Disk /dev/a: 1, 512 bytes, 1 sector", "/dev/a", 512),
            ("Disk /dev/a: 1, 512 bytes, 1 sectors, 2", "/dev/a", 512),
            ("Disk /dev/a: 1, 512 bytes, ", "/dev/a", 512),
        ] {
            // Its other lines aren't looked at.
            let d = one(&format!("{line}\nUnits: x\n"));
            assert_eq!((d.device.as_str(), d.bytes), (device, bytes), "{line}");
            assert_eq!(d.fault, Some(fault(line, 1, "")));
        }
        let rest = SMALL.split_once('\n').unwrap().1;
        for line in [
            "Disk /dev/a:b: , 1048576 bytes, 2048 sectors",
            "Disk /dev/a:b: x: y, 01048576 bytes, 02048 sectors",
        ] {
            let d = one(&format!("{line}\n{rest}"));
            assert_eq!((d.fault, d.device.as_str()), (None, "/dev/a:b"));
        }
        // As many bytes as there can be.
        let most = "Disk /dev/a: x, 18446744073709551615 bytes, 36028797018963968 sectors";
        whole(&format!("{most}\n{rest}"), SIZES);
    }

    #[test]
    fn lines_that_come_once() {
        // autorewritten
        for line in [
            "Disk model: x",
            // Empty, but there.
            "Disk model: ",
            "I/O size (minimum/optimal): 1",
        ] {
            refused(&format!("{SMALL}{line}\n"), &[line]);
        }
        for (line, model) in [
            ("Disk model:   ", None),
            ("Disk model", None),
            ("Disk model: a: b  c ", Some("a: b  c")),
        ] {
            let d = one(&format!("{SMALL}{line}\n"));
            assert_eq!((d.fault, d.model.as_deref()), (None, model));
        }
        let (_, sizes) = SMALL.split_once('\n').unwrap();
        refused(SMALL, &sizes.lines().collect::<Vec<_>>());
        let table = format!("{SMALL}{MBR_ROWS}");
        refused(&table, &MBR_ROWS.lines().collect::<Vec<_>>());
        refused(&table, &["Disk label type: gpt"]);

        for line in [
            "Alignment offset: 3584 bytes",
            "Geometry: 255 heads, 63 sectors/track, 1 cylinders",
            "Geometry",
            "255 heads, 63 sectors/track, 1 cylinders, total 2048 sectors",
        ] {
            fine(&format!("{SMALL}{line}\n"), &[line]);
        }
        refused(
            SMALL,
            &[
                "Disk model:",
                "disk model: x",
                "Disklabel type",
                "Disklabel type: ",
                "255 heads, 63 sectors",
                "255 heads,63 sectors/track, 1 cylinders",
                "255 heads, 63 sectors/track,1 cylinders",
            ],
        );
    }

    #[test]
    fn what_a_line_can_say() {
        // autorewritten
        let lines: Vec<_> = SMALL.lines().collect();
        let [first, units, size] = lines[..] else {
            panic!("{SMALL}")
        };
        let text = format!("{first}\n{size}\n");
        fine(
            &text,
            &[
                "Units = sectors of 1 * 512 = 512 bytes",
                "Units: sectors of 1 * 0512 = 512 bytes",
            ],
        );
        refused(
            &text,
            &[
                "Units: sectors of 1 * 512 = +512 bytes",
                "Units: sectors of 1 * 512 = 512",
                "Units: sectors of 1 * x = x bytes",
                "Units = cylinders of",
                "Units",
            ],
        );

        // Of the second size nothing is asked.
        let size =
            |bytes: &str| format!("Sector size (logical/physical): {bytes} bytes / x bytes / ");
        for bytes in [512, 1024, 2048, 4096] {
            let sectors = format!("{} sectors", 1_048_576 / bytes);
            let first = first.replace("2048 sectors", &sectors);
            let units = units.replace("512", &bytes.to_string());
            let d = one(&format!("{first}\n{units}\n{}", size(&format!("0{bytes}"))));
            assert_eq!((d.fault, d.sector_size), (None, Some(bytes)));
        }
        // The last is 512 more than an u32 can be.
        for bytes in ["", "+512", "0", "256", "513", "1536", "8192", "4294967808"] {
            refused(&format!("{first}\n{units}\n"), &[&size(bytes)]);
        }

        let text = format!("{first}\n{units}\n");
        refused(&text, &["Sector size (logical/physical): 512 bytes /"]);

        refused(SMALL, &["Disk identifier: 0x6fbfc5dc"]);
        let dos = one(&format!(
            "{SMALL}Disklabel type: dos\nDisk identifier: 0x6FBFC5DC\n"
        ));
        assert_eq!((dos.fault, dos.id.as_deref()), (None, Some("6fbfc5dc")));
        for (kind, id) in [
            ("dos", "0X6fbfc5dc"),
            ("dos", "6fbfc5dc"),
            ("dos", "0x6fbfc5d"),
            ("dos", "0x6fbfc5dcc"),
            ("dos", "0x6fbfc5dg"),
            ("dos", "0x6fbfc5dc "),
            ("gpt", "0x6fbfc5dc"),
            ("gpt", "0e2f9e5b-5c0e-4c5b-8c41-0a7a3e0f6b2g"),
            ("gpt", "0e2f9e5b-5c0e-4c5b-8c410-a7a3e0f6b21"),
            ("gpt", "0e2f9e5b-5c0e-4c5b-8c41"),
            ("gpt", "0e2f9e5b-5c0e-4c5b-8c41-0a7a3e0f6b21-"),
            ("gpt", "0e2f9e5b-5c0e-4c5b-8c41-0a7a3e0f6b21 "),
        ] {
            let text = format!("{SMALL}Disklabel type: {kind}\n");
            refused(&text, &[&format!("Disk identifier: {id}")]);
        }
    }

    #[test]
    fn headers() {
        // autorewritten
        let tables = [MBR_ROWS, BLOCK_ROWS, GPT_ROWS, ROUNDED_ROWS];
        let parts = tables.map(|t| t.trim_end().rsplit_once('\n').unwrap());
        for (n, (label, header)) in parts.into_iter().enumerate() {
            let above = format!("{SMALL}{label}\n");
            // Any space between the words, but no other words, and no row before it.
            fine(&above, &[header, &header.replace(' ', "\t \u{a0}")]);
            let longer = format!("{header} x");
            refused(&above, &[&longer, &header[2..], "/dev/sda1 1 1 1 1K x"]);
            // Without a label, and below one of the other kind.
            refused(SMALL, &[header]);
            let (other, _) = parts[(n + 2) % 4];
            refused(&format!("{SMALL}{other}\n"), &[header]);
        }

        let numbered = format!("{SMALL}{ROUNDED_ROWS}");
        let named = numbered.replace("# Start End Size Type Name", "Device Start End Size Type");
        assert_eq!(one(&named).form, Form::Rounded);
        for text in [&numbered, &named] {
            fine(text, &["/dev/sda1 x", " 1 x", "18446744073709551615"]);
            refused(text, &["/dev/sdb1 x", "+1 x", "18446744073709551616"]);
        }
    }

    #[test]
    fn rows_agree_with_themselves() {
        // autorewritten
        let gpt = &format!("{SMALL}{GPT_ROWS}");
        fine(
            gpt,
            &[
                "/dev/sda1 1 1 1 1K x",
                "/dev/sda1 0010 11 02 1K x",
                // The size is for people.
                "/dev/sda1 10 11 2 1 x",
                "/dev/sda1 10 11 2 1.5M x",
                "/dev/sda1 10 11 2 1KIB x",
            ],
        );
        refused(
            gpt,
            &[
                "/dev/sda1 11 10 0 1K x",
                "/dev/sda1 10 11 1 1K x",
                "/dev/sda1 +10 11 2 1K x",
                "/dev/sda1 0 18446744073709551615 0 1K x",
                "/dev/sda1 0 18446744073709551615 18446744073709551615 1K x",
                "/dev/sda1 * 10 11 2 1K x",
                "/dev/sda1 10 11 2 1,5M x",
                "/dev/sda1 10 11 2 1k x",
                "/dev/sda1 10 11 2 M x",
                "/dev/sda1 10 11 2 1K",
                "/dev/sda1 10 11 2 1K  \u{a0}",
                "/dev/sda1 10 11 2",
                "/dev/sda1",
            ],
        );
        let mbr = &format!("{SMALL}{MBR_ROWS}");
        fine(
            mbr,
            &[
                "/dev/sda1 * 10 11 2 1K 83 x",
                "/dev/sda1 10 11 2 1K 0 x",
                "/dev/sda1 10 11 2 1K fF x",
            ],
        );
        refused(
            mbr,
            &[
                "/dev/sda1 * * 10 11 2 1K 83 x",
                "/dev/sda1 *10 11 2 1K 83 x",
                "/dev/sda1 10 11 2 1K 83",
                "/dev/sda1 10 11 2 1K 083 x",
                "/dev/sda1 10 11 2 1K +5 x",
                "/dev/sda1 10 11 2 1K 8g x",
                // GPT, and fdisk could make nothing of it.
                "/dev/sda1 10 11 2 1K ee GPT",
                "/dev/sda1 10 11 2 1K EE x",
                "/dev/sda1 10 11 2 1K ef GPT",
            ],
        );
        // In KiB, and half a one more.
        let blocks = &format!("{SMALL}{BLOCK_ROWS}");
        fine(
            blocks,
            &[
                "/dev/sda1 * 10 11 1 83 x",
                "/dev/sda1 10 10 0+ 83 x",
                "/dev/sda1 10 12 1+ 83 x",
            ],
        );
        refused(
            blocks,
            &[
                "/dev/sda1 10 11 2 83 x",
                "/dev/sda1 10 11 01 83 x",
                "/dev/sda1 10 11 1+ 83 x",
                "/dev/sda1 10 12 1 83 x",
                // 1 << 55 sectors: more bytes than there can be.
                "/dev/sda1 1 36028797018963968 0 83 x",
            ],
        );
        // Without the sector size nobody knows.
        let (units, _) = SMALL.split_once("Sector").unwrap();
        let row = "/dev/sda1 10 11 1 83 x";
        refused(&format!("{units}{BLOCK_ROWS}"), &[row]);

        // The name can have anything in it but space at its ends, and only an MBR's
        // is compared with an id.
        for (shown, name) in [
            ("a: b  c\td", "a: b  c\td"),
            (" x \u{a0}", "x"),
            ("82 Linux", "82 Linux"),
        ] {
            let d = one(&format!("{gpt}/dev/sda1 10 11 2 1K {shown}\n"));
            assert_eq!(d.parts[0].kind, PartKind::Gpt(name.into()));
        }
    }

    #[test]
    fn a_partition_is_on_the_disk() {
        // autorewritten
        let gpt = &format!("{SMALL}{GPT_ROWS}");
        fine(
            gpt,
            &["/dev/sda1 1 2047 2047 1K x", "/dev/sda1 2047 2047 1 1K x"],
        );
        for row in [
            "0 2047 2048",
            "2047 2048 2",
            "2048 2048 1",
            "18446744073709551615 18446744073709551615 1",
        ] {
            whole(&format!("{gpt}/dev/sda1 {row} 1K x\n"), OUTSIDE);
        }
    }

    /// One wrong bit makes 83 an 82; the name beside it stays.
    #[test]
    fn a_type_that_is_not_its_name_is_damage() {
        // autorewritten
        let mbr = &format!("{SMALL}{MBR_ROWS}");
        for (id, name) in [
            ("5", "Extended"),
            ("7", "HPFS/NTFS/exFAT"),
            ("b", "W95 FAT32"),
            ("c", "W95 FAT32 (LBA)"),
            ("f", "W95 Ext'd (LBA)"),
            ("82", "Linux swap / Solaris"),
            ("83", "Linux"),
            ("8e", "Linux LVM"),
            ("ef", "EFI (FAT-12/16/32)"),
            ("fd", "Linux raid autodetect"),
        ] {
            let row = |id: &str, name: &str| format!("/dev/sda1 1 9 9 5K {id} {name}");
            // `Something else` can be a name of another fdisk's.
            fine(mbr, &[&row(id, name), &row(id, "Something else")]);
            fine(mbr, &[&row("80", &name.to_lowercase())]);
            refused(mbr, &[&row("80", name), &row("80", &format!(" {name} "))]);
        }
        let swapped = DOS.replace("82 Linux swap / Solaris", "82 Linux");
        assert_eq!(one(&swapped).fault, Some(fault(&swapped, 12, "")));
    }

    #[test]
    fn two_blocks_of_one_device() {
        // autorewritten
        // The second has a fault of its own already.
        let odd = "Disk /dev/sda: odd\n";
        let all = parse(format!("{GPT}\n{DOS}\n{odd}").as_bytes()).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[1], one(DOS));
        for d in [&all[0], &all[2]] {
            let fault = d.fault.as_ref().unwrap();
            assert_eq!((fault.what.as_str(), fault.line), (WHAT, 0));
            assert_eq!(fault.text, "Disk /dev/sda is listed more than once");
            assert_eq!((d.form, &d.table), (Form::NoTable, &None));
            assert_eq!((&d.id, d.parts.len()), (&None, 0));
        }
    }

    #[test]
    fn text_without_a_disk_is_not_understood() {
        // autorewritten
        for blank in ["", "\n\n", " \t\n\u{a0}\u{3000}\r\n"] {
            assert_eq!(parse(blank.as_bytes()).unwrap(), []);
        }
        // The first line that has something on it, remarks too.
        for (text, line) in [
            ("\nfdisk: cannot open /dev/sda: Permission denied\nx\n", 2),
            ("\nPlatte /dev/sda: 4 GiB\nx\n", 2),
            ("Disk /dev/sda doesn't contain a valid partition table\n", 1),
            (" Disk /dev/sda: 1 MiB, 1048576 bytes, 2048 sectors\n", 1),
            ("\n\n\u{1b}\nx\n", 3),
            ("x\n\u{1b}\n", 1),
        ] {
            let e = parse(text.as_bytes()).unwrap_err();
            assert_eq!(e, fault(text, line, ""));
        }
        assert_eq!(parse(b"\xff\n").unwrap_err().line, 1);
        // Forgotten as soon as there is a disk.
        assert_eq!(one(&format!("x\n\u{1b}\n{SMALL}")), one(SMALL));
    }

    #[test]
    fn the_most_that_is_read() {
        // autorewritten
        let disk = |n: usize| format!("Disk /dev/a{n}: x\n");
        let most: String = (1..=DISKS_MAX).map(disk).collect();
        assert_eq!(parse(most.as_bytes()).unwrap().len(), 4096);
        // Whatever came before.
        let more = format!("{most}{}{}", disk(4097), disk(4098));
        assert_eq!(parse(more.as_bytes()).unwrap_err(), fault(&more, 4097, ""));

        let row = |n: usize| format!("/dev/sda{n} {n} {n} 1 512B x");
        let most: Vec<_> = (1..=PARTS_MAX).map(row).collect();
        let most = format!("{SMALL}{GPT_ROWS}{}\n", most.join("\n"));
        let d = one(&most);
        assert_eq!((d.fault, d.parts.len()), (None, 256));
        refused(&most, &[&row(257)]);
    }

    /// Wherever a log ends, a table has its identifier, and a faulty disk has no table.
    #[test]
    fn cut_anywhere() {
        // autorewritten
        for text in [GPT, DOS, OLD_DOS, OLD_GPT, CYLINDERS] {
            for n in (0..text.len()).step_by(3) {
                for d in parse(&text.as_bytes()[..n]).unwrap_or_default() {
                    let told = match d.table {
                        Some(TableKind::Gpt | TableKind::Dos) => d.id.is_some(),
                        Some(TableKind::Other(_)) | None => d.id.is_none() && d.parts.is_empty(),
                    };
                    assert!(told, "{n}: {d:?}");
                    assert!(d.fault.is_none() || d.table.is_none(), "{n}: {d:?}");
                }
            }
        }
    }

    #[test]
    fn the_numbers_of_partitions() {
        // autorewritten
        for (disk, part, n) in [
            ("/dev/sda", "/dev/sda12", Some(12)),
            ("/dev/sda", "/dev/sdap1", Some(1)),
            ("/dev/nvme0n1", "/dev/nvme0n1p3", Some(3)),
            ("/dev/mapper/mpatha", "/dev/mapper/mpatha-part1", Some(1)),
            ("/dev/mapper/mpatha", "/dev/mapper/mpathap1", Some(1)),
            ("/dev/loop1", "/dev/loop1-part2", Some(2)),
            ("/dev/loop1", "/dev/loop12", None),
            ("/dev/sda", "/dev/sda", None),
            ("/dev/sda", "/dev/sdb1", None),
            ("/dev/sda", "/dev/sda-part", None),
            ("/dev/sda", "/dev/sda0", None),
            ("/dev/sda", "/dev/sda01", None),
            ("/dev/sda", "/dev/sda+1", None),
            ("/dev/sda", "/dev/sda1x", None),
            ("/dev/sda", "/dev/sda4294967295", Some(u32::MAX)),
            ("/dev/sda", "/dev/sda4294967296", None),
            ("/dev/sda", "/dev/sda99999999999", None),
        ] {
            assert_eq!(part_number(disk, part), n, "{part}");
        }
    }
}
