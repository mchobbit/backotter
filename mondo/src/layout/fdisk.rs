//! `fdisk -l`, as the log has it.

use super::NotUnderstood;
use super::tables::{bad, lines};
use std::collections::{BTreeMap, BTreeSet};

const WHAT: &str = "the log's fdisk section";
/// More than fdisk ever lists, and partitions on one disk.
const DISKS_MAX: usize = 4096;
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

/// The names that fdisk prints beside the types of an MBR disk that matter here: a row
/// where the two don't go together is damaged.  Any other name says nothing.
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
    line: u32,
    head: String,
    /// Of the first line.
    sectors: Option<u64>,
    /// Bytes: of a sector, by the `Units` line.
    unit: Option<u64>,
    model: bool,
    io_size: bool,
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
    /// HEAD is LINE after `Disk /`.
    fn new(n: u32, line: &str, head: &str) -> Self {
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
        let (device, sizes) = head.split_once(": ")?;
        if !device.starts_with("dev/") || device.contains(char::is_whitespace) {
            return None;
        }
        self.disk.device = format!("/{device}");
        let mut sizes = sizes.split(", ").skip(1);
        self.disk.bytes = number(sizes.next()?.strip_suffix(" bytes")?)?;
        self.sectors = match sizes.next() {
            Some(s) => Some(number(s.strip_suffix(" sectors")?)?),
            None => None,
        };
        sizes.next().is_none().then_some(())
    }

    /// A line of the block; `None` if it isn't understood.  Nothing but rows
    /// can come twice: a second one would be another disk's.
    fn take(&mut self, line: &str) -> Option<()> {
        // Numbers of no use, and forms that vary: only the size is taken.
        let other = matches!(self.disk.table, Some(TableKind::Other(_)));
        if self.disk.form == Form::Cylinders || other {
            if let Some(v) = line.strip_prefix("Sector size (logical/physical): ") {
                return self.sector_size(v);
            }
            return Some(());
        }
        let (key, value) = line.split_once(": ").unwrap_or((line, ""));
        match key {
            "Disk model" => first(&mut self.model).map(|()| {
                self.disk.model = Some(value.trim().into()).filter(|m: &String| !m.is_empty());
            }),
            "Units" => self.units(value),
            "Sector size (logical/physical)" => self.sector_size(value),
            "I/O size (minimum/optimal)" => first(&mut self.io_size),
            "Disklabel type" | "Disk label type" => {
                let kind = match value {
                    "gpt" => TableKind::Gpt,
                    "dos" => TableKind::Dos,
                    "" => return None,
                    _ => TableKind::Other(value.into()),
                };
                set(&mut self.disk.table, kind)
            }
            "Disk identifier" => {
                let id = match self.disk.table {
                    Some(TableKind::Gpt) => guid(value)?,
                    Some(TableKind::Dos) => signature(value)?,
                    // Before 2.22 only: those have cylinders.
                    _ => return None,
                };
                set(&mut self.disk.id, id)
            }
            "Alignment offset" | "Geometry" => Some(()),
            _ => {
                if let Some(v) = line.strip_prefix("Units = ") {
                    return self.units(v);
                }
                // 2.22: `255 heads, 63 sectors/track, 1305 cylinders, ...`.
                if line.contains(" heads, ") && line.contains(" sectors/track, ") {
                    return Some(());
                }
                self.table(line)
            }
        }
    }

    /// `sectors of 1 * 512 = 512 bytes`, or cylinders.
    fn units(&mut self, value: &str) -> Option<()> {
        if value.starts_with("cylinders of ") && self.unit.is_none() {
            self.disk.form = Form::Cylinders;
            return Some(());
        }
        let v = value.strip_prefix("sectors of 1 * ")?;
        let (one, all) = v.strip_suffix(" bytes")?.split_once(" = ")?;
        let unit = number(one)?;
        (number(all)? == unit).then_some(())?;
        set(&mut self.unit, unit)
    }

    /// `512 bytes / 4096 bytes`.
    fn sector_size(&mut self, value: &str) -> Option<()> {
        let logical = value.split_once(" bytes / ")?.0;
        let size = u32::try_from(number(logical)?).ok()?;
        (size.is_power_of_two() && (512..=4096).contains(&size)).then_some(())?;
        set(&mut self.disk.sector_size, size)
    }

    fn table(&mut self, line: &str) -> Option<()> {
        let Some(columns) = self.columns else {
            let words: Vec<_> = line.split_whitespace().collect();
            let (kind, columns) = match words[..] {
                [
                    "Device",
                    "Boot",
                    "Start",
                    "End",
                    "Sectors",
                    "Size",
                    "Id",
                    "Type",
                ] => (TableKind::Dos, Columns::Dos),
                ["Device", "Start", "End", "Sectors", "Size", "Type"] => {
                    (TableKind::Gpt, Columns::Gpt)
                }
                [
                    "Device",
                    "Boot",
                    "Start",
                    "End",
                    "Blocks",
                    "Id",
                    "System" | "Type",
                ] => (TableKind::Dos, Columns::DosBlocks),
                ["#", "Start", "End", "Size", "Type", "Name"]
                | ["Device", "Start", "End", "Size", "Type"] => {
                    (TableKind::Gpt, Columns::GptRounded)
                }
                _ => return None,
            };
            self.columns = Some(columns);
            return (self.disk.table == Some(kind)).then_some(());
        };
        if columns == Columns::GptRounded {
            // A number or a device, and what is left is of no use.
            let first = line.split_whitespace().next()?;
            let known = number(first).is_some() || first.starts_with(&self.disk.device);
            return known.then_some(());
        }
        let part = self.row(line, columns)?;
        // GPT behind a protective MBR that fdisk could make nothing of.
        let hidden = part.kind == PartKind::Mbr(0xee);
        if hidden || self.disk.parts.len() == PARTS_MAX {
            return None;
        }
        self.disk.parts.push(part);
        Some(())
    }

    fn row(&self, line: &str, columns: Columns) -> Option<Part> {
        let mut rest = line;
        let device = word(&mut rest)?;
        let number_ = part_number(&self.disk.device, device)?;
        let mut start = word(&mut rest)?;
        let active = columns != Columns::Gpt && start == "*";
        if active {
            start = word(&mut rest)?;
        }
        let (start, end) = (number(start)?, number(word(&mut rest)?)?);
        let sectors = end.checked_sub(start)?.checked_add(1)?;
        let size = word(&mut rest)?;
        if columns == Columns::DosBlocks {
            // `+`: half a block more.
            let bytes = sectors.checked_mul(u64::from(self.disk.sector_size?))?;
            let odd = if bytes % 1024 == 0 { "" } else { "+" };
            (size == format!("{}{odd}", bytes / 1024)).then_some(())?;
        } else {
            (number(size)? == sectors).then_some(())?;
            // `13.1G`, for people.
            let shown = word(&mut rest)?.trim_end_matches(|c: char| c.is_ascii_uppercase());
            let digits = |c: char| c.is_ascii_digit() || c == '.';
            (!shown.is_empty() && shown.chars().all(digits)).then_some(())?;
        }
        let kind = if columns == Columns::Gpt {
            PartKind::Gpt(rest.trim().into())
        } else {
            let id = word(&mut rest)?;
            let hex = id.len() <= 2 && id.bytes().all(|b| b.is_ascii_hexdigit());
            PartKind::Mbr(u8::from_str_radix(id, 16).ok().filter(|_| hex)?)
        };
        let known = NAMES.iter().find(|(name, _)| *name == rest.trim());
        if let (PartKind::Mbr(id), Some((_, its))) = (&kind, known) {
            (id == its).then_some(())?;
        }
        (!rest.trim().is_empty()).then(|| Part {
            device: device.into(),
            number: number_,
            start,
            sectors,
            active,
            kind,
        })
    }

    /// What only the whole block can show.
    fn finish(mut self) -> Disk {
        if self.disk.fault.is_none() {
            if let Err(why) = self.complete() {
                let text = format!("{}: {why}", self.head);
                self.disk.fault = Some(bad(WHAT, self.line, text));
            }
        }
        if let Some(fault) = self.disk.fault.take() {
            self.disk.fail(fault);
        }
        self.disk
    }

    fn complete(&mut self) -> Result<(), &'static str> {
        let d = &mut self.disk;
        if d.form == Form::Cylinders {
            return Ok(());
        }
        let (Some(size), Some(unit), Some(sectors)) = (d.sector_size, self.unit, self.sectors)
        else {
            return Err("one of its lines is missing");
        };
        let size = u64::from(size);
        if unit != size || sectors.checked_mul(size) != Some(d.bytes) {
            return Err("its sizes don't agree");
        }
        match d.table {
            None if self.columns.is_none() => return Ok(()),
            None => return Err("it has partitions and no kind of table"),
            Some(TableKind::Other(_)) => {
                d.form = Form::Exact;
                return Ok(());
            }
            Some(TableKind::Gpt | TableKind::Dos) => {}
        }
        if d.id.is_none() {
            return Err("its table has no identifier");
        }
        d.form = match self.columns {
            Some(Columns::GptRounded) => Form::Rounded,
            _ => Form::Exact,
        };
        let mut numbers = BTreeSet::new();
        for p in &d.parts {
            if !numbers.insert(p.number) {
                return Err("a partition is listed twice");
            }
            if p.start == 0 || p.start.checked_add(p.sectors).is_none_or(|e| e > sectors) {
                return Err("a partition isn't on the disk");
            }
        }
        Ok(())
    }
}

impl Disk {
    /// Leaves nothing that could be used by mistake.
    fn fail(&mut self, fault: NotUnderstood) {
        self.form = Form::NoTable;
        (self.table, self.id) = (None, None);
        self.parts.clear();
        self.fault = Some(fault);
    }
}

fn set<T>(slot: &mut Option<T>, value: T) -> Option<()> {
    slot.is_none().then(|| *slot = Some(value))
}

fn first(seen: &mut bool) -> Option<()> {
    (!std::mem::replace(seen, true)).then_some(())
}

/// Takes the next word off REST.
fn word<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let line = rest.trim_start();
    let end = line.find(char::is_whitespace).unwrap_or(line.len());
    let (w, more) = line.split_at(end);
    *rest = more;
    (!w.is_empty()).then_some(w)
}

/// Digits alone: `parse` would take a `+`.
fn number(text: &str) -> Option<u64> {
    let digits = text.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten()
}

/// The number of DEVICE on DISK: `/dev/vda1`, `/dev/nvme0n1p1`, or
/// `/dev/mapper/mpatha-part1`.
fn part_number(disk: &str, device: &str) -> Option<u32> {
    let rest = device.strip_prefix(disk)?;
    let digits = match rest
        .strip_prefix("-part")
        .or_else(|| rest.strip_prefix('p'))
    {
        Some(d) => d,
        None if disk.ends_with(|c: char| c.is_ascii_digit()) => return None,
        None => rest,
    };
    let n = u32::try_from(number(digits)?).ok()?;
    (n > 0 && !digits.starts_with('0')).then_some(n)
}

fn guid(text: &str) -> Option<String> {
    let groups = text.split('-').map(str::len);
    let hex = |b: u8| b.is_ascii_hexdigit() || b == b'-';
    (groups.eq([8, 4, 4, 4, 12]) && text.bytes().all(hex)).then(|| text.to_ascii_lowercase())
}

/// `0x6fbfc5db`, always with all its digits.
fn signature(text: &str) -> Option<String> {
    let hex = text.strip_prefix("0x")?;
    let whole = hex.len() == 8 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    whole.then(|| hex.to_ascii_lowercase())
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

    fn one(text: &str) -> Disk {
        let mut all = parse(text.as_bytes()).unwrap();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    fn places(d: &Disk) -> Vec<(u32, u64, u64)> {
        d.parts
            .iter()
            .map(|p| (p.number, p.start, p.sectors))
            .collect()
    }

    /// One wrong bit makes 83 an 82; the name beside it stays.
    #[test]
    fn a_type_that_is_not_its_name_is_damage() {
        let text = |row: &str| {
            format!(
                "Disk /dev/vda: 1 GiB, 1073741824 bytes, 2097152 sectors\n\
                 Units: sectors of 1 * 512 = 512 bytes\n\
                 Sector size (logical/physical): 512 bytes / 512 bytes\n\
                 I/O size (minimum/optimal): 512 bytes / 512 bytes\n\
                 Disklabel type: dos\nDisk identifier: 0x6fbfc5dc\n\n\
                 Device     Boot Start     End Sectors  Size Id Type\n\
                 /dev/vda1        2048 2097151 2095104 1023M {row}\n"
            )
        };
        for (row, right) in [
            ("83 Linux", true),
            ("82 Linux", false),
            ("82 Linux swap / Solaris", true),
            ("80 Linux swap / Solaris", false),
            // A name of another fdisk's.
            ("82 Linux swap", true),
            ("83 Something else", true),
        ] {
            let all = parse(text(row).as_bytes()).unwrap();
            assert_eq!(all[0].fault.is_none(), right, "{row}: {:?}", all[0].fault);
        }
    }

    #[test]
    fn the_real_logs() {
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
        let d = one(GPT);
        assert_eq!(d.fault, None);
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
        assert_eq!(
            (d.fault.as_ref(), d.id.as_deref()),
            (None, Some("06f4f283"))
        );
        assert_eq!(
            d.parts.iter().map(|p| p.number).collect::<Vec<_>>(),
            [1, 2, 3, 5, 6]
        );
        assert_eq!(
            d.parts.iter().map(|p| p.active).collect::<Vec<_>>(),
            [true, false, false, false, false]
        );
        assert_eq!(d.parts[1].kind, PartKind::Mbr(5));
        assert_eq!(
            (d.parts[4].device.as_str(), &d.parts[4].kind),
            ("/dev/nvme0n1p6", &PartKind::Mbr(0x8e))
        );

        let d = one(BIG_SECTORS);
        assert_eq!((d.fault.as_ref(), d.sector_size), (None, Some(4096)));
        assert_eq!(places(&d), [(1, 256, 131_072), (3, 393_472, 1_703_424)]);
    }

    #[test]
    fn the_older_forms_are_told_apart() {
        let d = one(OLD_DOS);
        assert_eq!((d.fault.as_ref(), d.form), (None, Form::Exact));
        assert_eq!(places(&d), [(1, 2048, 1_024_000), (2, 1_026_048, 13)]);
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
    }

    #[test]
    fn other_tables_and_remarks() {
        let sun = "Disk /dev/sde: 1 GiB, 1073741824 bytes, 2097152 sectors\n\
            Geometry: 255 heads, 63 sectors/track, 130 cylinders\n\
            Units: sectors of 1 * 512 = 512 bytes\n\
            Sector size (logical/physical): 512 bytes / 512 bytes\n\
            I/O size (minimum/optimal): 512 bytes / 512 bytes\n\
            Disklabel type: sun\n\nDevice Start End Sectors Size Id Type Flags\n";
        let d = one(sun);
        assert_eq!(
            (d.fault, d.table),
            (None, Some(TableKind::Other("sun".into())))
        );
        let noisy = format!(
            "fdisk: cannot open /dev/sr0: No medium found\n\
             GPT PMBR size mismatch (8388607 != 6291455) will be corrected by write.\n\
             The backup GPT table is not on the end of the device.\n{GPT}\
             Partition 1 does not start on physical sector boundary.\n\
             fdisk: cannot open /dev/fd0: No such device or address\n\n{DOS}"
        );
        let all = parse(noisy.as_bytes()).unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|d| d.fault.is_none()), "{all:?}");
        let empty = GPT.lines().take(7).collect::<Vec<_>>().join("\n");
        let d = one(&empty);
        assert_eq!(
            (d.fault, d.table, d.parts.len()),
            (None, Some(TableKind::Gpt), 0)
        );
    }

    #[test]
    fn a_fault_is_one_disks_own() {
        for (from, to) in [
            ("2014", "2015"),
            ("8388608 sectors", "8388607 sectors"),
            ("4294967296 bytes", "4294967297 bytes"),
            ("1 * 512 = 512", "1 * 512 = 4096"),
            ("1 * 512 = 512", "2 * 512 = 1024"),
            (
                "Sector size (logical/physical): 512",
                "Sector size (logical/physical): 4096",
            ),
            (
                "Sector size (logical/physical): 512",
                "Sector size (logical/physical): 500",
            ),
            ("Units: sectors of 1 * 512 = 512 bytes\n", ""),
            (
                "Disk identifier: C5BE81EF-8E9D-438C-9181-C1B34BC9FE16\n",
                "",
            ),
            ("Disk identifier: C5", "Disk identifier: 5"),
            ("Disklabel type: gpt", "Disklabel type: dos"),
            ("Disklabel type: gpt\n", ""),
            ("/dev/sda2 ", "/dev/sda1 "),
            ("/dev/sda2 ", "/dev/sdb2 "),
            ("/dev/sda2 ", "/dev/sda0 "),
            ("/dev/sda2 ", "/dev/sda "),
            ("BIOS boot", ""),
            ("1007K", "x"),
            ("     34 ", "      0 "),
            ("1400000 1419999", "8400000 8419999"),
            ("Device       Start", "Device       Begin"),
            ("I/O size", "Something new: 5\nI/O size"),
            (
                "I/O size (minimum/optimal): 512 bytes / 512 bytes\n",
                "I/O size: a\nUnits: b\nI/O size: c\n",
            ),
            ("EFI System", "EFI \u{1b}[2J"),
        ] {
            assert!(GPT.contains(from), "{from}");
            let two = format!("{}\n{DOS}", GPT.replacen(from, to, 1));
            let all = parse(two.as_bytes()).unwrap();
            assert_eq!(all.len(), 2, "{from}");
            assert!(all[0].fault.is_some(), "{from} -> {to}: {:?}", all[0]);
            assert_eq!(
                (all[0].form, all[0].parts.len()),
                (Form::NoTable, 0),
                "{from}"
            );
            assert_eq!(all[1].fault, None, "{from}");
        }
        let hybrid = DOS.replace(" 7 HPFS", "ee HPFS");
        assert!(one(&hybrid).fault.is_some());
        let twice = parse(format!("{GPT}\n{GPT}").as_bytes()).unwrap();
        assert!(twice.iter().all(|d| d.fault.is_some()));
        // One that isn't a block's start as it should be is still one.
        let d = &parse(b"Disk /dev/sda: odd\nUnits: x\n").unwrap()[0];
        assert_eq!(
            (&d.device[..], d.fault.as_ref().unwrap().line),
            ("/dev/sda", 1)
        );
    }

    #[test]
    fn text_without_a_disk_is_not_understood() {
        assert_eq!(parse(b"").unwrap(), []);
        assert_eq!(parse(b"\n\n").unwrap(), []);
        assert!(parse(b"\nfdisk: cannot open /dev/sda: Permission denied\n").is_err());
        let e = parse(b"\nPlatte /dev/sda: 4 GiB\n").unwrap_err();
        assert_eq!((&e.what[..], e.line), (WHAT, 2));
        assert!(parse(b"\xff\n").is_err());
        let many = "Disk /dev/a: x\n".repeat(DISKS_MAX + 1);
        assert!(parse(many.as_bytes()).is_err());
        let row = |n| format!("/dev/sda{n} {n}00 {n}00 1 1K unknown\n");
        let rows = (5..=300).fold(GPT.to_owned(), |s, n| s + &row(n));
        assert!(one(&rows).fault.is_some());
    }

    #[test]
    fn the_numbers_of_partitions() {
        for (disk, part, n) in [
            ("/dev/sda", "/dev/sda12", Some(12)),
            ("/dev/nvme0n1", "/dev/nvme0n1p3", Some(3)),
            ("/dev/mapper/mpatha", "/dev/mapper/mpatha-part1", Some(1)),
            ("/dev/mapper/mpatha", "/dev/mapper/mpathap1", Some(1)),
            ("/dev/loop1", "/dev/loop12", None),
            ("/dev/sda", "/dev/sda01", None),
            ("/dev/sda", "/dev/sda+1", None),
            ("/dev/sda", "/dev/sda1x", None),
            ("/dev/sda", "/dev/sda99999999999", None),
        ] {
            assert_eq!(part_number(disk, part), n, "{part}");
        }
    }
}
