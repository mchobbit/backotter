//! Partition tables read off the disk: MBR (with the extended partition's
//! chain of EBRs) and GPT (both headers, CRCs checked, and the protective or
//! hybrid MBR in front of it).

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use crate::bytes::{ByteSource, crc32, guid, is_zero, le32, le64, sub, utf16le};
use crate::json::{Obj, Value};

// --- MBR ---------------------------------------------------------------------

/// A partition of an MBR, primary or logical.
#[derive(Debug, Clone, PartialEq)]
pub struct MbrPart {
    /// 1-4 primary, 5.. logical, numbered the way Linux does.
    pub number: u32,
    pub boot_flag: u8,
    pub ptype: u8,
    /// In logical sectors, from the start of the disk.
    pub start: u64,
    /// In logical sectors.
    pub sectors: u64,
    pub logical: bool,
    /// The entry's CHS bytes as on disk: its first sector's (bytes 1-3)
    /// and its last's (5-7).  Only a GPT's protective or hybrid MBR
    /// records them (`chs_start`, `chs_end`), for load to write back.
    pub chs: [u8; 6],
}

impl MbrPart {
    pub fn is_extended(&self) -> bool {
        is_extended(self.ptype)
    }
}

/// An MBR, and what is wrong with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Mbr {
    pub disk_signature: u32,
    /// Empty where LBA 0 couldn't be read (`read_table`, of a GPT disk).
    pub boot_code: Vec<u8>,
    pub parts: Vec<MbrPart>,
    pub problems: Vec<String>,
}

/// Whether MBR type T is an extended partition's, which holds logical ones.
pub fn is_extended(t: u8) -> bool {
    matches!(t, 0x05 | 0x0f | 0x85)
}

const FIRST_LOGICAL: u32 = 5;

/// One of the four entries of an MBR or EBR, as on disk.
struct RawEntry {
    boot_flag: u8,
    ptype: u8,
    start: u32,
    sectors: u32,
    chs: [u8; 6],
}

impl RawEntry {
    /// An entry with no type or no length is an empty one.
    fn is_used(&self) -> bool {
        self.ptype != 0 && self.sectors != 0
    }

    /// The partition this entry describes, its start counted from sector BASE.
    fn to_part(&self, number: u32, base: u64) -> MbrPart {
        // autorewritten
        MbrPart {
            number,
            boot_flag: self.boot_flag,
            ptype: self.ptype,
            start: base + u64::from(self.start),
            sectors: u64::from(self.sectors),
            logical: number >= FIRST_LOGICAL,
            chs: self.chs,
        }
    }
}

fn raw_entries(sector: &[u8]) -> [RawEntry; 4] {
    // autorewritten
    std::array::from_fn(|slot| {
        let entry = sub(sector, 446 + 16 * slot, 16);
        let byte = |at| crate::bytes::u8_at(entry, at);
        RawEntry {
            boot_flag: byte(0),
            ptype: byte(4),
            start: le32(entry, 8),
            sectors: le32(entry, 12),
            chs: [1, 2, 3, 5, 6, 7].map(byte),
        }
    })
}

/// Whether SECTOR, an MBR or EBR, has the signature that both end in.
fn has_boot_signature(sector: &[u8]) -> bool {
    sub(sector, 510, 2) == [0x55, 0xaa]
}

/// The MBR in SECTOR0, without following extended partitions.
pub fn parse_mbr(sector0: &[u8]) -> Option<Mbr> {
    // autorewritten
    if !has_boot_signature(sector0) {
        return None;
    }
    let mut parts = Vec::new();
    let mut problems = Vec::new();
    for (number, entry) in (1..).zip(raw_entries(sector0)) {
        if !entry.is_used() {
            continue;
        }
        if !matches!(entry.boot_flag, 0 | 0x80) {
            let flag = entry.boot_flag;
            problems.push(format!("entry {number} has boot flag 0x{flag:02x}"));
        }
        parts.push(entry.to_part(number, 0));
    }
    Some(Mbr {
        disk_signature: le32(sector0, 440),
        boot_code: sub(sector0, 0, 440).to_vec(),
        parts,
        problems,
    })
}

/// The most EBRs followed in one extended partition.  A longer chain is cut off
/// there, with no problem reported.
const MAX_LOGICAL: usize = 256;

/// The MBR with its logical partitions, followed through each extended
/// partition's chain of EBRs.  None for a sector size under 512 (the local
/// OS's tool said 0, say: ext-audit 013), as `read_gpt`.
pub fn read_mbr(src: &dyn ByteSource, ss: u64) -> Option<Mbr> {
    // autorewritten
    if ss < 512 {
        return None;
    }
    let mut mbr = parse_mbr(&src.read_at(0, 512))?;
    let primaries = mbr.parts.clone();
    let mut next_number = FIRST_LOGICAL;
    for extended in primaries.iter().filter(|p| p.is_extended()) {
        if let Err(fault) = add_logicals(src, ss, extended, &mut next_number, &mut mbr) {
            mbr.problems.push(fault);
        }
    }
    Some(mbr)
}

/// Adds the logical partitions in EXTENDED to MBR.  Each has an EBR, whose
/// first entry is the partition, counted from that EBR, and whose second
/// links to the next EBR, counted from the start of EXTENDED.  The error is a
/// fault in this chain, which ends it; the partitions found so far stay.
fn add_logicals(
    src: &dyn ByteSource,
    ss: u64,
    extended: &MbrPart,
    next_number: &mut u32,
    mbr: &mut Mbr,
) -> Result<(), String> {
    // autorewritten
    let end = extended.start + extended.sectors;
    let mut seen = std::collections::HashSet::new();
    let mut at = extended.start;
    for _ in 0..MAX_LOGICAL {
        if !seen.insert(at) {
            return Err(format!("EBR chain loops back to sector {at}"));
        }
        let ebr = src.read_at(at * ss, 512);
        if !has_boot_signature(&ebr) {
            return Err(format!("no EBR signature at sector {at}"));
        }
        let [entry, link, ..] = raw_entries(&ebr);
        if entry.is_used() {
            let part = entry.to_part(*next_number, at);
            if part.start + part.sectors > end {
                mbr.problems.push(format!(
                    "logical partition {next_number} ends past its extended partition"
                ));
            }
            mbr.parts.push(part);
            *next_number += 1;
        }
        if !is_extended(link.ptype) || link.start == 0 {
            break;
        }
        let next = extended.start + u64::from(link.start);
        if next >= end {
            return Err(format!(
                "EBR link at sector {at} points outside its extended partition"
            ));
        }
        at = next;
    }
    Ok(())
}

// --- GPT ---------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct GptPart {
    /// The entry's place in the table, from 1; empty entries count too.
    pub number: u32,
    pub type_guid: String,
    pub uuid: String,
    pub first_lba: u64,
    /// The last sector that belongs to the partition, not the one after it.
    pub last_lba: u64,
    pub attributes: u64,
    pub name: String,
}

/// A GPT: the fields of the header that was used (the primary, or the backup
/// where `primary_ok` is false), and its partitions.
#[derive(Debug, Clone, PartialEq)]
pub struct Gpt {
    pub revision: u32,
    pub header_size: u32,
    pub my_lba: u64,
    pub alternate_lba: u64,
    pub first_usable_lba: u64,
    pub last_usable_lba: u64,
    pub disk_guid: String,
    pub entries_lba: u64,
    pub entry_count: u32,
    pub entry_size: u32,
    /// Whether the primary is valid: its header and entries pass their CRCs,
    /// and the entries' number and size are sane.
    pub primary_ok: bool,
    pub backup: GptBackup,
    /// Where the backup header was looked for.
    pub backup_lba: u64,
    pub parts: Vec<GptPart>,
    pub problems: Vec<String>,
}

/// The backup GPT header's state, as the report's `backup_header` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GptBackup {
    /// There and valid, and it agrees with the primary, if that is valid.
    Ok,
    /// A header is there, but it or its entries fail their CRC, or the entries
    /// can't be read or haven't a sane number and size.
    BadCrc,
    /// No GPT header where the backup should be.
    Absent,
    /// Where the backup should be lies past the end of the disk.
    Unreadable,
    /// Valid, but its disk GUID or entries differ from the valid primary's.
    Mismatch,
}

impl GptBackup {
    /// The name the report writes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::BadCrc => "bad-crc",
            Self::Absent => "absent",
            Self::Unreadable => "unreadable",
            Self::Mismatch => "mismatch",
        }
    }
}

const GPT_SIG: &[u8] = b"EFI PART";

/// A GPT header as on disk, right or not.
struct Header {
    revision: u32,
    header_size: u32,
    /// Whether the header itself (not its entries) passes its CRC.
    crc_ok: bool,
    my_lba: u64,
    alternate_lba: u64,
    first_usable: u64,
    last_usable: u64,
    disk_guid: String,
    entries_lba: u64,
    entry_count: u32,
    entry_size: u32,
    entries_crc: u32,
}

/// The GPT header in sector B, of SS bytes; None where there's no signature.
fn parse_header(b: &[u8], ss: usize) -> Option<Header> {
    // autorewritten
    if sub(b, 0, 8) != GPT_SIG {
        return None;
    }
    Some(Header {
        revision: le32(b, 8),
        header_size: le32(b, 12),
        crc_ok: header_crc_ok(b, ss),
        my_lba: le64(b, 24),
        alternate_lba: le64(b, 32),
        first_usable: le64(b, 40),
        last_usable: le64(b, 48),
        disk_guid: guid(sub(b, 56, 16)),
        entries_lba: le64(b, 72),
        entry_count: le32(b, 80),
        entry_size: le32(b, 84),
        entries_crc: le32(b, 88),
    })
}

/// The CRC covers as many bytes as the header says it has, with the CRC's own
/// field taken as zeros.
fn header_crc_ok(sector: &[u8], ss: usize) -> bool {
    // autorewritten
    let size = le32(sector, 12);
    if !(92..=ss as u32).contains(&size) {
        return false;
    }
    let Some(header) = sector.get(..size as usize) else {
        return false;
    };
    let mut header = header.to_vec();
    header[16..20].fill(0);
    crc32(&header) == le32(sector, 16)
}

/// The most entries believed of a header.
const MAX_ENTRIES: u32 = 4096;

/// One of the disk's two copies of the GPT.
struct GptCopy {
    header: Header,
    /// The raw partition entries; None unless header and entries are both valid.
    entries: Option<Vec<u8>>,
}

impl GptCopy {
    /// The copy whose header is at LBA, a sector of the disk; None where there is none.
    fn read(src: &dyn ByteSource, ss: u64, lba: u64) -> Option<Self> {
        let header = parse_header(&src.read_at(lba * ss, ss as usize), ss as usize)?;
        let entries = read_valid_entries(src, ss, &header);
        Some(Self { header, entries })
    }

    fn into_valid(self) -> Option<(Header, Vec<u8>)> {
        Some((self.header, self.entries?))
    }
}

/// The raw entries H points to, if H passes its CRC and gives them a sane number
/// and size, and they pass theirs.
fn read_valid_entries(src: &dyn ByteSource, ss: u64, h: &Header) -> Option<Vec<u8>> {
    // autorewritten
    let sane = (1..=MAX_ENTRIES).contains(&h.entry_count)
        && (128..=4096).contains(&h.entry_size)
        && h.entry_size % 8 == 0;
    if !h.crc_ok || !sane {
        return None;
    }
    let len = h.entry_count as usize * h.entry_size as usize;
    let entries = src.read_exact_at(h.entries_lba.checked_mul(ss)?, len)?;
    (crc32(&entries) == h.entries_crc).then_some(entries)
}

/// The state of BACKUP, as read from a place that is on the disk.
fn backup_state(primary: Option<&GptCopy>, backup: Option<&GptCopy>) -> GptBackup {
    // autorewritten
    let Some(backup) = backup else {
        return GptBackup::Absent;
    };
    if backup.entries.is_none() {
        return GptBackup::BadCrc;
    }
    // Only a valid primary has a say in whether the backup is right.
    let Some(primary) = primary.filter(|p| p.entries.is_some()) else {
        return GptBackup::Ok;
    };
    let (p, b) = (&primary.header, &backup.header);
    if p.disk_guid == b.disk_guid && p.entries_crc == b.entries_crc {
        GptBackup::Ok
    } else {
        GptBackup::Mismatch
    }
}

/// The partition in a raw entry of 128 bytes or more; None for an empty one.
fn parse_gpt_entry(number: u32, entry: &[u8]) -> Option<GptPart> {
    // autorewritten
    let type_guid = sub(entry, 0, 16);
    if is_zero(type_guid) {
        return None;
    }
    Some(GptPart {
        number,
        type_guid: guid(type_guid),
        uuid: guid(sub(entry, 16, 16)),
        first_lba: le64(entry, 32),
        last_lba: le64(entry, 40),
        attributes: le64(entry, 48),
        name: utf16le(sub(entry, 56, 72)),
    })
}

/// What is wrong with where P lies, if anything.
fn placement_problem(p: &GptPart, h: &Header) -> Option<String> {
    // autorewritten
    if p.last_lba < p.first_lba {
        Some(format!("partition {} ends before it starts", p.number))
    } else if p.first_lba < h.first_usable || p.last_lba > h.last_usable {
        Some(format!(
            "partition {} lies outside the usable area",
            p.number
        ))
    } else {
        None
    }
}

/// The GPT, from the primary header, or the backup when the primary is bad.
/// None when neither is valid, on a disk of under three sectors, or for a
/// sector size under 512: a 0 from the local OS's tool (`RawDisk.sector`)
/// must not divide (ext-audit 013).
pub fn read_gpt(src: &dyn ByteSource, ss: u64) -> Option<Gpt> {
    // autorewritten
    if ss < 512 {
        return None;
    }
    let total = src.size().checked_div(ss)?;
    if total < 3 {
        return None;
    }

    let primary = GptCopy::read(src, ss, 1);
    // The backup is where an undamaged primary header says, or else at the
    // disk's end.  LBA 0 and 1 are no place for it: the MBR and the primary
    // header are there.
    let backup_lba = match &primary {
        Some(GptCopy { header: h, .. }) if h.crc_ok && h.alternate_lba > 1 => h.alternate_lba,
        _ => total - 1,
    };
    let (backup, backup_status) = if backup_lba < total {
        let backup = GptCopy::read(src, ss, backup_lba);
        let status = backup_state(primary.as_ref(), backup.as_ref());
        (backup, status)
    } else {
        (None, GptBackup::Unreadable)
    };

    let mut problems = Vec::new();
    let valid_primary = primary.and_then(GptCopy::into_valid);
    let primary_ok = valid_primary.is_some();
    if !primary_ok {
        problems.push("primary GPT header or its entries are damaged; using the backup".into());
    }
    let (h, entries) = valid_primary.or_else(|| backup?.into_valid())?;

    let parts: Vec<GptPart> = (1..)
        .zip(entries.chunks_exact(h.entry_size as usize))
        .filter_map(|(number, entry)| parse_gpt_entry(number, entry))
        .collect();
    problems.extend(parts.iter().filter_map(|p| placement_problem(p, &h)));

    Some(Gpt {
        revision: h.revision,
        header_size: h.header_size,
        my_lba: h.my_lba,
        alternate_lba: h.alternate_lba,
        first_usable_lba: h.first_usable,
        last_usable_lba: h.last_usable,
        disk_guid: h.disk_guid,
        entries_lba: h.entries_lba,
        entry_count: h.entry_count,
        entry_size: h.entry_size,
        primary_ok,
        backup: backup_status,
        backup_lba,
        parts,
        problems,
    })
}

// --- The table, and why the kernel shows none of it --------------------------

/// A disk's partition table.  PMBR is the protective (or hybrid) MBR in front
/// of the GPT; where there is none, one with no partitions and a problem that
/// says why.
#[derive(Debug, Clone, PartialEq)]
pub enum Table {
    Gpt { pmbr: Mbr, gpt: Gpt },
    Mbr(Mbr),
}

/// The disk's partition table, if it has one.
pub fn read_table(src: &dyn ByteSource, ss: u64) -> Option<Table> {
    // autorewritten
    let mbr = read_mbr(src, ss);
    // A GPT whose protective MBR was overwritten is still a GPT to the kernel
    // only with gpt=1 on the command line; read it anyway when there's no
    // MBR at all, as blkid does not, so the report shows it.
    if mbr.as_ref().is_none_or(guards_a_gpt) {
        if let Some(gpt) = read_gpt(src, ss) {
            let pmbr = mbr.unwrap_or_else(|| missing_pmbr(src));
            return Some(Table::Gpt { pmbr, gpt });
        }
    }
    // Boot code alone is worth reporting; a bare signature isn't.
    mbr.filter(|m| !m.parts.is_empty() || !is_zero(&m.boot_code))
        .map(Table::Mbr)
}

/// Whether MBR is a protective or hybrid one, whose 0xEE entry says that the
/// disk has a GPT.
fn guards_a_gpt(mbr: &Mbr) -> bool {
    mbr.parts.iter().any(|p| p.ptype == 0xee)
}

/// What a GPT disk without a protective MBR has in its place.
fn missing_pmbr(src: &dyn ByteSource) -> Mbr {
    // autorewritten
    let readable = src.read_at(0, 512).len() >= 512;
    let (boot_code, problem) = if readable {
        (vec![0; 440], "no protective MBR")
    } else {
        (vec![], "LBA 0 can't be read")
    };
    Mbr {
        disk_signature: 0,
        boot_code,
        parts: vec![],
        problems: vec![problem.into()],
    }
}

/// Why the kernel shows no partition of a disk that has a table.
#[derive(Debug, Clone, PartialEq)]
pub enum Unshown {
    /// Its GPT's primary header or entries are damaged, the backup isn't.
    /// The kernel takes that one only with `gpt` on its command line.
    /// PMBR: whether the protective MBR is there still.
    Damaged { pmbr: bool },
    /// A GPT with no protective MBR.
    NoPmbr,
    /// A GPT made for sectors of MADE bytes; the disk shows them as HERE.
    Sector { made: u64, here: u64 },
    /// A GPT whose last usable sector (LAST) is past the disk's SECTORS.
    Larger { last: u64, sectors: u64 },
    /// A Windows dynamic disk (MBR type 0x42) with no volume.
    Dynamic,
    /// Nothing the table shows: it wasn't read again since it was written,
    /// or since the disk was a multipath path.  Holds what kind of table it
    /// is, with its article ("a GPT").
    Unread(&'static str),
    /// A protective MBR, and neither copy of a GPT: both are damaged, or
    /// the primary is and the disk has grown since (the backup isn't at its
    /// end then).
    Lost,
    /// Not known: the disk can't be opened or read.
    Unreadable,
}

/// Whether SRC, a disk with sectors of SS where no GPT is found (`unshown`'s
/// `Lost`), may have one all the same: a sector that a copy's header or
/// entries would be in can't be read.  (For sectors of another size too, as
/// `unshown` looks for those.)
pub(crate) fn gpt_unread(src: &dyn ByteSource, ss: u64) -> bool {
    [ss, 512, 4096]
        .into_iter()
        .any(|ss| probe_gpt(src, ss).is_err())
}

/// A part of the disk, not past its end, can't be read.
struct ReadFailed;

/// Reads both copies of a GPT where `read_gpt` looks for them.
fn probe_gpt(src: &dyn ByteSource, ss: u64) -> Result<(), ReadFailed> {
    // autorewritten
    let Some(last) = src.size().checked_div(ss).and_then(|n| n.checked_sub(1)) else {
        return Ok(()); // not one sector, or sectors of 0 bytes
    };
    let backup_lba = probe_copy(src, ss, 1)?
        .map(|primary| primary.alternate_lba)
        .filter(|lba| *lba > 1)
        .unwrap_or(last);
    probe_copy(src, ss, backup_lba)?;
    Ok(())
}

/// Reads the header in sector LBA and, if it passes its CRC, the entries it
/// points to.  Gives such a header; None for any other.
fn probe_copy(src: &dyn ByteSource, ss: u64, lba: u64) -> Result<Option<Header>, ReadFailed> {
    // autorewritten
    probe_range(src, ss, lba, ss)?;
    let header = lba
        .checked_mul(ss)
        .and_then(|at| parse_header(&src.read_at(at, ss as usize), ss as usize))
        .filter(|h| h.crc_ok);
    if let Some(h) = &header {
        // More entries, or bigger ones, are no GPT to `read_gpt` either.
        if h.entry_count <= MAX_ENTRIES && h.entry_size <= 4096 {
            let len = u64::from(h.entry_count) * u64::from(h.entry_size);
            probe_range(src, ss, h.entries_lba, len)?;
        }
    }
    Ok(header)
}

/// Fails if the LEN bytes from sector LBA are all on the disk but can't be
/// read.  Past the disk's end is nothing to read.
fn probe_range(src: &dyn ByteSource, ss: u64, lba: u64, len: u64) -> Result<(), ReadFailed> {
    let Some(at) = lba.checked_mul(ss) else {
        return Ok(());
    };
    let on_disk = at.checked_add(len).is_some_and(|end| end <= src.size());
    if on_disk && src.read_exact_at(at, len as usize).is_none() {
        return Err(ReadFailed);
    }
    Ok(())
}

/// Why the kernel shows no partition of the disk SRC (SIZE bytes, sectors
/// of SS), which is asked only where it shows none, and how many of the table's
/// partitions start on the disk (0 where the table can't be read).  None for no
/// table, one with no partition there, and an MBR the kernel wouldn't follow (a
/// filesystem's first sector).
pub fn unshown(src: &dyn ByteSource, ss: u64, size: u64) -> Option<(Unshown, usize)> {
    // autorewritten
    if size >= 512 && src.read_exact_at(0, 512).is_none() {
        return Some((Unshown::Unreadable, 0));
    }
    let table = read_table(src, ss)?;
    let count = count_on_disk(&table, ss, size);
    let (why, count) = match table {
        Table::Gpt { pmbr, gpt } => {
            let sectors = size.checked_div(ss)?;
            (why_gpt_unshown(&pmbr, &gpt, sectors), count)
        }
        Table::Mbr(mbr) if guards_a_gpt(&mbr) => {
            let other_size = [512, 4096]
                .into_iter()
                .filter(|other| *other != ss)
                .find_map(|other| Some((other, read_gpt(src, other)?)));
            let Some((made, gpt)) = other_size else {
                return Some((Unshown::Lost, 0));
            };
            let count = count_on_disk(&Table::Gpt { pmbr: mbr, gpt }, made, size);
            (Unshown::Sector { made, here: ss }, count)
        }
        Table::Mbr(mbr) => (why_mbr_unshown(src, &mbr)?, count),
    };
    (count > 0).then_some((why, count))
}

/// How many of the table's partitions start within the disk's SIZE bytes.
fn count_on_disk(table: &Table, ss: u64, size: u64) -> usize {
    table
        .extents()
        .iter()
        .filter(|(_, start, _)| start.checked_mul(ss).is_some_and(|at| at < size))
        .count()
}

/// Why the kernel shows none of GPT, on a disk of SECTORS sectors.
fn why_gpt_unshown(pmbr: &Mbr, gpt: &Gpt, sectors: u64) -> Unshown {
    // autorewritten
    let pmbr = !pmbr.parts.is_empty();
    let last = gpt.last_usable_lba;
    if !gpt.primary_ok {
        Unshown::Damaged { pmbr }
    } else if !pmbr {
        Unshown::NoPmbr
    } else if last >= sectors {
        // The kernel's own test (block/partitions/efi.c, is_gpt_valid).
        Unshown::Larger { last, sectors }
    } else {
        Unshown::Unread("a GPT")
    }
}

/// Why the kernel shows none of an MBR that isn't a GPT's.  None if any of
/// its entries, the empty ones too, has a boot flag no MBR has: the kernel
/// takes that for a filesystem's first sector.
fn why_mbr_unshown(src: &dyn ByteSource, mbr: &Mbr) -> Option<Unshown> {
    // autorewritten
    let entries = raw_entries(&src.read_exact_at(0, 512)?);
    if entries.iter().any(|e| !matches!(e.boot_flag, 0 | 0x80)) {
        return None;
    }
    let dynamic = mbr.parts.iter().any(|p| p.ptype == 0x42);
    Some(if dynamic {
        Unshown::Dynamic
    } else {
        Unshown::Unread("an MBR")
    })
}

/// Whether FSTYPE, a whole disk's to udev, is only what a GPT left of an
/// older filesystem in the first sector of the disk SRC: its protective MBR is
/// in there.  These write that sector whole, so one made since hasn't it.
pub fn under_gpt(src: &dyn ByteSource, fstype: &str) -> bool {
    matches!(fstype, "vfat" | "exfat" | "ntfs")
        && read_mbr(src, 512).is_some_and(|mbr| guards_a_gpt(&mbr))
}

/// Has udev look at every disk again: a multipath path's rules hid it.
pub const TRIGGER: &str = "udevadm trigger --settle --subsystem-match=block";

impl Unshown {
    /// Of a disk whose table has N partitions: what is wrong, and what can
    /// be done.  PATHS: the disk's /dev path, and its other ones, whose
    /// tables weren't read either.
    pub fn says(&self, n: usize, paths: &[&str]) -> (String, String) {
        // autorewritten
        let (s, them) = if n == 1 { ("", "it") } else { ("s", "them") };
        let so_none = format!("so the kernel shows none of its {n} partition{s}");
        let repair = "if anything on it is still wanted, repair the table".to_string();
        match self {
            Self::Damaged { pmbr: true } => (
                format!("the primary copy of its GPT is damaged and the backup copy is good, {so_none}"),
                format!(
                    "`partx -u {}` shows {them} with nothing written to the disk; or repair the table",
                    paths.first().unwrap_or(&"")
                ),
            ),
            Self::Damaged { pmbr: false } => (
                format!("of its GPT only the backup copy at its end is left (its start was wiped or written over), {so_none}"),
                repair,
            ),
            Self::NoPmbr => (format!("its GPT has no protective MBR, {so_none}"), repair),
            Self::Sector { made, here } => (
                format!("its GPT was made for sectors of {made} bytes and here it has sectors of {here}, {so_none}"),
                "attach the disk without the dock or enclosure it is in, which changes its sector size".into(),
            ),
            Self::Larger { last, sectors } => (
                format!("its GPT was made for a larger disk (it goes to sector {last}, and the disk has {sectors}), {so_none}"),
                "reading the table again doesn't help; connect the disk so that it has its full size".into(),
            ),
            Self::Dynamic => (
                "it is a Windows dynamic disk (MBR type 42) and the kernel shows no volume on it".into(),
                format!("if it has any, {}", read_again(paths)),
            ),
            Self::Unread(kind) => (
                format!("it has {kind} partition table with {n} partition{s} the kernel doesn't show"),
                read_again(paths),
            ),
            Self::Lost => (
                "it has a protective MBR, but no copy of its GPT can be read, so the kernel shows no partition of it".into(),
                repair,
            ),
            Self::Unreadable => (
                "it can't be read, so whether it has partitions the kernel doesn't show isn't known".into(),
                "find out what is wrong with it (dmesg)".into(),
            ),
        }
    }
}

/// The advice to have the kernel, then udev, read the disk's table again, by
/// each of its PATHS.
fn read_again(paths: &[&str]) -> String {
    let rereads: Vec<String> = paths
        .iter()
        .map(|path| format!("blockdev --rereadpt {path}"))
        .collect();
    format!(
        "have the table read again ({}; then {TRIGGER})",
        rereads.join("; ")
    )
}

// --- JSON --------------------------------------------------------------------

impl Table {
    /// The boot code of its MBR, a GPT's protective one included.
    pub fn boot_code(&self) -> &[u8] {
        match self {
            Self::Gpt { pmbr, .. } => &pmbr.boot_code,
            Self::Mbr(m) => &m.boot_code,
        }
    }

    /// (number, start LBA, sectors) of each partition, in order.
    pub fn extents(&self) -> Vec<(u32, u64, u64)> {
        // autoreviewed: original kept
        match self {
            Self::Gpt { gpt, .. } => gpt
                .parts
                .iter()
                .map(|p| (p.number, p.first_lba, gpt_sectors(p)))
                .collect(),
            Self::Mbr(m) => m
                .parts
                .iter()
                .map(|p| (p.number, p.start, p.sectors))
                .collect(),
        }
    }

    /// The JSON of the table itself; its partitions come out separately
    /// through `partition_json`, merged with what the kernel sees.
    pub fn header_json(&self, ss: u64, total_sectors: u64) -> Value {
        // autorewritten
        match self {
            Self::Gpt { pmbr, gpt } => gpt_header_json(pmbr, gpt, ss, total_sectors),
            Self::Mbr(m) => Obj::new()
                .set("type", "dos")
                .set("sector_size", ss)
                .set("disk_signature", format!("{:08x}", m.disk_signature))
                .set("problems", m.problems.clone())
                .build(),
        }
    }

    /// JSON for partition NUMBER as the table has it.
    pub fn partition_json(&self, number: u32, ss: u64) -> Option<Obj> {
        // autoreviewed: original kept
        match self {
            Self::Gpt { gpt, .. } => gpt
                .parts
                .iter()
                .find(|p| p.number == number)
                .map(|p| gpt_part_json(p, ss)),
            Self::Mbr(m) => m
                .parts
                .iter()
                .find(|p| p.number == number)
                .map(|p| mbr_part_obj(p, ss, m.disk_signature)),
        }
    }
}

fn gpt_header_json(pmbr: &Mbr, gpt: &Gpt, ss: u64, total_sectors: u64) -> Value {
    // autorewritten
    let (major, minor) = (gpt.revision >> 16, gpt.revision & 0xffff);
    // false when the disk is bigger than the table thinks: an image written
    // to a bigger disk, or a grown VM disk.
    let backup_at_end = gpt.backup_lba.checked_add(1) == Some(total_sectors);
    Obj::new()
        .set("type", "gpt")
        .set("sector_size", ss)
        .set("disk_guid", &gpt.disk_guid)
        .set("revision", format!("{major}.{minor}"))
        .set("header_size", gpt.header_size)
        .set("first_usable_lba", gpt.first_usable_lba)
        .set("last_usable_lba", gpt.last_usable_lba)
        .set("entries_lba", gpt.entries_lba)
        .set("entry_count", gpt.entry_count)
        .set("entry_size", gpt.entry_size)
        .set("primary_header_ok", gpt.primary_ok)
        .set("backup_header", gpt.backup.as_str())
        .set("backup_lba", gpt.backup_lba)
        .set("backup_at_end", backup_at_end)
        .set("protective_mbr", pmbr_json(pmbr, ss))
        .set(
            "problems",
            [pmbr.problems.as_slice(), &gpt.problems].concat(),
        )
        .build()
}

/// A GPT's protective MBR; a hybrid one also has entries that aren't 0xEE.
fn pmbr_json(pmbr: &Mbr, ss: u64) -> Obj {
    // autorewritten
    // One 0xEE entry, in slot 1, is sfdisk's to write: load writes no entry
    // of its own then, so the CHS bytes are left out.
    let plain = matches!(pmbr.parts.as_slice(), [p] if p.ptype == 0xee && p.number == 1);
    let entry = |p| {
        if plain {
            mbr_part_obj(p, ss, pmbr.disk_signature).build()
        } else {
            entry_json(p, ss, pmbr.disk_signature)
        }
    };
    let entries: Vec<Value> = pmbr.parts.iter().map(entry).collect();
    Obj::new()
        .set("present", pmbr.parts.iter().any(|p| p.ptype == 0xee))
        .set("hybrid", pmbr.parts.iter().any(|p| p.ptype != 0xee))
        .set("entries", entries)
}

/// Partition P of the MBR whose disk signature is SIG.
fn mbr_part_obj(p: &MbrPart, ss: u64, sig: u32) -> Obj {
    // autoreviewed: original kept
    Obj::new()
        .set("number", p.number)
        .set("start_lba", p.start)
        .set("sectors", p.sectors)
        .set("start_bytes", p.start * ss)
        .set("size_bytes", p.sectors * ss)
        .set("type", format!("0x{:02x}", p.ptype))
        .set("type_name", mbr_type_name(p.ptype))
        .set("bootable", p.boot_flag == 0x80)
        .set("logical", p.logical)
        .set("extended", p.is_extended())
        // What the kernel and blkid call its PARTUUID.
        .set("uuid", format!("{sig:08x}-{:02x}", p.number))
}

/// The MBR entry P with its CHS bytes as on disk (six hex digits each, in
/// the entry's byte order), for load to write back with the rest of it
/// (audit cmds-4, fit-1: load/biosboot.rs `hybrid_mbr`).
pub(crate) fn entry_json(p: &MbrPart, ss: u64, sig: u32) -> Value {
    let (first_sector, last_sector) = p.chs.split_at(3);
    mbr_part_obj(p, ss, sig)
        .set("chs_start", crate::bytes::hex(first_sector))
        .set("chs_end", crate::bytes::hex(last_sector))
        .build()
}

/// A GPT entry's length in sectors.  Its LBAs are the disk's, unchecked
/// (an entry outside the disk only adds a problem), so a crafted `0..=u64::MAX`
/// saturates rather than overflows.
fn gpt_sectors(p: &GptPart) -> u64 {
    p.last_lba.saturating_sub(p.first_lba).saturating_add(1)
}

fn gpt_part_json(p: &GptPart, ss: u64) -> Obj {
    // autorewritten
    let sectors = gpt_sectors(p);
    Obj::new()
        .set("number", p.number)
        .set("start_lba", p.first_lba)
        .set("end_lba", p.last_lba)
        .set("sectors", sectors)
        // Saturating as in `gpt_sectors`: a first_lba may be past
        // u64::MAX / ss (RustAudit1 H9-06).
        .set("start_bytes", p.first_lba.saturating_mul(ss))
        .set("size_bytes", sectors.saturating_mul(ss))
        .set("type", &p.type_guid)
        .set("type_name", gpt_type_name(&p.type_guid))
        .set("uuid", &p.uuid)
        // The GPT partition name; "partlabel" as lsblk and /dev/disk/by-partlabel
        // call it, so it can't be taken for the device's name.
        .set("partlabel", &p.name)
        .set("attributes", format!("0x{:016x}", p.attributes))
        .set(
            "attribute_flags",
            gpt_attribute_flags(p.attributes, &p.type_guid),
        )
}

/// The names of the bits set in the GPT attributes A, lowest first; `bitN`
/// for those without a name.
pub fn gpt_attribute_flags(a: u64, type_guid: &str) -> Vec<String> {
    // autorewritten
    // Bits 48-63 belong to the partition type.  Microsoft basic data and the
    // Linux types of the Discoverable Partitions Specification share these.
    let shares_names = type_guid == MS_BASIC_DATA
        || gpt_type_name(type_guid).is_some_and(|name| name.starts_with("Linux"));
    (0..64)
        .filter(|bit| a & (1 << bit) != 0)
        .map(|bit| match bit {
            0 => "required".into(),
            1 => "no_block_io_protocol".into(),
            2 => "legacy_bios_bootable".into(),
            59 if shares_names => "grow_file_system".into(),
            60 if shares_names => "read_only".into(),
            62 if shares_names => "hidden".into(),
            63 if shares_names => "no_automount".into(),
            _ => format!("bit{bit}"),
        })
        .collect()
}

// --- Partition types ---------------------------------------------------------

/// EFI system partition.
pub const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
/// Where GRUB keeps its core image on a GPT disk that boots by BIOS.
pub const BIOS_BOOT: &str = "21686148-6449-6e6f-744e-656564454649";
/// Extended boot loader partition: /boot, next to an ESP.
pub const XBOOTLDR: &str = "bc13c2ff-59e6-4262-a352-b275fd6f7172";
/// `DragonFly`'s slice with a disklabel64.
pub const DRAGONFLY_LABEL64: &str = "3d48ce54-1d16-11dc-8696-01301bb8a9f5";
pub const MS_BASIC_DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";

/// GPT and MBR types of partitions that hold nothing to back up, so nothing
/// recognised on one is as it should be.
pub const NOTHING_TO_BACK_UP: &[&str] = &[
    // The boot loader's, which load installs again: BIOS boot, PReP.
    BIOS_BOOT,
    "9e1a2d38-c612-4316-aa26-8b49521e5a8b",
    "0x41",
    // Microsoft reserved.
    "e3c9e316-0b5c-4db8-817d-f92df00215ae",
    // The small one ZFS puts last on a disk it is given whole.
    "6a945a3b-1dd2-11b2-99a6-080020736631",
    // Swap: Linux's (GPT, MBR), FreeBSD's, MidnightBSD's, NetBSD's,
    // DragonFly's and Solaris's.
    "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
    "0x82",
    "516e7cb5-6ecf-11d6-8ff8-00022d09712b",
    "85d5e45b-237c-11e1-b4b3-e89a8f7fc3a7",
    "49f48d32-b10e-11dc-b99b-0019d1879648",
    "9d58fdbd-1ca5-11dc-8817-01301bb8a9f5",
    "6a87c46f-1dd2-11b2-99a6-080020736631",
    // An MBR's extended partitions.
    "0x05",
    "0x0f",
    "0x85",
];

/// GPT partition types and their names.
#[rustfmt::skip] // one type a line
const GPT_TYPES: &[(&str, &str)] = &[
    (ESP, "EFI System"),
    (BIOS_BOOT, "BIOS boot"),
    ("0fc63daf-8483-4772-8e79-3d69d8477de4", "Linux filesystem"),
    ("4f68bce3-e8cd-4db1-96e7-fbcaf984b709", "Linux root (x86-64)"),
    ("44479540-f297-41b2-9af7-d131d5f0458a", "Linux root (x86)"),
    ("b921b045-1df0-41c3-af44-4c6f280d3fae", "Linux root (ARM-64)"),
    ("8484680c-9521-48c6-9c11-b0720656f69e", "Linux /usr (x86-64)"),
    ("b0e01050-ee5f-4390-949a-9101b17104e9", "Linux /usr (ARM-64)"),
    // The DPS's /usr verity and signature partitions (GNOME OS's A/B
    // slots: docs/design/gnome-os.md).
    ("77ff5f63-e7b6-4633-acf4-1565b864c0e6", "Linux /usr verity (x86-64)"),
    ("e7bb33fb-06cf-4e81-8273-e543b413e2e2", "Linux /usr verity signature (x86-64)"),
    ("6e11a4e7-fbca-4ded-b9e9-e1a512bb664e", "Linux /usr verity (ARM-64)"),
    ("c23ce4ff-44bd-4b00-b2d4-b41b3419e02a", "Linux /usr verity signature (ARM-64)"),
    ("0657fd6d-a4ab-43c4-84e5-0933c84b4f4f", "Linux swap"),
    ("e6d6d379-f507-44c2-a23c-238f2a3df928", "Linux LVM"),
    ("a19d880f-05fc-4d3b-a006-743f0f84911e", "Linux RAID"),
    ("ca7d7ccb-63ed-4c53-861c-1742536059cc", "Linux LUKS"),
    ("7ffec5c9-2d00-49b7-8941-3ea10a5586b7", "Linux dm-crypt"),
    ("933ac7e1-2eb4-4f13-b844-0e14e2aef915", "Linux /home"),
    ("3b8f8425-20e0-4f3b-907f-1a25a76f98e8", "Linux /srv"),
    ("4d21b016-b534-45c2-a9fb-5c16e091fd2d", "Linux /var"),
    ("7ec6f557-3bc5-4aca-b293-16ef5df639d1", "Linux /var/tmp"),
    ("773f91ef-66d4-49b5-bd83-d683bf40ad16", "Linux user's home"),
    (XBOOTLDR, "Linux extended boot"),
    ("8da63339-0007-60c0-c436-083ac8230908", "Linux reserved"),
    ("6a898cc3-1dd2-11b2-99a6-080020736631", "Solaris /usr & Apple ZFS"),
    ("6a82cb45-1dd2-11b2-99a6-080020736631", "Solaris boot"),
    ("6a85cf4d-1dd2-11b2-99a6-080020736631", "Solaris root"),
    ("6a87c46f-1dd2-11b2-99a6-080020736631", "Solaris swap"),
    ("6a945a3b-1dd2-11b2-99a6-080020736631", "Solaris reserved 1"),
    ("e3c9e316-0b5c-4db8-817d-f92df00215ae", "Microsoft reserved"),
    (MS_BASIC_DATA, "Microsoft basic data"),
    ("de94bba4-06d1-4d40-a16a-bfd50179d6ac", "Windows recovery environment"),
    ("5808c8aa-7e8f-42e0-85d2-e1e90434cfb3", "Microsoft LDM metadata"),
    ("af9b60a0-1431-4f62-bc68-3311714a69ad", "Microsoft LDM data"),
    ("48465300-0000-11aa-aa11-00306543ecac", "Apple HFS/HFS+"),
    ("7c3457ef-0000-11aa-aa11-00306543ecac", "Apple APFS"),
    ("426f6f74-0000-11aa-aa11-00306543ecac", "Apple boot"),
    ("83bd6b9d-7f41-11dc-be0b-001560b84f0f", "FreeBSD boot"),
    ("516e7cb4-6ecf-11d6-8ff8-00022d09712b", "FreeBSD data"),
    ("516e7cb5-6ecf-11d6-8ff8-00022d09712b", "FreeBSD swap"),
    ("516e7cb6-6ecf-11d6-8ff8-00022d09712b", "FreeBSD UFS"),
    // DragonFly's (sys/gpt.h).
    ("9d087404-1ca5-11dc-8817-01301bb8a9f5", "DragonFly Label32"),
    ("9d58fdbd-1ca5-11dc-8817-01301bb8a9f5", "DragonFly Swap"),
    ("9d94ce7c-1ca5-11dc-8817-01301bb8a9f5", "DragonFly UFS1"),
    ("9dd4478f-1ca5-11dc-8817-01301bb8a9f5", "DragonFly Vinum"),
    ("dbd5211b-1ca5-11dc-8817-01301bb8a9f5", "DragonFly CCD"),
    (DRAGONFLY_LABEL64, "DragonFly Label64"),
    ("bd215ab2-1d16-11dc-8696-01301bb8a9f5", "DragonFly Legacy"),
    ("61dc63ac-6e38-11dc-8513-01301bb8a9f5", "DragonFly HAMMER"),
    ("5cbb9ad1-862d-11dc-a94d-01301bb8a9f5", "DragonFly HAMMER2"),
    ("516e7cba-6ecf-11d6-8ff8-00022d09712b", "FreeBSD ZFS"),
    ("85d5e45e-237c-11e1-b4b3-e89a8f7fc3a7", "MidnightBSD boot"),
    ("85d5e45a-237c-11e1-b4b3-e89a8f7fc3a7", "MidnightBSD data"),
    ("85d5e45b-237c-11e1-b4b3-e89a8f7fc3a7", "MidnightBSD swap"),
    ("0394ef8b-237e-11e1-b4b3-e89a8f7fc3a7", "MidnightBSD UFS"),
    ("85d5e45d-237c-11e1-b4b3-e89a8f7fc3a7", "MidnightBSD ZFS"),
    ("824cc7a0-36a8-11e3-890a-952519ad3f61", "OpenBSD data"),
    ("49f48d5a-b10e-11dc-b99b-0019d1879648", "NetBSD FFS"),
    ("2db519c4-b10f-11dc-b99b-0019d1879648", "NetBSD concatenated"),
    ("cef5a9ad-73bc-4601-89f3-cdeeeee321a1", "QNX6 file system"),
    ("42465331-3ba3-10f1-802a-4861696b7521", "Haiku BFS"),
    ("9d275380-40ad-11db-bf97-000c2911d1b8", "VMware VMFS"),
    ("fe3a2a5d-4f32-41a7-b725-accc3285a309", "ChromeOS kernel"),
    ("3cb8e202-3b7e-47dd-8a3c-7ff2a13cfcec", "ChromeOS root fs"),
];

/// The name of GPT partition type G, a GUID in lower case.
pub fn gpt_type_name(g: &str) -> Option<&'static str> {
    GPT_TYPES
        .iter()
        .find(|(guid, _)| *guid == g)
        .map(|(_, name)| *name)
}

/// The name of MBR partition type T.
pub fn mbr_type_name(t: u8) -> Option<&'static str> {
    // autorewritten
    Some(match t {
        0x01 => "FAT12",
        0x04 => "FAT16 <32M",
        0x05 => "Extended",
        0x06 => "FAT16",
        0x07 => "HPFS/NTFS/exFAT",
        0x0b => "W95 FAT32",
        0x0c => "W95 FAT32 (LBA)",
        0x0e => "W95 FAT16 (LBA)",
        0x0f => "W95 Ext'd (LBA)",
        0x11 => "Hidden FAT12",
        0x12 => "Compaq diagnostics",
        0x14 => "Hidden FAT16 <32M",
        0x16 => "Hidden FAT16",
        0x17 => "Hidden HPFS/NTFS",
        0x1b => "Hidden W95 FAT32",
        0x1c => "Hidden W95 FAT32 (LBA)",
        0x1e => "Hidden W95 FAT16 (LBA)",
        0x27 => "Hidden NTFS WinRE",
        0x42 => "SFS",
        0x82 => "Linux swap / Solaris",
        0x83 => "Linux",
        0x84 => "OS/2 hidden or Intel hibernation",
        0x85 => "Linux extended",
        0x86 | 0x87 => "NTFS volume set",
        0x88 => "Linux plaintext",
        0x8e => "Linux LVM",
        0x96 => "ISO9660",
        0xa5 => "FreeBSD",
        0xa6 => "OpenBSD",
        0xa8 => "Darwin UFS",
        0xa9 => "NetBSD",
        0xab => "Darwin boot",
        0xaf => "HFS / HFS+",
        0xbe => "Solaris boot",
        0xbf => "Solaris",
        0xda => "Non-FS data",
        0xeb => "BeOS fs",
        0xee => "GPT",
        0xef => "EFI (FAT-12/16/32)",
        0xfb => "VMware VMFS",
        0xfc => "VMware VMKCORE",
        0xfd => "Linux raid autodetect",
        _ => return None,
    })
}

// --- Tests -------------------------------------------------------------------

/// Test helpers that build tables byte by byte, shared with other modules'
/// tests.
#[cfg(test)]
pub mod build {
    use super::*;

    /// Entries in a table that `write_gpt` makes, and the size of each.
    const ENTRY_COUNT: u32 = 128;
    const ENTRY_SIZE: u32 = 128;

    /// Writes BYTES into BUF, from byte AT.
    pub(super) fn put(buf: &mut [u8], at: usize, bytes: &[u8]) {
        buf[at..][..bytes.len()].copy_from_slice(bytes);
    }

    /// The GUID G, given as text, as EFI stores it: its first three fields
    /// little-endian.
    pub fn guid_bytes(g: &str) -> [u8; 16] {
        let digits = g.replace('-', "");
        let mut b: [u8; 16] =
            std::array::from_fn(|i| u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).unwrap());
        b[0..4].reverse();
        b[4..6].reverse();
        b[6..8].reverse();
        b
    }

    /// Writes entry SLOT (0-3) of the MBR or EBR in SECTOR, and signs it.
    pub fn mbr_entry(
        sector: &mut [u8],
        slot: usize,
        boot: u8,
        ptype: u8,
        start: u32,
        sectors: u32,
    ) {
        // autorewritten
        let entry = 446 + 16 * slot;
        sector[entry] = boot;
        sector[entry + 4] = ptype;
        put(sector, entry + 8, &start.to_le_bytes());
        put(sector, entry + 12, &sectors.to_le_bytes());
        put(sector, 510, &[0x55, 0xaa]);
    }

    pub struct GptSpec<'a> {
        pub disk_guid: &'a str,
        /// (type, uuid, first, last, attributes, name)
        pub parts: Vec<(&'a str, &'a str, u64, u64, u64, &'a str)>,
    }

    /// Writes protective MBR, primary and backup GPT into IMG (whose size sets
    /// the disk's size), with sectors of SS bytes and 128 entries.
    pub fn write_gpt(img: &mut [u8], ss: usize, spec: &GptSpec<'_>) {
        // autorewritten
        let last_lba = img.len() / ss - 1;
        img[..512].fill(0);
        let protected = u32::try_from(last_lba).unwrap_or(u32::MAX);
        mbr_entry(img, 0, 0, 0xee, 1, protected);

        let entries_sectors = (ENTRY_COUNT * ENTRY_SIZE) as usize / ss;
        let usable = (2 + entries_sectors, last_lba - 1 - entries_sectors);
        for (lba, b) in gpt_copies(last_lba, usable, ss, spec) {
            put(img, lba * ss, &b);
        }
    }

    /// The primary and backup GPT of a disk whose last sector is LAST_LBA, with
    /// these USABLE sectors: what goes at which LBA.
    pub fn gpt_copies(
        last_lba: usize,
        usable: (usize, usize),
        ss: usize,
        spec: &GptSpec<'_>,
    ) -> Vec<(usize, Vec<u8>)> {
        let entries = gpt_entries(spec);
        let entries_sectors = entries.len() / ss;
        let mut out = Vec::new();
        let copies = [(1, last_lba, 2), (last_lba, 1, last_lba - entries_sectors)];
        for (my_lba, alternate_lba, entries_lba) in copies {
            let mut h = [0; 92];
            put(&mut h, 0, GPT_SIG);
            put(&mut h, 8, &0x0001_0000u32.to_le_bytes());
            put(&mut h, 12, &92u32.to_le_bytes());
            put(&mut h, 24, &(my_lba as u64).to_le_bytes());
            put(&mut h, 32, &(alternate_lba as u64).to_le_bytes());
            put(&mut h, 40, &(usable.0 as u64).to_le_bytes());
            put(&mut h, 48, &(usable.1 as u64).to_le_bytes());
            put(&mut h, 56, &guid_bytes(spec.disk_guid));
            put(&mut h, 72, &(entries_lba as u64).to_le_bytes());
            put(&mut h, 80, &ENTRY_COUNT.to_le_bytes());
            put(&mut h, 84, &ENTRY_SIZE.to_le_bytes());
            put(&mut h, 88, &crc32(&entries).to_le_bytes());
            // Last, as it covers all of the header (with zeros in its place).
            let header_crc = crc32(&h);
            put(&mut h, 16, &header_crc.to_le_bytes());

            out.push((my_lba, h.to_vec()));
            out.push((entries_lba, entries.clone()));
        }
        out
    }

    fn gpt_entries(spec: &GptSpec<'_>) -> Vec<u8> {
        // autorewritten
        let entry_size = ENTRY_SIZE as usize;
        let mut entries = vec![0; ENTRY_COUNT as usize * entry_size];
        for (entry, part) in entries.chunks_exact_mut(entry_size).zip(&spec.parts) {
            let (type_guid, uuid, first, last, attributes, name) = part;
            put(entry, 0, &guid_bytes(type_guid));
            put(entry, 16, &guid_bytes(uuid));
            put(entry, 32, &first.to_le_bytes());
            put(entry, 40, &last.to_le_bytes());
            put(entry, 48, &attributes.to_le_bytes());
            // There's room for 36 UTF-16 units; the rest of a name is cut off.
            for (i, unit) in name.encode_utf16().take(36).enumerate() {
                put(entry, 56 + 2 * i, &unit.to_le_bytes());
            }
        }
        entries
    }
}

#[cfg(test)]
mod tests {
    use super::build::*;
    use super::*;
    use crate::bytes::MemSource;
    use std::cell::RefCell;
    use std::ops::Range;

    const ROOT: &str = "4f68bce3-e8cd-4db1-96e7-fbcaf984b709";
    const DISK_GUID: &str = "11111111-2222-3333-4444-555555555555";
    const OTHER_GUID: &str = "99999999-2222-3333-4444-555555555555";
    const UUIDS: [&str; 3] = [
        "aaaaaaaa-0000-0000-0000-000000000001",
        "aaaaaaaa-0000-0000-0000-000000000002",
        "aaaaaaaa-0000-0000-0000-000000000003",
    ];

    // ----- Disks

    /// The sectors of `gpt_disk`: of 512 bytes, with the backup header in the last.
    const SECTORS: usize = 8192;
    const LAST: usize = SECTORS - 1;
    const BACKUP_ENTRIES: usize = LAST - 32;

    /// Where the GPT headers of `gpt_disk` are, in bytes.
    const PRIMARY: usize = 512;
    const BACKUP: usize = LAST * 512;

    /// A disk with a GPT of these PARTS, as `GptSpec` has them.
    fn disk_with_parts(
        ss: usize,
        sectors: usize,
        parts: Vec<(&str, &str, u64, u64, u64, &str)>,
    ) -> Vec<u8> {
        let mut img = vec![0; ss * sectors];
        let disk_guid = DISK_GUID;
        write_gpt(&mut img, ss, &GptSpec { disk_guid, parts });
        img
    }

    /// A good disk with three partitions, starting at sectors 34, 2048 and 4096.
    fn gpt_disk_of(ss: usize, sectors: usize) -> Vec<u8> {
        let root_last = (sectors - 40) as u64;
        let root_flags = (1 << 63) | (1 << 59) | 4;
        let parts = vec![
            (BIOS_BOOT, UUIDS[0], 34, 2047, 0, "bios"),
            (ESP, UUIDS[1], 2048, 4095, 1, "EFI system partition"),
            (ROOT, UUIDS[2], 4096, root_last, root_flags, "root ☃"),
        ];
        disk_with_parts(ss, sectors, parts)
    }

    fn gpt_disk() -> Vec<u8> {
        gpt_disk_of(512, SECTORS)
    }

    /// `gpt_disk` with DAMAGE done to it.
    fn gpt_disk_with(damage: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut img = gpt_disk();
        damage(&mut img);
        img
    }

    /// `gpt_disk` with BYTES at OFFSET in its primary header, CRCs right.
    fn gpt_disk_header(offset: usize, bytes: &[u8]) -> Vec<u8> {
        gpt_disk_with(|img| {
            put(img, PRIMARY + offset, bytes);
            fix_crcs(img, 512, PRIMARY);
        })
    }

    /// Makes the CRCs of the GPT header at byte AT right again, so that only
    /// the other checks can reject it.  Leaves the entries' CRC where they
    /// don't fit on the disk.
    fn fix_crcs(img: &mut [u8], ss: usize, at: usize) {
        // autorewritten
        let entries_at = le64(img, at + 72).checked_mul(ss as u64);
        let entries_len = le32(img, at + 80) as usize * le32(img, at + 84) as usize;
        let entries = entries_at.and_then(|from| {
            let from = usize::try_from(from).ok()?;
            img.get(from..from.checked_add(entries_len)?)
        });
        if let Some(crc) = entries.map(crc32) {
            put(img, at + 88, &crc.to_le_bytes());
        }
        put(img, at + 16, &[0; 4]);
        let header_size = le32(img, at + 12) as usize;
        let crc = crc32(&img[at..at + header_size]);
        put(img, at + 16, &crc.to_le_bytes());
    }

    const EXTENDED: u32 = 8190;
    /// Where the second EBR is, counted from the extended partition.
    const LINK: u32 = 2050;
    const EBR1: usize = EXTENDED as usize * 512;
    const EBR2: usize = (EXTENDED + LINK) as usize * 512;

    /// An MBR like Debian's installer writes: primary /boot, then an extended
    /// partition holding swap and /, each behind an EBR of its own.
    fn dos_disk() -> Vec<u8> {
        let mut img = vec![0; 512 * 20000];
        put(&mut img, 440, &0x1234_abcd_u32.to_le_bytes());
        mbr_entry(&mut img, 0, 0x80, 0x83, 2048, 4096);
        mbr_entry(&mut img, 1, 0, 0x05, EXTENDED, 11810);
        mbr_entry(&mut img[EBR1..], 0, 0, 0x82, 2, 2048);
        mbr_entry(&mut img[EBR1..], 1, 0, 0x05, LINK, 9760);
        mbr_entry(&mut img[EBR2..], 0, 0, 0x83, 2, 9758);
        img
    }

    /// A small disk with only these MBR entries: (boot flag, type, start, sectors).
    fn mbr_disk(entries: &[(u8, u8, u32, u32)]) -> Vec<u8> {
        let mut img = vec![0; 512 * 100];
        for (slot, &(boot, ptype, start, sectors)) in entries.iter().enumerate() {
            mbr_entry(&mut img, slot, boot, ptype, start, sectors);
        }
        img
    }

    /// A disk that can't read some of its bytes, and notes every read.
    struct FaultyDisk {
        disk: MemSource,
        bad: Range<u64>,
        reads: RefCell<Vec<(u64, usize)>>,
    }

    impl FaultyDisk {
        fn new(img: Vec<u8>, bad: Range<u64>) -> Self {
            Self {
                disk: MemSource(img),
                bad,
                reads: RefCell::default(),
            }
        }

        /// The disk IMG with COUNT sectors of 512 bytes from FIRST unreadable.
        fn bad_sectors(img: Vec<u8>, first: usize, count: usize) -> Self {
            let bad = first as u64 * 512..(first + count) as u64 * 512;
            Self::new(img, bad)
        }
    }

    impl ByteSource for FaultyDisk {
        fn size(&self) -> u64 {
            self.disk.size()
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.reads.borrow_mut().push((offset, len));
            let mut data = self.disk.read_at(offset, len);
            let end = offset + data.len() as u64;
            if self.bad.start < end && offset < self.bad.end {
                data.truncate(self.bad.start.saturating_sub(offset) as usize);
            }
            data
        }
    }

    // ----- What the parsers make of them

    fn gpt_of(img: Vec<u8>) -> Option<Gpt> {
        read_gpt(&MemSource(img), 512)
    }

    fn mbr_of(img: Vec<u8>) -> Mbr {
        read_mbr(&MemSource(img), 512).unwrap()
    }

    fn table_of(img: Vec<u8>) -> Option<Table> {
        read_table(&MemSource(img), 512)
    }

    fn kind(table: Option<Table>) -> Option<&'static str> {
        table.map(|t| match t {
            Table::Gpt { .. } => "GPT",
            Table::Mbr(_) => "MBR",
        })
    }

    /// (number, type, start, sectors, logical) of each partition.
    fn summary(mbr: &Mbr) -> Vec<(u32, u8, u64, u64, bool)> {
        mbr.parts
            .iter()
            .map(|p| (p.number, p.ptype, p.start, p.sectors, p.logical))
            .collect()
    }

    // ----- MBR

    #[test]
    fn mbr_fields() {
        // autorewritten
        let mut img = mbr_disk(&[
            (0x80, 0x83, 1, 10),
            (0, 0, 20, 10),   // no type: not a partition
            (0, 0x83, 30, 0), // no sectors: nor is this
            (0x7f, 0x07, 0xffff_fffe, 0xffff_ffff),
        ]);
        put(&mut img, 0, &[0xeb; 440]);
        put(&mut img, 440, &[0x78, 0x56, 0x34, 0x12, 0xff, 0xff]);
        put(&mut img, 447, &[1, 2, 3]);
        put(&mut img, 451, &[5, 6, 7]);
        let part = |number, boot_flag, ptype, start, sectors, chs| MbrPart {
            number,
            boot_flag,
            ptype,
            start,
            sectors,
            logical: false,
            chs,
        };
        let expected = Mbr {
            disk_signature: 0x1234_5678,
            boot_code: vec![0xeb; 440],
            parts: vec![
                part(1, 0x80, 0x83, 1, 10, [1, 2, 3, 5, 6, 7]),
                part(4, 0x7f, 0x07, 0xffff_fffe, 0xffff_ffff, [0; 6]),
            ],
            problems: vec!["entry 4 has boot flag 0x7f".into()],
        };
        assert_eq!(parse_mbr(&img), Some(expected.clone()));
        assert_eq!(mbr_of(img), expected);
    }

    #[test]
    fn mbr_needs_a_whole_signed_sector() {
        // autorewritten
        let sector = &mbr_disk(&[(0, 0x83, 1, 10)])[..512];
        assert!(parse_mbr(sector).is_some());
        assert_eq!(parse_mbr(&sector[..511]), None);
        assert_eq!(parse_mbr(&sector[..100]), None);
        for at in [510, 511] {
            let mut unsigned = sector.to_vec();
            unsigned[at] = 0;
            assert_eq!(parse_mbr(&unsigned), None, "byte {at} cleared");
        }
    }

    #[test]
    fn logical_partitions() {
        // autorewritten
        let mut img = dos_disk();
        mbr_entry(&mut img[EBR2..], 0, 0x80, 0x83, 2, 9758);
        put(&mut img, EBR2 + 447, &[1, 2, 3]);
        put(&mut img, EBR2 + 451, &[5, 6, 7]);
        let mbr = mbr_of(img);
        let expected = [
            (1, 0x83, 2048, 4096, false),
            (2, 0x05, 8190, 11810, false),
            (5, 0x82, 8192, 2048, true),
            (6, 0x83, 10242, 9758, true),
        ];
        assert_eq!(summary(&mbr), expected);
        assert_eq!(mbr.problems, [""; 0]);
        assert_eq!(mbr.parts[3].boot_flag, 0x80);
        assert_eq!(mbr.parts[3].chs, [1, 2, 3, 5, 6, 7]);
    }

    /// Each case changes one entry of an EBR: what it is then, the entry (its
    /// EBR and slot, its new type, start and sectors), the numbers of the
    /// partitions found, and the problems.
    #[test]
    fn ebr_chain_cases() {
        // autorewritten
        type Entry = (usize, usize, u8, u32, u32);
        let loops = "EBR chain loops back to sector 10240";
        let outside = "EBR link at sector 8190 points outside its extended partition";
        let unsigned = "no EBR signature at sector 19999";
        let past_5 = "logical partition 5 ends past its extended partition";
        let past_6 = "logical partition 6 ends past its extended partition";
        #[rustfmt::skip]
        let cases: &[(&str, Entry, &[u32], &[&str])] = &[
            ("a link back to itself",          (EBR2, 1, 0x05, LINK, 100),   &[1, 2, 5, 6], &[loops]),
            ("a link just past the end",       (EBR1, 1, 0x05, 11810, 10),   &[1, 2, 5],    &[outside]),
            ("a link to the last sector",      (EBR1, 1, 0x05, 11809, 10),   &[1, 2, 5],    &[unsigned]),
            ("a link of type 0x85, no length", (EBR1, 1, 0x85, LINK, 0),     &[1, 2, 5, 6], &[]),
            ("a link of no extended type",     (EBR1, 1, 0x83, LINK, 10),    &[1, 2, 5],    &[]),
            ("a link to 0",                    (EBR1, 1, 0x05, 0, 10),       &[1, 2, 5],    &[]),
            ("a partition a sector too long",  (EBR1, 0, 0x82, 2, 11809),    &[1, 2, 5, 6], &[past_5]),
            ("the same of the last one",       (EBR2, 0, 0x83, 2, 9759),     &[1, 2, 5, 6], &[past_6]),
            ("an EBR with an untyped entry",   (EBR1, 0, 0, 2, 2048),        &[1, 2, 5],    &[]),
            ("an EBR with an entry of 0",      (EBR1, 0, 0x82, 2, 0),        &[1, 2, 5],    &[]),
        ];
        for &(what, (ebr, slot, ptype, start, sectors), numbers, problems) in cases {
            let mut img = dos_disk();
            mbr_entry(&mut img[ebr..], slot, 0, ptype, start, sectors);
            let mbr = mbr_of(img);
            let found: Vec<u32> = mbr.parts.iter().map(|p| p.number).collect();
            assert_eq!(found, numbers, "{what}");
            assert_eq!(mbr.problems, problems, "{what}");
        }
    }

    /// Logical numbers run on from one extended partition to the next.
    #[test]
    fn two_extended_partitions_in_4k_sectors() {
        // autorewritten
        let mut img = vec![0; 4096 * 60];
        mbr_entry(&mut img, 0, 0, 0x05, 10, 20);
        mbr_entry(&mut img, 1, 0, 0x0f, 50, 10);
        for ebr in [10, 50] {
            mbr_entry(&mut img[ebr * 4096..], 0, 0, 0x83, 1, 5);
        }
        let mbr = read_mbr(&MemSource(img), 4096).unwrap();
        let logical = [(5, 0x83, 11, 5, true), (6, 0x83, 51, 5, true)];
        assert_eq!(summary(&mbr)[2..], logical);
    }

    #[test]
    fn at_most_256_ebrs_are_followed() {
        // autorewritten
        let ebrs = 300;
        let mut img = vec![0; 512 * (1 + 2 * ebrs as usize)];
        mbr_entry(&mut img, 0, 0, 0x05, 1, 2 * ebrs);
        for i in 0..ebrs {
            let ebr = &mut img[(1 + 2 * i as usize) * 512..];
            mbr_entry(ebr, 0, 0, 0x83, 1, 1);
            if i + 1 < ebrs {
                mbr_entry(ebr, 1, 0, 0x05, 2 * (i + 1), 2);
            }
        }
        let mbr = mbr_of(img);
        assert_eq!(mbr.parts.len(), 1 + 256);
        assert_eq!(mbr.problems, [""; 0]);
    }

    // ----- GPT

    /// What differs with the header that was used; the JSON tests check the
    /// other fields.
    #[test]
    fn gpt_fields_of_either_header() {
        // autorewritten
        let damaged = "primary GPT header or its entries are damaged; using the backup";
        let bad_primary = gpt_disk_with(|img| img[PRIMARY + 60] ^= 0xff);
        for (what, img, lbas, primary_ok, problems) in [
            ("primary", gpt_disk(), [1, 8191, 2], true, vec![]),
            ("backup", bad_primary, [8191, 1, 8159], false, vec![damaged]),
        ] {
            let gpt = gpt_of(img).unwrap();
            let found = [gpt.my_lba, gpt.alternate_lba, gpt.entries_lba];
            assert_eq!(found, lbas, "{what}");
            assert_eq!(gpt.primary_ok, primary_ok, "{what}");
            assert_eq!(gpt.problems, problems, "{what}");
            assert_eq!(gpt.disk_guid, DISK_GUID, "{what}");
            assert_eq!(gpt.parts.len(), 3, "{what}");
        }
    }

    /// A GPT is found only with the sector size it was made for.  One that the
    /// local OS's tool got wrong (0, or under 512) is no table, never a
    /// division by zero (ext-audit 013).
    #[test]
    fn sector_sizes() {
        // autorewritten
        for made in [512, 4096] {
            let disk = MemSource(gpt_disk_of(made, SECTORS));
            for ss in [0, 1, 511, 512, 4096] {
                let gpt = read_gpt(&disk, ss).map(|g| (g.parts.len(), g.backup));
                let expected = match ss {
                    0..512 => (None, None),
                    _ if ss == made as u64 => (Some("GPT"), Some((3, GptBackup::Ok))),
                    _ => (Some("MBR"), None),
                };
                let what = format!("made for {made}, read as {ss}");
                assert_eq!((kind(read_table(&disk, ss)), gpt), expected, "{what}");
                assert_eq!(read_mbr(&disk, ss).is_some(), ss >= 512, "{what}");
            }
        }
    }

    #[test]
    fn smallest_gpt_disk_has_three_sectors() {
        // autorewritten
        // MBR, header, and one sector of entries (32 of them).
        let mut img = gpt_disk_of(4096, 2048);
        img.truncate(3 * 4096);
        put(&mut img, 4096 + 80, &32u32.to_le_bytes());
        fix_crcs(&mut img, 4096, 4096);
        let read = |img: &[u8]| read_gpt(&MemSource(img.to_vec()), 4096);
        assert_eq!(read(&img).map(|g| g.parts.len()), Some(3));
        assert_eq!(read(&img[..3 * 4096 - 1]), None);
        assert_eq!(gpt_of(vec![0; 1024]), None);
    }

    /// Damage to a disk, and what is then found: whether the primary is good,
    /// and the backup's state; None for no GPT at all.
    #[test]
    fn gpt_damage() {
        // autorewritten
        type Damage = fn(&mut Vec<u8>);
        type Found = Option<(bool, GptBackup)>;
        use GptBackup::{Absent, BadCrc, Ok, Unreadable};
        #[rustfmt::skip]
        let cases: &[(&str, Damage, Found)] = &[
            ("none",              |_| (),                                Some((true, Ok))),
            ("primary header",    |img| img[PRIMARY + 60] ^= 0xff,       Some((false, Ok))),
            ("primary signature", |img| img[PRIMARY] = 0,                Some((false, Ok))),
            ("primary entries",   |img| img[1024 + 200] ^= 1,            Some((false, Ok))),
            ("backup header",     |img| img[BACKUP + 40] ^= 1,           Some((true, BadCrc))),
            ("backup entries",    |img| img[BACKUP_ENTRIES * 512] ^= 1,  Some((true, BadCrc))),
            ("backup wiped",      |img| img[BACKUP..].fill(0),           Some((true, Absent))),
            ("disk cut short",    |img| img.truncate(512 * 6000),        Some((true, Unreadable))),
            ("both headers",
             |img| { img[PRIMARY + 60] ^= 1; img[BACKUP + 60] ^= 1; },   None),
            ("primary header, and backup wiped",
             |img| { img[PRIMARY + 60] ^= 1; img[BACKUP..].fill(0); },   None),
        ];
        for (what, damage, expected) in cases {
            let found = gpt_of(gpt_disk_with(damage)).map(|g| (g.primary_ok, g.backup));
            assert_eq!(found, *expected, "damage: {what}");
        }
    }

    #[test]
    fn gpt_mismatched_backup() {
        // autorewritten
        let guid_differs = gpt_disk_with(|img| {
            put(img, BACKUP + 56, &guid_bytes(OTHER_GUID));
            fix_crcs(img, 512, BACKUP);
        });
        let entries_differ = gpt_disk_with(|img| {
            img[BACKUP_ENTRIES * 512 + 56] ^= 1; // the first partition's name
            fix_crcs(img, 512, BACKUP);
        });
        // A damaged primary is nothing to compare the backup with.
        let mut bad_primary = guid_differs.clone();
        bad_primary[PRIMARY + 60] ^= 1;
        for (what, img, backup, disk_guid) in [
            ("GUID", guid_differs, GptBackup::Mismatch, DISK_GUID),
            ("entries", entries_differ, GptBackup::Mismatch, DISK_GUID),
            ("bad primary", bad_primary, GptBackup::Ok, OTHER_GUID),
        ] {
            let gpt = gpt_of(img).unwrap();
            assert_eq!((gpt.backup, &*gpt.disk_guid), (backup, disk_guid), "{what}");
        }
    }

    /// Where the primary header says the backup is, where it is then looked
    /// for, and what is found there.
    #[test]
    fn gpt_backup_place() {
        // autorewritten
        for (alternate, backup_lba, backup) in [
            (0, 8191, GptBackup::Ok), // no place for a backup: the disk's end
            (1, 8191, GptBackup::Ok), // likewise
            (2, 2, GptBackup::Absent),
            (8190, 8190, GptBackup::Absent),
            (8191, 8191, GptBackup::Ok),
            (8192, 8192, GptBackup::Unreadable),
            (u64::MAX, u64::MAX, GptBackup::Unreadable),
        ] {
            let gpt = gpt_of(gpt_disk_header(32, &alternate.to_le_bytes())).unwrap();
            let found = (gpt.primary_ok, gpt.backup_lba, gpt.backup);
            assert_eq!(found, (true, backup_lba, backup), "alternate {alternate}");
        }
        // A header with a bad CRC isn't believed: the backup is at the end.
        let gpt = gpt_of(gpt_disk_with(|img| img[PRIMARY + 32] ^= 1)).unwrap();
        assert_eq!((gpt.backup_lba, gpt.primary_ok), (8191, false));
        // The image written onto a bigger disk: the backup sits mid-disk.
        let gpt = gpt_of(gpt_disk_with(|img| img.resize(512 * 12288, 0))).unwrap();
        assert_eq!((gpt.backup_lba, gpt.backup), (8191, GptBackup::Ok));
    }

    /// A header with absurd geometry is rejected, not trusted, though its CRCs
    /// are right.  Each case: a field, its place in the header, its value, and
    /// whether the header is good.
    #[test]
    fn gpt_header_limits() {
        // autorewritten
        for (field, offset, value, good) in [
            ("header size", 12, 91, false),
            ("header size", 12, 92, true),
            ("header size", 12, 512, true),
            ("header size", 12, 513, false),
            ("entry count", 80, 0, false),
            ("entry count", 80, 1, true),
            ("entry count", 80, 4096, true),
            ("entry count", 80, 4097, false),
            ("entry size", 84, 120, false),
            ("entry size", 84, 128, true),
            ("entry size", 84, 132, false),
            ("entry size", 84, 136, true),
            ("entry size", 84, 4096, true),
            ("entry size", 84, 4104, false),
            ("entries' LBA", 72, 8192 - 32, true),
            ("entries' LBA", 72, 8192 - 31, false), // they don't fit
        ] {
            let gpt = gpt_of(gpt_disk_header(offset, &u32::to_le_bytes(value))).unwrap();
            assert_eq!(gpt.primary_ok, good, "{field} {value}");
        }
        // Entries at an LBA whose byte offset doesn't fit in a u64.
        let gpt = gpt_of(gpt_disk_header(72, &u64::MAX.to_le_bytes())).unwrap();
        assert!(!gpt.primary_ok);
        // A header of 512 bytes that can't be read whole.
        let img = gpt_disk_header(12, &512u32.to_le_bytes());
        let cut = FaultyDisk::new(img, 1000..1024);
        assert!(!read_gpt(&cut, 512).unwrap().primary_ok);
    }

    #[test]
    fn gpt_entries_of_256_bytes() {
        // autorewritten
        let img = gpt_disk_with(|img| {
            // Every second entry of 128 bytes is now the tail of one of 256.
            put(img, PRIMARY + 80, &64u32.to_le_bytes());
            put(img, PRIMARY + 84, &256u32.to_le_bytes());
            fix_crcs(img, 512, PRIMARY);
        });
        let gpt = gpt_of(img).unwrap();
        assert_eq!((gpt.entry_count, gpt.entry_size), (64, 256));
        let found: Vec<_> = gpt.parts.iter().map(|p| (p.number, &*p.name)).collect();
        assert_eq!(found, [(1, "bios"), (2, "root ☃")]);
    }

    /// Partitions of a disk whose usable sectors are 34 to 4062, and the
    /// problem of each.
    #[test]
    fn gpt_partition_places() {
        // autorewritten
        let cases = [
            (34, 4062, None),
            (100, 100, None),
            (100, 99, Some("ends before it starts")),
            (10, 5, Some("ends before it starts")),
            (33, 50, Some("lies outside the usable area")),
            (100, 4063, Some("lies outside the usable area")),
        ];
        let parts = cases.map(|(first, last, _)| (ROOT, UUIDS[0], first, last, 0, ""));
        let gpt = gpt_of(disk_with_parts(512, 4096, parts.to_vec())).unwrap();
        let expected: Vec<String> = (1..)
            .zip(cases)
            .filter_map(|(number, (.., problem))| Some(format!("partition {number} {}", problem?)))
            .collect();
        assert_eq!(gpt.problems, expected);
        assert_eq!(gpt.parts.len(), cases.len());
    }

    /// An empty entry still takes a number, as in the kernel.
    #[test]
    fn gpt_empty_entries_and_long_names() {
        // autorewritten
        let empty = "00000000-0000-0000-0000-000000000000";
        let one_byte = "00000001-0000-0000-0000-000000000000";
        let long = "a name of as many as 36 characters..";
        let too_long = format!("{long}!");
        let parts = vec![
            (ROOT, UUIDS[0], 100, 200, 0, long),
            (empty, UUIDS[1], 300, 400, 0, "deleted"),
            (ROOT, UUIDS[2], 500, 600, 0, &too_long),
            (one_byte, UUIDS[2], 700, 800, 0, "odd type"),
        ];
        let gpt = gpt_of(disk_with_parts(512, 4096, parts)).unwrap();
        let found: Vec<_> = gpt.parts.iter().map(|p| (p.number, &*p.name)).collect();
        assert_eq!(found, [(1, long), (3, long), (4, "odd type")]);
    }

    /// `RustAudit1` H2-07: the names `backup_header` writes, unchanged.
    #[test]
    fn gpt_backup_names() {
        use GptBackup::{Absent, BadCrc, Mismatch, Ok, Unreadable};
        let names = [Ok, BadCrc, Absent, Unreadable, Mismatch].map(GptBackup::as_str);
        assert_eq!(names, ["ok", "bad-crc", "absent", "unreadable", "mismatch"]);
    }

    // ----- Which table a disk has

    #[test]
    fn table_kinds() {
        // autorewritten
        let signature_only = mbr_disk(&[(0, 0, 0, 0)]);
        let mut boot_code_only = signature_only.clone();
        boot_code_only[0] = 0xeb;
        let no_mbr = gpt_disk_with(|img| img[..512].fill(0));
        let mut plain_mbr = no_mbr.clone();
        mbr_entry(&mut plain_mbr, 0, 0, 0x83, 1, 10);
        let protective_only = mbr_disk(&[(0, 0xee, 1, 99)]);
        for (what, img, expected) in [
            ("zeros", vec![0; 4096], None),
            ("signature only", signature_only, None),
            // GRUB's left on a wiped disk, say: reported, so its boot code shows.
            ("boot code only", boot_code_only, Some("MBR")),
            ("MBR", dos_disk(), Some("MBR")),
            ("GPT", gpt_disk(), Some("GPT")),
            ("GPT, MBR wiped", no_mbr, Some("GPT")),
            ("GPT, MBR not protective", plain_mbr, Some("MBR")),
            ("protective MBR only", protective_only, Some("MBR")),
        ] {
            assert_eq!(kind(table_of(img)), expected, "{what}");
        }
    }

    #[test]
    fn gpt_without_protective_mbr() {
        // autorewritten
        let wiped = FaultyDisk::new(gpt_disk_with(|img| img[..512].fill(0)), 0..0);
        let unreadable = FaultyDisk::bad_sectors(gpt_disk(), 0, 1);
        for (disk, boot_code, problem) in [
            (wiped, vec![0; 440], "no protective MBR"),
            (unreadable, vec![], "LBA 0 can't be read"),
        ] {
            let Some(Table::Gpt { pmbr, gpt }) = read_table(&disk, 512) else {
                panic!("no GPT: {problem}")
            };
            assert_eq!(gpt.parts.len(), 3, "{problem}");
            let expected = Mbr {
                disk_signature: 0,
                boot_code,
                parts: vec![],
                problems: vec![problem.into()],
            };
            assert_eq!(pmbr, expected);
        }
    }

    /// A failing disk makes reads slow: these are taken, and no more.
    #[test]
    fn reads_of_the_disk() {
        // autorewritten
        let sector = |lba: usize| (lba as u64 * 512, 512);
        let entries = |lba: usize| (lba as u64 * 512, 128 * 128);
        let gpt_reads = [
            sector(0),
            sector(1),
            entries(2),
            sector(LAST),
            entries(BACKUP_ENTRIES),
        ];
        let no_mbr = gpt_disk_with(|img| img[..512].fill(0));
        let no_mbr_reads = [&gpt_reads[..], &[sector(0)]].concat();
        let mbr_reads = vec![sector(0), sector(8190), sector(10240)];
        for (what, img, expected) in [
            ("GPT", gpt_disk(), gpt_reads.to_vec()),
            ("GPT, no MBR", no_mbr, no_mbr_reads),
            ("MBR", dos_disk(), mbr_reads),
        ] {
            let disk = FaultyDisk::new(img, 0..0);
            read_table(&disk, 512);
            assert_eq!(disk.reads.take(), expected, "{what}");
        }

        let lost = FaultyDisk::new(mbr_disk(&[(0, 0xee, 1, 99)]), 0..0);
        assert_eq!(unshown(&lost, 512, 51200), Some((Unshown::Lost, 0)));
        let expected = [
            sector(0), // can it be read?
            sector(0), // the MBR
            sector(1),
            sector(99),
            (4096, 4096), // a GPT for sectors of 4096 bytes?
            (11 * 4096, 4096),
        ];
        assert_eq!(lost.reads.take(), expected, "a lost GPT");
    }

    // ----- Why the kernel shows none of it

    /// (what, the disk, its first bad sector, how many, whether a GPT may be there)
    #[test]
    fn gpt_unread_cases() {
        // autorewritten
        let bad_header = gpt_disk_with(|img| img[PRIMARY + 60] ^= 1);
        let grown = || gpt_disk_with(|img| img.resize(512 * 12288, 0));
        let cut = gpt_disk_with(|img| img.truncate(512 * 6000));
        let count = |n: u32| gpt_disk_header(80, &n.to_le_bytes());
        let size = |n: u32| gpt_disk_header(84, &n.to_le_bytes());
        // On a disk with a sector more, outside its last whole one of 4096 bytes.
        let backup_at = |lba: u64| {
            let mut img = gpt_disk_header(32, &lba.to_le_bytes());
            img.resize(512 * (SECTORS + 1), 0);
            img
        };
        // Bad sectors past 32 KiB, where only these big tables have entries.
        let far = 500;
        for (what, img, first, count, expected) in [
            ("nothing", gpt_disk(), 0, 0, false),
            ("the MBR", gpt_disk(), 0, 1, false),
            ("the primary header", gpt_disk(), 1, 1, true),
            ("the primary entries", gpt_disk(), 33, 1, true),
            ("a partition", gpt_disk(), 5000, 1, false),
            ("the backup entries", gpt_disk(), BACKUP_ENTRIES, 1, true),
            ("the backup header", gpt_disk(), LAST, 1, true),
            ("a mid-disk backup", grown(), LAST, 1, true),
            ("the end of a grown disk", grown(), 12280, 1, true), // for 4K sectors
            ("entries of a bad header", bad_header, 33, 1, false),
            ("nothing, backup past the end", cut, 0, 0, false),
            ("the end, backup at 0", backup_at(0), SECTORS, 1, true),
            ("the end, backup at 1", backup_at(1), SECTORS, 1, true),
            ("the end, backup at 2", backup_at(2), SECTORS, 1, false),
            ("4096 entries", count(4096), far, 1, true),
            ("4097 entries", count(4097), far, 1, false),
            ("entries of 4096 bytes", size(4096), far, 1, true),
            ("entries of 4104 bytes", size(4104), far, 1, false),
        ] {
            let disk = FaultyDisk::bad_sectors(img, first, count);
            assert_eq!(gpt_unread(&disk, 512), expected, "unreadable: {what}");
        }
    }

    /// The entries of a disk made for sectors of one size can't be read, and it
    /// is asked about as one of another: 512 and 4096 are always looked for.
    #[test]
    fn gpt_unread_tries_other_sector_sizes() {
        // autorewritten
        for (made, ss, expected) in [
            (512, 4096, true),
            (4096, 512, true),
            (2048, 2048, true),
            (2048, 512, false),
            (512, 0, true),
        ] {
            let last_of_entries = 2 * made + 128 * 128 - 512;
            let img = gpt_disk_of(made, SECTORS);
            let disk = FaultyDisk::bad_sectors(img, last_of_entries / 512, 1);
            assert_eq!(gpt_unread(&disk, ss), expected, "made {made}, read as {ss}");
        }
        for tiny in [0, 1, 511, 512] {
            let disk = MemSource(vec![0; tiny]);
            assert!(!gpt_unread(&disk, 512), "a disk of {tiny} bytes");
        }
    }

    /// (what, the disk, its sector size, its size in sectors, the answer)
    #[test]
    fn unshown_cases() {
        // autorewritten
        let no_mbr = || gpt_disk_with(|img| img[..512].fill(0));
        let damaged = |mut img: Vec<u8>| {
            img[PRIMARY + 60] ^= 1;
            img
        };
        let last_usable = |lba: u64| gpt_disk_header(48, &lba.to_le_bytes());
        let disk_4k = || gpt_disk_of(4096, SECTORS);
        let mut boot_code = mbr_disk(&[(0, 0, 0, 0)]);
        boot_code[0] = 0xeb;
        // As a filesystem's first sector has it: text where the entries are.
        let odd_flag = mbr_disk(&[(0x80, 0x83, 1, 10), (0x20, 0, 0, 0)]);
        let dynamic = mbr_disk(&[(0, 0x42, 1, 50), (0, 0x83, 60, 10)]);
        let protective = mbr_disk(&[(0, 0xee, 1, 99)]);

        let damaged_gpt = |pmbr| Unshown::Damaged { pmbr };
        let larger = |last, sectors| Unshown::Larger { last, sectors };
        let sector = |made, here| Unshown::Sector { made, here };
        let a_gpt = || Unshown::Unread("a GPT");
        let an_mbr = || Unshown::Unread("an MBR");

        let all = SECTORS as u64;
        #[rustfmt::skip]
        let cases = [
            ("good GPT",                gpt_disk(),            512, all,      Some((a_gpt(), 3))),
            ("primary damaged",         damaged(gpt_disk()),   512, all,      Some((damaged_gpt(true), 3))),
            ("the same, no MBR",        damaged(no_mbr()),     512, all,      Some((damaged_gpt(false), 3))),
            ("no MBR",                  no_mbr(),              512, all,      Some((Unshown::NoPmbr, 3))),
            ("usable past the disk",    last_usable(all),      512, all,      Some((larger(8192, 8192), 3))),
            ("usable to the last",      last_usable(all - 1),  512, all,      Some((a_gpt(), 3))),
            // Partitions that start past the disk's end don't count.
            ("third just in",           gpt_disk(),            512, 4097,     Some((larger(8158, 4097), 3))),
            ("third just out",          gpt_disk(),            512, 4096,     Some((larger(8158, 4096), 2))),
            ("all out",                 gpt_disk(),            512, 34,       None),
            ("4K GPT read as 512",      disk_4k(),             512, all * 8,  Some((sector(4096, 512), 3))),
            ("the same, third out",     disk_4k(),             512, 4096 * 8, Some((sector(4096, 512), 2))),
            ("512 GPT read as 4K",      gpt_disk(),            4096, all / 8, Some((sector(512, 4096), 3))),
            ("protective MBR, no GPT",  protective,            512, 100,      Some((Unshown::Lost, 0))),
            ("MBR",                     dos_disk(),            512, 20000,    Some((an_mbr(), 4))),
            ("MBR, one in",             dos_disk(),            512, 8190,     Some((an_mbr(), 1))),
            ("dynamic disk",            dynamic,               512, 100,      Some((Unshown::Dynamic, 2))),
            ("odd boot flag",           odd_flag,              512, 100,      None),
            ("boot code only",          boot_code,             512, 100,      None),
            ("no table",                vec![0; 51200],        512, 100,      None),
        ];
        for (what, img, ss, sectors, expected) in cases {
            let answer = unshown(&MemSource(img), ss, sectors * ss);
            assert_eq!(answer, expected, "{what}");
        }
    }

    /// (what is bad, the disk, that sector, the disk's size in bytes, the answer)
    #[test]
    fn unshown_with_a_bad_sector() {
        // autorewritten
        let mbr = mbr_disk(&[(0, 0x83, 1, 10)]);
        let unreadable = || Some((Unshown::Unreadable, 0));
        let an_mbr = Some((Unshown::Unread("an MBR"), 1));
        for (what, img, bad, size, expected) in [
            ("the first", gpt_disk(), 0, 51200, unreadable()),
            ("the only one", gpt_disk(), 0, 512, unreadable()),
            ("less than a sector", gpt_disk(), 0, 511, None),
            ("not the MBR", mbr, 1, 51200, an_mbr),
        ] {
            let disk = FaultyDisk::bad_sectors(img, bad, 1);
            assert_eq!(unshown(&disk, 512, size), expected, "{what}");
        }
    }

    #[test]
    fn under_gpt_cases() {
        // autorewritten
        let no_gpt = mbr_disk(&[(0, 0x0c, 1, 99)]);
        for (fstype, on, img, expected) in [
            ("vfat", "a GPT disk", gpt_disk(), true),
            ("exfat", "a GPT disk", gpt_disk(), true),
            ("ntfs", "a GPT disk", gpt_disk(), true),
            ("ext4", "a GPT disk", gpt_disk(), false),
            ("", "a GPT disk", gpt_disk(), false),
            ("vfat", "an MBR disk", no_gpt, false),
            ("vfat", "zeros", vec![0; 4096], false),
        ] {
            let answer = under_gpt(&MemSource(img), fstype);
            assert_eq!(answer, expected, "{fstype:?} on {on}");
        }
    }

    /// (why, how many partitions, what is wrong, what can be done)
    #[test]
    fn unshown_says() {
        // autorewritten
        let repair = "if anything on it is still wanted, repair the table";
        let again = "have the table read again (blockdev --rereadpt /dev/sda; \
                     blockdev --rereadpt /dev/sdb; then udevadm trigger --settle \
                     --subsystem-match=block)";
        let if_any = format!("if it has any, {again}");
        #[rustfmt::skip]
        let cases = [
            (Unshown::Damaged { pmbr: true }, 1,
             "the primary copy of its GPT is damaged and the backup copy is good, \
              so the kernel shows none of its 1 partition",
             "`partx -u /dev/sda` shows it with nothing written to the disk; or repair the table"),
            (Unshown::Damaged { pmbr: true }, 2,
             "the primary copy of its GPT is damaged and the backup copy is good, \
              so the kernel shows none of its 2 partitions",
             "`partx -u /dev/sda` shows them with nothing written to the disk; or repair the table"),
            (Unshown::Damaged { pmbr: false }, 3,
             "of its GPT only the backup copy at its end is left (its start was wiped or \
              written over), so the kernel shows none of its 3 partitions",
             repair),
            (Unshown::NoPmbr, 3,
             "its GPT has no protective MBR, so the kernel shows none of its 3 partitions",
             repair),
            (Unshown::Sector { made: 4096, here: 512 }, 3,
             "its GPT was made for sectors of 4096 bytes and here it has sectors of 512, \
              so the kernel shows none of its 3 partitions",
             "attach the disk without the dock or enclosure it is in, which changes its \
              sector size"),
            (Unshown::Larger { last: 900, sectors: 800 }, 3,
             "its GPT was made for a larger disk (it goes to sector 900, and the disk has 800), \
              so the kernel shows none of its 3 partitions",
             "reading the table again doesn't help; connect the disk so that it has its \
              full size"),
            (Unshown::Dynamic, 1,
             "it is a Windows dynamic disk (MBR type 42) and the kernel shows no volume on it",
             &if_any),
            (Unshown::Unread("a GPT"), 1,
             "it has a GPT partition table with 1 partition the kernel doesn't show",
             again),
            (Unshown::Unread("an MBR"), 2,
             "it has an MBR partition table with 2 partitions the kernel doesn't show",
             again),
            (Unshown::Lost, 0,
             "it has a protective MBR, but no copy of its GPT can be read, \
              so the kernel shows no partition of it",
             repair),
            (Unshown::Unreadable, 0,
             "it can't be read, so whether it has partitions the kernel doesn't show isn't known",
             "find out what is wrong with it (dmesg)"),
        ];
        for (why, n, wrong, remedy) in cases {
            let said = why.says(n, &["/dev/sda", "/dev/sdb"]);
            assert_eq!(said, (wrong.into(), remedy.into()), "{why:?}, {n}");
        }
    }

    // ----- JSON

    /// The JSON in TEXT, which is on several lines, as `compact` writes it.
    fn one_line(text: &str) -> String {
        text.lines().map(str::trim).collect()
    }

    #[test]
    fn gpt_header_json_whole() {
        // autorewritten
        let table = table_of(gpt_disk()).unwrap();
        // A plain protective MBR: sfdisk's to write, so no CHS recorded.
        let expected = one_line(
            r#"{"type":"gpt","sector_size":512,
                "disk_guid":"11111111-2222-3333-4444-555555555555","revision":"1.0",
                "header_size":92,"first_usable_lba":34,"last_usable_lba":8158,
                "entries_lba":2,"entry_count":128,"entry_size":128,
                "primary_header_ok":true,"backup_header":"ok","backup_lba":8191,
                "backup_at_end":true,
                "protective_mbr":{"present":true,"hybrid":false,"entries":[
                {"number":1,"start_lba":1,"sectors":8191,"start_bytes":512,
                "size_bytes":4193792,"type":"0xee","type_name":"GPT","bootable":false,
                "logical":false,"extended":false,"uuid":"00000000-01"}]},
                "problems":[]}"#,
        );
        assert_eq!(table.header_json(512, 8192).compact(), expected);
        // On a bigger disk, the backup isn't at the end.
        let on_bigger = table.header_json(512, 8193);
        assert_eq!(on_bigger.bool_at(&["backup_at_end"]), Some(false));
        // The revision's halves are its major and minor numbers.
        let revised = table_of(gpt_disk_header(8, &0x0002_0123_u32.to_le_bytes())).unwrap();
        let json = revised.header_json(512, 8192);
        assert_eq!(json.get_str("revision"), Some("2.291"));
    }

    #[test]
    fn gpt_header_json_joins_the_problems() {
        // autorewritten
        let img = gpt_disk_with(|img| {
            img[PRIMARY + 60] ^= 1;
            mbr_entry(img, 1, 0x7f, 0x0c, 1, 10);
        });
        let json = table_of(img).unwrap().header_json(512, 8192);
        let expected = Value::from(vec![
            "entry 2 has boot flag 0x7f",
            "primary GPT header or its entries are damaged; using the backup",
        ]);
        assert_eq!(json.get("problems"), Some(&expected));
    }

    /// The CHS bytes of a protective MBR's entries are recorded as they are,
    /// for load to write back (audit cmds-4), unless the MBR is a plain one.
    #[test]
    fn protective_mbr_kinds() {
        // autorewritten
        let fat = (0x80, 0x0c, 2048, 2048);
        let (protective, none) = ((0, 0xee, 1, 8191), (0, 0, 0, 0));
        // (what, the MBR's entries, present, hybrid, whether CHS is recorded)
        for (what, entries, present, hybrid, has_chs) in [
            ("plain", vec![protective], true, false, false),
            ("in slot 2", vec![none, protective], true, false, true),
            ("two", vec![protective, protective], true, false, true),
            ("hybrid", vec![protective, fat], true, true, true),
            ("missing", vec![], false, false, false),
        ] {
            let img = gpt_disk_with(|img| {
                img[..512].copy_from_slice(&mbr_disk(&entries)[..512]);
                for slot in 0..4 {
                    put(img, 447 + 16 * slot, &[0x20, 0x21, 0x00]);
                    put(img, 451 + 16 * slot, &[0x41, 0x02, 0x01]);
                }
            });
            let header = table_of(img).unwrap().header_json(512, 8192);
            let mbr = header.get("protective_mbr").unwrap();
            assert_eq!(mbr.get_bool("present"), Some(present), "{what}");
            assert_eq!(mbr.get_bool("hybrid"), Some(hybrid), "{what}");
            let chs = has_chs.then_some(("202100", "410201"));
            for entry in mbr.arr_at(&["entries"]) {
                let recorded = entry.get_str("chs_start").zip(entry.get_str("chs_end"));
                assert_eq!(recorded, chs, "{what}");
            }
        }
    }

    #[test]
    fn mbr_json() {
        // autorewritten
        let mut img = dos_disk();
        mbr_entry(&mut img, 2, 0x7f, 0x99, 7, 8);
        let table = table_of(img).unwrap();
        let header = r#"{"type":"dos","sector_size":512,"disk_signature":"1234abcd",
                         "problems":["entry 3 has boot flag 0x7f"]}"#;
        assert_eq!(table.header_json(512, 20000).compact(), one_line(header));
        let linux = r#"{"number":1,"start_lba":2048,"sectors":4096,"start_bytes":1048576,
                        "size_bytes":2097152,"type":"0x83","type_name":"Linux","bootable":true,
                        "logical":false,"extended":false,"uuid":"1234abcd-01"}"#;
        let unnamed = r#"{"number":3,"start_lba":7,"sectors":8,"start_bytes":3584,
                          "size_bytes":4096,"type":"0x99","type_name":null,"bootable":false,
                          "logical":false,"extended":false,"uuid":"1234abcd-03"}"#;
        for (number, expected) in [(1, linux), (3, unnamed)] {
            let json = table.partition_json(number, 512).unwrap().build();
            assert_eq!(json.compact(), one_line(expected));
        }
        assert!(table.partition_json(4, 512).is_none());
    }

    #[test]
    fn mbr_entry_json_has_chs() {
        // autorewritten
        let part = MbrPart {
            number: 10,
            boot_flag: 0,
            ptype: 0x0f,
            start: 3,
            sectors: 4,
            logical: true,
            chs: [0xab, 1, 2, 3, 4, 0xcd],
        };
        let expected = one_line(
            r#"{"number":10,"start_lba":3,"sectors":4,"start_bytes":12288,
                "size_bytes":16384,"type":"0x0f","type_name":"W95 Ext'd (LBA)",
                "bootable":false,"logical":true,"extended":true,"uuid":"000000ff-0a",
                "chs_start":"ab0102","chs_end":"0304cd"}"#,
        );
        assert_eq!(entry_json(&part, 4096, 0xff).compact(), expected);
    }

    #[test]
    fn gpt_partition_json() {
        // autorewritten
        let table = table_of(gpt_disk()).unwrap();
        let expected = one_line(
            r#"{"number":3,"start_lba":4096,"end_lba":8152,"sectors":4057,
                "start_bytes":2097152,"size_bytes":2077184,
                "type":"4f68bce3-e8cd-4db1-96e7-fbcaf984b709",
                "type_name":"Linux root (x86-64)",
                "uuid":"aaaaaaaa-0000-0000-0000-000000000003","partlabel":"root ☃",
                "attributes":"0x8800000000000004",
                "attribute_flags":["legacy_bios_bootable","grow_file_system","no_automount"]}"#,
        );
        let root = table.partition_json(3, 512).unwrap().build();
        assert_eq!(root.compact(), expected);
        assert!(table.partition_json(9, 512).is_none());
    }

    /// First and last sector of a crafted entry, then its length in sectors and
    /// its start and size in bytes: they saturate, not overflow (`RustAudit1` H9-06).
    #[test]
    fn gpt_sizes_saturate() {
        // autorewritten
        let max = u64::MAX;
        for (first, last, sectors, start_bytes, size_bytes) in [
            (10, 10, 1, 5120, 512),
            (10, 5, 1, 5120, 512),
            (0, max, max, 0, max),
            (max, max, 1, max, 512),
        ] {
            let parts = vec![(ROOT, UUIDS[0], first, last, 0, "")];
            let table = table_of(disk_with_parts(512, 4096, parts)).unwrap();
            assert_eq!(table.extents(), [(1, first, sectors)], "{first}-{last}");
            let json = table.partition_json(1, 512).unwrap().build();
            let bytes = ["start_bytes", "size_bytes"].map(|key| json.get_u64(key).unwrap());
            assert_eq!(bytes, [start_bytes, size_bytes], "{first}-{last}");
        }
    }

    #[test]
    fn extents_and_boot_code() {
        // autorewritten
        let gpt = [(1, 34, 2014), (2, 2048, 2048), (3, 4096, 4057)];
        let dos = [
            (1, 2048, 4096),
            (2, 8190, 11810),
            (5, 8192, 2048),
            (6, 10242, 9758),
        ];
        for (what, mut img, extents) in
            [("GPT", gpt_disk(), &gpt[..]), ("MBR", dos_disk(), &dos[..])]
        {
            img[..440].fill(0xeb);
            let table = table_of(img).unwrap();
            assert_eq!(table.extents(), extents, "{what}");
            assert_eq!(table.boot_code(), [0xeb; 440], "{what}");
        }
    }

    /// Every bit alone, then all and none, on types that name the high ones and
    /// one that doesn't.
    #[test]
    fn attribute_flags() {
        // autorewritten
        let named = [
            (0, "required"),
            (1, "no_block_io_protocol"),
            (2, "legacy_bios_bootable"),
            (59, "grow_file_system"),
            (60, "read_only"),
            (62, "hidden"),
            (63, "no_automount"),
        ];
        for (type_guid, names) in [
            (ROOT, &named[..]),
            (MS_BASIC_DATA, &named[..]),
            (ESP, &named[..3]),
            ("no such type", &named[..3]),
        ] {
            let name_of = |bit| match names.iter().find(|(named, _)| *named == bit) {
                Some((_, name)) => name.to_string(),
                None => format!("bit{bit}"),
            };
            let all: Vec<String> = (0..64).map(name_of).collect();
            for bit in 0..64 {
                let flags = gpt_attribute_flags(1 << bit, type_guid);
                assert_eq!(flags, all[bit..=bit], "bit {bit} of {type_guid}");
            }
            assert_eq!(gpt_attribute_flags(u64::MAX, type_guid), all, "{type_guid}");
            assert_eq!(gpt_attribute_flags(0, type_guid), [""; 0], "{type_guid}");
        }
    }

    // ----- Partition types

    /// Every GPT type, by the first digits of its GUID.  A report's reader may
    /// look for any of these names.
    #[test]
    fn gpt_type_names() {
        // autorewritten
        #[rustfmt::skip]
        let names = [
            ("c12a7328", "EFI System"), ("21686148", "BIOS boot"),
            ("0fc63daf", "Linux filesystem"), ("4f68bce3", "Linux root (x86-64)"),
            ("44479540", "Linux root (x86)"), ("b921b045", "Linux root (ARM-64)"),
            ("8484680c", "Linux /usr (x86-64)"), ("b0e01050", "Linux /usr (ARM-64)"),
            ("77ff5f63", "Linux /usr verity (x86-64)"),
            ("e7bb33fb", "Linux /usr verity signature (x86-64)"),
            ("6e11a4e7", "Linux /usr verity (ARM-64)"),
            ("c23ce4ff", "Linux /usr verity signature (ARM-64)"),
            ("0657fd6d", "Linux swap"), ("e6d6d379", "Linux LVM"),
            ("a19d880f", "Linux RAID"), ("ca7d7ccb", "Linux LUKS"),
            ("7ffec5c9", "Linux dm-crypt"), ("933ac7e1", "Linux /home"),
            ("3b8f8425", "Linux /srv"), ("4d21b016", "Linux /var"),
            ("7ec6f557", "Linux /var/tmp"), ("773f91ef", "Linux user's home"),
            ("bc13c2ff", "Linux extended boot"), ("8da63339", "Linux reserved"),
            ("6a898cc3", "Solaris /usr & Apple ZFS"), ("6a82cb45", "Solaris boot"),
            ("6a85cf4d", "Solaris root"), ("6a87c46f", "Solaris swap"),
            ("6a945a3b", "Solaris reserved 1"), ("e3c9e316", "Microsoft reserved"),
            ("ebd0a0a2", "Microsoft basic data"), ("de94bba4", "Windows recovery environment"),
            ("5808c8aa", "Microsoft LDM metadata"), ("af9b60a0", "Microsoft LDM data"),
            ("48465300", "Apple HFS/HFS+"), ("7c3457ef", "Apple APFS"),
            ("426f6f74", "Apple boot"), ("83bd6b9d", "FreeBSD boot"),
            ("516e7cb4", "FreeBSD data"), ("516e7cb5", "FreeBSD swap"),
            ("516e7cb6", "FreeBSD UFS"), ("516e7cba", "FreeBSD ZFS"),
            ("9d087404", "DragonFly Label32"), ("9d58fdbd", "DragonFly Swap"),
            ("9d94ce7c", "DragonFly UFS1"), ("9dd4478f", "DragonFly Vinum"),
            ("dbd5211b", "DragonFly CCD"), ("3d48ce54", "DragonFly Label64"),
            ("bd215ab2", "DragonFly Legacy"), ("61dc63ac", "DragonFly HAMMER"),
            ("5cbb9ad1", "DragonFly HAMMER2"),
            ("85d5e45e", "MidnightBSD boot"), ("85d5e45a", "MidnightBSD data"),
            ("85d5e45b", "MidnightBSD swap"), ("0394ef8b", "MidnightBSD UFS"),
            ("85d5e45d", "MidnightBSD ZFS"),
            ("824cc7a0", "OpenBSD data"), ("49f48d5a", "NetBSD FFS"),
            ("2db519c4", "NetBSD concatenated"), ("cef5a9ad", "QNX6 file system"),
            ("42465331", "Haiku BFS"), ("9d275380", "VMware VMFS"),
            ("fe3a2a5d", "ChromeOS kernel"), ("3cb8e202", "ChromeOS root fs"),
        ];
        for (start, name) in names {
            let mut types = GPT_TYPES.iter().map(|(type_guid, _)| *type_guid);
            let type_guid = types.find(|t| t.starts_with(start)).unwrap_or(start);
            assert_eq!(gpt_type_name(type_guid), Some(name), "{type_guid}");
            assert!(!types.any(|t| t == type_guid), "{type_guid} is there twice");
            // As `guid` writes it, or no disk's type would ever match.
            assert_eq!(guid(&guid_bytes(type_guid)), type_guid);
        }
        assert_eq!(GPT_TYPES.len(), names.len(), "a type isn't listed here");
        let solaris_usr = gpt_type_name("6a898cc3-1dd2-11b2-99a6-080020736631");
        assert_eq!(solaris_usr, Some("Solaris /usr & Apple ZFS"));
        for unknown in ["", "c12a7328", "00000000-0000-0000-0000-000000000001"] {
            assert_eq!(gpt_type_name(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn mbr_type_names() {
        // autorewritten
        #[rustfmt::skip]
        let names = [
            (0x01, "FAT12"), (0x04, "FAT16 <32M"), (0x05, "Extended"), (0x06, "FAT16"),
            (0x07, "HPFS/NTFS/exFAT"), (0x0b, "W95 FAT32"), (0x0c, "W95 FAT32 (LBA)"),
            (0x0e, "W95 FAT16 (LBA)"), (0x0f, "W95 Ext'd (LBA)"), (0x11, "Hidden FAT12"),
            (0x12, "Compaq diagnostics"), (0x14, "Hidden FAT16 <32M"), (0x16, "Hidden FAT16"),
            (0x17, "Hidden HPFS/NTFS"), (0x1b, "Hidden W95 FAT32"),
            (0x1c, "Hidden W95 FAT32 (LBA)"), (0x1e, "Hidden W95 FAT16 (LBA)"),
            (0x27, "Hidden NTFS WinRE"), (0x42, "SFS"), (0x82, "Linux swap / Solaris"),
            (0x83, "Linux"), (0x84, "OS/2 hidden or Intel hibernation"),
            (0x85, "Linux extended"), (0x86, "NTFS volume set"), (0x87, "NTFS volume set"),
            (0x88, "Linux plaintext"), (0x8e, "Linux LVM"), (0x96, "ISO9660"),
            (0xa5, "FreeBSD"), (0xa6, "OpenBSD"), (0xa8, "Darwin UFS"), (0xa9, "NetBSD"),
            (0xab, "Darwin boot"), (0xaf, "HFS / HFS+"), (0xbe, "Solaris boot"),
            (0xbf, "Solaris"), (0xda, "Non-FS data"), (0xeb, "BeOS fs"), (0xee, "GPT"),
            (0xef, "EFI (FAT-12/16/32)"), (0xfb, "VMware VMFS"), (0xfc, "VMware VMKCORE"),
            (0xfd, "Linux raid autodetect"),
        ];
        for ptype in 0..=255 {
            let expected = names.iter().find(|(known, _)| *known == ptype);
            let name = mbr_type_name(ptype);
            assert_eq!(name, expected.map(|(_, name)| *name), "{ptype:#04x}");
        }
        let extended: Vec<u8> = (0..=255).filter(|t| is_extended(*t)).collect();
        assert_eq!(extended, [0x05, 0x0f, 0x85]);
    }

    /// By name, or the type itself where the type tables have no name for it.
    #[test]
    fn types_with_nothing_to_back_up() {
        // autorewritten
        let name_of = |ptype: &'static str| {
            let name = match ptype.strip_prefix("0x") {
                Some(hex) => mbr_type_name(u8::from_str_radix(hex, 16).unwrap()),
                None => gpt_type_name(ptype),
            };
            name.unwrap_or(ptype)
        };
        let names: Vec<&str> = NOTHING_TO_BACK_UP.iter().map(|t| name_of(t)).collect();
        let expected = [
            "BIOS boot",
            "9e1a2d38-c612-4316-aa26-8b49521e5a8b", // PReP, on a GPT
            "0x41",                                 // and on an MBR
            "Microsoft reserved",
            "Solaris reserved 1",
            "Linux swap",
            "Linux swap / Solaris",
            "FreeBSD swap",
            "MidnightBSD swap",
            "49f48d32-b10e-11dc-b99b-0019d1879648", // NetBSD's swap
            "DragonFly Swap",
            "Solaris swap",
            "Extended",
            "W95 Ext'd (LBA)",
            "Linux extended",
        ];
        assert_eq!(names, expected);
    }
}
