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
    pub fn boot_code(&self) -> &[u8] {
        match self {
            Self::Gpt { pmbr, .. } => &pmbr.boot_code,
            Self::Mbr(m) => &m.boot_code,
        }
    }

    /// (number, start LBA, sectors) of each partition, in order.
    pub fn extents(&self) -> Vec<(u32, u64, u64)> {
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
        match self {
            Self::Gpt { pmbr, gpt } => {
                let hybrid: Vec<&MbrPart> = pmbr.parts.iter().filter(|p| p.ptype != 0xee).collect();
                // One 0xEE entry in slot 1, as sfdisk writes it: load writes
                // no entry of its own, so no CHS bytes are recorded.
                let plain =
                    matches!(pmbr.parts.as_slice(), [p] if p.ptype == 0xee && p.number == 1);
                let mut problems = pmbr.problems.clone();
                problems.extend(gpt.problems.iter().cloned());
                Obj::new()
                    .set("type", "gpt")
                    .set("sector_size", ss)
                    .set("disk_guid", &gpt.disk_guid)
                    .set(
                        "revision",
                        format!("{}.{}", gpt.revision >> 16, gpt.revision & 0xffff),
                    )
                    .set("header_size", gpt.header_size)
                    .set("first_usable_lba", gpt.first_usable_lba)
                    .set("last_usable_lba", gpt.last_usable_lba)
                    .set("entries_lba", gpt.entries_lba)
                    .set("entry_count", gpt.entry_count)
                    .set("entry_size", gpt.entry_size)
                    .set("primary_header_ok", gpt.primary_ok)
                    .set("backup_header", gpt.backup.as_str())
                    .set("backup_lba", gpt.backup_lba)
                    // false when the disk is bigger than the table thinks: an
                    // image written to a bigger disk, or a grown VM disk.
                    .set(
                        "backup_at_end",
                        gpt.backup_lba.checked_add(1) == Some(total_sectors),
                    )
                    .set(
                        "protective_mbr",
                        Obj::new()
                            .set("present", pmbr.parts.iter().any(|p| p.ptype == 0xee))
                            .set("hybrid", !hybrid.is_empty())
                            .set(
                                "entries",
                                pmbr.parts
                                    .iter()
                                    .map(|p| pmbr_part_json(p, ss, pmbr.disk_signature, plain))
                                    .collect::<Vec<_>>(),
                            ),
                    )
                    .set("problems", problems)
                    .build()
            }
            Self::Mbr(m) => Obj::new()
                .set("type", "dos")
                .set("sector_size", ss)
                .set("disk_signature", format!("{:08x}", m.disk_signature))
                .set("problems", m.problems.clone())
                .build(),
        }
    }

    /// JSON for partition `number` as the table has it.
    pub fn partition_json(&self, number: u32, ss: u64) -> Option<Obj> {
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

fn mbr_part_obj(p: &MbrPart, ss: u64, sig: u32) -> Obj {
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

/// An entry of a GPT's protective (or hybrid) MBR: as an MBR's, and,
/// unless the MBR is PLAIN (one 0xEE entry, in slot 1), with its CHS
/// bytes as on disk (six hex digits each, in the entry's byte order),
/// which load writes back with the rest of the entry (audit cmds-4, fit-1:
/// load/biosboot.rs `hybrid_mbr`).  A plain one is sfdisk's to write.
fn pmbr_part_json(p: &MbrPart, ss: u64, sig: u32, plain: bool) -> Value {
    let o = mbr_part_obj(p, ss, sig);
    if plain {
        return o.build();
    }
    with_chs(o, p)
}

/// The MBR entry P with its CHS bytes, for load to write back as it is.
pub(crate) fn entry_json(p: &MbrPart, ss: u64, sig: u32) -> Value {
    with_chs(mbr_part_obj(p, ss, sig), p)
}

fn with_chs(o: Obj, p: &MbrPart) -> Value {
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    o.set("chs_start", hex(&p.chs[..3]))
        .set("chs_end", hex(&p.chs[3..]))
        .build()
}

/// A GPT entry's length in sectors.  Its LBAs are the disk's, unchecked
/// (an entry outside the disk only adds a problem), so a crafted `0..=u64::MAX`
/// saturates rather than overflows.
fn gpt_sectors(p: &GptPart) -> u64 {
    p.last_lba.saturating_sub(p.first_lba).saturating_add(1)
}

fn gpt_part_json(p: &GptPart, ss: u64) -> Obj {
    let sectors = gpt_sectors(p);
    // Saturating for the same reason: a first_lba past u64::MAX / ss
    // (RustAudit1 H9-06).
    Obj::new()
        .set("number", p.number)
        .set("start_lba", p.first_lba)
        .set("end_lba", p.last_lba)
        .set("sectors", sectors)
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

pub fn gpt_attribute_flags(a: u64, type_guid: &str) -> Vec<String> {
    let mut v = Vec::new();
    if a & 1 != 0 {
        v.push("required".to_string());
    }
    if a & 2 != 0 {
        v.push("no_block_io_protocol".to_string());
    }
    if a & 4 != 0 {
        v.push("legacy_bios_bootable".to_string());
    }
    for bit in 3..48 {
        if a & (1 << bit) != 0 {
            v.push(format!("bit{bit}"));
        }
    }
    // Bits 48-63 belong to the partition type.  Microsoft basic data and the
    // Linux types of the Discoverable Partitions Specification share these.
    let named = type_guid == MS_BASIC_DATA
        || gpt_type_name(type_guid).is_some_and(|n| n.starts_with("Linux"));
    for bit in 48..64 {
        if a & (1 << bit) == 0 {
            continue;
        }
        let name = match bit {
            59 if named => "grow_file_system",
            60 if named => "read_only",
            62 if named => "hidden",
            63 if named => "no_automount",
            _ => "",
        };
        v.push(if name.is_empty() {
            format!("bit{bit}")
        } else {
            name.to_string()
        });
    }
    v
}

// --- Partition types ---------------------------------------------------------

pub const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
pub const BIOS_BOOT: &str = "21686148-6449-6e6f-744e-656564454649";
pub const XBOOTLDR: &str = "bc13c2ff-59e6-4262-a352-b275fd6f7172";
pub const MS_BASIC_DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";

/// GPT and MBR types of partitions that hold nothing to back up, so nothing
/// recognised on one is as it should be: BIOS boot and PReP (the boot
/// loader's, which load installs again), Microsoft reserved, the small one
/// ZFS puts last on a disk it is given whole, swap, an MBR's extended ones.
pub const NOTHING_TO_BACK_UP: &[&str] = &[
    BIOS_BOOT,
    "9e1a2d38-c612-4316-aa26-8b49521e5a8b",
    "0x41",
    "e3c9e316-0b5c-4db8-817d-f92df00215ae",
    "6a945a3b-1dd2-11b2-99a6-080020736631",
    // Linux's, FreeBSD's, NetBSD's and Solaris's swap.
    "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
    "0x82",
    "516e7cb5-6ecf-11d6-8ff8-00022d09712b",
    "49f48d32-b10e-11dc-b99b-0019d1879648",
    "6a87c46f-1dd2-11b2-99a6-080020736631",
    "0x05",
    "0x0f",
    "0x85",
];

const GPT_TYPES: &[(&str, &str)] = &[
    (ESP, "EFI System"),
    (BIOS_BOOT, "BIOS boot"),
    ("0fc63daf-8483-4772-8e79-3d69d8477de4", "Linux filesystem"),
    (
        "4f68bce3-e8cd-4db1-96e7-fbcaf984b709",
        "Linux root (x86-64)",
    ),
    ("44479540-f297-41b2-9af7-d131d5f0458a", "Linux root (x86)"),
    (
        "b921b045-1df0-41c3-af44-4c6f280d3fae",
        "Linux root (ARM-64)",
    ),
    (
        "8484680c-9521-48c6-9c11-b0720656f69e",
        "Linux /usr (x86-64)",
    ),
    (
        "b0e01050-ee5f-4390-949a-9101b17104e9",
        "Linux /usr (ARM-64)",
    ),
    // The DPS's /usr verity and signature partitions (GNOME OS's A/B
    // slots: docs/design/gnome-os.md).
    (
        "77ff5f63-e7b6-4633-acf4-1565b864c0e6",
        "Linux /usr verity (x86-64)",
    ),
    (
        "e7bb33fb-06cf-4e81-8273-e543b413e2e2",
        "Linux /usr verity signature (x86-64)",
    ),
    (
        "6e11a4e7-fbca-4ded-b9e9-e1a512bb664e",
        "Linux /usr verity (ARM-64)",
    ),
    (
        "c23ce4ff-44bd-4b00-b2d4-b41b3419e02a",
        "Linux /usr verity signature (ARM-64)",
    ),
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
    (
        "6a898cc3-1dd2-11b2-99a6-080020736631",
        "Solaris /usr & Apple ZFS",
    ),
    ("6a82cb45-1dd2-11b2-99a6-080020736631", "Solaris boot"),
    ("6a85cf4d-1dd2-11b2-99a6-080020736631", "Solaris root"),
    ("6a87c46f-1dd2-11b2-99a6-080020736631", "Solaris swap"),
    ("6a945a3b-1dd2-11b2-99a6-080020736631", "Solaris reserved 1"),
    ("e3c9e316-0b5c-4db8-817d-f92df00215ae", "Microsoft reserved"),
    (MS_BASIC_DATA, "Microsoft basic data"),
    (
        "de94bba4-06d1-4d40-a16a-bfd50179d6ac",
        "Windows recovery environment",
    ),
    (
        "5808c8aa-7e8f-42e0-85d2-e1e90434cfb3",
        "Microsoft LDM metadata",
    ),
    ("af9b60a0-1431-4f62-bc68-3311714a69ad", "Microsoft LDM data"),
    ("48465300-0000-11aa-aa11-00306543ecac", "Apple HFS/HFS+"),
    ("7c3457ef-0000-11aa-aa11-00306543ecac", "Apple APFS"),
    ("426f6f74-0000-11aa-aa11-00306543ecac", "Apple boot"),
    ("83bd6b9d-7f41-11dc-be0b-001560b84f0f", "FreeBSD boot"),
    ("516e7cb4-6ecf-11d6-8ff8-00022d09712b", "FreeBSD data"),
    ("516e7cb5-6ecf-11d6-8ff8-00022d09712b", "FreeBSD swap"),
    ("516e7cb6-6ecf-11d6-8ff8-00022d09712b", "FreeBSD UFS"),
    ("516e7cba-6ecf-11d6-8ff8-00022d09712b", "FreeBSD ZFS"),
    ("824cc7a0-36a8-11e3-890a-952519ad3f61", "OpenBSD data"),
    ("49f48d5a-b10e-11dc-b99b-0019d1879648", "NetBSD FFS"),
    (
        "2db519c4-b10f-11dc-b99b-0019d1879648",
        "NetBSD concatenated",
    ),
    ("cef5a9ad-73bc-4601-89f3-cdeeeee321a1", "QNX6 file system"),
    ("42465331-3ba3-10f1-802a-4861696b7521", "Haiku BFS"),
    ("9d275380-40ad-11db-bf97-000c2911d1b8", "VMware VMFS"),
    ("fe3a2a5d-4f32-41a7-b725-accc3285a309", "ChromeOS kernel"),
    ("3cb8e202-3b7e-47dd-8a3c-7ff2a13cfcec", "ChromeOS root fs"),
];

pub fn gpt_type_name(g: &str) -> Option<&'static str> {
    GPT_TYPES.iter().find(|(k, _)| *k == g).map(|(_, v)| *v)
}

pub fn mbr_type_name(t: u8) -> Option<&'static str> {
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
        0x86 => "NTFS volume set",
        0x87 => "NTFS volume set",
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

    pub fn guid_bytes(g: &str) -> [u8; 16] {
        let h: String = g.chars().filter(|c| *c != '-').collect();
        let raw: Vec<u8> = (0..16)
            .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        let mut b = [0u8; 16];
        b[0..4].copy_from_slice(&[raw[3], raw[2], raw[1], raw[0]]);
        b[4..6].copy_from_slice(&[raw[5], raw[4]]);
        b[6..8].copy_from_slice(&[raw[7], raw[6]]);
        b[8..16].copy_from_slice(&raw[8..16]);
        b
    }

    pub fn mbr_entry(
        sector: &mut [u8],
        slot: usize,
        boot: u8,
        ptype: u8,
        start: u32,
        sectors: u32,
    ) {
        let o = 446 + 16 * slot;
        sector[o] = boot;
        sector[o + 4] = ptype;
        sector[o + 8..o + 12].copy_from_slice(&start.to_le_bytes());
        sector[o + 12..o + 16].copy_from_slice(&sectors.to_le_bytes());
        sector[510] = 0x55;
        sector[511] = 0xaa;
    }

    pub struct GptSpec<'a> {
        pub disk_guid: &'a str,
        /// (type, uuid, first, last, attributes, name)
        pub parts: Vec<(&'a str, &'a str, u64, u64, u64, &'a str)>,
    }

    /// Writes protective MBR, primary and backup GPT into `img` (whose size
    /// sets the disk's size) with `ss`-byte sectors and 128 entries.
    pub fn write_gpt(img: &mut [u8], ss: usize, spec: &GptSpec<'_>) {
        let total = (img.len() / ss) as u64;
        let mut pm = vec![0u8; 512];
        mbr_entry(
            &mut pm,
            0,
            0,
            0xee,
            1,
            (total - 1).min(u64::from(u32::MAX)) as u32,
        );
        img[..512].copy_from_slice(&pm);
        let entries_sectors = (128 * 128) / ss as u64;
        let mut entries = vec![0u8; 128 * 128];
        for (i, (t, u, f, l, a, n)) in spec.parts.iter().enumerate() {
            let e = &mut entries[i * 128..(i + 1) * 128];
            e[0..16].copy_from_slice(&guid_bytes(t));
            e[16..32].copy_from_slice(&guid_bytes(u));
            e[32..40].copy_from_slice(&f.to_le_bytes());
            e[40..48].copy_from_slice(&l.to_le_bytes());
            e[48..56].copy_from_slice(&a.to_le_bytes());
            for (j, c) in n.encode_utf16().take(36).enumerate() {
                e[56 + 2 * j..58 + 2 * j].copy_from_slice(&c.to_le_bytes());
            }
        }
        let ecrc = crc32(&entries);
        let first_usable = 2 + entries_sectors;
        let last_usable = total - 2 - entries_sectors;
        let header = |my: u64, alt: u64, elba: u64| {
            let mut h = vec![0u8; 92];
            h[0..8].copy_from_slice(GPT_SIG);
            h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
            h[12..16].copy_from_slice(&92u32.to_le_bytes());
            h[24..32].copy_from_slice(&my.to_le_bytes());
            h[32..40].copy_from_slice(&alt.to_le_bytes());
            h[40..48].copy_from_slice(&first_usable.to_le_bytes());
            h[48..56].copy_from_slice(&last_usable.to_le_bytes());
            h[56..72].copy_from_slice(&guid_bytes(spec.disk_guid));
            h[72..80].copy_from_slice(&elba.to_le_bytes());
            h[80..84].copy_from_slice(&128u32.to_le_bytes());
            h[84..88].copy_from_slice(&128u32.to_le_bytes());
            h[88..92].copy_from_slice(&ecrc.to_le_bytes());
            let c = crc32(&h);
            h[16..20].copy_from_slice(&c.to_le_bytes());
            h
        };
        let p = header(1, total - 1, 2);
        img[ss..ss + 92].copy_from_slice(&p);
        img[2 * ss..2 * ss + entries.len()].copy_from_slice(&entries);
        let belba = total - 1 - entries_sectors;
        let b = header(total - 1, 1, belba);
        let bo = (belba as usize) * ss;
        img[bo..bo + entries.len()].copy_from_slice(&entries);
        let ho = (total as usize - 1) * ss;
        img[ho..ho + 92].copy_from_slice(&b);
    }
}

#[cfg(test)]
mod tests {
    use super::build::*;
    use super::*;
    use crate::bytes::MemSource;

    const ROOT: &str = "4f68bce3-e8cd-4db1-96e7-fbcaf984b709";
    const DG: &str = "11111111-2222-3333-4444-555555555555";

    fn gpt_disk(ss: usize, sectors: usize) -> Vec<u8> {
        let mut img = vec![0u8; ss * sectors];
        write_gpt(
            &mut img,
            ss,
            &GptSpec {
                disk_guid: DG,
                parts: vec![
                    (
                        BIOS_BOOT,
                        "aaaaaaaa-0000-0000-0000-000000000001",
                        34,
                        2047,
                        0,
                        "bios",
                    ),
                    (
                        ESP,
                        "aaaaaaaa-0000-0000-0000-000000000002",
                        2048,
                        4095,
                        1,
                        "EFI system partition",
                    ),
                    (
                        ROOT,
                        "aaaaaaaa-0000-0000-0000-000000000003",
                        4096,
                        (sectors - 40) as u64,
                        (1 << 63) | (1 << 59) | 4,
                        "root ☃",
                    ),
                ],
            },
        );
        img
    }

    #[test]
    fn gpt_round_trip() {
        let img = gpt_disk(512, 8192);
        let t = read_table(&MemSource(img), 512).unwrap();
        let Table::Gpt { pmbr, gpt } = &t else {
            panic!("not gpt")
        };
        assert!(gpt.primary_ok);
        assert_eq!(gpt.backup, GptBackup::Ok);
        assert_eq!(gpt.backup_lba, 8191);
        assert_eq!(gpt.disk_guid, DG);
        assert_eq!(gpt.parts.len(), 3);
        assert_eq!(gpt.parts[1].type_guid, ESP);
        assert_eq!(gpt.parts[1].name, "EFI system partition");
        assert_eq!(gpt.parts[2].name, "root ☃");
        assert_eq!(gpt.parts[2].number, 3);
        assert!(gpt.problems.is_empty(), "{:?}", gpt.problems);
        assert_eq!(pmbr.parts.len(), 1);
        assert_eq!(pmbr.parts[0].ptype, 0xee);
        let h = t.header_json(512, 8192);
        assert_eq!(h.get("type").and_then(Value::as_str), Some("gpt"));
        assert_eq!(h.get("backup_at_end"), Some(&Value::Bool(true)));
        assert_eq!(
            h.at(&["protective_mbr", "hybrid"]),
            Some(&Value::Bool(false))
        );
        // A plain protective MBR: sfdisk's to write, so no CHS recorded.
        assert!(
            h.at(&["protective_mbr", "entries", "0", "chs_start"])
                .is_none()
        );
        assert_eq!(h.get("revision").and_then(Value::as_str), Some("1.0"));
        let p = t.partition_json(3, 512).unwrap().build();
        assert_eq!(
            p.get("type_name").and_then(Value::as_str),
            Some("Linux root (x86-64)")
        );
        assert_eq!(
            p.get("start_bytes").and_then(Value::as_u64),
            Some(4096 * 512)
        );
        assert_eq!(
            p.get("attribute_flags"),
            Some(&Value::from(vec![
                "legacy_bios_bootable",
                "grow_file_system",
                "no_automount"
            ]))
        );
        assert_eq!(
            t.extents(),
            vec![
                (1, 34, 2014),
                (2, 2048, 2048),
                (3, 4096, 8192 - 40 - 4096 + 1)
            ]
        );
        assert!(t.partition_json(9, 512).is_none());
    }

    #[test]
    fn gpt_4k_sectors() {
        let img = gpt_disk(4096, 2048);
        let Some(Table::Gpt { gpt, .. }) = read_table(&MemSource(img.clone()), 4096) else {
            panic!()
        };
        assert_eq!(gpt.parts.len(), 3);
        assert_eq!(gpt.backup, GptBackup::Ok);
        // Read with the wrong sector size, the header isn't where we look.
        assert!(matches!(
            read_table(&MemSource(img), 512),
            Some(Table::Mbr(_)) | None
        ));
    }

    /// A sector size the local OS's tool got wrong (0, or under 512) is no
    /// table, never a division by zero (ext-audit 013).
    #[test]
    fn sector_size_under_512_is_no_table() {
        let img = gpt_disk(512, 8192);
        for ss in [0, 1, 511] {
            assert!(read_gpt(&MemSource(img.clone()), ss).is_none(), "{ss}");
            assert!(read_mbr(&MemSource(img.clone()), ss).is_none(), "{ss}");
            assert!(read_table(&MemSource(img.clone()), ss).is_none(), "{ss}");
        }
        assert!(read_table(&MemSource(img), 512).is_some());
    }

    #[test]
    fn gpt_damaged_primary_uses_backup() {
        let mut img = gpt_disk(512, 8192);
        img[512 + 60] ^= 0xff; // corrupt the primary header's disk GUID
        let Some(Table::Gpt { gpt, .. }) = read_table(&MemSource(img.clone()), 512) else {
            panic!()
        };
        assert!(!gpt.primary_ok);
        assert_eq!(gpt.backup, GptBackup::Ok);
        assert_eq!(gpt.disk_guid, DG);
        assert_eq!(gpt.parts.len(), 3);
        assert!(gpt.problems[0].contains("backup"));
        // Damaged entries (not header) are caught by the entries CRC.
        let mut img2 = gpt_disk(512, 8192);
        img2[1024 + 200] ^= 1;
        let Some(Table::Gpt { gpt, .. }) = read_table(&MemSource(img2), 512) else {
            panic!()
        };
        assert!(!gpt.primary_ok);
        assert_eq!(gpt.parts.len(), 3);
    }

    #[test]
    fn gpt_backup_names() {
        // RustAudit1 H2-07: the names backup_header writes, unchanged.
        let all = [
            GptBackup::Ok,
            GptBackup::BadCrc,
            GptBackup::Absent,
            GptBackup::Unreadable,
            GptBackup::Mismatch,
        ];
        let names: Vec<&str> = all.iter().map(|b| b.as_str()).collect();
        assert_eq!(names, ["ok", "bad-crc", "absent", "unreadable", "mismatch"]);
    }

    #[test]
    fn gpt_backup_states() {
        // Bad backup header.
        let mut img = gpt_disk(512, 8192);
        img[8191 * 512 + 40] ^= 1;
        let Some(Table::Gpt { gpt, .. }) = read_table(&MemSource(img), 512) else {
            panic!()
        };
        assert!(gpt.primary_ok);
        assert_eq!(gpt.backup, GptBackup::BadCrc);
        // Backup header missing altogether.
        let mut img = gpt_disk(512, 8192);
        img[8191 * 512..].fill(0);
        let Some(Table::Gpt { gpt, .. }) = read_table(&MemSource(img), 512) else {
            panic!()
        };
        assert_eq!(gpt.backup, GptBackup::Absent);
        // The image written onto a bigger disk: the backup sits mid-disk.
        let mut img = gpt_disk(512, 8192);
        img.extend(vec![0u8; 512 * 4096]);
        let t = read_table(&MemSource(img), 512).unwrap();
        let Table::Gpt { gpt, .. } = &t else { panic!() };
        assert_eq!(gpt.backup, GptBackup::Ok);
        assert_eq!(gpt.backup_lba, 8191);
        assert_eq!(
            t.header_json(512, 8192 + 4096).get("backup_at_end"),
            Some(&Value::Bool(false))
        );
        // A disk truncated below where the backup should be.
        let img = gpt_disk(512, 8192);
        let t = read_gpt(&MemSource(img[..512 * 6000].to_vec()), 512).unwrap();
        assert_eq!(t.backup, GptBackup::Unreadable);
    }

    #[test]
    fn gpt_mismatched_backup() {
        let mut a = gpt_disk(512, 8192);
        let mut other = vec![0u8; 512 * 8192];
        write_gpt(
            &mut other,
            512,
            &GptSpec {
                disk_guid: "99999999-2222-3333-4444-555555555555",
                parts: vec![],
            },
        );
        let n = a.len();
        a[n - 512 * 33..].copy_from_slice(&other[n - 512 * 33..]);
        let g = read_gpt(&MemSource(a), 512).unwrap();
        assert_eq!(g.backup, GptBackup::Mismatch);
    }

    #[test]
    fn gpt_bad_entry_geometry_and_problems() {
        let mut img = vec![0u8; 512 * 4096];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: DG,
                parts: vec![
                    (
                        ROOT,
                        "aaaaaaaa-0000-0000-0000-000000000001",
                        100,
                        50,
                        0,
                        "backwards",
                    ),
                    (
                        ROOT,
                        "aaaaaaaa-0000-0000-0000-000000000002",
                        10,
                        50,
                        0,
                        "early",
                    ),
                ],
            },
        );
        let g = read_gpt(&MemSource(img), 512).unwrap();
        assert_eq!(g.problems.len(), 2, "{:?}", g.problems);
        assert!(g.problems[0].contains("ends before"));
        assert!(g.problems[1].contains("outside"));
    }

    #[test]
    fn gpt_entry_size_sanity() {
        // A header claiming absurd entry geometry is rejected, not trusted.
        let mut img = gpt_disk(512, 8192);
        img[512 + 84..512 + 88].copy_from_slice(&7u32.to_le_bytes());
        let mut h = img[512..512 + 92].to_vec();
        h[16..20].fill(0);
        let c = crc32(&h);
        img[512 + 16..512 + 20].copy_from_slice(&c.to_le_bytes());
        let g = read_gpt(&MemSource(img), 512).unwrap();
        assert!(!g.primary_ok); // fell back to the intact backup
        assert_eq!(g.entry_size, 128);
        assert!(read_gpt(&MemSource(vec![0; 1024]), 512).is_none());
    }

    #[test]
    fn hybrid_mbr() {
        let mut img = gpt_disk(512, 8192);
        mbr_entry(&mut img[..512], 1, 0x80, 0x0c, 2048, 2048);
        // Its CHS bytes, as the tool that made it wrote them: recorded as
        // they are, for load to write back (audit cmds-4).
        img[463..466].copy_from_slice(&[0x20, 0x21, 0x00]);
        img[467..470].copy_from_slice(&[0x41, 0x02, 0x01]);
        let t = read_table(&MemSource(img), 512).unwrap();
        let h = t.header_json(512, 8192);
        assert_eq!(
            h.at(&["protective_mbr", "hybrid"]),
            Some(&Value::Bool(true))
        );
        let e = |k: &str| {
            h.at(&["protective_mbr", "entries", "1", k])
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        assert_eq!(e("type").as_deref(), Some("0x0c"));
        assert_eq!(e("chs_start").as_deref(), Some("202100"));
        assert_eq!(e("chs_end").as_deref(), Some("410201"));
    }

    #[test]
    fn gpt_without_pmbr() {
        let mut img = gpt_disk(512, 8192);
        img[..512].fill(0);
        let Some(Table::Gpt { pmbr, gpt }) = read_table(&MemSource(img), 512) else {
            panic!()
        };
        assert_eq!(gpt.parts.len(), 3);
        assert_eq!(pmbr.problems, vec!["no protective MBR"]);
    }

    /// An MBR like Debian's installer writes: primary /boot, then an extended
    /// partition holding swap and /.
    fn dos_disk() -> Vec<u8> {
        let mut img = vec![0u8; 512 * 20000];
        img[440..444].copy_from_slice(&0x1234_abcdu32.to_le_bytes());
        mbr_entry(&mut img[..512], 0, 0x80, 0x83, 2048, 4096);
        mbr_entry(&mut img[..512], 1, 0, 0x05, 8190, 11810);
        // EBR 1 at 8190: logical 5 (swap) at +2, link to EBR 2.
        let e1 = 8190 * 512;
        mbr_entry(&mut img[e1..e1 + 512], 0, 0, 0x82, 2, 2048);
        mbr_entry(&mut img[e1..e1 + 512], 1, 0, 0x05, 2050, 9760);
        // EBR 2 at 8190+2050: logical 6 (/), no link.
        let e2 = (8190 + 2050) * 512;
        mbr_entry(&mut img[e2..e2 + 512], 0, 0, 0x83, 2, 9758);
        img
    }

    #[test]
    fn dos_with_logicals() {
        let t = read_table(&MemSource(dos_disk()), 512).unwrap();
        let Table::Mbr(m) = &t else { panic!() };
        assert_eq!(m.disk_signature, 0x1234_abcd);
        let got: Vec<(u32, u8, u64, u64, bool)> = m
            .parts
            .iter()
            .map(|p| (p.number, p.ptype, p.start, p.sectors, p.logical))
            .collect();
        assert_eq!(
            got,
            vec![
                (1, 0x83, 2048, 4096, false),
                (2, 0x05, 8190, 11810, false),
                (5, 0x82, 8192, 2048, true),
                (6, 0x83, 10242, 9758, true)
            ]
        );
        assert!(m.problems.is_empty(), "{:?}", m.problems);
        let h = t.header_json(512, 20000);
        assert_eq!(
            h.get("disk_signature").and_then(Value::as_str),
            Some("1234abcd")
        );
        let p1 = t.partition_json(1, 512).unwrap().build();
        assert_eq!(p1.get("bootable"), Some(&Value::Bool(true)));
        assert_eq!(p1.get("uuid").and_then(Value::as_str), Some("1234abcd-01"));
        assert_eq!(p1.get("type_name").and_then(Value::as_str), Some("Linux"));
        let p2 = t.partition_json(2, 512).unwrap().build();
        assert_eq!(p2.get("extended"), Some(&Value::Bool(true)));
        let p6 = t.partition_json(6, 512).unwrap().build();
        assert_eq!(p6.get("logical"), Some(&Value::Bool(true)));
        assert_eq!(p6.get("uuid").and_then(Value::as_str), Some("1234abcd-06"));
    }

    #[test]
    fn ebr_chain_faults() {
        // A loop.
        let mut img = dos_disk();
        let e2 = (8190 + 2050) * 512;
        mbr_entry(&mut img[e2..e2 + 512], 1, 0, 0x05, 2050, 100);
        let m = read_mbr(&MemSource(img), 512).unwrap();
        assert!(
            m.problems.iter().any(|p| p.contains("loops")),
            "{:?}",
            m.problems
        );
        assert_eq!(m.parts.len(), 4);
        // A missing EBR signature.
        let mut img = dos_disk();
        img[(8190 + 2050) * 512 + 510] = 0;
        let m = read_mbr(&MemSource(img), 512).unwrap();
        assert!(m.problems.iter().any(|p| p.contains("no EBR signature")));
        assert_eq!(m.parts.len(), 3);
        // A link pointing outside the extended partition.
        let mut img = dos_disk();
        let e1 = 8190 * 512;
        mbr_entry(&mut img[e1..e1 + 512], 1, 0, 0x05, 50000, 10);
        let m = read_mbr(&MemSource(img), 512).unwrap();
        assert!(m.problems.iter().any(|p| p.contains("outside")));
        // A logical partition overrunning its container.
        let mut img = dos_disk();
        mbr_entry(&mut img[e1..e1 + 512], 0, 0, 0x82, 2, 999_999);
        let m = read_mbr(&MemSource(img), 512).unwrap();
        assert!(m.problems.iter().any(|p| p.contains("ends past")));
    }

    #[test]
    fn mbr_odd_cases() {
        // No signature: no table.
        assert!(read_table(&MemSource(vec![0u8; 4096]), 512).is_none());
        // Signature but nothing at all: no table either.
        let mut s = vec![0u8; 4096];
        s[510] = 0x55;
        s[511] = 0xaa;
        assert!(read_table(&MemSource(s.clone()), 512).is_none());
        // Boot code but no partitions (e.g. GRUB left on a wiped disk) is
        // still reported, so its boot code shows.
        s[0] = 0xeb;
        assert!(matches!(
            read_table(&MemSource(s.clone()), 512),
            Some(Table::Mbr(_))
        ));
        // A strange boot flag is a problem; zero-size entries are skipped.
        mbr_entry(&mut s, 0, 0x7f, 0x83, 1, 10);
        mbr_entry(&mut s, 1, 0, 0x83, 20, 0);
        let m = parse_mbr(&s).unwrap();
        assert_eq!(m.parts.len(), 1);
        assert_eq!(m.problems.len(), 1);
        assert!(parse_mbr(&s[..100]).is_none());
    }

    #[test]
    fn type_names() {
        assert_eq!(gpt_type_name(ESP), Some("EFI System"));
        assert_eq!(
            gpt_type_name("6a898cc3-1dd2-11b2-99a6-080020736631"),
            Some("Solaris /usr & Apple ZFS")
        );
        assert_eq!(gpt_type_name("00000000-0000-0000-0000-000000000001"), None);
        assert_eq!(mbr_type_name(0x83), Some("Linux"));
        assert_eq!(mbr_type_name(0xfd), Some("Linux raid autodetect"));
        assert_eq!(mbr_type_name(0x99), None);
        // Every GPT key is a well-formed lower-case GUID, and keys are unique.
        let mut seen = std::collections::HashSet::new();
        for (k, _) in GPT_TYPES {
            assert_eq!(k.len(), 36);
            assert!(
                k.chars()
                    .all(|c| c == '-' || c.is_ascii_digit() || ('a'..='f').contains(&c)),
                "{k}"
            );
            assert!(seen.insert(*k), "duplicate {k}");
            assert_eq!(guid(&guid_bytes(k)), *k);
        }
    }

    #[test]
    fn attribute_flags() {
        assert_eq!(gpt_attribute_flags(0, ROOT), Vec::<String>::new());
        assert_eq!(
            gpt_attribute_flags(0b111, ESP),
            vec!["required", "no_block_io_protocol", "legacy_bios_bootable"]
        );
        assert_eq!(gpt_attribute_flags(1 << 10, ESP), vec!["bit10"]);
        assert_eq!(
            gpt_attribute_flags((1 << 60) | (1 << 62), MS_BASIC_DATA),
            vec!["read_only", "hidden"]
        );
        // On a type that doesn't define them, high bits stay numbered.
        assert_eq!(gpt_attribute_flags(1 << 60, ESP), vec!["bit60"]);
        assert_eq!(gpt_attribute_flags(1 << 50, ROOT), vec!["bit50"]);
    }
}
